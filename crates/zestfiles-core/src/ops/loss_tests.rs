use super::names::exists;
use super::*;
use crate::drives::Place;
use std::cell::RefCell;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::sync::{Arc, Mutex};
use tempfile::{TempDir, tempdir};

type Act = Box<dyn Fn(&Progress)>;
type Decide = Box<dyn Fn(usize, &Conflict) -> (Resolution, bool)>;

#[derive(Default)]
struct Script {
    decide: Option<Decide>,
    act: Option<Act>,
    conflicts: RefCell<Vec<(PathBuf, PathBuf)>>,
    failures: RefCell<Vec<String>>,
}

impl Script {
    fn deciding(decide: impl Fn(usize, &Conflict) -> (Resolution, bool) + 'static) -> Self {
        Self {
            decide: Some(Box::new(decide)),
            ..Self::default()
        }
    }

    fn acting(mut self, act: impl Fn(&Progress) + 'static) -> Self {
        self.act = Some(Box::new(act));
        self
    }
}

impl Observer for Script {
    fn progress(&self, progress: &Progress) {
        if let Some(act) = &self.act {
            act(progress);
        }
    }

    fn conflict(&self, conflict: &Conflict) -> Decision {
        let number = self.conflicts.borrow().len();
        self.conflicts
            .borrow_mut()
            .push((conflict.source.path.clone(), conflict.target.path.clone()));
        let Some(decide) = &self.decide else {
            panic!("unexpected conflict: {conflict:?}");
        };
        let (resolution, for_all) = decide(number, conflict);
        Decision {
            resolution,
            for_all,
        }
    }

    fn failure(&self, _: &Path, error: &Error) -> OnFailure {
        self.failures.borrow_mut().push(error.to_string());
        OnFailure::Skip
    }
}

struct World {
    _root: TempDir,
    base: PathBuf,
    to: PathBuf,
}

fn world() -> World {
    let root = tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let to = base.join("to");
    fs::create_dir(&to).unwrap();
    World {
        _root: root,
        base,
        to,
    }
}

impl World {
    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.base.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn run(&self, kind: Transfer, sources: &[PathBuf], observer: &Script) -> Outcome {
        transfer(kind, sources, &self.to, &Control::new(), observer).unwrap()
    }

    fn carry(&self, drives: &Drives, sources: &[PathBuf], observer: &Script) -> Outcome {
        let control = Control::new();
        let engine = Engine::new(Transfer::Move, &control, observer)
            .on(drives)
            .without_renames()
            .reporting_always();
        transfer_with(engine, Transfer::Move, sources, &self.to).unwrap()
    }

    fn texts(&self, folder: &Path) -> Vec<String> {
        let mut texts = Vec::new();
        for name in names_in(folder).unwrap() {
            let path = folder.join(name);
            if path.is_dir() {
                texts.extend(self.texts(&path));
            } else {
                texts.push(text(path));
            }
        }
        texts.sort();
        texts
    }
}

fn age(path: &Path) {
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(old).unwrap();
}

