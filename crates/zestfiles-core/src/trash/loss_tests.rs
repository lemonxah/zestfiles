use super::*;
use crate::Progress;
use crate::drives::Place;
use crate::ops::{Conflict, Decision, Observer, OnFailure, hold, restore_with, trash_with};
use crate::undo::{Change, Record, redo_with, undo_with};
use std::cell::{Cell, RefCell};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use tempfile::{TempDir, tempdir};

struct World {
    _root: TempDir,
    base: PathBuf,
    disk: PathBuf,
    own: PathBuf,
    trash: Trash,
}

fn world() -> World {
    let root = tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let disk = base.join("disk");
    fs::create_dir(&disk).unwrap();
    let trash = Trash::with(base.join("data/Trash"), vec![disk.clone()]);
    World {
        _root: root,
        own: disk.join(format!(".Trash-{}", user())),
        base,
        disk,
        trash,
    }
}

impl World {
    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.base.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }
}

fn text(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn a_drive_whose_trash_points_elsewhere_reaches_nothing_outside() {
    for linked in ["files", "info"] {
        let world = world();
        let document = world.file("home/document", "mine");
        world.file(
            "home/document.trashinfo",
            "[Trash Info]\nPath=a\nDeletionDate=2020-01-01T10:00:00\n",
        );
        fs::create_dir_all(
            world
                .own
                .join(if linked == "files" { "info" } else { "files" }),
        )
        .unwrap();
        symlink(world.base.join("home"), world.own.join(linked)).unwrap();
        let info = "[Trash Info]\nPath=document\nDeletionDate=2020-01-01T10:00:00\n";
        fs::write(world.own.join("info/document.trashinfo"), info).unwrap();
        assert!(world.trash.list().unwrap().is_empty(), "{linked}");
        assert!(world.trash.is_empty());
        let old = world
            .trash
            .erase_older_than(1, SystemTime::now(), &Control::new())
            .unwrap();
        assert_eq!(old.count, 0);
        world.trash.empty(&Control::new()).unwrap();
        assert_eq!(text(&document), "mine");
        assert!(exists(&world.base.join("home/document.trashinfo")));
    }
}

#[test]
fn an_item_of_a_drive_is_not_restored_through_a_link_to_another_place() {
    let world = world();
    fs::create_dir(world.base.join("home")).unwrap();
    symlink(world.base.join("home"), world.disk.join("album")).unwrap();
    fs::create_dir_all(world.own.join("files")).unwrap();
    fs::create_dir_all(world.own.join("info")).unwrap();
    for path in ["album/start", "album/deep/start"] {
        fs::write(world.own.join("files/start"), "run").unwrap();
        let info = format!("[Trash Info]\nPath={path}\nDeletionDate=2020-01-01T10:00:00\n");
        fs::write(world.own.join("info/start.trashinfo"), info).unwrap();
        let item = world.trash.list().unwrap().remove(0).item;
        assert!(world.trash.restore(&item).is_err());
        assert!(names_in(&world.base.join("home")).unwrap().is_empty());
        assert_eq!(text(world.own.join("files/start")), "run");
    }
}

#[test]
fn a_name_that_was_used_again_in_the_trash_is_another_item() {
    let world = world();
    let first = world.file("one/a", "first");
    let old = world.trash.put(&first).unwrap();
    world.trash.empty(&Control::new()).unwrap();
    let second = world.file("two/a", "second");
    let new = world.trash.put(&second).unwrap();
    assert_eq!(old.file, new.file);
    assert!(world.trash.restore(&old).is_err());
    assert!(world.trash.erase(&old, &Control::new()).is_err());
    let record = Record {
        label: "trash".into(),
        changes: vec![Change::Trashed(old)],
    };
    let undone = undo_with(&world.trash, record, &Control::new()).unwrap();
    assert_eq!(undone.failed.len(), 1);
    assert!(!exists(&first));
    assert_eq!(world.trash.restore(&new).unwrap(), second);
}

#[test]
fn emptying_leaves_what_is_being_restored() {
    let world = world();
    let item = world.trash.put(&world.file("a/file", "wanted")).unwrap();
    let folder = world.file("b/folder/file", "wanted");
    let other = world.trash.put(folder.parent().unwrap()).unwrap();
    let locks = [&item.file, &other.file].map(|path| hold(path).unwrap());
    let error = world.trash.empty(&Control::new()).unwrap_err().to_string();
    assert_eq!(error, "file is in use by another task");
    assert!(world.trash.erase(&item, &Control::new()).is_err());
    assert!(exists(&item.file) && exists(&item.info));
    assert!(exists(&other.file.join("file")) && exists(&other.info));
    drop(locks);
    assert_eq!(world.trash.empty(&Control::new()).unwrap(), 2);
}

#[test]
fn an_item_that_is_restored_from_another_drive_is_locked_until_it_is_there() {
    let world = world();
    let path = world.file("a/folder/file", "wanted");
    let item = world.trash.put(path.parent().unwrap()).unwrap();
    let (trash, seen) = (world.trash.clone(), Cell::new(false));
    let observer = Meanwhile(|progress: &Progress| {
        if progress.done_bytes > 0 && !exists(&path) {
            assert!(trash.empty(&Control::new()).is_err());
            seen.set(true);
        }
    });
    let control = Control::new();
    let mut engine = Engine::new(Transfer::Move, &control, &observer)
        .without_renames()
        .reporting_always();
    engine.restore(&world.trash, &[item]).unwrap();
    assert!(seen.get());
    assert_eq!(text(&path), "wanted");
    assert!(world.trash.is_empty());
}

#[test]
fn an_item_that_comes_while_the_trash_is_emptied_keeps_its_place() {
    let world = world();
    let path = world.file("work/a", "a");
    let trash = world.trash.clone();
    let slow = move |from: &Path, to: &Path| {
        trash.empty(&Control::new()).unwrap();
        fs::rename(from, to)
    };
    let item = world.trash.put_by(&path, &device_of, &slow).unwrap();
    assert_eq!(world.trash.list().unwrap()[0].item, item);
    assert_eq!(world.trash.restore(&item).unwrap(), path);
}

#[test]
fn emptying_removes_only_what_was_there_when_it_began() {
    let world = world();
    let control = Control::new();
    world.trash.put(&world.file("work/a", "a")).unwrap();
    let store = world.trash.home_store();
    let before = store.read_item(OsStr::new("a"));
    world.trash.restore(&before).unwrap();
    fs::rename(world.base.join("work"), world.base.join("other")).unwrap();
    let again = world.trash.put(&world.base.join("other/a")).unwrap();
    assert!(!world.trash.empty_one(&store, &before, &control).unwrap());
    assert_eq!(text(&again.file), "a");
    assert!(world.trash.empty_one(&store, &again, &control).unwrap());
    assert!(!exists(&again.file) && !exists(&again.info));
}

#[test]
fn an_unfinished_copy_in_the_trash_is_neither_listed_nor_removed() {
    let world = world();
    world.trash.put(&world.file("work/a", "a")).unwrap();
    let part = world.base.join("data/Trash/files/.b.zestfiles-part");
    fs::write(&part, "b").unwrap();
    let lock = hold(&part).unwrap();
    assert_eq!(world.trash.list().unwrap().len(), 1);
    assert_eq!(world.trash.empty(&Control::new()).unwrap(), 1);
    assert!(exists(&part));
    drop(lock);
    assert_eq!(world.trash.list().unwrap().len(), 1);
    assert_eq!(world.trash.empty(&Control::new()).unwrap(), 1);
}

struct Meanwhile<F: Fn(&Progress)>(F);

impl<F: Fn(&Progress)> Observer for Meanwhile<F> {
    fn progress(&self, progress: &Progress) {
        (self.0)(progress);
    }

    fn conflict(&self, conflict: &Conflict) -> Decision {
        panic!("{conflict:?}")
    }

    fn failure(&self, _: &Path, error: &Error) -> OnFailure {
        panic!("{error}")
    }
}

fn joined(file_system: &'static str) -> (World, Trash) {
    let world = world();
    let home = world.base.join("data");
    fs::create_dir(&home).unwrap();
    let drives = Drives::with(move |path| {
        let id = if path.starts_with("/proc") {
            "other"
        } else {
            "one"
        };
        Some(Place {
            id: id.into(),
            file_system: file_system.into(),
            ..Place::default()
        })
    });
    let trash = Trash::with(world.base.join("data/Trash"), Vec::new()).on(drives);
    (world, trash)
}

fn subvolumes(path: &Path) -> io::Result<u64> {
    let inner = path.components().any(|part| part.as_os_str() == "inner");
    Ok(if inner { 2 } else { 1 })
}

fn put_across(trash: &Trash, path: &Path, engine: &mut Engine<'_>) -> Result<TrashItem> {
    let mut crossing = |from: &Path, _: &Path| -> Result<()> {
        Err(io::Error::from(io::ErrorKind::CrossesDevices)).at(from)
    };
    trash.put_through(path, &subvolumes, &mut crossing, engine)
}

#[test]
fn an_item_of_another_subvolume_goes_to_the_home_trash() {
    let (world, trash) = joined("btrfs");
    let file = world.file("inner/folder/file", "text");
    let folder = file.parent().unwrap().to_path_buf();
    let (refused, copied) = trash.ways_by(std::slice::from_ref(&folder), &subvolumes);
    assert!(refused.is_empty());
    assert!(copied.contains(&folder));
    let control = Control::new();
    let mut engine = Engine::strict(Transfer::Move, &control);
    let item = put_across(&trash, &folder, &mut engine).unwrap();
    assert!(!exists(&folder));
    assert_eq!(item.file, world.base.join("data/Trash/files/folder"));
    assert_eq!(item.original, folder);
    assert_eq!(trash.list().unwrap()[0].item, item);
    assert_eq!(trash.restore(&item).unwrap(), folder);
    assert_eq!(text(&file), "text");
}

#[test]
fn a_copy_into_the_home_trash_shows_progress_and_can_be_undone() {
    let (world, trash) = joined("btrfs");
    let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
        return;
    };
    if device_of(other.path()).unwrap() == device_of(&world.base).unwrap() {
        return;
    }
    let folder = other.path().canonicalize().unwrap().join("folder");
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("file"), "x".repeat(5000)).unwrap();
    let last = RefCell::new(Progress::default());
    let observer = Meanwhile(|progress: &Progress| *last.borrow_mut() = progress.clone());
    let control = Control::new();
    let paths = std::slice::from_ref(&folder);
    let outcome = trash_with(&trash, paths, &control, &observer).unwrap();
    assert!(!exists(&folder));
    let shown = last.borrow().clone();
    assert_eq!((shown.done_bytes, shown.total_bytes), (5000, 5000));
    assert_eq!((shown.done_items, shown.total_items), (2, 2));
    let record = Record {
        label: "trash".into(),
        changes: outcome.changes,
    };
    assert_eq!(record.changes.len(), 1);
    let undone = undo_with(&trash, record, &control).unwrap();
    assert!(undone.failed.is_empty());
    assert_eq!(text(folder.join("file")).len(), 5000);
    let redone = redo_with(&trash, undone.record, &control).unwrap();
    assert!(redone.failed.is_empty() && !exists(&folder));
    let item = trash.list().unwrap().remove(0).item;
    restore_with(&trash, &[item], &control, &observer).unwrap();
    assert_eq!(last.borrow().total_bytes, 5000);
    assert!(exists(&folder.join("file")));
}

