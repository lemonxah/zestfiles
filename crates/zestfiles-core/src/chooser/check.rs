use crate::entry::display_name;
use crate::nav::normalise;
use crate::ops::names::{self, NAME_LIMIT, Numbered};
use crate::places::uri_to_path;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Open(Vec<PathBuf>),
    Save {
        folder: PathBuf,
        name: OsString,
    },
    SaveFiles {
        folder: PathBuf,
        names: Vec<OsString>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Ready(Vec<PathBuf>),
    Exists(PathBuf),
    Enter(PathBuf),
    Problem(String),
}

impl Ask {
    pub fn places(&self) -> impl Iterator<Item = &Path> {
        let (paths, folder) = match self {
            Self::Open(paths) => (paths.as_slice(), None),
            Self::Save { folder, .. } | Self::SaveFiles { folder, .. } => {
                (Default::default(), Some(folder))
            }
        };
        paths.iter().chain(folder).map(PathBuf::as_path)
    }
}

fn missing(path: &Path) -> Reply {
    Reply::Problem(format!("{} does not exist", path.display()))
}

fn blocked(folder: &Path) -> Option<Reply> {
    if !folder.is_dir() {
        return Some(if names::exists(folder) {
            Reply::Problem(format!("{} is not a folder", folder.display()))
        } else {
            missing(folder)
        });
    }
    (!crate::common::is_writable(folder))
        .then(|| Reply::Problem(format!("{} is read-only", folder.display())))
}

fn typed(folder: &Path, name: &OsStr, home: &Path) -> PathBuf {
    let bytes = name.as_bytes();
    let path = match name.to_str().and_then(uri_to_path) {
        Some(path) => path,
        None => match bytes.strip_prefix(b"~/") {
            Some(rest) => {
                let slashes = rest.iter().take_while(|byte| **byte == b'/').count();
                home.join(OsStr::from_bytes(&rest[slashes..]))
            }
            None => folder.join(name),
        },
    };
    normalise(&path)
}

fn save(folder: &Path, name: &OsStr, home: &Path) -> Reply {
    let mut target = folder.join(name);
    if name.as_bytes().contains(&b'/') {
        target = typed(folder, name, home);
        if target.is_dir() {
            return Reply::Enter(target);
        }
        if name.as_bytes().ends_with(b"/") {
            return missing(&target);
        }
    }
    let Some(last) = target
        .file_name()
        .filter(|_| !matches!(name.as_bytes(), b"." | b".."))
    else {
        return Reply::Problem("The names . and .. are reserved".into());
    };
    if last.len() > NAME_LIMIT {
        return Reply::Problem("The name is longer than 255 bytes".into());
    }
    if last.is_empty() {
        return Reply::Problem("The name is empty".into());
    }
    if target.is_dir() {
        return Reply::Problem(format!(
            "“{}” is a folder. Choose another name",
            display_name(&target)
        ));
    }
    if names::exists(&target) {
        return Reply::Exists(target);
    }
    target
        .parent()
        .and_then(blocked)
        .unwrap_or_else(|| Reply::Ready(vec![target.clone()]))
}

fn save_files(folder: &Path, wanted: &[OsString]) -> Reply {
    if let Some(problem) = blocked(folder) {
        return problem;
    }
    let mut used = HashSet::new();
    let mut found = Vec::with_capacity(wanted.len());
    for name in wanted {
        let free = |name: &OsStr, used: &HashSet<OsString>| {
            !used.contains(name) && !names::exists(&folder.join(name))
        };
        let mut name = names::fit(name, false, NAME_LIMIT);
        if !free(&name, &used) {
            let numbered = Numbered::new(&name, false, NAME_LIMIT);
            let mut number = numbered.next;
            name = loop {
                let name = numbered.name(number);
                if free(&name, &used) {
                    break name;
                }
                number += 1;
            };
        }
        found.push(folder.join(&name));
        used.insert(name);
    }
    Reply::Ready(found)
}

