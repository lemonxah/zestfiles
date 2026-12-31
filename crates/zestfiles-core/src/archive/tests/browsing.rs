use super::super::pick::take_out_with;
use super::*;
use crate::ops::{Conflict, Decision, Observer, OnFailure, Resolution};
use crate::trash::Trash;
use crate::undo::{Change, Record, undo_with};

struct Watcher {
    answer: Resolution,
    conflicts: RefCell<Vec<Conflict>>,
    seen: RefCell<Vec<Progress>>,
    stop: Option<Control>,
}

impl Watcher {
    fn new(answer: Resolution) -> Self {
        Self {
            answer,
            conflicts: RefCell::default(),
            seen: RefCell::default(),
            stop: None,
        }
    }
}

impl Observer for Watcher {
    fn progress(&self, progress: &Progress) {
        self.seen.borrow_mut().push(progress.clone());
        if let Some(control) = &self.stop {
            control.cancel();
        }
    }

    fn conflict(&self, conflict: &Conflict) -> Decision {
        self.conflicts.borrow_mut().push(conflict.clone());
        Decision {
            resolution: self.answer.clone(),
            for_all: false,
        }
    }

    fn failure(&self, _: &Path, _: &Error) -> OnFailure {
        OnFailure::Skip
    }
}

fn skip() -> Watcher {
    Watcher::new(Resolution::Skip)
}

fn choice(archive: &Path, inside: &str, names: &[&str]) -> Choice {
    Choice {
        archive: archive.to_path_buf(),
        inside: inside.into(),
        names: names.iter().map(ToString::to_string).collect(),
        bytes: 1,
    }
}

fn take(choice: &Choice, folder: &Path, password: Option<&str>) -> Result<Unpacked> {
    take_out(choice, folder, password, &Control::default(), &skip())
}

