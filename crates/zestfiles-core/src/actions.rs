use crate::apps::paths::{require_folder, uri};
use crate::apps::terminal::no_terminal;
use crate::mime::{self, entity};
use crate::process::spawn_detached;
use crate::{Entry, Error, Result};
use globset::GlobBuilder;
use quick_xml::events::{BytesStart, Event};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::process::Command;

mod roles;
pub(crate) mod shell;

const LONGEST_ARGUMENT: usize = 100_000;
const LONGEST_COMMAND: usize = 1_500_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Action {
    pub name: String,
    pub command: String,
    pub icon: String,
    pub patterns: Vec<String>,
    pub mimes: Vec<String>,
    pub files: bool,
    pub folders: bool,
    pub background: bool,
    pub min: usize,
    pub max: Option<usize>,
    pub submenu: String,
    pub shortcut: String,
    pub terminal: bool,
}

impl Default for Action {
    fn default() -> Self {
        Self {
            name: String::new(),
            command: String::new(),
            icon: String::new(),
            patterns: Vec::new(),
            mimes: Vec::new(),
            files: true,
            folders: true,
            background: false,
            min: 1,
            max: None,
            submenu: String::new(),
            shortcut: String::new(),
            terminal: false,
        }
    }
}

enum NamePattern {
    Any,
    Glob(globset::GlobMatcher),
    Text(String),
}

impl NamePattern {
    fn new(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        if text == "*" {
            return Some(Self::Any);
        }
        Some(
            match GlobBuilder::new(text).case_insensitive(true).build() {
                Ok(glob) => Self::Glob(glob.compile_matcher()),
                Err(_) => Self::Text(text.to_lowercase()),
            },
        )
    }

    fn matches(&self, name: &str) -> bool {
        match self {
            Self::Any => true,
            Self::Glob(glob) => glob.is_match(name),
            Self::Text(text) => *text == name.to_lowercase(),
        }
    }
}

impl Action {
    pub fn applies(&self, selection: &[&Entry]) -> bool {
        if selection.is_empty() {
            return self.background;
        }
        if selection.len() < self.min || self.max.is_some_and(|max| selection.len() > max) {
            return false;
        }
        let kinds = selection.iter().all(|entry| {
            if entry.is_dir() {
                self.folders
            } else {
                self.files
            }
        });
        if !kinds {
            return false;
        }
        let patterns: Vec<NamePattern> = self
            .patterns
            .iter()
            .filter_map(|text| NamePattern::new(text))
            .collect();
        let named = patterns.is_empty()
            || selection
                .iter()
                .all(|entry| patterns.iter().any(|pattern| pattern.matches(&entry.name)));
        if !named {
            return false;
        }
        let mimes: Vec<&str> = self
            .mimes
            .iter()
            .map(|mime| mime.trim())
            .filter(|mime| !mime.is_empty())
            .collect();
        if mimes.is_empty() {
            return true;
        }
        let mut accepted: Vec<&str> = Vec::new();
        selection.iter().all(|entry| {
            let known = accepted.contains(&&*entry.mime);
            let fits = known || mimes.iter().any(|mime| mime::matches(&entry.mime, mime));
            if fits && !known {
                accepted.push(&entry.mime);
            }
            fits
        })
    }

    pub fn command_line(&self, folder: &Path, selection: &[&Entry]) -> Result<String> {
        if self.command.trim().is_empty() {
            return Err(Error::Invalid(if self.name.is_empty() {
                "The action has no command".into()
            } else {
                format!("The action {} has no command", self.name)
            }));
        }
        let paths: Vec<&Path> = if selection.is_empty() {
            vec![folder]
        } else {
            selection.iter().map(|entry| &*entry.path).collect()
        };
        let name = |path: &Path| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .as_bytes()
                .to_vec()
        };
        let bytes = |path: &Path| path.as_os_str().as_bytes().to_vec();
        let one = |value: Option<Vec<u8>>| Some(value.into_iter().collect::<Vec<_>>());
        let first = paths.first().copied();
        shell::expand(&self.command, &|code| match code {
            'f' => one(first.map(bytes)),
            'F' => Some(paths.iter().copied().map(bytes).collect()),
            'u' => one(first.map(|path| uri(path).into_bytes())),
            'U' => Some(paths.iter().map(|path| uri(path).into_bytes()).collect()),
            'n' => one(first.map(name)),
            'N' => Some(paths.iter().copied().map(name).collect()),
            'd' => Some(vec![bytes(folder)]),
            'D' => {
                let mut folders: Vec<Vec<u8>> = Vec::new();
                let mut seen = HashSet::new();
                for path in &paths {
                    let parent = if selection.is_empty() {
                        folder
                    } else {
                        path.parent().unwrap_or(folder)
                    };
                    if seen.insert(parent) {
                        folders.push(bytes(parent));
                    }
                }
                Some(folders)
            }
            _ => None,
        })
    }

    pub fn run(&self, folder: &Path, selection: &[&Entry], terminal: &[String]) -> Result<()> {
        let line = self.command_line(folder, selection)?;
        require_folder(folder)?;
        let mut argv = Vec::new();
        if self.terminal {
            if terminal.is_empty() {
                return Err(no_terminal());
            }
            argv.extend_from_slice(terminal);
        }
        argv.extend(shell_arguments(&line)?);
        let Some((program, arguments)) = argv.split_first() else {
            return Ok(());
        };
        spawn_detached(Command::new(program).args(arguments).current_dir(folder))
    }
}

