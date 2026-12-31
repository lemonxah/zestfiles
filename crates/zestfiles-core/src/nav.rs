use crate::archive;
use crate::view::{fold, natural_cmp};
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, percent_encode};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};

const HISTORY_LIMIT: usize = 100;
const COMPLETION_LIMIT: usize = 50;
const REMOTE_SCHEMES: [&str; 17] = [
    "smb", "cifs", "sftp", "ssh", "fish", "ftp", "ftps", "ftpes", "dav", "davs", "webdav",
    "webdavs", "nfs", "mtp", "gphoto2", "afp", "afc",
];
const URI: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}');

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    Path(PathBuf),
    Trash,
    Recent,
    Network,
    Search { root: PathBuf, query: String },
    Tag(String),
    Archive { file: PathBuf, inside: PathBuf },
    Largest(PathBuf),
    Duplicates(PathBuf),
}

impl Location {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Path(path) => Some(path),
            _ => None,
        }
    }

    pub fn place(&self) -> Option<PathBuf> {
        match self {
            Self::Path(path) => Some(path.clone()),
            Self::Archive { file, inside } if inside.as_os_str().is_empty() => Some(file.clone()),
            Self::Archive { file, inside } => Some(file.join(inside)),
            _ => None,
        }
    }

    pub fn parent(&self) -> Option<Location> {
        match self {
            Self::Path(path) => path
                .parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(|parent| Self::Path(parent.to_path_buf())),
            Self::Search { root, .. } => Some(Self::Path(root.clone())),
            Self::Largest(folder) | Self::Duplicates(folder) => Some(Self::Path(folder.clone())),
            Self::Archive { file, inside } => Some(match inside.parent() {
                Some(above) => Self::Archive {
                    file: file.clone(),
                    inside: above.to_path_buf(),
                },
                None => Self::Path(file.parent()?.to_path_buf()),
            }),
            Self::Trash | Self::Recent | Self::Network | Self::Tag(_) => None,
        }
    }

    pub fn title(&self, home: &Path) -> String {
        match self {
            Self::Path(path) if path.parent().is_none() => "File system".into(),
            Self::Path(path) if path == home => "Home".into(),
            Self::Path(path) => crate::entry::display_name(path),
            Self::Trash => "Trash".into(),
            Self::Recent => "Recent".into(),
            Self::Network => "Network".into(),
            Self::Search { query, .. } => format!("Search: {query}"),
            Self::Tag(name) => name.clone(),
            Self::Largest(folder) => {
                let folder = Self::Path(folder.clone()).title(home);
                format!("Largest files in {folder}")
            }
            Self::Duplicates(folder) => {
                let folder = Self::Path(folder.clone()).title(home);
                format!("Duplicate files in {folder}")
            }
            Self::Archive { file, inside } => {
                let shown = inside.file_name().map_or(file.as_path(), Path::new);
                crate::entry::display_name(shown)
            }
        }
    }

    pub fn to_text(&self) -> String {
        match self {
            Self::Path(path) => path_text(path),
            Self::Trash => "trash:///".into(),
            Self::Recent => "recent:///".into(),
            Self::Network => "network:///".into(),
            Self::Search { root, query } => format!("search:{query} in {}", path_text(root)),
            Self::Tag(name) => format!("tag:{name}"),
            Self::Largest(folder) => format!("largest:{}", folder_text(folder)),
            Self::Duplicates(folder) => format!("duplicates:{}", folder_text(folder)),
            Self::Archive { file, inside } => {
                path_text(&file.join(inside))
                    .trim_end_matches('/')
                    .to_string()
                    + "/"
            }
        }
    }
}

fn folder_text(folder: &Path) -> String {
    let text = path_text(folder);
    if text.trim_end() == text {
        text
    } else {
        path_uri(folder)
    }
}

fn path_text(path: &Path) -> String {
    match path.to_str() {
        Some(text) if !text.contains(char::is_control) => text.to_string(),
        _ => path_uri(path),
    }
}

fn path_uri(path: &Path) -> String {
    format!(
        "file://{}",
        percent_encode(path.as_os_str().as_bytes(), URI)
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Location(Location),
    File(PathBuf),
    Remote(String),
    Missing(PathBuf),
}

pub fn parse_input(text: &str, current: &Path, home: &Path) -> Input {
    parse_with(text, current, home, &|name| std::env::var_os(name))
}

pub fn guess(text: &str, current: &Path, home: &Path) -> Input {
    let unseen = |path| Input::Location(Location::Path(path));
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return unseen(normalise(current));
    }
    special(trimmed, &unseen)
        .unwrap_or_else(|| unseen(normalise(&current.join(in_home(trimmed, home)))))
}

type Variables<'a> = &'a dyn Fn(&str) -> Option<OsString>;

