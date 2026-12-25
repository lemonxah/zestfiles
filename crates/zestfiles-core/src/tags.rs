use crate::network::Reach;
use crate::properties::is_virtual;
use crate::{Control, Entry, Error, IoContext, Result, entry};
use std::fs;
use std::io;
use std::path::Path;

pub const COLOURS: [&str; 7] = ["red", "orange", "yellow", "green", "blue", "purple", "grey"];

const ATTRIBUTE: &str = "user.xdg.tags";

fn split(value: &[u8]) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in String::from_utf8_lossy(value).split(',') {
        let tag = tag.trim();
        if !tag.is_empty() && !tags.iter().any(|known| known == tag) {
            tags.push(tag.to_string());
        }
    }
    tags
}

fn is_unsupported(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::Unsupported
        || matches!(
            error.raw_os_error(),
            Some(libc::ENOTSUP | libc::ENOSYS | libc::ENOTTY)
        )
}

fn load(path: &Path) -> Result<Vec<String>> {
    match xattr::get_deref(path, ATTRIBUTE) {
        Ok(value) => Ok(split(&value.unwrap_or_default())),
        Err(error) if is_unsupported(&error) => Ok(Vec::new()),
        Err(error) => Err(error).at(path),
    }
}

fn failure(path: &Path, error: io::Error) -> Error {
    if is_unsupported(&error) {
        return Error::Invalid(format!(
            "{}: this file system does not support tags",
            path.display()
        ));
    }
    match error.raw_os_error() {
        Some(libc::ENOSPC | libc::E2BIG | libc::ERANGE) => {
            Error::Invalid(format!("{}: there is no room for the tags", path.display()))
        }
        _ => Error::Io {
            path: path.to_path_buf(),
            source: error,
        },
    }
}

fn checked(tag: &str) -> Result<&str> {
    let tag = tag.trim();
    if tag.is_empty() {
        return Err(Error::Invalid("A tag needs a name".into()));
    }
    if tag.contains([',', '\0']) {
        return Err(Error::Invalid("A tag cannot contain a comma".into()));
    }
    Ok(tag)
}

pub fn read(path: &Path) -> Vec<String> {
    load(path).unwrap_or_default()
}

pub fn write(path: &Path, tags: &[String]) -> Result<()> {
    let mut names: Vec<&str> = Vec::with_capacity(tags.len());
    for tag in tags {
        let tag = checked(tag)?;
        if !names.contains(&tag) {
            names.push(tag);
        }
    }
    if !names.is_empty() {
        return xattr::set_deref(path, ATTRIBUTE, names.join(",").as_bytes())
            .map_err(|error| failure(path, error));
    }
    match xattr::get_deref(path, ATTRIBUTE) {
        Ok(None) => Ok(()),
        Err(error) if is_unsupported(&error) => Ok(()),
        Ok(Some(_)) => xattr::remove_deref(path, ATTRIBUTE).map_err(|error| failure(path, error)),
        Err(error) => Err(failure(path, error)),
    }
}

pub fn toggle(paths: &[&Path], tag: &str) -> Result<bool> {
    let tag = checked(tag)?;
    let mut known = Vec::with_capacity(paths.len());
    for path in paths {
        known.push((*path, load(path)?));
    }
    let has = |tags: &[String]| tags.iter().any(|known| known == tag);
    let add = known.iter().any(|(_, tags)| !has(tags));
    let mut problem = None;
    for (path, mut tags) in known {
        if has(&tags) == add {
            continue;
        }
        if add {
            tags.push(tag.to_string());
        } else {
            tags.retain(|known| known != tag);
        }
        if let Err(error) = write(path, &tags) {
            problem.get_or_insert(error);
        }
    }
    match problem {
        Some(error) => Err(error),
        None => Ok(add),
    }
}

