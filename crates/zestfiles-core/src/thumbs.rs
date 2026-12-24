use crate::{Control, Entry, Result};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Size {
    Normal,
    Large,
    XLarge,
    XxLarge,
}

impl Size {
    pub fn for_pixels(pixels: u32) -> Self {
        match pixels {
            0..=128 => Self::Normal,
            129..=256 => Self::Large,
            257..=512 => Self::XLarge,
            _ => Self::XxLarge,
        }
    }

    pub fn pixels(self) -> u32 {
        match self {
            Self::Normal => 128,
            Self::Large => 256,
            Self::XLarge => 512,
            Self::XxLarge => 1024,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Thumbnailer {
    pub cache: PathBuf,
    pub programs: Vec<Program>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub exec: String,
    pub mimes: Vec<String>,
}

impl Thumbnailer {
    pub fn system() -> Self {
        todo!()
    }

    pub fn supports(&self, mime: &str) -> bool {
        let _ = mime;
        todo!()
    }

    pub fn cached(&self, entry: &Entry, size: Size) -> Option<PathBuf> {
        let _ = (entry, size);
        todo!()
    }

    pub fn create(&self, entry: &Entry, size: Size, control: &Control) -> Result<PathBuf> {
        let _ = (entry, size, control);
        todo!()
    }
}