fn shell_arguments(line: &str) -> Result<Vec<String>> {
    if line.len() > LONGEST_COMMAND {
        return Err(Error::Invalid(
            "Too many items are selected for this action".into(),
        ));
    }
    let mut argv = vec!["sh".to_string(), "-c".to_string()];
    if line.len() <= LONGEST_ARGUMENT {
        argv.push(line.to_string());
        return Ok(argv);
    }
    let mut parts = Vec::new();
    let mut rest = line;
    while !rest.is_empty() {
        let mut end = rest.len().min(LONGEST_ARGUMENT);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        let (part, next) = rest.split_at(end);
        parts.push(part.to_string());
        rest = next;
    }
    let joined: String = (1..=parts.len())
        .map(|index| format!("${{{index}}}"))
        .collect();
    argv.push(format!("eval \"{joined}\""));
    argv.push("sh".to_string());
    argv.extend(parts);
    Ok(argv)
}

#[derive(Default)]
struct ThunarAction {
    name: String,
    command: String,
    icon: String,
    patterns: String,
    range: String,
    submenu: String,
    directories: bool,
    audio: bool,
    image: bool,
    text: bool,
    video: bool,
    other: bool,
}

impl ThunarAction {
    fn flag(&mut self, tag: &str) {
        match tag {
            "directories" => self.directories = true,
            "audio-files" => self.audio = true,
            "image-files" => self.image = true,
            "text-files" => self.text = true,
            "video-files" => self.video = true,
            "other-files" => self.other = true,
            _ => {}
        }
    }

    fn field(&mut self, tag: &str) -> Option<&mut String> {
        match tag {
            "name" => Some(&mut self.name),
            "command" => Some(&mut self.command),
            "icon" => Some(&mut self.icon),
            "patterns" => Some(&mut self.patterns),
            "range" => Some(&mut self.range),
            "submenu" => Some(&mut self.submenu),
            _ => None,
        }
    }

    fn convert(self) -> Option<Action> {
        let command = self.command.trim().to_string();
        if command.is_empty() {
            return None;
        }
        let kinds = [
            (self.audio, "audio/*"),
            (self.image, "image/*"),
            (self.text, "text/*"),
            (self.video, "video/*"),
        ];
        let files = self.other || kinds.iter().any(|(set, _)| *set);
        let mut mimes = Vec::new();
        if files && !self.other {
            mimes.extend(
                kinds
                    .iter()
                    .filter(|(set, _)| *set)
                    .map(|(_, mime)| mime.to_string()),
            );
            if self.directories {
                mimes.push("inode/directory".to_string());
            }
        }
        let patterns: Vec<String> = self
            .patterns
            .split(';')
            .map(str::trim)
            .filter(|pattern| !pattern.is_empty())
            .map(str::to_string)
            .collect();
        let (min, max) = range(&self.range);
        let any_name = patterns.is_empty() || patterns.iter().any(|pattern| pattern == "*");
        let name = self.name.trim();
        Some(Action {
            name: if name.is_empty() {
                command.clone()
            } else {
                name.to_string()
            },
            command,
            icon: self.icon.trim().to_string(),
            patterns,
            mimes,
            files,
            folders: self.directories,
            background: self.directories && any_name && min <= 1,
            min,
            max,
            submenu: self.submenu.trim().to_string(),
            shortcut: String::new(),
            terminal: false,
        })
    }
}