#[test]
fn other_file_systems_and_drives_are_not_copied_into_the_home_trash() {
    let (world, trash) = joined("ext4");
    let file = world.file("inner/file", "text");
    let paths = [file.clone()];
    assert_eq!(trash.ways_by(&paths, &subvolumes).0, paths);
    let control = Control::new();
    let mut engine = Engine::strict(Transfer::Move, &control);
    let error = put_across(&trash, &file, &mut engine).unwrap_err();
    assert!(matches!(error, Error::NoTrash(_)));
    assert_eq!(text(&file), "text");
    let (world, _) = joined("btrfs");
    let file = world.file("inner/file", "text");
    let far = Drives::with(|path| {
        Some(Place {
            id: path.components().count().to_string(),
            file_system: "btrfs".into(),
            ..Place::default()
        })
    });
    let trash = Trash::with(world.base.join("data/Trash"), Vec::new()).on(far);
    let paths = [file];
    assert_eq!(trash.ways_by(&paths, &subvolumes).0, paths);
}

#[test]
fn a_home_trash_that_cannot_be_used_takes_nothing_from_another_subvolume() {
    let (world, trash) = joined("btrfs");
    let file = world.file("inner/file", "text");
    fs::write(world.base.join("data/Trash"), "a file").unwrap();
    let paths = [file.clone()];
    assert_eq!(trash.ways_by(&paths, &subvolumes).0, paths);
    let control = Control::new();
    let mut engine = Engine::strict(Transfer::Move, &control);
    let error = put_across(&trash, &file, &mut engine).unwrap_err();
    assert!(matches!(error, Error::NoTrash(_)));
    assert_eq!(text(&file), "text");
}

