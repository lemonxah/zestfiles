mod browse;
mod create;
mod extract;
mod listing;
mod names;
mod near;
mod pick;
mod room;
mod stage;
#[cfg(test)]
mod tests;
mod tool;
mod visits;
mod zip;

pub use browse::{Catalog, opens_as_folder, split};
pub use pick::{Choice, Unpacked, take_out, take_out_on};
pub use visits::{Visits, is_quick, sweep};

use crate::drives::Drives;
use crate::entry::display_name;
use crate::ops::{Conflict, Decision, Observer, OnFailure, Resolution};
use crate::trash::Trash;
use crate::{Control, Error, Progress, Result};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use tool::Tools;

pub const STAGING_PREFIX: &str = ".zestfiles-";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    Zip,
    SevenZip,
    Tar,
    TarGz,
    TarBz2,
    TarXz,
    TarZst,
    TarLz4,
    Rar,
    Gz,
    Bz2,
    Xz,
    Zst,
    Lz4,
    Iso,
    Deb,
    Rpm,
    Cab,
    Cpio,
    Jar,
}

impl Format {
    pub fn creatable() -> &'static [Format] {
        &[
            Format::Zip,
            Format::SevenZip,
            Format::TarGz,
            Format::TarXz,
            Format::TarZst,
            Format::TarBz2,
            Format::Tar,
        ]
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZip => "7z",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::TarBz2 => "tar.bz2",
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
            Self::TarLz4 => "tar.lz4",
            Self::Rar => "rar",
            Self::Gz => "gz",
            Self::Bz2 => "bz2",
            Self::Xz => "xz",
            Self::Zst => "zst",
            Self::Lz4 => "lz4",
            Self::Iso => "iso",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::Cab => "cab",
            Self::Cpio => "cpio",
            Self::Jar => "jar",
        }
    }

    pub fn supports_password(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZip)
    }

    fn is_tar(self) -> bool {
        matches!(
            self,
            Self::Tar | Self::TarGz | Self::TarBz2 | Self::TarXz | Self::TarZst | Self::TarLz4
        )
    }

    fn is_stream(self) -> bool {
        tool::stream_program(self).is_some()
    }

    fn with_tar(self) -> Self {
        match self {
            Self::Gz => Self::TarGz,
            Self::Bz2 => Self::TarBz2,
            Self::Xz => Self::TarXz,
            Self::Zst => Self::TarZst,
            Self::Lz4 => Self::TarLz4,
            other => other,
        }
    }
}

pub fn detect(path: &Path) -> Option<Format> {
    names::detect(path)
}

pub fn is_named(path: &Path) -> bool {
    names::by_name(path).is_some()
}

pub fn stem(path: &Path) -> String {
    names::stem(path).to_string_lossy().into_owned()
}

pub fn first_volume(path: &Path) -> PathBuf {
    names::first_volume(path)
}

pub fn volumes(first: &Path) -> Result<Vec<PathBuf>> {
    names::volumes(first)
}

fn open(path: &Path, control: &Control) -> Result<(near::Opened, Format)> {
    let path = std::path::absolute(path).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let first = names::first_volume(&path);
    if first != path && !first.is_file() {
        return Err(Error::Invalid(format!(
            "The first part, {}, is missing",
            display_name(&first)
        )));
    }
    listing::readable(&first)?;
    let opened = near::reach(first, control)?;
    let format = identify(&opened, control)?;
    Ok((opened, format))
}

fn identify(path: &Path, control: &Control) -> Result<Format> {
    let named = names::by_name(path).map(|named| named.format);
    let content = names::by_content(path);
    let format = match (named, content) {
        (Some(named), None) => named,
        (Some(Format::Cpio), Some(content)) if content.is_stream() => Format::Cpio,
        (Some(named), Some(content)) if named.is_tar() && content.is_stream() => named,
        (Some(named), Some(content)) if named.is_stream() && content.is_stream() => content,
        (_, Some(content)) if content.is_stream() => {
            if tool::holds_tar(content, path, control)? {
                content.with_tar()
            } else {
                content
            }
        }
        (_, Some(content)) => content,
        (None, None) => {
            return Err(Error::Invalid(format!(
                "{} is not an archive that can be opened",
                display_name(path)
            )));
        }
    };
    Ok(format)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub path: String,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub is_dir: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    pub items: Vec<Item>,
    pub encrypted: bool,
}

fn given(password: Option<&str>) -> Option<&str> {
    password.filter(|password| !password.is_empty())
}

pub fn list(path: &Path, password: Option<&str>, control: &Control) -> Result<Vec<Item>> {
    listing::list(path, &Tools::find(), given(password), control)
}

pub fn inspect(path: &Path, password: Option<&str>, control: &Control) -> Result<Listing> {
    listing::inspect(path, &Tools::find(), given(password), control)
}

#[derive(Clone, Copy)]
pub struct Task<'a> {
    pub drives: &'a Drives,
    pub replaced: Option<&'a Trash>,
    pub control: &'a Control,
    pub observer: &'a dyn Observer,
}

struct Reports<'a>(&'a dyn Fn(&Progress));

impl Observer for Reports<'_> {
    fn progress(&self, progress: &Progress) {
        (self.0)(progress);
    }

    fn conflict(&self, _: &Conflict) -> Decision {
        Decision {
            resolution: Resolution::KeepBoth,
            for_all: true,
        }
    }

    fn failure(&self, _: &Path, _: &Error) -> OnFailure {
        OnFailure::Skip
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    Here,
    OwnFolder,
    Folder(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extracted {
    pub created: Vec<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Skipped {
    pub path: String,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    pub created: Vec<PathBuf>,
    pub skipped: Vec<Skipped>,
}

pub fn extract(
    path: &Path,
    destination: &Destination,
    password: Option<&str>,
    control: &Control,
    progress: &dyn Fn(&Progress),
) -> Result<Extracted> {
    extract_with_report(path, destination, password, control, progress).map(|report| Extracted {
        created: report.created,
    })
}

pub fn extract_with_report(
    path: &Path,
    destination: &Destination,
    password: Option<&str>,
    control: &Control,
    progress: &dyn Fn(&Progress),
) -> Result<Report> {
    extract::extract(
        path,
        destination,
        &Tools::find(),
        given(password),
        control,
        progress,
    )
}

pub fn clear(folder: &Path) {
    let _ = stage::remove_all(folder);
}

pub fn own_folder(path: &Path) -> std::ffi::OsString {
    names::folder_name(path)
}

pub fn extract_on(
    task: &Task<'_>,
    path: &Path,
    destination: &Destination,
    password: Option<&str>,
    known: Option<&Catalog>,
) -> Result<Report> {
    extract::extract_on(
        task,
        path,
        destination,
        &Tools::find(),
        given(password),
        known,
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Compression {
    pub format: Format,
    pub level: Option<u32>,
    pub password: Option<String>,
}

pub fn create(
    sources: &[PathBuf],
    target: &Path,
    compression: &Compression,
    control: &Control,
    progress: &dyn Fn(&Progress),
) -> Result<PathBuf> {
    create::create(
        sources,
        target,
        compression,
        &Tools::find(),
        control,
        progress,
    )
}

pub fn create_on(
    task: &Task<'_>,
    sources: &[PathBuf],
    target: &Path,
    compression: &Compression,
) -> Result<PathBuf> {
    create::create_on(task, sources, target, compression, &Tools::find())
}
