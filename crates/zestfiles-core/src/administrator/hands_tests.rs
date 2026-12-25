use super::*;
use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::os::unix::net::UnixListener;
use tempfile::{TempDir, tempdir};

const ACCESS_LIST: &str = "system.posix_acl_access";

struct Place {
    _root: TempDir,
    base: PathBuf,
}

#[derive(Default)]
struct Told {
    cancelled: bool,
    failed: Vec<String>,
    stayed: Vec<PathBuf>,
    done: Vec<usize>,
    total: (u64, u64),
}

fn place() -> Place {
    let root = tempdir().unwrap();
    let base = root.path().canonicalize().unwrap();
    for name in ["from", "to"] {
        fs::create_dir(base.join(name)).unwrap();
    }
    Place { _root: root, base }
}

impl Place {
    fn path(&self, name: &str) -> PathBuf {
        self.base.join(name)
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn copy(&self, from: &str, to: &str, existing: Existing) -> Step {
        Step::Copy {
            from: self.path(from),
            to: self.path(to),
            existing,
        }
    }

    fn carry(&self, from: &str, to: &str, existing: Existing) -> Step {
        Step::Move {
            from: self.path(from),
            to: self.path(to),
            existing,
        }
    }

    fn work(&self, steps: &[Step]) -> Told {
        work(vec![self.path("home/ada")], steps)
    }

    fn fine(&self, steps: &[Step]) {
        let told = self.work(steps);
        assert!(told.failed.is_empty(), "{:?}", told.failed);
        assert_eq!(told.done.len(), steps.len());
    }

    fn other_drive(&self) -> Option<(PathBuf, TempDir)> {
        let other = tempfile::tempdir_in("/dev/shm").ok()?;
        let path = other.path().canonicalize().unwrap();
        let device = |path: &Path| fs::metadata(path).unwrap().dev();
        (device(&path) != device(&self.base)).then_some((path, other))
    }

    fn tree(&self, name: &str) -> Vec<String> {
        let mut found = Vec::new();
        list(&self.path(name), Path::new(""), &mut found);
        found
    }
}

fn access_list() -> Vec<u8> {
    let mut list = 2u32.to_le_bytes().to_vec();
    for (tag, rights, id) in [
        (1u16, 6u16, u32::MAX),
        (2, 4, 1234),
        (4, 0, u32::MAX),
        (16, 4, u32::MAX),
        (32, 0, u32::MAX),
    ] {
        list.extend(tag.to_le_bytes());
        list.extend(rights.to_le_bytes());
        list.extend(id.to_le_bytes());
    }
    list
}

fn work(homes: Vec<PathBuf>, steps: &[Step]) -> Told {
    let mut told = Told::default();
    let control = Control::new();
    let mut report = |report| match report {
        Report::Failed { reason, .. } => told.failed.push(reason),
        Report::Stayed { path } => told.stayed.push(path),
        Report::Done { step } => told.done.push(step),
        Report::Total { items, bytes } => told.total = (items, bytes),
        _ => {}
    };
    let cancelled = Hands::new(homes, &control, &mut report).work(steps);
    told.cancelled = cancelled;
    told
}

fn list(folder: &Path, inside: &Path, found: &mut Vec<String>) {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|item| item.unwrap().file_name())
        .collect();
    names.sort();
    for name in names {
        let (path, shown) = (folder.join(&name), inside.join(&name));
        let kind = fs::symlink_metadata(&path).unwrap();
        if kind.is_symlink() {
            let target = fs::read_link(&path).unwrap();
            found.push(format!("{}@{}", shown.display(), target.display()));
        } else if kind.is_dir() {
            found.push(format!("{}/", shown.display()));
            list(&path, &shown, found);
        } else if kind.is_file() {
            let text = fs::read_to_string(&path).unwrap();
            found.push(format!("{}={text}", shown.display()));
        } else {
            found.push(shown.display().to_string());
        }
    }
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().mode() & 0o7777
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

#[test]
fn a_copy_keeps_contents_times_and_links_but_no_special_rights() {
    let place = place();
    let file = place.file("from/a/tool", "x");
    set_mode(&file, 0o4755);
    let time = std::time::UNIX_EPOCH + Duration::new(1_000_000_000, 5);
    let times = fs::FileTimes::new().set_modified(time);
    File::open(&file).unwrap().set_times(times).unwrap();
    symlink("/nowhere/x", place.path("from/a/link")).unwrap();
    set_mode(&place.path("from/a"), 0o750);
    let labelled = xattr::set(&file, "user.test", b"1").is_ok();
    place.fine(&[place.copy("from/a", "to/b", Existing::Refuse)]);
    assert_eq!(place.tree("to"), ["b/", "b/link@/nowhere/x", "b/tool=x"]);
    let new = place.path("to/b/tool");
    assert_eq!((mode(&new), mode(&place.path("to/b"))), (0o755, 0o750));
    let found = fs::metadata(&new).unwrap();
    assert_eq!((found.mtime(), found.mtime_nsec()), (1_000_000_000, 5));
    if labelled {
        assert_eq!(xattr::get(&new, "user.test").unwrap().unwrap(), b"1");
    }
    assert_eq!(mode(&file), 0o4755);
}

#[test]
fn no_link_on_the_way_is_followed() {
    let place = place();
    place.file("from/a", "a");
    place.file("real/kept", "kept");
    symlink(place.path("real"), place.path("way")).unwrap();
    let before = place.tree("real");
    let access = Access {
        files: Some(0o600),
        folders: Some(0o700),
        ..Access::default()
    };
    let through = place.path("way/kept");
    for step in [
        place.copy("from/a", "way/a", Existing::Refuse),
        place.copy("way/kept", "to/kept", Existing::Refuse),
        place.carry("way/kept", "to/kept", Existing::Refuse),
        place.copy("from/a", "way/kept", Existing::Replace),
        Step::Delete {
            path: through.clone(),
        },
        Step::Folder {
            path: place.path("way/new"),
        },
        Step::File {
            path: place.path("way/new"),
        },
        Step::Link {
            target: "/x".into(),
            link: place.path("way/new"),
        },
        Step::Access {
            path: through.clone(),
            access,
        },
        Step::Access {
            path: place.path("way"),
            access,
        },
    ] {
        let told = place.work(std::slice::from_ref(&step));
        assert!(told.done.is_empty(), "{step:?}");
        assert!(
            told.failed[0].contains("link"),
            "{step:?} {:?}",
            told.failed
        );
    }
    assert_eq!(place.tree("real"), before);
    assert!(place.tree("to").is_empty());
    place.fine(&[Step::Delete {
        path: place.path("way"),
    }]);
    assert_eq!(place.tree("real"), before);
}

#[test]
fn deleting_does_not_leave_the_folder() {
    let place = place();
    place.file("from/a/deep/b", "b");
    place.file("real/kept", "kept");
    symlink(place.path("real"), place.path("from/a/deep/way")).unwrap();
    let told = place.work(&[Step::Delete {
        path: place.path("from/a"),
    }]);
    assert_eq!((told.total, told.done), ((4, 0), vec![0]));
    assert!(place.tree("from").is_empty());
    assert_eq!(place.tree("real"), ["kept=kept"]);
}

#[test]
fn an_item_that_cannot_be_deleted_is_named_and_its_folder_stays() {
    if rustix::process::geteuid().is_root() {
        return;
    }
    let place = place();
    place.file("from/a/closed/b", "b");
    place.file("from/a/open", "x");
    set_mode(&place.path("from/a/closed"), 0o500);
    let told = place.work(&[Step::Delete {
        path: place.path("from/a"),
    }]);
    set_mode(&place.path("from/a/closed"), 0o700);
    assert!(told.done.is_empty());
    assert!(told.failed[0].contains("closed/b"));
    assert!(told.failed.last().unwrap().contains("completely"));
    assert_eq!(place.tree("from"), ["a/", "a/closed/", "a/closed/b=b"]);
}

#[test]
fn an_existing_item_is_refused_replaced_or_merged() {
    let place = place();
    place.file("from/a/one", "new");
    place.file("from/a/two", "new");
    place.file("from/a/in/three", "new");
    place.file("to/a/one", "old");
    place.file("to/a/in/four", "old");
    let before = place.tree("to");

    let told = place.work(&[place.copy("from/a", "to/a", Existing::Refuse)]);
    assert!(told.failed[0].contains("already exists"));
    assert_eq!(place.tree("to"), before);

    let told = place.work(&[place.copy("from/a", "to/a", Existing::Merge)]);
    assert!(told.failed.is_empty());
    assert_eq!(told.stayed, [place.path("to/a/one")]);
    assert_eq!(
        place.tree("to"),
        [
            "a/",
            "a/in/",
            "a/in/four=old",
            "a/in/three=new",
            "a/one=old",
            "a/two=new"
        ]
    );

    place.fine(&[place.copy("from/a", "to/a", Existing::Replace)]);
    let new = ["a/", "a/in/", "a/in/three=new", "a/one=new", "a/two=new"];
    assert_eq!(place.tree("to"), new);
    assert_eq!(place.tree("from"), new);

    place.file("from/file", "file");
    let told = place.work(&[place.copy("from/file", "to/a", Existing::Merge)]);
    assert!(told.failed[0].contains("already exists"));
    place.fine(&[place.copy("from/file", "to/a", Existing::Replace)]);
    assert_eq!(place.tree("to"), ["a=file"]);
}

#[test]
fn a_replacement_that_fails_leaves_the_old_item() {
    let place = place();
    place.file("from/a/one", "new");
    let _socket = UnixListener::bind(place.path("from/a/socket")).unwrap();
    place.file("to/a/one", "old");
    let told = place.work(&[place.copy("from/a", "to/a", Existing::Replace)]);
    assert!(told.done.is_empty());
    assert!(told.failed[0].contains("socket"));
    assert!(told.failed[1].contains("was not replaced"));
    assert_eq!(place.tree("to"), ["a/", "a/one=old"]);

    let told = place.work(&[place.copy("from/a", "to/b", Existing::Refuse)]);
    assert!(told.failed[1].contains("not copied completely"));
    assert_eq!(place.tree("to"), ["a/", "a/one=old", "b/", "b/one=new"]);

    let gone = place.work(&[place.copy("from/none", "to/a", Existing::Replace)]);
    assert!(gone.failed[0].contains("no such file"));
    assert_eq!(place.tree("to"), ["a/", "a/one=old", "b/", "b/one=new"]);
}

#[test]
fn items_are_moved_also_to_another_file_system() {
    let place = place();
    place.file("from/a/one", "1");
    place.file("from/b/one", "1");
    place.file("from/b/two", "2");
    place.file("to/b/two", "old");
    place.fine(&[place.carry("from/a", "to/a", Existing::Refuse)]);
    let told = place.work(&[place.carry("from/b", "to/b", Existing::Merge)]);
    assert_eq!(told.stayed, [place.path("to/b/two")]);
    assert_eq!(place.tree("from"), ["b/", "b/two=2"]);
    assert_eq!(
        place.tree("to"),
        ["a/", "a/one=1", "b/", "b/one=1", "b/two=old"]
    );

    let Some(other) = place.other_drive() else {
        return;
    };
    let one = place.path("to/a/one");
    set_mode(&one, 0o600);
    let has_access_list = xattr::set(&one, ACCESS_LIST, &access_list()).is_ok();
    let mode_before = mode(&one);
    place.fine(&[Step::Move {
        from: place.path("to/a"),
        to: other.0.join("a"),
        existing: Existing::Refuse,
    }]);
    assert!(!place.path("to/a").exists());
    assert_eq!(fs::read_to_string(other.0.join("a/one")).unwrap(), "1");
    assert_eq!(mode(&other.0.join("a/one")), mode_before);
    if has_access_list {
        assert_eq!(
            xattr::get(other.0.join("a/one"), ACCESS_LIST).unwrap(),
            Some(access_list())
        );
    }
    assert_eq!(fs::read_dir(&other.0).unwrap().count(), 1);
}

#[test]
fn a_move_that_is_stopped_after_the_copy_keeps_the_new_item() {
    let place = place();
    let Some(other) = place.other_drive() else {
        return;
    };
    for name in ["one", "two", "three"] {
        place.file(&format!("from/a/{name}"), "new");
    }
    let target = other.0.join("a");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("one"), "old").unwrap();
    let control = Control::new();
    let mut failed = Vec::new();
    let mut report = |report| match report {
        Report::Failed { reason, .. } => failed.push(reason),
        Report::Progress { .. } => {
            if fs::read(target.join("one")).is_ok_and(|text| text == b"new") {
                control.cancel();
            }
            std::thread::sleep(EVERY * 2);
        }
        _ => {}
    };
    let steps = [Step::Move {
        from: place.path("from/a"),
        to: target.clone(),
        existing: Existing::Replace,
    }];
    assert!(Hands::new(Vec::new(), &control, &mut report).work(&steps));
    assert_eq!(failed, Vec::<String>::new());
    assert!(place.path("from/a").exists());
    assert_eq!(fs::read_dir(&target).unwrap().count(), 3);
    assert_eq!(fs::read_dir(&other.0).unwrap().count(), 1);
}

