use crate::{Control, Progress, Result};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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
        todo!()
    }

    pub fn supports_password(self) -> bool {
        matches!(self, Self::Zip | Self::SevenZip)
    }
}

pub fn detect(path: &Path) -> Option<Format> {
    let _ = path;
    todo!()
}

pub fn stem(path: &Path) -> String {
    let _ = path;
    todo!()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub path: String,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub is_dir: bool,
}

pub fn list(path: &Path, password: Option<&str>, control: &Control) -> Result<Vec<Item>> {
    let _ = (path, password, control);
    todo!()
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

pub fn extract(
    path: &Path,
    destination: &Destination,
    password: Option<&str>,
    control: &Control,
    progress: &dyn Fn(&Progress),
) -> Result<Extracted> {
    let _ = (path, destination, password, control, progress);
    todo!()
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
    let _ = (sources, target, compression, control, progress);
    todo!()
}