fn deep_tree(root: &Path) {
    write(root, "docs/plain.txt", "plain");
    write(root, "docs/deep/one.txt", "one");
    write(root, "docs/deep/two.txt", "two");
    write(root, "docs/other.txt", "other");
    write(root, "deep/one.txt", "not this one");
    write(root, "top.txt", "top");
    symlink("one.txt", root.join("docs/deep/link")).unwrap();
    symlink("../plain.txt", root.join("docs/deep/up")).unwrap();
    let run = write(root, "docs/deep/run.sh", "#!/bin/sh\n");
    fs::set_permissions(&run, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn every_format_gives_out_single_items() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    for format in Format::creatable().iter().copied() {
        let base = folder();
        let tree = base.path().join("tree");
        deep_tree(&tree);
        let archive = base.path().join(format!("pack.{}", format.extension()));
        pack(&children(&tree), &archive, &plain(format)).unwrap();

        let catalog = Catalog::read(&archive, None, &Control::default()).unwrap();
        let level = |inside: &str| -> Vec<String> {
            catalog
                .entries(&archive, Path::new(inside))
                .unwrap()
                .into_iter()
                .map(|entry| entry.name)
                .collect()
        };
        assert_eq!(level(""), ["deep", "docs", "top.txt"], "{format:?}");
        assert_eq!(level("docs"), ["deep", "other.txt", "plain.txt"]);
        assert_eq!(catalog.bytes(Path::new("docs/other.txt")), 5);

        let out = base.path().join("out");
        fs::create_dir(&out).unwrap();
        let unpacked = take(
            &choice(&archive, "docs", &["deep", "plain.txt"]),
            &out,
            None,
        )
        .unwrap();
        assert_eq!(names_in(&out), ["deep", "plain.txt"], "{format:?}");
        assert_eq!(
            names_in(&out.join("deep")),
            ["link", "one.txt", "run.sh", "two.txt", "up"],
            "{format:?}"
        );
        assert_eq!(fs::read(out.join("deep/one.txt")).unwrap(), b"one");
        assert_eq!(
            fs::read_link(out.join("deep/link")).unwrap(),
            Path::new("one.txt")
        );
        let mode = fs::metadata(out.join("deep/run.sh")).unwrap().mode();
        assert_eq!(mode & 0o777, 0o755, "{format:?}");
        assert!(unpacked.skipped.is_empty(), "{format:?} {unpacked:?}");
        assert_eq!(
            unpacked.outcome.changes,
            [
                Change::Created(out.join("deep")),
                Change::Created(out.join("plain.txt"))
            ]
        );
        assert_eq!(
            unpacked.outcome.targets,
            [out.join("deep"), out.join("plain.txt")]
        );
    }
}

#[test]
fn odd_names_are_taken_literally() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let tree = base.path().join("tree");
    let odd = [
        "*",
        "a?",
        "[ab]",
        "^c",
        "d$",
        "-dash",
        "@at",
        "new\nline",
        "back\\slash",
        "ünï 日本",
    ];
    for name in odd {
        write(&tree, &format!("in/{name}"), name);
    }
    for name in ["a1", "a", "b", "c", "d", "plain"] {
        write(&tree, &format!("in/{name}"), name);
    }
    fs::write(
        tree.join("in")
            .join(OsString::from_vec(b"raw\xff.txt".to_vec())),
        "raw",
    )
    .unwrap();
    for format in [Format::Zip, Format::SevenZip, Format::TarGz] {
        let archive = base.path().join(format!("odd.{}", format.extension()));
        pack(&children(&tree), &archive, &plain(format)).unwrap();
        for name in odd {
            let out = base.path().join("out");
            fs::create_dir(&out).unwrap();
            take(&choice(&archive, "in", &[name]), &out, None)
                .unwrap_or_else(|error| panic!("{format:?} {name:?} {error}"));
            assert_eq!(names_in(&out), [name], "{format:?}");
            assert_eq!(fs::read(out.join(name)).unwrap(), name.as_bytes());
            fs::remove_dir_all(&out).unwrap();
        }
    }
    let archive = base.path().join("odd.tar.gz");
    let shown = Catalog::read(&archive, None, &Control::default()).unwrap();
    let raw = shown
        .entries(&archive, Path::new("in"))
        .unwrap()
        .into_iter()
        .find(|entry| entry.name.starts_with("raw"))
        .unwrap();
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    take(&choice(&archive, "in", &[&raw.name]), &out, None).unwrap();
    let kept = OsString::from_vec(b"raw\xff.txt".to_vec());
    assert_eq!(fs::read(out.join(kept)).unwrap(), b"raw");
}

#[test]
fn a_hard_link_comes_out_without_its_partner() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    let archive = write(
        base.path(),
        "hard.tar",
        build_tar(&[
            tar_file("first/data", b"shared"),
            tar_link("second/same", "first/data", b'1'),
        ]),
    );
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    take(&choice(&archive, "", &["second"]), &out, None).unwrap();
    assert_eq!(names_in(&out), ["second"]);
    assert_eq!(fs::read(out.join("second/same")).unwrap(), b"shared");
}

