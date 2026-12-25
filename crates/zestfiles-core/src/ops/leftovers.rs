use super::engine::Engine;
use super::files::{OLD, PART, RENAMED, lstat, relocated};
use super::names::{NAME_LIMIT, exists, free, name_of};
use super::{Observer, Outcome, Transfer};
use crate::archive::STAGING_PREFIX;
use crate::{Control, Error, IoContext, Result, network};
use rustix::fs::{FlockOperation, Mode, OFlags};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::fs::File;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

const ATTEMPTS: usize = 5;
const OWNER_ATTEMPTS: usize = 50;
const PAUSE: Duration = Duration::from_millis(10);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leftover {
    pub path: PathBuf,
    pub original: Option<PathBuf>,
    pub must_return: bool,
}

pub(crate) fn hold(path: &Path) -> Option<File> {
    lock(path, OWNER_ATTEMPTS).ok().flatten()
}

pub(crate) fn reserve(path: &Path) -> Result<Option<File>> {
    lock(path, ATTEMPTS).map_err(|_| in_use(path))
}

fn in_use(path: &Path) -> Error {
    Error::Invalid(format!(
        "{} is in use by another task",
        super::names::label(path)
    ))
}

struct Busy;

fn lock(path: &Path, attempts: usize) -> std::result::Result<Option<File>, Busy> {
    let Some(file) = opened(path) else {
        return Ok(None);
    };
    for attempt in 0..attempts {
        match rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(Some(file)),
            Err(Errno::WOULDBLOCK) if attempt + 1 < attempts => std::thread::sleep(PAUSE),
            Err(Errno::WOULDBLOCK) => return Err(Busy),
            Err(_) => return Ok(None),
        }
    }
    Err(Busy)
}

fn opened(path: &Path) -> Option<File> {
    let kind = lstat(path).ok()?;
    if !kind.is_file() && !kind.is_dir() || kind.is_file() && network::is_gvfs(path) {
        return None;
    }
    let file = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    );
    file.ok().map(File::from)
}

fn is_staging(name: &str) -> bool {
    let Some(rest) = name.strip_prefix(STAGING_PREFIX) else {
        return false;
    };
    let numbers: Vec<&str> = rest.split('-').collect();
    numbers.len() == 3
        && numbers
            .iter()
            .all(|number| u64::from_str_radix(number, 16).is_ok())
}

fn without_number(name: &[u8]) -> Option<&OsStr> {
    let digits = name
        .iter()
        .rev()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let rest = name[..name.len() - digits].strip_suffix(b".")?;
    (digits > 0 && !rest.is_empty()).then(|| OsStr::from_bytes(rest))
}

fn is_folder(path: &Path) -> bool {
    lstat(path).is_ok_and(|found| found.is_dir())
}

fn named(path: &Path) -> Option<Leftover> {
    let name = path.file_name()?;
    let folder = path.parent()?;
    let known = |original, must_return| {
        Some(Leftover {
            path: path.to_path_buf(),
            original,
            must_return,
        })
    };
    if name.to_str().is_some_and(is_staging) {
        return known(None, false).filter(|_| is_folder(&path.join("files")));
    }
    let bytes = name.as_bytes().strip_prefix(b".")?;
    let original = |suffix: &str| {
        bytes
            .strip_suffix(suffix.as_bytes())
            .filter(|original| !original.is_empty())
            .map(|original| folder.join(OsStr::from_bytes(original)))
    };
    if let Some(original) = original(PART) {
        return known(Some(original), false);
    }
    if let Some(original) = original(RENAMED) {
        return known(Some(original), true);
    }
    let original = original(OLD)?;
    let must_return = !exists(&original);
    let other = without_number(original.file_name()?.as_bytes());
    let unclear = name.len() >= NAME_LIMIT
        || !must_return && other.is_some_and(|other| !exists(&folder.join(other)));
    if unclear {
        return None;
    }
    known(Some(original), must_return)
}

pub fn is_leftover_name(path: &Path) -> bool {
    named(path).is_some()
}

pub(crate) fn is_being_written(path: &Path) -> bool {
    is_leftover_name(path) && reserve(path).is_err()
}

pub fn leftover(path: &Path) -> Option<Leftover> {
    let found = named(path)?;
    reserve(path).ok().flatten()?;
    Some(found)
}

fn claimed(path: &Path) -> Result<(Leftover, File)> {
    lstat(path).at(path)?;
    named(path)
        .and_then(|found| Some((found, reserve(path).ok().flatten()?)))
        .ok_or_else(|| in_use(path))
}

pub fn clear_leftovers(
    paths: &[PathBuf],
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    let mut engine = Engine::new(Transfer::Copy, control, observer);
    engine.delete_with(paths, |path| {
        let (found, lock) = claimed(path)?;
        if found.must_return {
            return Err(Error::Invalid(format!(
                "{} is the only copy of a replaced item",
                super::names::label(path)
            )));
        }
        Ok(lock)
    })?;
    Ok(engine.outcome)
}

pub fn put_back(path: &Path) -> Result<PathBuf> {
    let (found, _lock) = claimed(path)?;
    let original = found
        .original
        .filter(|_| found.must_return)
        .ok_or_else(|| Error::Invalid("There is nothing to put back".into()))?;
    let folder = original.parent().unwrap_or(Path::new("/"));
    let is_folder = lstat(path).at(path)?.is_dir();
    let original = folder.join(free(folder, name_of(&original)?, is_folder));
    relocated(path, &original)?;
    Ok(original)
}
