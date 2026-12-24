use crate::{Control, Entry, Result};
use std::path::Path;

pub const COLOURS: [&str; 7] = ["red", "orange", "yellow", "green", "blue", "purple", "grey"];

pub fn read(path: &Path) -> Vec<String> {
    let _ = path;
    todo!()
}

pub fn write(path: &Path, tags: &[String]) -> Result<()> {
    let _ = (path, tags);
    todo!()
}

pub fn toggle(paths: &[&Path], tag: &str) -> Result<bool> {
    let _ = (paths, tag);
    todo!()
}

pub fn find(root: &Path, tag: &str, control: &Control) -> Result<Vec<Entry>> {
    let _ = (root, tag, control);
    todo!()
}
