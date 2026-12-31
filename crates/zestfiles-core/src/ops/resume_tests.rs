use super::names::exists;
use super::*;
use crate::drives::Place;
use std::cell::{Cell, RefCell};
use std::io::{BufRead, BufReader};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};
use tempfile::{TempDir, tempdir};

const MARK: &str = "ZESTFILES_TEST_KILLED_COPY";

struct Answers {
    failure: Cell<OnFailure>,
    partial: Cell<bool>,
    asked: RefCell<Vec<Question>>,
    failures: RefCell<Vec<PathBuf>>,
    conflicts: RefCell<Vec<PathBuf>>,
    watched: Option<PathBuf>,
    seen: Cell<usize>,
}

fn answers(failure: OnFailure, keep: bool) -> Answers {
    Answers {
        failure: Cell::new(failure),
        partial: Cell::new(keep),
        asked: RefCell::default(),
        failures: RefCell::default(),
        conflicts: RefCell::default(),
        watched: None,
        seen: Cell::new(0),
    }
}

impl Observer for Answers {
    fn progress(&self, _: &Progress) {
        if let Some(part) = self.watched.as_deref().filter(|part| exists(part)) {
            assert_eq!(leftover(part), None, "a part in use was taken for garbage");
            self.seen.set(self.seen.get() + 1);
        }
    }

    fn conflict(&self, conflict: &Conflict) -> Decision {
        self.conflicts
            .borrow_mut()
            .push(conflict.source.path.clone());
        Decision {
            resolution: if conflict.can_merge() {
                Resolution::Merge
            } else {
                Resolution::Overwrite
            },
            for_all: false,
        }
    }

    fn failure(&self, path: &Path, _: &Error) -> OnFailure {
        self.failures.borrow_mut().push(path.to_path_buf());
        self.failure.get()
    }

    fn question(&self, question: &Question) -> Answered {
        self.asked.borrow_mut().push(question.clone());
        Answered {
            reply: if self.partial.get() {
                Reply::Keep
            } else {
                Reply::Delete
            },
            for_all: false,
        }
    }
}

struct World {
    _root: TempDir,
    source: PathBuf,
    to: PathBuf,
}

fn world(files: usize) -> World {
    let root = tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    let (source, to) = (base.join("album"), base.join("to"));
    fs::create_dir_all(source.join("inner")).unwrap();
    fs::create_dir(&to).unwrap();
    for number in 0..files {
        fs::write(
            source.join(format!("{number:04}")),
            format!("file {number}"),
        )
        .unwrap();
    }
    fs::write(source.join("inner/deep"), "deep").unwrap();
    World {
        _root: root,
        source,
        to,
    }
}

impl World {
    fn block(&self, name: &str) -> PathBuf {
        let path = self.source.join(name);
        drop(UnixListener::bind(&path).unwrap());
        path
    }

    fn copy(&self, observer: &Answers) -> Outcome {
        transfer(
            Transfer::Copy,
            std::slice::from_ref(&self.source),
            &self.to,
            &Control::new(),
            observer,
        )
        .unwrap()
    }

    fn go_on(&self, items: &[Again], observer: &Answers) -> Outcome {
        go_on(
            &Drives::none(),
            None,
            Transfer::Copy,
            items,
            &self.to,
            &Control::new(),
            observer,
        )
        .unwrap()
    }
}

