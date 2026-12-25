use super::names::{exists, hidden, label, name_of};
use crate::{Control, Error, IoContext, Result, network};
use rustix::fs::{
    Access, AtFlags, CWD, OFlags, RenameFlags, SeekFrom, Statx, StatxAttributes, StatxFlags,
    Timespec, Timestamps,
};
use rustix::io::Errno;
use std::ffi::OsString;
use std::fs::{self, File, Metadata, OpenOptions, Permissions};
use std::io::{self, Read};
use std::os::fd::AsFd;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub(crate) const PART: &str = ".zestfiles-part";
pub(crate) const OLD: &str = ".zestfiles-old";
const ACCESS_LIST: &str = "system.posix_acl_access";
pub(crate) const RENAMED: &str = ".zestfiles-renamed";
const SPAN: u64 = 4 * 1024 * 1024;
const BUFFER: u64 = 1024 * 1024;

pub(crate) fn lstat(path: &Path) -> io::Result<Metadata> {
    fs::symlink_metadata(path)
}

pub(crate) fn found(path: &Path) -> Result<Option<Metadata>> {
    match lstat(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(explain(path, error)),
    }
}

pub(crate) fn explain(path: &Path, error: io::Error) -> Error {
    let name = label(path);
    let text = match error.raw_os_error().map(Errno::from_raw_os_error) {
        Some(Errno::BUSY) => format!("{name} is in use by the system"),
        Some(Errno::FBIG | Errno::OVERFLOW) => {
            format!("{name} is too large for the target file system")
        }
        Some(Errno::DQUOT) => format!("{name}: the disk quota is used up"),
        Some(Errno::NAMETOOLONG) => format!("The name or path of {name} is too long"),
        _ => {
            return Error::Io {
                path: path.to_path_buf(),
                source: error,
            };
        }
    };
    Error::Invalid(text)
}

pub(crate) fn explain_new(folder: &Path, name: &str, error: io::Error) -> Error {
    match error.raw_os_error().map(Errno::from_raw_os_error) {
        Some(Errno::INVAL) => Error::Invalid(format!(
            "The name {name} is not allowed on the target file system"
        )),
        Some(Errno::NAMETOOLONG) => {
            Error::Invalid(format!("The name or path of {name} is too long"))
        }
        _ => explain(folder, error),
    }
}

pub(crate) fn is_crossing(error: &Error) -> bool {
    matches!(error, Error::Io { source, .. } if source.kind() == io::ErrorKind::CrossesDevices)
}

pub(crate) fn same_file(one: &Metadata, other: &Metadata) -> bool {
    one.dev() == other.dev() && one.ino() == other.ino()
}

pub(crate) fn same_folder(one: &Path, other: &Path) -> bool {
    one == other
        || match (fs::metadata(one), fs::metadata(other)) {
            (Ok(one), Ok(other)) => same_file(&one, &other),
            _ => false,
        }
}

pub(crate) fn is_inside(path: &Path, outer: &Path) -> bool {
    let (Ok(real), Ok(outer_real), Ok(outer)) = (
        path.canonicalize(),
        outer.canonicalize(),
        fs::metadata(outer),
    ) else {
        return false;
    };
    real.starts_with(outer_real)
        || real.ancestors().any(|ancestor| {
            fs::metadata(ancestor).is_ok_and(|ancestor| same_file(&ancestor, &outer))
        })
}

pub(crate) fn names_in(folder: &Path) -> io::Result<Vec<OsString>> {
    let mut names = fs::read_dir(folder)?
        .map(|item| item.map(|item| item.file_name()))
        .collect::<io::Result<Vec<_>>>()?;
    names.sort_unstable();
    Ok(names)
}

pub(crate) fn status(parent: impl AsFd, name: impl rustix::path::Arg) -> io::Result<Statx> {
    Ok(rustix::fs::statx(
        parent,
        name,
        AtFlags::SYMLINK_NOFOLLOW | AtFlags::NO_AUTOMOUNT,
        StatxFlags::BASIC_STATS,
    )?)
}

pub(crate) fn is_mount_root(status: &Statx) -> bool {
    status
        .stx_attributes_mask
        .contains(StatxAttributes::MOUNT_ROOT)
        && status.stx_attributes.contains(StatxAttributes::MOUNT_ROOT)
}