#[test]
fn single_items_of_hostile_archives_stay_inside() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let victim = write(base.path(), "victim/file", "precious");
    write(base.path(), "secret", "precious");
    let outside = base.path().join("victim");
    let outside = outside.to_str().unwrap();
    let archive = write(
        &base.path().join("area"),
        "bad.tar",
        build_tar(&[
            tar_file("in/ok.txt", b"fine"),
            tar_file("in/deep/readme", b"text"),
            tar_link("in/deep/climbs", "../../in/ok.txt", b'2'),
            tar_link("in/deep/secret", "../../../secret", b'2'),
            tar_link("in/direct", outside, b'2'),
            tar_file("in/direct/file", b"evil"),
            tar_link("in/pipe", "", b'6'),
            tar_file("in/../../escape", b"evil"),
        ]),
    );
    let zip = write(
        &base.path().join("area"),
        "bad.zip",
        build_zip(&[
            Sample::file(b"in/ok.txt", b"fine"),
            Sample::link(b"in/direct", outside.as_bytes()),
            Sample::file(b"in/direct/file", b"evil"),
        ]),
    );
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();

    let unpacked = take(&choice(&archive, "in", &["deep"]), &out, None).unwrap();
    assert_eq!(names_in(&out.join("deep")), ["readme"]);
    let mut skipped: Vec<&str> = unpacked
        .skipped
        .iter()
        .map(|item| item.path.as_str())
        .collect();
    skipped.sort_unstable();
    assert_eq!(skipped, ["in/deep/climbs", "in/deep/secret"]);
    fs::remove_dir_all(out.join("deep")).unwrap();

    for (archive, inside, name) in [
        (&archive, "in", "direct"),
        (&archive, "in/direct", "file"),
        (&archive, "in", "pipe"),
        (&zip, "in", "direct"),
        (&zip, "in/direct", "file"),
    ] {
        let result = take(&choice(archive, inside, &[name]), &out, None);
        for entry in walkdir::WalkDir::new(&out).min_depth(1) {
            let entry = entry.unwrap();
            assert!(!entry.path_is_symlink(), "{inside}/{name}");
        }
        if name != "file" {
            assert!(matches!(result, Err(Error::Invalid(_))), "{result:?}");
        }
        fs::remove_dir_all(&out).unwrap();
        fs::create_dir(&out).unwrap();
        assert_eq!(fs::read(&victim).unwrap(), b"precious");
        assert_eq!(names_in(&base.path().join("victim")), ["file"]);
    }
    assert_eq!(names_in(base.path()), ["area", "out", "secret", "victim"]);
}

#[test]
fn existing_files_are_asked_about_and_undo_removes_only_new_ones() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let tree = base.path().join("tree");
    deep_tree(&tree);
    let archive = base.path().join("a.zip");
    pack(&children(&tree), &archive, &plain(Format::Zip)).unwrap();
    let out = base.path().join("out");
    let control = Control::default();
    let run = |answer, names: &[&str]| {
        let watcher = Watcher::new(answer);
        let unpacked = take_out(
            &choice(&archive, "docs", names),
            &out,
            None,
            &control,
            &watcher,
        )
        .unwrap();
        (unpacked.outcome, watcher.conflicts.into_inner())
    };
    write(&out, "plain.txt", "mine");
    let (outcome, conflicts) = run(Resolution::Skip, &["plain.txt"]);
    assert_eq!(fs::read(out.join("plain.txt")).unwrap(), b"mine");
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].source.path, archive.join("docs/plain.txt"));
    assert_eq!(outcome.skipped, [archive.join("docs/plain.txt")]);
    assert!(outcome.changes.is_empty());

    let (outcome, _) = run(Resolution::KeepBoth, &["plain.txt"]);
    assert_eq!(names_in(&out).len(), 2);
    assert_eq!(fs::read(&outcome.targets[0]).unwrap(), b"plain");
    fs::remove_file(&outcome.targets[0]).unwrap();

    write(&out, "deep/mine.txt", "mine");
    let (outcome, conflicts) = run(Resolution::Merge, &["deep"]);
    assert_eq!(conflicts.len(), 1);
    assert_eq!(names_in(&out.join("deep")).len(), 5);
    let trash = Trash::with(base.path().join("trash"), Vec::new());
    let record = Record {
        label: "x".into(),
        changes: outcome.changes,
    };
    let undone = undo_with(&trash, record, &control).unwrap();
    assert!(undone.failed.is_empty(), "{undone:?}");
    assert_eq!(names_in(&out.join("deep")), ["mine.txt"]);
    assert_eq!(names_in(&out), ["deep", "plain.txt"]);

    let (_, _) = run(Resolution::Overwrite, &["plain.txt"]);
    assert_eq!(fs::read(out.join("plain.txt")).unwrap(), b"plain");
}

