use super::walk::walk_keeping;
use super::*;
use std::collections::BTreeMap;
use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::sync::Mutex;
use tempfile::{TempDir, tempdir};

const KIB: usize = 1024;

fn quiet(_: Progress) {}

fn write(root: &Path, name: &str, size: usize) -> u64 {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, vec![7; size]).unwrap();
    fs::File::open(&path).unwrap().sync_all().unwrap();
    fs::metadata(&path).unwrap().blocks() * 512
}

fn sample() -> (TempDir, PathBuf) {
    let folder = tempdir().unwrap();
    let root = folder.path().canonicalize().unwrap().join("top");
    write(&root, "films/one", 512 * KIB);
    write(&root, "films/two", 256 * KIB);
    write(&root, "music/old/song", 128 * KIB);
    write(&root, "note", 64 * KIB);
    (folder, root)
}

fn scan(root: &Path) -> Scan {
    Scan::of(root, &Control::new(), &quiet).unwrap()
}

fn tree(scan: &Scan) -> BTreeMap<PathBuf, (u64, u64)> {
    let mut found = BTreeMap::new();
    let mut waiting = vec![0];
    while let Some(id) = waiting.pop() {
        let folder = scan.folder(id);
        let path = scan.path(id);
        assert_eq!(scan.find(&path), Some(id));
        for inner in &folder.inner {
            assert_eq!(scan.above(*inner), Some(id));
        }
        for file in &folder.files {
            found.insert(path.join(&*file.name), (file.bytes, 1));
        }
        found.insert(path, (folder.total.bytes, folder.total.files));
        waiting.extend(&folder.inner);
    }
    found
}

fn bytes(scan: &Scan, path: &Path) -> u64 {
    scan.folder(scan.find(path).unwrap()).total.bytes
}

fn renew(scan: &mut Scan, folder: &Path) {
    let question = scan.ask(folder).unwrap();
    assert!(scan.apply(question.answer(&Control::new()).unwrap()));
}

fn is_root() -> bool {
    rustix::process::geteuid().is_root()
}

#[test]
fn every_folder_has_the_size_of_everything_inside() {
    let (_folder, root) = sample();
    let scan = scan(&root);
    let on_disk = |name: &str| fs::metadata(root.join(name)).unwrap().blocks() * 512;
    let films = on_disk("films/one") + on_disk("films/two");
    let song = on_disk("music/old/song");
    assert_eq!(bytes(&scan, &root.join("films")), films);
    assert_eq!(bytes(&scan, &root.join("music")), song);
    assert_eq!(bytes(&scan, &root.join("music/old")), song);
    assert_eq!(bytes(&scan, &root), films + song + on_disk("note"));
    assert_eq!(scan.folder(0).total.files, 4);
    assert_eq!(tree(&scan).len(), 8);
    assert_eq!(scan.root(), root);
    assert_eq!(scan.find(&root.join("films/one")), None);
    assert_eq!(scan.find(root.parent().unwrap()), None);
    let shares = scan.shares(0);
    assert_eq!(shares.len(), 3);
    assert_eq!(shares[OsStr::new("films")].bytes, films);
    assert_eq!(shares[OsStr::new("note")].bytes, on_disk("note"));
}

#[test]
fn holes_take_no_space_and_hard_links_count_once() {
    let (_folder, root) = sample();
    let before = bytes(&scan(&root), &root);
    let hole = fs::File::create(root.join("hole")).unwrap();
    hole.set_len(1 << 40).unwrap();
    fs::hard_link(root.join("films/one"), root.join("music/again")).unwrap();
    symlink(&root, root.join("music/loop")).unwrap();
    let after = scan(&root);
    let link = fs::symlink_metadata(root.join("music/loop"))
        .unwrap()
        .blocks()
        * 512;
    assert_eq!(bytes(&after, &root), before + link);
    assert_eq!(after.folder(0).total.files, 7);
}

