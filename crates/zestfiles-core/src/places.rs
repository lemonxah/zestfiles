use crate::{Entry, Result};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub label: String,
    pub path: PathBuf,
    pub icon: String,
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(".config"))
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(".local/share"))
}

pub fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(".cache"))
}

pub fn state_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(".local/state"))
}

pub fn system_data_dirs() -> Vec<PathBuf> {
    let configured = std::env::var_os("XDG_DATA_DIRS").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&configured)
        .filter(|path| path.is_absolute())
        .collect();
    if dirs.is_empty() {
        dirs = vec!["/usr/local/share".into(), "/usr/share".into()];
    }
    dirs
}

pub fn user_folders() -> Vec<Place> {
    todo!()
}

pub fn parse_user_dirs(text: &str, home: &Path) -> Vec<(String, PathBuf)> {
    let _ = (text, home);
    todo!()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub uri: String,
    pub label: Option<String>,
}

impl Bookmark {
    pub fn for_path(path: &Path) -> Self {
        let _ = path;
        todo!()
    }

    pub fn path(&self) -> Option<PathBuf> {
        todo!()
    }

    pub fn title(&self) -> String {
        todo!()
    }
}

pub fn bookmarks_file() -> PathBuf {
    config_dir().join("gtk-3.0/bookmarks")
}

pub fn read_bookmarks(file: &Path) -> Result<Vec<Bookmark>> {
    let _ = file;
    todo!()
}

pub fn write_bookmarks(file: &Path, bookmarks: &[Bookmark]) -> Result<()> {
    let _ = (file, bookmarks);
    todo!()
}

pub fn recent_file() -> PathBuf {
    data_dir().join("recently-used.xbel")
}

pub fn read_recent(file: &Path, limit: usize) -> Result<Vec<Entry>> {
    let _ = (file, limit);
    todo!()
}

pub fn add_recent(file: &Path, path: &Path, mime: &str) -> Result<()> {
    let _ = (file, path, mime);
    todo!()
}

pub fn clear_recent(file: &Path) -> Result<()> {
    let _ = file;
    todo!()
}

pub fn templates(folder: &Path) -> Vec<PathBuf> {
    let _ = folder;
    todo!()
}

pub fn path_to_uri(path: &Path) -> String {
    let _ = path;
    todo!()
}

pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let _ = uri;
    todo!()
}