#[test]
fn an_item_is_not_put_into_itself() {
    let place = place();
    place.file("from/a/one", "1");
    let before = place.tree("from");
    for existing in [Existing::Refuse, Existing::Replace, Existing::Merge] {
        for step in [
            place.copy("from/a", "from/a/b", existing),
            place.copy("from/a", "from/a", existing),
            place.carry("from/a/one", "from/a", existing),
            place.carry("from/a", "from/a", existing),
        ] {
            let told = place.work(std::slice::from_ref(&step));
            assert!(told.failed[0].contains("inside each other"), "{step:?}");
        }
    }
    assert_eq!(place.tree("from"), before);
}

#[test]
fn the_system_and_the_home_folders_are_protected() {
    let place = place();
    let home = place.file("home/ada/file", "x");
    let control = Control::new();
    let mut quiet = |_| {};
    let hands = Hands::new(vec![place.path("home/ada")], &control, &mut quiet);
    let refused = |path: &Path| {
        spot(path)
            .and_then(|spot| hands.protect(&spot, "deleted"))
            .err()
            .map(|error| error.to_string())
    };
    for path in [
        "/etc",
        "/usr",
        "/usr/bin",
        "/usr/share",
        "/var/lib",
        "/var/log",
        "/proc",
    ] {
        let text = refused(Path::new(path)).unwrap();
        assert!(text.contains("part of the system"), "{text}");
    }
    let root = refused(Path::new("/")).unwrap();
    assert!(root.contains("root folder"), "{root}");
    for path in [
        place.path("home/ada"),
        place.path("home"),
        place.base.clone(),
    ] {
        assert!(refused(&path).unwrap().contains("home folder"), "{path:?}");
    }
    assert_eq!(refused(&home), None);
    if Path::new("/dev/shm").is_dir() {
        assert!(
            refused(Path::new("/dev/shm"))
                .unwrap()
                .contains("mount point")
        );
    }
    for path in ["etc/x", "/a/../etc", "", "/etc/.."] {
        assert!(
            refused(Path::new(path)).unwrap().contains("full path"),
            "{path}"
        );
    }

    place.file("from/ada", "new");
    let kept = place.path("home/ada");
    for step in [
        Step::Delete { path: kept.clone() },
        place.carry("home/ada", "to/ada", Existing::Refuse),
        place.copy("from/ada", "home/ada", Existing::Replace),
        Step::Access {
            path: kept,
            access: Access::default(),
        },
    ] {
        let told = place.work(std::slice::from_ref(&step));
        assert!(told.failed[0].contains("home folder"), "{step:?}");
    }
    assert_eq!(place.tree("home"), ["ada/", "ada/file=x"]);
}

