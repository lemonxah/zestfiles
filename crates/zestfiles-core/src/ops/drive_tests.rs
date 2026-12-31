use super::*;
use crate::devices::Usage;
use crate::drives::Place;
use crate::undo::{Record, redo_with, undo_with};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tempfile::{TempDir, tempdir};

#[derive(Default)]
struct Asked {
    replies: RefCell<VecDeque<Answered>>,
    questions: RefCell<Vec<Question>>,
    failures: RefCell<Vec<String>>,
    progress: RefCell<Vec<Progress>>,
    conflicts: RefCell<usize>,
}

impl Asked {
    fn with(replies: impl IntoIterator<Item = (Reply, bool)>) -> Self {
        Self {
            replies: RefCell::new(
                replies
                    .into_iter()
                    .map(|(reply, for_all)| Answered { reply, for_all })
                    .collect(),
            ),
            ..Self::default()
        }
    }

    fn one(reply: Reply) -> Self {
        Self::with([(reply, false)])
    }

    fn questions(&self) -> Vec<Question> {
        self.questions.borrow().clone()
    }
}

impl Observer for Asked {
    fn progress(&self, progress: &Progress) {
        self.progress.borrow_mut().push(progress.clone());
    }

    fn conflict(&self, _: &Conflict) -> Decision {
        *self.conflicts.borrow_mut() += 1;
        Decision {
            resolution: Resolution::Merge,
            for_all: false,
        }
    }

    fn failure(&self, _: &Path, error: &Error) -> OnFailure {
        self.failures.borrow_mut().push(error.to_string());
        OnFailure::Skip
    }

    fn question(&self, question: &Question) -> Answered {
        self.questions.borrow_mut().push(question.clone());
        self.replies
            .borrow_mut()
            .pop_front()
            .unwrap_or_else(|| panic!("unexpected question: {question:?}"))
    }
}

struct World {
    _root: TempDir,
    from: PathBuf,
    to: PathBuf,
}

fn world() -> World {
    let root = tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let (from, to) = (base.join("from"), base.join("to"));
    fs::create_dir(&from).unwrap();
    fs::create_dir(&to).unwrap();
    World {
        _root: root,
        from,
        to,
    }
}

