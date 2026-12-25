use crate::entry;
use crate::icons::{self, IconTheme};
use crate::places::{path_to_uri, uri_to_path, write_atomic};
use crate::thumbs::{Thumbnailer, open_regular};
use crate::{Control, Error, IoContext, Result, undo::Change};
use rustix::fs::{FlockOperation, flock};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, DirBuilder, File};
use std::io::{Cursor, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

const FILE: &str = "folder-icons.json";
const PICTURES: &str = "folder-icons";
const SIDE: u32 = 512;
const DESCRIPTION_LIMIT: u64 = 64 * 1024;
const PICTURE_LIMIT: u64 = 4 * 1024 * 1024;

pub type Chosen = BTreeMap<PathBuf, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    Icon(Vec<PathBuf>, String),
    Picture(Vec<PathBuf>, PathBuf),
    Reset(Vec<PathBuf>),
    Moved(Vec<(PathBuf, PathBuf)>),
    Deleted(Vec<PathBuf>),
}

#[derive(Serialize, Deserialize)]
struct Line {
    folder: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    icon: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    picture: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Store {
    folder: PathBuf,
}

impl Store {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    pub fn file(&self) -> PathBuf {
        self.folder.join(FILE)
    }

    fn pictures(&self) -> PathBuf {
        self.folder.join(PICTURES)
    }

    pub fn read(&self) -> Result<Chosen> {
        let file = self.file();
        let bytes = match fs::read(&file) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Chosen::new());
            }
            Err(error) => return Err(error).at(&file),
        };
        let lines: Vec<Line> = serde_json::from_slice(&bytes)
            .map_err(|error| Error::Invalid(format!("{}: {error}", file.display())))?;
        Ok(lines
            .into_iter()
            .filter_map(|line| {
                let icon = match (line.icon, line.picture) {
                    (Some(icon), _) if is_icon_name(&icon) => icon,
                    (_, Some(name)) if is_picture_name(&name) => {
                        self.pictures().join(name).to_str()?.to_string()
                    }
                    _ => return None,
                };
                Some((uri_to_path(&line.folder)?, icon))
            })
            .collect())
    }

    fn write(&self, chosen: &Chosen) -> Result<()> {
        let lines: Vec<Line> = chosen
            .iter()
            .map(|(folder, icon)| {
                let picture = Path::new(icon)
                    .strip_prefix(self.pictures())
                    .ok()
                    .and_then(|name| name.to_str())
                    .map(str::to_string);
                Line {
                    folder: path_to_uri(folder),
                    icon: picture.is_none().then(|| icon.clone()),
                    picture,
                }
            })
            .collect();
        let mut text =
            serde_json::to_vec_pretty(&lines).map_err(|error| Error::Invalid(error.to_string()))?;
        text.push(b'\n');
        write_atomic(&self.file(), &text, Some(0o600))
    }

    pub fn change(&self, edit: &Edit, thumbnailer: &Thumbnailer) -> Result<Chosen> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.folder)
            .at(&self.folder)?;
        let lock = File::open(&self.folder).at(&self.folder)?;
        flock(&lock, FlockOperation::LockExclusive)
            .map_err(std::io::Error::from)
            .at(&self.folder)?;
        let before = self.read()?;
        let mut chosen = before.clone();
        match edit {
            Edit::Icon(folders, icon) => {
                if !is_icon_name(icon) {
                    return Err(Error::Invalid(format!("{icon} is not the name of an icon")));
                }
                for folder in folders {
                    chosen.insert(folder.clone(), icon.clone());
                }
            }
            Edit::Picture(folders, picture) => {
                let kept = self.keep(picture, thumbnailer)?;
                for folder in folders {
                    chosen.insert(folder.clone(), kept.clone());
                }
            }
            Edit::Reset(folders) => {
                for folder in folders {
                    chosen.remove(folder);
                }
            }
            Edit::Moved(moves) => {
                for (from, to) in moves {
                    follow(&mut chosen, from, to);
                }
            }
            Edit::Deleted(paths) => {
                let gone: Vec<&PathBuf> = paths
                    .iter()
                    .filter(|path| {
                        fs::symlink_metadata(path)
                            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
                    })
                    .collect();
                chosen.retain(|folder, _| !gone.iter().any(|path| folder.starts_with(path)));
            }
        }
        if chosen != before {
            self.write(&chosen)?;
            self.clean(&chosen);
        }
        Ok(chosen)
    }

    fn keep(&self, picture: &Path, thumbnailer: &Thumbnailer) -> Result<String> {
        let entry = entry::read(picture)?;
        let large = thumbnailer.large(&entry, (SIDE, SIDE), &Control::new())?;
        let mut png = Cursor::new(Vec::new());
        image::write_buffer_with_format(
            &mut png,
            &large.pixels,
            large.width,
            large.height,
            image::ExtendedColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .map_err(|error| Error::Invalid(error.to_string()))?;
        let bytes = png.into_inner();
        let name = format!("{}.png", &blake3::hash(&bytes).to_hex()[..32]);
        let target = self.pictures().join(name);
        let text = target
            .to_str()
            .map(str::to_string)
            .ok_or_else(|| Error::Invalid("The data folder has an unreadable name".into()))?;
        write_atomic(&target, &bytes, Some(0o600))?;
        Ok(text)
    }

    fn clean(&self, chosen: &Chosen) {
        let used: HashSet<&Path> = chosen.values().map(Path::new).collect();
        for item in fs::read_dir(self.pictures())
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = item.path();
            let own = item.file_name().to_str().is_some_and(is_picture_name);
            if own && !used.contains(path.as_path()) {
                let _ = fs::remove_file(path);
            }
        }
    }
}

