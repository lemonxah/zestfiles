use super::{Item, Task};
use crate::entry::display_name;
use crate::{Error, Result, ops};
use std::path::Path;

pub(super) fn check<'a>(
    task: &Task<'_>,
    folder: &Path,
    mut files: impl Iterator<Item = &'a Item>,
    needed: u64,
) -> Result<()> {
    let place = task.drives.place(folder);
    let limit = place
        .as_ref()
        .and_then(|place| Some((place.largest_file()?, place.title()?)));
    if let Some((limit, title)) = limit
        && let Some(file) = files.find(|file| !file.is_dir && file.size > limit)
    {
        return Err(Error::Invalid(format!(
            "{} is too large for {title}, a file there can have 4 GiB at most",
            display_name(Path::new(&file.path))
        )));
    }
    ops::check_room(task.drives, folder, needed, task.control, task.observer)
}
