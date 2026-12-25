use crate::properties::{self, Handle, MODE_BITS, group_name};
use crate::undo::Change;
use crate::view::natural_cmp;
use crate::{Control, Error, IoContext, Result};
use std::fmt;
use std::fs::{self, Permissions};
use std::io;
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub id: u32,
    pub name: String,
}

impl fmt::Display for Group {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.name)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Accounts {
    pub users: Vec<Group>,
    pub groups: Vec<Group>,
}

fn sorted(mut names: Vec<Group>) -> Vec<Group> {
    names.sort_by(|one, two| natural_cmp(&one.name, &two.name, false));
    names.dedup_by_key(|name| name.id);
    names
}

pub fn accounts() -> Accounts {
    let (users, groups) = properties::accounts_of_the_system();
    let named = |(id, name)| Group { id, name };
    Accounts {
        users: sorted(users.into_iter().map(named).collect()),
        groups: sorted(groups.into_iter().map(named).collect()),
    }
}

pub fn own_groups() -> Vec<Group> {
    let mut ids: Vec<u32> = rustix::process::getgroups()
        .unwrap_or_default()
        .into_iter()
        .chain([rustix::process::getegid()])
        .map(|group| group.as_raw())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let mut groups: Vec<Group> = ids
        .into_iter()
        .map(|id| Group {
            id,
            name: group_name(id),
        })
        .collect();
    groups.sort_by(|a, b| natural_cmp(&a.name, &b.name, false));
    groups
}

fn change(handle: &Handle<'_>, group: u32) -> io::Result<Option<Change>> {
    let old = handle.metadata.gid();
    if old == group || handle.metadata.is_symlink() {
        return Ok(None);
    }
    chown(handle.direct(), None, Some(group))?;
    let mode = handle.metadata.mode() & MODE_BITS;
    let now = handle.file.metadata()?;
    if now.mode() & MODE_BITS != mode {
        let kept = fs::set_permissions(handle.direct(), Permissions::from_mode(mode));
        if let Err(error) = kept {
            let _ = chown(handle.direct(), None, Some(old));
            return Err(error);
        }
    }
    Ok((now.gid() != old).then(|| Change::Group {
        path: handle.path.to_path_buf(),
        old,
        new: now.gid(),
    }))
}

pub fn set_group(
    paths: &[PathBuf],
    group: u32,
    inside: bool,
    control: &Control,
) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    match change_all(paths, group, inside, control, &mut changes) {
        Ok(()) => Ok(changes),
        Err(error) => {
            for done in changes.iter().rev() {
                if let Change::Group { path, old, .. } = done
                    && let Ok(handle) = Handle::open(path)
                {
                    let _ = change(&handle, *old);
                }
            }
            Err(error)
        }
    }
}

fn change_all(
    paths: &[PathBuf],
    group: u32,
    inside: bool,
    control: &Control,
    changes: &mut Vec<Change>,
) -> Result<()> {
    let mut waiting: Vec<(PathBuf, bool)> = paths
        .iter()
        .rev()
        .map(|path| (path.clone(), true))
        .collect();
    while let Some((path, chosen)) = waiting.pop() {
        control.check()?;
        let handle = match Handle::open(&path) {
            Ok(handle) => handle,
            Err(error) if error.kind() == io::ErrorKind::NotFound && !chosen => continue,
            Err(error) => return Err(error).at(&path),
        };
        changes.extend(change(&handle, group).at(&path)?);
        if inside && handle.metadata.is_dir() {
            for item in fs::read_dir(handle.direct()).at(&path)? {
                waiting.push((path.join(item.at(&path)?.file_name()), false));
            }
        }
    }
    Ok(())
}