#[test]
fn a_stopped_or_failed_copy_into_the_trash_leaves_the_item_alone() {
    for stops in [true, false] {
        let (world, trash) = joined("btrfs");
        let file = world.file("inner/folder/file", "text");
        let folder = file.parent().unwrap().to_path_buf();
        if !stops {
            drop(UnixListener::bind(folder.join("socket")).unwrap());
        }
        let control = Control::new();
        let held = control.clone();
        let observer = Meanwhile(move |progress: &Progress| {
            if stops && progress.done_bytes > 0 {
                held.cancel();
            }
        });
        let mut engine = Engine::new(Transfer::Move, &control, &observer)
            .without_renames()
            .reporting_always();
        let result = engine.exactly(|engine| put_across(&trash, &folder, engine));
        assert_eq!(matches!(result, Err(Error::Cancelled)), stops);
        assert!(result.is_err());
        assert_eq!(text(&file), "text");
        assert!(
            names_in(&world.base.join("data/Trash/files"))
                .unwrap()
                .is_empty()
        );
        assert!(
            names_in(&world.base.join("data/Trash/info"))
                .unwrap()
                .is_empty()
        );
    }
}

#[test]
fn a_folder_with_items_that_cannot_be_removed_is_found_before_it_is_copied() {
    let world = world();
    let file = world.file("folder/sub/file", "text");
    let sub = file.parent().unwrap();
    fs::set_permissions(sub, fs::Permissions::from_mode(0o500)).unwrap();
    assert_eq!(unmovable(&world.base.join("folder")), None);
    fs::set_permissions(sub, fs::Permissions::from_mode(0o700)).unwrap();
    if user() != 0 {
        assert_eq!(unmovable(Path::new("/usr")), Some("/usr".into()));
        symlink("/usr", sub.join("link")).unwrap();
        assert_eq!(unmovable(&world.base.join("folder")), None);
    }
}
