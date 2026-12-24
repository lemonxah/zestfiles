use crate::{Control, Result};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Internal,
    Removable,
    Optical,
    Encrypted,
    Phone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub node: PathBuf,
    pub parent: Option<PathBuf>,
    pub label: String,
    pub file_system: String,
    pub size: u64,
    pub mount: Option<PathBuf>,
    pub kind: DeviceKind,
    pub ejectable: bool,
    pub locked: bool,
    pub system: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub total: u64,
    pub free: u64,
    pub available: u64,
}

impl Usage {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.used() as f64 / self.total as f64) as f32
        }
    }
}

pub fn list(control: &Control) -> Result<Vec<Device>> {
    let _ = control;
    todo!()
}

pub fn parse_lsblk(json: &str) -> Result<Vec<Device>> {
    let _ = json;
    todo!()
}

pub fn usage(path: &Path) -> Result<Usage> {
    let _ = path;
    todo!()
}

pub fn mount(device: &Device, control: &Control) -> Result<PathBuf> {
    let _ = (device, control);
    todo!()
}

pub fn unmount(device: &Device, control: &Control) -> Result<()> {
    let _ = (device, control);
    todo!()
}

pub fn eject(device: &Device, control: &Control) -> Result<()> {
    let _ = (device, control);
    todo!()
}

pub fn unlock(device: &Device, passphrase: &str, control: &Control) -> Result<PathBuf> {
    let _ = (device, passphrase, control);
    todo!()
}