pub(crate) fn put_back(path: &Path, expected: u32, wanted: u32) -> Result<()> {
    let handle = Handle::open(path).at(path)?;
    let current = handle.metadata.gid();
    if current != wanted && current != expected {
        return Err(Error::Invalid(format!(
            "The group of {} has been changed since",
            path.display()
        )));
    }
    change(&handle, wanted).at(path).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trash::Trash;
    use crate::undo::{Record, redo_with, undo_with};
    use std::os::unix::fs::symlink;
    use tempfile::tempdir;

    fn gid(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().gid()
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().mode() & MODE_BITS
    }

    fn other(path: &Path) -> Option<u32> {
        let own = gid(path);
        own_groups()
            .into_iter()
            .map(|group| group.id)
            .find(|id| *id != own)
    }

    #[test]
    fn the_groups_of_the_user_are_listed_once() {
        let groups = own_groups();
        let own = rustix::process::getegid().as_raw();
        let matching = groups.iter().filter(|group| group.id == own);
        assert_eq!(matching.count(), 1);
        assert!(groups.iter().all(|group| !group.name.is_empty()));
        let same = |a: &Group, b: &Group| natural_cmp(&a.name, &b.name, false).is_le();
        assert!(groups.windows(2).all(|pair| same(&pair[0], &pair[1])));
    }

    #[test]
    fn a_group_reaches_only_what_is_wanted_and_is_put_back() {
        let folder = tempdir().unwrap();
        let top = folder.path().join("top");
        let outside = folder.path().join("outside");
        fs::create_dir_all(top.join("deep")).unwrap();
        for file in [&top.join("deep/a b\n"), &top.join("tool"), &outside] {
            fs::write(file, "").unwrap();
        }
        symlink(&outside, top.join("link")).unwrap();
        fs::set_permissions(top.join("tool"), Permissions::from_mode(0o6755)).unwrap();
        let own = gid(&top);
        let control = Control::default();
        let one = std::slice::from_ref(&top);
        assert_eq!(set_group(one, own, true, &control).unwrap(), []);
        let Some(other) = other(&top) else {
            return;
        };

        let changes = set_group(one, other, false, &control).unwrap();
        let expected = Change::Group {
            path: top.clone(),
            old: own,
            new: other,
        };
        assert_eq!(changes, [expected]);
        assert_eq!(gid(&top.join("tool")), own);

        let changes = set_group(one, other, true, &control).unwrap();
        assert_eq!(changes.len(), 3);
        let inside = [top.join("deep"), top.join("deep/a b\n"), top.join("tool")];
        assert!(inside.iter().all(|path| gid(path) == other));
        assert_eq!(mode(&top.join("tool")), 0o6755);
        assert_eq!(gid(&outside), own);
        assert_eq!(gid(&top.join("link")), own);

        let record = Record {
            label: String::new(),
            changes,
        };
        let trash = Trash::with(folder.path().join("Trash"), Vec::new());
        let undone = undo_with(&trash, record.clone(), &control).unwrap();
        assert!(undone.failed.is_empty(), "{:?}", undone.failed);
        assert!(inside.iter().all(|path| gid(path) == own));
        assert_eq!(gid(&top), other);
        assert_eq!(mode(&top.join("tool")), 0o6755);
        let redone = redo_with(&trash, record.clone(), &control).unwrap();
        assert!(redone.failed.is_empty(), "{:?}", redone.failed);
        assert!(inside.iter().all(|path| gid(path) == other));

        if let Some(third) = own_groups()
            .into_iter()
            .find(|group| ![own, other].contains(&group.id))
        {
            chown(top.join("tool"), None, Some(third.id)).unwrap();
            let undone = undo_with(&trash, record, &control).unwrap();
            assert_eq!(undone.failed.len(), 1);
            assert_eq!(gid(&top.join("tool")), third.id);
        }
    }

    #[test]
    fn nothing_is_changed_when_one_of_the_files_fails() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("file");
        fs::write(&file, "").unwrap();
        let own = gid(&file);
        let wanted = other(&file).unwrap_or(own);
        let paths = [file.clone(), folder.path().join("missing")];
        assert!(set_group(&paths, wanted, true, &Control::default()).is_err());
        assert_eq!(gid(&file), own);
        let control = Control::default();
        control.cancel();
        assert!(set_group(&paths, wanted, true, &control).is_err());
        assert_eq!(gid(&file), own);
    }

    #[test]
    fn a_group_that_the_user_does_not_have_is_refused() {
        if rustix::process::getuid().is_root() {
            return;
        }
        let folder = tempdir().unwrap();
        let file = folder.path().join("file");
        fs::write(&file, "").unwrap();
        let own = gid(&file);
        let taken: Vec<u32> = own_groups().into_iter().map(|group| group.id).collect();
        let foreign = (1..).find(|id| !taken.contains(id)).unwrap();
        let paths = [file.clone()];
        assert!(set_group(&paths, foreign, false, &Control::default()).is_err());
        assert_eq!(gid(&file), own);
    }
}
