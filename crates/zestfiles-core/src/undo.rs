use crate::ops::{
    Answered, Conflict, Decision, Engine, Observer, OnFailure, Question, Reply, Resolution,
    Transfer, exists, explain, found, label, remove_tree, rename_entry, transfer_exact,
};
use crate::ownership::put_back;
use crate::trash::{Trash, TrashItem};
use crate::{Control, Error, IoContext, Progress, Result, tags};
use std::collections::HashSet;
use std::fs::{self, DirBuilder, OpenOptions, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

const LIMIT: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Created(PathBuf),
    Copied {
        from: PathBuf,
        to: PathBuf,
    },
    Moved {
        from: PathBuf,
        to: PathBuf,
    },
    Linked {
        target: PathBuf,
        link: PathBuf,
    },
    Trashed(TrashItem),
    Restored(TrashItem),
    Mode {
        path: PathBuf,
        old: u32,
        new: u32,
    },
    Group {
        path: PathBuf,
        old: u32,
        new: u32,
    },
    Tagged {
        path: PathBuf,
        old: Vec<u8>,
        new: Vec<u8>,
    },
    Made {
        path: PathBuf,
        folder: bool,
        mode: u32,
    },
    Removed {
        path: PathBuf,
        mode: u32,
    },
}

impl Change {
    fn is_nothing(&self) -> bool {
        match self {
            Self::Moved { from, to } => from == to,
            Self::Mode { old, new, .. } | Self::Group { old, new, .. } => old == new,
            Self::Tagged { old, new, .. } => old == new,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub label: String,
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, Default)]
pub struct Journal {
    done: Vec<Record>,
    undone: Vec<Record>,
}

fn keep(records: &mut Vec<Record>, record: Record) {
    if record.changes.iter().all(Change::is_nothing) {
        return;
    }
    records.push(record);
    let extra = records.len().saturating_sub(LIMIT);
    records.drain(..extra);
}

impl Journal {
    pub fn push(&mut self, record: Record) {
        if record.changes.iter().all(Change::is_nothing) {
            return;
        }
        self.undone.clear();
        keep(&mut self.done, record);
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.done.last().map(|record| record.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.undone.last().map(|record| record.label.as_str())
    }

    pub fn take_undo(&mut self) -> Option<Record> {
        self.done.pop()
    }

    pub fn take_redo(&mut self) -> Option<Record> {
        self.undone.pop()
    }

    pub fn finish_undo(&mut self, record: Record) {
        keep(&mut self.undone, record);
    }

    pub fn finish_redo(&mut self, record: Record) {
        keep(&mut self.done, record);
    }
}

#[derive(Debug)]
pub struct Reverted {
    pub record: Record,
    pub touched: Vec<PathBuf>,
    pub failed: Vec<String>,
    pub remaining: Vec<Change>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Undo,
    Redo,
}

struct Step {
    change: Option<Change>,
    touched: Vec<PathBuf>,
}

pub fn moves(changes: &[Change], back: bool) -> Vec<(PathBuf, PathBuf)> {
    let moved = changes.iter().filter_map(|change| match change {
        Change::Moved { from, to } => Some((from.clone(), to.clone())),
        _ => None,
    });
    if back {
        moved.rev().map(|(from, to)| (to, from)).collect()
    } else {
        moved.collect()
    }
}

pub fn undo(record: Record, control: &Control) -> Result<Reverted> {
    undo_with(&Trash::system(), record, control)
}

pub fn redo(record: Record, control: &Control) -> Result<Reverted> {
    redo_with(&Trash::system(), record, control)
}

struct Unasked;

impl Observer for Unasked {
    fn progress(&self, _: &Progress) {}

    fn conflict(&self, _: &Conflict) -> Decision {
        Decision {
            resolution: Resolution::Skip,
            for_all: true,
        }
    }