#[test]
fn a_password_is_only_needed_for_encrypted_items() {
    if !has(&["7z"]) {
        return;
    }
    let base = folder();
    let secret = write(base.path(), "in/secret.txt", "secret");
    let open = write(base.path(), "in/open.txt", "open");
    let archive = base.path().join("mixed.zip");
    let locked = Compression {
        password: Some("sesame".into()),
        ..plain(Format::Zip)
    };
    pack(&[secret], &archive, &locked).unwrap();
    process::run(
        Command::new("7z")
            .args(["a", "-bso0", "-bsp0"])
            .arg(&archive)
            .arg(&open),
        &Control::default(),
    )
    .unwrap();
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    take(&choice(&archive, "", &["open.txt"]), &out, None).unwrap();
    assert_eq!(names_in(&out), ["open.txt"]);
    let secret = choice(&archive, "", &["secret.txt"]);
    assert!(matches!(
        take(&secret, &out, None),
        Err(Error::PasswordNeeded)
    ));
    assert!(matches!(
        take(&secret, &out, Some("no")),
        Err(Error::WrongPassword)
    ));
    assert_eq!(names_in(&out), ["open.txt"]);
    take(&secret, &out, Some("sesame")).unwrap();
    assert_eq!(fs::read(out.join("secret.txt")).unwrap(), b"secret");
}

#[test]
fn only_the_chosen_names_are_asked_for() {
    let base = folder();
    let log = base.path().join("log");
    let tool = fake_tool(
        base.path(),
        &format!("printf '%s\\n' \"$@\" >> '{}'; exit 2", log.display()),
    );
    let tools = Tools {
        bsdtar: Some(tool.clone()),
        seven_zip: Some(tool),
        unrar: None,
    };
    let zip = write(
        base.path(),
        "a.zip",
        build_zip(&[
            Sample::file(b"in/a*", b"x"),
            Sample {
                flags: 1,
                ..Sample::file(b"in/b", b"x")
            },
        ]),
    );
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    let task = Task {
        drives: &Drives::none(),
        replaced: None,
        control: &Control::default(),
        observer: &skip(),
    };
    let choice = choice(&zip, "in", &["a*"]);
    let result = take_out_with(&task, &choice, &out, &tools, Some("sesame"), None);
    assert!(result.is_err());
    assert!(names_in(&out).is_empty());
    let log = fs::read_to_string(log).unwrap();
    assert!(log.lines().any(|line| line == "-i!in/a*"), "{log}");
    assert!(!log.contains("in/b") && !log.contains("sesame"));
}

#[test]
fn cancelling_and_missing_items_leave_nothing_behind() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let tree = base.path().join("tree");
    deep_tree(&tree);
    let archive = base.path().join("a.tar.gz");
    pack(&children(&tree), &archive, &plain(Format::TarGz)).unwrap();
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    let control = Control::default();
    let watcher = Watcher {
        stop: Some(control.clone()),
        ..skip()
    };
    let result = take_out(
        &choice(&archive, "", &["docs"]),
        &out,
        None,
        &control,
        &watcher,
    );
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(names_in(&out).is_empty());

    let missing = take(&choice(&archive, "docs", &["nothing"]), &out, None).unwrap_err();
    assert_eq!(
        missing.to_string(),
        "docs/nothing in a.tar.gz could not be read from the archive"
    );
    let some = take(
        &choice(&archive, "docs", &["nothing", "plain.txt"]),
        &out,
        None,
    )
    .unwrap();
    assert_eq!(names_in(&out), ["plain.txt"]);
    assert_eq!(some.skipped[0].path, "docs/nothing");
}

