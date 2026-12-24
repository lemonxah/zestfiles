use crate::{Control, Entry, Result};
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TypeFilter {
    #[default]
    Any,
    Folders,
    Files,
    Documents,
    Images,
    Audio,
    Video,
    Archives,
    Code,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub text: String,
    pub regex: bool,
    pub case_sensitive: bool,
    pub contents: bool,
    pub hidden: bool,
    pub recursive: bool,
    pub kind: TypeFilter,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub modified_after: Option<SystemTime>,
    pub modified_before: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub entry: Entry,
    pub line: Option<(usize, String)>,
}

pub fn run(
    root: PathBuf,
    query: &Query,
    control: &Control,
    found: &(dyn Fn(Vec<Hit>) + Sync),
) -> Result<usize> {
    let _ = (root, query, control, found);
    todo!()
}