    fn failure(&self, _: &Path, _: &Error) -> OnFailure {
        OnFailure::Skip
    }
}

#[derive(Default)]
struct Verdicts {
    delete: HashSet<PathBuf>,
    keep: HashSet<PathBuf>,
}

fn is_empty_item(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => {
            fs::read_dir(path).is_ok_and(|mut items| items.next().is_none())
        }
        Ok(found) => found.is_file() && found.len() == 0,
        Err(_) => true,
    }
}

fn ask(trash: &Trash, changes: &[Change], observer: &dyn Observer) -> Result<Verdicts> {
    let made: Vec<PathBuf> = changes
        .iter()
        .filter_map(|change| match change {
            Change::Created(path) | Change::Made { path, .. } | Change::Copied { to: path, .. } => {
                Some(path)
            }
            _ => None,
        })
        .filter(|path| !is_empty_item(path))
        .cloned()
        .collect();
    let (without, _) = trash.ways(&made);
    let outer: Vec<PathBuf> = without
        .iter()
        .filter(|path| {
            !without
                .iter()
                .any(|other| other != *path && path.starts_with(other))
        })
        .cloned()
        .collect();
    let mut verdicts = Verdicts::default();
    if outer.is_empty() {
        return Ok(verdicts);
    }
    let Answered { reply, .. } = observer.question(&Question::NoTrash {
        total: outer.len() + changes.len() - without.len(),
        paths: outer,
        again: false,
    });
    match reply {
        Reply::Delete => verdicts.delete.extend(without),
        Reply::Skip => verdicts.keep.extend(without),
        Reply::Cancel => return Err(Error::Cancelled),
        _ => {}
    }
    Ok(verdicts)
}

pub fn undo_with(trash: &Trash, record: Record, control: &Control) -> Result<Reverted> {
    undo_on(trash, record, control, &Unasked)
}

pub fn undo_on(
    trash: &Trash,
    record: Record,
    control: &Control,
    observer: &dyn Observer,
) -> Result<Reverted> {
    let changes: Vec<Change> = record.changes.into_iter().rev().collect();
    let verdicts = match ask(trash, &changes, observer) {
        Ok(verdicts) => verdicts,
        Err(_) => {
            return Ok(Reverted {
                record: Record {
                    label: record.label,
                    changes: Vec::new(),
                },
                touched: Vec::new(),
                failed: Vec::new(),
                remaining: changes.into_iter().rev().collect(),
            });
        }
    };
    let mut reverted = apply(trash, record.label, changes, control, Way::Undo, &verdicts);
    reverted.record.changes.reverse();
    reverted.remaining.reverse();
    Ok(reverted)
}

pub fn redo_with(trash: &Trash, record: Record, control: &Control) -> Result<Reverted> {
    Ok(apply(
        trash,
        record.label,
        record.changes,
        control,
        Way::Redo,
        &Verdicts::default(),
    ))
}

fn apply(
    trash: &Trash,
    label: String,
    changes: Vec<Change>,
    control: &Control,
    way: Way,
    verdicts: &Verdicts,
) -> Reverted {
    let mut reverted = Reverted {
        record: Record {
            label,
            changes: Vec::with_capacity(changes.len()),
        },
        touched: Vec::new(),
        failed: Vec::new(),
        remaining: Vec::new(),
    };
    let mut stuck: Vec<PathBuf> = Vec::new();
    let mut changes = changes.into_iter();
    while let Some(change) = changes.next() {
        if way == Way::Undo && verdicts.keep.contains(&place_of(&change, way)) {
            reverted.remaining.push(change);
            continue;
        }
        let result = control.check().and_then(|()| match way {
            Way::Undo => undo_change(trash, &change, control, &stuck, verdicts),
            Way::Redo => redo_change(trash, &change, control),
        });
        match result {
            Ok(step) => {
                reverted.record.changes.extend(step.change);
                reverted.touched.extend(step.touched);
            }
            Err(Error::Cancelled) => {
                reverted.failed.push(Error::Cancelled.to_string());
                reverted.remaining.push(change);
                reverted.remaining.extend(changes);
                break;
            }
            Err(error) => {
                reverted.failed.push(error.to_string());
                stuck.push(place_of(&change, way));
            }
        }
    }
    reverted
}

fn place_of(change: &Change, way: Way) -> PathBuf {
    match (change, way) {
        (Change::Copied { to, .. }, _) | (Change::Moved { to, .. }, Way::Undo) => to.clone(),
        (Change::Moved { from, .. }, Way::Redo) => from.clone(),
        (Change::Linked { link, .. }, _) => link.clone(),
        (Change::Trashed(item) | Change::Restored(item), _) => item.original.clone(),
        (
            Change::Created(path)
            | Change::Mode { path, .. }
            | Change::Group { path, .. }
            | Change::Tagged { path, .. }
            | Change::Made { path, .. }
            | Change::Removed { path, .. },
            _,
        ) => path.clone(),
    }
}

fn present(path: &Path) -> Result<fs::Metadata> {
    found(path)?.ok_or_else(|| Error::Invalid(format!("{} no longer exists", path.display())))
}

fn vacant(path: &Path) -> Result<()> {
    match found(path)? {
        None => Ok(()),
        Some(_) => Err(Error::Exists(path.to_path_buf())),
    }
}

fn open_parent(path: &Path) -> Result<()> {
    match path.parent() {
        Some(parent) => fs::create_dir_all(parent).at(parent),
        None => Ok(()),
    }
}

fn withdraw(
    trash: &Trash,
    path: &Path,
    control: &Control,
    stuck: &[PathBuf],
    verdicts: &Verdicts,
) -> Result<Step> {
    let metadata = present(path)?;
    if stuck
        .iter()
        .any(|other| other != path && other.starts_with(path) && exists(other))
    {
        return Err(Error::Invalid(format!(
            "{} was kept because it holds items that could not be put back",
            path.display()
        )));
    }
    let removed = is_empty_item(path)
        && if metadata.is_dir() {
            fs::remove_dir(path).is_ok()
        } else {
            fs::remove_file(path).is_ok()
        };
    let change = if removed {
        Some(Change::Made {
            path: path.to_path_buf(),
            folder: metadata.is_dir(),
            mode: metadata.mode() & 0o7777,
        })
    } else if verdicts.delete.contains(path) {
        remove_tree(path, control)?;
        None
    } else {
        Some(Change::Restored(trash.put_under(path, control)?))
    };
    Ok(Step {
        change,
        touched: vec![path.to_path_buf()],
    })
}

fn bring_back(trash: &Trash, item: &TrashItem, control: &Control) -> Result<PathBuf> {
    if item.original.as_os_str().is_empty() {
        return trash.restore_under(item, control);
    }
    present(&item.file).map_err(|_| {
        Error::Invalid(format!(
            "{} is no longer in the trash",
            label(&item.original)
        ))
    })?;
    vacant(&item.original)?;
    trash.restore_under(item, control)
}

fn carry(from: &Path, to: &Path, control: &Control) -> Result<()> {
    present(from)?;
    open_parent(to)?;
    if exists(to) {
        return rename_entry(from, to);
    }
    transfer_exact(&mut Engine::strict(Transfer::Move, control), from, to)
}

fn set_mode(path: &Path, expected: u32, wanted: u32) -> Result<()> {
    let current = fs::metadata(path).at(path)?.mode() & 0o7777;
    if current == wanted & 0o7777 {
        return Ok(());
    }
    if current != expected & 0o7777 {
        return Err(Error::Invalid(format!(
            "The permissions of {} have been changed since",
            path.display()
        )));
    }
    fs::set_permissions(path, Permissions::from_mode(wanted & 0o7777)).at(path)
}

fn make_link(target: &Path, link: &Path) -> Result<()> {
    vacant(link)?;
    open_parent(link)?;
    symlink(target, link).at(link)
}

fn undo_change(
    trash: &Trash,
    change: &Change,
    control: &Control,
    stuck: &[PathBuf],
    verdicts: &Verdicts,
) -> Result<Step> {
    let touched = match change {
        Change::Created(path) | Change::Made { path, .. } => {
            return withdraw(trash, path, control, stuck, verdicts);
        }
        Change::Copied { to, .. } => {
            let step = withdraw(trash, to, control, stuck, verdicts)?;
            return Ok(match step.change {
                Some(Change::Restored(_)) => step,
                _ => Step {
                    change: Some(change.clone()),
                    ..step
                },
            });
        }
        Change::Moved { from, to } => {
            carry(to, from, control)?;
            vec![from.clone(), to.clone()]
        }
        Change::Linked { target, link } => {
            let metadata = present(link)?;
            if !metadata.is_symlink() || fs::read_link(link).at(link)? != *target {
                return Err(Error::Invalid(format!(
                    "{} is no longer the same link",
                    link.display()
                )));
            }
            fs::remove_file(link).at(link)?;
            vec![link.clone()]
        }
        Change::Trashed(item) => vec![bring_back(trash, item, control)?],
        Change::Restored(item) => {
            present(&item.original)?;
            let new = trash.put_under(&item.original, control)?;
            return Ok(Step {
                touched: vec![new.original.clone()],
                change: Some(Change::Restored(new)),
            });
        }
        Change::Mode { path, old, new } => {
            set_mode(path, *new, *old)?;
            vec![path.clone()]
        }
        Change::Group { path, old, new } => {
            put_back(path, *new, *old)?;
            vec![path.clone()]
        }
        Change::Tagged { path, old, new } => {
            present(path)?;
            tags::exchange(path, new, old)?;
            vec![path.clone()]
        }
        Change::Removed { path, mode } => {
            make_folder(path, *mode)?;
            vec![path.clone()]
        }
    };
    Ok(Step {
        change: Some(change.clone()),
        touched,
    })
}

fn make_folder(path: &Path, mode: u32) -> Result<()> {
    if found(path)?.is_some_and(|found| found.is_dir()) {
        return Ok(());
    }
    vacant(path)?;
    open_parent(path)?;
    DirBuilder::new().mode(0o700).create(path).at(path)?;
    fs::set_permissions(path, Permissions::from_mode(mode)).at(path)
}

fn make_file(path: &Path, mode: u32) -> Result<()> {
    vacant(path)?;
    open_parent(path)?;
    let created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .at(path)?;
    created
        .set_permissions(Permissions::from_mode(mode))
        .at(path)
}

fn redo_change(trash: &Trash, change: &Change, control: &Control) -> Result<Step> {
    let touched = match change {
        Change::Created(path) => {
            vacant(path)?;
            return Err(Error::Invalid(format!(
                "{} cannot be created again",
                path.display()
            )));
        }
        Change::Made { path, folder, mode } => {
            if *folder {
                vacant(path)?;
                make_folder(path, *mode)?;
            } else {
                make_file(path, *mode)?;
            }
            return Ok(Step {
                touched: vec![path.clone()],
                change: Some(Change::Created(path.clone())),
            });
        }
        Change::Copied { from, to } => {
            present(from)?;
            open_parent(to)?;
            transfer_exact(&mut Engine::strict(Transfer::Copy, control), from, to)?;
            vec![to.clone()]
        }
        Change::Moved { from, to } => {
            carry(from, to, control)?;
            vec![to.clone(), from.clone()]
        }
        Change::Linked { target, link } => {
            make_link(target, link)?;
            vec![link.clone()]
        }
        Change::Trashed(item) => {
            present(&item.original)?;
            let new = trash.put_under(&item.original, control)?;
            return Ok(Step {
                touched: vec![new.original.clone()],
                change: Some(Change::Trashed(new)),
            });
        }
        Change::Restored(item) => vec![bring_back(trash, item, control)?],
        Change::Mode { path, old, new } => {
            set_mode(path, *old, *new)?;
            vec![path.clone()]
        }
        Change::Group { path, old, new } => {
            put_back(path, *old, *new)?;
            vec![path.clone()]
        }
        Change::Tagged { path, old, new } => {
            present(path)?;
            tags::exchange(path, old, new)?;
            vec![path.clone()]
        }
        Change::Removed { path, .. } => {
            present(path)?;
            fs::remove_dir(path).map_err(|error| match error.kind() {
                io::ErrorKind::DirectoryNotEmpty => {
                    Error::Invalid(format!("The folder {} is not empty", path.display()))
                }
                _ => explain(path, error),
            })?;
            vec![path.clone()]
        }
    };
    Ok(Step {
        change: Some(change.clone()),
        touched,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops;
    use std::cell::RefCell;
    use tempfile::{TempDir, tempdir};

    struct Answer(Resolution);

    impl Observer for Answer {
        fn progress(&self, _: &Progress) {}

        fn conflict(&self, _: &Conflict) -> Decision {
            Decision {
                resolution: self.0.clone(),
                for_all: true,
            }
        }

        fn failure(&self, _: &Path, _: &Error) -> OnFailure {
            OnFailure::Skip
        }
    }

    struct Merge;

    impl Observer for Merge {
        fn progress(&self, _: &Progress) {}

        fn conflict(&self, conflict: &Conflict) -> Decision {
            assert!(conflict.kept);
            Decision {
                resolution: if conflict.can_merge() {
                    Resolution::Merge
                } else {
                    Resolution::Overwrite
                },
                for_all: false,
            }
        }

        fn failure(&self, _: &Path, _: &Error) -> OnFailure {
            OnFailure::Cancel
        }
    }

    struct Place {
        _root: TempDir,
        base: PathBuf,
        trash: Trash,
    }

    fn place() -> Place {
        let root = tempdir().unwrap();
        let base = root.path().canonicalize().unwrap();
        for name in ["from", "to"] {
            fs::create_dir(base.join(name)).unwrap();
        }
        let trash = Trash::with(base.join("Trash"), Vec::new());
        Place {
            _root: root,
            base,
            trash,
        }
    }

    impl Place {
        fn file(&self, name: &str, text: &str) -> PathBuf {
            let path = self.base.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        }

        fn undo(&self, record: Record) -> Reverted {
            undo_with(&self.trash, record, &Control::new()).unwrap()
        }

        fn redo(&self, record: Record) -> Reverted {
            redo_with(&self.trash, record, &Control::new()).unwrap()
        }

        fn tree(&self) -> Vec<String> {
            let mut found = Vec::new();
            for top in ["from", "to"] {
                list(&self.base, &self.base.join(top), &mut found);
            }
            found
        }
    }

    fn list(base: &Path, path: &Path, found: &mut Vec<String>) {
        let name = path.strip_prefix(base).unwrap().display().to_string();
        let metadata = fs::symlink_metadata(path).unwrap();
        if metadata.is_dir() {
            found.push(format!("{name}/"));
            for child in ops::names_in(path).unwrap() {
                list(base, &path.join(child), found);
            }
        } else if metadata.is_symlink() {
            found.push(format!("{name}@"));
        } else {
            found.push(format!("{name}={}", fs::read_to_string(path).unwrap()));
        }
    }

    fn record(changes: Vec<Change>) -> Record {
        Record {
            label: "Test".into(),
            changes,
        }
    }

    fn there(path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok()
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().mode() & 0o7777
    }

    fn cycle(place: &Place, done: Record) {
        let after = place.tree();
        let undone = place.undo(done);
        assert_eq!(undone.failed, Vec::<String>::new());
        assert_eq!(undone.record.label, "Test");
        let before = place.tree();
        assert_ne!(before, after);
        let redone = place.redo(undone.record);
        assert_eq!(redone.failed, Vec::<String>::new());
        assert_eq!(place.tree(), after);
        let undone = place.undo(redone.record);
        assert_eq!(undone.failed, Vec::<String>::new());
        assert_eq!(place.tree(), before);
        let redone = place.redo(undone.record);
        assert_eq!(redone.failed, Vec::<String>::new());
        assert_eq!(place.tree(), after);
        assert!(redone.remaining.is_empty());
    }

    #[test]
    fn the_journal_moves_records_between_undo_and_redo() {
        let mut journal = Journal::default();
        assert_eq!((journal.undo_label(), journal.redo_label()), (None, None));
        assert!(journal.take_undo().is_none() && journal.take_redo().is_none());
        for label in ["one", "two"] {
            journal.push(Record {
                label: label.into(),
                changes: vec![Change::Created("/x".into())],
            });
        }
        assert_eq!(journal.undo_label(), Some("two"));
        let taken = journal.take_undo().unwrap();
        assert_eq!(journal.undo_label(), Some("one"));
        journal.finish_undo(taken);
        assert_eq!(journal.redo_label(), Some("two"));
        let taken = journal.take_redo().unwrap();
        journal.finish_redo(taken);
        assert_eq!(journal.undo_label(), Some("two"));
        assert_eq!(journal.redo_label(), None);
    }

    #[test]
    fn pushing_clears_redo_unless_nothing_changed() {
        let mut journal = Journal::default();
        journal.finish_undo(record(vec![Change::Created("/x".into())]));
        journal.push(record(Vec::new()));
        journal.push(record(vec![
            Change::Moved {
                from: "/a".into(),
                to: "/a".into(),
            },
            Change::Mode {
                path: "/a".into(),
                old: 0o644,
                new: 0o644,
            },
        ]));
        assert_eq!(journal.redo_label(), Some("Test"));
        assert_eq!(journal.undo_label(), None);
        journal.push(record(vec![Change::Created("/y".into())]));
        assert_eq!(journal.redo_label(), None);
        assert_eq!(journal.undo_label(), Some("Test"));
        journal.finish_undo(record(Vec::new()));
        assert_eq!(journal.redo_label(), None);
    }

    #[test]
    fn the_journal_keeps_the_last_hundred_records() {
        let mut journal = Journal::default();
        for number in 0..150 {
            journal.push(Record {
                label: number.to_string(),
                changes: vec![Change::Created("/x".into())],
            });
        }
        let mut labels = Vec::new();
        while let Some(record) = journal.take_undo() {
            labels.push(record.label);
        }
        assert_eq!(labels.len(), 100);
        assert_eq!(labels[0], "149");
        assert_eq!(labels[99], "50");
    }

    fn replace(place: &Place, kind: Transfer, name: &str, trash: Option<&Trash>) -> ops::Outcome {
        let drives = crate::drives::Drives::none();
        let sources = [place.base.join("from").join(name)];
        let answer = Answer(Resolution::Overwrite);
        let to = place.base.join("to");
        let control = Control::new();
        ops::transfer_on(&drives, trash, kind, &sources, &to, &control, &answer).unwrap()
    }

    #[test]
    fn a_replaced_file_goes_to_the_trash_and_comes_back() {
        for kind in [Transfer::Copy, Transfer::Move, Transfer::Link] {
            let place = place();
            place.file("from/a", "new");
            place.file("to/a", "old");
            let before = place.tree();
            let outcome = replace(&place, kind, "a", Some(&place.trash));
            assert!(outcome.failed.is_empty() && outcome.skipped.is_empty());
            let trashed = place.trash.list().unwrap();
            assert_eq!(trashed.len(), 1);
            assert_eq!(trashed[0].item.original, place.base.join("to/a"));
            assert_eq!(fs::read_to_string(&trashed[0].item.file).unwrap(), "old");
            assert_eq!(fs::read_to_string(place.base.join("to/a")).unwrap(), "new");
            let undone = place.undo(record(outcome.changes.clone()));
            assert_eq!(undone.failed, Vec::<String>::new());
            assert_eq!(place.tree(), before);
            let redone = place.redo(undone.record);
            assert_eq!(redone.failed, Vec::<String>::new());
            cycle(&place, redone.record);
        }
    }

    #[test]
    fn a_replaced_folder_goes_to_the_trash_and_comes_back() {
        for kind in [Transfer::Copy, Transfer::Move] {
            let place = place();
            place.file("from/d/new", "new");
            place.file("to/d/old", "old");
            place.file("to/d/deep/old", "old");
            let outcome = replace(&place, kind, "d", Some(&place.trash));
            assert!(outcome.failed.is_empty());
            assert!(!there(&place.base.join("to/d/old")));
            assert!(there(&place.base.join("to/d/new")));
            assert_eq!(ops::names_in(&place.base.join("to")).unwrap(), ["d"]);
            cycle(&place, record(outcome.changes));
        }
    }

    #[test]
    fn files_replaced_by_a_merge_come_back() {
        for kind in [Transfer::Copy, Transfer::Move] {
            let place = place();
            place.file("from/d/same", "new");
            place.file("from/d/other", "new");
            place.file("to/d/same", "old");
            place.file("to/d/kept", "old");
            let answer = Merge;
            let outcome = ops::transfer_on(
                &crate::drives::Drives::none(),
                Some(&place.trash),
                kind,
                &[place.base.join("from/d")],
                &place.base.join("to"),
                &Control::new(),
                &answer,
            )
            .unwrap();
            assert!(outcome.failed.is_empty());
            assert_eq!(place.trash.list().unwrap().len(), 1);
            let text = fs::read_to_string(place.base.join("to/d/same")).unwrap();
            assert_eq!(text, "new");
            cycle(&place, record(outcome.changes));
        }
    }

    #[test]
    fn a_replaced_file_is_removed_without_a_trash() {
        let place = place();
        let nowhere = Trash::with("/proc/none/Trash".into(), Vec::new());
        for trash in [None, Some(&nowhere)] {
            place.file("from/a", "new");
            place.file("to/a", "old");
            let outcome = replace(&place, Transfer::Copy, "a", trash);
            assert!(outcome.failed.is_empty());
            let to = place.base.join("to/a");
            let from = place.base.join("from/a");
            assert_eq!(outcome.changes, [Change::Copied { from, to }]);
            assert_eq!(place.tree(), ["from/", "from/a=new", "to/", "to/a=new"]);
        }
        assert!(place.trash.is_empty());
    }

    #[test]
    fn a_hard_link_that_is_replaced_by_itself_stays_out_of_the_trash() {
        let place = place();
        let source = place.file("from/a", "same");
        fs::hard_link(&source, place.base.join("to/a")).unwrap();
        let outcome = replace(&place, Transfer::Move, "a", Some(&place.trash));
        assert!(outcome.failed.is_empty());
        assert!(place.trash.is_empty());
        assert_eq!(place.tree(), ["from/", "to/", "to/a=same"]);
    }

    #[test]
    fn empty_created_items_are_removed_and_made_again() {
        let place = place();
        let (folder, first) = ops::create_folder(&place.base.join("to"), "d").unwrap();
        fs::set_permissions(&folder, Permissions::from_mode(0o750)).unwrap();
        let (file, second) = ops::create_file(&place.base.join("to"), "f", None).unwrap();
        let undone = place.undo(record(vec![first, second]));
        assert_eq!(undone.touched, [file.clone(), folder.clone()]);
        assert!(place.trash.is_empty());
        assert_eq!(place.tree(), ["from/", "to/"]);
        let redone = place.redo(undone.record);
        assert_eq!(
            redone.record.changes,
            [Change::Created(folder.clone()), Change::Created(file)]
        );
        assert_eq!(place.tree(), ["from/", "to/", "to/d/", "to/f="]);
        assert_eq!(mode(&folder), 0o750);
        cycle(&place, redone.record);
    }

    #[test]
    fn created_items_with_contents_go_to_the_trash_and_come_back() {
        let place = place();
        let (file, change) = ops::write_new_file(&place.base.join("to"), "f.txt", b"text").unwrap();
        let folder = place.base.join("to/d");
        place.file("to/d/x", "x");
        let undone = place.undo(record(vec![change, Change::Created(folder.clone())]));
        assert_eq!(undone.failed, Vec::<String>::new());
        assert!(!there(&file) && !there(&folder));
        assert_eq!(place.trash.list().unwrap().len(), 2);
        let redone = place.redo(undone.record);
        assert_eq!(
            place.tree(),
            ["from/", "to/", "to/d/", "to/d/x=x", "to/f.txt=text"]
        );
        assert!(place.trash.is_empty());
        cycle(&place, redone.record);
    }

    #[test]
    fn copies_are_trashed_and_restored() {
        let place = place();
        let source = place.file("from/t/x", "x");
        let empty = place.file("from/empty", "");
        let sources = [source.parent().unwrap().to_path_buf(), empty];
        let outcome = ops::transfer(
            ops::Transfer::Copy,
            &sources,
            &place.base.join("to"),
            &Control::new(),
            &Answer(Resolution::Cancel),
        )
        .unwrap();
        cycle(&place, record(outcome.changes));
        assert!(there(&source));
    }

    #[test]
    fn a_copy_can_be_made_again_from_its_source() {
        let place = place();
        let from = place.file("from/a", "a");
        let to = place.base.join("to/new/a");
        let change = Change::Copied {
            from: from.clone(),
            to: to.clone(),
        };
        let redone = place.redo(record(vec![change.clone()]));
        assert_eq!(redone.record.changes, std::slice::from_ref(&change));
        assert_eq!(redone.touched, std::slice::from_ref(&to));
        assert_eq!(fs::read_to_string(&to).unwrap(), "a");
        fs::write(&to, "mine").unwrap();
        let refused = place.redo(record(vec![change.clone()]));
        assert_eq!(refused.failed, [format!("{} already exists", to.display())]);
        assert!(refused.record.changes.is_empty());
        assert_eq!(fs::read_to_string(&to).unwrap(), "mine");
        fs::remove_file(&from).unwrap();
        fs::remove_file(&to).unwrap();
        let refused = place.redo(record(vec![change]));
        assert_eq!(
            refused.failed,
            [format!("{} no longer exists", from.display())]
        );
    }

    #[test]
    fn moves_go_back_and_forth() {
        let place = place();
        let first = place.file("from/a", "a");
        let second = place.file("from/d/x", "x");
        let sources = [first, second.parent().unwrap().to_path_buf()];
        let outcome = ops::transfer(
            ops::Transfer::Move,
            &sources,
            &place.base.join("to"),
            &Control::new(),
            &Answer(Resolution::Cancel),
        )
        .unwrap();
        cycle(&place, record(outcome.changes));
    }

    #[test]
    fn a_move_never_replaces_what_took_the_old_place() {
        let place = place();
        let to = place.file("to/a", "moved");
        let from = place.file("from/a", "newer");
        let change = Change::Moved {
            from: from.clone(),
            to: to.clone(),
        };
        let undone = place.undo(record(vec![change]));
        assert_eq!(
            undone.failed,
            [format!("{} already exists", from.display())]
        );
        assert!(undone.record.changes.is_empty() && undone.touched.is_empty());
        assert_eq!(fs::read_to_string(&from).unwrap(), "newer");
        assert_eq!(fs::read_to_string(&to).unwrap(), "moved");
    }

    #[test]
    fn undoing_a_move_makes_missing_parents() {
        let place = place();
        let to = place.file("to/a", "a");
        let from = place.base.join("from/gone/deep/a");
        let undone = place.undo(record(vec![Change::Moved {
            from: from.clone(),
            to: to.clone(),
        }]));
        assert_eq!(undone.touched, [from.clone(), to]);
        assert_eq!(fs::read_to_string(from).unwrap(), "a");
    }

    #[test]
    fn a_rename_and_its_undo() {
        let place = place();
        let path = place.file("from/name", "x");
        let (_, change) = ops::rename(&path, "Name").unwrap();
        cycle(&place, record(vec![change]));
        assert_eq!(place.tree(), ["from/", "from/Name=x", "to/"]);
    }

    #[test]
    fn merged_copies_leave_the_old_children() {
        let place = place();
        place.file("from/t/new", "n");
        place.file("from/t/sub/deep", "d");
        place.file("to/t/own", "o");
        place.file("to/t/sub/own", "o");
        let before = place.tree();
        let outcome = ops::transfer(
            ops::Transfer::Copy,
            &[place.base.join("from/t")],
            &place.base.join("to"),
            &Control::new(),
            &Answer(Resolution::Merge),
        )
        .unwrap();
        let undone = place.undo(record(outcome.changes));
        assert_eq!(place.tree(), before);
        let redone = place.redo(undone.record);
        cycle(&place, redone.record);
    }

    #[test]
    fn merged_moves_are_undone_exactly() {
        let place = place();
        place.file("from/t/new", "n");
        place.file("from/t/sub/deep", "d");
        fs::create_dir(place.base.join("from/t/empty")).unwrap();
        place.file("to/t/sub/own", "o");
        fs::create_dir(place.base.join("to/t/empty")).unwrap();
        fs::set_permissions(place.base.join("from/t/sub"), Permissions::from_mode(0o711)).unwrap();
        let before = place.tree();
        let outcome = ops::transfer(
            ops::Transfer::Move,
            &[place.base.join("from/t")],
            &place.base.join("to"),
            &Control::new(),
            &Answer(Resolution::Merge),
        )
        .unwrap();
        assert!(!there(&place.base.join("from/t")));
        let undone = place.undo(record(outcome.changes));
        assert_eq!(undone.failed, Vec::<String>::new());
        assert_eq!(place.tree(), before);
        assert_eq!(mode(&place.base.join("from/t/sub")), 0o711);
        let redone = place.redo(undone.record);
        cycle(&place, redone.record);
        assert!(!there(&place.base.join("from/t")));
    }

    #[test]
    fn a_folder_from_a_selection_is_undone_as_one() {
        let place = place();
        let paths = [place.file("from/a", "a"), place.file("from/b", "b")];
        let before = place.tree();
        let outcome = ops::folder_from_selection(
            &place.base.join("from"),
            "Group",
            &paths,
            &Control::new(),
            &Answer(Resolution::Cancel),
        )
        .unwrap();
        let undone = place.undo(record(outcome.changes));
        assert_eq!(place.tree(), before);
        assert!(place.trash.is_empty());
        cycle(&place, place.redo(undone.record).record);
    }

    #[test]
    fn a_created_folder_with_stuck_items_is_kept() {
        let place = place();
        let folder = place.base.join("to/Group");
        let inside = place.file("to/Group/a", "moved");
        let from = place.file("from/a", "newer");
        let undone = place.undo(record(vec![
            Change::Created(folder.clone()),
            Change::Moved {
                from,
                to: inside.clone(),
            },
        ]));
        assert_eq!(undone.failed.len(), 2);
        assert!(undone.failed[1].contains("could not be put back"));
        assert_eq!(fs::read_to_string(inside).unwrap(), "moved");
        assert!(place.trash.is_empty());
    }

    #[test]
    fn links_are_removed_only_when_unchanged() {
        let place = place();
        let target = place.file("from/a", "a");
        let outcome = ops::transfer(
            ops::Transfer::Link,
            std::slice::from_ref(&target),
            &place.base.join("to"),
            &Control::new(),
            &Answer(Resolution::Cancel),
        )
        .unwrap();
        let link = place.base.join("to/a");
        cycle(&place, record(outcome.changes.clone()));
        assert_eq!(fs::read_link(&link).unwrap(), target);
        let refused = place.redo(record(outcome.changes.clone()));
        assert_eq!(refused.failed.len(), 1);
        fs::remove_file(&link).unwrap();
        symlink("/elsewhere", &link).unwrap();
        let refused = place.undo(record(outcome.changes.clone()));
        assert_eq!(
            refused.failed,
            [format!("{} is no longer the same link", link.display())]
        );
        fs::remove_file(&link).unwrap();
        fs::write(&link, "file").unwrap();
        assert_eq!(place.undo(record(outcome.changes)).failed.len(), 1);
        assert_eq!(fs::read_to_string(link).unwrap(), "file");
    }

    #[test]
    fn trashing_is_undone_and_redone_with_a_new_item() {
        let place = place();
        let paths = [place.file("from/a", "a"), place.file("from/d/x", "x")];
        let outcome = ops::trash_with(
            &place.trash,
            &[paths[0].clone(), paths[1].parent().unwrap().to_path_buf()],
            &Control::new(),
            &Answer(Resolution::Cancel),
        )
        .unwrap();
        let undone = place.undo(record(outcome.changes));
        assert!(place.trash.is_empty());
        assert_eq!(undone.touched.len(), 2);
        place.trash.put(&place.file("to/a", "in the way")).unwrap();
        let redone = place.redo(undone.record);
        match &redone.record.changes[0] {
            Change::Trashed(item) => {
                assert_eq!(item.original, paths[0]);
                assert_eq!(item.file, place.base.join("Trash/files/a (2)"));
            }
            other => panic!("{other:?}"),
        }
        cycle(&place, redone.record);
    }

    #[test]
    fn restoring_never_replaces_and_reports_an_emptied_trash() {
        let place = place();
        let path = place.file("from/a", "old");
        let item = place.trash.put(&path).unwrap();
        fs::write(&path, "new").unwrap();
        let undone = place.undo(record(vec![Change::Trashed(item.clone())]));
        assert_eq!(
            undone.failed,
            [format!("{} already exists", path.display())]
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(fs::read_to_string(&item.file).unwrap(), "old");
        place.trash.empty(&Control::new()).unwrap();
        for undone in [
            place.undo(record(vec![Change::Trashed(item.clone())])),
            place.redo(record(vec![Change::Restored(item)])),
        ] {
            assert_eq!(undone.failed, ["a is no longer in the trash"]);
        }
    }

    #[test]
    fn restoring_is_undone_by_trashing_again() {
        let place = place();
        let path = place.file("from/a", "a");
        let item = place.trash.put(&path).unwrap();
        let outcome = ops::restore_with(
            &place.trash,
            &[item],
            &Control::new(),
            &Answer(Resolution::Cancel),
        )
        .unwrap();
        cycle(&place, record(outcome.changes));
        assert_eq!(fs::read_to_string(path).unwrap(), "a");
    }

    #[test]
    fn modes_swap_and_refuse_later_changes() {
        let place = place();
        let path = place.file("from/a", "a");
        fs::set_permissions(&path, Permissions::from_mode(0o755)).unwrap();
        let change = Change::Mode {
            path: path.clone(),
            old: 0o640,
            new: 0o755,
        };
        let undone = place.undo(record(vec![change.clone()]));
        assert_eq!(undone.record.changes, std::slice::from_ref(&change));
        assert_eq!(mode(&path), 0o640);
        assert!(place.undo(record(vec![change.clone()])).failed.is_empty());
        let redone = place.redo(undone.record);
        assert_eq!(mode(&path), 0o755);
        fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
        let refused = place.undo(redone.record);
        assert_eq!(
            refused.failed,
            [format!(
                "The permissions of {} have been changed since",
                path.display()
            )]
        );
        assert_eq!(mode(&path), 0o600);
        fs::remove_file(&path).unwrap();
        assert_eq!(place.undo(record(vec![change])).failed.len(), 1);
    }

    #[test]
    fn missing_items_are_reported_and_the_rest_goes_on() {
        let place = place();
        let good = place.file("to/good", "g");
        let missing = place.base.join("to/missing");
        let undone = place.undo(record(vec![
            Change::Moved {
                from: place.base.join("from/good"),
                to: good,
            },
            Change::Created(missing.clone()),
            Change::Copied {
                from: "/x".into(),
                to: missing.clone(),
            },
            Change::Moved {
                from: place.base.join("from/missing"),
                to: missing.clone(),
            },
            Change::Linked {
                target: "/x".into(),
                link: missing.clone(),
            },
        ]));
        assert_eq!(
            undone.failed,
            vec![format!("{} no longer exists", missing.display()); 4]
        );
        assert_eq!(undone.record.changes.len(), 1);
        assert_eq!(place.tree(), ["from/", "from/good=g", "to/"]);
    }

    #[test]
    fn changes_are_undone_last_first() {
        let place = place();
        place.file("to/c", "x");
        let step = |from: &str, to: &str| Change::Moved {
            from: place.base.join(from),
            to: place.base.join(to),
        };
        let chain = vec![step("from/a", "from/b"), step("from/b", "to/c")];
        let undone = place.undo(record(chain.clone()));
        assert_eq!(undone.failed, Vec::<String>::new());
        assert_eq!(undone.record.changes, chain);
        assert_eq!(place.tree(), ["from/", "from/a=x", "to/"]);
        cycle(&place, place.redo(undone.record).record);
    }

    #[test]
    fn cancelling_keeps_the_rest_for_another_try() {
        let place = place();
        let changes = vec![
            Change::Created(place.file("to/a", "a")),
            Change::Created(place.file("to/b", "b")),
        ];
        let control = Control::new();
        control.cancel();
        let undone = undo_with(&place.trash, record(changes.clone()), &control).unwrap();
        assert_eq!(undone.failed, ["Cancelled"]);
        assert!(undone.record.changes.is_empty());
        assert_eq!(undone.remaining, changes);
        let redone = redo_with(&place.trash, record(changes.clone()), &control).unwrap();
        assert_eq!(redone.remaining, changes);
        assert_eq!(place.tree(), ["from/", "to/", "to/a=a", "to/b=b"]);
    }

    #[test]
    fn a_created_item_whose_kind_is_unknown_is_not_guessed() {
        let place = place();
        let path = place.base.join("to/a");
        let redone = place.redo(record(vec![Change::Created(path.clone())]));
        assert_eq!(
            redone.failed,
            [format!("{} cannot be created again", path.display())]
        );
        place.file("to/a", "a");
        let redone = place.redo(record(vec![
            Change::Created(path.clone()),
            Change::Made {
                path: path.clone(),
                folder: false,
                mode: 0o644,
            },
            Change::Made {
                path: path.clone(),
                folder: true,
                mode: 0o755,
            },
        ]));
        assert_eq!(redone.failed.len(), 3);
        assert_eq!(fs::read_to_string(path).unwrap(), "a");
    }

    #[test]
    fn removed_folders_are_only_removed_again_when_empty() {
        let place = place();
        let folder = place.base.join("to/d");
        place.file("to/d/x", "x");
        let change = Change::Removed {
            path: folder.clone(),
            mode: 0o755,
        };
        let redone = place.redo(record(vec![change.clone()]));
        assert_eq!(
            redone.failed,
            [format!("The folder {} is not empty", folder.display())]
        );
        assert!(place.undo(record(vec![change.clone()])).failed.is_empty());
        fs::remove_dir_all(&folder).unwrap();
        fs::write(&folder, "file").unwrap();
        assert_eq!(place.undo(record(vec![change])).failed.len(), 1);
        assert_eq!(fs::read_to_string(folder).unwrap(), "file");
    }

    #[test]
    fn a_partly_failed_move_by_copy_is_undone_exactly() {
        let place = place();
        let tree = place.base.join("from/t");
        place.file("from/t/a", "a");
        place.file("from/t/sub/b", "b");
        place.file("to/t/a", "a");
        place.file("to/t/sub/b", "b");
        fs::remove_file(tree.join("a")).unwrap();
        fs::remove_dir_all(tree.join("sub")).unwrap();
        place.file("from/t/kept", "k");
        let target = place.base.join("to/t");
        let step = |name: &str| Change::Moved {
            from: tree.join(name),
            to: target.join(name),
        };
        let changes = vec![Change::Created(target.clone()), step("a"), step("sub")];
        let undone = place.undo(record(changes));
        assert_eq!(undone.failed, Vec::<String>::new());
        assert_eq!(
            place.tree(),
            [
                "from/",
                "from/t/",
                "from/t/a=a",
                "from/t/kept=k",
                "from/t/sub/",
                "from/t/sub/b=b",
                "to/"
            ]
        );
        cycle(&place, place.redo(undone.record).record);
    }

    #[test]
    fn undone_moves_go_back_in_reverse_order() {
        let changes = [
            Change::Moved {
                from: "/a".into(),
                to: "/b".into(),
            },
            Change::Created("/x".into()),
            Change::Moved {
                from: "/b/c".into(),
                to: "/b/d".into(),
            },
        ];
        let pair = |from: &str, to: &str| (PathBuf::from(from), PathBuf::from(to));
        assert_eq!(
            moves(&changes, false),
            [pair("/a", "/b"), pair("/b/c", "/b/d")]
        );
        assert_eq!(
            moves(&changes, true),
            [pair("/b/d", "/b/c"), pair("/b", "/a")]
        );
    }

    struct Asked(Reply, RefCell<Vec<Question>>);

    impl Observer for Asked {
        fn progress(&self, _: &Progress) {}

        fn conflict(&self, _: &Conflict) -> Decision {
            Decision {
                resolution: Resolution::Cancel,
                for_all: true,
            }
        }

        fn failure(&self, _: &Path, _: &Error) -> OnFailure {
            OnFailure::Cancel
        }

        fn question(&self, question: &Question) -> Answered {
            self.1.borrow_mut().push(question.clone());
            Answered {
                reply: self.0.clone(),
                for_all: false,
            }
        }
    }

    #[test]
    fn a_copy_without_a_trash_is_deleted_only_after_a_question() {
        let place = place();
        let nowhere = Trash::with(PathBuf::from("/proc/zestfiles/Trash"), Vec::new());
        let from = place.file("from/a", "a");
        let copies = [place.file("to/a", "a"), place.file("to/new/b", "b")];
        let new = place.base.join("to/new");
        let empty = place.file("to/empty", "");
        let copied = |to: &Path| Change::Copied {
            from: from.clone(),
            to: to.to_path_buf(),
        };
        let made = || {
            record(vec![
                Change::Created(empty.clone()),
                copied(&copies[0]),
                Change::Created(new.clone()),
                copied(&copies[1]),
            ])
        };
        let undo = |reply: Reply| {
            let asked = Asked(reply, RefCell::default());
            let undone = undo_on(&nowhere, made(), &Control::new(), &asked).unwrap();
            assert_eq!(
                asked.1.take(),
                [Question::NoTrash {
                    paths: vec![new.clone(), copies[0].clone()],
                    total: 3,
                    again: false,
                }]
            );
            assert_eq!(undone.failed, Vec::<String>::new());
            undone
        };
        let before = place.tree();
        let undone = undo(Reply::Cancel);
        assert_eq!(undone.remaining, made().changes);
        assert!(undone.record.changes.is_empty());
        assert_eq!(place.tree(), before);

        let refused = undo_with(&nowhere, record(vec![copied(&copies[0])]), &Control::new());
        assert_eq!(refused.unwrap().failed.len(), 1);
        assert_eq!(place.tree(), before);

        let undone = undo(Reply::Skip);
        assert_eq!(undone.remaining, made().changes[1..]);
        assert!(!there(&empty));
        assert_eq!(
            place.tree(),
            [
                "from/",
                "from/a=a",
                "to/",
                "to/a=a",
                "to/new/",
                "to/new/b=b"
            ]
        );

        fs::write(&empty, "").unwrap();
        let undone = undo(Reply::Delete);
        assert_eq!(place.tree(), ["from/", "from/a=a", "to/"]);
        assert!(undone.remaining.is_empty());
        let redone = place.redo(undone.record);
        assert_eq!(redone.failed, Vec::<String>::new());
        assert_eq!(fs::read_to_string(&copies[0]).unwrap(), "a");
        assert_eq!(fs::read_to_string(&copies[1]).unwrap(), "a");
    }
}
