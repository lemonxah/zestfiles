use crate::{Control, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Protocol {
    Smb,
    Sftp,
    Nfs,
    Ftp,
    Ftps,
    Dav,
    Davs,
    Afp,
    Mtp,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Fstab,
    Mounted,
    Gvfs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Share {
    pub label: String,
    pub source: String,
    pub path: PathBuf,
    pub protocol: Protocol,
    pub origin: Origin,
    pub mounted: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Server {
    pub name: String,
    pub uri: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Host {
    pub name: String,
    pub uri: String,
    pub protocol: Protocol,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Credentials {
    pub user: String,
    pub domain: String,
    pub password: String,
    pub anonymous: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Support {
    pub protocol: Protocol,
    pub available: bool,
    pub package: &'static str,
}

pub fn shares() -> Vec<Share> {
    todo!()
}

pub fn parse_mounts(mountinfo: &str) -> Vec<Share> {
    let _ = mountinfo;
    todo!()
}

pub fn parse_fstab(fstab: &str) -> Vec<Share> {
    let _ = fstab;
    todo!()
}

pub fn ssh_hosts(config: &str) -> Vec<Host> {
    let _ = config;
    todo!()
}

pub fn discover(control: &Control) -> Result<Vec<Host>> {
    let _ = control;
    todo!()
}

pub fn parse_avahi(text: &str) -> Vec<Host> {
    let _ = text;
    todo!()
}

pub fn support() -> Vec<Support> {
    todo!()
}

pub fn normalise_uri(text: &str) -> Result<String> {
    let _ = text;
    todo!()
}

pub fn connect(uri: &str, credentials: Option<&Credentials>, control: &Control) -> Result<PathBuf> {
    let _ = (uri, credentials, control);
    todo!()
}

pub fn disconnect(share: &Share, control: &Control) -> Result<()> {
    let _ = (share, control);
    todo!()
}

pub fn is_remote(path: &Path) -> bool {
    let _ = path;
    todo!()
}