pub fn check(ask: &Ask, home: &Path) -> Reply {
    match ask {
        Ask::Open(paths) => match paths.iter().find(|path| fs::metadata(path).is_err()) {
            Some(path) if !names::exists(path) => missing(path),
            Some(path) => Reply::Problem(format!("{} cannot be read", path.display())),
            None => Reply::Ready(paths.clone()),
        },
        Ask::Save { folder, name } => save(folder, name, home),
        Ask::SaveFiles { folder, names } => save_files(folder, names),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::{TempDir, tempdir};

    fn place() -> (TempDir, PathBuf) {
        let folder = tempdir().unwrap();
        let path = fs::canonicalize(folder.path()).unwrap();
        fs::create_dir(path.join("sub")).unwrap();
        fs::write(path.join("a.txt"), "a").unwrap();
        (folder, path)
    }

    fn saved(folder: &Path, name: &str) -> Reply {
        check(
            &Ask::Save {
                folder: folder.into(),
                name: name.into(),
            },
            &folder.join("sub"),
        )
    }

    #[test]
    fn existing_files_can_be_opened() {
        let (_folder, path) = place();
        symlink("nowhere", path.join("broken")).unwrap();
        let open = |names: &[&str]| {
            check(
                &Ask::Open(names.iter().map(|name| path.join(name)).collect()),
                &path,
            )
        };
        assert_eq!(
            open(&["a.txt", "sub"]),
            Reply::Ready(vec![path.join("a.txt"), path.join("sub")])
        );
        assert_eq!(open(&["a.txt", "gone"]), missing(&path.join("gone")));
        assert!(matches!(open(&["broken"]), Reply::Problem(text) if text.contains("read")));
    }

    #[test]
    fn a_new_name_is_free_and_an_old_one_is_asked_about() {
        let (_folder, path) = place();
        assert_eq!(
            saved(&path, "b.txt"),
            Reply::Ready(vec![path.join("b.txt")])
        );
        assert_eq!(saved(&path, "a.txt"), Reply::Exists(path.join("a.txt")));
        symlink("nowhere", path.join("broken")).unwrap();
        assert_eq!(saved(&path, "broken"), Reply::Exists(path.join("broken")));
        assert!(matches!(saved(&path, "sub"), Reply::Problem(_)));
        for name in [".", "..", "", &"x".repeat(256)] {
            assert!(matches!(saved(&path, name), Reply::Problem(_)), "{name:?}");
        }
        assert!(!path.join("b.txt").exists());
    }

    #[test]
    fn typed_paths_lead_to_other_folders() {
        let (_folder, path) = place();
        let sub = path.join("sub");
        assert_eq!(saved(&path, "sub/b"), Reply::Ready(vec![sub.join("b")]));
        assert_eq!(saved(&sub, "../a.txt"), Reply::Exists(path.join("a.txt")));
        assert_eq!(saved(&path, "~/b"), Reply::Ready(vec![sub.join("b")]));
        assert_eq!(saved(&path, "~// b"), Reply::Ready(vec![sub.join(" b")]));
        let odd = OsStr::from_bytes(b"sub/\xff");
        assert_eq!(
            check(
                &Ask::Save {
                    folder: path.clone(),
                    name: odd.into(),
                },
                &path,
            ),
            Reply::Ready(vec![path.join(odd)])
        );
        assert_eq!(saved(&path, "sub/"), Reply::Enter(sub.clone()));
        assert_eq!(
            saved(&path, sub.to_str().unwrap()),
            Reply::Enter(sub.clone())
        );
        assert_eq!(saved(&path, "/"), Reply::Enter("/".into()));
        assert_eq!(saved(&path, "gone/b"), missing(&path.join("gone")));
        assert_eq!(saved(&path, "gone/"), missing(&path.join("gone")));
        assert!(
            matches!(saved(&path, "a.txt/b"), Reply::Problem(text) if text.ends_with("not a folder"))
        );
        assert_eq!(
            saved(&path, &crate::places::path_to_uri(&sub.join("c d"))),
            Reply::Ready(vec![sub.join("c d")])
        );
    }

    #[test]
    fn read_only_folders_are_refused() {
        let (_folder, path) = place();
        let sub = path.join("sub");
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o555)).unwrap();
        if crate::common::is_writable(&sub) {
            return;
        }
        let refused =
            |reply: Reply| matches!(reply, Reply::Problem(text) if text.ends_with("read-only"));
        assert!(refused(saved(&sub, "b")));
        assert!(refused(check(
            &Ask::SaveFiles {
                folder: sub.clone(),
                names: vec!["b".into()],
            },
            &path,
        )));
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn several_files_get_free_names_in_order() {
        let (_folder, path) = place();
        let odd = OsStr::from_bytes(b"\xff.txt");
        fs::write(path.join(odd), "").unwrap();
        let names = ["a.txt", "b.txt", "a.txt", "b.txt", "sub"];
        let mut names: Vec<OsString> = names.into_iter().map(OsString::from).collect();
        names.push(odd.into());
        let Reply::Ready(found) = check(
            &Ask::SaveFiles {
                folder: path.clone(),
                names,
            },
            &path,
        ) else {
            panic!("no names");
        };
        let mut expected: Vec<PathBuf> =
            ["a (2).txt", "b.txt", "a (3).txt", "b (2).txt", "sub (2)"]
                .iter()
                .map(|name| path.join(name))
                .collect();
        expected.push(path.join(OsStr::from_bytes(b"\xff (2).txt")));
        assert_eq!(found, expected);
    }
}