#[test]
fn folders_without_access_are_told() {
    if is_root() {
        return;
    }
    let (_folder, root) = sample();
    let closed = root.join("music/old");
    fs::set_permissions(&closed, Permissions::from_mode(0o000)).unwrap();
    let scan = scan(&root);
    fs::set_permissions(&closed, Permissions::from_mode(0o755)).unwrap();
    let id = scan.find(&closed).unwrap();
    assert_eq!(scan.folder(id).state, State::Closed);
    assert_eq!(scan.counted(&closed), None);
    assert_eq!(scan.folder(0).total.closed, 1);
    assert_eq!(bytes(&scan, &root.join("music")), 0);
    assert_eq!(scan.shares(0)[OsStr::new("music")].state, State::Closed);
    assert_eq!(scan.shares(0)[OsStr::new("films")].state, State::Counted);
    assert!(Scan::of(&root.join("gone"), &Control::new(), &quiet).is_err());
    assert!(Scan::of(&root.join("note"), &Control::new(), &quiet).is_err());
}

#[test]
fn other_file_systems_and_virtual_folders_are_not_counted() {
    let far = Scan::of(Path::new("/proc"), &Control::new(), &quiet);
    assert!(far.unwrap_err().to_string().contains("no space"));
    let dev = |path: &str| fs::metadata(path).map(|found| found.dev()).ok();
    if dev("/dev/shm").is_none() || dev("/dev/shm") == dev("/dev") {
        return;
    }
    let scan = scan(Path::new("/dev"));
    let id = scan.find(Path::new("/dev/shm")).unwrap();
    assert_eq!(scan.folder(id).state, State::Apart);
    assert!(scan.folder(0).total.apart >= 1);
    assert!(scan.ask(Path::new("/dev/shm")).is_none());
}