fn text(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn replacing_all_never_replaces_what_the_same_task_has_brought() {
    for kind in [Transfer::Move, Transfer::Copy] {
        for resolution in [Resolution::Overwrite, Resolution::OverwriteOlder] {
            let world = world();
            age(&world.file("to/other", "old"));
            let sources = [
                world.file("a/other", "new"),
                world.file("a/photo", "one"),
                world.file("b/PHOTO", "two"),
                world.file("b/photo", "three"),
                world.file("c/photo", "four"),
            ];
            age(&sources[1]);
            let first = resolution.clone();
            let script = Script::deciding(move |number, conflict| {
                assert_eq!(conflict.own, number > 0);
                match number {
                    0 => (first.clone(), true),
                    1 => (Resolution::KeepBoth, true),
                    _ => panic!("asked too often"),
                }
            });
            let outcome = world.run(kind, &sources, &script);
            assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
            assert_eq!(
                world.texts(&world.to),
                ["four", "new", "one", "three", "two"]
            );
        }
    }
}

#[test]
fn files_in_folders_of_the_same_name_do_not_replace_each_other() {
    let world = world();
    world.file("to/album/cover", "old");
    world.file("a/album/cover", "one");
    world.file("a/album/sub/list", "first list");
    world.file("b/album/cover", "two");
    world.file("b/album/sub/list", "second list");
    let sources = [world.base.join("a/album"), world.base.join("b/album")];
    let script = Script::deciding(|_, conflict| {
        if conflict.can_merge() {
            (Resolution::Merge, true)
        } else if conflict.own {
            (Resolution::Skip, false)
        } else {
            (Resolution::Overwrite, true)
        }
    });
    let outcome = world.run(Transfer::Move, &sources, &script);
    assert_eq!(outcome.skipped.len(), 2);
    assert_eq!(world.texts(&world.to), ["first list", "one"]);
    assert_eq!(world.texts(&world.base.join("b")), ["second list", "two"]);
}

#[test]
fn harmless_answers_for_all_are_not_asked_again() {
    for (resolution, wanted) in [
        (Resolution::Skip, vec!["old", "one"]),
        (Resolution::KeepBoth, vec!["new", "old", "one", "two"]),
    ] {
        let world = world();
        world.file("to/other", "old");
        let sources = [
            world.file("a/other", "new"),
            world.file("a/photo", "one"),
            world.file("b/photo", "two"),
        ];
        let answer = resolution.clone();
        let script = Script::deciding(move |_, _| (answer.clone(), true));
        world.run(Transfer::Move, &sources, &script);
        assert_eq!(script.conflicts.borrow().len(), 1);
        assert_eq!(world.texts(&world.to), wanted);
    }
}

#[test]
fn a_folder_that_holds_a_waiting_item_is_not_replaced() {
    let world = world();
    let sources = [
        world.base.join("from/album"),
        world.file("to/album/inner", "wanted"),
    ];
    world.file("from/album/new", "new");
    let script = Script::deciding(|_, _| (Resolution::Overwrite, false));
    world.run(Transfer::Move, &sources, &script);
    let mut texts = world.texts(&world.base);
    texts.sort();
    assert_eq!(texts, ["new", "wanted"]);
}

#[test]
fn a_target_that_changed_after_the_question_is_not_replaced() {
    for folder in [false, true] {
        let world = world();
        let (source, target) = if folder {
            world.file("from/item/new", "new");
            world.file("to/item/old", "old");
            (world.base.join("from/item"), world.to.join("item"))
        } else {
            (world.file("from/item", "new"), world.file("to/item", "old"))
        };
        let other = world.file("other", "precious");
        let place = target.clone();
        let script =
            Script::deciding(|_, _| (Resolution::Overwrite, false)).acting(move |progress| {
                if progress.done_bytes > 0 && exists(&other) {
                    if place.is_dir() {
                        fs::remove_dir_all(&place).unwrap();
                    }
                    fs::rename(&other, &place).unwrap();
                }
            });
        let outcome = world.carry(&Drives::none(), std::slice::from_ref(&source), &script);
        assert_eq!(outcome.failed.len(), 1);
        assert_eq!(text(&target), "precious");
        assert!(exists(&source));
        assert_eq!(names_in(&world.to).unwrap().len(), 1);
    }
}

#[test]
fn the_new_name_is_on_the_drive_before_the_original_is_removed() {
    let world = world();
    let source = world.file("from/a", "a");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let watch = |what: &'static str| {
        let (log, from, to) = (seen.clone(), source.clone(), world.to.join("a"));
        move |file: &fs::File| {
            let state = (what, file.metadata()?.is_dir(), exists(&from), exists(&to));
            log.lock().unwrap().push(state);
            Ok(())
        }
    };
    let drives = Drives::none()
        .syncing(watch("contents"))
        .settling(watch("name"));
    let outcome = world.carry(&drives, std::slice::from_ref(&source), &Script::default());
    assert!(outcome.failed.is_empty());
    assert_eq!(
        *seen.lock().unwrap(),
        [("contents", true, true, false), ("name", true, true, true)]
    );
    assert!(!exists(&source));
}

