use crate::Result;
use crate::config::ViewMode;
use crate::view::{GroupKey, Sort};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
    pub tabs: Vec<SavedTab>,
    pub folders: Vec<FolderView>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            width: 1100.0,
            height: 720.0,
            active: 0,
            tabs: Vec::new(),
            folders: Vec::new(),
        }
    }
}

impl Session {
    pub fn folder(&self, path: &Path) -> Option<&FolderView> {
        self.folders.iter().find(|folder| folder.path == path)
    }

    pub fn remember(&mut self, view: FolderView) {
        let _ = view;
        todo!()
    }
}

pub fn file() -> PathBuf {
    crate::places::state_dir().join("zestfiles/session.toml")
}

pub fn load(file: &Path) -> Session {
    let _ = file;
    todo!()
}

pub fn save(file: &Path, session: &Session) -> Result<()> {
    let _ = (file, session);
    todo!()
}