fn is_icon_name(name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && !name.starts_with('.')
}

fn is_picture_name(name: &str) -> bool {
    name.strip_suffix(".png")
        .is_some_and(|stem| stem.len() == 32 && stem.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

fn follow(chosen: &mut Chosen, from: &Path, to: &Path) {
    let moved: Vec<PathBuf> = chosen
        .keys()
        .filter(|folder| folder.starts_with(from))
        .cloned()
        .collect();
    let moved: Vec<(PathBuf, String)> = moved
        .into_iter()
        .filter_map(|folder| {
            let icon = chosen.remove(&folder)?;
            let rest = folder.strip_prefix(from).ok()?;
            let place = if rest.as_os_str().is_empty() {
                to.to_path_buf()
            } else {
                to.join(rest)
            };
            Some((place, icon))
        })
        .collect();
    chosen.extend(moved);
}

pub fn moves(changes: &[Change], back: bool) -> Vec<(PathBuf, PathBuf)> {
    let moved = changes.iter().filter_map(|change| match change {
        Change::Moved { from, to } => Some((from.clone(), to.clone())),
        _ => None,
    });
    if back {
        moved.rev().map(|(from, to)| (to, from)).collect()
    } else {
        moved.collect()
    }
}

pub fn described(folder: &Path) -> Option<String> {
    let file = open_regular(&folder.join(".directory")).ok()?;
    let mut bytes = Vec::new();
    file.take(DESCRIPTION_LIMIT).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let groups = icons::groups(&text);
    let value = *groups.get("Desktop Entry")?.get("Icon")?;
    if !value.contains('/') {
        return is_icon_name(value).then(|| value.to_string());
    }
    let path = fs::canonicalize(folder.join(value)).ok()?;
    let ending = path.extension()?.to_str()?.to_ascii_lowercase();
    let metadata = fs::metadata(&path).ok()?;
    let fits = matches!(ending.as_str(), "png" | "svg" | "svgz" | "jpg" | "jpeg")
        && metadata.is_file()
        && metadata.len() <= PICTURE_LIMIT;
    if fits {
        path.to_str().map(str::to_string)
    } else {
        None
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Offered {
    pub colours: Vec<String>,
    pub folders: Vec<String>,
    pub all: Vec<String>,
}

const COLOURS: &[&str] = &[
    "black", "blue", "brown", "cyan", "gray", "green", "grey", "magenta", "orange", "pink",
    "purple", "red", "teal", "violet", "white", "yellow",
];
const STATES: &[&str] = &["-open", "-symbolic", "-visiting", "-drag-accept", "-rtl"];

pub fn offered(theme: &IconTheme) -> Offered {
    let all: Vec<String> = theme
        .names()
        .into_iter()
        .filter(|name| !STATES.iter().any(|state| name.ends_with(state)))
        .collect();
    let known: HashSet<&str> = all.iter().map(String::as_str).collect();
    let is_colour = |name: &str| {
        name.strip_prefix("folder-").is_some_and(|colour| {
            COLOURS.contains(&colour)
                || (known.contains(format!("{name}-documents").as_str())
                    && known.contains(format!("{name}-music").as_str()))
        })
    };
    let found = |name: &&String| theme.find(&[name.as_str()], 64).is_some();
    let colours: Vec<String> = all
        .iter()
        .filter(|name| is_colour(name))
        .filter(found)
        .cloned()
        .collect();
    let folders = all
        .iter()
        .filter(|name| {
            name.starts_with("folder-")
                && !colours.iter().any(|colour| {
                    name.strip_prefix(colour.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
                })
        })
        .filter(found)
        .cloned()
        .collect();
    Offered {
        colours,
        folders,
        all,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage};
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use tempfile::{TempDir, tempdir};

    fn thumbnailer() -> Thumbnailer {
        Thumbnailer {
            cache: PathBuf::from("/nonexistent"),
            programs: Vec::new(),
        }
    }

    fn store() -> (TempDir, Store) {
        let folder = tempdir().unwrap();
        let store = Store::new(folder.path().join("data"));
        (folder, store)
    }

    fn change(store: &Store, edit: Edit) -> Chosen {
        let chosen = store.change(&edit, &thumbnailer()).unwrap();
        assert_eq!(store.read().unwrap(), chosen);
        chosen
    }

    fn icon(folder: &str, name: &str) -> Edit {
        Edit::Icon(vec![folder.into()], name.into())
    }

    fn list(chosen: &Chosen) -> Vec<(&str, &str)> {
        chosen
            .iter()
            .map(|(folder, icon)| (folder.to_str().unwrap(), icon.as_str()))
            .collect()
    }

    #[test]
    fn choices_are_kept_and_reset() {
        let (_folder, store) = store();
        assert!(store.read().unwrap().is_empty());
        let odd = PathBuf::from(OsStr::from_bytes(b"/a \n\xff%"));
        change(&store, Edit::Icon(vec![odd.clone()], "folder-red".into()));
        let chosen = change(&store, icon("/b", "folder-blue"));
        assert_eq!(chosen[&odd], "folder-red");
        assert_eq!(chosen.len(), 2);
        let chosen = change(&store, Edit::Reset(vec![odd]));
        assert_eq!(list(&chosen), [("/b", "folder-blue")]);
        for name in ["", "../x", "/etc/passwd", ".hidden"] {
            assert!(store.change(&icon("/b", name), &thumbnailer()).is_err());
        }
    }

    #[test]
    fn choices_follow_moves() {
        let (_folder, store) = store();
        for (folder, name) in [("/a", "one"), ("/a/b/c", "two"), ("/ab", "three")] {
            change(&store, icon(folder, name));
        }
        let moved = |from: &str, to: &str| (PathBuf::from(from), PathBuf::from(to));
        let chosen = change(&store, Edit::Moved(vec![moved("/a", "/z/new")]));
        assert_eq!(
            list(&chosen),
            [("/ab", "three"), ("/z/new", "one"), ("/z/new/b/c", "two")]
        );
        let swap = vec![
            moved("/ab", "/t"),
            moved("/z/new", "/ab"),
            moved("/t", "/z/new"),
        ];
        let chosen = change(&store, Edit::Moved(swap));
        assert_eq!(
            list(&chosen),
            [("/ab", "one"), ("/ab/b/c", "two"), ("/z/new", "three")]
        );
    }

    #[test]
    fn undone_moves_go_back_in_reverse_order() {
        let changes = [
            Change::Moved {
                from: "/a".into(),
                to: "/b".into(),
            },
            Change::Created("/x".into()),
            Change::Moved {
                from: "/b/c".into(),
                to: "/b/d".into(),
            },
        ];
        let pair = |from: &str, to: &str| (PathBuf::from(from), PathBuf::from(to));
        assert_eq!(
            moves(&changes, false),
            [pair("/a", "/b"), pair("/b/c", "/b/d")]
        );
        assert_eq!(
            moves(&changes, true),
            [pair("/b/d", "/b/c"), pair("/b", "/a")]
        );
    }

    #[test]
    fn only_folders_that_are_gone_are_forgotten() {
        let (folder, store) = store();
        let here = folder.path().join("here");
        fs::create_dir(&here).unwrap();
        change(&store, Edit::Icon(vec![here.clone()], "one".into()));
        change(&store, icon("/nowhere/at/all", "two"));
        let gone = Edit::Deleted(vec![here.clone(), "/nowhere/at".into()]);
        let chosen = change(&store, gone);
        assert_eq!(chosen.keys().collect::<Vec<_>>(), [&here]);
    }

    #[test]
    fn own_pictures_are_copied_and_cleaned_up() {
        let (folder, store) = store();
        let path = folder.path().join("large photo.png");
        RgbImage::from_pixel(2000, 1000, Rgb([9, 8, 7]))
            .save(&path)
            .unwrap();
        let edit = Edit::Picture(vec!["/a".into(), "/b".into()], path.clone());
        let chosen = change(&store, edit);
        fs::remove_file(&path).unwrap();
        let kept = PathBuf::from(&chosen[Path::new("/a")]);
        assert_eq!(chosen[Path::new("/b")], chosen[Path::new("/a")]);
        assert!(kept.starts_with(folder.path().join("data")));
        assert_eq!(image::image_dimensions(&kept).unwrap(), (512, 256));
        let other = store.pictures().join("other.png");
        fs::write(&other, "not ours").unwrap();
        change(&store, Edit::Reset(vec!["/a".into()]));
        assert!(kept.exists());
        change(&store, icon("/b", "folder-red"));
        assert!(!kept.exists());
        assert!(other.exists());
        let text = folder.path().join("text.png");
        fs::write(&text, "text").unwrap();
        let edit = Edit::Picture(vec!["/a".into()], text);
        assert!(store.change(&edit, &thumbnailer()).is_err());
        assert_eq!(store.read().unwrap().len(), 1);
    }

    #[test]
    fn a_damaged_file_is_not_replaced() {
        let (_folder, store) = store();
        change(&store, icon("/a", "one"));
        fs::write(store.file(), "[{\"folder\": ").unwrap();
        assert!(store.read().is_err());
        assert!(store.change(&icon("/b", "two"), &thumbnailer()).is_err());
        assert_eq!(fs::read_to_string(store.file()).unwrap(), "[{\"folder\": ");
        let foreign = r#"[{"folder": "file:///a", "picture": "../../etc/x.png"},
            {"folder": "file:///b", "icon": "/etc/passwd"},
            {"folder": "file:///c", "icon": "two"}]"#;
        fs::write(store.file(), foreign).unwrap();
        assert_eq!(list(&store.read().unwrap()), [("/c", "two")]);
    }

    #[test]
    fn the_description_of_a_folder_is_read() {
        let folder = tempdir().unwrap();
        let root = fs::canonicalize(folder.path()).unwrap();
        let describe = |text: &str| {
            fs::write(root.join(".directory"), text).unwrap();
            described(&root)
        };
        assert_eq!(described(&root), None);
        assert_eq!(
            describe("[Desktop Entry]\nIcon=folder-red\n"),
            Some("folder-red".into())
        );
        assert_eq!(describe("[Dolphin]\nIcon=folder-red\n"), None);
        assert_eq!(describe("[Desktop Entry]\nIcon=\n"), None);
        fs::write(root.join("cover.png"), "").unwrap();
        fs::write(root.join("cover.txt"), "").unwrap();
        let own = root.join("cover.png").to_str().unwrap().to_string();
        for value in ["./cover.png", own.as_str()] {
            let text = format!("[Desktop Entry]\nIcon={value}\n");
            assert_eq!(describe(&text), Some(own.clone()));
        }
        for value in ["./cover.txt", "./none.png", "/dev/null"] {
            assert_eq!(describe(&format!("[Desktop Entry]\nIcon={value}\n")), None);
        }
        let large = File::create(root.join("cover.png")).unwrap();
        large.set_len(PICTURE_LIMIT + 1).unwrap();
        assert_eq!(describe("[Desktop Entry]\nIcon=./cover.png\n"), None);
        fs::remove_file(root.join(".directory")).unwrap();
        fs::create_dir(root.join(".directory")).unwrap();
        assert_eq!(described(&root), None);
    }

    #[test]
    fn the_theme_offers_colours_and_folders() {
        let root = tempdir().unwrap();
        let theme = root.path().join("test");
        let places = theme.join("48/places");
        fs::create_dir_all(&places).unwrap();
        fs::write(
            theme.join("index.theme"),
            "[Icon Theme]\nName=Test\nDirectories=48/places\n[48/places]\nSize=48\n",
        )
        .unwrap();
        for name in [
            "folder",
            "folder-red",
            "folder-red-documents",
            "folder-red-music",
            "folder-open",
            "folder-games",
            "folder-games-open",
            "folder-games-symbolic",
            "folder-nordic",
            "folder-nordic-documents",
            "folder-nordic-music",
            "user-home",
        ] {
            fs::write(places.join(format!("{name}.svg")), "<svg/>").unwrap();
        }
        std::os::unix::fs::symlink("nowhere", places.join("folder-broken.svg")).unwrap();
        let theme = IconTheme::load_from("test", &[root.path().to_path_buf()]);
        let offered = offered(&theme);
        assert_eq!(offered.colours, ["folder-nordic", "folder-red"]);
        assert_eq!(offered.folders, ["folder-games"]);
        assert!(offered.all.contains(&"user-home".to_string()));
        assert!(!offered.all.contains(&"folder-open".to_string()));
    }
}
