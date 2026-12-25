use crate::{Control, IoContext, Result, far, mime};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, DirEntry, FileType, Metadata};
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::SystemTime;

const HIDDEN_LIST_LIMIT: u64 = 1024 * 1024;
const PARALLEL_FROM: usize = 2048;
const WORKERS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Directory,
    File,
    Fifo,
    Socket,
    CharDevice,
    BlockDevice,
    BrokenLink,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub kind: Kind,
    pub link_target: Option<PathBuf>,
    pub hidden: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub accessed: Option<SystemTime>,
    pub created: Option<SystemTime>,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub device: u64,
    pub inode: u64,
    pub links: u64,
    pub mime: Arc<str>,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.kind == Kind::Directory
    }

    pub fn is_symlink(&self) -> bool {
        self.link_target.is_some()
    }

    pub fn is_executable(&self) -> bool {
        self.kind == Kind::File && self.mode & 0o111 != 0
    }

    pub fn extension(&self) -> Option<&str> {
        extension(&self.name)
    }
}

pub fn extension(name: &str) -> Option<&str> {
    let (stem, extension) = name.rsplit_once('.')?;
    (!stem.is_empty() && !extension.is_empty()).then_some(extension)
}

pub fn display_name(path: &Path) -> String {
    match path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => path.to_string_lossy().into_owned(),
    }
}

fn kind_of(kind: FileType) -> Kind {
    if kind.is_dir() {
        Kind::Directory
    } else if kind.is_fifo() {
        Kind::Fifo
    } else if kind.is_socket() {
        Kind::Socket
    } else if kind.is_char_device() {
        Kind::CharDevice
    } else if kind.is_block_device() {
        Kind::BlockDevice
    } else {
        Kind::File
    }
}

pub(crate) fn describe(path: PathBuf, own: &Metadata) -> Entry {
    let (link_target, followed) = if own.is_symlink() {
        (
            Some(fs::read_link(&path).unwrap_or_default()),
            fs::metadata(&path).ok(),
        )
    } else {
        (None, None)
    };
    let kind = match (&link_target, &followed) {
        (Some(_), None) => Kind::BrokenLink,
        (Some(_), Some(target)) => kind_of(target.file_type()),
        _ => kind_of(own.file_type()),
    };
    let metadata = followed.as_ref().unwrap_or(own);
    let name = display_name(&path);
    Entry {
        hidden: name.starts_with('.'),
        mime: mime::for_name(&name, kind),
        size: if kind == Kind::Directory {
            0
        } else {
            metadata.len()
        },
        modified: metadata.modified().ok(),
        accessed: metadata.accessed().ok(),
        created: metadata.created().ok(),
        mode: metadata.mode() & 0o7777,
        uid: metadata.uid(),
        gid: metadata.gid(),
        device: metadata.dev(),
        inode: metadata.ino(),
        links: metadata.nlink(),
        path,
        name,
        kind,
        link_target,
    }
}

pub(crate) fn without_metadata(item: &DirEntry) -> Entry {
    let kind = match item.file_type() {
        Ok(kind) if kind.is_symlink() => Kind::BrokenLink,
        Ok(kind) => kind_of(kind),
        Err(_) => Kind::File,
    };
    let path = item.path();
    let name = display_name(&path);
    Entry {
        hidden: name.starts_with('.'),
        mime: mime::for_name(&name, kind),
        size: 0,
        modified: None,
        accessed: None,
        created: None,
        mode: 0,
        uid: 0,
        gid: 0,
        device: 0,
        inode: 0,
        links: 1,
        link_target: (kind == Kind::BrokenLink).then(|| fs::read_link(&path).unwrap_or_default()),
        path,
        name,
        kind,
    }
}

pub fn read(path: impl AsRef<Path>) -> Result<Entry> {
    let path = path.as_ref();
    let own = fs::symlink_metadata(path).at(path)?;
    Ok(describe(path.to_path_buf(), &own))
}

pub fn hidden_names(folder: impl AsRef<Path>) -> HashSet<OsString> {
    let file = folder.as_ref().join(".hidden");
    match fs::metadata(&file) {
        Ok(metadata) if metadata.is_file() && metadata.len() <= HIDDEN_LIST_LIMIT => {}
        _ => return HashSet::new(),
    }
    fs::read(&file)
        .unwrap_or_default()
        .split(|byte| *byte == b'\n')
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !line.is_empty())
        .map(|line| OsString::from_vec(line.to_vec()))
        .collect()
}

