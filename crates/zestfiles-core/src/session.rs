use crate::config::{ViewMode, write_atomic};
use crate::view::{GroupKey, Sort};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const FOLDER_LIMIT: usize = 500;
pub const TARGET_LIMIT: usize = 5;

const WIDTH: (f32, f32) = (360.0, 16384.0);
const HEIGHT: (f32, f32) = (240.0, 16384.0);

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct FolderView {
    pub path: PathBuf,
    pub mode: ViewMode,
    pub sort: Sort,
    pub group: GroupKey,
    pub zoom: Option<u32>,
}

impl Default for FolderView {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            mode: ViewMode::default(),
            sort: Sort::default(),
            group: GroupKey::default(),
            zoom: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct SavedTab {
    pub location: String,
    pub split: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Session {
    pub width: f32,
    pub height: f32,
    pub active: usize,
    pub trash_days_accepted: u64,
    pub tabs: Vec<SavedTab>,
    pub targets: Vec<PathBuf>,
    pub folders: Vec<FolderView>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            width: 1100.0,
            height: 720.0,
            active: 0,
            trash_days_accepted: 0,
            tabs: Vec::new(),
            targets: Vec::new(),
            folders: Vec::new(),
        }
    }
}

impl Session {
    pub fn remember_target(&mut self, folder: PathBuf) {
        self.targets.retain(|known| *known != folder);
        self.targets.insert(0, folder);
        self.targets.truncate(TARGET_LIMIT);
    }

    pub fn folder(&self, path: &Path) -> Option<&FolderView> {
        self.folders.iter().find(|folder| folder.path == path)
    }

    pub fn remember(&mut self, view: FolderView) {
        self.folders.retain(|folder| folder.path != view.path);
        self.folders.push(view);
        self.drop_oldest();
    }

    fn drop_oldest(&mut self) {
        let extra = self.folders.len().saturating_sub(FOLDER_LIMIT);
        self.folders.drain(..extra);
    }

    fn normalise(&mut self) {
        let standard = Self::default();
        self.width = limited(self.width, WIDTH, standard.width);
        self.height = limited(self.height, HEIGHT, standard.height);
        self.active = self.active.min(self.tabs.len().saturating_sub(1));
        self.targets
            .retain(|folder| folder.is_absolute() && folder.to_str().is_some());
        self.targets.truncate(TARGET_LIMIT);
        self.folders
            .retain(|folder| folder.path.to_str().is_some_and(|path| !path.is_empty()));
        self.drop_oldest();
    }
}

fn limited(value: f32, (least, most): (f32, f32), standard: f32) -> f32 {
    if value.is_finite() {
        value.clamp(least, most)
    } else {
        standard
    }
}

pub fn file() -> PathBuf {
    crate::places::state_dir().join("zestfiles/session.toml")
}

pub fn load(file: &Path) -> Session {
    let mut session: Session = std::fs::read(file)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .and_then(|text| toml::from_str(&text).ok())
        .unwrap_or_default();
    session.normalise();
    session
}

