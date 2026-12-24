use crate::Result;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub comment: String,
    pub exec: String,
    pub icon: Option<String>,
    pub terminal: bool,
    pub no_display: bool,
    pub mimes: Vec<String>,
    pub categories: Vec<String>,
    pub file: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub struct Apps {
    pub all: Vec<App>,
    pub defaults: Vec<(String, Vec<String>)>,
    pub added: Vec<(String, Vec<String>)>,
    pub removed: Vec<(String, Vec<String>)>,
}

impl Apps {
    pub fn system() -> Self {
        todo!()
    }

    pub fn load(data_dirs: &[PathBuf], mimeapps: &[PathBuf]) -> Self {
        let _ = (data_dirs, mimeapps);
        todo!()
    }

    pub fn get(&self, id: &str) -> Option<&App> {
        let _ = id;
        todo!()
    }

    pub fn default_for(&self, mime: &str) -> Option<&App> {
        let _ = mime;
        todo!()
    }

    pub fn for_mime(&self, mime: &str) -> Vec<&App> {
        let _ = mime;
        todo!()
    }

    pub fn visible(&self) -> Vec<&App> {
        todo!()
    }
}

pub fn set_default(mimeapps: &Path, mime: &str, id: &str) -> Result<()> {
    let _ = (mimeapps, mime, id);
    todo!()
}

pub fn user_mimeapps() -> PathBuf {
    todo!()
}

pub fn command_lines(
    app: &App,
    files: &[PathBuf],
    terminal: &[String],
) -> Result<Vec<Vec<String>>> {
    let _ = (app, files, terminal);
    todo!()
}

pub fn launch(app: &App, files: &[PathBuf], terminal: &[String]) -> Result<()> {
    let _ = (app, files, terminal);
    todo!()
}

pub fn detect_terminal(configured: &str) -> Vec<String> {
    let _ = configured;
    todo!()
}

pub fn open_terminal(folder: &Path, configured: &str) -> Result<()> {
    let _ = (folder, configured);
    todo!()
}

pub fn run_executable(path: &Path) -> Result<()> {
    let _ = path;
    todo!()
}
