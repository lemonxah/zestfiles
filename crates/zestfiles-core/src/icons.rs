use crate::{Control, places, process, thumbs};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fmt;
use std::fs;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::{Duration, SystemTime};

const LAST: &str = "hicolor";
const AUTO: &str = "auto";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fit {
    Fixed,
    Scalable,
    Threshold,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Folder {
    path: String,
    size: u32,
    min: u32,
    max: u32,
    threshold: u32,
    scale: u32,
    fit: Fit,
}

impl Folder {
    fn matches(&self, size: u32) -> bool {
        self.scale == 1
            && match self.fit {
                Fit::Fixed => self.size == size,
                Fit::Scalable => (self.min..=self.max).contains(&size),
                Fit::Threshold => self.size.abs_diff(size) <= self.threshold,
            }
    }

    fn distance(&self, size: u32) -> u32 {
        let scaled = |value: u32| value.saturating_mul(self.scale);
        match self.fit {
            Fit::Fixed => scaled(self.size).abs_diff(size),
            Fit::Scalable => {
                if size < scaled(self.min) {
                    scaled(self.min) - size
                } else {
                    size.saturating_sub(scaled(self.max))
                }
            }
            Fit::Threshold => {
                if size < scaled(self.size.saturating_sub(self.threshold)) {
                    scaled(self.min).abs_diff(size)
                } else if size > scaled(self.size.saturating_add(self.threshold)) {
                    scaled(self.max).abs_diff(size)
                } else {
                    0
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Description {
    inherits: Vec<String>,
    folders: Vec<Folder>,
}

pub(crate) fn groups(text: &str) -> HashMap<&str, HashMap<&str, &str>> {
    let mut groups: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
    let mut current = None;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            groups.entry(name).or_default();
            current = Some(name);
        } else if let (Some(group), Some((key, value))) = (current, line.split_once('='))
            && let Some(values) = groups.get_mut(group)
        {
            values.entry(key.trim()).or_insert(value.trim());
        }
    }
    groups
}

fn items(text: &str) -> impl Iterator<Item = &str> {
    text.trim_matches('"')
        .split([',', ';'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
}

fn parse_description(text: &str) -> Description {
    let groups = groups(text);
    let Some(main) = groups.get("Icon Theme") else {
        return Description::default();
    };
    let list = |key: &str| items(main.get(key).copied().unwrap_or_default());
    let mut seen = HashSet::new();
    let folders = list("Directories")
        .chain(list("ScaledDirectories"))
        .filter(|path| !path.starts_with('/') && seen.insert(*path))
        .filter_map(|path| {
            let values = groups.get(path)?;
            let number = |key: &str| values.get(key).and_then(|value| value.parse::<u32>().ok());
            let size = number("Size")?;
            Some(Folder {
                path: path.to_string(),
                size,
                min: number("MinSize").unwrap_or(size),
                max: number("MaxSize").unwrap_or(size),
                threshold: number("Threshold").unwrap_or(2),
                scale: number("Scale").unwrap_or(1).max(1),
                fit: match values.get("Type").copied() {
                    Some("Fixed") => Fit::Fixed,
                    Some("Scalable") => Fit::Scalable,
                    _ => Fit::Threshold,
                },
            })
        })
        .collect();
    Description {
        inherits: list("Inherits").map(str::to_string).collect(),
        folders,
    }
}

fn read_text(path: &Path) -> Option<String> {
    fs::read(path)
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

fn is_theme_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && name != "." && name != ".."
}

fn describe(name: &str, roots: &[PathBuf]) -> Option<Description> {
    if !is_theme_name(name) {
        return None;
    }
    roots
        .iter()
        .find_map(|root| read_text(&root.join(name).join("index.theme")))
        .map(|text| parse_description(&text))
}

fn chain(name: &str, roots: &[PathBuf]) -> Vec<(String, Description)> {
    let mut found = Vec::new();
    let mut seen = HashSet::from([LAST.to_string()]);
    let mut waiting = vec![name.to_string()];
    while let Some(name) = waiting.pop() {
        if !seen.insert(name.clone()) {
            continue;
        }
        if let Some(description) = describe(&name, roots) {
            waiting.extend(description.inherits.iter().rev().cloned());
            found.push((name, description));
        }
    }
    if let Some(description) = describe(LAST, roots) {
        found.push((LAST.to_string(), description));
    }
    found
}

#[derive(Clone, Copy)]
struct Spot {
    listing: u32,
    svg: bool,
}

struct Listing {
    path: PathBuf,
    folders: Vec<usize>,
}

#[derive(Default)]
struct Names {
    listings: Vec<Listing>,
    spots: HashMap<Box<str>, Vec<Spot>>,
}

impl Names {
    fn read(folders: &[Folder], places: &[PathBuf]) -> Self {
        let mut names = Self::default();
        let mut known: HashMap<PathBuf, usize> = HashMap::new();
        for (number, folder) in folders.iter().enumerate() {
            for place in places {
                let Ok(path) = fs::canonicalize(place.join(&folder.path)) else {
                    continue;
                };
                match known.get(&path) {
                    Some(listing) => names.listings[*listing].folders.push(number),
                    None => {
                        known.insert(path.clone(), names.listings.len());
                        names.add(path, number);
                    }
                }
            }
        }
        names
    }

    fn add(&mut self, path: PathBuf, folder: usize) {
        let listing = self.listings.len() as u32;
        for item in fs::read_dir(&path).into_iter().flatten().flatten() {
            let name = item.file_name();
            let Some((stem, svg)) = name.to_str().and_then(split_name) else {
                continue;
            };
            let spot = Spot { listing, svg };
            match self.spots.get_mut(stem) {
                Some(spots) => spots.push(spot),
                None => {
                    self.spots.insert(stem.into(), vec![spot]);
                }
            }
        }
        self.listings.push(Listing {
            path,
            folders: vec![folder],
        });
    }

    fn find(&self, name: &str, size: u32, folders: &[Folder]) -> Option<PathBuf> {
        let mut choices: Vec<_> = self
            .spots
            .get(name)?
            .iter()
            .filter_map(|spot| {
                let listing = &self.listings[spot.listing as usize];
                let rank = listing
                    .folders
                    .iter()
                    .map(|number| {
                        let folder = &folders[*number];
                        let nominal = folder.size.saturating_mul(folder.scale);
                        (
                            !folder.matches(size),
                            folder.distance(size),
                            !spot.svg,
                            nominal.abs_diff(size),
                            *number,
                        )
                    })
                    .min()?;
                Some((rank, spot, listing))
            })
            .collect();
        choices.sort_unstable_by_key(|(rank, spot, _)| (*rank, spot.listing));
        choices
            .into_iter()
            .find_map(|(_, spot, listing)| real_file(&listing.path.join(file_name(name, spot.svg))))
    }
}

fn split_name(name: &str) -> Option<(&str, bool)> {
    if let Some(stem) = name.strip_suffix(".svg") {
        Some((stem, true))
    } else {
        Some((name.strip_suffix(".png")?, false))
    }
    .filter(|(stem, _)| !stem.is_empty())
}

fn file_name(name: &str, svg: bool) -> String {
    format!("{name}.{}", if svg { "svg" } else { "png" })
}

fn real_file(path: &Path) -> Option<PathBuf> {
    fs::canonicalize(path).ok().filter(|path| path.is_file())
}

struct Layer {
    name: String,
    folders: Vec<Folder>,
    places: Vec<PathBuf>,
    names: OnceLock<Names>,
}

impl Layer {
    fn names(&self) -> &Names {
        self.names
            .get_or_init(|| Names::read(&self.folders, &self.places))
    }

    fn find(&self, name: &str, size: u32) -> Option<PathBuf> {
        self.names().find(name, size, &self.folders)
    }
}

type Found = HashMap<u32, HashMap<Box<str>, Option<PathBuf>>>;

pub struct IconTheme {
    pub name: String,
    layers: Vec<Layer>,
    roots: Vec<PathBuf>,
    loose: OnceLock<HashMap<Box<str>, PathBuf>>,
    found: RwLock<Found>,
}

impl fmt::Debug for IconTheme {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("IconTheme")
            .field("name", &self.name)
            .field("chain", &self.chain())
            .field("roots", &self.roots)
            .finish_non_exhaustive()
    }
}

impl IconTheme {
    pub fn load(name: &str) -> Self {
        Self::load_from(&resolve(name), &system_roots())
    }

    pub fn load_from(name: &str, roots: &[PathBuf]) -> Self {
        let layers = chain(name, roots)
            .into_iter()
            .map(|(name, description)| Layer {
                places: roots
                    .iter()
                    .map(|root| root.join(&name))
                    .filter(|path| path.is_dir())
                    .collect(),
                name,
                folders: description.folders,
                names: OnceLock::new(),
            })
            .collect();
        Self {
            name: name.into(),
            layers,
            roots: roots.to_vec(),
            loose: OnceLock::new(),
            found: RwLock::default(),
        }
    }

    pub fn chain(&self) -> Vec<&str> {
        self.layers
            .iter()
            .map(|layer| layer.name.as_str())
            .collect()
    }

    pub fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .layers
            .iter()
            .flat_map(|layer| layer.names().spots.keys())
            .map(|name| name.to_string())
            .collect();
        names.sort_unstable();
        names.dedup();
        names
    }

    pub fn find(&self, names: &[&str], size: u32) -> Option<PathBuf> {
        names.iter().find_map(|name| self.find_one(name, size))
    }

    fn find_one(&self, name: &str, size: u32) -> Option<PathBuf> {
        if name.starts_with('/') {
            return real_file(Path::new(name));
        }
        if !is_theme_name(name) {
            return None;
        }
        let known = self.found.read().unwrap_or_else(PoisonError::into_inner);
        if let Some(path) = known.get(&size).and_then(|names| names.get(name)) {
            return path.clone();
        }
        drop(known);
        let path = self.look_up(name, size).or_else(|| {
            let stem = [".svg", ".png", ".xpm"]
                .iter()
                .find_map(|ending| name.strip_suffix(ending))?;
            self.look_up(stem, size)
        });
        self.found
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(size)
            .or_default()
            .insert(name.into(), path.clone());
        path
    }

    fn look_up(&self, name: &str, size: u32) -> Option<PathBuf> {
        self.layers
            .iter()
            .find_map(|layer| layer.find(name, size))
            .or_else(|| {
                self.loose
                    .get_or_init(|| read_loose(&self.roots))
                    .get(name)
                    .and_then(|path| real_file(path))
            })
    }
}

fn read_loose(roots: &[PathBuf]) -> HashMap<Box<str>, PathBuf> {
    let mut found = HashMap::new();
    for root in roots {
        let mut here: HashMap<Box<str>, bool> = HashMap::new();
        for item in fs::read_dir(root).into_iter().flatten().flatten() {
            if let Some((stem, svg)) = item.file_name().to_str().and_then(split_name) {
                *here.entry(stem.into()).or_default() |= svg;
            }
        }
        for (stem, svg) in here {
            let path = root.join(file_name(&stem, svg));
            found.entry(stem).or_insert(path);
        }
    }
    found
}

fn resolve(name: &str) -> String {
    if name.is_empty() || name == AUTO {
        system_theme_name()
    } else {
        name.to_string()
    }
}

fn user_roots() -> Vec<PathBuf> {
    vec![
        places::home().join(".icons"),
        places::data_dir().join("icons"),
    ]
}

fn system_roots() -> Vec<PathBuf> {
    let mut roots = user_roots();
    roots.extend(
        places::system_data_dirs()
            .iter()
            .map(|folder| folder.join("icons")),
    );
    roots.push("/usr/share/pixmaps".into());
    let mut seen = HashSet::new();
    roots.retain(|root| seen.insert(root.clone()));
    roots
}

fn gtk_files(config: &Path) -> [PathBuf; 2] {
    [
        config.join("gtk-3.0/settings.ini"),
        config.join("gtk-4.0/settings.ini"),
    ]
}

pub fn system_theme_name() -> String {
    let asked = process::find_program("gsettings").and_then(|program| {
        thumbs::run_within(
            Command::new(program).args(["get", "org.gnome.desktop.interface", "icon-theme"]),
            &Control::default(),
            Duration::from_secs(3),
        )
        .ok()
    });
    theme_name_from(
        asked.map(|output| output.stdout_text()).as_deref(),
        &gtk_files(&places::config_dir()),
    )
}

pub fn theme_name_from(gsettings: Option<&str>, gtk_files: &[PathBuf]) -> String {
    gsettings
        .and_then(parse_gsettings)
        .or_else(|| {
            gtk_files
                .iter()
                .filter_map(|file| read_text(file))
                .find_map(|text| parse_gtk_settings(&text))
        })
        .unwrap_or_else(|| LAST.into())
}

fn unquote(text: &str) -> &str {
    let text = text.trim();
    ['\'', '"']
        .iter()
        .find_map(|quote| text.strip_prefix(*quote)?.strip_suffix(*quote))
        .unwrap_or(text)
        .trim()
}

pub fn parse_gsettings(text: &str) -> Option<String> {
    Some(unquote(text))
        .filter(|name| is_theme_name(name))
        .map(str::to_string)
}

pub fn parse_gtk_settings(text: &str) -> Option<String> {
    groups(text)
        .get("Settings")?
        .get("gtk-icon-theme-name")
        .and_then(|value| parse_gsettings(value))
}

pub fn installed() -> Vec<String> {
    installed_in(&system_roots())
}

pub fn installed_in(roots: &[PathBuf]) -> Vec<String> {
    let mut names = HashSet::new();
    let mut themes = Vec::new();
    for root in roots {
        for item in fs::read_dir(root).into_iter().flatten().flatten() {
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            let Some(text) = read_text(&item.path().join("index.theme")) else {
                continue;
            };
            if names.insert(name.clone()) && has_icons(&text) {
                themes.push(name);
            }
        }
    }
    themes.sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
    themes
}

fn has_icons(text: &str) -> bool {
    let groups = groups(text);
    let Some(main) = groups.get("Icon Theme") else {
        return false;
    };
    ["Directories", "ScaledDirectories"]
        .iter()
        .filter_map(|key| main.get(key))
        .flat_map(|value| items(value))
        .any(|folder| folder != "cursors")
}

pub fn watch_paths(name: &str) -> Vec<PathBuf> {
    watch_paths_in(
        &resolve(name),
        &user_roots(),
        &system_roots(),
        &places::config_dir(),
    )
}

pub fn watch_paths_in(
    name: &str,
    user_roots: &[PathBuf],
    roots: &[PathBuf],
    config: &Path,
) -> Vec<PathBuf> {
    let themes = chain(name, roots);
    let mut paths = user_roots.to_vec();
    for root in user_roots {
        paths.extend(
            themes
                .iter()
                .map(|(theme, _)| root.join(theme))
                .filter(|path| path.is_dir()),
        );
    }
    paths.extend(gtk_files(config));
    paths.push(config.join("dconf/user"));
    paths
}

type UserDirs = Vec<(String, PathBuf)>;

fn default_user_dirs(home: &Path) -> UserDirs {
    [
        ("DESKTOP", "Desktop"),
        ("DOWNLOAD", "Downloads"),
        ("TEMPLATES", "Templates"),
        ("PUBLICSHARE", "Public"),
        ("DOCUMENTS", "Documents"),
        ("MUSIC", "Music"),
        ("PICTURES", "Pictures"),
        ("VIDEOS", "Videos"),
    ]
    .iter()
    .map(|(key, name)| (key.to_string(), home.join(name)))
    .collect()
}

fn parse_user_dirs(text: &[u8], home: &Path) -> UserDirs {
    text.split(|byte| *byte == b'\n')
        .filter_map(|line| {
            let line = line.trim_ascii().strip_prefix(b"XDG_")?;
            let split = line.iter().position(|byte| *byte == b'=')?;
            let key = std::str::from_utf8(&line[..split])
                .ok()?
                .trim()
                .strip_suffix("_DIR")?;
            let mut value = Vec::new();
            let mut bytes = line[split + 1..].trim_ascii().strip_prefix(b"\"")?.iter();
            loop {
                match bytes.next()? {
                    b'"' => break,
                    b'\\' => value.push(*bytes.next()?),
                    byte => value.push(*byte),
                }
            }
            let path = match value.strip_prefix(b"$HOME") {
                Some(rest) if rest.is_empty() || rest.starts_with(b"/") => {
                    let start = rest
                        .iter()
                        .position(|byte| *byte != b'/')
                        .unwrap_or(rest.len());
                    home.join(OsString::from_vec(rest[start..].to_vec()))
                }
                _ => PathBuf::from(OsString::from_vec(value)),
            };
            path.is_absolute().then(|| (key.to_string(), path))
        })
        .collect()
}

fn user_dirs(file: &Path, home: &Path) -> Arc<UserDirs> {
    type Known = (PathBuf, PathBuf, Option<SystemTime>, Arc<UserDirs>);
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let modified = fs::metadata(file)
        .and_then(|metadata| metadata.modified())
        .ok();
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((from, base, time, dirs)) = known.as_ref()
        && (from.as_path(), base.as_path(), *time) == (file, home, modified)
    {
        return dirs.clone();
    }
    let dirs = Arc::new(match fs::read(file) {
        Ok(text) => parse_user_dirs(&text, home),
        Err(_) => default_user_dirs(home),
    });
    *known = Some((file.into(), home.into(), modified, dirs.clone()));
    dirs
}

pub fn for_folder(path: &Path) -> Vec<String> {
    let home = places::home();
    let dirs = user_dirs(&places::config_dir().join("user-dirs.dirs"), &home);
    for_folder_in(path, &home, &dirs)
}

pub fn for_folder_in(path: &Path, home: &Path, dirs: &[(String, PathBuf)]) -> Vec<String> {
    let special: Vec<String> = if path == home {
        vec!["user-home".into(), "folder-home".into()]
    } else if let Some((key, _)) = dirs.iter().find(|(_, dir)| dir == path) {
        user_dir_icons(key)
    } else if path == Path::new("/") {
        vec!["folder-root".into(), "drive-harddisk".into()]
    } else if is_trash(path) {
        vec!["user-trash".into()]
    } else if is_mounted_share(path) {
        vec!["folder-remote".into(), "folder-network".into()]
    } else if path.extension().is_some_and(|ending| ending == "git")
        || path.file_name().is_some_and(|name| name == ".git")
    {
        vec!["folder-git".into()]
    } else {
        Vec::new()
    };
    special
        .into_iter()
        .chain(std::iter::once("folder".into()))
        .collect()
}

fn user_dir_icons(key: &str) -> Vec<String> {
    let names: &[&str] = match key {
        "DESKTOP" => &["user-desktop", "folder-desktop"],
        "DOWNLOAD" => &["folder-download", "folder-downloads"],
        "DOCUMENTS" => &["folder-documents"],
        "MUSIC" => &["folder-music"],
        "PICTURES" => &["folder-pictures", "folder-images"],
        "VIDEOS" => &["folder-videos", "folder-video"],
        "PUBLICSHARE" => &["folder-publicshare", "folder-public"],
        "TEMPLATES" => &["folder-templates"],
        _ => return vec![format!("folder-{}", key.to_lowercase())],
    };
    names.iter().map(|name| name.to_string()).collect()
}

fn is_trash(path: &Path) -> bool {
    path.ends_with(".local/share/Trash") || path.ends_with(".local/share/Trash/files")
}

fn is_mounted_share(path: &Path) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    parent.file_name().is_some_and(|name| name == ".gvfs")
        || (parent.file_name().is_some_and(|name| name == "gvfs")
            && parent.starts_with("/run/user"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;

    fn put(path: PathBuf, text: &str) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn theme(root: &Path, name: &str, head: &str, folders: &[(&str, &str)]) {
        let list: Vec<&str> = folders.iter().map(|(path, _)| *path).collect();
        let mut text = format!(
            "[Icon Theme]\nName={name}\n{head}\nDirectories={}\n",
            list.join(",")
        );
        for (path, keys) in folders {
            text.push_str(&format!("\n[{path}]\n{}\n", keys.replace(' ', "\n")));
        }
        put(root.join(name).join("index.theme"), &text);
    }

    fn icon(root: &Path, path: &str) -> PathBuf {
        fs::canonicalize(put(root.join(path), "x")).unwrap()
    }

    fn folder(keys: &str) -> Folder {
        let text = format!(
            "[Icon Theme]\nDirectories=a\n[a]\n{}",
            keys.replace(' ', "\n")
        );
        parse_description(&text).folders.remove(0)
    }

    #[test]
    fn descriptions_are_parsed_with_the_defaults_of_the_specification() {
        let description = parse_description(
            "# comment\n[Icon Theme]\nName=A\nName[de]=B\nInherits = one, two ,,three\n\
             Directories=16x16/apps,scalable/apps,no-group,no-size,16x16/apps,/abs,\n\
             ScaledDirectories=16x16@2x/apps\n; other comment\n\
             [16x16/apps]\nSize=16\nContext=Applications\n\
             [scalable/apps]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n\
             [no-size]\nType=Fixed\n[/abs]\nSize=16\n\
             [16x16@2x/apps]\nSize=16\nScale=2\nThreshold=5\nType=Fixed\n",
        );
        assert_eq!(description.inherits, ["one", "two", "three"]);
        let expected = |path: &str, size, min, max, threshold, scale, fit| Folder {
            path: path.into(),
            size,
            min,
            max,
            threshold,
            scale,
            fit,
        };
        assert_eq!(
            description.folders,
            [
                expected("16x16/apps", 16, 16, 16, 2, 1, Fit::Threshold),
                expected("scalable/apps", 48, 8, 512, 2, 1, Fit::Scalable),
                expected("16x16@2x/apps", 16, 16, 16, 5, 2, Fit::Fixed),
            ]
        );
    }

    #[test]
    fn broken_descriptions_are_empty() {
        assert_eq!(parse_description(""), Description::default());
        assert_eq!(parse_description("Directories=a"), Description::default());
        assert_eq!(
            parse_description("[Icon Theme]\nDirectories=a\n[a]\nSize=big"),
            Description::default()
        );
        assert_eq!(
            parse_description("[Icon Theme]\nInherits=\"hicolor\"\n").inherits,
            ["hicolor"]
        );
    }

    #[test]
    fn sizes_match_by_folder_type() {
        let fixed = folder("Type=Fixed Size=32");
        assert!(fixed.matches(32));
        assert!(!fixed.matches(33));
        let scalable = folder("Type=Scalable Size=48 MinSize=16 MaxSize=64");
        assert!(scalable.matches(16) && scalable.matches(64));
        assert!(!scalable.matches(15) && !scalable.matches(65));
        let threshold = folder("Size=32");
        assert!(threshold.matches(30) && threshold.matches(34));
        assert!(!threshold.matches(29) && !threshold.matches(35));
        assert!(!folder("Type=Fixed Size=16 Scale=2").matches(16));
        assert!(!folder("Type=Fixed Size=16 Scale=2").matches(32));
    }

    #[test]
    fn distances_follow_the_specification() {
        let fixed = folder("Type=Fixed Size=16 Scale=2");
        assert_eq!(fixed.distance(32), 0);
        assert_eq!(fixed.distance(48), 16);
        assert_eq!(fixed.distance(16), 16);
        let scalable = folder("Type=Scalable Size=48 MinSize=16 MaxSize=64");
        assert_eq!(scalable.distance(8), 8);
        assert_eq!(scalable.distance(40), 0);
        assert_eq!(scalable.distance(100), 36);
        let threshold = folder("Size=32 Threshold=4");
        assert_eq!(threshold.distance(28), 0);
        assert_eq!(threshold.distance(36), 0);
        assert_eq!(threshold.distance(20), 12);
        assert_eq!(threshold.distance(40), 8);
        assert_eq!(folder("Size=4294967295 Scale=9").distance(1), u32::MAX - 1);
    }

    #[test]
    fn parents_are_followed_depth_first_without_loops_and_end_in_hicolor() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let any = [("a", "Size=16")];
        theme(root, "top", "Inherits=hicolor,left,missing,right", &any);
        theme(root, "left", "Inherits=deep,top,hicolor", &any);
        theme(root, "deep", "Inherits=left", &any);
        theme(root, "right", "", &any);
        theme(root, "hicolor", "Inherits=top", &any);
        let roots = [root.to_path_buf()];
        assert_eq!(
            IconTheme::load_from("top", &roots).chain(),
            ["top", "left", "deep", "right", "hicolor"]
        );
        assert_eq!(IconTheme::load_from("hicolor", &roots).chain(), ["hicolor"]);
        assert_eq!(IconTheme::load_from("gone", &roots).chain(), ["hicolor"]);
        assert_eq!(IconTheme::load_from("../top", &roots).chain(), ["hicolor"]);
        assert_eq!(IconTheme::load_from("", &roots).chain(), ["hicolor"]);
        assert!(IconTheme::load_from("top", &[]).chain().is_empty());
        assert_eq!(IconTheme::load_from("gone", &roots).name, "gone");
    }

    #[test]
    fn exact_sizes_win_over_close_ones_and_svg_wins_between_equals() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        theme(
            root,
            "t",
            "",
            &[
                ("16", "Type=Fixed Size=16"),
                ("16@2", "Type=Fixed Size=16 Scale=2"),
                ("32", "Type=Fixed Size=32"),
                ("48", "Type=Fixed Size=48"),
                ("any", "Type=Scalable Size=64 MinSize=40 MaxSize=512"),
            ],
        );
        let small = icon(root, "t/16/a.png");
        icon(root, "t/16@2/a.svg");
        let medium = icon(root, "t/32/a.png");
        let large = icon(root, "t/48/a.png");
        let any = icon(root, "t/any/a.svg");
        let png = icon(root, "t/16/b.png");
        icon(root, "t/48/b.png");
        icon(root, "t/32/both.png");
        let svg = icon(root, "t/32/both.svg");
        icon(root, "t/48/old.xpm");
        let theme = IconTheme::load_from("t", &[root.to_path_buf()]);
        assert_eq!(theme.find(&["a"], 16), Some(small.clone()));
        assert_eq!(theme.find(&["a"], 8), Some(small));
        assert_eq!(theme.find(&["a"], 32), Some(medium));
        assert_eq!(theme.find(&["a"], 48), Some(any.clone()));
        assert_eq!(theme.find(&["a"], 2000), Some(any));
        assert_eq!(theme.find(&["b"], 20), Some(png));
        assert_eq!(theme.find(&["both"], 32), Some(svg.clone()));
        assert_eq!(theme.find(&["both"], 128), Some(svg));
        assert_eq!(theme.find(&["old"], 48), None);
        assert_eq!(theme.find(&["missing"], 48), None);
        assert_eq!(theme.find(&[], 48), None);
        fs::remove_file(root.join("t/any/a.svg")).unwrap();
        let again = IconTheme::load_from("t", &[root.to_path_buf()]);
        assert_eq!(again.find(&["a"], 48), Some(large));
    }

    #[test]
    fn each_name_is_tried_in_every_theme_before_the_next_name() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let folders = [("a", "Size=16")];
        theme(root, "child", "Inherits=parent", &folders);
        theme(root, "parent", "", &folders);
        theme(root, "hicolor", "", &folders);
        let generic = icon(root, "child/a/generic.svg");
        let special = icon(root, "parent/a/special.svg");
        let last = icon(root, "hicolor/a/last.svg");
        icon(root, "parent/a/generic.svg");
        let theme = IconTheme::load_from("child", &[root.to_path_buf()]);
        assert_eq!(theme.find(&["special", "generic"], 16), Some(special));
        assert_eq!(theme.find(&["gone", "generic"], 16), Some(generic));
        assert_eq!(theme.find(&["gone", "last"], 16), Some(last));
    }

    #[test]
    fn a_theme_can_be_spread_over_several_roots() {
        let root = tempfile::tempdir().unwrap();
        let (user, system) = (root.path().join("user"), root.path().join("system"));
        let folders = [("a", "Size=16"), ("b", "Size=32")];
        theme(&system, "t", "", &folders);
        icon(&system, "t/a/shared.svg");
        let other = icon(&system, "t/b/other.svg");
        let mine = icon(&user, "t/a/shared.svg");
        let theme = IconTheme::load_from("t", &[user, system]);
        assert_eq!(theme.find(&["shared"], 16), Some(mine));
        assert_eq!(theme.find(&["other"], 16), Some(other));
    }

    #[test]
    fn links_are_followed_and_broken_ones_are_skipped() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        theme(
            root,
            "base",
            "",
            &[("16", "Type=Fixed Size=16"), ("32", "Type=Fixed Size=32")],
        );
        let orange = icon(root, "base/16/folder-orange.svg");
        let blue = icon(root, "base/16/folder-blue.svg");
        let large = icon(root, "base/32/bad.svg");
        symlink("missing.svg", root.join("base/16/bad.svg")).unwrap();
        symlink("folder-orange.svg", root.join("base/16/folder.svg")).unwrap();
        fs::create_dir(root.join("base/16/odd.svg")).unwrap();
        theme(
            root,
            "linked",
            "",
            &[
                ("16", "Type=Fixed Size=16"),
                ("16@2x", "Type=Fixed Size=16 Scale=2"),
                ("loop", "Type=Fixed Size=16"),
            ],
        );
        symlink("../base/16", root.join("linked/16")).unwrap();
        symlink("16", root.join("linked/16@2x")).unwrap();
        symlink("loop", root.join("linked/loop")).unwrap();
        let roots = [root.to_path_buf()];
        let linked = IconTheme::load_from("linked", &roots);
        assert_eq!(linked.find(&["folder"], 16), Some(orange.clone()));
        assert_eq!(linked.find(&["folder"], 32), Some(orange.clone()));
        let base = IconTheme::load_from("base", &roots);
        assert_eq!(base.find(&["bad"], 16), Some(large));
        assert_eq!(base.find(&["odd"], 16), None);
        fs::remove_file(root.join("base/16/folder.svg")).unwrap();
        symlink("folder-blue.svg", root.join("base/16/folder.svg")).unwrap();
        assert_eq!(linked.find(&["folder"], 16), Some(orange));
        let reloaded = IconTheme::load_from("linked", &roots);
        assert_eq!(reloaded.find(&["folder"], 16), Some(blue));
    }

    #[test]
    fn absolute_paths_are_returned_when_they_exist() {
        let root = tempfile::tempdir().unwrap();
        let file = icon(root.path(), "logo with space.xpm");
        let link = root.path().join("link");
        symlink(&file, &link).unwrap();
        let theme = IconTheme::load_from("none", &[]);
        assert_eq!(
            theme.find(&["/missing/icon.png", link.to_str().unwrap()], 48),
            Some(file)
        );
        assert_eq!(theme.find(&[root.path().to_str().unwrap()], 48), None);
        fs::remove_file(&link).unwrap();
        assert_eq!(theme.find(&[link.to_str().unwrap()], 48), None);
    }

    #[test]
    fn loose_icons_come_last() {
        let root = tempfile::tempdir().unwrap();
        let (icons, pixmaps) = (root.path().join("icons"), root.path().join("pixmaps"));
        theme(&icons, "hicolor", "", &[("a", "Size=16")]);
        let themed = icon(&icons, "hicolor/a/app.png");
        let loose = icon(&icons, "app2.png");
        icon(&pixmaps, "app.svg");
        icon(&pixmaps, "app2.svg");
        icon(&pixmaps, "app3.png");
        let vector = icon(&pixmaps, "app3.svg");
        icon(&pixmaps, "app4.xpm");
        let theme = IconTheme::load_from("none", &[icons, pixmaps]);
        assert_eq!(theme.find(&["app"], 16), Some(themed));
        assert_eq!(theme.find(&["app2"], 16), Some(loose));
        assert_eq!(theme.find(&["app3"], 16), Some(vector));
        assert_eq!(theme.find(&["app4"], 16), None);
    }

    #[test]
    fn odd_names_are_handled() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        theme(root, "t", "", &[("a", "Size=16")]);
        let dotted = icon(root, "t/a/org.app.Files.svg");
        let dashed = icon(root, "t/a/-x \n'q'.svg");
        icon(root, "t/a/.svg");
        let raw = root
            .join("t/a")
            .join(std::ffi::OsStr::from_bytes(b"\xff.svg"));
        fs::write(raw, "x").unwrap();
        let theme = IconTheme::load_from("t", &[root.to_path_buf()]);
        assert_eq!(theme.find(&["org.app.Files"], 16), Some(dotted.clone()));
        assert_eq!(theme.find(&["org.app.Files.png"], 16), Some(dotted));
        assert_eq!(theme.find(&["-x \n'q'"], 16), Some(dashed));
        for name in ["", ".", "..", "a/b", "../a/org.app.Files", "\u{fffd}"] {
            assert_eq!(theme.find(&[name], 16), None, "{name:?}");
        }
    }

    #[test]
    fn answers_are_remembered_and_the_theme_is_shareable() {
        fn shareable<T: Send + Sync>(_: &T) {}
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        theme(root, "t", "", &[("a", "Size=16")]);
        let file = icon(root, "t/a/one.svg");
        let theme = IconTheme::load_from("t", &[root.to_path_buf()]);
        shareable(&theme);
        assert_eq!(theme.find(&["one"], 16), Some(file.clone()));
        assert_eq!(theme.find(&["two"], 16), None);
        fs::remove_file(&file).unwrap();
        icon(root, "t/a/two.svg");
        assert_eq!(theme.find(&["one"], 16), Some(file));
        assert_eq!(theme.find(&["two"], 16), None);
        assert!(format!("{theme:?}").contains("\"t\""));
        let found: Vec<bool> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..8)
                .map(|size| {
                    scope.spawn({
                        let theme = &theme;
                        move || theme.find(&["two"], 100 + size).is_none()
                    })
                })
                .collect();
            workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .collect()
        });
        assert_eq!(found, [true; 8]);
    }

    #[test]
    fn the_system_theme_name_prefers_gsettings_then_gtk_files() {
        let root = tempfile::tempdir().unwrap();
        let three = put(
            root.path().join("3.ini"),
            "[Other]\ngtk-icon-theme-name=No\n[Settings]\ngtk-icon-theme-name = Three\n",
        );
        let four = put(
            root.path().join("4.ini"),
            "[Settings]\ngtk-icon-theme-name=\"Four\"\n",
        );
        let empty = put(root.path().join("e.ini"), "[Settings]\nx=y\n");
        let gone = root.path().join("gone.ini");
        let files = [three, four.clone()];
        assert_eq!(theme_name_from(Some("'My Theme'\n"), &files), "My Theme");
        for nothing in [None, Some(""), Some("''\n"), Some("'../x'")] {
            assert_eq!(theme_name_from(nothing, &files), "Three");
        }
        assert_eq!(theme_name_from(None, &[empty.clone(), four]), "Four");
        assert_eq!(theme_name_from(None, &[empty, gone]), "hicolor");
        assert_eq!(parse_gsettings("\"It's\"\n").as_deref(), Some("It's"));
    }

    #[test]
    fn installed_lists_icon_themes_only() {
        let root = tempfile::tempdir().unwrap();
        let (user, system) = (root.path().join("user"), root.path().join("system"));
        let any = [("a", "Size=16")];
        theme(&system, "beta", "", &any);
        theme(&system, "Alpha", "Hidden=true", &any);
        theme(&system, "shadowed", "", &any);
        theme(&user, "beta", "", &any);
        theme(&user, "cursor-folder", "", &[("cursors", "Size=16")]);
        put(
            user.join("pointers/index.theme"),
            "[Icon Theme]\nName=P\nInherits=x\n",
        );
        put(user.join("shadowed/index.theme"), "[Icon Theme]\nName=S\n");
        put(
            user.join("empty/index.theme"),
            "[Icon Theme]\nDirectories=\n",
        );
        fs::create_dir_all(user.join("no-index")).unwrap();
        put(user.join("file.png"), "x");
        let missing = root.path().join("missing");
        assert_eq!(installed_in(&[user, missing, system]), ["Alpha", "beta"]);
    }

    #[test]
    fn watched_paths_cover_the_user_folders_and_settings() {
        let root = tempfile::tempdir().unwrap();
        let (icons, data, system, config) = (
            root.path().join(".icons"),
            root.path().join("data"),
            root.path().join("system"),
            root.path().join("config"),
        );
        let any = [("a", "Size=16")];
        theme(&data, "mine", "Inherits=base,own", &any);
        theme(&icons, "own", "", &any);
        theme(&system, "base", "", &any);
        fs::create_dir_all(data.join("unrelated")).unwrap();
        let user = [icons.clone(), data.clone()];
        let all = [icons.clone(), data.clone(), system];
        assert_eq!(
            watch_paths_in("mine", &user, &all, &config),
            [
                icons.clone(),
                data.clone(),
                icons.join("own"),
                data.join("mine"),
                config.join("gtk-3.0/settings.ini"),
                config.join("gtk-4.0/settings.ini"),
                config.join("dconf/user"),
            ]
        );
    }

    #[test]
    fn user_dirs_are_parsed() {
        let home = Path::new("/home/me");
        let text = b"# XDG_MUSIC_DIR=\"$HOME/No\"\nXDG_DESKTOP_DIR=\"$HOME/Desk\"\n\
            XDG_DOWNLOAD_DIR=\"/mnt/My \\\"Files\\\"\"\r\nXDG_VIDEOS_DIR=\"$HOME/\"\n\
            XDG_PICTURES_DIR=\"$HOME\"\nXDG_MUSIC_DIR=\"$HOMER/x\"\nXDG_TEMPLATES_DIR=relative\n\
            XDG_DOCUMENTS_DIR=\"$HOME/\xff\"\nXDG_PUBLICSHARE_DIR=\"$HOME/open\nNOISE\n  XDG_PROJECTS_DIR = \"$HOME//a/b\"";
        let raw = home.join(std::ffi::OsStr::from_bytes(b"\xff"));
        assert_eq!(
            parse_user_dirs(text, home),
            [
                ("DESKTOP".to_string(), "/home/me/Desk".into()),
                ("DOWNLOAD".to_string(), "/mnt/My \"Files\"".into()),
                ("VIDEOS".to_string(), "/home/me".into()),
                ("PICTURES".to_string(), "/home/me".into()),
                ("DOCUMENTS".to_string(), raw),
                ("PROJECTS".to_string(), "/home/me/a/b".into()),
            ]
        );
    }

    #[test]
    fn user_dirs_are_read_again_after_a_change() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("user-dirs.dirs");
        let first = user_dirs(&file, home.path());
        assert_eq!(first.len(), 8);
        assert_eq!(first[1], ("DOWNLOAD".into(), home.path().join("Downloads")));
        fs::write(&file, "XDG_MUSIC_DIR=\"$HOME/Tunes\"\n").unwrap();
        for _ in 0..2 {
            assert_eq!(
                *user_dirs(&file, home.path()),
                [("MUSIC".to_string(), home.path().join("Tunes"))]
            );
        }
    }

    #[test]
    fn folders_have_icon_names() {
        let home = Path::new("/home/me");
        let mut dirs = default_user_dirs(home);
        dirs.push(("PROJECTS".into(), home.join("Code")));
        dirs.push(("PICTURES".into(), home.into()));
        let names = |path: &str| for_folder_in(Path::new(path), home, &dirs);
        for (path, expected) in [
            ("/home/me", &["user-home", "folder-home"][..]),
            ("/home/me/", &["user-home", "folder-home"]),
            ("/home/me/Desktop", &["user-desktop", "folder-desktop"]),
            (
                "/home/me/Downloads/",
                &["folder-download", "folder-downloads"],
            ),
            ("/home/me/Documents", &["folder-documents"]),
            ("/home/me/Music", &["folder-music"]),
            ("/home/me/Pictures", &["folder-pictures", "folder-images"]),
            ("/home/me/Videos", &["folder-videos", "folder-video"]),
            ("/home/me/Public", &["folder-publicshare", "folder-public"]),
            ("/home/me/Templates", &["folder-templates"]),
            ("/home/me/Code", &["folder-projects"]),
            ("/", &["folder-root", "drive-harddisk"]),
            ("/home/me/.local/share/Trash", &["user-trash"]),
            ("/home/me/.local/share/Trash/files", &["user-trash"]),
            ("/home/me/x/.git", &["folder-git"]),
            ("/srv/x.git", &["folder-git"]),
            (
                "/run/user/1000/gvfs/sftp:host=a",
                &["folder-remote", "folder-network"],
            ),
            ("/home/me/.gvfs/share", &["folder-remote", "folder-network"]),
            ("/home/me/x/Downloads", &[]),
            ("/home/me/gvfs/x", &[]),
            ("/run/user/1000/gvfs/sftp:host=a/deep", &[]),
        ] {
            let mut expected = expected.to_vec();
            expected.push("folder");
            assert_eq!(names(path), expected, "{path}");
        }
    }

    #[test]
    fn auto_is_the_only_special_theme_name() {
        assert_eq!(resolve("Papirus"), "Papirus");
        assert_eq!(resolve("Auto"), "Auto");
    }
}
