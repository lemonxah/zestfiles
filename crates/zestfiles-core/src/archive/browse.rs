use super::{Item, Listing, inspect, names};
use crate::entry::display_name;
use crate::properties::Totals;
use crate::{Control, Entry, Error, IoContext, Kind, Result, mime};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Stamp {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
}

impl Stamp {
    pub(super) fn of(file: &Path) -> Result<Self> {
        let metadata = fs::metadata(file).at(file)?;
        Ok(Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalog {
    items: Vec<Item>,
    encrypted: bool,
    owner: (u32, u32),
    mode: u32,
}

struct Node {
    is_dir: bool,
    size: u64,
    modified: Option<SystemTime>,
}

fn clean(path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in Path::new(path).components() {
        match part {
            Component::Normal(name) => parts.push(name.to_str()?),
            Component::ParentDir => return None,
            Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn below<'a>(path: &'a str, inside: &str) -> Option<&'a str> {
    if inside.is_empty() {
        return Some(path);
    }
    let rest = path.strip_prefix(inside)?;
    if rest.is_empty() {
        return Some(rest);
    }
    rest.strip_prefix('/')
}

fn text(inside: &Path) -> String {
    clean(&inside.to_string_lossy()).unwrap_or_default()
}

impl Catalog {
    pub fn read(file: &Path, password: Option<&str>, control: &Control) -> Result<Self> {
        let metadata = fs::metadata(file).at(file)?;
        let Listing { items, encrypted } = inspect(file, password, control)?;
        Ok(Self {
            items: items
                .into_iter()
                .filter_map(|item| {
                    let path = clean(&item.path)?;
                    Some(Item { path, ..item })
                })
                .collect(),
            encrypted,
            owner: (metadata.uid(), metadata.gid()),
            mode: metadata.mode() & 0o444,
        })
    }

    pub fn is_encrypted(&self) -> bool {
        self.encrypted
    }

    fn level(&self, inside: &str) -> Option<BTreeMap<&str, Node>> {
        let mut found = inside.is_empty();
        let mut nodes: BTreeMap<&str, Node> = BTreeMap::new();
        for item in &self.items {
            let Some(rest) = below(&item.path, inside) else {
                continue;
            };
            if rest.is_empty() {
                found |= item.is_dir;
                continue;
            }
            found = true;
            let (name, deeper) = rest
                .split_once('/')
                .map_or((rest, false), |(name, _)| (name, true));
            let node = nodes.entry(name).or_insert(Node {
                is_dir: false,
                size: 0,
                modified: None,
            });
            node.is_dir |= deeper || item.is_dir;
            if !deeper {
                node.size = item.size;
                node.modified = item.modified;
            }
        }
        found.then_some(nodes)
    }

    pub fn entries(&self, file: &Path, inside: &Path) -> Result<Vec<Entry>> {
        let inside = text(inside);
        let nodes = self.level(&inside).ok_or_else(|| {
            Error::Invalid(format!("{} has no folder “{inside}”", display_name(file)))
        })?;
        let folder = file.join(&inside);
        Ok(nodes
            .into_iter()
            .map(|(name, node)| {
                let kind = if node.is_dir {
                    Kind::Directory
                } else {
                    Kind::File
                };
                Entry {
                    path: folder.join(name),
                    name: name.to_string(),
                    kind,
                    link_target: None,
                    hidden: name.starts_with('.'),
                    size: if node.is_dir { 0 } else { node.size },
                    modified: node.modified,
                    accessed: None,
                    created: None,
                    mode: self.mode | if node.is_dir { 0o111 } else { 0 },
                    uid: self.owner.0,
                    gid: self.owner.1,
                    device: 0,
                    inode: 0,
                    links: 1,
                    mime: mime::for_name(name, kind),
                }
            })
            .collect())
    }

    pub fn is_folder(&self, inside: &Path) -> bool {
        self.level(&text(inside)).is_some()
    }

    pub fn count(&self, inside: &Path) -> usize {
        self.level(&text(inside)).map_or(0, |items| items.len())
    }

    pub(super) fn items(&self) -> impl Iterator<Item = &Item> {
        self.items.iter()
    }

    pub fn bytes(&self, inside: &Path) -> u64 {
        let inside = text(inside);
        self.items
            .iter()
            .filter(|item| !item.is_dir && below(&item.path, &inside).is_some())
            .fold(0, |total, item| total.saturating_add(item.size))
    }

    pub fn totals(&self, inside: &Path) -> Totals {
        let inside = text(inside);
        let mut folders: BTreeSet<&str> = BTreeSet::new();
        let mut totals = Totals::default();
        for item in &self.items {
            let Some(rest) = below(&item.path, &inside) else {
                continue;
            };
            if !item.is_dir {
                totals.files += 1;
                totals.bytes = totals.bytes.saturating_add(item.size);
            }
            folders.extend(rest.match_indices('/').map(|(at, _)| &rest[..at]));
            if item.is_dir && !rest.is_empty() {
                folders.insert(rest);
            }
        }
        totals.folders = folders.len() as u64;
        totals
    }
}

pub fn opens_as_folder(path: &Path) -> bool {
    names::detect(path).is_some_and(|format| format != super::Format::Jar)
}

pub fn split(path: &Path) -> Option<(PathBuf, PathBuf)> {
    let file = path
        .ancestors()
        .skip(1)
        .find(|folder| fs::symlink_metadata(folder).is_ok())?;
    if !fs::metadata(file).ok()?.is_file() || names::detect(file).is_none() {
        return None;
    }
    let inside = path.strip_prefix(file).ok()?;
    Some((file.to_path_buf(), inside.to_path_buf()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, size: u64, is_dir: bool) -> Item {
        Item {
            path: clean(path).unwrap_or_default(),
            size,
            modified: Some(SystemTime::UNIX_EPOCH),
            is_dir,
        }
    }

    fn catalog(items: Vec<Item>) -> Catalog {
        Catalog {
            items,
            encrypted: false,
            owner: (7, 8),
            mode: 0o444,
        }
    }

    fn names(catalog: &Catalog, inside: &str) -> Vec<String> {
        catalog
            .entries(Path::new("/x/a.zip"), Path::new(inside))
            .unwrap()
            .into_iter()
            .map(|entry| {
                if entry.is_dir() {
                    entry.name + "/"
                } else {
                    entry.name
                }
            })
            .collect()
    }

    #[test]
    fn totals_count_files_and_implied_folders_once() {
        let catalog = catalog(vec![
            item("docs/a/b/one.txt", 3, false),
            item("docs/a", 0, true),
            item("docs/two.txt", 4, false),
            item("docs-other/three.txt", 6, false),
            item("empty", 0, true),
        ]);
        let count = |inside: &str| {
            let totals = catalog.totals(Path::new(inside));
            (totals.files, totals.folders, totals.bytes)
        };
        assert_eq!(count("docs"), (2, 2, 7));
        assert_eq!(count("docs/two.txt"), (1, 0, 4));
        assert_eq!(count("empty"), (0, 0, 0));
        assert_eq!(count(""), (3, 5, 13));
    }

    #[test]
    fn folders_without_an_own_item_are_still_shown() {
        let catalog = catalog(vec![
            item("docs/a/one.txt", 3, false),
            item("docs/two.txt", 4, false),
            item("empty/", 0, true),
            item("top.txt", 5, false),
            item("docs-other/three.txt", 6, false),
        ]);
        assert_eq!(
            names(&catalog, ""),
            ["docs/", "docs-other/", "empty/", "top.txt"]
        );
        assert_eq!(names(&catalog, "docs"), ["a/", "two.txt"]);
        assert_eq!(names(&catalog, "docs/a"), ["one.txt"]);
        assert_eq!(names(&catalog, "empty"), Vec::<String>::new());
        assert_eq!(catalog.count(Path::new("docs")), 2);
        assert_eq!(catalog.count(Path::new("empty")), 0);
        assert_eq!(catalog.bytes(Path::new("docs")), 7);
        assert_eq!(catalog.bytes(Path::new("docs/two.txt")), 4);
        assert_eq!(catalog.bytes(Path::new("")), 18);
        assert!(catalog.is_folder(Path::new("docs/a")));
        assert!(!catalog.is_folder(Path::new("top.txt")));
    }

    #[test]
    fn entries_carry_what_the_archive_knows() {
        let catalog = catalog(vec![
            item("docs/.hidden.txt", 3, false),
            item("docs", 0, true),
        ]);
        let entries = catalog
            .entries(Path::new("/x/a.zip"), Path::new("docs"))
            .unwrap();
        let [entry] = entries.as_slice() else {
            panic!("{entries:?}");
        };
        assert_eq!(entry.path, Path::new("/x/a.zip/docs/.hidden.txt"));
        assert_eq!((entry.size, entry.hidden), (3, true));
        assert_eq!(entry.mime.as_ref(), "text/plain");
        assert_eq!((entry.uid, entry.gid, entry.mode), (7, 8, 0o444));
        assert_eq!(entry.modified, Some(SystemTime::UNIX_EPOCH));
        assert!(!entry.is_executable());
    }

    #[test]
    fn missing_folders_and_files_are_not_opened_as_folders() {
        let catalog = catalog(vec![item("docs/one.txt", 3, false)]);
        for inside in ["nothing", "docs/one.txt", "doc"] {
            let error = catalog
                .entries(Path::new("/x/a.zip"), Path::new(inside))
                .unwrap_err();
            assert_eq!(error.to_string(), format!("a.zip has no folder “{inside}”"));
        }
    }

    #[test]
    fn unsafe_paths_never_become_entries() {
        assert_eq!(clean("../../etc/passwd"), None);
        assert_eq!(clean("a/../../b"), None);
        assert_eq!(clean("/etc/passwd").as_deref(), Some("etc/passwd"));
        assert_eq!(clean("./a//b/").as_deref(), Some("a/b"));
        assert_eq!(clean("."), None);
    }

    #[test]
    fn paths_that_go_through_an_archive_are_split() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a b.zip");
        fs::write(&file, "PK\x05\x06").unwrap();
        fs::write(folder.path().join("plain.txt"), "x").unwrap();
        assert_eq!(
            split(&file.join("docs/one.txt")),
            Some((file.clone(), "docs/one.txt".into()))
        );
        assert_eq!(split(&file), None);
        assert_eq!(split(&folder.path().join("plain.txt/x")), None);
        assert_eq!(split(&folder.path().join("missing/x")), None);
        assert!(opens_as_folder(&file));
        let jar = folder.path().join("a.jar");
        fs::write(&jar, "PK\x05\x06").unwrap();
        assert!(!opens_as_folder(&jar));
    }
}