fn names(folder: &Path) -> Vec<String> {
    names_in(folder)
        .unwrap()
        .into_iter()
        .map(|name| name.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_stopped_folder_copy_can_stay_and_go_on() {
    let world = world(150);
    let block = world.block("inner/late");
    let stop = answers(OnFailure::Cancel, true);
    let outcome = world.copy(&stop);
    let copy = world.to.join("album");
    assert_eq!(
        stop.asked.borrow()[..],
        [Question::Partial {
            path: world.source.clone(),
            target: copy.clone(),
            items: 151,
            total: 154,
            bytes: outcome_bytes(&copy),
        }]
    );
    assert!(outcome.cancelled);
    assert_eq!(names(&world.to), ["album"]);
    assert_eq!(names(&copy.join("inner")), ["deep"]);
    assert_eq!(
        outcome.again,
        [Again {
            source: world.source.clone(),
            target: Some(copy.clone())
        }]
    );
    let first = fs::metadata(copy.join("0000")).unwrap().ino();
    fs::remove_file(&block).unwrap();
    fs::write(&block, "now a file").unwrap();
    let quiet = answers(OnFailure::Cancel, false);
    let outcome = world.go_on(&outcome.again, &quiet);
    assert!(!outcome.cancelled && outcome.failed.is_empty() && outcome.again.is_empty());
    assert!(quiet.asked.borrow().is_empty() && quiet.conflicts.borrow().is_empty());
    assert_eq!(names(&world.to), ["album"]);
    assert_eq!(names(&copy).len(), 151);
    assert_eq!(
        fs::read_to_string(copy.join("inner/late")).unwrap(),
        "now a file"
    );
    assert_eq!(fs::metadata(copy.join("0000")).unwrap().ino(), first);
    for folder in ["", "inner"] {
        let time = |root: &Path| fs::metadata(root.join(folder)).unwrap().mtime_nsec();
        assert_eq!(time(&copy), time(&world.source), "{folder}");
    }
}

fn outcome_bytes(copy: &Path) -> u64 {
    names(copy)
        .iter()
        .filter(|name| *name != "inner")
        .map(|name| fs::metadata(copy.join(name)).unwrap().len())
        .sum::<u64>()
        + 4
}

#[test]
fn a_read_only_folder_goes_on_and_equal_links_are_not_asked_about() {
    let world = world(150);
    symlink("0001", world.source.join("link")).unwrap();
    let late = world.block("rest");
    let mode = |path: &Path, mode| fs::set_permissions(path, fs::Permissions::from_mode(mode));
    mode(&world.source, 0o555).unwrap();
    let outcome = world.copy(&answers(OnFailure::Cancel, true));
    let copy = world.to.join("album");
    assert!(exists(&copy.join("link")) && !exists(&copy.join("rest")));
    mode(&world.source, 0o755).unwrap();
    fs::remove_file(&late).unwrap();
    fs::write(&late, "late").unwrap();
    mode(&world.source, 0o555).unwrap();
    let quiet = answers(OnFailure::Cancel, false);
    let outcome = world.go_on(&outcome.again, &quiet);
    assert!(quiet.conflicts.borrow().is_empty() && quiet.failures.borrow().is_empty());
    assert!(!outcome.cancelled && exists(&copy.join("rest")));
    assert_eq!(fs::metadata(&copy).unwrap().mode() & 0o777, 0o555);
    mode(&world.source, 0o755).unwrap();
    mode(&copy, 0o755).unwrap();
}

#[test]
fn a_stopped_folder_copy_can_be_removed() {
    let world = world(150);
    world.block("inner/block");
    let outcome = world.copy(&answers(OnFailure::Cancel, false));
    assert!(outcome.cancelled && outcome.changes.is_empty());
    assert_eq!(names(&world.to), [""; 0]);
}

#[test]
fn a_small_stopped_copy_is_removed_without_a_question() {
    let world = world(3);
    world.block("inner/block");
    let stop = answers(OnFailure::Cancel, true);
    let outcome = world.copy(&stop);
    assert!(outcome.cancelled && stop.asked.borrow().is_empty());
    assert_eq!(names(&world.to), [""; 0]);
}

#[test]
fn a_folder_that_would_be_replaced_is_never_left_half() {
    let world = world(150);
    world.block("inner/block");
    let copy = world.to.join("album");
    fs::create_dir(&copy).unwrap();
    fs::write(copy.join("old"), "old").unwrap();
    struct Replace(Answers);
    impl Observer for Replace {
        fn progress(&self, _: &Progress) {}
        fn conflict(&self, _: &Conflict) -> Decision {
            Decision {
                resolution: Resolution::Overwrite,
                for_all: true,
            }
        }
        fn failure(&self, path: &Path, error: &Error) -> OnFailure {
            self.0.failure(path, error)
        }
        fn question(&self, question: &Question) -> Answered {
            self.0.question(question)
        }
    }
    let replace = Replace(answers(OnFailure::Cancel, true));
    let outcome = transfer(
        Transfer::Copy,
        std::slice::from_ref(&world.source),
        &world.to,
        &Control::new(),
        &replace,
    )
    .unwrap();
    assert!(outcome.cancelled && replace.0.asked.borrow().is_empty());
    assert_eq!(names(&copy), ["old"]);
}

#[test]
fn failed_items_are_copied_later_without_copying_the_others_again() {
    let world = world(3);
    let block = world.block("inner/block");
    let skip = answers(OnFailure::Skip, false);
    let outcome = world.copy(&skip);
    let copy = world.to.join("album");
    assert_eq!(outcome.failed.len(), 1);
    assert_eq!(outcome.again.len(), 1);
    assert_eq!(outcome.again[0].target.as_ref(), Some(&copy));
    fs::remove_file(&block).unwrap();
    fs::write(&block, "x").unwrap();
    fs::write(copy.join("0001"), "FILE 1").unwrap();
    let again = answers(OnFailure::Cancel, false);
    let outcome = world.go_on(&outcome.again, &again);
    assert!(outcome.failed.is_empty() && outcome.again.is_empty());
    assert_eq!(
        again.conflicts.borrow()[..],
        [world.source.join("0001")],
        "only the changed file is asked about"
    );
    assert!(copy.join("inner/block").exists());
}

#[test]
fn merging_a_folder_again_asks_nothing_about_equal_files() {
    let world = world(5);
    world.copy(&answers(OnFailure::Cancel, false));
    fs::write(world.source.join("new"), "new").unwrap();
    let merge = answers(OnFailure::Cancel, false);
    let outcome = world.copy(&merge);
    assert_eq!(
        merge.conflicts.borrow()[..],
        *std::slice::from_ref(&world.source)
    );
    assert_eq!(outcome.changes.len(), 1);
    let one = world.source.join("0001");
    let time = fs::metadata(&one).unwrap().modified().unwrap();
    fs::write(&one, "FILE 1").unwrap();
    fs::File::open(&one).unwrap().set_modified(time).unwrap();
    let merge = answers(OnFailure::Cancel, false);
    world.copy(&merge);
    let asked = merge.conflicts.borrow()[1..].to_vec();
    assert_eq!(asked, std::slice::from_ref(&one), "the contents differ");
    fs::write(&one, "file 1").unwrap();
    fs::File::open(&one).unwrap().set_modified(time).unwrap();
    let copy = world.to.join("album/0001");
    fs::write(&copy, "file 1 and more").unwrap();
    fs::File::open(&copy).unwrap().set_modified(time).unwrap();
    let merge = answers(OnFailure::Cancel, false);
    world.copy(&merge);
    assert_eq!(merge.conflicts.borrow()[1..], [one], "the lengths differ");
}

#[test]
fn times_are_compared_as_exactly_as_the_target_keeps_them() {
    let world = world(1);
    world.copy(&answers(OnFailure::Cancel, false));
    let (one, copy) = (world.source.join("0000"), world.to.join("album/0000"));
    let set = |path: &Path, nanos: u64| {
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_nanos(nanos);
        fs::File::open(path).unwrap().set_modified(time).unwrap();
    };
    let second = 1_000_000_000;
    let start = 1_700_000_000 * second;
    for (kind, source, target, alike) in [
        ("ext4", 5, 5, true),
        ("ext4", 5, 3, false),
        ("ext4", 3, 5, false),
        ("ext4", 123_456_789, 123_456_700, true),
        ("ext4", 123_456_789, 123_456_600, false),
        ("ext4", 987_654_321, 980_000_000, true),
        ("ext4", 987_654_321, 0, true),
        ("ext4", second, 0, false),
        ("vfat", 2 * second - 1, 0, true),
        ("vfat", 2 * second, 0, false),
        ("vfat", 0, second, false),
    ] {
        set(&one, start + source);
        set(&copy, start + target);
        let drives = Drives::with(move |_| {
            Some(Place {
                file_system: kind.into(),
                ..Place::default()
            })
        });
        let merge = answers(OnFailure::Cancel, false);
        let sources = std::slice::from_ref(&world.source);
        transfer_on(
            &drives,
            None,
            Transfer::Copy,
            sources,
            &world.to,
            &Control::new(),
            &merge,
        )
        .unwrap();
        let asked = merge.conflicts.borrow().len() > 1;
        assert_eq!(asked, !alike, "{kind} {source} {target}");
    }
}

#[test]
fn stopping_lists_what_was_not_copied() {
    let world = world(1);
    let other = world.source.parent().unwrap().join("other");
    fs::write(&other, "x").unwrap();
    world.block("block");
    let sources = [world.source.clone(), other.clone()];
    let outcome = transfer(
        Transfer::Copy,
        &sources,
        &world.to,
        &Control::new(),
        &answers(OnFailure::Cancel, false),
    )
    .unwrap();
    let left: Vec<PathBuf> = outcome.again.into_iter().map(|item| item.source).collect();
    assert_eq!(left, sources);
}

#[test]
fn a_part_that_is_being_written_is_not_a_leftover() {
    let world = world(20);
    for (source, part) in [
        (world.source.clone(), ".album.zestfiles-part"),
        (world.source.join("0001"), ".0001.zestfiles-part"),
    ] {
        let watched = world.to.join(part);
        let mut observer = answers(OnFailure::Cancel, false);
        observer.watched = Some(watched.clone());
        let control = Control::new();
        let mut engine = Engine::new(Transfer::Copy, &control, &observer).reporting_always();
        engine.transfer(&[source], &world.to).unwrap();
        assert!(observer.seen.get() > 0);
        assert!(!exists(&watched));
    }
}

#[test]
fn a_look_at_a_part_does_not_keep_its_owner_from_locking_it() {
    let root = tempdir().unwrap();
    let part = root.path().join(".album.zestfiles-part");
    fs::create_dir(&part).unwrap();
    let look = fs::File::open(&part).unwrap();
    look.lock().unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(120));
        drop(look);
    });
    let owner = super::hold(&part);
    assert!(owner.is_some());
    assert_eq!(leftover(&part), None);
    release.join().unwrap();
    drop(owner);
    assert!(leftover(&part).is_some());
}