pub(crate) fn protect(path: &Path, home: Option<&Path>, action: &str) -> Result<()> {
    if path.parent().is_none() {
        return Err(Error::Invalid(format!(
            "The root folder cannot be {action}"
        )));
    }
    let name = label(path);
    let status = status(CWD, path).at(path)?;
    if is_mount_root(&status) {
        return Err(Error::Invalid(format!(
            "{name} is a mount point and cannot be {action}"
        )));
    }
    let is_folder = lstat(path).at(path)?.is_dir();
    let home = home.and_then(|home| home.canonicalize().ok());
    if let (true, Some(home), Ok(real)) = (is_folder, home, path.canonicalize()) {
        if home == real {
            return Err(Error::Invalid(format!(
                "The home folder cannot be {action}"
            )));
        }
        if home.starts_with(&real) {
            return Err(Error::Invalid(format!(
                "{name} contains the home folder and cannot be {action}"
            )));
        }
    }
    Ok(())
}

pub(crate) fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    match rustix::fs::renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP | Errno::NOTTY) => {
            rename_checked(from, to)
        }
        result => Ok(result?),
    }
}

pub(crate) fn rename_checked(from: &Path, to: &Path) -> io::Result<()> {
    let taken = || io::Error::from(Errno::EXIST);
    if exists(to) {
        return Err(taken());
    }
    if !lstat(from)?.is_dir() {
        match fs::hard_link(from, to) {
            Ok(()) => {
                return fs::remove_file(from).inspect_err(|_| {
                    let _ = fs::remove_file(to);
                });
            }
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::AlreadyExists | io::ErrorKind::CrossesDevices
                ) =>
            {
                return Err(error);
            }
            Err(_) if exists(to) => return Err(taken()),
            Err(_) => {}
        }
    }
    fs::rename(from, to).map_err(|error| match error.kind() {
        io::ErrorKind::DirectoryNotEmpty | io::ErrorKind::NotADirectory => taken(),
        _ => error,
    })
}

pub(crate) fn owned(uid: u32) -> bool {
    uid == rustix::process::geteuid().as_raw()
}

pub(crate) fn relocate(from: &Path, to: &Path) -> io::Result<()> {
    let refused = match rename_noreplace(from, to) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => error,
        result => return result,
    };
    let metadata = lstat(from)?;
    let mode = metadata.mode() & 0o7777;
    if !metadata.is_dir() || mode & 0o200 != 0 || !owned(metadata.uid()) {
        return Err(refused);
    }
    fs::set_permissions(from, Permissions::from_mode(mode | 0o200))?;
    let result = rename_noreplace(from, to);
    let place = if result.is_ok() { to } else { from };
    let _ = fs::set_permissions(place, Permissions::from_mode(mode));
    result
}

pub(crate) fn relocated(from: &Path, to: &Path) -> Result<()> {
    relocate(from, to).map_err(|error| {
        if error.kind() == io::ErrorKind::AlreadyExists {
            Error::Exists(to.to_path_buf())
        } else {
            explain(from, error)
        }
    })
}

pub(crate) fn is_one_entry(from: &Path, to: &Path) -> bool {
    let (Ok(one), Ok(other)) = (lstat(from), lstat(to)) else {
        return false;
    };
    let (Some(folder), Some(other_folder)) = (from.parent(), to.parent()) else {
        return false;
    };
    let (Some(name), Some(other_name)) = (from.file_name(), to.file_name()) else {
        return false;
    };
    if !same_file(&one, &other) || !same_folder(folder, other_folder) {
        return false;
    }
    name == other_name
        || names_in(folder).is_ok_and(|names| {
            !(names.iter().any(|item| item == name) && names.iter().any(|item| item == other_name))
        })
}

pub(crate) fn rename_through(from: &Path, to: &Path) -> Result<()> {
    let folder = to.parent().unwrap_or(Path::new("/"));
    let middle = hidden(folder, name_of(to)?, OLD);
    let _lock = super::leftovers::hold(from);
    relocated(from, &middle)?;
    relocated(&middle, to).inspect_err(|_| {
        let _ = relocate(&middle, from);
    })
}

pub(crate) fn rename_entry(from: &Path, to: &Path) -> Result<()> {
    if from == to {
        return Ok(());
    }
    if exists(to) && is_one_entry(from, to) {
        return rename_through(from, to);
    }
    relocated(from, to)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Method {
    Clone,
    Range,
    Plain,
}

struct Pump<'a> {
    input: &'a File,
    output: &'a File,
    source: &'a Path,
    control: &'a Control,
    method: Method,
    buffer: Vec<u8>,
    in_order: bool,
}