fn parse_with(text: &str, current: &Path, home: &Path, variables: Variables) -> Input {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Input::Location(Location::Path(normalise(current)));
    }
    if let Some(input) = special(trimmed, &examine) {
        return input;
    }
    let literal = |text: &str| normalise(&current.join(in_home(text, home)));
    let expanded = |text: &str| normalise(&current.join(expand(text, home, variables)));
    let unquoted = ['"', '\'']
        .into_iter()
        .find_map(|quote| trimmed.strip_prefix(quote)?.strip_suffix(quote))
        .filter(|text| !text.is_empty());
    let candidates = [
        Some(literal(text)),
        Some(literal(trimmed)),
        Some(expanded(trimmed)),
        unquoted.map(expanded),
    ];
    for path in candidates.into_iter().flatten() {
        match examine(path) {
            Input::Missing(_) => {}
            found => return browsed(found, unquoted.unwrap_or(trimmed)),
        }
    }
    if let Some(share) = network_path(trimmed) {
        return Input::Remote(share);
    }
    Input::Missing(unquoted.map_or_else(|| expanded(trimmed), expanded))
}

fn special(text: &str, examine: &dyn Fn(PathBuf) -> Input) -> Option<Input> {
    let (scheme, rest) = text.split_once(':')?;
    let scheme = scheme.to_ascii_lowercase();
    let location = match scheme.as_str() {
        "tag" if !rest.trim().is_empty() => Location::Tag(rest.trim().to_string()),
        "largest" => Location::Largest(written_folder(rest)?),
        "duplicates" => Location::Duplicates(written_folder(rest)?),
        "trash" if is_root(rest) => Location::Trash,
        "recent" if is_root(rest) => Location::Recent,
        "network" if is_root(rest) => Location::Network,
        "file" if rest.starts_with('/') => return Some(file_uri(text, rest, examine)),
        remote if REMOTE_SCHEMES.contains(&remote) && rest.starts_with("//") => {
            return Some(Input::Remote(text.to_string()));
        }
        _ => return None,
    };
    Some(Input::Location(location))
}

fn written_folder(text: &str) -> Option<PathBuf> {
    if text.starts_with('/') {
        return Some(normalise(Path::new(text)));
    }
    match special(text, &|path| Input::Location(Location::Path(path)))? {
        Input::Location(Location::Path(folder)) => Some(folder),
        _ => None,
    }
}

fn is_root(rest: &str) -> bool {
    rest.is_empty() || rest.starts_with('/')
}

fn file_uri(text: &str, rest: &str, examine: &dyn Fn(PathBuf) -> Input) -> Input {
    let path = match rest.strip_prefix("//") {
        Some(rest) => {
            let (host, _) = rest.split_once('/').unwrap_or((rest, ""));
            if !host.is_empty() && !host.eq_ignore_ascii_case("localhost") {
                return Input::Missing(text.into());
            }
            &rest[host.len()..]
        }
        None => rest,
    };
    let bytes: Vec<u8> = percent_decode_str(path).collect();
    let found = examine(normalise(&Path::new("/").join(OsString::from_vec(bytes))));
    browsed(found, path)
}

fn network_path(text: &str) -> Option<String> {
    let text = text.replace('\\', "/");
    let host = text.strip_prefix("//")?;
    (!host.is_empty() && !host.starts_with(['/', '.'])).then_some(text)
}

fn is_absent(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound
            | io::ErrorKind::NotADirectory
            | io::ErrorKind::InvalidInput
            | io::ErrorKind::InvalidFilename
    ) || error.raw_os_error() == Some(libc::ELOOP)
}

fn browsed(input: Input, text: &str) -> Input {
    match input {
        Input::File(file) if text.ends_with('/') && archive::detect(&file).is_some() => {
            Input::Location(Location::Archive {
                file,
                inside: PathBuf::new(),
            })
        }
        input => input,
    }
}

fn examine(path: PathBuf) -> Input {
    match fs::metadata(&path) {
        Ok(metadata) if metadata.is_dir() => Input::Location(Location::Path(path)),
        Ok(_) => Input::File(path),
        Err(error) if is_absent(&error) => {
            if fs::symlink_metadata(&path).is_ok() {
                Input::File(path)
            } else if let Some((file, inside)) = archive::split(&path) {
                Input::Location(Location::Archive { file, inside })
            } else {
                Input::Missing(path)
            }
        }
        Err(_) => Input::Location(Location::Path(path)),
    }
}