#[test]
fn only_names_of_the_program_are_leftovers() {
    let root = tempdir().unwrap();
    let folder = root.path().canonicalize().unwrap();
    for name in [
        "album.zestfiles-part",
        ".zestfiles-part",
        ".album.part",
        ".zestfiles-notes",
        ".zestfiles-1-2-x",
        ".album.zestfiles-partial",
    ] {
        fs::write(folder.join(name), "mine").unwrap();
        assert_eq!(leftover(&folder.join(name)), None, "{name}");
    }
    symlink("/etc", folder.join(".link.zestfiles-part")).unwrap();
    assert_eq!(leftover(&folder.join(".link.zestfiles-part")), None);
    for name in [".album.zestfiles-part", ".album.3.zestfiles-part"] {
        fs::write(folder.join(name), "part").unwrap();
        let found = leftover(&folder.join(name)).unwrap();
        assert!(!found.must_return && found.original.is_some());
    }
    let staging = folder.join(".zestfiles-1a2b-18f3a-0");
    fs::write(&staging, "a file of an older version").unwrap();
    assert_eq!(leftover(&staging), None);
    fs::remove_file(&staging).unwrap();
    fs::create_dir(&staging).unwrap();
    fs::write(staging.join("mine"), "a folder of an older version").unwrap();
    assert_eq!(leftover(&staging), None);
    fs::create_dir(staging.join("files")).unwrap();
    assert!(leftover(&staging).unwrap().original.is_none());
    let old = folder.join(".album.zestfiles-old");
    fs::create_dir(&old).unwrap();
    assert!(leftover(&old).unwrap().must_return);
    fs::create_dir(folder.join("album")).unwrap();
    assert!(!leftover(&old).unwrap().must_return);
}

