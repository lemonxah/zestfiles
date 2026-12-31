mod subvolumes;

use crate::search::disks::{Mount, holder, table};
use crate::{Control, IoContext, Result};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, Metadata};
use std::io::ErrorKind;
use std::os::fd::AsFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use subvolumes::{Subvolume, Uuid};

const TOP: u64 = 256;
const KIND: &str = "btrfs";
const MAGIC: u64 = 0x9123_683E;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub path: PathBuf,
    pub snapshot: PathBuf,
    pub made: SystemTime,
    pub modified: SystemTime,
    pub size: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub versions: Vec<Version>,
    pub snapshots: usize,
    pub closed: usize,
    pub supported: bool,
}

struct Known {
    path: PathBuf,
    about: Subvolume,
}

pub fn are_possible(folder: &Path) -> bool {
    rustix::fs::statfs(folder).is_ok_and(|found| found.f_type as u64 & u64::from(u32::MAX) == MAGIC)
}

fn is_top(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|found| found.ino() == TOP && found.is_dir())
}

fn modified(metadata: &Metadata) -> SystemTime {
    metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH)
}

fn open(folder: &Path) -> std::io::Result<File> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(folder)
}

fn whole(
    path: PathBuf,
    own: &Mount,
    visible: &HashMap<PathBuf, Mount>,
) -> Option<(PathBuf, PathBuf)> {
    if is_top(&own.path) {
        return Some((path, own.path.clone()));
    }
    let inside = path.strip_prefix(&own.path).ok()?;
    let node = |path: &Path| fs::symlink_metadata(path).map(|found| (found.dev(), found.ino()));
    let same = node(&path).ok()?;
    visible
        .values()
        .filter(|mount| mount.kind == KIND && mount.source == own.source && is_top(&mount.path))
        .find_map(|mount| {
            let mut other = mount.path.join(own.root.strip_prefix(&mount.root).ok()?);
            if !inside.as_os_str().is_empty() {
                other.push(inside);
            }
            (node(&other).ok()? == same).then(|| (other, mount.path.clone()))
        })
}

fn top_of(path: &Path, mount: &Path) -> Option<PathBuf> {
    let device = |path: &Path| fs::symlink_metadata(path).map(|found| found.dev());
    let own = device(path).ok()?;
    let top = path
        .ancestors()
        .take_while(|folder| folder.starts_with(mount) && device(folder).is_ok_and(|it| it == own))
        .last()?;
    is_top(top).then(|| top.to_path_buf())
}

fn every(starts: Vec<PathBuf>, control: &Control) -> Result<(Vec<Known>, usize)> {
    let mut known: Vec<Known> = Vec::new();
    let mut seen = HashSet::new();
    let mut closed = 0;
    let mut waiting: Vec<(PathBuf, Option<u64>)> =
        starts.into_iter().map(|path| (path, None)).collect();
    while let Some((path, id)) = waiting.pop() {
        control.check()?;
        let folder = match open(&path) {
            Ok(folder) => folder,
            Err(error) => {
                closed += usize::from(error.kind() == ErrorKind::PermissionDenied);
                continue;
            }
        };
        let Ok(about) = subvolumes::about(folder.as_fd()) else {
            continue;
        };
        if id.is_some_and(|id| id != about.id) || !seen.insert(about.id) {
            continue;
        }
        if let Ok(inside) = subvolumes::inside(&folder) {
            closed += inside.closed;
            let places = inside.places.into_iter();
            waiting.extend(places.map(|(id, inside)| (path.join(inside), Some(id))));
        }
        known.push(Known { path, about });
    }
    Ok((known, closed))
}

fn relatives(own: &Subvolume, others: &[Subvolume]) -> Vec<usize> {
    let none = Uuid::default();
    let mut family: HashSet<Uuid> = [own.uuid, own.parent].into();
    family.remove(&none);
    let mut found = Vec::new();
    loop {
        let before = found.len();
        for (at, other) in others.iter().enumerate() {
            let related = family.contains(&other.uuid) || family.contains(&other.parent);
            if other.id != own.id && related && !found.contains(&at) {
                family.extend(
                    [other.uuid, other.parent]
                        .iter()
                        .filter(|uuid| **uuid != none),
                );
                found.push(at);
            }
        }
        if found.len() == before {
            return found;
        }
    }
}

