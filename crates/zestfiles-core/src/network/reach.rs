use super::{Mount, mount_table, mountinfo, plain_path, remote_mount};
use crate::devices::{self, Usage};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, TryRecvError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

pub const PATIENCE: Duration = Duration::from_secs(1);
const LINKS: usize = 40;

#[derive(Debug)]
pub struct Reach {
    table: Vec<Mount>,
    any: bool,
}

impl Reach {
    pub fn now() -> Self {
        Self::of(&mountinfo())
    }

    pub(crate) fn of(mountinfo: &[u8]) -> Self {
        let table = mount_table(mountinfo);
        let any = table.iter().any(|mount| {
            matches!(mount.kind.as_str(), "autofs" | "fuse.gvfsd-fuse")
                || remote_mount(&table, &mount.path).is_some()
        });
        Self { table, any }
    }

    pub fn is_everything_near(&self) -> bool {
        !self.any
    }

    pub fn is_far(&self, path: &Path) -> bool {
        self.root(path).is_some()
    }

    pub fn root(&self, path: &Path) -> Option<PathBuf> {
        if !self.any {
            return None;
        }
        follow(plain_path(path), &|path| self.place(path), &|path| {
            fs::read_link(path).ok()
        })
    }

    pub(crate) fn place(&self, path: &Path) -> Option<PathBuf> {
        let mount = remote_mount(&self.table, path)?;
        if mount.kind != "fuse.gvfsd-fuse" {
            return Some(mount.path.clone());
        }
        let server = path.strip_prefix(&mount.path).ok()?.components().next()?;
        Some(mount.path.join(server))
    }
}

type Find<'a> = &'a dyn Fn(&Path) -> Option<PathBuf>;

fn follow(mut path: PathBuf, far: Find<'_>, link: Find<'_>) -> Option<PathBuf> {
    for _ in 0..LINKS {
        if let Some(root) = far(&path) {
            return Some(root);
        }
        let mut prefixes: Vec<&Path> = path.ancestors().collect();
        prefixes.reverse();
        let mut next = None;
        for prefix in prefixes {
            if let Some(root) = far(prefix) {
                return Some(root);
            }
            if let Some(target) = link(prefix) {
                let rest = path.strip_prefix(prefix).ok()?;
                let parent = prefix.parent().unwrap_or(Path::new("/"));
                next = Some(plain_path(&parent.join(target).join(rest)));
                break;
            }
        }
        path = next?;
    }
    None
}

fn silent() -> MutexGuard<'static, BTreeMap<PathBuf, usize>> {
    static SILENT: Mutex<BTreeMap<PathBuf, usize>> = Mutex::new(BTreeMap::new());
    SILENT.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Asked {
    place: PathBuf,
    given_up: Arc<AtomicBool>,
}

impl Drop for Asked {
    fn drop(&mut self) {
        let mut silent = silent();
        if self.given_up.load(Ordering::Relaxed)
            && let Some(count) = silent.get_mut(&self.place)
        {
            *count -= 1;
            if *count == 0 {
                silent.remove(&self.place);
            }
        }
    }
}

pub fn within<T: Send + 'static>(
    root: &Path,
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    if silent().contains_key(root) {
        return None;
    }
    let (sender, receiver) = sync_channel(1);
    let late = Arc::new(AtomicBool::new(false));
    let asked = Asked {
        place: root.to_path_buf(),
        given_up: late.clone(),
    };
    thread::Builder::new()
        .name("zestfiles-ask".into())
        .spawn(move || {
            let (_asked, sender) = (asked, sender);
            let _ = sender.send(work());
        })
        .ok()?;
    match receiver.recv_timeout(limit) {
        Ok(answer) => return Some(answer),
        Err(RecvTimeoutError::Disconnected) => return None,
        Err(RecvTimeoutError::Timeout) => {}
    }
    let mut silent = silent();
    match receiver.try_recv() {
        Ok(answer) => Some(answer),
        Err(TryRecvError::Disconnected) => None,
        Err(TryRecvError::Empty) => {
            late.store(true, Ordering::Relaxed);
            *silent.entry(root.to_path_buf()).or_default() += 1;
            None
        }
    }
}