#[test]
fn a_replaced_folder_whose_name_ends_in_a_number_comes_back() {
    let root = tempdir().unwrap();
    let folder = root.path().canonicalize().unwrap();
    let old = folder.join(".photos.2024.zestfiles-old");
    fs::create_dir(&old).unwrap();
    fs::write(old.join("file"), "only").unwrap();
    assert!(leftover(&old).unwrap().must_return);
    fs::create_dir(folder.join("photos")).unwrap();
    assert!(leftover(&old).unwrap().must_return);
    assert_eq!(put_back(&old).unwrap(), folder.join("photos.2024"));
    assert!(exists(&folder.join("photos.2024/file")));
    fs::create_dir(&old).unwrap();
    assert!(!leftover(&old).unwrap().must_return);
    fs::remove_dir(folder.join("photos")).unwrap();
    assert_eq!(leftover(&old), None);
}

#[test]
fn leftovers_are_removed_and_the_only_copy_is_put_back() {
    let root = tempdir().unwrap();
    let folder = root.path().canonicalize().unwrap();
    let part = folder.join(".a.zestfiles-part");
    fs::create_dir_all(part.join("in")).unwrap();
    fs::write(part.join("in/file"), "x").unwrap();
    let old = folder.join(".b.zestfiles-old");
    fs::create_dir(&old).unwrap();
    fs::write(old.join("file"), "only").unwrap();
    let mine = folder.join("mine");
    fs::write(&mine, "mine").unwrap();
    let paths = [part.clone(), old.clone(), mine.clone()];
    let skip = answers(OnFailure::Skip, false);
    let lock = hold(&part).unwrap();
    let outcome = clear_leftovers(&paths, &Control::new(), &skip).unwrap();
    assert_eq!(outcome.failed.len(), 3);
    drop(lock);
    let outcome = clear_leftovers(&paths, &Control::new(), &skip).unwrap();
    assert_eq!(outcome.failed.len(), 2);
    assert!(!exists(&part) && exists(&old) && exists(&mine));
    assert!(put_back(&mine).is_err());
    let back = put_back(&old).unwrap();
    assert_eq!(back, folder.join("b"));
    assert_eq!(fs::read_to_string(back.join("file")).unwrap(), "only");
}

