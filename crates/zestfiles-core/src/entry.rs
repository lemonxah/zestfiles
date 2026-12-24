use crate::{Control, IoContext, Result, mime};
use std::fs::{self, Metadata};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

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

fn kind_of(metadata: &Metadata) -> Kind {
    let kind = metadata.file_type();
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

pub fn read(path: impl AsRef<Path>) -> Result<Entry> {
    let path = path.as_ref();
    let own = fs::symlink_metadata(path).at(path)?;
    let (link_target, followed) = if own.is_symlink() {
        (
            Some(fs::read_link(path).unwrap_or_default()),
            fs::metadata(path).ok(),
        )
    } else {
        (None, None)
    };
    let kind = match (&link_target, &followed) {
        (Some(_), None) => Kind::BrokenLink,
        (Some(_), Some(target)) => kind_of(target),
        _ => kind_of(&own),
    };
    let metadata = followed.as_ref().unwrap_or(&own);
    let name = display_name(path);
    Ok(Entry {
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
        path: path.to_path_buf(),
        name,
        kind,
        link_target,
    })
}

pub fn list(folder: impl AsRef<Path>, control: &Control) -> Result<Vec<Entry>> {
    let folder = folder.as_ref();
    let hidden = fs::read_to_string(folder.join(".hidden")).unwrap_or_default();
    let mut entries = Vec::new();
    for item in fs::read_dir(folder).at(folder)? {
        control.check()?;
        let item = item.at(folder)?;
        if let Ok(mut entry) = read(item.path()) {
            entry.hidden |= hidden.lines().any(|line| line == entry.name);
            entries.push(entry);
        }
    }
    Ok(entries)
}
