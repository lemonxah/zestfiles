use crate::{Entry, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Action {
    pub name: String,
    pub command: String,
    pub icon: String,
    pub patterns: Vec<String>,
    pub mimes: Vec<String>,
    pub files: bool,
    pub folders: bool,
    pub background: bool,
    pub min: usize,
    pub max: Option<usize>,
    pub submenu: String,
    pub shortcut: String,
    pub terminal: bool,
}

impl Default for Action {
    fn default() -> Self {
        Self {
            name: String::new(),
            command: String::new(),
            icon: String::new(),
            patterns: Vec::new(),
            mimes: Vec::new(),
            files: true,
            folders: true,
            background: false,
            min: 1,
            max: None,
            submenu: String::new(),
            shortcut: String::new(),
            terminal: false,
        }
    }
}

impl Action {
    pub fn applies(&self, selection: &[&Entry]) -> bool {
        let _ = selection;
        todo!()
    }

    pub fn command_line(&self, folder: &Path, selection: &[&Entry]) -> Result<String> {
        let _ = (folder, selection);
        todo!()
    }

    pub fn run(&self, folder: &Path, selection: &[&Entry], terminal: &[String]) -> Result<()> {
        let _ = (folder, selection, terminal);
        todo!()
    }
}

pub fn import_thunar(xml: &str) -> Result<Vec<Action>> {
    let _ = xml;
    todo!()
}