fn copy_until_killed(root: &Path) {
    struct Hang;
    impl Observer for Hang {
        fn progress(&self, _: &Progress) {}
        fn conflict(&self, conflict: &Conflict) -> Decision {
            panic!("{conflict:?}")
        }
        fn failure(&self, _: &Path, _: &Error) -> OnFailure {
            println!("\nstuck");
            loop {
                std::thread::park();
            }
        }
    }
    let _ = transfer(
        Transfer::Copy,
        &[root.join("album")],
        &root.join("to"),
        &Control::new(),
        &Hang,
    );
}

#[test]
fn the_part_of_a_killed_program_is_a_leftover() {
    if let Some(root) = std::env::var_os(MARK) {
        return copy_until_killed(Path::new(&root));
    }
    let world = world(3);
    world.block("inner/block");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "ops::resume_tests::the_part_of_a_killed_program_is_a_leftover",
            "--nocapture",
        ])
        .env(MARK, world.source.parent().unwrap())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    assert!(lines.any(|line| line.unwrap() == "stuck"));
    let part = world.to.join(".album.zestfiles-part");
    assert!(exists(&part));
    assert_eq!(leftover(&part), None, "its owner is alive");
    child.kill().unwrap();
    child.wait().unwrap();
    let found = leftover(&part).unwrap();
    assert_eq!(found.original, Some(world.to.join("album")));
    clear_leftovers(&[part], &Control::new(), &answers(OnFailure::Cancel, false)).unwrap();
    assert_eq!(names(&world.to), [""; 0]);
}