fn distinct(mut versions: Vec<Version>, now: Option<(u64, SystemTime)>) -> Vec<Version> {
    versions.sort_by(|one, other| {
        let by_time = other.made.cmp(&one.made);
        by_time.then_with(|| one.path.cmp(&other.path))
    });
    let Some(mut last) = now else {
        return versions;
    };
    versions.retain(|version| {
        let this = (version.size, version.modified);
        std::mem::replace(&mut last, this) != this
    });
    versions
}

pub fn find(path: &Path, control: &Control) -> Result<Found> {
    let metadata = fs::symlink_metadata(path).at(path)?;
    let mountinfo = fs::read("/proc/self/mountinfo").unwrap_or_default();
    let visible: HashMap<PathBuf, Mount> = table(&mountinfo)
        .into_iter()
        .map(|mount| (mount.path.clone(), mount))
        .collect();
    let real = match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => fs::canonicalize(parent).at(parent)?.join(name),
        _ => path.to_path_buf(),
    };
    let Some(own) = holder(&visible, &real).filter(|own| own.kind == KIND) else {
        return Ok(Found::default());
    };
    let mut result = Found {
        supported: true,
        ..Found::default()
    };
    let Some((real, mount)) = whole(real, own, &visible) else {
        return Ok(result);
    };
    let Some(top) = top_of(&real, &mount) else {
        return Ok(result);
    };
    let about = subvolumes::about(open(&top).at(&top)?.as_fd()).at(&top)?;
    let inside = real.strip_prefix(&top).unwrap_or(Path::new(""));
    let starts = visible
        .values()
        .filter(|mount| mount.kind == KIND && mount.source == own.source && is_top(&mount.path))
        .map(|mount| mount.path.clone())
        .collect();
    let (known, closed) = every(starts, control)?;
    result.closed = closed;
    let others: Vec<Subvolume> = known.iter().map(|known| known.about).collect();
    let mut versions = Vec::new();
    for at in relatives(&about, &others) {
        control.check()?;
        result.snapshots += 1;
        let snapshot = &known[at].path;
        let path = if inside.as_os_str().is_empty() {
            snapshot.clone()
        } else {
            snapshot.join(inside)
        };
        match fs::symlink_metadata(&path) {
            Ok(old) if old.file_type() == metadata.file_type() => versions.push(Version {
                path,
                snapshot: snapshot.clone(),
                made: others[at].made,
                modified: modified(&old),
                size: old.len(),
            }),
            Err(error) if error.kind() == ErrorKind::PermissionDenied => result.closed += 1,
            _ => {}
        }
    }
    let now = (!metadata.is_dir()).then(|| (metadata.len(), modified(&metadata)));
    result.versions = distinct(versions, now);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::time::Duration;

    fn subvolume(id: u64, parent: u64) -> Subvolume {
        let uuid = |id: u64| {
            let mut uuid = Uuid::default();
            uuid[..8].copy_from_slice(&id.to_le_bytes());
            uuid
        };
        Subvolume {
            id,
            uuid: uuid(id),
            parent: uuid(parent),
            made: SystemTime::UNIX_EPOCH,
        }
    }

    fn version(name: &str, made: u64, modified: u64, size: u64) -> Version {
        let at = |seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        Version {
            path: name.into(),
            snapshot: PathBuf::new(),
            made: at(made),
            modified: at(modified),
            size,
        }
    }

    #[test]
    fn snapshots_of_the_same_subvolume_belong_together() {
        let own = subvolume(1, 0);
        let others = [
            subvolume(1, 0),
            subvolume(2, 1),
            subvolume(3, 0),
            subvolume(4, 3),
            subvolume(5, 1),
        ];
        assert_eq!(relatives(&own, &others), [1, 4]);
    }

    #[test]
    fn a_subvolume_that_was_rolled_back_keeps_its_older_snapshots() {
        let own = subvolume(9, 5);
        let others = [
            subvolume(2, 1),
            subvolume(5, 1),
            subvolume(7, 6),
            subvolume(9, 5),
        ];
        let mut found = relatives(&own, &others);
        found.sort_unstable();
        assert_eq!(found, [0, 1]);
    }

    #[test]
    fn a_file_that_did_not_change_is_listed_once() {
        let at = |seconds| SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        let versions = vec![
            version("a", 10, 5, 1),
            version("b", 20, 5, 1),
            version("c", 30, 25, 2),
            version("d", 40, 25, 2),
            version("e", 50, 45, 3),
        ];
        let names = |found: Vec<Version>| -> Vec<String> {
            let names = found
                .iter()
                .map(|version| version.path.display().to_string());
            names.collect()
        };
        let now = Some((3, at(45)));
        assert_eq!(names(distinct(versions.clone(), now)), ["d", "b"]);
        assert_eq!(names(distinct(versions, None)), ["e", "d", "c", "b", "a"]);
    }

    #[test]
    fn other_file_systems_have_no_versions() {
        let control = Control::default();
        assert_eq!(
            find(Path::new("/proc/version"), &control).unwrap(),
            Found::default()
        );
        assert!(find(Path::new("/proc/none"), &control).is_err());
    }

    struct Pool(PathBuf);

    impl Drop for Pool {
        fn drop(&mut self) {
            for name in ["second", "snapshots/first", "own"] {
                let folder = self.0.join(name);
                if let Ok(items) = fs::read_dir(&folder) {
                    for item in items.flatten() {
                        let path = item.path();
                        let _ = fs::remove_file(&path).or_else(|_| fs::remove_dir_all(&path));
                    }
                }
                let _ = fs::remove_dir(folder);
            }
            let _ = fs::remove_dir(self.0.join("snapshots"));
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    #[ignore = "makes subvolumes in the btrfs folder in BTRFS"]
    fn versions_are_found_in_real_snapshots() {
        let Some(folder) = std::env::var_os("BTRFS").map(PathBuf::from) else {
            return;
        };
        let pool = Pool(folder.join(format!("zestfiles-versions-{}", std::process::id())));
        let at = |path: &str| pool.0.join(path);
        fs::create_dir(&pool.0).unwrap();
        let btrfs = |arguments: &[&Path]| {
            let mut command = Command::new("btrfs");
            let done = command.arg("subvolume").args(arguments).output().unwrap();
            assert!(done.status.success(), "{done:?}");
        };
        btrfs(&[Path::new("create"), &at("own")]);
        fs::create_dir(at("own/deep")).unwrap();
        fs::write(at("own/deep/letter"), "one").unwrap();
        fs::create_dir(at("snapshots")).unwrap();
        btrfs(&[Path::new("snapshot"), &at("own"), &at("snapshots/first")]);
        std::thread::sleep(Duration::from_millis(1100));
        fs::write(at("own/deep/letter"), "second").unwrap();
        btrfs(&[Path::new("snapshot"), &at("own"), &at("second")]);
        fs::write(at("own/deep/letter"), "the third").unwrap();
        let control = Control::default();
        let found = find(&at("own/deep/letter"), &control).unwrap();
        assert!(found.supported);
        let texts: Vec<String> = found
            .versions
            .iter()
            .map(|version| fs::read_to_string(&version.path).unwrap())
            .collect();
        assert_eq!(texts, ["second", "one"]);
        assert_eq!(found.snapshots, 2);
        let folders = find(&at("own/deep"), &control).unwrap();
        assert_eq!(folders.versions.len(), 2);
        let whole = find(&at("own"), &control).unwrap();
        assert_eq!(whole.versions[1].path, at("snapshots/first"));
        let none = find(&at("snapshots"), &control).unwrap();
        assert!(
            none.versions
                .iter()
                .all(|version| !version.path.starts_with(&pool.0))
        );
        control.cancel();
        assert!(find(&at("own/deep"), &control).is_err());
    }
}