#[test]
fn opened_files_are_private_read_only_and_cleaned_up() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let tree = base.path().join("tree");
    deep_tree(&tree);
    let archive = base.path().join("a.zip");
    pack(&children(&tree), &archive, &plain(Format::Zip)).unwrap();
    let control = Control::default();
    let visits = Visits::new(base.path().join("cache/archives"));
    let fetch = |names: &[&str], read_only| {
        visits
            .fetch(
                &choice(&archive, "docs", names),
                read_only,
                None,
                &control,
                &skip(),
            )
            .unwrap()
            .0
    };
    let opened = fetch(&["deep", "plain.txt"], true);
    assert_eq!(opened.len(), 2);
    assert!(opened[0].starts_with(visits.folder()));
    let mode = |path: &Path| fs::metadata(path).unwrap().mode() & 0o777;
    assert_eq!(mode(visits.folder()), 0o700);
    assert_eq!(mode(opened[1].parent().unwrap()), 0o700);
    assert_eq!(mode(&opened[1]), 0o400);
    assert_eq!(mode(&opened[0].join("run.sh")), 0o400);
    assert_eq!(fs::read(&opened[1]).unwrap(), b"plain");
    assert_eq!(fetch(&["plain.txt"], true), [opened[1].clone()]);
    let copied = fetch(&["plain.txt"], false);
    assert_ne!(copied[0], opened[1]);
    assert_eq!(mode(&copied[0]) & 0o600, 0o600);
    assert_eq!(
        visits.origin(&opened[1]),
        Some((archive.clone(), "docs/plain.txt".into()))
    );
    visits.close();
    assert!(names_in(visits.folder()).is_empty());
    let after = visits.fetch(
        &choice(&archive, "docs", &["plain.txt"]),
        true,
        None,
        &control,
        &skip(),
    );
    assert!(matches!(after, Err(Error::Cancelled)));
}

#[test]
fn leftovers_are_swept_but_not_those_of_a_running_window() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let archive = base.path().join("a.zip");
    let source = write(base.path(), "a.txt", "x");
    pack(&[source], &archive, &plain(Format::Zip)).unwrap();
    let cache = base.path().join("cache");
    let visits = Visits::new(cache.clone());
    let kept = visits
        .fetch(
            &choice(&archive, "", &["a.txt"]),
            true,
            None,
            &Control::default(),
            &skip(),
        )
        .unwrap()
        .0;
    write(&cache, "run-old/0/secret", "x");
    write(&cache, "run-old.lock", "");
    write(&cache, "run-older/0/secret", "x");
    write(&cache, "other/file", "x");
    sweep(&cache);
    assert!(kept[0].is_file());
    assert_eq!(names_in(&cache).len(), 3);
    assert!(cache.join("other/file").is_file());
    drop(visits);
    assert_eq!(names_in(&cache), ["other"]);
}

#[test]
fn a_visit_remembers_its_password_until_it_ends() {
    if !has(&["7z", "bsdtar"]) {
        return;
    }
    let base = folder();
    let source = write(base.path(), "in/secret.txt", "secret");
    let archive = base.path().join("a.7z");
    let compression = Compression {
        password: Some("sesame".into()),
        ..plain(Format::SevenZip)
    };
    pack(
        &[source.parent().unwrap().to_path_buf()],
        &archive,
        &compression,
    )
    .unwrap();
    let control = Control::default();
    let visits = Visits::new(base.path().join("cache"));
    assert!(matches!(
        visits.catalog(&archive, &control),
        Err(Error::PasswordNeeded)
    ));
    assert_eq!(visits.split(&archive.join("in")), None);
    visits.set_password(&archive, Some("no".into()));
    assert!(matches!(
        visits.catalog(&archive, &control),
        Err(Error::WrongPassword)
    ));
    visits.set_password(&archive, Some("sesame".into()));
    let catalog = visits.catalog(&archive, &control).unwrap();
    assert!(catalog.is_encrypted() && catalog.is_folder(Path::new("in")));
    assert_eq!(
        visits.split(&archive.join("in/secret.txt")),
        Some((archive.clone(), "in/secret.txt".into()))
    );
    assert_eq!(visits.split(&archive), None);
    visits.keep_only(&[&archive]);
    assert_eq!(visits.password(&archive).as_deref(), Some("sesame"));
    visits.keep_only(&[Path::new("/other.zip")]);
    assert_eq!(visits.password(&archive), None);
    assert!(matches!(
        visits.catalog(&archive, &control),
        Err(Error::PasswordNeeded)
    ));
}

