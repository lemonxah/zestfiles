use crate::Control;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Ignored,
    Untracked,
    Added,
    Modified,
    Deleted,
    Conflicted,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repository {
    pub root: PathBuf,
    pub branch: String,
    pub ahead: u32,
    pub behind: u32,
    pub statuses: HashMap<PathBuf, Status>,
}

pub fn read(folder: &Path, control: &Control) -> Option<Repository> {
    let _ = (folder, control);
    todo!()
}

pub fn parse(root: &Path, porcelain: &[u8]) -> Repository {
    let _ = (root, porcelain);
    todo!()
}