#[test]
fn an_original_stays_when_the_drive_does_not_take_the_copy() {
    let failing = |_: &fs::File| Err(rustix::io::Errno::IO.into());
    for (drives, copied) in [
        (Drives::none().syncing(failing), false),
        (Drives::none().settling(failing), true),
    ] {
        let world = world();
        let source = world.file("from/a", "a");
        let outcome = world.carry(&drives, std::slice::from_ref(&source), &Script::default());
        assert_eq!(outcome.failed.len(), 1);
        assert_eq!(outcome.changes.len(), usize::from(copied));
        assert_eq!(text(&source), "a");
        assert_eq!(exists(&world.to.join("a")), copied);
        assert_eq!(names_in(&world.to).unwrap().len(), usize::from(copied));
    }
}

#[test]
fn a_drive_that_cannot_write_out_a_folder_does_not_stop_a_move() {
    let world = world();
    let source = world.file("from/a", "a");
    let drives = Drives::none().settling(|_| Err(rustix::io::Errno::INVAL.into()));
    let outcome = world.carry(&drives, std::slice::from_ref(&source), &Script::default());
    assert!(outcome.failed.is_empty() && !exists(&source));
}

#[test]
fn a_copy_that_a_server_refuses_at_the_end_is_not_taken_for_complete() {
    let world = world();
    let source = world.file("from/a", "a");
    let full = |file: &fs::File| {
        if file.metadata()?.is_file() {
            return Err(rustix::io::Errno::NOSPC.into());
        }
        Ok(())
    };
    let drives = Drives::with(|_| {
        Some(Place {
            id: "share".into(),
            remote: true,
            ..Place::default()
        })
    })
    .syncing(|_| Ok(()))
    .settling(full);
    for kind in [Transfer::Copy, Transfer::Move] {
        let (script, control) = (Script::default(), Control::new());
        let engine = Engine::new(kind, &control, &script)
            .on(&drives)
            .without_renames();
        let sources = std::slice::from_ref(&source);
        let outcome = transfer_with(engine, kind, sources, &world.to).unwrap();
        assert_eq!(outcome.failed.len(), 1, "{kind:?}");
        assert!(outcome.changes.is_empty());
        assert!(names_in(&world.to).unwrap().is_empty());
        assert_eq!(text(&source), "a");
    }
}

fn acl(entries: &[(u16, u16, u32)]) -> Vec<u8> {
    let mut acl = 2u32.to_le_bytes().to_vec();
    for (tag, rights, id) in entries {
        acl.extend(tag.to_le_bytes());
        acl.extend(rights.to_le_bytes());
        acl.extend(id.to_le_bytes());
    }
    acl
}

#[test]
fn rights_of_single_users_do_not_go_to_the_whole_group() {
    const NOBODY: u32 = u32::MAX;
    let world = world();
    let source = world.file("from/a", "a");
    let list = acl(&[
        (0x01, 6, NOBODY),
        (0x02, 6, 12345),
        (0x04, 4, NOBODY),
        (0x10, 6, NOBODY),
        (0x20, 0, NOBODY),
    ]);
    if xattr::set(&source, "system.posix_acl_access", &list).is_err() {
        return;
    }
    let metadata = fs::metadata(&source).unwrap();
    assert_eq!(metadata.mode() & 0o777, 0o660);
    let target = world.file("to/a", "a");
    let link = world.to.join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    files::copy_attributes(&source, &metadata, &link, false);
    assert_eq!(fs::metadata(&target).unwrap().mode() & 0o777, 0o640);
    files::copy_attributes(&source, &metadata, &target, false);
    assert_eq!(fs::metadata(&target).unwrap().mode() & 0o777, 0o660);
    let kept = xattr::get(&target, "system.posix_acl_access").unwrap();
    assert_eq!(kept, Some(list));
}