pub fn find(root: &Path, tag: &str, control: &Control) -> Result<Vec<Entry>> {
    let tag = tag.trim();
    let reach = Reach::now();
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        control.check()?;
        let Ok(items) = fs::read_dir(&folder) else {
            continue;
        };
        for item in items.flatten() {
            control.check()?;
            let Ok(kind) = item.file_type() else {
                continue;
            };
            let path = item.path();
            if !(kind.is_dir() || kind.is_file())
                || is_virtual(&path)
                || kind.is_dir() && reach.place(&path).is_some()
            {
                continue;
            }
            if read(&path).iter().any(|known| known == tag)
                && let Ok(entry) = entry::read(&path)
            {
                found.push(entry);
            }
            if kind.is_dir() {
                folders.push(path);
            }
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;
    use tempfile::{TempDir, tempdir};

    fn supported() -> Option<TempDir> {
        let folder = tempdir().unwrap();
        match xattr::set(folder.path(), "user.zestfiles", b"1") {
            Ok(()) => Some(folder),
            Err(_) => None,
        }
    }

    fn file(folder: &TempDir, name: &str) -> PathBuf {
        let path = folder.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "content").unwrap();
        path
    }

    fn list(tags: &[&str]) -> Vec<String> {
        tags.iter().map(|tag| tag.to_string()).collect()
    }

    #[test]
    fn values_are_split_at_commas() {
        assert_eq!(split(b"red,to do,x"), ["red", "to do", "x"]);
        assert_eq!(split(b" red , ,blue,,red"), ["red", "blue"]);
        assert_eq!(split("größe,日本".as_bytes()), ["größe", "日本"]);
        assert!(split(b"").is_empty());
        assert_eq!(split(b"\xff"), ["\u{fffd}"]);
    }

    #[test]
    fn tags_are_stored_like_other_programs_store_them() {
        let Some(folder) = supported() else { return };
        let path = file(&folder, "a");
        assert!(read(&path).is_empty());
        write(&path, &list(&["red", " to do ", "red"])).unwrap();
        assert_eq!(
            xattr::get(&path, "user.xdg.tags").unwrap().as_deref(),
            Some(&b"red,to do"[..])
        );
        assert_eq!(read(&path), ["red", "to do"]);
        assert_eq!(fs::read(&path).unwrap(), b"content");
        write(&path, &[]).unwrap();
        assert_eq!(xattr::get(&path, "user.xdg.tags").unwrap(), None);
        write(&path, &[]).unwrap();
    }

    #[test]
    fn folders_and_links_can_be_tagged() {
        let Some(folder) = supported() else { return };
        write(folder.path(), &list(&["blue"])).unwrap();
        assert_eq!(read(folder.path()), ["blue"]);
        let path = file(&folder, "a");
        let link = folder.path().join("link");
        symlink("a", &link).unwrap();
        write(&link, &list(&["green"])).unwrap();
        assert_eq!(read(&path), ["green"]);
        let odd = folder.path().join(OsStr::from_bytes(b"-\xff\n"));
        fs::write(&odd, "").unwrap();
        write(&odd, &list(&["x"])).unwrap();
        assert_eq!(read(&odd), ["x"]);
    }

    #[test]
    fn bad_names_are_refused() {
        let Some(folder) = supported() else { return };
        let path = file(&folder, "a");
        write(&path, &list(&["keep"])).unwrap();
        for tag in ["", "  ", "a,b", "a\0b"] {
            assert!(matches!(
                write(&path, &list(&["x", tag])),
                Err(Error::Invalid(_))
            ));
            assert!(matches!(toggle(&[&path], tag), Err(Error::Invalid(_))));
        }
        assert_eq!(read(&path), ["keep"]);
    }

    #[test]
    fn toggling_adds_to_all_before_it_removes() {
        let Some(folder) = supported() else { return };
        let a = file(&folder, "a");
        let b = file(&folder, "b");
        write(&a, &list(&["red", "x"])).unwrap();
        write(&b, &list(&["y"])).unwrap();
        let paths = [a.as_path(), b.as_path()];
        assert!(toggle(&paths, "red").unwrap());
        assert_eq!(read(&a), ["red", "x"]);
        assert_eq!(read(&b), ["y", "red"]);
        assert!(!toggle(&paths, " red ").unwrap());
        assert_eq!(read(&a), ["x"]);
        assert_eq!(read(&b), ["y"]);
        assert!(!toggle(&[], "red").unwrap());
    }

    #[test]
    fn toggling_changes_nothing_when_a_file_is_missing() {
        let Some(folder) = supported() else { return };
        let a = file(&folder, "a");
        let missing = folder.path().join("missing");
        let error = toggle(&[&a, &missing], "red").unwrap_err();
        assert!(matches!(error, Error::Io { path, .. } if path == missing));
        assert!(read(&a).is_empty());
        assert!(read(&missing).is_empty());
        assert!(write(&missing, &list(&["x"])).is_err());
        assert!(write(&missing, &[]).is_err());
    }

    #[test]
    fn unsupported_and_full_places_are_explained() {
        let path = Path::new("/mnt/usb/a");
        let message = |code| failure(path, io::Error::from_raw_os_error(code)).to_string();
        assert_eq!(
            message(libc::EOPNOTSUPP),
            "/mnt/usb/a: this file system does not support tags"
        );
        assert_eq!(
            message(libc::ENOSPC),
            "/mnt/usb/a: there is no room for the tags"
        );
        assert_eq!(message(libc::EACCES), "/mnt/usb/a: permission denied");
    }

    #[test]
    fn files_that_cannot_hold_tags_give_an_error() {
        let path = Path::new("/proc/self/status");
        assert!(read(path).is_empty());
        assert!(toggle(&[path], "red").is_err());
    }

    #[test]
    fn tagged_files_are_found_at_any_depth() {
        let Some(folder) = supported() else { return };
        let deep = file(&folder, "x/y/deep");
        let near = file(&folder, "near");
        let other = file(&folder, "other");
        write(&deep, &list(&["blue", "red"])).unwrap();
        write(&near, &list(&["red"])).unwrap();
        write(&other, &list(&["reddish", "Red"])).unwrap();
        write(&folder.path().join("x"), &list(&["red"])).unwrap();
        symlink("near", folder.path().join("link")).unwrap();
        symlink("..", folder.path().join("x/loop")).unwrap();
        let control = Control::default();
        let paths = |tag: &str| -> Vec<PathBuf> {
            find(folder.path(), tag, &control)
                .unwrap()
                .into_iter()
                .map(|entry| entry.path)
                .collect()
        };
        assert_eq!(paths("red"), [near, folder.path().join("x"), deep.clone()]);
        assert_eq!(paths("blue"), [deep]);
        assert!(paths("absent").is_empty());
        assert!(paths("").is_empty());
        assert!(
            find(Path::new("/no/such"), "red", &control)
                .unwrap()
                .is_empty()
        );
        control.cancel();
        assert!(matches!(
            find(folder.path(), "red", &control),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn unreadable_folders_are_skipped_while_searching() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        let Some(folder) = supported() else { return };
        let path = file(&folder, "open/a");
        write(&path, &list(&["red"])).unwrap();
        let locked = folder.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let found = find(folder.path(), "red", &Control::default());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(found.unwrap().len(), 1);
    }

    #[test]
    fn colours_are_valid_tags() {
        for colour in COLOURS {
            assert_eq!(checked(colour).unwrap(), colour);
        }
    }
}