pub fn normalise(path: &Path) -> PathBuf {
    let mut clean = PathBuf::from("/");
    for component in path.components() {
        match component {
            Component::Normal(name) => clean.push(name),
            Component::ParentDir => {
                clean.pop();
            }
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    clean
}

fn in_home(text: &str, home: &Path) -> PathBuf {
    match text.strip_prefix('~') {
        Some("") => home.to_path_buf(),
        Some(rest) if rest.starts_with('/') => home.join(rest.trim_start_matches('/')),
        _ => text.into(),
    }
}

fn expand(text: &str, home: &Path, variables: Variables) -> PathBuf {
    let mut expanded = OsString::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('$') {
        expanded.push(before);
        let (name, following) = match after
            .strip_prefix('{')
            .and_then(|inner| inner.split_once('}'))
        {
            Some(braced) => braced,
            None => after.split_at(
                after
                    .find(|letter: char| !letter.is_ascii_alphanumeric() && letter != '_')
                    .unwrap_or(after.len()),
            ),
        };
        let value = match name {
            "" => None,
            "HOME" => Some(home.as_os_str().to_os_string()),
            name => variables(name),
        };
        match value {
            Some(value) => {
                expanded.push(value);
                rest = following;
            }
            None => {
                expanded.push("$");
                rest = after;
            }
        }
    }
    expanded.push(rest);
    match expanded.to_str() {
        Some(text) => in_home(text, home),
        None => expanded.into(),
    }
}

pub fn complete(text: &str, current: &Path, home: &Path) -> Vec<String> {
    complete_with(text, current, home, &|name| std::env::var_os(name))
}

fn complete_with(text: &str, current: &Path, home: &Path, variables: Variables) -> Vec<String> {
    let text = text.trim_start();
    if text == "~" {
        return vec!["~/".into()];
    }
    if text.is_empty() || special(text, &Input::File).is_some() {
        return Vec::new();
    }
    let (folder, typed) = text.split_at(text.rfind('/').map_or(0, |slash| slash + 1));
    let literal = normalise(&current.join(in_home(folder, home)));
    let path = if literal.is_dir() {
        literal
    } else {
        normalise(&current.join(expand(folder, home, variables)))
    };
    let Ok(items) = fs::read_dir(path) else {
        return Vec::new();
    };
    let folded = fold(typed, false);
    let mut exact = Vec::new();
    let mut loose = Vec::new();
    for item in items.flatten() {
        let Ok(name) = item.file_name().into_string() else {
            continue;
        };
        if name.contains(char::is_control) || (name.starts_with('.') && !typed.starts_with('.')) {
            continue;
        }
        let same_case = name.starts_with(typed);
        if !same_case && (!exact.is_empty() || !fold(&name, false).starts_with(&folded)) {
            continue;
        }
        let is_folder = match item.file_type() {
            Ok(kind) if kind.is_symlink() => item.path().is_dir(),
            Ok(kind) => kind.is_dir(),
            Err(_) => false,
        };
        if is_folder {
            if same_case { &mut exact } else { &mut loose }.push(name);
        }
    }
    let mut names = if exact.is_empty() { loose } else { exact };
    names.sort_by(|a, b| natural_cmp(a, b, false));
    names
        .into_iter()
        .take(COMPLETION_LIMIT)
        .map(|name| format!("{folder}{name}/"))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub path: PathBuf,
}

pub fn crumbs(path: &Path, home: &Path) -> Vec<Crumb> {
    let (label, start, rest) = match path.strip_prefix(home) {
        Ok(rest) if home.file_name().is_some() => ("Home", home, rest),
        _ => ("/", Path::new("/"), path),
    };
    let mut crumbs = vec![Crumb {
        label: label.into(),
        path: start.to_path_buf(),
    }];
    let mut folder = start.to_path_buf();
    for component in rest.components() {
        if let Component::Normal(name) = component {
            folder.push(name);
            crumbs.push(Crumb {
                label: OsStr::to_string_lossy(name).into_owned(),
                path: folder.clone(),
            });
        }
    }
    crumbs
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct History {
    past: Vec<Location>,
    current: Location,
    future: Vec<Location>,
}

impl History {
    pub fn new(current: Location) -> Self {
        Self {
            past: Vec::new(),
            current,
            future: Vec::new(),
        }
    }

    pub fn with(past: Vec<Location>, current: Location, future: Vec<Location>) -> Self {
        Self {
            past,
            current,
            future,
        }
    }

    pub fn current(&self) -> &Location {
        &self.current
    }

    pub fn past(&self) -> &[Location] {
        &self.past
    }

    pub fn future(&self) -> &[Location] {
        &self.future
    }

    pub fn visit(&mut self, location: Location) {
        if location == self.current {
            return;
        }
        self.future.clear();
        self.past
            .push(std::mem::replace(&mut self.current, location));
        let extra = self.past.len().saturating_sub(HISTORY_LIMIT);
        self.past.drain(..extra);
    }

    pub fn back(&mut self) -> Option<&Location> {
        let previous = self.past.pop()?;
        self.future
            .push(std::mem::replace(&mut self.current, previous));
        Some(&self.current)
    }

    pub fn forward(&mut self) -> Option<&Location> {
        let next = self.future.pop()?;
        self.past.push(std::mem::replace(&mut self.current, next));
        Some(&self.current)
    }

    pub fn reaches(&self, by: isize) -> bool {
        let known = if by < 0 { &self.past } else { &self.future };
        (1..=known.len()).contains(&by.unsigned_abs())
    }

    pub fn jump(&mut self, by: isize) -> bool {
        if !self.reaches(by) {
            return false;
        }
        for _ in 0..by.unsigned_abs() {
            if by < 0 {
                self.back();
            } else {
                self.forward();
            }
        }
        true
    }

    pub fn replace(&mut self, location: Location) {
        self.current = location;
    }

    pub fn abandon(&mut self) -> bool {
        match self.past.pop() {
            Some(previous) => {
                self.current = previous;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::{TempDir, tempdir};

    struct Fixture {
        _temporary: TempDir,
        root: PathBuf,
        home: PathBuf,
    }

    #[test]
    fn a_guess_does_not_look_at_the_disk() {
        let fixture = fixture();
        let home = &fixture.home;
        let place = |path: PathBuf| Input::Location(Location::Path(path));
        for (text, path) in [
            ("", home.join("Documents")),
            ("work", home.join("Documents/work")),
            ("nowhere/../x", home.join("Documents/x")),
            ("~/nowhere", home.join("nowhere")),
            ("~", home.clone()),
            ("/nas/gone", "/nas/gone".into()),
            ("file:///nas/a%20b", "/nas/a b".into()),
            ("//nas/share", "/nas/share".into()),
        ] {
            assert_eq!(fixture.guess(text), place(path), "{text}");
        }
        assert_eq!(fixture.guess("trash:///"), Input::Location(Location::Trash));
        assert_eq!(
            fixture.guess("smb://nas/x"),
            Input::Remote("smb://nas/x".into())
        );
        assert!(matches!(fixture.guess("file://other/x"), Input::Missing(_)));
    }

    fn fixture() -> Fixture {
        let temporary = tempdir().unwrap();
        let root = temporary.path().canonicalize().unwrap();
        let home = root.join("home");
        for folder in [
            "home/Documents/work",
            "home/Downloads",
            "home/documents10",
            "home/documents9",
            "home/.config",
            "home/.cache",
            "home/with space",
            "other",
        ] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        fs::write(home.join("Doc.txt"), "").unwrap();
        Fixture {
            _temporary: temporary,
            root,
            home,
        }
    }

    impl Fixture {
        fn parse(&self, text: &str) -> Input {
            let variables = |name: &str| match name {
                "OTHER" => Some(self.root.join("other").into_os_string()),
                _ => None,
            };
            parse_with(text, &self.home, &self.home, &variables)
        }

        fn guess(&self, text: &str) -> Input {
            guess(text, &self.home.join("Documents"), &self.home)
        }

        fn complete(&self, text: &str) -> Vec<String> {
            let variables = |name: &str| match name {
                "OTHER" => Some(self.home.clone().into_os_string()),
                _ => None,
            };
            complete_with(text, &self.home, &self.home, &variables)
        }
    }

    fn at(path: impl Into<PathBuf>) -> Input {
        Input::Location(Location::Path(path.into()))
    }

    #[test]
    fn text_of_every_location() {
        for (location, text) in [
            (Location::Path("/usr/share".into()), "/usr/share"),
            (Location::Path("/a b/$x".into()), "/a b/$x"),
            (Location::Trash, "trash:///"),
            (Location::Recent, "recent:///"),
            (Location::Network, "network:///"),
            (Location::Tag("to do".into()), "tag:to do"),
            (Location::Largest("/a b".into()), "largest:/a b"),
            (Location::Duplicates("/a b".into()), "duplicates:/a b"),
            (
                Location::Search {
                    root: "/usr".into(),
                    query: "lib".into(),
                },
                "search:lib in /usr",
            ),
        ] {
            assert_eq!(location.to_text(), text);
        }
        assert_eq!(
            Location::Path(OsStr::from_bytes(b"/x/\xff y\n%").into()).to_text(),
            "file:///x/%FF%20y%0A%25"
        );
    }

    #[test]
    fn locations_survive_a_round_trip() {
        let fixture = fixture();
        let mut locations = vec![
            Location::Trash,
            Location::Recent,
            Location::Network,
            Location::Tag("to do".into()),
            Location::Path("/".into()),
        ];
        for name in [
            &b"plain"[..],
            b"with space",
            b" edge ",
            b"$HOME",
            b"$OTHER",
            b"100%25",
            b"line\nbreak",
            b"\xff\xfe",
            b"-rf",
            b"'quoted'",
            b"\"",
            b"~",
            b"a#b?c",
            b"\xc3\xa9",
        ] {
            let path = fixture.root.join(OsStr::from_bytes(name));
            fs::create_dir(&path).unwrap();
            locations.push(Location::Largest(path.clone()));
            locations.push(Location::Duplicates(path.clone()));
            locations.push(Location::Path(path));
        }
        for location in locations {
            assert_eq!(
                fixture.parse(&location.to_text()),
                Input::Location(location.clone()),
                "{location:?}"
            );
        }
    }

    #[test]
    fn special_locations_are_recognised_loosely() {
        let fixture = fixture();
        for (text, location) in [
            ("trash:", Location::Trash),
            ("Trash:///", Location::Trash),
            (" trash:/ ", Location::Trash),
            ("recent://", Location::Recent),
            ("network:", Location::Network),
            ("tag: work ", Location::Tag("work".into())),
            ("tag:a:b", Location::Tag("a:b".into())),
        ] {
            assert_eq!(fixture.parse(text), Input::Location(location), "{text}");
        }
        for text in [
            "trashcan",
            "tag:",
            "largest:",
            "largest:trash:",
            "search:x in /",
            "trash:x",
        ] {
            assert_eq!(
                fixture.parse(text),
                Input::Missing(normalise(&fixture.home.join(text)))
            );
        }
    }

    #[test]
    fn home_and_variables_are_expanded() {
        let fixture = fixture();
        let home = &fixture.home;
        assert_eq!(fixture.parse("~"), at(home));
        assert_eq!(fixture.parse("~/"), at(home));
        assert_eq!(fixture.parse("~/Downloads"), at(home.join("Downloads")));
        assert_eq!(fixture.parse("~//Downloads/"), at(home.join("Downloads")));
        assert_eq!(fixture.parse("$HOME/Downloads"), at(home.join("Downloads")));
        assert_eq!(
            fixture.parse("${HOME}/Downloads"),
            at(home.join("Downloads"))
        );
        assert_eq!(fixture.parse("$OTHER"), at(fixture.root.join("other")));
        assert_eq!(fixture.parse("${OTHER}/../home"), at(home));
        assert_eq!(
            fixture.parse("$UNKNOWN/x"),
            Input::Missing(home.join("$UNKNOWN/x"))
        );
        assert_eq!(fixture.parse("5$"), Input::Missing(home.join("5$")));
        assert_eq!(fixture.parse("${x"), Input::Missing(home.join("${x")));
        assert_eq!(fixture.parse("~name"), Input::Missing(home.join("~name")));
    }

    #[test]
    fn existing_names_win_over_variables() {
        let fixture = fixture();
        let odd = fixture.home.join("$OTHER");
        fs::create_dir(&odd).unwrap();
        assert_eq!(fixture.parse("$OTHER"), at(odd));
        let padded = fixture.root.join("padded ");
        fs::create_dir(&padded).unwrap();
        assert_eq!(fixture.parse(padded.to_str().unwrap()), at(padded));
    }

    #[test]
    fn relative_paths_and_dots_are_resolved() {
        let fixture = fixture();
        let home = &fixture.home;
        assert_eq!(fixture.parse("Documents"), at(home.join("Documents")));
        assert_eq!(
            fixture.parse("./Documents/./work"),
            at(home.join("Documents/work"))
        );
        assert_eq!(fixture.parse(".."), at(&fixture.root));
        assert_eq!(fixture.parse("../other"), at(fixture.root.join("other")));
        assert_eq!(fixture.parse("."), at(home));
        assert_eq!(fixture.parse(""), at(home));
        assert_eq!(fixture.parse("   "), at(home));
        assert_eq!(fixture.parse("/../.."), at("/"));
        let messy = format!("{}//Documents///work/", home.display());
        assert_eq!(fixture.parse(&messy), at(home.join("Documents/work")));
    }

    #[test]
    fn links_are_not_resolved() {
        let fixture = fixture();
        symlink("Documents/work", fixture.home.join("link")).unwrap();
        assert_eq!(fixture.parse("link"), at(fixture.home.join("link")));
        assert_eq!(fixture.parse("link/.."), at(&fixture.home));
        symlink("nowhere", fixture.home.join("broken")).unwrap();
        assert_eq!(
            fixture.parse("broken"),
            Input::File(fixture.home.join("broken"))
        );
        symlink("loop", fixture.home.join("loop")).unwrap();
        assert_eq!(
            fixture.parse("loop"),
            Input::File(fixture.home.join("loop"))
        );
    }

    #[test]
    fn files_and_missing_paths() {
        let fixture = fixture();
        let file = fixture.home.join("Doc.txt");
        assert_eq!(fixture.parse("Doc.txt"), Input::File(file.clone()));
        assert_eq!(fixture.parse("~/Doc.txt/"), Input::File(file.clone()));
        assert_eq!(
            fixture.parse("Doc.txt/inside"),
            Input::Missing(file.join("inside"))
        );
        assert_eq!(
            fixture.parse("/no/such place"),
            Input::Missing("/no/such place".into())
        );
        let long = "x".repeat(300);
        assert_eq!(
            fixture.parse(&long),
            Input::Missing(fixture.home.join(&long))
        );
    }

    #[test]
    fn paths_into_archives_are_recognised() {
        let fixture = fixture();
        let file = fixture.home.join("my files.zip");
        fs::write(&file, "PK\x05\x06").unwrap();
        let within = |inside: &str| {
            Input::Location(Location::Archive {
                file: file.clone(),
                inside: inside.into(),
            })
        };
        assert_eq!(fixture.parse("my files.zip"), Input::File(file.clone()));
        assert_eq!(fixture.parse("~/my files.zip/"), within(""));
        assert_eq!(fixture.parse("'~/my files.zip/'"), within(""));
        assert_eq!(fixture.parse("my files.zip/a b/c"), within("a b/c"));
        let encoded = file.to_str().unwrap().replace(' ', "%20");
        assert_eq!(fixture.parse(&format!("file://{encoded}/")), within(""));
        assert_eq!(
            fixture.parse(&format!("file://{encoded}/a%20b")),
            within("a b")
        );
        for inside in ["", "docs", "docs/ü b", "line\nbreak", " edge "] {
            let location = Location::Archive {
                file: file.clone(),
                inside: inside.into(),
            };
            assert_eq!(
                fixture.parse(&location.to_text()),
                Input::Location(location)
            );
        }
    }

    #[test]
    fn archives_lead_up_to_their_folder() {
        let at = |inside: &str| Location::Archive {
            file: "/x/a.zip".into(),
            inside: inside.into(),
        };
        assert_eq!(at("docs/deep").parent(), Some(at("docs")));
        assert_eq!(at("docs").parent(), Some(at("")));
        assert_eq!(at("").parent(), Some(Location::Path("/x".into())));
        assert_eq!(at("docs/deep").title(Path::new("/")), "deep");
        assert_eq!(at("").title(Path::new("/")), "a.zip");
        assert_eq!(at("").to_text(), "/x/a.zip/");
        assert_eq!(at("docs").to_text(), "/x/a.zip/docs/");
        assert_eq!(at("").place(), Some("/x/a.zip".into()));
        assert_eq!(at("docs").place(), Some("/x/a.zip/docs".into()));
        assert_eq!(at("docs").path(), None);
    }

    #[test]
    fn quoted_paths_are_accepted() {
        let fixture = fixture();
        let path = fixture.home.join("with space");
        assert_eq!(fixture.parse(&format!("'{}'", path.display())), at(&path));
        assert_eq!(fixture.parse("\"~/with space\""), at(&path));
        assert_eq!(fixture.parse("''"), Input::Missing(fixture.home.join("''")));
        assert_eq!(fixture.parse("'"), Input::Missing(fixture.home.join("'")));
        assert_eq!(
            fixture.parse("'/no/such'"),
            Input::Missing("/no/such".into())
        );
    }

    #[test]
    fn file_uris_are_decoded() {
        let fixture = fixture();
        let path = fixture.home.join("with space");
        let encoded = path.to_str().unwrap().replace(' ', "%20");
        assert_eq!(fixture.parse(&format!("file://{encoded}")), at(&path));
        assert_eq!(fixture.parse(&format!("file:{encoded}")), at(&path));
        assert_eq!(
            fixture.parse(&format!("FILE://localhost{encoded}")),
            at(&path)
        );
        assert_eq!(fixture.parse("file:///"), at("/"));
        assert_eq!(
            fixture.parse("file:///no/%C3%A9"),
            Input::Missing("/no/é".into())
        );
        assert!(matches!(
            fixture.parse("file://server/tmp"),
            Input::Missing(_)
        ));
        assert!(matches!(fixture.parse("file:///a%00b"), Input::Missing(_)));
    }

    #[test]
    fn remote_addresses_are_passed_on() {
        let fixture = fixture();
        for text in [
            "smb://nas/media",
            "sftp://me@host:22/srv",
            "ftp://host",
            "ftps://host",
            "dav://host/x",
            "davs://host/x",
            "nfs://host/x",
            "mtp://device/",
            "ssh://host",
            "SMB://NAS/media",
            "//nas/media",
        ] {
            assert_eq!(fixture.parse(text), Input::Remote(text.into()));
        }
        assert_eq!(
            fixture.parse("\\\\nas\\media"),
            Input::Remote("//nas/media".into())
        );
        assert!(matches!(fixture.parse("///nas/media"), Input::Missing(_)));
        assert!(matches!(fixture.parse("smb:nas"), Input::Missing(_)));
        let local = format!("/{}", fixture.home.display());
        assert_eq!(fixture.parse(&local), at(&fixture.home));
    }

    #[test]
    fn locked_folders_are_locations_and_not_missing() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        let fixture = fixture();
        let locked = fixture.home.join("Documents");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let input = fixture.parse("Documents/work");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(input, at(locked.join("work")));
    }

    #[test]
    fn the_public_functions_use_the_environment() {
        let fixture = fixture();
        assert_eq!(
            parse_input("$HOME", Path::new("/"), &fixture.home),
            at(&fixture.home)
        );
        assert_eq!(
            complete("~/Down", Path::new("/"), &fixture.home),
            ["~/Downloads/"]
        );
    }

    #[test]
    fn completions_match_folders_by_prefix() {
        let fixture = fixture();
        assert_eq!(fixture.complete("Do"), ["Documents/", "Downloads/"]);
        assert_eq!(fixture.complete("Doc"), ["Documents/"]);
        assert_eq!(fixture.complete("doc"), ["documents9/", "documents10/"]);
        assert_eq!(
            fixture.complete("DOC"),
            ["Documents/", "documents9/", "documents10/"]
        );
        assert_eq!(fixture.complete("wi"), ["with space/"]);
        assert!(fixture.complete("absent").is_empty());
    }

    #[test]
    fn completions_keep_what_was_typed() {
        let fixture = fixture();
        assert_eq!(fixture.complete("~"), ["~/"]);
        assert_eq!(fixture.complete("~/Documents/"), ["~/Documents/work/"]);
        assert_eq!(fixture.complete("Documents/w"), ["Documents/work/"]);
        assert_eq!(fixture.complete("$HOME/Down"), ["$HOME/Downloads/"]);
        assert_eq!(fixture.complete("$OTHER/Down"), ["$OTHER/Downloads/"]);
        assert_eq!(fixture.complete("../oth"), ["../other/"]);
        let absolute = format!("{}/oth", fixture.root.display());
        assert_eq!(fixture.complete(&absolute), [format!("{absolute}er/")]);
        assert_eq!(
            fixture.complete("~/"),
            [
                "~/Documents/",
                "~/documents9/",
                "~/documents10/",
                "~/Downloads/",
                "~/with space/"
            ]
        );
    }

    #[test]
    fn hidden_folders_complete_after_a_dot() {
        let fixture = fixture();
        assert_eq!(fixture.complete("~/."), ["~/.cache/", "~/.config/"]);
        assert_eq!(fixture.complete("~/.co"), ["~/.config/"]);
        assert!(
            !fixture
                .complete("~/")
                .iter()
                .any(|text| text.contains("/."))
        );
    }

    #[test]
    fn completions_follow_links_and_skip_odd_names() {
        let fixture = fixture();
        symlink("Documents", fixture.home.join("zz-link")).unwrap();
        symlink("Doc.txt", fixture.home.join("zz-file")).unwrap();
        symlink("nowhere", fixture.home.join("zz-broken")).unwrap();
        fs::create_dir(fixture.home.join("zz\nline")).unwrap();
        fs::create_dir(fixture.home.join(OsStr::from_bytes(b"zz\xff"))).unwrap();
        assert_eq!(fixture.complete("zz"), ["zz-link/"]);
    }

    #[test]
    fn completions_are_limited_and_sorted() {
        let fixture = fixture();
        for index in 0..60 {
            fs::create_dir(fixture.root.join(format!("other/n{index}"))).unwrap();
        }
        let found = fixture.complete("../other/n");
        assert_eq!(found.len(), 50);
        assert_eq!(found[1], "../other/n1/");
        assert_eq!(found[49], "../other/n49/");
    }

    #[test]
    fn nothing_to_complete() {
        let fixture = fixture();
        for text in [
            "",
            "  ",
            "/no/such/pl",
            "trash:///",
            "smb://nas/me",
            "file:///ho",
        ] {
            assert!(fixture.complete(text).is_empty(), "{text}");
        }
        assert!(fixture.complete("Doc.txt/x").is_empty());
    }

    #[test]
    fn parents() {
        let path = |text: &str| Location::Path(text.into());
        assert_eq!(path("/usr/share").parent(), Some(path("/usr")));
        assert_eq!(path("/usr").parent(), Some(path("/")));
        assert_eq!(path("/").parent(), None);
        for location in [
            Location::Trash,
            Location::Recent,
            Location::Network,
            Location::Tag("x".into()),
        ] {
            assert_eq!(location.parent(), None);
            assert_eq!(location.path(), None);
        }
        let search = Location::Search {
            root: "/usr".into(),
            query: "x".into(),
        };
        assert_eq!(search.parent(), Some(path("/usr")));
        assert_eq!(path("/usr").path(), Some(Path::new("/usr")));
    }

    #[test]
    fn titles() {
        let home = Path::new("/home/me");
        let title = |location: Location| location.title(home);
        assert_eq!(title(Location::Path("/home/me".into())), "Home");
        assert_eq!(title(Location::Path("/home/me/Music".into())), "Music");
        assert_eq!(title(Location::Path("/".into())), "File system");
        assert_eq!(title(Location::Trash), "Trash");
        assert_eq!(title(Location::Recent), "Recent");
        assert_eq!(title(Location::Network), "Network");
        assert_eq!(title(Location::Tag("red".into())), "red");
        assert_eq!(
            title(Location::Largest("/data/films".into())),
            "Largest files in films"
        );
        assert_eq!(
            Location::Largest("/data".into()).parent(),
            Some(Location::Path("/data".into()))
        );
        assert_eq!(
            title(Location::Search {
                root: "/".into(),
                query: "cat".into()
            }),
            "Search: cat"
        );
    }

    fn trail(path: &str, home: &str) -> Vec<(String, String)> {
        crumbs(Path::new(path), Path::new(home))
            .into_iter()
            .map(|crumb| (crumb.label, crumb.path.to_string_lossy().into_owned()))
            .collect()
    }

    #[test]
    fn crumbs_begin_at_home_or_at_the_root() {
        let pair = |label: &str, path: &str| (label.to_string(), path.to_string());
        assert_eq!(
            trail("/home/me/a/b c", "/home/me"),
            [
                pair("Home", "/home/me"),
                pair("a", "/home/me/a"),
                pair("b c", "/home/me/a/b c")
            ]
        );
        assert_eq!(trail("/home/me", "/home/me"), [pair("Home", "/home/me")]);
        assert_eq!(
            trail("/home/meg", "/home/me"),
            [
                pair("/", "/"),
                pair("home", "/home"),
                pair("meg", "/home/meg")
            ]
        );
        assert_eq!(trail("/", "/home/me"), [pair("/", "/")]);
        assert_eq!(trail("/usr", "/"), [pair("/", "/"), pair("usr", "/usr")]);
        assert_eq!(trail("/usr", ""), [pair("/", "/"), pair("usr", "/usr")]);
    }

    fn numbered(index: usize) -> Location {
        Location::Path(format!("/{index}").into())
    }

    #[test]
    fn history_moves_back_and_forward() {
        let mut history = History::new(numbered(0));
        assert_eq!(history.back(), None);
        assert_eq!(history.forward(), None);
        history.visit(numbered(1));
        history.visit(Location::Trash);
        assert_eq!(history.past(), [numbered(0), numbered(1)]);
        assert_eq!(history.back(), Some(&numbered(1)));
        assert_eq!(history.back(), Some(&numbered(0)));
        assert_eq!(history.back(), None);
        assert_eq!(history.current(), &numbered(0));
        assert_eq!(history.future(), [Location::Trash, numbered(1)]);
        assert_eq!(history.forward(), Some(&numbered(1)));
        assert_eq!(history.forward(), Some(&Location::Trash));
        assert_eq!(history.forward(), None);
    }

    #[test]
    fn visiting_clears_the_future_unless_nothing_changes() {
        let mut history = History::new(numbered(0));
        history.visit(numbered(1));
        history.back();
        history.visit(numbered(0));
        assert_eq!(history.future(), [numbered(1)]);
        assert!(history.past().is_empty());
        history.visit(numbered(2));
        assert!(history.future().is_empty());
        assert_eq!(history.past(), [numbered(0)]);
    }

    #[test]
    fn history_jumps_over_several_places_and_keeps_them() {
        let mut history = History::new(numbered(0));
        for index in 1..5 {
            history.visit(numbered(index));
        }
        assert!(history.jump(-3));
        assert_eq!(history.current(), &numbered(1));
        assert_eq!(history.past(), [numbered(0)]);
        assert_eq!(history.future(), [numbered(4), numbered(3), numbered(2)]);
        assert!(!history.jump(-2) && !history.jump(4) && !history.jump(0));
        assert!(!history.jump(isize::MIN));
        assert_eq!(history.current(), &numbered(1));
        assert!(history.jump(2));
        assert_eq!(history.current(), &numbered(3));
        assert_eq!(history.future(), [numbered(4)]);
        assert!(history.abandon());
        assert_eq!(history.current(), &numbered(2));
        assert_eq!(history.future(), [numbered(4)]);
        assert!(!History::new(numbered(0)).abandon());
    }

    #[test]
    fn history_is_limited() {
        let mut history = History::new(numbered(0));
        for index in 1..=250 {
            history.visit(numbered(index));
        }
        assert_eq!(history.past().len(), 100);
        assert_eq!(history.past()[0], numbered(150));
        let mut steps = 0;
        while history.back().is_some() {
            steps += 1;
        }
        assert_eq!(steps, 100);
        assert_eq!(history.current(), &numbered(150));
        while history.forward().is_some() {}
        assert_eq!(history.current(), &numbered(250));
        assert_eq!(history.past().len(), 100);
    }
}
