use super::dialog::{ModeChange, Properties};
use super::effect::{empty_done, failed};
use super::message::JobDone;
use std::path::PathBuf;
use zestfiles_core::format::count;
use zestfiles_core::undo::Change;
use zestfiles_core::{Control, Error, ownership, properties};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupChange {
    pub paths: Vec<PathBuf>,
    pub group: u32,
    pub inside: bool,
}

pub(super) fn title(group: &GroupChange, modes: &[ModeChange]) -> String {
    let what = if modes.is_empty() {
        "group"
    } else {
        "group and permissions"
    };
    let mut paths: Vec<&PathBuf> = group.paths.iter().collect();
    paths.extend(modes.iter().flat_map(|change| &change.paths));
    paths.sort_unstable();
    paths.dedup();
    let items = count(paths.len(), "item", "items");
    format!("Change the {what} of {items}")
}

pub(super) fn work(
    group: Option<GroupChange>,
    modes: Vec<ModeChange>,
    control: &Control,
) -> JobDone {
    let mut changes = Vec::new();
    match change(group, modes, control, &mut changes) {
        Ok(()) => JobDone {
            changes,
            ..empty_done()
        },
        Err(error) => JobDone {
            changes,
            ..failed(error)
        },
    }
}

fn change(
    group: Option<GroupChange>,
    modes: Vec<ModeChange>,
    control: &Control,
    changes: &mut Vec<Change>,
) -> Result<(), Error> {
    if let Some(GroupChange {
        paths,
        group,
        inside,
    }) = group
    {
        changes.extend(ownership::set_group(&paths, group, inside, control)?);
    }
    for ModeChange {
        paths,
        mode,
        inside,
    } in modes
    {
        let files = if inside { mode & 0o666 } else { mode };
        let changed = properties::set_mode(&paths, Some(files), Some(mode), inside, control)?;
        changes.extend(changed);
    }
    Ok(())
}

impl Properties {
    pub fn group(&self) -> Option<u32> {
        let first = self.entries.first()?.gid;
        let same = self.entries.iter().all(|entry| entry.gid == first);
        same.then_some(first)
    }

    pub fn group_change(&self) -> Option<GroupChange> {
        let group = match self.new_group {
            Some(group) => group,
            None if self.group_inside => self.group()?,
            None => return None,
        };
        if self.locked.is_some() {
            return None;
        }
        let paths: Vec<PathBuf> = self
            .entries
            .iter()
            .filter(|entry| entry.gid != group || self.group_inside && entry.is_dir())
            .map(|entry| entry.path.clone())
            .collect();
        (!paths.is_empty()).then_some(GroupChange {
            paths,
            group,
            inside: self.group_inside,
        })
    }
}
