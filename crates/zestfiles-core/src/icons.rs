use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct IconTheme {
    pub name: String,
}

impl IconTheme {
    pub fn load(name: &str) -> Self {
        Self::load_from(name, &[])
    }

    pub fn load_from(name: &str, roots: &[PathBuf]) -> Self {
        let _ = roots;
        Self { name: name.into() }
    }

    pub fn find(&self, names: &[&str], size: u32) -> Option<PathBuf> {
        let _ = (names, size);
        todo!()
    }
}

pub fn system_theme_name() -> String {
    todo!()
}

pub fn installed() -> Vec<String> {
    todo!()
}

pub fn watch_paths(name: &str) -> Vec<PathBuf> {
    let _ = name;
    todo!()
}

pub fn for_folder(path: &Path) -> Vec<String> {
    let _ = path;
    todo!()
}
