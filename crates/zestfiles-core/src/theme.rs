use crate::Result;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub [u8; 4]);

impl Rgba {
    pub const fn hex(value: u32) -> Self {
        Self([(value >> 16) as u8, (value >> 8) as u8, value as u8, 255])
    }

    pub fn parse(text: &str) -> Option<Self> {
        let _ = text;
        todo!()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub name: String,
    pub background: Rgba,
    pub sidebar: Rgba,
    pub toolbar: Rgba,
    pub surface: Rgba,
    pub surface_raised: Rgba,
    pub text: Rgba,
    pub text_muted: Rgba,
    pub accent: Rgba,
    pub accent_text: Rgba,
    pub selection: Rgba,
    pub selection_text: Rgba,
    pub hover: Rgba,
    pub border: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub danger: Rgba,
    pub shadow: Rgba,
    pub radius: f32,
}

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

impl Theme {
    pub fn dark() -> Self {
        Self {
            name: "dark".into(),
            background: Rgba::hex(0x121216),
            sidebar: Rgba::hex(0x18181d),
            toolbar: Rgba::hex(0x18181d),
            surface: Rgba::hex(0x1e1e26),
            surface_raised: Rgba::hex(0x282832),
            text: Rgba::hex(0xe4e4e8),
            text_muted: Rgba::hex(0x9a9aac),
            accent: Rgba::hex(0x6aa4f5),
            accent_text: Rgba::hex(0x0c1526),
            selection: Rgba::hex(0x2c4266),
            selection_text: Rgba::hex(0xf6f6fa),
            hover: Rgba::hex(0x24242d),
            border: Rgba::hex(0x30303b),
            success: Rgba::hex(0x8ccf6e),
            warning: Rgba::hex(0xf0c45f),
            danger: Rgba::hex(0xf05f6a),
            shadow: Rgba([0, 0, 0, 120]),
            radius: 8.0,
        }
    }

    pub fn light() -> Self {
        Self {
            name: "light".into(),
            background: Rgba::hex(0xfcfcfe),
            sidebar: Rgba::hex(0xf0f0f5),
            toolbar: Rgba::hex(0xf0f0f5),
            surface: Rgba::hex(0xffffff),
            surface_raised: Rgba::hex(0xffffff),
            text: Rgba::hex(0x1c1c22),
            text_muted: Rgba::hex(0x636372),
            accent: Rgba::hex(0x2f6fd0),
            accent_text: Rgba::hex(0xffffff),
            selection: Rgba::hex(0xcfe0fb),
            selection_text: Rgba::hex(0x10233f),
            hover: Rgba::hex(0xe9e9f0),
            border: Rgba::hex(0xd8d8e2),
            success: Rgba::hex(0x2f8a3c),
            warning: Rgba::hex(0x9a6700),
            danger: Rgba::hex(0xc4313d),
            shadow: Rgba([0, 0, 0, 50]),
            radius: 8.0,
        }
    }
}

pub fn folder() -> PathBuf {
    crate::places::config_dir().join("zestfiles/themes")
}

pub fn parse(name: &str, text: &str) -> Result<Theme> {
    let _ = (name, text);
    todo!()
}

pub fn load(name: &str, folder: &Path) -> Result<Theme> {
    let _ = (name, folder);
    todo!()
}

pub fn available(folder: &Path) -> Vec<String> {
    let _ = folder;
    todo!()
}
