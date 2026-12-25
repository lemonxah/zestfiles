use super::steps::{Access, Existing, Report, Step};
use crate::common::IoContext;
use crate::ops::{OLD_SUFFIX, PART_SUFFIX, is_mount_root, status};
use crate::{Control, Error, Result};
use rustix::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use rustix::fs::{
    AtFlags, Dir, FileType, Gid, Mode, OFlags, RenameFlags, Stat, Timespec, Timestamps, Uid,
};
use rustix::io::Errno;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};
use xattr::FileExt;

const FIRST_LEVEL: [&str; 24] = [
    "bin", "boot", "dev", "efi", "etc", "home", "lib", "lib32", "lib64", "libx32", "media", "mnt",
    "nix", "opt", "proc", "root", "run", "sbin", "srv", "sys", "tmp", "usr", "var", "snap",
];
const SECOND_LEVEL: [(&str, &str); 19] = [
    ("usr", "bin"),
    ("usr", "include"),
    ("usr", "lib"),
    ("usr", "lib32"),
    ("usr", "lib64"),
    ("usr", "libexec"),
    ("usr", "local"),
    ("usr", "sbin"),
    ("usr", "share"),
    ("usr", "src"),
    ("var", "cache"),
    ("var", "lib"),
    ("var", "lock"),
    ("var", "log"),
    ("var", "run"),
    ("var", "spool"),
    ("var", "tmp"),
    ("nix", "store"),
    ("nix", "var"),
];
const EVERY: Duration = Duration::from_millis(50);
const FOLDER: OFlags = OFlags::DIRECTORY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

struct Spot {
    folder: OwnedFd,
    name: OsString,
    path: PathBuf,
}

#[derive(Clone, Copy)]
enum Owner {
    Keep,
    Of { user: u32, group: u32 },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Placed {
    Moved,
    Copied,
    Partly,
}

pub struct Hands<'a> {
    homes: Vec<PathBuf>,
    control: &'a Control,
    report: &'a mut dyn FnMut(Report),
    items: u64,
    bytes: u64,
    told: Option<Instant>,
    staged: u32,
}

fn invalid(text: String) -> Error {
    Error::Invalid(text)
}

fn spot(path: &Path) -> Result<Spot> {
    let strange = || invalid(format!("{} is not a full path", path.display()));
    let mut parts = path.components();
    if parts.next() != Some(Component::RootDir) {
        return Err(strange());
    }
    let names: Vec<&OsStr> = parts
        .map(|part| match part {
            Component::Normal(name) => Ok(name),
            _ => Err(strange()),
        })
        .collect::<Result<_>>()?;
    let Some((name, folders)) = names.split_last() else {
        return Err(invalid("The root folder cannot be changed".into()));
    };
    let mut seen = PathBuf::from("/");
    let mut folder = rustix::fs::open(&seen, OFlags::PATH | FOLDER, Mode::empty()).at(&seen)?;
    for part in folders {
        seen.push(part);
        folder = rustix::fs::openat(&folder, *part, OFlags::PATH | FOLDER, Mode::empty()).map_err(
            |error| match error {
                Errno::NOTDIR | Errno::LOOP => invalid(format!(
                    "{} is a link or not a folder, and is not followed",
                    seen.display()
                )),
                error => Error::Io {
                    path: seen.clone(),
                    source: error.into(),
                },
            },
        )?;
    }
    Ok(Spot {
        folder,
        name: name.to_os_string(),
        path: path.to_path_buf(),
    })
}

