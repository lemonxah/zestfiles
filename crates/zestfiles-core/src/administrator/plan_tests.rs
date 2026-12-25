use super::*;
use crate::administrator::serve;
use crate::ops::{Decision, OnFailure};
use std::cell::RefCell;
use std::os::unix::fs::symlink;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};
use tempfile::{TempDir, tempdir};

#[derive(Default)]
struct Script {
    answers: RefCell<Vec<Decision>>,
    asked: RefCell<Vec<String>>,
    seen: RefCell<Vec<Progress>>,
}

impl Script {
    fn new(answers: &[(Resolution, bool)]) -> Self {
        let decide = |(resolution, for_all): &(Resolution, bool)| Decision {
            resolution: resolution.clone(),
            for_all: *for_all,
        };
        Self {
            answers: RefCell::new(answers.iter().rev().map(decide).collect()),
            ..Self::default()
        }
    }

    fn asked(&self) -> Vec<String> {
        self.asked.borrow().clone()
    }
}

impl Observer for Script {
    fn progress(&self, progress: &Progress) {
        self.seen.borrow_mut().push(progress.clone());
    }

    fn conflict(&self, conflict: &Conflict) -> Decision {
        self.asked.borrow_mut().push(conflict.target.name.clone());
        self.answers.borrow_mut().pop().expect("no more questions")
    }

    fn failure(&self, _: &Path, _: &Error) -> OnFailure {
        panic!("the planner does not ask about failures")
    }
}

struct Place {
    _root: TempDir,
    base: PathBuf,
}