pub fn save(file: &Path, session: &Session) -> Result<()> {
    let mut session = session.clone();
    session.normalise();
    let text = toml::to_string(&session)
        .map_err(|error| Error::Invalid(format!("The session cannot be stored: {error}")))?;
    write_atomic(file, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::SortKey;
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use tempfile::tempdir;

    fn view(path: impl Into<PathBuf>) -> FolderView {
        FolderView {
            path: path.into(),
            ..FolderView::default()
        }
    }

    fn full() -> Session {
        Session {
            width: 1300.5,
            height: 800.0,
            active: 1,
            trash_days_accepted: 30,
            tabs: vec![
                SavedTab {
                    location: "/home/a b".into(),
                    split: None,
                },
                SavedTab {
                    location: "trash:///".into(),
                    split: Some("/tmp/\"x\"\n".into()),
                },
            ],
            targets: vec!["/srv/a b".into(), "/-x\n".into()],
            folders: vec![
                FolderView {
                    path: "/srv/-odd \"name\"\n#".into(),
                    mode: ViewMode::Details,
                    sort: Sort {
                        key: SortKey::Modified,
                        descending: true,
                        folders_first: false,
                        natural: false,
                        case_sensitive: true,
                    },
                    group: GroupKey::Size,
                    zoom: Some(96),
                },
                view("/"),
            ],
        }
    }

    #[test]
    fn the_newest_targets_are_kept_once() {
        let mut session = Session::default();
        for name in ["/a", "/b", "/c", "/d", "/a", "/e", "/f", "/e"] {
            session.remember_target(name.into());
        }
        assert_eq!(
            session.targets,
            ["/e", "/f", "/a", "/d", "/c"].map(PathBuf::from)
        );
        session.remember_target(OsStr::from_bytes(b"/\xff").into());
        let folder = tempdir().unwrap();
        let file = folder.path().join("session.toml");
        save(&file, &session).unwrap();
        assert_eq!(
            load(&file).targets,
            ["/e", "/f", "/a", "/d"].map(PathBuf::from)
        );
    }

    #[test]
    fn a_session_is_stored_whole() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("deep/er/session.toml");
        save(&file, &full()).unwrap();
        assert_eq!(load(&file), full());
        save(&file, &Session::default()).unwrap();
        assert_eq!(load(&file), Session::default());
        assert_eq!(fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn remembering_replaces_and_moves_to_the_end() {
        let mut session = Session::default();
        for path in ["/a", "/b", "/c"] {
            session.remember(view(path));
        }
        let mut changed = view("/a");
        changed.mode = ViewMode::Details;
        session.remember(changed.clone());
        let order: Vec<_> = session.folders.iter().map(|f| f.path.as_path()).collect();
        assert_eq!(order, ["/b", "/c", "/a"].map(Path::new));
        assert_eq!(session.folder(Path::new("/a")), Some(&changed));
        assert_eq!(session.folder(Path::new("/d")), None);
    }

    #[test]
    fn only_the_latest_folders_are_kept() {
        let mut session = Session::default();
        for index in 0..FOLDER_LIMIT + 20 {
            session.remember(view(format!("/{index}")));
        }
        assert_eq!(session.folders.len(), FOLDER_LIMIT);
        assert_eq!(session.folder(Path::new("/19")), None);
        assert!(session.folder(Path::new("/20")).is_some());
        assert_eq!(session.folders[FOLDER_LIMIT - 1].path, Path::new("/519"));

        let folder = tempdir().unwrap();
        let file = folder.path().join("session.toml");
        session.folders.insert(0, view("/old"));
        save(&file, &session).unwrap();
        let loaded = load(&file);
        assert_eq!(loaded.folders.len(), FOLDER_LIMIT);
        assert_eq!(loaded.folder(Path::new("/old")), None);
    }

    #[test]
    fn anything_unreadable_gives_the_default() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("session.toml");
        assert_eq!(load(&file), Session::default());
        assert_eq!(load(folder.path()), Session::default());
        for bytes in [
            &b""[..],
            b"width = \"wide\"",
            b"width = ",
            b"\xff\xfe",
            b"[[folders]]\nmode = \"spiral\"",
            b"tabs = 5",
            b"active = -1",
        ] {
            fs::write(&file, bytes).unwrap();
            assert_eq!(load(&file), Session::default());
        }
    }

    #[test]
    fn missing_and_unknown_keys_are_accepted() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("session.toml");
        fs::write(
            &file,
            "width = 900\nnew = 1\n[[tabs]]\nlocation = \"/x\"\n[[folders]]\npath = \"/y\"\n",
        )
        .unwrap();
        let session = load(&file);
        assert_eq!((session.width, session.height), (900.0, 720.0));
        assert_eq!(session.tabs[0].location, "/x");
        assert_eq!(session.folders, [view("/y")]);
    }

    #[test]
    fn silly_sizes_and_indexes_are_corrected() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("session.toml");
        for (written, width, height) in [
            ("width = 0\nheight = -5", 360.0, 240.0),
            ("width = 1e30\nheight = 99999", 16384.0, 16384.0),
            ("width = nan\nheight = inf", 1100.0, 720.0),
        ] {
            fs::write(&file, format!("active = 7\n{written}")).unwrap();
            let session = load(&file);
            assert_eq!((session.width, session.height), (width, height));
            assert_eq!(session.active, 0);
        }
        let mut session = full();
        session.active = usize::MAX;
        session.width = f32::NAN;
        save(&file, &session).unwrap();
        let session = load(&file);
        assert_eq!((session.active, session.width), (1, 1100.0));
    }

    #[test]
    fn folders_that_cannot_be_stored_are_skipped() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("session.toml");
        let mut session = full();
        session.remember(view(OsStr::from_bytes(b"/bad\xff")));
        session.remember(view(""));
        session.remember(view("/last"));
        save(&file, &session).unwrap();
        assert_eq!(session.folders.len(), 5);
        let mut expected = full();
        expected.remember(view("/last"));
        assert_eq!(load(&file), expected);
    }
}