#[test]
fn a_changed_archive_is_read_again() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let archive = base.path().join("a.zip");
    write(
        base.path(),
        "a.zip",
        build_zip(&[Sample::file(b"one", b"1")]),
    );
    let visits = Visits::new(base.path().join("cache"));
    let control = Control::default();
    let first = visits.catalog(&archive, &control).unwrap();
    assert!(std::sync::Arc::ptr_eq(
        &first,
        &visits.catalog(&archive, &control).unwrap()
    ));
    write(
        base.path(),
        "a.zip",
        build_zip(&[Sample::file(b"one", b"1"), Sample::file(b"two", b"2")]),
    );
    let second = visits.catalog(&archive, &control).unwrap();
    assert_eq!(second.entries(&archive, Path::new("")).unwrap().len(), 2);
}

#[test]
fn iso_images_are_browsed() {
    if !has(&["bsdtar", "xorriso"]) {
        return;
    }
    let base = folder();
    let tree = base.path().join("tree");
    write(&tree, "docs/read me.txt", "text");
    write(&tree, "top.txt", "top");
    let image = base.path().join("disc.iso");
    process::run(
        Command::new("xorriso")
            .args(["-as", "mkisofs", "-quiet", "-R", "-J", "-o"])
            .arg(&image)
            .arg(&tree),
        &Control::default(),
    )
    .unwrap();
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    let find = |name| process::find_program(name);
    for tools in [
        Tools {
            bsdtar: find("bsdtar"),
            ..Tools::default()
        },
        Tools::find(),
    ] {
        let shown = listing::inspect(&image, &tools, None, &Control::default()).unwrap();
        assert!(paths(&shown.items).contains(&"docs/read me.txt"));
        let task = Task {
            drives: &Drives::none(),
            replaced: None,
            control: &Control::default(),
            observer: &skip(),
        };
        let choice = choice(&image, "docs", &["read me.txt"]);
        take_out_with(&task, &choice, &out, &tools, None, None).unwrap();
        assert_eq!(fs::read(out.join("read me.txt")).unwrap(), b"text");
        fs::remove_file(out.join("read me.txt")).unwrap();
    }
}

#[test]
fn an_archive_inside_an_archive_is_shown_at_its_place() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    write(base.path(), "in/docs/deep/a.txt", "a");
    let inner = base.path().join("box/inner.zip");
    fs::create_dir(base.path().join("box")).unwrap();
    pack(&[base.path().join("in/docs")], &inner, &plain(Format::Zip)).unwrap();
    let outer = base.path().join("outer.zip");
    pack(&[base.path().join("box")], &outer, &plain(Format::Zip)).unwrap();
    let control = Control::default();
    let visits = Visits::new(base.path().join("cache"));
    visits.catalog(&outer, &control).unwrap();
    let copy = visits
        .fetch(
            &choice(&outer, "box", &["inner.zip"]),
            true,
            None,
            &control,
            &skip(),
        )
        .unwrap()
        .0
        .remove(0);
    let place = outer.join("box/inner.zip");
    assert_eq!(visits.shown(&copy), place);
    assert_eq!(visits.shown(&copy.join("docs")), place.join("docs"));
    assert_eq!(visits.shown(&outer.join("box")), outer.join("box"));
    assert_eq!(
        visits.folder_at(&place),
        Some((outer.clone(), "box/inner.zip".into()))
    );
    visits.catalog(&copy, &control).unwrap();
    assert_eq!(
        visits.split(&place),
        Some((outer.clone(), "box/inner.zip".into()))
    );
    assert_eq!(visits.folder_at(&place), Some((copy.clone(), "".into())));
    for path in [place.join("docs/deep"), copy.join("docs/deep")] {
        assert_eq!(
            visits.split(&path),
            Some((copy.clone(), "docs/deep".into()))
        );
    }
    assert_eq!(visits.folder_at(&outer), Some((outer.clone(), "".into())));
    visits.keep_only(&[&copy]);
    assert!(visits.known(&outer).is_some());
}