fn place(files: &[(&str, &str)]) -> Place {
    let root = tempdir().unwrap();
    let place = Place {
        base: root.path().canonicalize().unwrap(),
        _root: root,
    };
    for folder in ["from", "to"] {
        fs::create_dir(place.path(folder)).unwrap();
    }
    for (name, text) in files {
        let path = place.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    place
}

impl Place {
    fn path(&self, name: &str) -> PathBuf {
        self.base.join(name)
    }

    fn paths(&self, names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(|name| self.path(name)).collect()
    }

    fn files(&self, folder: &str) -> Vec<String> {
        let mut found = Vec::new();
        let mut waiting = vec![self.path(folder)];
        while let Some(folder) = waiting.pop() {
            for item in fs::read_dir(folder).unwrap() {
                let path = item.unwrap().path();
                if path.is_dir() && !path.is_symlink() {
                    waiting.push(path);
                } else {
                    let text = fs::read_to_string(&path).unwrap_or_default();
                    let name = path.strip_prefix(&self.base).unwrap();
                    found.push(format!("{}={text}", name.display()));
                }
            }
        }
        found.sort();
        found
    }
}

fn within() -> Caller {
    Caller::Within(Arc::new(|link| {
        let input = link.try_clone().unwrap();
        let _ = serve(input, link, Vec::new());
    }))
}

fn run(script: &Script, plan: impl FnOnce(&mut Planner<'_>) -> Result<()>) -> Result<Done> {
    let control = Control::new();
    let mut planner = Planner::new(&control, script);
    plan(&mut planner)?;
    planner.carry_out(&within())
}

#[test]
fn items_are_copied_and_their_targets_and_progress_told() {
    let place = place(&[("from/a", "1"), ("from/in/b", "22")]);
    let script = Script::default();
    let done = run(&script, |planner| {
        let sources = place.paths(&["from/a", "from/in"]);
        planner.transfer(Transfer::Copy, &sources, &place.path("to"))
    })
    .unwrap();
    assert_eq!(done.targets, place.paths(&["to/a", "to/in"]));
    assert!(done.failed.is_empty() && !done.cancelled);
    assert_eq!(place.files("to"), ["to/a=1", "to/in/b=22"]);
    let first = script.seen.borrow()[0].clone();
    assert_eq!((first.total_items, first.total_bytes), (3, 3));
}

#[test]
fn every_answer_about_a_file_is_followed() {
    let files = [("from/a.txt", "new"), ("to/a.txt", "old")];
    for (answer, expected) in [
        (Resolution::Skip, vec!["to/a.txt=old"]),
        (Resolution::Overwrite, vec!["to/a.txt=new"]),
        (
            Resolution::KeepBoth,
            vec!["to/a (2).txt=new", "to/a.txt=old"],
        ),
        (
            Resolution::Rename("b".into()),
            vec!["to/a.txt=old", "to/b=new"],
        ),
    ] {
        let place = place(&files);
        let script = Script::new(&[(answer.clone(), false)]);
        let done = run(&script, |planner| {
            planner.transfer(
                Transfer::Move,
                &place.paths(&["from/a.txt"]),
                &place.path("to"),
            )
        })
        .unwrap();
        assert_eq!(place.files("to"), expected, "{answer:?}");
        let skipped = answer == Resolution::Skip;
        assert_eq!(done.skipped, usize::from(skipped));
        assert_eq!(place.path("from/a.txt").exists(), skipped);
        assert_eq!(script.asked(), ["a.txt"]);
    }
}

#[test]
fn cancelling_at_a_question_changes_nothing() {
    let place = place(&[("from/a", "new"), ("from/b", "new"), ("to/b", "old")]);
    let script = Script::new(&[(Resolution::Cancel, false)]);
    let sources = place.paths(&["from/a", "from/b"]);
    let result = run(&script, |planner| {
        planner.transfer(Transfer::Copy, &sources, &place.path("to"))
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(place.files("to"), ["to/b=old"]);
}

#[test]
fn only_newer_files_replace_older_ones() {
    let place = place(&[
        ("from/in/new", "new"),
        ("from/in/old", "new"),
        ("to/in/new", "old"),
        ("to/in/old", "old"),
    ]);
    for (name, seconds) in [("from/in/old", 1_000), ("to/in/new", 1_000)] {
        let time = fs::FileTimes::new().set_modified(UNIX_EPOCH + Duration::from_secs(seconds));
        let file = fs::File::open(place.path(name)).unwrap();
        file.set_times(time).unwrap();
    }
    let script = Script::new(&[(Resolution::OverwriteOlder, true)]);
    let done = run(&script, |planner| {
        planner.transfer(
            Transfer::Copy,
            &place.paths(&["from/in"]),
            &place.path("to"),
        )
    })
    .unwrap();
    assert_eq!(place.files("to"), ["to/in/new=new", "to/in/old=old"]);
    assert_eq!((done.skipped, done.failed.len()), (1, 0));
    assert_eq!(script.asked(), ["in"]);
}

#[test]
fn a_merged_folder_asks_about_the_files_in_it() {
    let place = place(&[
        ("from/in/a", "new"),
        ("from/in/b", "new"),
        ("from/in/deep/c", "new"),
        ("from/in/deep/d", "new"),
        ("to/in/a", "old"),
        ("to/in/b", "old"),
        ("to/in/deep/c", "old"),
        ("to/in/kept", "old"),
    ]);
    let script = Script::new(&[
        (Resolution::Merge, false),
        (Resolution::Skip, false),
        (Resolution::Overwrite, true),
    ]);
    let done = run(&script, |planner| {
        planner.transfer(
            Transfer::Move,
            &place.paths(&["from/in"]),
            &place.path("to"),
        )
    })
    .unwrap();
    assert_eq!(script.asked(), ["in", "a", "b"]);
    assert!(done.failed.is_empty(), "{:?}", done.failed);
    assert_eq!(place.files("from"), ["from/in/a=new"]);
    assert_eq!(
        place.files("to"),
        [
            "to/in/a=old",
            "to/in/b=new",
            "to/in/deep/c=new",
            "to/in/deep/d=new",
            "to/in/kept=old"
        ]
    );
}

#[test]
fn a_file_that_nobody_was_asked_about_is_kept_and_told() {
    let place = place(&[("from/in/a", "new"), ("to/in/b", "old")]);
    let control = Control::new();
    let script = Script::new(&[(Resolution::Merge, false)]);
    let mut planner = Planner::new(&control, &script);
    let sources = place.paths(&["from/in"]);
    planner
        .transfer(Transfer::Copy, &sources, &place.path("to"))
        .unwrap();
    fs::write(place.path("to/in/a"), "since then").unwrap();
    let done = planner.carry_out(&within()).unwrap();
    assert!(done.failed[0].1.contains("was kept"));
    assert_eq!(place.files("to"), ["to/in/a=since then", "to/in/b=old"]);
}

#[test]
fn items_with_the_same_name_and_copies_in_place_get_new_names() {
    let place = place(&[("from/x/a.txt", "1"), ("from/y/a.txt", "2")]);
    let script = Script::default();
    run(&script, |planner| {
        let sources = place.paths(&["from/x/a.txt", "from/y/a.txt"]);
        planner.transfer(Transfer::Copy, &sources, &place.path("to"))?;
        planner.transfer(
            Transfer::Copy,
            &place.paths(&["from/x/a.txt"]),
            &place.path("from/x"),
        )?;
        planner.transfer(
            Transfer::Link,
            &place.paths(&["from/x/a.txt"]),
            &place.path("to"),
        )
    })
    .unwrap();
    assert_eq!(
        place.files("to"),
        ["to/a (2).txt=2", "to/a (3).txt=1", "to/a.txt=1"]
    );
    assert!(place.path("to/a (3).txt").is_symlink());
    assert_eq!(
        place.files("from/x"),
        ["from/x/a (2).txt=1", "from/x/a.txt=1"]
    );
}

#[test]
fn a_folder_is_not_put_into_itself_and_not_over_its_own_parent() {
    let place = place(&[("from/a/a/file", "1")]);
    let script = Script::new(&[(Resolution::Overwrite, false), (Resolution::Merge, false)]);
    let refused = |source: &str, folder: &str| {
        run(&script, |planner| {
            let sources = place.paths(&[source]);
            planner.transfer(Transfer::Move, &sources, &place.path(folder))
        })
        .unwrap_err()
        .to_string()
    };
    assert!(refused("from/a", "from/a/a").contains("into itself"));
    assert!(refused("from/a/a", "from").contains("contains the item"));
    assert!(refused("from/a/a", "from").contains("into itself"));
    assert_eq!(place.files("from"), ["from/a/a/file=1"]);
}

#[test]
fn a_folder_reached_through_a_link_is_the_real_one() {
    let place = place(&[("from/a", "1"), ("from/b", "2")]);
    symlink(place.path("to"), place.path("way")).unwrap();
    let script = Script::default();
    let done = run(&script, |planner| {
        planner.transfer(
            Transfer::Copy,
            &place.paths(&["from/a"]),
            &place.path("way"),
        )?;
        planner.new_folder(&place.path("way"), "new")?;
        planner.new_file(&place.path("way"), "text", Some(&place.path("from/b")))?;
        planner.new_file(&place.path("way"), "empty", None)
    })
    .unwrap();
    assert_eq!(
        done.targets,
        place.paths(&["to/a", "to/new", "to/text", "to/empty"])
    );
    let done = run(&script, |planner| {
        planner.delete(&place.paths(&["way/a", "way/new", "way/empty"]))
    })
    .unwrap();
    assert!(done.failed.is_empty(), "{:?}", done.failed);
    assert_eq!(place.files("to"), ["to/text=2"]);
}

#[test]
fn names_are_exchanged_and_passed_on() {
    let place = place(&[("to/a", "a"), ("to/b", "b"), ("to/c", "c"), ("to/d", "d")]);
    let rename = |pairs: &[(&str, &str)]| {
        let wanted: Vec<_> = pairs
            .iter()
            .map(|(from, to)| (place.path(from), (*to).to_string()))
            .collect();
        run(&Script::default(), |planner| planner.rename(&wanted)).unwrap()
    };
    let done = rename(&[("to/a", "b"), ("to/b", "a"), ("to/c", "d"), ("to/d", "e")]);
    assert!(done.failed.is_empty(), "{:?}", done.failed);
    assert_eq!(done.targets.len(), 4);
    let swapped = ["to/a=b", "to/b=a", "to/d=c", "to/e=d"];
    assert_eq!(place.files("to"), swapped);
    let taken = rename(&[("to/a", "b")]);
    assert_eq!((taken.targets.len(), taken.failed.len()), (0, 1));
    assert_eq!(place.files("to"), swapped);
    assert!(
        run(&Script::default(), |planner| {
            planner.rename(&[(place.path("to/a"), "x/y".into())])
        })
        .is_err()
    );
}

#[test]
fn selected_items_are_gathered_in_a_new_folder() {
    let place = place(&[("from/x/a", "1"), ("from/y/a", "2")]);
    let done = run(&Script::default(), |planner| {
        planner.gather(
            &place.path("to"),
            "both",
            &place.paths(&["from/x/a", "from/y/a"]),
        )
    })
    .unwrap();
    assert_eq!(done.targets, place.paths(&["to/both"]));
    assert_eq!(place.files("to"), ["to/both/a (2)=2", "to/both/a=1"]);
    assert!(place.files("from").is_empty());
}

#[test]
fn nothing_to_do_asks_for_no_password() {
    let place = place(&[("from/a", "1")]);
    let control = Control::new();
    let script = Script::default();
    let mut planner = Planner::new(&control, &script);
    planner
        .transfer(
            Transfer::Move,
            &place.paths(&["from/a"]),
            &place.path("from"),
        )
        .unwrap();
    assert!(planner.steps().is_empty());
    let never = Caller::Within(Arc::new(|_| panic!("started")));
    assert_eq!(planner.carry_out(&never).unwrap(), Done::default());
}
