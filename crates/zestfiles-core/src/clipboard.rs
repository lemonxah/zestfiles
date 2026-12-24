use crate::Result;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Files {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Contents {
    Files(Files),
    Image {
        extension: &'static str,
        bytes: Vec<u8>,
    },
    Text(String),
}

pub fn encode(files: &Files) -> Vec<(String, Vec<u8>)> {
    let _ = files;
    todo!()
}

pub fn decode_files(offers: &[(String, Vec<u8>)]) -> Option<Files> {
    let _ = offers;
    todo!()
}

pub fn write(files: &Files) -> Result<()> {
    let _ = files;
    todo!()
}

pub fn write_text(text: &str) -> Result<()> {
    let _ = text;
    todo!()
}

pub fn clear() -> Result<()> {
    todo!()
}

pub fn read() -> Result<Option<Contents>> {
    todo!()
}
