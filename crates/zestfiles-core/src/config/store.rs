use crate::{Error, IoContext, Result};
use std::ffi::OsString;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const LINK_LIMIT: usize = 40;

pub fn resolve(file: &Path) -> Result<PathBuf> {
    let mut path = file.to_path_buf();
    for _ in 0..LINK_LIMIT {
        match fs::read_link(&path) {
            Ok(target) => {
                path = match path.parent() {
                    Some(folder) => folder.join(target),
                    None => target,
                }
            }
            Err(source)
                if matches!(
                    source.kind(),
                    io::ErrorKind::InvalidInput | io::ErrorKind::NotFound
                ) =>
            {
                return Ok(path);
            }
            Err(source) => return Err(source).at(&path),
        }
    }
    Err(Error::Invalid(format!(
        "{}: the link does not lead to a file",
        file.display()
    )))
}

pub fn write_atomic(file: &Path, bytes: &[u8]) -> Result<()> {
    write_if(file, bytes, || true).map(drop)
}

pub fn write_if(file: &Path, bytes: &[u8], unchanged: impl FnOnce() -> bool) -> Result<bool> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let target = resolve(file)?;
    let (Some(folder), Some(name)) = (target.parent(), target.file_name()) else {
        return Err(Error::Invalid(format!(
            "{} is not a file name",
            target.display()
        )));
    };
    let folder = if folder.as_os_str().is_empty() {
        Path::new(".")
    } else {
        folder
    };
    fs::create_dir_all(folder).at(folder)?;
    let mode = match fs::metadata(&target) {
        Ok(metadata) if metadata.is_file() => {
            rustix::fs::access(&target, rustix::fs::Access::WRITE_OK).at(&target)?;
            Some(metadata.permissions().mode() & 0o7777)
        }
        Ok(_) => {
            return Err(Error::Invalid(format!(
                "{} is not a file",
                target.display()
            )));
        }
        Err(source) if source.kind() == io::ErrorKind::NotFound => None,
        Err(source) => return Err(source).at(&target),
    };

    let mut temporary = OsString::from(".");
    temporary.push(name);
    temporary.push(format!(
        ".{}-{}.tmp",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let temporary = folder.join(temporary);
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .at(&temporary)?;
    let written = output
        .write_all(bytes)
        .and_then(|()| match mode {
            Some(mode) => output.set_permissions(Permissions::from_mode(mode)),
            None => Ok(()),
        })
        .and_then(|()| output.sync_all());
    if written.is_ok() && !unchanged() {
        let _ = fs::remove_file(&temporary);
        return Ok(false);
    }
    if let Err(source) = written.and_then(|()| fs::rename(&temporary, &target)) {
        let _ = fs::remove_file(&temporary);
        return Err(source).at(&target);
    }
    if let Ok(folder) = fs::File::open(folder) {
        let _ = folder.sync_all();
    }
    Ok(true)
}