fn read_item(item: &DirEntry, hidden: &HashSet<OsString>) -> Option<Entry> {
    let mut entry = match item.metadata() {
        Ok(metadata) => describe(item.path(), &metadata),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => without_metadata(item),
    };
    mark_hidden(&mut entry, hidden);
    Some(entry)
}

fn mark_hidden(entry: &mut Entry, hidden: &HashSet<OsString>) {
    entry.hidden = entry.hidden
        || (!hidden.is_empty()
            && entry
                .path
                .file_name()
                .is_some_and(|name| hidden.contains(name)));
}

fn read_items(
    items: &[DirEntry],
    hidden: &HashSet<OsString>,
    control: &Control,
) -> Result<Vec<Entry>> {
    let mut entries = Vec::with_capacity(items.len());
    for item in items {
        control.check()?;
        entries.extend(read_item(item, hidden));
    }
    Ok(entries)
}

pub fn list(folder: impl AsRef<Path>, control: &Control) -> Result<Vec<Entry>> {
    let folder = folder.as_ref();
    let mut items = Vec::new();
    for item in fs::read_dir(folder).at(folder)? {
        control.check()?;
        items.push(item.at(folder)?);
    }
    let hidden = hidden_names(folder);
    let (items, mut far) = far::set_aside(folder, items);
    for entry in &mut far {
        mark_hidden(entry, &hidden);
    }
    if items.len() < PARALLEL_FROM {
        far.append(&mut read_items(&items, &hidden, control)?);
        return Ok(far);
    }
    let workers = thread::available_parallelism().map_or(1, |count| count.get().min(WORKERS));
    let parts: Vec<Result<Vec<Entry>>> = thread::scope(|scope| {
        let hidden = &hidden;
        let running: Vec<_> = items
            .chunks(items.len().div_ceil(workers))
            .map(|part| scope.spawn(move || read_items(part, hidden, control)))
            .collect();
        running
            .into_iter()
            .map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    let mut entries = far;
    for part in parts {
        entries.append(&mut part?);
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use std::ffi::OsStr;
    use std::fs::Permissions;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::os::unix::net::UnixListener;
    use std::time::Duration;
    use tempfile::tempdir;

    fn listed(folder: &Path) -> Vec<Entry> {
        let mut entries = list(folder, &Control::default()).unwrap();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        entries
    }

    fn named<'a>(entries: &'a [Entry], name: &str) -> &'a Entry {
        entries.iter().find(|entry| entry.name == name).unwrap()
    }

    fn is_root() -> bool {
        rustix::process::geteuid().is_root()
    }

    #[test]
    fn extensions_ignore_dot_files_and_trailing_dots() {
        assert_eq!(extension("photo.JPG"), Some("JPG"));
        assert_eq!(extension("backup.tar.gz"), Some("gz"));
        assert_eq!(extension(".bashrc"), None);
        assert_eq!(extension(".config.toml"), Some("toml"));
        assert_eq!(extension("name."), None);
        assert_eq!(extension("Makefile"), None);
        assert_eq!(extension(""), None);
    }

    #[test]
    fn display_names_fall_back_to_the_whole_path() {
        assert_eq!(display_name(Path::new("/tmp/a b")), "a b");
        assert_eq!(display_name(Path::new("/")), "/");
        assert_eq!(
            display_name(Path::new(OsStr::from_bytes(b"/x/\xffy"))),
            "\u{fffd}y"
        );
    }

    #[test]
    fn reads_a_plain_file() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("notes.txt");
        fs::write(&path, "hello").unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o640)).unwrap();
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(time).unwrap();
        let entry = read(&path).unwrap();
        assert_eq!(entry.path, path);
        assert_eq!(entry.name, "notes.txt");
        assert_eq!(entry.kind, Kind::File);
        assert_eq!(entry.size, 5);
        assert_eq!(entry.mode, 0o640);
        assert_eq!(entry.modified, Some(time));
        assert_eq!(entry.links, 1);
        assert_eq!(entry.link_target, None);
        assert_eq!(entry.extension(), Some("txt"));
        assert!(!entry.hidden && !entry.is_dir() && !entry.is_symlink() && !entry.is_executable());
        let metadata = fs::metadata(&path).unwrap();
        assert_eq!(entry.inode, metadata.ino());
        assert_eq!(entry.device, metadata.dev());
        assert_eq!((entry.uid, entry.gid), (metadata.uid(), metadata.gid()));
    }

    #[test]
    fn executables_are_files_with_an_x_bit() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("run");
        fs::write(&path, "").unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o744)).unwrap();
        assert!(read(&path).unwrap().is_executable());
        assert!(!read(folder.path()).unwrap().is_executable());
    }

    #[test]
    fn reading_a_missing_path_names_it() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("gone");
        assert!(matches!(read(&path), Err(Error::Io { path: named, .. }) if named == path));
    }

    #[test]
    fn lists_every_kind() {
        let folder = tempdir().unwrap();
        let root = folder.path();
        fs::create_dir(root.join("folder")).unwrap();
        fs::write(root.join("file"), "abc").unwrap();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            root.join("fifo"),
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR,
            0,
        )
        .unwrap();
        let _socket = UnixListener::bind(root.join("socket")).unwrap();
        symlink("missing", root.join("broken")).unwrap();
        let entries = listed(root);
        assert_eq!(entries.len(), 5);
        assert_eq!(named(&entries, "folder").kind, Kind::Directory);
        assert_eq!(named(&entries, "folder").size, 0);
        assert_eq!(named(&entries, "file").kind, Kind::File);
        assert_eq!(named(&entries, "fifo").kind, Kind::Fifo);
        assert_eq!(named(&entries, "socket").kind, Kind::Socket);
        assert_eq!(named(&entries, "broken").kind, Kind::BrokenLink);
        assert_eq!(read("/dev/null").unwrap().kind, Kind::CharDevice);
    }

    #[test]
    fn listing_and_reading_agree() {
        let folder = tempdir().unwrap();
        let root = folder.path();
        fs::create_dir(root.join("folder")).unwrap();
        fs::write(root.join("file with\nnewline"), "abc").unwrap();
        fs::write(root.join("-rf"), "").unwrap();
        fs::write(root.join("quote's \"x\""), "").unwrap();
        symlink("folder", root.join("link")).unwrap();
        symlink("missing", root.join("broken")).unwrap();
        for mut entry in listed(root) {
            let mut single = read(&entry.path).unwrap();
            entry.accessed = None;
            single.accessed = None;
            assert_eq!(entry, single);
        }
    }

    #[test]
    fn links_describe_their_target() {
        let folder = tempdir().unwrap();
        let root = folder.path();
        fs::create_dir(root.join("folder")).unwrap();
        fs::write(root.join("file"), "abcd").unwrap();
        symlink("folder", root.join("to-folder")).unwrap();
        symlink(root.join("file"), root.join("to-file")).unwrap();
        let entries = listed(root);
        let link = named(&entries, "to-folder");
        assert!(link.is_dir() && link.is_symlink());
        assert_eq!(link.link_target.as_deref(), Some(Path::new("folder")));
        assert_eq!(link.path, root.join("to-folder"));
        let link = named(&entries, "to-file");
        assert_eq!((link.kind, link.size), (Kind::File, 4));
        assert_eq!(link.link_target, Some(root.join("file")));
        assert_eq!(link.inode, named(&entries, "file").inode);
    }

    #[test]
    fn broken_links_and_link_loops_are_listed() {
        let folder = tempdir().unwrap();
        let root = folder.path();
        symlink("nowhere", root.join("broken")).unwrap();
        symlink("b", root.join("a")).unwrap();
        symlink("a", root.join("b")).unwrap();
        symlink("self", root.join("self")).unwrap();
        let entries = listed(root);
        assert_eq!(entries.len(), 4);
        for entry in &entries {
            assert_eq!(entry.kind, Kind::BrokenLink);
            assert!(entry.is_symlink() && !entry.is_dir());
            assert!(entry.modified.is_some());
        }
        assert_eq!(
            named(&entries, "broken").link_target.as_deref(),
            Some(Path::new("nowhere"))
        );
    }

    #[test]
    fn dot_files_and_listed_names_are_hidden() {
        let folder = tempdir().unwrap();
        let root = folder.path();
        for name in [
            ".dot",
            "listed",
            "listed too",
            "shown",
            "backup~",
            "windows",
        ] {
            fs::write(root.join(name), "").unwrap();
        }
        fs::write(
            root.join(".hidden"),
            "listed\n\nlisted too\nwindows\r\nabsent",
        )
        .unwrap();
        let hidden: Vec<String> = listed(root)
            .into_iter()
            .filter(|entry| entry.hidden)
            .map(|entry| entry.name)
            .collect();
        assert_eq!(
            hidden,
            [".dot", ".hidden", "listed", "listed too", "windows"]
        );
    }

    #[test]
    fn hidden_list_matches_raw_bytes() {
        let folder = tempdir().unwrap();
        let root = folder.path();
        let name = OsStr::from_bytes(b"\xff\xfe");
        fs::write(root.join(name), "").unwrap();
        fs::write(root.join(OsStr::from_bytes(b"\xff\xfd")), "").unwrap();
        fs::write(root.join(".hidden"), b"\xff\xfe\n").unwrap();
        for entry in listed(root) {
            let expected = entry.path.file_name() == Some(name) || entry.name == ".hidden";
            assert_eq!(entry.hidden, expected);
        }
    }

    #[test]
    fn odd_hidden_lists_are_ignored() {
        let folder = tempdir().unwrap();
        let root = folder.path();
        assert!(hidden_names(root).is_empty());
        fs::write(root.join("shown"), "").unwrap();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            root.join(".hidden"),
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .unwrap();
        let entries = listed(root);
        assert_eq!(entries.len(), 2);
        assert!(!named(&entries, "shown").hidden);
    }

    #[test]
    fn non_utf8_names_keep_their_path() {
        let folder = tempdir().unwrap();
        let raw = OsStr::from_bytes(b"caf\xe9.txt");
        fs::write(folder.path().join(raw), "x").unwrap();
        let entries = listed(folder.path());
        assert_eq!(entries[0].path.file_name(), Some(raw));
        assert_eq!(entries[0].name, "caf\u{fffd}.txt");
        assert_eq!(fs::read(&entries[0].path).unwrap(), b"x");
    }

    #[test]
    fn unreadable_and_missing_folders_are_errors() {
        let folder = tempdir().unwrap();
        let locked = folder.path().join("locked");
        let missing = folder.path().join("missing");
        let file = folder.path().join("file");
        fs::create_dir(&locked).unwrap();
        fs::write(&file, "").unwrap();
        let error = list(&missing, &Control::default()).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("{}: no such file or folder", missing.display())
        );
        assert!(list(&file, &Control::default()).is_err());
        if is_root() {
            return;
        }
        fs::set_permissions(&locked, Permissions::from_mode(0o000)).unwrap();
        let error = list(&locked, &Control::default()).unwrap_err();
        fs::set_permissions(&locked, Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            error.to_string(),
            format!("{}: permission denied", locked.display())
        );
    }

    #[test]
    fn names_are_shown_when_details_cannot_be_read() {
        if is_root() {
            return;
        }
        let folder = tempdir().unwrap();
        let locked = folder.path().join("locked");
        fs::create_dir_all(locked.join("sub")).unwrap();
        fs::write(locked.join("file"), "abc").unwrap();
        symlink("file", locked.join("link")).unwrap();
        fs::set_permissions(&locked, Permissions::from_mode(0o400)).unwrap();
        let entries = listed(&locked);
        fs::set_permissions(&locked, Permissions::from_mode(0o700)).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(named(&entries, "sub").kind, Kind::Directory);
        assert_eq!(named(&entries, "link").kind, Kind::BrokenLink);
        let file = named(&entries, "file");
        assert_eq!((file.kind, file.size, file.modified), (Kind::File, 0, None));
    }

    #[test]
    fn entries_that_vanish_during_listing_are_skipped() {
        let folder = tempdir().unwrap();
        fs::write(folder.path().join("stays"), "").unwrap();
        fs::write(folder.path().join("vanishes"), "").unwrap();
        let items: Vec<DirEntry> = fs::read_dir(folder.path())
            .unwrap()
            .map(|item| item.unwrap())
            .collect();
        fs::remove_file(folder.path().join("vanishes")).unwrap();
        let entries = read_items(&items, &HashSet::new(), &Control::default()).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].name, "stays");
    }

    #[test]
    fn listing_can_be_cancelled() {
        let folder = tempdir().unwrap();
        fs::write(folder.path().join("a"), "").unwrap();
        let control = Control::default();
        control.cancel();
        assert!(matches!(
            list(folder.path(), &control),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn large_folders_are_listed_completely() {
        let folder = tempdir().unwrap();
        let root = folder.path();
        let first = root.join("0");
        fs::write(&first, "").unwrap();
        let amount = PARALLEL_FROM + 7;
        for index in 1..amount {
            fs::hard_link(&first, root.join(index.to_string())).unwrap();
        }
        let mut numbers: Vec<usize> = list(root, &Control::default())
            .unwrap()
            .iter()
            .map(|entry| entry.name.parse().unwrap())
            .collect();
        numbers.sort_unstable();
        assert_eq!(numbers, (0..amount).collect::<Vec<_>>());
    }

    #[test]
    fn an_empty_folder_has_no_entries() {
        let folder = tempdir().unwrap();
        assert!(listed(folder.path()).is_empty());
    }
}