fn is_unseekable(error: &io::Error) -> bool {
    error.raw_os_error() == Some(Errno::SPIPE.raw_os_error())
}

impl Pump<'_> {
    fn span(
        &mut self,
        start: u64,
        end: Option<u64>,
        size: u64,
        advance: &mut dyn FnMut(u64),
    ) -> Result<u64> {
        let mut at = start;
        loop {
            self.control.check()?;
            let room = end.map_or(SPAN, |end| end.saturating_sub(at).min(SPAN));
            if room == 0 {
                return Ok(at);
            }
            let done = if self.method == Method::Range {
                let (mut read_at, mut write_at) = (at, at);
                match rustix::fs::copy_file_range(
                    self.input,
                    Some(&mut read_at),
                    self.output,
                    Some(&mut write_at),
                    room as usize,
                ) {
                    Ok(done) if done > 0 => done,
                    Err(Errno::INTR) => continue,
                    Err(error @ (Errno::NOSPC | Errno::DQUOT | Errno::FBIG)) => {
                        return Err(explain(self.source, error.into()));
                    }
                    _ => {
                        self.method = Method::Plain;
                        continue;
                    }
                }
            } else {
                if self.buffer.is_empty() {
                    let wanted = size.saturating_add(1).clamp(4096, BUFFER);
                    self.buffer = vec![0; wanted as usize];
                }
                let room = (room as usize).min(self.buffer.len());
                let read = if self.in_order {
                    let mut input = self.input;
                    input.read(&mut self.buffer[..room])
                } else {
                    self.input.read_at(&mut self.buffer[..room], at)
                };
                match read {
                    Ok(done) => {
                        self.output
                            .write_all_at(&self.buffer[..done], at)
                            .map_err(|error| explain(self.source, error))?;
                        done
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) if is_unseekable(&error) && at == 0 && !self.in_order => {
                        self.in_order = true;
                        continue;
                    }
                    Err(error) => return Err(explain(self.source, error)),
                }
            };
            if done == 0 {
                return Ok(at);
            }
            at += done as u64;
            advance(done as u64);
        }
    }
}

pub(crate) fn copy_data(
    input: &File,
    output: &File,
    source: &Path,
    method: Method,
    control: &Control,
    advance: &mut dyn FnMut(u64),
) -> Result<()> {
    control.check()?;
    let metadata = input.metadata().at(source)?;
    let size = metadata.len();
    let mut method = method;
    if method == Method::Clone {
        if size > 0 && rustix::fs::ioctl_ficlone(output, input).is_ok() {
            advance(size);
            return Ok(());
        }
        method = Method::Range;
    }
    let mut pump = Pump {
        input,
        output,
        source,
        control,
        method,
        buffer: Vec::new(),
        in_order: false,
    };
    if metadata.blocks().saturating_mul(512) >= size || network::is_gvfs_file(output) {
        pump.span(0, None, size, advance)?;
        return Ok(());
    }
    let mut at = 0;
    while at < size {
        let start = match rustix::fs::seek(input, SeekFrom::Data(at)) {
            Ok(start) => start.min(size),
            Err(Errno::NXIO) => size,
            Err(_) => at,
        };
        advance(start - at);
        let end = match rustix::fs::seek(input, SeekFrom::Hole(start)) {
            Ok(end) if end > start => end.min(size),
            _ => size,
        };
        if start < size && pump.span(start, Some(end), size, advance)? < end {
            return Ok(());
        }
        at = end;
    }
    output.set_len(size).map_err(|error| explain(source, error))
}

pub(crate) fn open_source(source: &Path) -> Result<(File, Metadata)> {
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK;
    let input = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(source)
        .map_err(|error| explain(source, error))?;
    let metadata = input.metadata().at(source)?;
    if !metadata.is_file() {
        return Err(Error::Invalid(format!("{} is not a file", label(source))));
    }
    Ok((input, metadata))
}

fn without_access_list(mode: u32, list: &[u8]) -> u32 {
    const GROUP: [u8; 2] = 4u16.to_le_bytes();
    let rights = list
        .get(4..)
        .unwrap_or_default()
        .as_chunks::<8>()
        .0
        .iter()
        .find(|entry| entry[..2] == GROUP)
        .map(|entry| u32::from(entry[2]) << 3);
    rights.map_or(mode, |rights| mode & (rights | !0o070))
}