#[test]
fn a_link_needs_its_target() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    let archive = write(
        base.path(),
        "links.tar",
        build_tar(&[tar_file("in/data", b"x"), tar_link("in/link", "data", b'2')]),
    );
    let out = base.path().join("out");
    fs::create_dir(&out).unwrap();
    let alone = take(&choice(&archive, "in", &["link"]), &out, None);
    assert!(names_in(&out).is_empty());
    assert_eq!(
        alone.unwrap_err().to_string(),
        "in/link in links.tar is a link to something that was not extracted"
    );
    let both = take(&choice(&archive, "in", &["link", "data"]), &out, None).unwrap();
    assert!(both.skipped.is_empty());
    assert_eq!(names_in(&out), ["data", "link"]);
}

#[test]
fn only_quick_items_are_previewed() {
    let base = folder();
    let small = write(base.path(), "a.tar.gz", "\x1f\u{8b}");
    assert!(is_quick(&small, 8 << 20));
    assert!(!is_quick(&small, (8 << 20) + 1));
    for (name, quick) in [("b.zip", true), ("b.tar", false), ("b.7z", false)] {
        let large = write(base.path(), name, "");
        fs::File::options()
            .write(true)
            .open(&large)
            .unwrap()
            .set_len((64 << 20) + 1)
            .unwrap();
        assert_eq!(is_quick(&large, 10), quick, "{name}");
    }
}

#[test]
fn a_changed_copy_is_not_given_out_again() {
    if !has(&["bsdtar", "7z"]) {
        return;
    }
    let base = folder();
    let tree = base.path().join("tree");
    deep_tree(&tree);
    let archive = base.path().join("a.zip");
    pack(&children(&tree), &archive, &plain(Format::Zip)).unwrap();
    let visits = Visits::new(base.path().join("cache"));
    let fetch = || {
        visits
            .fetch(
                &choice(&archive, "", &["docs"]),
                false,
                None,
                &Control::default(),
                &skip(),
            )
            .unwrap()
            .0
            .remove(0)
    };
    let first = fetch();
    assert_eq!(fetch(), first);
    fs::rename(first.join("deep/one.txt"), base.path().join("moved")).unwrap();
    let second = fetch();
    assert_ne!(second, first);
    assert!(second.join("deep/one.txt").is_file());
    assert_eq!(fetch(), second);
}

#[test]
fn names_are_not_read_as_patterns() {
    use crate::archive::tool::literal_pattern;
    assert_eq!(literal_pattern("a[1]*.txt"), "a\\[1\\]\\*.txt");
    assert_eq!(literal_pattern("^b\\?$"), "\\^b\\\\\\?\\$");
    assert_eq!(literal_pattern("plain ö.txt"), "plain ö.txt");
}

#[test]
fn a_cache_folder_that_was_open_for_others_is_closed() {
    if !has(&["bsdtar"]) {
        return;
    }
    let base = folder();
    let archive = write(base.path(), "a.tar", build_tar(&[tar_file("a", b"1")]));
    let cache = base.path().join("cache");
    fs::create_dir(&cache).unwrap();
    fs::set_permissions(&cache, fs::Permissions::from_mode(0o777)).unwrap();
    let visits = Visits::new(cache.clone());
    let wanted = choice(&archive, "", &["a"]);
    let fetched = visits.fetch(&wanted, true, None, &Control::default(), &skip());
    assert_eq!(fetched.unwrap().0.len(), 1);
    assert_eq!(fs::metadata(&cache).unwrap().mode() & 0o777, 0o700);
}
