use super::*;
use crate::devices::Usage;
use crate::drives::{Drives, Place};
use crate::ops::{Answered, Conflict, Decision, Observer, OnFailure, Question, Reply, Resolution};

struct Asked {
    reply: Reply,
    questions: RefCell<Vec<Question>>,
    written: RefCell<Vec<bool>>,
}

impl Asked {
    fn new(reply: Reply) -> Self {
        Self {
            reply,
            questions: RefCell::default(),
            written: RefCell::default(),
        }
    }

    fn take(&self) -> Vec<Question> {
        self.questions.take()
    }
}

impl Observer for Asked {
    fn progress(&self, progress: &Progress) {
        self.written.borrow_mut().push(progress.writing);
    }

    fn conflict(&self, _: &Conflict) -> Decision {
        Decision {
            resolution: Resolution::KeepBoth,
            for_all: false,
        }
    }

    fn failure(&self, _: &Path, _: &Error) -> OnFailure {
        OnFailure::Skip
    }

    fn question(&self, question: &Question) -> Answered {
        self.questions.borrow_mut().push(question.clone());
        Answered {
            reply: self.reply.clone(),
            for_all: false,
        }
    }
}

fn place(kind: &str, free: u64) -> Place {
    Place {
        id: "stick".into(),
        file_system: kind.into(),
        usage: Some(Usage {
            total: 1 << 40,
            free,
            available: free,
        }),
        ..Place::default()
    }
}

fn drives(place: Place) -> Drives {
    Drives::with(move |_| Some(place.clone()))
}

struct World {
    base: TempDir,
    out: PathBuf,
}

fn world() -> World {
    let base = folder();
    let tree = base.path().join("tree");
    write(&tree, "one", "x".repeat(1500));
    write(&tree, "two", "x".repeat(500));
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    World { base, out }
}

impl World {
    fn archive(&self, format: Format) -> PathBuf {
        let archive = self
            .base
            .path()
            .join(format!("pack.{}", format.extension()));
        let tree = self.base.path().join("tree");
        pack(&children(&tree), &archive, &plain(format)).unwrap();
        archive
    }

    fn extract(
        &self,
        archive: &Path,
        drives: &Drives,
        folder: &Path,
        known: Option<&Catalog>,
        observer: &Asked,
    ) -> Result<Report> {
        let task = Task {
            drives,
            replaced: None,
            control: &Control::default(),
            observer,
        };
        let destination = Destination::Folder(folder.to_path_buf());
        extract_on(&task, archive, &destination, None, known)
    }
}

fn room(folder: &Path, needed: u64, free: u64) -> Question {
    Question::Room {
        folder: folder.to_path_buf(),
        needed,
        free,
    }
}

#[test]
fn extracting_asks_when_the_drive_is_too_small() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let world = world();
    let archive = world.archive(Format::Zip);
    let small = drives(place("ext4", 1000));
    let new = world.out.join("new");
    let asked = Asked::new(Reply::Cancel);
    let result = world.extract(&archive, &small, &new, None, &asked);
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert_eq!(asked.take(), [room(&new, 2000, 1000)]);
    assert!(names_in(&world.out).is_empty());

    let asked = Asked::new(Reply::Proceed);
    world.extract(&archive, &small, &new, None, &asked).unwrap();
    assert_eq!(asked.take().len(), 1);
    assert_eq!(names_in(&new), ["one", "two"]);

    let enough = drives(place("ext4", 2000));
    let last = world.out.join("last");
    world
        .extract(&archive, &enough, &last, None, &asked)
        .unwrap();
    assert!(asked.take().is_empty());
}

#[test]
fn the_size_of_a_tar_file_is_known_after_it_was_opened() {
    if !has(&["bsdtar"]) {
        return;
    }
    let world = world();
    let archive = world.archive(Format::TarGz);
    let small = drives(place("ext4", 1000));
    let asked = Asked::new(Reply::Proceed);
    world
        .extract(&archive, &small, &world.out, None, &asked)
        .unwrap();
    assert!(asked.take().is_empty());

    let visits = Visits::new(world.base.path().join("cache"));
    assert!(visits.current(&archive).is_none());
    visits.catalog(&archive, &Control::default()).unwrap();
    let catalog = visits.current(&archive).unwrap();
    let new = world.out.join("new");
    world
        .extract(&archive, &small, &new, Some(&catalog), &asked)
        .unwrap();
    assert_eq!(asked.take(), [room(&new, 2000, 1000)]);

    fs::write(&archive, "changed").unwrap();
    assert!(visits.current(&archive).is_none());
}