#[test]
fn new_items_and_links_are_made_once() {
    let place = place();
    let steps = [
        Step::Folder {
            path: place.path("to/folder"),
        },
        Step::File {
            path: place.path("to/file"),
        },
        Step::Link {
            target: "../from".into(),
            link: place.path("to/link"),
        },
    ];
    place.fine(&steps);
    assert_eq!(place.tree("to"), ["file=", "folder/", "link@../from"]);
    assert_eq!(mode(&place.path("to/folder")), 0o755);
    assert_eq!(mode(&place.path("to/file")), 0o644);
    let again = place.work(&steps);
    assert!(again.done.is_empty());
    assert!(
        again
            .failed
            .iter()
            .all(|text| text.contains("already exists"))
    );
}

#[test]
fn permissions_are_set_without_leaving_the_folder() {
    let place = place();
    let file = place.file("from/a/in/file", "x");
    let outside = place.file("real/file", "x");
    set_mode(&outside, 0o644);
    symlink(&outside, place.path("from/a/way")).unwrap();
    let own = fs::metadata(&file).unwrap();
    let mut access = Access {
        files: Some(0o640),
        folders: Some(0o750),
        owner: Some(own.uid()),
        group: Some(own.gid()),
        inside: true,
    };
    let step = |access| Step::Access {
        path: place.path("from/a"),
        access,
    };
    place.fine(&[step(access)]);
    assert_eq!(
        (mode(&file), mode(&place.path("from/a/in"))),
        (0o640, 0o750)
    );
    assert_eq!(mode(&outside), 0o644);
    access.folders = Some(0o700);
    access.inside = false;
    place.fine(&[step(access)]);
    assert_eq!(mode(&place.path("from/a")), 0o700);
    assert_eq!(mode(&place.path("from/a/in")), 0o750);
    if !rustix::process::geteuid().is_root() {
        access.owner = Some(0);
        assert_eq!(place.work(&[step(access)]).failed.len(), 1);
    }
}

#[test]
fn a_cancelled_copy_leaves_nothing_behind() {
    let place = place();
    place.file("from/a/small", "x");
    fs::write(place.path("from/a/zlarge"), vec![1; 8 << 20]).unwrap();
    place.file("to/a/old", "old");
    for existing in [Existing::Refuse, Existing::Replace] {
        let target = if existing == Existing::Replace {
            "to/a"
        } else {
            "to/b"
        };
        let control = Control::new();
        let mut seen = 0;
        let mut report = |report| {
            if let Report::Progress { bytes, .. } = report {
                seen = bytes;
                control.cancel();
            }
        };
        let steps = [place.copy("from/a", target, existing)];
        assert!(Hands::new(Vec::new(), &control, &mut report).work(&steps));
        assert!(seen < 8 << 20);
        assert_eq!(place.tree("to"), ["a/", "a/old=old"]);
    }
}
