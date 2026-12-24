use crate::undo::Change;
use crate::{Control, Result};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    pub disk_bytes: u64,
}

pub fn totals(paths: &[PathBuf], control: &Control, progress: &dyn Fn(Totals)) -> Result<Totals> {
    let _ = (paths, control, progress);
    todo!()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checksums {
    pub md5: String,
    pub sha1: String,
    pub sha256: String,
    pub blake3: String,
}

impl Checksums {
    pub fn matching(&self, expected: &str) -> Option<&'static str> {
        let _ = expected;
        todo!()
    }
}

pub fn checksums(path: &Path, control: &Control, progress: &dyn Fn(f32)) -> Result<Checksums> {
    let _ = (path, control, progress);
    todo!()
}

pub fn set_mode(
    paths: &[PathBuf],
    files: Option<u32>,
    folders: Option<u32>,
    recursive: bool,
    control: &Control,
) -> Result<Vec<Change>> {
    let _ = (paths, files, folders, recursive, control);
    todo!()
}

pub fn set_owner(path: &Path, user: Option<&str>, group: Option<&str>) -> Result<()> {
    let _ = (path, user, group);
    todo!()
}

pub fn user_name(uid: u32) -> String {
    let _ = uid;
    todo!()
}

pub fn group_name(gid: u32) -> String {
    let _ = gid;
    todo!()
}

pub fn group_names() -> Vec<String> {
    todo!()
}
