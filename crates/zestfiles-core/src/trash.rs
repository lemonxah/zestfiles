use crate::{Control, Entry, Result};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashItem {
    pub original: PathBuf,
    pub file: PathBuf,
    pub info: PathBuf,
    pub deleted: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashedEntry {
    pub item: TrashItem,
    pub entry: Entry,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trash {
    home: PathBuf,
    mounts: Vec<PathBuf>,
}

impl Trash {
    pub fn system() -> Self {
        todo!()
    }

    pub fn with(home: PathBuf, mounts: Vec<PathBuf>) -> Self {
        Self { home, mounts }
    }

    pub fn folders(&self) -> Vec<PathBuf> {
        let _ = (&self.home, &self.mounts);
        todo!()
    }

    pub fn put(&self, path: &Path) -> Result<TrashItem> {
        let _ = path;
        todo!()
    }

    pub fn list(&self) -> Result<Vec<TrashedEntry>> {
        todo!()
    }

    pub fn is_empty(&self) -> bool {
        todo!()
    }

    pub fn restore(&self, item: &TrashItem) -> Result<PathBuf> {
        let _ = item;
        todo!()
    }

    pub fn erase(&self, item: &TrashItem, control: &Control) -> Result<()> {
        let _ = (item, control);
        todo!()
    }

    pub fn empty(&self, control: &Control) -> Result<usize> {
        let _ = control;
        todo!()
    }
}