fn look(folder: impl AsFd, name: &OsStr) -> io::Result<Option<Stat>> {
    match rustix::fs::statat(folder, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(found) => Ok(Some(found)),
        Err(Errno::NOENT) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn kind(stat: &Stat) -> FileType {
    FileType::from_raw_mode(stat.st_mode)
}

fn is_folder(stat: &Stat) -> bool {
    kind(stat) == FileType::Directory
}

fn open_folder(folder: impl AsFd, name: &OsStr) -> io::Result<OwnedFd> {
    Ok(rustix::fs::openat(
        folder,
        name,
        OFlags::RDONLY | FOLDER,
        Mode::empty(),
    )?)
}

fn names(folder: impl AsFd) -> io::Result<Vec<OsString>> {
    let mut found = Vec::new();
    for item in Dir::read_from(folder)? {
        let name = item?.file_name().to_bytes().to_vec();
        if name != b"." && name != b".." {
            found.push(OsString::from_vec(name));
        }
    }
    found.sort_unstable();
    Ok(found)
}

fn rename_new(
    from: impl AsFd,
    name: &OsStr,
    to: impl AsFd,
    new: &OsStr,
) -> std::result::Result<(), Errno> {
    match rustix::fs::renameat_with(&from, name, &to, new, RenameFlags::NOREPLACE) {
        Err(Errno::INVAL | Errno::NOSYS | Errno::OPNOTSUPP) => {
            match rustix::fs::statat(&to, new, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(_) => Err(Errno::EXIST),
                Err(Errno::NOENT) => rustix::fs::renameat(&from, name, &to, new),
                Err(error) => Err(error),
            }
        }
        result => result,
    }
}

fn times(stat: &Stat) -> Timestamps {
    let time = |seconds: i64, nanoseconds: i64| Timespec {
        tv_sec: seconds,
        tv_nsec: nanoseconds as _,
    };
    Timestamps {
        last_access: time(stat.st_atime, stat.st_atime_nsec as i64),
        last_modification: time(stat.st_mtime, stat.st_mtime_nsec as i64),
    }
}

fn dress(new: &File, original: &File, source: &Stat, owner: Owner) -> io::Result<()> {
    copy_labels(original, new, true);
    let (user, group, mode) = match owner {
        Owner::Keep => (source.st_uid, source.st_gid, source.st_mode & 0o7777),
        Owner::Of { user, group } => (user, group, source.st_mode & 0o777),
    };
    rustix::fs::fchown(new, Some(Uid::from_raw(user)), Some(Gid::from_raw(group)))?;
    rustix::fs::fchmod(new, Mode::from_raw_mode(mode))?;
    if matches!(owner, Owner::Keep) {
        copy_labels(original, new, false);
    }
    match rustix::fs::futimens(new, &times(source)) {
        Err(error) if error != Errno::OPNOTSUPP && error != Errno::PERM => Err(error.into()),
        _ => Ok(()),
    }
}

fn copy_labels(from: &File, to: &File, of_users: bool) {
    let Ok(labels) = from.list_xattr() else {
        return;
    };
    for label in labels.filter(|label| label.as_bytes().starts_with(b"user.") == of_users) {
        if let Ok(Some(value)) = from.get_xattr(&label) {
            let _ = to.set_xattr(&label, &value);
        }
    }
}

impl<'a> Hands<'a> {
    pub fn new(
        homes: Vec<PathBuf>,
        control: &'a Control,
        report: &'a mut dyn FnMut(Report),
    ) -> Self {
        Self {
            homes,
            control,
            report,
            items: 0,
            bytes: 0,
            told: None,
            staged: 0,
        }
    }

    pub fn work(&mut self, steps: &[Step]) -> bool {
        let (mut items, mut bytes) = (0, 0);
        for step in steps {
            let (more, size) = self.weight(step).unwrap_or((1, 0));
            items += more;
            bytes += size;
        }
        (self.report)(Report::Total { items, bytes });
        for (index, step) in steps.iter().enumerate() {
            match self.step(step) {
                Ok(()) => (self.report)(Report::Done { step: index }),
                Err(Error::Cancelled) => return true,
                Err(error) => self.failed(place(step), &error),
            }
        }
        false
    }

    fn failed(&mut self, path: &Path, error: &Error) {
        (self.report)(Report::Failed {
            path: path.to_path_buf(),
            reason: error.to_string(),
        });
    }

    fn tell(&mut self, current: &Path) {
        let now = Instant::now();
        if self.told.is_none_or(|told| now - told >= EVERY) {
            self.told = Some(now);
            (self.report)(Report::Progress {
                items: self.items,
                bytes: self.bytes,
                current: current.to_path_buf(),
            });
        }
    }

    fn passed(&mut self, path: &Path) {
        self.items += 1;
        self.tell(path);
    }

    fn weight(&self, step: &Step) -> Result<(u64, u64)> {
        let (path, bytes) = match step {
            Step::Copy { from, .. } => (from, true),
            Step::Delete { path } => (path, false),
            Step::Access { path, access } if access.inside => (path, false),
            Step::Move { from, to, .. } => {
                let (from, to) = (spot(from)?, spot(to)?);
                let device = |spot: &Spot| {
                    rustix::fs::fstat(&spot.folder)
                        .map(|stat| stat.st_dev)
                        .at(&spot.path)
                };
                if device(&from)? == device(&to)? {
                    return Ok((1, 0));
                }
                return self.measure(from.folder.as_fd(), &from.name, true);
            }
            _ => return Ok((1, 0)),
        };
        let spot = spot(path)?;
        self.measure(spot.folder.as_fd(), &spot.name, bytes)
    }

    fn measure(&self, folder: BorrowedFd<'_>, name: &OsStr, sizes: bool) -> Result<(u64, u64)> {
        self.control.check()?;
        let Some(stat) = look(folder, name).at(name)? else {
            return Ok((1, 0));
        };
        let own = if sizes && kind(&stat) == FileType::RegularFile {
            stat.st_size as u64
        } else {
            0
        };
        let mut found = (1, own);
        if is_folder(&stat)
            && let Ok(inner) = open_folder(folder, name)
        {
            for child in names(&inner).unwrap_or_default() {
                let (items, bytes) = self.measure(inner.as_fd(), &child, sizes)?;
                found = (found.0 + items, found.1 + bytes);
            }
        }
        Ok(found)
    }

    fn protect(&self, spot: &Spot, action: &str) -> Result<()> {
        let names: Vec<&str> = spot
            .path
            .components()
            .skip(1)
            .map(|part| part.as_os_str().to_str().unwrap_or("?"))
            .collect();
        let belongs = match names.as_slice() {
            [first] => FIRST_LEVEL.contains(first),
            ["home", _] => true,
            [first, second] => SECOND_LEVEL.contains(&(*first, *second)),
            _ => false,
        };
        if belongs || self.homes.iter().any(|home| home.starts_with(&spot.path)) {
            return Err(invalid(format!(
                "{} is part of the system or a home folder and cannot be {action}",
                spot.path.display()
            )));
        }
        let status = status(&spot.folder, &*spot.name).at(&spot.path)?;
        if is_mount_root(&status) {
            return Err(invalid(format!(
                "{} is a mount point and cannot be {action}",
                spot.path.display()
            )));
        }
        Ok(())
    }

    fn step(&mut self, step: &Step) -> Result<()> {
        self.control.check()?;
        match step {
            Step::Copy { from, to, existing } => self.carry(from, to, *existing, false),
            Step::Move { from, to, existing } => self.carry(from, to, *existing, true),
            Step::Link { target, link } => {
                let spot = spot(link)?;
                rustix::fs::symlinkat(target, &spot.folder, &*spot.name)
                    .map_err(|error| taken(link, error))?;
                self.passed(link);
                Ok(())
            }
            Step::Delete { path } => {
                let spot = spot(path)?;
                self.protect(&spot, "deleted")?;
                if self.remove(spot.folder.as_fd(), &spot.name, path)? {
                    Ok(())
                } else {
                    Err(invalid(format!(
                        "{} was not deleted completely",
                        path.display()
                    )))
                }
            }
            Step::Folder { path } => {
                let spot = spot(path)?;
                rustix::fs::mkdirat(&spot.folder, &*spot.name, Mode::from_raw_mode(0o755))
                    .map_err(|error| taken(path, error))?;
                let new = open_folder(&spot.folder, &spot.name).at(path)?;
                self.settle(&spot, &new, 0o755)
            }
            Step::File { path } => {
                let spot = spot(path)?;
                let new = rustix::fs::openat(
                    &spot.folder,
                    &*spot.name,
                    OFlags::WRONLY
                        | OFlags::CREATE
                        | OFlags::EXCL
                        | OFlags::NOFOLLOW
                        | OFlags::CLOEXEC,
                    Mode::from_raw_mode(0o600),
                )
                .map_err(|error| taken(path, error))?;
                self.settle(&spot, &new, 0o644)
            }
            Step::Access { path, access } => {
                let spot = spot(path)?;
                self.protect(&spot, "changed")?;
                self.access(spot.folder.as_fd(), &spot.name, path, access, true)
            }
        }
    }

    fn settle(&mut self, spot: &Spot, new: &OwnedFd, mode: u32) -> Result<()> {
        let folder = rustix::fs::fstat(&spot.folder).at(&spot.path)?;
        rustix::fs::fchown(
            new,
            Some(Uid::from_raw(folder.st_uid)),
            Some(Gid::from_raw(folder.st_gid)),
        )
        .at(&spot.path)?;
        rustix::fs::fchmod(new, Mode::from_raw_mode(mode)).at(&spot.path)?;
        self.passed(&spot.path);
        Ok(())
    }

    fn carry(&mut self, from: &Path, to: &Path, existing: Existing, moves: bool) -> Result<()> {
        if to.starts_with(from) || from.starts_with(to) {
            return Err(invalid(format!(
                "{} and {} are inside each other",
                from.display(),
                to.display()
            )));
        }
        let (source, target) = (spot(from)?, spot(to)?);
        let Some(stat) = look(&source.folder, &source.name).at(from)? else {
            return Err(Error::Io {
                path: from.to_path_buf(),
                source: io::ErrorKind::NotFound.into(),
            });
        };
        if moves {
            self.protect(&source, "moved")?;
        }
        let owner = if moves {
            Owner::Keep
        } else {
            let folder = rustix::fs::fstat(&target.folder).at(to)?;
            Owner::Of {
                user: folder.st_uid,
                group: folder.st_gid,
            }
        };
        let old = look(&target.folder, &target.name).at(to)?;
        match (existing, old) {
            (_, None) => self.put(&source, &target, &stat, owner, moves),
            (Existing::Refuse, Some(_)) => Err(Error::Exists(to.to_path_buf())),
            (Existing::Merge, Some(old)) => {
                if is_folder(&old) && is_folder(&stat) {
                    self.merge(&source, &target, owner, moves)
                } else {
                    Err(Error::Exists(to.to_path_buf()))
                }
            }
            (Existing::Replace, Some(_)) => {
                self.protect(&target, "replaced")?;
                self.replace(&source, &target, &stat, owner, moves)
            }
        }
    }

    fn hidden(&mut self, suffix: &str) -> OsString {
        self.staged += 1;
        format!(
            ".{}-{}{suffix}",
            rustix::process::getpid().as_raw_nonzero(),
            self.staged
        )
        .into()
    }

    fn replace(
        &mut self,
        source: &Spot,
        target: &Spot,
        stat: &Stat,
        owner: Owner,
        moves: bool,
    ) -> Result<()> {
        let aside = self.hidden(OLD_SUFFIX);
        rename_new(&target.folder, &target.name, &target.folder, &aside).at(&target.path)?;
        let placed = match self.place(source, target, stat, owner, moves) {
            Ok(Placed::Partly) => {
                discard(target.folder.as_fd(), &target.name, &target.path);
                Err(invalid(format!(
                    "{} was not replaced because not everything could be copied",
                    target.path.display()
                )))
            }
            placed => placed,
        };
        if placed.is_err() {
            rename_new(&target.folder, &aside, &target.folder, &target.name).at(&target.path)?;
        }
        let placed = placed?;
        discard(
            target.folder.as_fd(),
            &aside,
            &target.path.with_file_name(&aside),
        );
        self.finish(source, placed, moves)
    }

    fn put(
        &mut self,
        source: &Spot,
        target: &Spot,
        stat: &Stat,
        owner: Owner,
        moves: bool,
    ) -> Result<()> {
        let placed = self.place(source, target, stat, owner, moves)?;
        self.finish(source, placed, moves)
    }

    fn finish(&mut self, source: &Spot, placed: Placed, moves: bool) -> Result<()> {
        match placed {
            Placed::Partly => Err(invalid(format!(
                "{} was not copied completely",
                source.path.display()
            ))),
            Placed::Copied if moves => {
                let items = self.items;
                let removed = self.remove(source.folder.as_fd(), &source.name, &source.path);
                self.items = items;
                removed.map(|_| ())
            }
            _ => Ok(()),
        }
    }

    fn place(
        &mut self,
        source: &Spot,
        target: &Spot,
        stat: &Stat,
        owner: Owner,
        moves: bool,
    ) -> Result<Placed> {
        let path = &target.path;
        if moves {
            match rename_new(&source.folder, &source.name, &target.folder, &target.name) {
                Ok(()) => {
                    self.passed(path);
                    return Ok(Placed::Moved);
                }
                Err(Errno::XDEV) => {}
                Err(error) => return Err(taken(path, error)),
            }
        }
        let staged = self.hidden(PART_SUFFIX);
        let copied = self
            .copy(
                source.folder.as_fd(),
                &source.name,
                target.folder.as_fd(),
                &staged,
                &source.path,
                stat,
                owner,
            )
            .and_then(|complete| {
                rename_new(&target.folder, &staged, &target.folder, &target.name)
                    .map_err(|error| taken(path, error))?;
                Ok(complete)
            });
        match copied {
            Ok(true) => Ok(Placed::Copied),
            Ok(false) => Ok(Placed::Partly),
            Err(error) => {
                discard(
                    target.folder.as_fd(),
                    &staged,
                    &path.with_file_name(&staged),
                );
                Err(error)
            }
        }
    }

    fn merge(&mut self, source: &Spot, target: &Spot, owner: Owner, moves: bool) -> Result<()> {
        let from = open_folder(&source.folder, &source.name).at(&source.path)?;
        let to = open_folder(&target.folder, &target.name).at(&target.path)?;
        self.passed(&source.path);
        for name in names(&from).at(&source.path)? {
            self.control.check()?;
            let inner = |folder: &OwnedFd, spot: &Spot| -> Result<Spot> {
                Ok(Spot {
                    folder: folder.try_clone().at(&spot.path)?,
                    path: spot.path.join(&name),
                    name: name.clone(),
                })
            };
            let (inner_source, inner_target) = (inner(&from, source)?, inner(&to, target)?);
            let Some(stat) = look(&from, &name).at(&inner_source.path)? else {
                continue;
            };
            let done = match look(&to, &name).at(&inner_target.path)? {
                None => self.put(&inner_source, &inner_target, &stat, owner, moves),
                Some(old) if is_folder(&old) && is_folder(&stat) => {
                    self.merge(&inner_source, &inner_target, owner, moves)
                }
                Some(_) => {
                    (self.report)(Report::Stayed {
                        path: inner_target.path.clone(),
                    });
                    continue;
                }
            };
            match done {
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => self.failed(&inner_source.path, &error),
                Ok(()) => {}
            }
        }
        if moves {
            let gone = rustix::fs::unlinkat(&source.folder, &*source.name, AtFlags::REMOVEDIR);
            if !matches!(gone, Ok(()) | Err(Errno::NOTEMPTY)) {
                gone.at(&source.path)?;
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn copy(
        &mut self,
        from: BorrowedFd<'_>,
        name: &OsStr,
        to: BorrowedFd<'_>,
        new: &OsStr,
        path: &Path,
        stat: &Stat,
        owner: Owner,
    ) -> Result<bool> {
        self.control.check()?;
        match kind(stat) {
            FileType::RegularFile => {
                self.copy_file(from, name, to, new, path, owner)?;
                self.passed(path);
                Ok(true)
            }
            FileType::Symlink => {
                let target = rustix::fs::readlinkat(from, name, Vec::new()).at(path)?;
                rustix::fs::symlinkat(&target, to, new).at(path)?;
                let (user, group) = match owner {
                    Owner::Keep => (stat.st_uid, stat.st_gid),
                    Owner::Of { user, group } => (user, group),
                };
                rustix::fs::chownat(
                    to,
                    new,
                    Some(Uid::from_raw(user)),
                    Some(Gid::from_raw(group)),
                    AtFlags::SYMLINK_NOFOLLOW,
                )
                .at(path)?;
                self.passed(path);
                Ok(true)
            }
            FileType::Directory => self.copy_folder(from, name, to, new, path, owner),
            _ => Err(invalid(format!(
                "{} is a device, a pipe or a socket and cannot be copied",
                path.display()
            ))),
        }
    }

    fn copy_folder(
        &mut self,
        from: BorrowedFd<'_>,
        name: &OsStr,
        to: BorrowedFd<'_>,
        new: &OsStr,
        path: &Path,
        owner: Owner,
    ) -> Result<bool> {
        let source = open_folder(from, name).at(path)?;
        let stat = rustix::fs::fstat(&source).at(path)?;
        rustix::fs::mkdirat(to, new, Mode::from_raw_mode(0o700)).at(path)?;
        let target = open_folder(to, new).at(path)?;
        let mut complete = true;
        for child in names(&source).at(path)? {
            let inner = path.join(&child);
            let Some(found) = look(&source, &child).at(&inner)? else {
                continue;
            };
            match self.copy(
                source.as_fd(),
                &child,
                target.as_fd(),
                &child,
                &inner,
                &found,
                owner,
            ) {
                Ok(whole) => complete &= whole,
                Err(error @ Error::Cancelled) => return Err(error),
                Err(error) if is_full(&error) => return Err(error),
                Err(error) => {
                    complete = false;
                    self.failed(&inner, &error);
                }
            }
        }
        let (source, target) = (File::from(source), File::from(target));
        dress(&target, &source, &stat, owner).at(path)?;
        self.passed(path);
        Ok(complete)
    }

    fn copy_file(
        &mut self,
        from: BorrowedFd<'_>,
        name: &OsStr,
        to: BorrowedFd<'_>,
        new: &OsStr,
        path: &Path,
        owner: Owner,
    ) -> Result<()> {
        let source = rustix::fs::openat(
            from,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .at(path)?;
        let stat = rustix::fs::fstat(&source).at(path)?;
        if kind(&stat) != FileType::RegularFile {
            return Err(invalid(format!("{} has changed", path.display())));
        }
        let target = rustix::fs::openat(
            to,
            new,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .at(path)?;
        let (mut source, mut target) = (File::from(source), File::from(target));
        let copied = self.pump(&mut source, &mut target, path).and_then(|()| {
            target.sync_data().at(path)?;
            dress(&target, &source, &stat, owner).at(path)
        });
        if copied.is_err() {
            let _ = rustix::fs::unlinkat(to, new, AtFlags::empty());
        }
        copied
    }

    fn pump(&mut self, source: &mut File, target: &mut File, path: &Path) -> Result<()> {
        let mut buffer = vec![0; 1 << 20];
        loop {
            self.control.check()?;
            match source.read(&mut buffer) {
                Ok(0) => return Ok(()),
                Ok(count) => {
                    target.write_all(&buffer[..count]).at(path)?;
                    self.bytes += count as u64;
                    self.tell(path);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error).at(path),
            }
        }
    }

    fn remove(&mut self, folder: BorrowedFd<'_>, name: &OsStr, path: &Path) -> Result<bool> {
        self.control.check()?;
        let Some(stat) = look(folder, name).at(path)? else {
            return Err(Error::Io {
                path: path.to_path_buf(),
                source: io::ErrorKind::NotFound.into(),
            });
        };
        if !is_folder(&stat) {
            rustix::fs::unlinkat(folder, name, AtFlags::empty()).at(path)?;
            self.passed(path);
            return Ok(true);
        }
        if is_mount_root(&status(folder, name).at(path)?) {
            return Err(invalid(format!(
                "{} is a mount point and cannot be deleted",
                path.display()
            )));
        }
        let inner = open_folder(folder, name).at(path)?;
        let mut complete = true;
        for child in names(&inner).at(path)? {
            let place = path.join(&child);
            match self.remove(inner.as_fd(), &child, &place) {
                Ok(whole) => complete &= whole,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => {
                    complete = false;
                    self.failed(&place, &error);
                }
            }
        }
        if complete {
            rustix::fs::unlinkat(folder, name, AtFlags::REMOVEDIR).at(path)?;
            self.passed(path);
        }
        Ok(complete)
    }

    fn access(
        &mut self,
        folder: BorrowedFd<'_>,
        name: &OsStr,
        path: &Path,
        access: &Access,
        first: bool,
    ) -> Result<()> {
        self.control.check()?;
        let item = rustix::fs::openat(
            folder,
            name,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .at(path)?;
        let stat = rustix::fs::fstat(&item).at(path)?;
        if kind(&stat) == FileType::Symlink {
            return if first {
                Err(invalid(format!(
                    "{} is a link and has no permissions of its own",
                    path.display()
                )))
            } else {
                self.passed(path);
                Ok(())
            };
        }
        let inner = (is_folder(&stat) && access.inside)
            .then(|| open_folder(folder, name))
            .transpose()
            .at(path)?;
        if access.owner.is_some() || access.group.is_some() {
            rustix::fs::chownat(
                &item,
                "",
                access.owner.map(Uid::from_raw),
                access.group.map(Gid::from_raw),
                AtFlags::EMPTY_PATH | AtFlags::SYMLINK_NOFOLLOW,
            )
            .at(path)?;
        }
        let mode = if is_folder(&stat) {
            access.folders
        } else {
            access.files
        };
        if let Some(mode) = mode {
            let own = format!("/proc/self/fd/{}", item.as_raw_fd());
            rustix::fs::chmod(own, Mode::from_raw_mode(mode & 0o7777)).at(path)?;
        }
        self.passed(path);
        let Some(inner) = inner else {
            return Ok(());
        };
        for child in names(&inner).at(path)? {
            let place = path.join(&child);
            match self.access(inner.as_fd(), &child, &place, access, false) {
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => self.failed(&place, &error),
                Ok(()) => {}
            }
        }
        Ok(())
    }
}

fn discard(folder: BorrowedFd<'_>, name: &OsStr, path: &Path) {
    let control = Control::new();
    let mut quiet = |_| {};
    let _ = Hands::new(Vec::new(), &control, &mut quiet).remove(folder, name, path);
}

fn is_full(error: &Error) -> bool {
    matches!(error, Error::Io { source, .. }
        if matches!(source.kind(), io::ErrorKind::StorageFull | io::ErrorKind::ReadOnlyFilesystem))
}

fn taken(path: &Path, error: Errno) -> Error {
    match error {
        Errno::EXIST | Errno::NOTEMPTY => Error::Exists(path.to_path_buf()),
        error => Error::Io {
            path: path.to_path_buf(),
            source: error.into(),
        },
    }
}

fn place(step: &Step) -> &Path {
    match step {
        Step::Copy { from, .. } | Step::Move { from, .. } => from,
        Step::Link { link, .. } => link,
        Step::Delete { path }
        | Step::Folder { path }
        | Step::File { path }
        | Step::Access { path, .. } => path,
    }
}

#[cfg(test)]
#[path = "hands_tests.rs"]
mod tests;