#[test]
fn the_home_folder_is_neither_moved_nor_replaced() {
    let world = world();
    let home = world.base.join("people/me");
    world.file("people/me/letter", "mine");
    world.file("other/me/letter", "new");
    let script = Script::deciding(|_, _| (Resolution::Overwrite, false));
    let control = Control::new();
    for (source, to) in [
        (world.base.join("other/me"), world.base.join("people")),
        (home.clone(), world.to.clone()),
        (world.base.join("people"), world.to.clone()),
    ] {
        let engine = Engine::new(Transfer::Move, &control, &script).at_home(&home);
        let sources = std::slice::from_ref(&source);
        let outcome = transfer_with(engine, Transfer::Move, sources, &to).unwrap();
        assert_eq!(outcome.failed.len(), 1);
        assert!(outcome.changes.is_empty());
        assert_eq!(text(home.join("letter")), "mine");
        assert!(exists(&source));
    }
}

#[test]
fn a_move_that_is_stopped_while_the_drive_is_written_changes_nothing() {
    let world = world();
    let source = world.file("from/a", "a");
    let (script, control) = (Script::default(), Control::new());
    let held = control.clone();
    let drives = Drives::none().syncing(move |_| {
        held.cancel();
        Ok(())
    });
    let engine = Engine::new(Transfer::Move, &control, &script)
        .on(&drives)
        .without_renames();
    let sources = std::slice::from_ref(&source);
    let outcome = transfer_with(engine, Transfer::Move, sources, &world.to).unwrap();
    assert!(outcome.cancelled && outcome.changes.is_empty());
    assert_eq!(text(&source), "a");
    assert!(names_in(&world.to).unwrap().is_empty());
}

#[test]
fn unfinished_copies_are_private() {
    let world = world();
    let secret = world.file("from/one", "secret");
    let inner = world.file("from/two/inner", "secret");
    for path in [&secret, &inner] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o644)).unwrap();
    }
    for source in [secret, world.base.join("from/two")] {
        let (to, seen) = (world.to.clone(), Arc::new(Mutex::new(0)));
        let count = seen.clone();
        let script = Script::default().acting(move |progress| {
            for name in names_in(&to).unwrap() {
                let unfinished = progress.done_items < progress.total_items
                    && name.to_string_lossy().ends_with(".zestfiles-part");
                if unfinished {
                    let mode = fs::metadata(to.join(&name)).unwrap().mode();
                    assert_eq!(mode & 0o077, 0, "{name:?}");
                    *count.lock().unwrap() += 1;
                }
            }
        });
        let control = Control::new();
        let engine = Engine::new(Transfer::Copy, &control, &script).reporting_always();
        let sources = std::slice::from_ref(&source);
        let outcome = transfer_with(engine, Transfer::Copy, sources, &world.to).unwrap();
        assert!(outcome.failed.is_empty());
        assert!(*seen.lock().unwrap() > 0, "{source:?}");
    }
}

#[test]
fn a_program_does_not_get_the_rights_of_another_group() {
    let world = world();
    let source = world.file("from/a", "a");
    let own = fs::metadata(&source).unwrap().gid();
    let groups = crate::ownership::own_groups();
    let Some(other) = groups.iter().find(|group| group.id != own) else {
        return;
    };
    std::os::unix::fs::chown(&source, None, Some(other.id)).unwrap();
    fs::set_permissions(&source, fs::Permissions::from_mode(0o2755)).unwrap();
    let outcome = world.run(
        Transfer::Copy,
        std::slice::from_ref(&source),
        &Script::default(),
    );
    assert!(outcome.failed.is_empty());
    let copy = fs::metadata(world.to.join("a")).unwrap();
    assert_eq!((copy.gid(), copy.mode() & 0o7777), (own, 0o755));
}