pub(crate) fn copy_attributes(source: &Path, metadata: &Metadata, target: &Path, owner: bool) {
    if owner {
        let (uid, gid) = (metadata.uid(), metadata.gid());
        if std::os::unix::fs::lchown(target, Some(uid), Some(gid)).is_err() {
            let _ = std::os::unix::fs::lchown(target, None, Some(gid));
        }
    }
    if !metadata.is_symlink() {
        let mut mode = metadata.mode() & 0o7777;
        for name in xattr::list(source).into_iter().flatten() {
            if let Ok(Some(value)) = xattr::get(source, &name)
                && xattr::set(target, &name, &value).is_err()
                && name == ACCESS_LIST
            {
                mode = without_access_list(mode, &value);
            }
        }
        if let Ok(current) = lstat(target) {
            if metadata.is_dir() {
                mode |= current.mode() & 0o2000;
            } else if current.uid() != metadata.uid() || current.gid() != metadata.gid() {
                mode &= !0o6000;
            }
            let _ = fs::set_permissions(target, Permissions::from_mode(mode));
        }
    }
    let times = Timestamps {
        last_access: Timespec {
            tv_sec: metadata.atime(),
            tv_nsec: metadata.atime_nsec(),
        },
        last_modification: Timespec {
            tv_sec: metadata.mtime(),
            tv_nsec: metadata.mtime_nsec(),
        },
    };
    let _ = rustix::fs::utimensat(CWD, target, &times, AtFlags::SYMLINK_NOFOLLOW);
}

pub(crate) fn unmovable(path: &Path) -> Option<PathBuf> {
    let mut waiting = vec![path.to_path_buf()];
    while let Some(folder) = waiting.pop() {
        if !lstat(&folder).is_ok_and(|found| found.is_dir()) {
            continue;
        }
        let items: Vec<fs::DirEntry> = fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .collect();
        if !items.is_empty() && !is_open(&folder) {
            return Some(folder);
        }
        waiting.extend(items.iter().map(fs::DirEntry::path));
    }
    None
}

fn is_open(folder: &Path) -> bool {
    lstat(folder).is_ok_and(|found| owned(found.uid()))
        || rustix::fs::access(folder, Access::WRITE_OK | Access::EXEC_OK).is_ok()
}

pub(crate) fn is_remote(folder: &Path, moving: bool) -> bool {
    const FUSE: u32 = 0x6573_5546;
    const NFS: u32 = 0x6969;
    const SMB: u32 = 0x517B;
    const CIFS: u32 = 0xFF53_4D42;
    const SMB2: u32 = 0xFE53_4D42;
    File::open(folder)
        .ok()
        .and_then(|folder| rustix::fs::fstatfs(folder).ok())
        .is_some_and(|found| match found.f_type as u32 {
            NFS | SMB | CIFS | SMB2 => true,
            FUSE => moving,
            _ => false,
        })
}

pub(crate) struct Part {
    pub(crate) path: PathBuf,
    kept: bool,
    _lock: Option<File>,
}

impl Part {
    pub(crate) fn own(path: PathBuf) -> Self {
        Self {
            path,
            kept: false,
            _lock: None,
        }
    }

    pub(crate) fn claimed(path: PathBuf) -> Self {
        let _lock = super::hold(&path);
        Self {
            path,
            kept: false,
            _lock,
        }
    }

    pub(crate) fn keep(mut self) {
        self.kept = true;
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if !self.kept {
            super::engine::discard(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::fd::OwnedFd;

    #[test]
    fn a_source_that_cannot_be_read_at_a_position_is_read_in_order() {
        let root = tempfile::tempdir().unwrap();
        let contents: Vec<u8> = (0..3_000_000_u32).map(|at| (at % 251) as u8).collect();
        let (reader, mut writer) = io::pipe().unwrap();
        let sent = contents.clone();
        let sender = std::thread::spawn(move || writer.write_all(&sent).unwrap());
        let output = File::create(root.path().join("out")).unwrap();
        let mut done = 0;
        copy_data(
            &File::from(OwnedFd::from(reader)),
            &output,
            Path::new("in"),
            Method::Clone,
            &Control::new(),
            &mut |bytes| done += bytes,
        )
        .unwrap();
        sender.join().unwrap();
        assert_eq!(done, 3_000_000);
        assert!(fs::read(root.path().join("out")).unwrap() == contents);
    }
}