pub fn usage(path: &Path) -> Option<Usage> {
    match Reach::now().root(path) {
        None => devices::usage(path).ok(),
        Some(root) => {
            let path = path.to_path_buf();
            within(&root, PATIENCE, move || devices::usage(&path).ok()).flatten()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::sync::mpsc::channel;
    use std::time::Instant;
    use tempfile::tempdir;

    const MOUNTS: &str = r"1 0 8:1 / / rw - ext4 /dev/sda1 rw
2 1 0:1 / /mnt/nas rw - nfs nas:/ rw
3 1 0:2 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw
4 1 0:3 / /mnt/disk rw - autofs systemd-1 rw
5 1 0:3 / /mnt/awake rw - autofs systemd-1 rw
6 5 8:2 / /mnt/awake rw - ext4 /dev/sdb1 rw
";

    fn root(path: &Path) -> Option<PathBuf> {
        Reach::of(MOUNTS.as_bytes()).root(path)
    }

    #[test]
    fn servers_and_sleeping_automounts_are_far() {
        for (path, expected) in [
            ("/mnt/nas/films/new", Some("/mnt/nas")),
            ("/mnt/nas", Some("/mnt/nas")),
            ("/mnt/disk/x", Some("/mnt/disk")),
            (
                "/run/user/1000/gvfs/sftp:host=box/srv",
                Some("/run/user/1000/gvfs/sftp:host=box"),
            ),
            ("/run/user/1000/gvfs", None),
            ("/mnt/awake/x", None),
            ("/mnt", None),
            ("/", None),
        ] {
            assert_eq!(
                root(Path::new(path)).as_deref(),
                expected.map(Path::new),
                "{path}"
            );
        }
        let local = Reach::of(b"1 0 8:1 / / rw - ext4 /dev/sda1 rw\n");
        assert!(local.is_everything_near() && !local.is_far(Path::new("/mnt/nas")));
        assert!(!Reach::of(MOUNTS.as_bytes()).is_everything_near());
    }

    #[test]
    fn a_local_mount_is_far_only_when_its_path_crosses_a_server() {
        let nested = Reach::of(b"1 0 0:1 / /mnt/nas rw - nfs nas:/ rw\n2 1 8:1 / /mnt/nas/usb rw - ext4 /dev/sdb1 rw\n");
        assert!(nested.is_far(Path::new("/mnt/nas/x")));
        assert!(nested.is_far(Path::new("/mnt/nas/usb/x")));
        let stacked = Reach::of(
            b"1 0 0:1 / /mnt/a rw - nfs nas:/ rw\n2 1 8:1 / /mnt/a rw - ext4 /dev/sdb1 rw\n",
        );
        assert!(!stacked.is_far(Path::new("/mnt/a/x")));
    }

    #[test]
    fn links_to_a_server_are_far_without_being_followed_there() {
        let folder = tempdir().unwrap();
        let home = fs::canonicalize(folder.path()).unwrap();
        fs::create_dir_all(home.join("deep/er")).unwrap();
        symlink("/mnt/nas/films", home.join("films")).unwrap();
        symlink("films", home.join("again")).unwrap();
        symlink("../../films", home.join("deep/er/up")).unwrap();
        symlink("deep", home.join("near")).unwrap();
        symlink("loop", home.join("loop")).unwrap();
        for far in ["films", "films/new", "again", "deep/er/up/x", "near/er/up"] {
            assert_eq!(
                root(&home.join(far)).as_deref(),
                Some(Path::new("/mnt/nas")),
                "{far}"
            );
        }
        for near in ["", "deep", "near/er", "missing/x", "loop"] {
            assert_eq!(root(&home.join(near)), None, "{near}");
        }
        let visited = Mutex::new(Vec::new());
        let link = |path: &Path| {
            visited.lock().unwrap().push(path.to_path_buf());
            (path == Path::new("/home")).then(|| "/mnt/nas".into())
        };
        let far = |path: &Path| path.starts_with("/mnt/nas").then(|| "/mnt/nas".into());
        assert!(follow("/home/me".into(), &far, &link).is_some());
        assert_eq!(
            *visited.lock().unwrap(),
            [Path::new("/"), Path::new("/home")]
        );
    }

    #[test]
    fn a_silent_place_is_waited_for_once() {
        let place = Path::new("/silent place");
        let limit = Duration::from_millis(30);
        assert_eq!(within(place, PATIENCE, || 1), Some(1));
        let (release, wait) = channel::<()>();
        let (done, finished) = channel::<()>();
        assert_eq!(
            within(place, limit, move || {
                let _ = wait.recv();
                let _ = done.send(());
            }),
            None
        );
        let started = Instant::now();
        assert_eq!(within(place, PATIENCE, || 2), None);
        assert!(started.elapsed() < PATIENCE);
        assert_eq!(within(Path::new("/other place"), PATIENCE, || 3), Some(3));
        release.send(()).unwrap();
        finished.recv().unwrap();
        while silent().contains_key(place) {
            thread::yield_now();
        }
        assert_eq!(within(place, PATIENCE, || 4), Some(4));
    }

    #[test]
    fn a_question_that_fails_does_not_make_a_place_silent() {
        let place = Path::new("/failing place");
        let started = Instant::now();
        assert_eq!(
            within(place, PATIENCE * 60, || panic!("expected")),
            None::<()>
        );
        assert!(started.elapsed() < PATIENCE * 60);
        assert_eq!(within(place, PATIENCE, || 1), Some(1));
        let (release, wait) = channel::<()>();
        let late = within(place, Duration::from_millis(30), move || {
            let _ = wait.recv();
            panic!("expected");
        });
        assert_eq!(late, None::<()>);
        release.send(()).unwrap();
        while silent().contains_key(place) {
            thread::yield_now();
        }
    }
}