#[test]
fn chosen_items_are_counted_alone() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let world = world();
    let choice = Choice {
        archive: world.archive(Format::Zip),
        inside: PathBuf::new(),
        names: vec!["two".into()],
        bytes: 500,
    };
    let take = |free: u64, asked: &Asked| {
        let task = Task {
            drives: &drives(place("ext4", free)),
            replaced: None,
            control: &Control::default(),
            observer: asked,
        };
        take_out_on(&task, &choice, &world.out, None, None)
    };
    let asked = Asked::new(Reply::Cancel);
    assert!(matches!(take(499, &asked), Err(Error::Cancelled)));
    assert_eq!(asked.take(), [room(&world.out, 500, 499)]);
    assert!(names_in(&world.out).is_empty());
    take(500, &asked).unwrap();
    assert!(asked.take().is_empty());
    assert_eq!(names_in(&world.out), ["two"]);
}

#[test]
fn files_that_fat_cannot_hold_are_named_before_extracting() {
    let item = |path: &str, size: u64, is_dir: bool| Item {
        path: path.into(),
        size,
        modified: None,
        is_dir,
    };
    let limit = u64::from(u32::MAX);
    let check = |kind: &str, items: &[Item]| {
        let asked = Asked::new(Reply::Proceed);
        let task = Task {
            drives: &drives(place(kind, u64::MAX)),
            replaced: None,
            control: &Control::default(),
            observer: &asked,
        };
        super::super::room::check(&task, Path::new("/x"), items.iter(), 1)
    };
    let film = [
        item("films", 5 << 30, true),
        item("films/small", limit, false),
        item("films/large.mkv", limit + 1, false),
    ];
    assert_eq!(
        check("vfat", &film).unwrap_err().to_string(),
        "large.mkv is too large for FAT32, a file there can have 4 GiB at most"
    );
    check("vfat", &film[..2]).unwrap();
    check("exfat", &film).unwrap();
}

#[test]
fn chosen_items_are_written_to_the_drive_before_the_end() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let world = world();
    let choice = Choice {
        archive: world.archive(Format::Zip),
        inside: PathBuf::new(),
        names: vec!["two".into()],
        bytes: 500,
    };
    let stick = Place {
        removable: true,
        ..place("ext4", u64::MAX)
    };
    let control = Control::default();
    let stop = control.clone();
    let asked = Asked::new(Reply::Proceed);
    let take = |drives: &Drives| {
        let task = Task {
            drives,
            replaced: None,
            control: &control,
            observer: &asked,
        };
        take_out_on(&task, &choice, &world.out, None, None).unwrap()
    };
    let unpacked = take(&drives(stick.clone()).syncing(|_| Ok(())));
    assert!(!unpacked.outcome.unwritten);
    let written = asked.written.take();
    assert!(written.contains(&true) && written.last() == Some(&false));

    let hangs = drives(stick).syncing(move |_| {
        stop.cancel();
        std::thread::sleep(std::time::Duration::from_secs(1));
        Ok(())
    });
    assert!(take(&hangs).outcome.unwritten);
    assert_eq!(names_in(&world.out), ["two", "two (2)"]);
}

#[test]
fn creating_asks_when_the_files_do_not_fit() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let world = world();
    let sources = children(&world.base.path().join("tree"));
    for format in [Format::Zip, Format::TarGz] {
        let target = world.out.join(format!("new.{}", format.extension()));
        let create = |free: u64, asked: &Asked| {
            let task = Task {
                drives: &drives(place("ext4", free)),
                replaced: None,
                control: &Control::default(),
                observer: asked,
            };
            create_on(&task, &sources, &target, &plain(format))
        };
        let asked = Asked::new(Reply::Cancel);
        assert!(matches!(create(1999, &asked), Err(Error::Cancelled)));
        assert_eq!(asked.take(), [room(&world.out, 2000, 1999)]);
        assert!(names_in(&world.out).is_empty());
        create(2000, &asked).unwrap();
        assert!(asked.take().is_empty());
        fs::remove_file(&target).unwrap();
        let asked = Asked::new(Reply::Proceed);
        create(1, &asked).unwrap();
        assert_eq!(asked.take().len(), 1);
        fs::remove_file(&target).unwrap();
    }
}
