use crate::properties::is_virtual;
use crate::{Control, Error, IoContext, Result, network};
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub fn is_allowed(folder: &Path) -> bool {
    let Some(name) = folder.file_name().filter(|_| !network::is_remote(folder)) else {
        return false;
    };
    let real = folder
        .parent()
        .and_then(|parent| fs::canonicalize(parent).ok())
        .map(|parent| parent.join(name));
    real.is_some_and(|real| !is_virtual(&real) && network::is_local_disk(&real))
}

pub fn folder(path: &Path, control: &Control) -> Result<u64> {
    let top = fs::symlink_metadata(path).at(path)?;
    if !top.is_dir() {
        return Err(Error::Invalid(format!("{} is a link", path.display())));
    }
    let mut linked: HashSet<u64> = HashSet::new();
    let mut waiting: Vec<PathBuf> = vec![path.to_path_buf()];
    let mut bytes: u64 = 0;
    while let Some(folder) = waiting.pop() {
        control.check()?;
        let items = match fs::read_dir(&folder) {
            Ok(items) => items,
            Err(source) if folder == path => return Err(source).at(path),
            Err(_) => continue,
        };
        for item in items.flatten() {
            control.check()?;
            let Ok(metadata) = item.metadata() else {
                continue;
            };
            if metadata.dev() != top.dev() {
                continue;
            }
            if metadata.is_dir() {
                waiting.push(item.path());
            } else if metadata.nlink() < 2 || linked.insert(metadata.ino()) {
                bytes = bytes.saturating_add(metadata.len());
            }
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::symlink;
    use tempfile::tempdir;

    #[test]
    fn everything_inside_is_added_once() {
        let folder = tempdir().unwrap();
        let top = folder.path().join("-top one");
        let odd = top.join(OsStr::from_bytes(b"od\xffd\nname"));
        fs::create_dir_all(&odd).unwrap();
        fs::write(top.join("a"), [0; 1000]).unwrap();
        fs::write(odd.join("b"), [0; 24]).unwrap();
        fs::hard_link(top.join("a"), odd.join("again")).unwrap();
        assert_eq!(super::folder(&top, &Control::new()).unwrap(), 1024);
    }

    #[test]
    fn other_file_systems_inside_are_not_counted() {
        let Ok(other) = tempfile::tempdir_in("/dev/shm") else {
            return;
        };
        let dev = |path: &Path| fs::metadata(path).unwrap().dev();
        if dev(other.path()) == dev(Path::new("/dev")) {
            return;
        }
        let large = fs::File::create(other.path().join("large")).unwrap();
        large.set_len(1 << 40).unwrap();
        let size = super::folder(Path::new("/dev"), &Control::new()).unwrap();
        assert!(size < 1 << 40, "{size}");
        assert!(super::folder(other.path(), &Control::new()).unwrap() >= 1 << 40);
    }

    #[test]
    fn links_are_not_followed() {
        let folder = tempdir().unwrap();
        let (top, other) = (folder.path().join("top"), folder.path().join("other"));
        fs::create_dir_all(&top).unwrap();
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("large"), [0; 5000]).unwrap();
        symlink(&other, top.join("link")).unwrap();
        symlink(&top, top.join("loop")).unwrap();
        let size = super::folder(&top, &Control::new()).unwrap();
        assert!(size < 5000, "{size}");
        assert!(super::folder(&top.join("link"), &Control::new()).is_err());
    }

    #[test]
    fn a_cancelled_or_missing_folder_has_no_size() {
        let folder = tempdir().unwrap();
        let control = Control::new();
        assert!(super::folder(&folder.path().join("gone"), &control).is_err());
        control.cancel();
        assert!(matches!(
            super::folder(folder.path(), &control),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn system_folders_are_left_alone() {
        let folder = tempdir().unwrap();
        assert!(is_allowed(folder.path()));
        symlink("/proc", folder.path().join("processes")).unwrap();
        assert!(!is_allowed(Path::new("/proc")));
        assert!(!is_allowed(Path::new("/sys/kernel")));
        assert!(!is_allowed(&folder.path().join("processes/self")));
        assert!(!is_allowed(Path::new("/")));
    }
}