#[test]
fn a_scan_tells_how_far_it_is_and_can_be_stopped() {
    let (_folder, root) = sample();
    for index in 0..600 {
        fs::create_dir_all(root.join(format!("many/{index}/deep"))).unwrap();
        fs::write(root.join(format!("many/{index}/file")), "x").unwrap();
    }
    assert_eq!(scan(&root).folder(0).total.files, 604);
    let told = Mutex::new(Vec::new());
    let control = Control::new();
    let tell = |progress: Progress| {
        told.lock().unwrap().push(progress);
        control.cancel();
    };
    let slow = |progress| {
        tell(progress);
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    let mut stopped = false;
    for _ in 0..200 {
        if Scan::of(&root, &control, &slow).is_err() {
            stopped = true;
            break;
        }
    }
    control.cancel();
    assert!(Scan::of(&root, &control, &quiet).is_err());
    if stopped {
        assert!(told.lock().unwrap()[0].files > 0);
    }
}

#[test]
fn small_files_are_added_up_when_there_are_too_many() {
    let (_folder, root) = sample();
    write(&root, "films/large", 2 * KIB * KIB);
    let whole = bytes(&scan(&root), &root);
    let short = walk_keeping(&root, &Control::new(), &quiet, 0).unwrap();
    assert_eq!(bytes(&short, &root), whole);
    assert_eq!(short.folder(0).total.files, 5);
    assert_eq!(short.folder(0).small.files, 1);
    let largest = short.largest(0, 10);
    assert_eq!(largest.len(), 1);
    assert_eq!(largest[0].0, root.join("films/large"));
}

#[test]
fn the_largest_files_of_every_folder_are_found() {
    let (_folder, root) = sample();
    fs::write(root.join("empty"), "").unwrap();
    let scan = scan(&root);
    let names = |id, most| -> Vec<String> {
        scan.largest(id, most)
            .into_iter()
            .map(|(path, _)| path.strip_prefix(&root).unwrap().display().to_string())
            .collect()
    };
    assert_eq!(
        names(0, 10),
        ["films/one", "films/two", "music/old/song", "note"]
    );
    assert_eq!(names(0, 2), ["films/one", "films/two"]);
    let music = scan.find(&root.join("music")).unwrap();
    assert_eq!(names(music, 10), ["music/old/song"]);
}

#[test]
fn changes_in_a_folder_are_taken_over() {
    let (_folder, root) = sample();
    let mut old = scan(&root);
    fs::remove_file(root.join("films/one")).unwrap();
    write(&root, "films/three", 300 * KIB);
    write(&root, "films/new/deep/four", 40 * KIB);
    renew(&mut old, &root.join("films"));
    assert_eq!(tree(&old), tree(&scan(&root)));

    fs::remove_dir_all(root.join("films")).unwrap();
    fs::rename(root.join("music"), root.join("sound")).unwrap();
    renew(&mut old, &root);
    assert_eq!(tree(&old), tree(&scan(&root)));

    fs::remove_dir_all(root.join("sound/old")).unwrap();
    renew(&mut old, &root.join("sound/old"));
    assert_eq!(tree(&old), tree(&scan(&root)));
    assert!(old.ask(&root.join("sound/old")).is_none());
    assert!(old.ask(Path::new("/elsewhere")).is_none());

    let before = tree(&old);
    fs::remove_dir_all(&root).unwrap();
    let question = old.ask(&root).unwrap();
    assert!(!old.apply(question.answer(&Control::new()).unwrap()));
    assert_eq!(tree(&old), before);
}

#[test]
fn a_new_scan_of_a_folder_takes_its_place() {
    let (_folder, root) = sample();
    let mut old = scan(&root);
    write(&root, "music/old/more/other", 90 * KIB);
    let part = scan(&root.join("music"));
    assert!(old.apply(Patch::whole(part)));
    assert_eq!(tree(&old), tree(&scan(&root)));
    write(&root, "last", 8 * KIB);
    let whole = scan(&root);
    let wanted = tree(&whole);
    assert!(old.apply(Patch::whole(whole)));
    assert_eq!(tree(&old), wanted);
    let other = tempdir().unwrap();
    assert!(!old.apply(Patch::whole(scan(other.path()))));
}

#[test]
fn many_new_scans_do_not_fill_the_memory() {
    let (_folder, root) = sample();
    for index in 0..300 {
        fs::create_dir_all(root.join(format!("music/{index}"))).unwrap();
    }
    let mut old = scan(&root);
    let wanted = tree(&old);
    for _ in 0..20 {
        assert!(old.apply(Patch::whole(scan(&root.join("music")))));
    }
    assert_eq!(tree(&old), wanted);
    assert!(old.folders.len() < 2500, "{}", old.folders.len());
}

#[test]
fn rings_follow_the_sizes() {
    let (_folder, root) = sample();
    let scan = scan(&root);
    let slices = rings(&scan, 0, &[0.001; 3]);
    let whole = bytes(&scan, &root) as f32;
    let find = |name: &str| {
        let path = root.join(name);
        slices
            .iter()
            .find(|slice| match slice.what {
                What::Folder(id) => scan.path(id) == path,
                What::File { folder, at } => {
                    let file = &scan.folder(folder).files[at as usize];
                    scan.path(folder).join(&*file.name) == path
                }
                What::Rest { .. } => false,
            })
            .copied()
            .unwrap()
    };
    let films = find("films");
    assert_eq!((films.ring, films.start), (0, 0.0));
    assert!((films.sweep - films.bytes as f32 / whole).abs() < 1e-5);
    let (one, two) = (find("films/one"), find("films/two"));
    assert_eq!((one.ring, two.ring), (1, 1));
    assert_eq!(one.start, films.start);
    assert!((two.start - one.sweep).abs() < 1e-5);
    assert!((one.sweep + two.sweep - films.sweep).abs() < 1e-5);
    assert_eq!(one.branch, films.branch);
    assert!(find("music").start >= films.sweep - 1e-5);
    assert_eq!(find("music/old/song").ring, 2);
    let first: f32 = slices
        .iter()
        .filter(|slice| slice.ring == 0)
        .map(|slice| slice.sweep)
        .sum();
    assert!((first - 1.0).abs() < 1e-5);
    assert!(films.holds(0.1) && !films.holds(0.99));

    let films_only = rings(&scan, scan.find(&root.join("films")).unwrap(), &[0.001]);
    assert_eq!(films_only.len(), 2);
}

#[test]
fn slices_that_are_too_narrow_are_put_together() {
    let folder = tempdir().unwrap();
    let root = folder.path().join("top");
    write(&root, "large", 1024 * KIB);
    for index in 0..40 {
        write(&root, &format!("small-{index}"), 8 * KIB);
    }
    let scan = scan(&root);
    let slices = rings(&scan, 0, &[0.05]);
    assert_eq!(slices.len(), 2);
    let rest = slices[1];
    assert_eq!(
        rest.what,
        What::Rest {
            folder: 0,
            items: 40
        }
    );
    assert!((slices[0].sweep + rest.sweep - 1.0).abs() < 1e-5);
    assert_eq!(slices[0].bytes + rest.bytes, bytes(&scan, &root));
    fs::create_dir(root.join("none")).unwrap();
    let empty = super::tests::scan(&root.join("none"));
    assert!(rings(&empty, 0, &[0.01]).is_empty());
}