impl World {
    fn file(&self, name: impl AsRef<Path>, text: &str) -> PathBuf {
        let path = self.from.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn drives(&self, target: Place) -> Drives {
        let to = self.to.clone();
        Drives::with(move |path| {
            Some(if path.starts_with(&to) {
                target.clone()
            } else {
                Place {
                    id: "source".into(),
                    file_system: "ext4".into(),
                    ..Place::default()
                }
            })
        })
    }

    fn copy(&self, drives: &Drives, sources: &[&Path], observer: &Asked) -> Outcome {
        self.run(drives, Transfer::Copy, sources, observer)
    }

    fn run(&self, drives: &Drives, kind: Transfer, sources: &[&Path], observer: &Asked) -> Outcome {
        let sources: Vec<PathBuf> = sources.iter().map(|path| path.to_path_buf()).collect();
        let control = Control::new();
        let engine = Engine::new(kind, &control, observer)
            .on(drives)
            .without_renames();
        transfer_with(engine, kind, &sources, &self.to).unwrap()
    }
}

fn target(kind: &str) -> Place {
    Place {
        id: "target".into(),
        file_system: kind.into(),
        ..Place::default()
    }
}

fn with_room(kind: &str, free: u64) -> Place {
    Place {
        usage: Some(Usage {
            total: 1 << 40,
            free,
            available: free,
        }),
        ..target(kind)
    }
}

fn names(folder: impl AsRef<Path>) -> Vec<String> {
    names_in(folder.as_ref())
        .unwrap()
        .into_iter()
        .map(|name| name.to_string_lossy().into_owned())
        .collect()
}

fn text(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn a_copy_that_does_not_fit_asks_before_it_starts() {
    let world = world();
    world.file("a/one", &"x".repeat(5000));
    world.file("a/two", &"y".repeat(5000));
    let source = world.from.join("a");
    let drives = world.drives(with_room("ext4", 9999));
    let asked = Asked::one(Reply::Cancel);
    let outcome = world.copy(&drives, &[&source], &asked);
    assert_eq!(
        asked.questions(),
        [Question::Room {
            folder: world.to.clone(),
            needed: 10000,
            free: 9999
        }]
    );
    assert!(outcome.cancelled && outcome.changes.is_empty());
    assert_eq!(names(&world.to), [""; 0]);
    let outcome = world.copy(&drives, &[&source], &Asked::one(Reply::Proceed));
    assert!(!outcome.cancelled);
    assert_eq!(names(world.to.join("a")), ["one", "two"]);
}

#[test]
fn a_copy_that_fits_or_cannot_be_judged_is_not_asked_about() {
    let world = world();
    let source = world.file("a", &"x".repeat(5000));
    let mut unknown = with_room("fuse.sshfs", 0);
    unknown.usage = Some(Usage::default());
    for place in [with_room("ext4", 5000), unknown, target("ext4")] {
        let outcome = world.copy(&world.drives(place), &[&source], &Asked::default());
        assert_eq!(outcome.targets.len(), 1);
        fs::remove_file(world.to.join("a")).unwrap();
    }
}

#[test]
fn clones_need_no_room_and_replaced_files_give_theirs_back() {
    let world = world();
    let source = world.file("d/a", &"x".repeat(5000));
    let same = Place {
        id: "source".into(),
        file_system: "btrfs".into(),
        ..with_room("btrfs", 1)
    };
    let clones = Drives::with(move |_| Some(same.clone()));
    world.copy(&clones, &[&source], &Asked::default());
    fs::create_dir(world.to.join("d")).unwrap();
    fs::write(world.to.join("d/a"), "z".repeat(4000)).unwrap();
    let drives = world.drives(with_room("ext4", 1000));
    let folder = world.from.join("d");
    world.copy(&drives, &[&folder], &Asked::default());
    let drives = world.drives(with_room("ext4", 999));
    fs::write(world.to.join("d/a"), "z".repeat(4000)).unwrap();
    let asked = Asked::one(Reply::Cancel);
    world.copy(&drives, &[&folder], &asked);
    assert!(matches!(
        asked.questions()[..],
        [Question::Room { needed: 1000, .. }]
    ));
}

#[test]
fn replaced_files_that_go_to_the_trash_give_no_room_back() {
    let world = world();
    world.file("d/a", &"x".repeat(5000));
    fs::create_dir(world.to.join("d")).unwrap();
    fs::write(world.to.join("d/a"), "z".repeat(4000)).unwrap();
    let trash = Trash::with(world.to.join("Trash"), Vec::new());
    let asked = Asked::one(Reply::Cancel);
    let outcome = transfer_on(
        &world.drives(with_room("ext4", 4999)),
        Some(&trash),
        Transfer::Copy,
        &[world.from.join("d")],
        &world.to,
        &Control::new(),
        &asked,
    )
    .unwrap();
    assert!(outcome.cancelled);
    assert!(matches!(
        asked.questions()[..],
        [Question::Room { needed: 5000, .. }]
    ));
}

#[test]
fn a_move_on_the_same_file_system_needs_no_room() {
    let world = world();
    let source = world.file("a", &"x".repeat(5000));
    let drives = world.drives(with_room("ext4", 1));
    let outcome = transfer_on(
        &drives,
        None,
        Transfer::Move,
        std::slice::from_ref(&source),
        &world.to,
        &Control::new(),
        &Asked::default(),
    )
    .unwrap();
    assert_eq!(outcome.targets, [world.to.join("a")]);
}

#[test]
fn files_over_the_limit_of_fat_are_named_first_and_can_be_left_out() {
    let world = world();
    world.file("d/small", "s");
    let huge = world.file("d/huge.iso", "");
    let limit = u64::from(u32::MAX);
    fs::File::options()
        .write(true)
        .open(&huge)
        .unwrap()
        .set_len(limit + 1)
        .unwrap();
    let folder = world.from.join("d");
    let drives = world.drives(with_room("vfat", 1000));
    let asked = Asked::one(Reply::Skip);
    let outcome = world.run(&drives, Transfer::Move, &[&folder], &asked);
    assert_eq!(
        asked.questions(),
        [Question::TooLarge {
            folder: world.to.clone(),
            files: vec![(huge.clone(), limit + 1)],
            limit,
            file_system: Some("FAT32"),
        }]
    );
    assert_eq!(outcome.skipped, std::slice::from_ref(&huge));
    assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
    assert_eq!(names(world.to.join("d")), ["small"]);
    assert_eq!(names(&folder), ["huge.iso"]);
    let asked = Asked::one(Reply::Skip);
    let outcome = world.copy(&drives, &[&huge], &asked);
    assert_eq!(outcome.skipped, [huge]);
    assert_eq!(names(&world.to), ["d"]);
    let last = asked.progress.borrow().last().cloned().unwrap();
    assert_eq!(last.done_bytes, last.total_bytes);
}

#[test]
fn refused_names_are_asked_about_with_a_suggestion() {
    let world = world();
    let source = world.file("12:30.txt", "a");
    let drives = world.drives(target("exfat"));
    let asked = Asked::one(Reply::Rename("half past.txt".into()));
    let outcome = world.copy(&drives, &[&source], &asked);
    assert_eq!(
        asked.questions(),
        [Question::Name {
            path: source.clone(),
            name: "12:30.txt".into(),
            reason: "it contains :".into(),
            suggested: "12_30.txt".into(),
            file_system: Some("exFAT"),
            can_stay: false,
        }]
    );
    assert_eq!(outcome.targets, [world.to.join("half past.txt")]);
    assert_eq!(text(world.to.join("half past.txt")), "a");
}

#[test]
fn one_answer_can_name_all_without_a_clash() {
    let world = world();
    for name in ["d/a:b", "d/a?b", "d/a_b", "d/in/CON", "d/ok"] {
        world.file(name, name);
    }
    let folder = world.from.join("d");
    let drives = world.drives(target("vfat"));
    let asked = Asked::with([(Reply::Rename("a_b (2)".into()), true)]);
    let outcome = world.copy(&drives, &[&folder], &asked);
    assert!(outcome.failed.is_empty() && outcome.skipped.is_empty());
    let copy = world.to.join("d");
    assert_eq!(names(&copy), ["a_b", "a_b (2)", "a_b (3)", "in", "ok"]);
    assert_eq!(text(copy.join("a_b")), "d/a_b");
    assert_eq!(text(copy.join("a_b (2)")), "d/a:b");
    assert_eq!(text(copy.join("a_b (3)")), "d/a?b");
    assert_eq!(names(copy.join("in")), ["CON_"]);
    assert_eq!(asked.questions().len(), 1);
}

#[test]
fn refused_names_can_be_skipped_or_stop_the_copy() {
    let world = world();
    for name in ["d/a:b", "d/c:d", "d/ok"] {
        world.file(name, "x");
    }
    let folder = world.from.join("d");
    let drives = world.drives(target("vfat"));
    let outcome = world.copy(&drives, &[&folder], &Asked::with([(Reply::Skip, true)]));
    assert_eq!(outcome.skipped.len(), 2);
    assert!(outcome.failed.is_empty());
    assert_eq!(names(world.to.join("d")), ["ok"]);
    fs::remove_dir_all(world.to.join("d")).unwrap();
    let outcome = world.copy(&drives, &[&folder], &Asked::one(Reply::Cancel));
    assert!(outcome.cancelled);
    assert_eq!(names(&world.to), [""; 0]);
}

#[test]
fn a_name_that_only_windows_refuses_can_stay() {
    let world = world();
    let source = world.file("a:b", "x");
    let drives = world.drives(target("ntfs3"));
    let asked = Asked::one(Reply::Proceed);
    let outcome = world.copy(&drives, &[&source], &asked);
    assert!(matches!(
        asked.questions()[..],
        [Question::Name { can_stay: true, .. }]
    ));
    assert_eq!(outcome.targets, [world.to.join("a:b")]);
}

#[test]
fn other_file_systems_take_every_name() {
    let world = world();
    let source = world.file(OsString::from_vec(b"a:\xff.".to_vec()), "x");
    let outcome = world.copy(&world.drives(target("ext4")), &[&source], &Asked::default());
    assert_eq!(outcome.targets.len(), 1);
}

#[test]
fn a_move_with_new_names_can_be_undone_and_redone() {
    let world = world();
    world.file("d/a:b", "ab");
    world.file("d/in/c?", "c");
    let folder = world.from.join("d");
    let drives = world.drives(target("vfat"));
    let asked = Asked::with([(Reply::Rename("a_b".into()), true)]);
    let outcome = world.run(&drives, Transfer::Move, &[&folder], &asked);
    assert!(!exists(&folder));
    assert_eq!(names(world.to.join("d")), ["a_b", "in"]);
    let trash = Trash::with(world.to.join("Trash"), Vec::new());
    let record = Record {
        label: "move".into(),
        changes: outcome.changes,
    };
    let undone = undo_with(&trash, record, &Control::new()).unwrap();
    assert!(undone.failed.is_empty(), "{:?}", undone.failed);
    assert_eq!(text(folder.join("a:b")), "ab");
    assert_eq!(text(folder.join("in/c?")), "c");
    assert!(!exists(&world.to.join("d")));
    let redone = redo_with(&trash, undone.record, &Control::new()).unwrap();
    assert!(redone.failed.is_empty(), "{:?}", redone.failed);
    assert!(!exists(&folder));
    assert_eq!(text(world.to.join("d/in/c_")), "c");
}

#[test]
fn the_drive_is_written_out_before_a_copy_ends() {
    let world = world();
    let source = world.file("a", "a");
    let calls = Arc::new(AtomicUsize::new(0));
    for (removable, remote, expected) in [(false, false, 0), (true, false, 1), (false, true, 1)] {
        calls.store(0, Ordering::SeqCst);
        let place = Place {
            removable,
            remote,
            ..target("ext4")
        };
        let (count, copy) = (calls.clone(), world.to.join("a"));
        let drives = world.drives(place).syncing(move |_| {
            assert!(copy.exists());
            count.fetch_add(1, Ordering::SeqCst);
            Ok(())
        });
        let asked = Asked::default();
        let outcome = world.copy(&drives, &[&source], &asked);
        assert_eq!(calls.load(Ordering::SeqCst), expected);
        assert!(!outcome.unwritten);
        let writing = asked
            .progress
            .borrow()
            .iter()
            .filter(|step| step.writing)
            .count();
        assert_eq!(writing, expected);
        assert!(!asked.progress.borrow().last().unwrap().writing);
        fs::remove_file(world.to.join("a")).unwrap();
    }
}

#[test]
fn waiting_for_a_slow_drive_can_be_cancelled() {
    let world = world();
    let source = world.file("a", "a");
    let release = Arc::new(AtomicBool::new(false));
    let place = Place {
        removable: true,
        ..target("ext4")
    };
    let held = release.clone();
    let drives = world.drives(place).syncing(move |_| {
        let started = Instant::now();
        while !held.load(Ordering::SeqCst) && started.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    });
    struct Impatient(Control, Mutex<bool>);
    impl Observer for Impatient {
        fn progress(&self, progress: &Progress) {
            if progress.writing {
                *self.1.lock().unwrap() = true;
                self.0.cancel();
            }
        }
        fn conflict(&self, conflict: &Conflict) -> Decision {
            panic!("{conflict:?}")
        }
        fn failure(&self, _: &Path, error: &Error) -> OnFailure {
            panic!("{error}")
        }
    }
    let control = Control::new();
    let observer = Impatient(control.clone(), Mutex::default());
    let started = Instant::now();
    let outcome = transfer_on(
        &drives,
        None,
        Transfer::Copy,
        &[source],
        &world.to,
        &control,
        &observer,
    )
    .unwrap();
    release.store(true, Ordering::SeqCst);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(outcome.unwritten && !outcome.cancelled);
    assert_eq!(outcome.changes.len(), 1);
    assert_eq!(text(world.to.join("a")), "a");
}

#[test]
fn a_drive_that_cannot_be_written_is_a_failure() {
    let world = world();
    let source = world.file("a", "a");
    let place = Place {
        removable: true,
        ..target("ext4")
    };
    let drives = world
        .drives(place)
        .syncing(|_| Err(rustix::io::Errno::IO.into()));
    let outcome = world.copy(&drives, &[&source], &Asked::default());
    assert_eq!(outcome.failed.len(), 1);
    assert_eq!(outcome.failed[0].0, world.to);
}

struct Bin {
    world: World,
    trash: Trash,
}

fn bin() -> Bin {
    let world = world();
    let trash = Trash::with(PathBuf::from("/proc/zestfiles/Trash"), Vec::new());
    Bin { world, trash }
}

impl Bin {
    fn put(&self, paths: &[PathBuf], observer: &Asked) -> Outcome {
        trash_with(&self.trash, paths, &Control::new(), observer).unwrap()
    }
}

#[test]
fn a_drive_without_a_trash_is_asked_about_once() {
    let bin = bin();
    let paths = [bin.world.file("a", "a"), bin.world.file("d/b", "b")];
    let paths = vec![paths[0].clone(), bin.world.from.join("d")];
    let asked = Asked::one(Reply::Cancel);
    let outcome = bin.put(&paths, &asked);
    assert!(outcome.cancelled);
    assert_eq!(
        asked.questions(),
        [Question::NoTrash {
            paths: paths.clone(),
            total: 2,
            again: false
        }]
    );
    let outcome = bin.put(&paths, &Asked::one(Reply::Skip));
    assert_eq!(outcome.skipped, paths);
    assert_eq!(names(&bin.world.from), ["a", "d"]);
    let outcome = bin.put(&paths, &Asked::one(Reply::Delete));
    assert!(outcome.changes.is_empty() && outcome.failed.is_empty());
    assert_eq!(names(&bin.world.from), [""; 0]);
}

struct Plugged {
    asked: Asked,
    mounted: Arc<Mutex<Vec<PathBuf>>>,
    drive: PathBuf,
}

impl Observer for Plugged {
    fn progress(&self, _: &Progress) {}

    fn conflict(&self, conflict: &Conflict) -> Decision {
        self.asked.conflict(conflict)
    }

    fn failure(&self, path: &Path, error: &Error) -> OnFailure {
        self.asked.failure(path, error)
    }

    fn question(&self, question: &Question) -> Answered {
        self.mounted.lock().unwrap().push(self.drive.clone());
        self.asked.question(question)
    }
}

#[test]
fn a_drive_that_comes_while_the_question_is_open_keeps_the_items() {
    let mut bin = bin();
    let paths = vec![bin.world.file("a", "a"), bin.world.file("d/b", "b")];
    let mounted = Arc::new(Mutex::new(Vec::new()));
    let source = mounted.clone();
    bin.trash = Trash::following("/proc/zestfiles/Trash".into(), move || {
        source.lock().unwrap().clone()
    });
    let observer = Plugged {
        asked: Asked::one(Reply::Delete),
        mounted: mounted.clone(),
        drive: bin.world.from.clone(),
    };
    let outcome = trash_with(&bin.trash, &paths, &Control::new(), &observer).unwrap();
    assert_eq!(observer.asked.questions().len(), 1);
    assert!(outcome.failed.is_empty() && outcome.skipped.is_empty());
    assert_eq!(outcome.changes.len(), 2);
    let kept: Vec<String> = bin
        .trash
        .list()
        .unwrap()
        .into_iter()
        .map(|trashed| text(trashed.item.file))
        .collect();
    assert_eq!(kept.len(), 2);
    assert!(kept.contains(&"a".into()) && kept.contains(&"b".into()));

    let later = bin.world.file("later", "c");
    let outcome = bin.put(&[later], &Asked::default());
    assert_eq!(outcome.changes.len(), 1);
}

#[test]
fn an_unanswered_question_deletes_nothing() {
    let bin = bin();
    let path = bin.world.file("a", "a");
    let asked = Asked::with([(Reply::Proceed, true), (Reply::Proceed, true)]);
    let outcome = bin.put(std::slice::from_ref(&path), &asked);
    assert_eq!(text(&path), "a");
    assert!(matches!(outcome.failed[0].1, Error::NoTrash(_)));
    assert_eq!(asked.failures.borrow().len(), 1);
}

#[test]
fn a_trash_that_turns_out_unusable_asks_for_each_or_for_all() {
    let bin = bin();
    let paths: Vec<PathBuf> = ["a", "b", "c"]
        .iter()
        .map(|name| bin.world.file(name, name))
        .collect();
    let data = bin.world.to.join("data");
    fs::create_dir(&data).unwrap();
    fs::write(data.join("Trash"), "a file").unwrap();
    let trash = Trash::with(data.join("Trash"), Vec::new());
    let asked = Asked::with([(Reply::Skip, false), (Reply::Delete, true)]);
    let outcome = trash_with(&trash, &paths, &Control::new(), &asked).unwrap();
    let again: Vec<bool> = asked
        .questions()
        .iter()
        .map(|question| matches!(question, Question::NoTrash { again: true, .. }))
        .collect();
    assert_eq!(again, [true, true]);
    assert_eq!(outcome.skipped, [paths[0].clone()]);
    assert_eq!(names(&bin.world.from), ["a"]);
}
