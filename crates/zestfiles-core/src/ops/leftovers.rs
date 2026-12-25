use super::engine::Engine;
use super::files::{OLD, PART, lstat, relocated};
use super::names::{NAME_LIMIT, exists};
use super::{Observer, Outcome, Transfer};
use crate::archive::STAGING_PREFIX;
use crate::{Control, Error, IoContext, Result};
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
    lock(path, OWNER_ATTEMPTS)
}

fn lock(path: &Path, attempts: usize) -> Option<File> {
    let kind = lstat(path).ok()?;
    if !kind.is_file() && !kind.is_dir() {
        return None;
    }
    let file = File::from(
        rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()?,
    );
    for attempt in 0..attempts {
        match rustix::fs::flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Some(file),
            Err(Errno::WOULDBLOCK) if attempt + 1 < attempts => std::thread::sleep(PAUSE),
            Err(_) => return None,
        }
    }
    None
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

fn is_numbered(name: &[u8]) -> bool {
    let digits = name
        .iter()
        .rev()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    digits > 0 && name.len() > digits && name[name.len() - digits - 1] == b'.'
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
        return known(None, false);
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
    let original = original(OLD)?;
    let unclear = name.len() >= NAME_LIMIT
        || is_numbered(original.file_name().unwrap_or_default().as_bytes());
    if unclear {
        return None;
    }
    let must_return = !exists(&original);
    known(Some(original), must_return)
}

pub fn is_leftover_name(path: &Path) -> bool {
    named(path).is_some()
}

pub fn leftover(path: &Path) -> Option<Leftover> {
    let found = named(path)?;
    lock(path, ATTEMPTS)?;
    Some(found)
}

fn claimed(path: &Path) -> Result<(Leftover, File)> {
    lstat(path).at(path)?;
    named(path)
        .and_then(|found| Some((found, lock(path, ATTEMPTS)?)))
        .ok_or_else(|| {
            Error::Invalid(format!(
                "{} is in use by another task",
                super::names::label(path)
            ))
        })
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
    relocated(path, &original)?;
    Ok(original)
}
