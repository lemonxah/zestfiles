use super::{Item, Task};
use crate::{Result, ops};
use std::path::Path;

pub(super) fn check<'a>(
    task: &Task<'_>,
    folder: &Path,
    files: impl Iterator<Item = &'a Item>,
    needed: u64,
) -> Result<()> {
    let largest = files
        .filter(|file| !file.is_dir)
        .max_by_key(|file| file.size);
    if let Some(file) = largest {
        ops::check_largest(task.drives, folder, Path::new(&file.path), file.size)?;
    }
    ops::check_room(task.drives, folder, needed, task.control, task.observer)
}