fn range(text: &str) -> (usize, Option<usize>) {
    let number = |text: &str| text.trim().parse::<usize>().ok().filter(|value| *value > 0);
    let (min, max) = match text.split_once('-') {
        Some((min, max)) => (number(min), number(max)),
        None => (number(text), number(text)),
    };
    let min = min.unwrap_or(1);
    (min, max.filter(|max| *max >= min))
}

pub fn import_thunar(xml: &str) -> Result<Vec<Action>> {
    let invalid = || Error::Invalid("The file is not a list of Thunar actions".into());
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut actions = Vec::new();
    let mut current: Option<ThunarAction> = None;
    let mut open: Option<(String, String)> = None;
    let mut path: Vec<String> = Vec::new();
    let mut known = false;
    loop {
        match reader.read_event().map_err(|_| invalid())? {
            Event::Start(start) => {
                let tag = tag(&start);
                match path.len() {
                    0 if tag == "actions" => known = true,
                    0 => return Err(invalid()),
                    1 if tag == "action" => current = Some(ThunarAction::default()),
                    2 => {
                        if let Some(action) = current.as_mut() {
                            action.flag(&tag);
                        }
                        open = (!translated(&start)).then(|| (tag.clone(), String::new()));
                    }
                    _ => {}
                }
                path.push(tag);
            }
            Event::Empty(start) => match path.len() {
                0 if tag(&start) == "actions" => known = true,
                0 => return Err(invalid()),
                2 => {
                    if let Some(action) = current.as_mut() {
                        action.flag(&tag(&start));
                    }
                }
                _ => {}
            },
            Event::Text(part) => {
                if let Some((_, text)) = open.as_mut() {
                    text.push_str(&part.xml10_content());
                }
            }
            Event::CData(part) => {
                if let Some((_, text)) = open.as_mut() {
                    text.push_str(&part.xml10_content());
                }
            }
            Event::GeneralRef(part) => {
                if let Some((_, text)) = open.as_mut() {
                    text.push_str(&entity(&part));
                }
            }
            Event::End(_) => {
                path.pop();
                match path.len() {
                    2 => {
                        if let Some((tag, text)) = open.take()
                            && let Some(field) =
                                current.as_mut().and_then(|action| action.field(&tag))
                        {
                            *field = text;
                        }
                    }
                    1 => actions.extend(current.take().and_then(ThunarAction::convert)),
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if known && path.is_empty() {
        Ok(actions)
    } else {
        Err(invalid())
    }
}

fn tag(start: &BytesStart<'_>) -> String {
    start.local_name().as_ref().to_string()
}

fn translated(start: &BytesStart<'_>) -> bool {
    start
        .attributes()
        .flatten()
        .any(|attribute| attribute.key.as_ref() == "xml:lang")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;
    use std::fs;
    use std::os::unix::ffi::OsStringExt;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};
    use tempfile::tempdir;

    fn entry(path: impl Into<PathBuf>, kind: Kind, mime: &str) -> Entry {
        let path = path.into();
        Entry {
            name: crate::entry::display_name(&path),
            path,
            kind,
            link_target: None,
            hidden: false,
            size: 0,
            modified: None,
            accessed: None,
            created: None,
            mode: 0o644,
            uid: 0,
            gid: 0,
            device: 0,
            inode: 0,
            links: 1,
            mime: mime.into(),
        }
    }

    fn file(path: &str) -> Entry {
        entry(path, Kind::File, "application/octet-stream")
    }

    fn folder(path: &str) -> Entry {
        entry(path, Kind::Directory, "inode/directory")
    }

    fn action(command: &str) -> Action {
        Action {
            name: "Test".into(),
            command: command.into(),
            ..Action::default()
        }
    }

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|text| text.to_string()).collect()
    }

    fn wait_for(path: &Path) -> Vec<u8> {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(20) {
            if let Ok(bytes) = fs::read(path)
                && bytes.ends_with(b"end\n")
            {
                return bytes;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{} was not written", path.display());
    }

    #[test]
    fn missing_settings_have_defaults() {
        let action: Action = toml::from_str("name = \"A\"\ncommand = \"x\"").unwrap();
        assert_eq!(
            action,
            Action {
                name: "A".into(),
                command: "x".into(),
                ..Action::default()
            }
        );
        assert!(action.files && action.folders && !action.background && !action.terminal);
        assert_eq!((action.min, action.max), (1, None));
        let text = toml::to_string(&action).unwrap();
        assert_eq!(toml::from_str::<Action>(&text).unwrap(), action);
    }

    #[test]
    fn the_number_of_items_is_limited() {
        let (a, b, c) = (file("/a"), file("/b"), file("/c"));
        let limited = Action {
            min: 2,
            max: Some(2),
            ..action("x")
        };
        assert!(!limited.applies(&[&a]));
        assert!(limited.applies(&[&a, &b]));
        assert!(!limited.applies(&[&a, &b, &c]));
        assert!(action("x").applies(&[&a, &b, &c]));
    }

    #[test]
    fn an_empty_selection_needs_a_background_action() {
        assert!(!action("x").applies(&[]));
        let zero = Action {
            min: 0,
            ..action("x")
        };
        assert!(!zero.applies(&[]));
        let background = Action {
            background: true,
            files: false,
            min: 3,
            patterns: strings(&["*.png"]),
            ..action("x")
        };
        assert!(background.applies(&[]));
        assert!(!background.applies(&[&file("/a.png")]));
    }

    #[test]
    fn files_and_folders_are_told_apart() {
        let (a, dir) = (file("/a"), folder("/d"));
        let files = Action {
            folders: false,
            ..action("x")
        };
        let folders = Action {
            files: false,
            ..action("x")
        };
        assert!(files.applies(&[&a]) && !files.applies(&[&dir]) && !files.applies(&[&a, &dir]));
        assert!(folders.applies(&[&dir]) && !folders.applies(&[&a]));
        assert!(!folders.applies(&[&a, &dir]));
        assert!(action("x").applies(&[&a, &dir]));
        for kind in [
            Kind::Fifo,
            Kind::Socket,
            Kind::CharDevice,
            Kind::BlockDevice,
            Kind::BrokenLink,
        ] {
            let special = entry("/s", kind, "inode/fifo");
            assert!(files.applies(&[&special]) && !folders.applies(&[&special]));
        }
    }

    #[test]
    fn names_match_at_least_one_pattern() {
        let images = Action {
            patterns: strings(&["*.png", " *.JPG ", "", "[broken", "x{1,2}"]),
            ..action("x")
        };
        assert!(images.applies(&[&file("/a.PNG"), &file("/b.jpg")]));
        assert!(!images.applies(&[&file("/a.png"), &file("/b.txt")]));
        assert!(images.applies(&[&file("/[BROKEN")]));
        assert!(images.applies(&[&file("/x2")]));
        assert!(images.applies(&[&file("/two\nlines.png")]));
        assert!(images.applies(&[&file("/.png")]));
        let raw = entry(
            PathBuf::from(std::ffi::OsString::from_vec(b"/\xff.png".to_vec())),
            Kind::File,
            "image/png",
        );
        assert!(images.applies(&[&raw]));
        let blank = Action {
            patterns: strings(&["", "  "]),
            ..action("x")
        };
        assert!(blank.applies(&[&file("/anything")]));
        let all = Action {
            patterns: strings(&["*.png", "*"]),
            ..action("x")
        };
        assert!(all.applies(&[&file("/anything")]));
    }

    #[test]
    fn types_match_at_least_one_type() {
        let images = Action {
            mimes: strings(&["image/*", "application/pdf", " "]),
            ..action("x")
        };
        let png = entry("/a", Kind::File, "image/png");
        let pdf = entry("/b", Kind::File, "application/pdf");
        let zip = entry("/c", Kind::File, "application/zip");
        assert!(images.applies(&[&png, &pdf, &png]));
        assert!(!images.applies(&[&png, &zip]));
        assert!(!images.applies(&[&folder("/d")]));
        let named = Action {
            patterns: strings(&["*.png"]),
            ..images
        };
        assert!(!named.applies(&[&png]));
        assert!(named.applies(&[&entry("/a.png", Kind::File, "image/png")]));
    }

    #[test]
    fn placeholders_are_filled_in() {
        let (a, b, c) = (file("/one/a b"), file("/one/c"), file("/two/d"));
        let line = |command: &str| {
            action(command)
                .command_line(Path::new("/here"), &[&a, &b, &c])
                .unwrap()
        };
        assert_eq!(line("x %f"), "x '/one/a b'");
        assert_eq!(line("x %F"), "x '/one/a b' '/one/c' '/two/d'");
        assert_eq!(line("x %d"), "x '/here'");
        assert_eq!(line("x %D"), "x '/one' '/two'");
        assert_eq!(line("x %n"), "x 'a b'");
        assert_eq!(line("x %N"), "x 'a b' 'c' 'd'");
        assert_eq!(line("x %u"), "x 'file:///one/a%20b'");
        assert_eq!(
            line("x %U"),
            "x 'file:///one/a%20b' 'file:///one/c' 'file:///two/d'"
        );
        assert_eq!(line("x 50%% %x"), "x 50% %x");
        assert_eq!(line("x"), "x");
    }

    #[test]
    fn an_empty_selection_stands_for_the_folder() {
        let line = |command: &str, folder: &str| {
            action(command)
                .command_line(Path::new(folder), &[])
                .unwrap()
        };
        assert_eq!(line("x %f %F", "/a/b"), "x '/a/b' '/a/b'");
        assert_eq!(line("x %d %D", "/a/b"), "x '/a/b' '/a/b'");
        assert_eq!(line("x %n %N", "/a/b"), "x 'b' 'b'");
        assert_eq!(line("x %u %U", "/a/b"), "x 'file:///a/b' 'file:///a/b'");
        assert_eq!(line("x %n %D", "/"), "x '/' '/'");
    }

    #[test]
    fn actions_without_a_command_fail() {
        let error = action(" \n").command_line(Path::new("/"), &[]).unwrap_err();
        assert_eq!(error.to_string(), "The action Test has no command");
        assert!(Action::default().command_line(Path::new("/"), &[]).is_err());
    }

    #[test]
    fn running_uses_the_folder_and_keeps_names_intact() {
        let root = tempdir().unwrap();
        let folder = root.path().join("a 'b'");
        fs::create_dir(&folder).unwrap();
        let name = std::ffi::OsString::from_vec(b"-x $(touch pwned) \"q\" \xff".to_vec());
        let item = entry(folder.join(&name), Kind::File, "text/plain");
        action("{ pwd; printf '%s\\n' %n \"%n\"; echo end; } > out")
            .run(&folder, &[&item], &[])
            .unwrap();
        let written = wait_for(&folder.join("out"));
        let mut expected = folder.as_os_str().as_bytes().to_vec();
        for _ in 0..2 {
            expected.extend(b"\n./");
            expected.extend(name.as_bytes());
        }
        expected.extend(b"\nend\n");
        assert_eq!(written, expected);
        assert!(!folder.join("pwned").exists());
    }

    #[test]
    fn terminal_actions_run_through_the_terminal() {
        let root = tempdir().unwrap();
        let run = Action {
            terminal: true,
            ..action("{ echo \"$WRAPPED\"; echo end; } > out")
        };
        let terminal = strings(&["env", "WRAPPED=yes"]);
        run.run(root.path(), &[], &terminal).unwrap();
        assert_eq!(wait_for(&root.path().join("out")), b"yes\nend\n");
        let error = run.run(root.path(), &[], &[]).unwrap_err();
        assert_eq!(error.to_string(), "No terminal was found");
    }

    #[test]
    fn running_in_a_missing_folder_names_the_folder() {
        let error = action("true")
            .run(Path::new("/definitely/missing"), &[], &[])
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "/definitely/missing: no such file or folder"
        );
    }

    #[test]
    fn long_commands_are_split_over_several_arguments() {
        assert_eq!(shell_arguments("ls").unwrap(), ["sh", "-c", "ls"]);
        let root = tempdir().unwrap();
        let items: Vec<Entry> = (0..2500)
            .map(|index| file(&format!("/{}/\u{e9} {index}", "x".repeat(90))))
            .collect();
        let selection: Vec<&Entry> = items.iter().collect();
        action("set -- %F; { echo $#; for last; do :; done; echo \"$last\"; echo end; } > out")
            .run(root.path(), &selection, &[])
            .unwrap();
        let expected = format!("2500\n{}\nend\n", items[2499].path.display());
        assert_eq!(wait_for(&root.path().join("out")), expected.as_bytes());
        assert!(shell_arguments(&"x".repeat(LONGEST_COMMAND + 1)).is_err());
    }

    #[test]
    fn thunar_actions_are_imported() {
        let actions = import_thunar(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE actions [<!ELEMENT actions (action)+>]>
<!-- note -->
<actions>
<action>
	<icon>utilities-terminal</icon>
	<name>Open Terminal Here</name>
	<name xml:lang="de">Terminal</name>
	<submenu></submenu>
	<unique-id>1</unique-id>
	<command>kitty --directory %f</command>
	<description>Text</description>
	<range></range>
	<patterns>*</patterns>
	<startup-notify/>
	<directories/>
</action>
<action>
	<icon></icon>
	<name>Resize &amp; <![CDATA[<convert>]]> &#33;</name>
	<submenu>Images</submenu>
	<command>convert %F &quot;%d/out.png&quot; &gt; log</command>
	<range>1-3</range>
	<patterns>*.png; *.jpg;;</patterns>
	<image-files/>
	<video-files></video-files>
</action>
</actions>"#,
        )
        .unwrap();
        assert_eq!(
            actions,
            [
                Action {
                    name: "Open Terminal Here".into(),
                    command: "kitty --directory %f".into(),
                    icon: "utilities-terminal".into(),
                    patterns: strings(&["*"]),
                    files: false,
                    folders: true,
                    background: true,
                    ..Action::default()
                },
                Action {
                    name: "Resize & <convert> !".into(),
                    command: "convert %F \"%d/out.png\" > log".into(),
                    patterns: strings(&["*.png", "*.jpg"]),
                    mimes: strings(&["image/*", "video/*"]),
                    folders: false,
                    max: Some(3),
                    submenu: "Images".into(),
                    ..Action::default()
                },
            ]
        );
    }

    fn import(body: &str) -> Action {
        let xml =
            format!("<actions><action><name>A</name><command>x</command>{body}</action></actions>");
        import_thunar(&xml).unwrap().remove(0)
    }

    #[test]
    fn thunar_flags_choose_files_and_types() {
        for (flag, mime) in [
            ("audio-files", "audio/*"),
            ("image-files", "image/*"),
            ("text-files", "text/*"),
            ("video-files", "video/*"),
        ] {
            let action = import(&format!("<{flag}/>"));
            assert_eq!(action.mimes, [mime]);
            assert!(action.files && !action.folders && !action.background);
        }
        let other = import("<other-files/><text-files/>");
        assert!(other.files && !other.folders && other.mimes.is_empty());
        let both = import("<directories/><image-files/>");
        assert!(both.files && both.folders);
        assert_eq!(both.mimes, ["image/*", "inode/directory"]);
        let png = entry("/a.png", Kind::File, "image/png");
        assert!(both.applies(&[&png, &folder("/d")]));
        assert!(!both.applies(&[&file("/a")]));
        let none = import("");
        assert!(!none.files && !none.folders && !none.background);
    }

    #[test]
    fn thunar_background_needs_folders_any_name_and_one_item() {
        assert!(import("<directories/>").background);
        assert!(import("<directories/><patterns>*.x;*</patterns>").background);
        assert!(!import("<directories/><patterns>*.x</patterns>").background);
        assert!(!import("<directories/><range>2-4</range>").background);
        assert!(!import("<other-files/>").background);
    }

    #[test]
    fn thunar_ranges() {
        for (text, expected) in [
            ("", (1, None)),
            ("*", (1, None)),
            ("1-3", (1, Some(3))),
            (" 2 - 5 ", (2, Some(5))),
            ("4", (4, Some(4))),
            ("2-", (2, None)),
            ("2-*", (2, None)),
            ("-3", (1, Some(3))),
            ("5-2", (5, None)),
            ("0", (1, None)),
            ("some", (1, None)),
        ] {
            assert_eq!(range(text), expected, "{text:?}");
        }
    }

    #[test]
    fn thunar_files_may_be_empty_or_incomplete() {
        assert!(import_thunar("<actions/>").unwrap().is_empty());
        assert!(import_thunar("<actions></actions>").unwrap().is_empty());
        let unnamed = "<actions><action><command>run</command></action>\
                       <action><name>Nothing</name></action></actions>";
        let actions = import_thunar(unnamed).unwrap();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].name, "run");
        for broken in [
            "",
            "text",
            "<other/>",
            "<other></other>",
            "<actions><action>",
            "<actions><action></actions>",
            "{}",
        ] {
            let error = import_thunar(broken).unwrap_err();
            assert_eq!(
                error.to_string(),
                "The file is not a list of Thunar actions",
                "{broken:?}"
            );
        }
    }
}
