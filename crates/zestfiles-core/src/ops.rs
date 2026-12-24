use crate::undo::Change;
use crate::{Control, Entry, Error, Progress, Result};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    Copy,
    Move,
    Link,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    Skip,
    Overwrite,
    OverwriteOlder,
    Merge,
    KeepBoth,
    Rename(String),
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub resolution: Resolution,
    pub for_all: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub source: Entry,
    pub target: Entry,
    pub suggested_name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnFailure {
    Skip,
    SkipAll,
    Retry,
    Cancel,
}

pub trait Observer {
    fn progress(&self, progress: &Progress);
    fn conflict(&self, conflict: &Conflict) -> Decision;
    fn failure(&self, path: &Path, error: &Error) -> OnFailure;
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub changes: Vec<Change>,
    pub targets: Vec<PathBuf>,
    pub skipped: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, Error)>,
    pub cancelled: bool,
}

pub fn transfer(
    kind: Transfer,
    sources: &[PathBuf],
    folder: &Path,
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    let _ = (kind, sources, folder, control, observer);
    todo!()
}

pub fn duplicate(
    sources: &[PathBuf],
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    let _ = (sources, control, observer);
    todo!()
}

pub fn delete(paths: &[PathBuf], control: &Control, observer: &dyn Observer) -> Result<Outcome> {
    let _ = (paths, control, observer);
    todo!()
}

pub fn trash(paths: &[PathBuf], control: &Control, observer: &dyn Observer) -> Result<Outcome> {
    let _ = (paths, control, observer);
    todo!()
}

pub fn create_folder(parent: &Path, name: &str) -> Result<(PathBuf, Change)> {
    let _ = (parent, name);
    todo!()
}

pub fn create_file(
    parent: &Path,
    name: &str,
    template: Option<&Path>,
) -> Result<(PathBuf, Change)> {
    let _ = (parent, name, template);
    todo!()
}

pub fn write_new_file(parent: &Path, name: &str, contents: &[u8]) -> Result<(PathBuf, Change)> {
    let _ = (parent, name, contents);
    todo!()
}

pub fn rename(path: &Path, name: &str) -> Result<(PathBuf, Change)> {
    let _ = (path, name);
    todo!()
}

pub fn folder_from_selection(
    parent: &Path,
    name: &str,
    sources: &[PathBuf],
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    let _ = (parent, name, sources, control, observer);
    todo!()
}

pub fn check_name(name: &str) -> Result<()> {
    let _ = name;
    todo!()
}

pub fn free_name(folder: &Path, name: &str) -> String {
    let _ = (folder, name);
    todo!()
}
