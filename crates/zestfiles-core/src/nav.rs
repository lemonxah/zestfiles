use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    Path(PathBuf),
    Trash,
    Recent,
    Network,
    Search { root: PathBuf, query: String },
    Tag(String),
}

impl Location {
    pub fn path(&self) -> Option<&Path> {
        match self {
            Self::Path(path) => Some(path),
            _ => None,
        }
    }

    pub fn parent(&self) -> Option<Location> {
        todo!()
    }

    pub fn title(&self, home: &Path) -> String {
        let _ = home;
        todo!()
    }

    pub fn to_text(&self) -> String {
        todo!()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Location(Location),
    File(PathBuf),
    Remote(String),
    Missing(PathBuf),
}

pub fn parse_input(text: &str, current: &Path, home: &Path) -> Input {
    let _ = (text, current, home);
    todo!()
}

pub fn complete(text: &str, current: &Path, home: &Path) -> Vec<String> {
    let _ = (text, current, home);
    todo!()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub label: String,
    pub path: PathBuf,
}

pub fn crumbs(path: &Path, home: &Path) -> Vec<Crumb> {
    let _ = (path, home);
    todo!()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct History {
    past: Vec<Location>,
    current: Location,
    future: Vec<Location>,
}

impl History {
    pub fn new(current: Location) -> Self {
        Self {
            past: Vec::new(),
            current,
            future: Vec::new(),
        }
    }

    pub fn current(&self) -> &Location {
        &self.current
    }

    pub fn past(&self) -> &[Location] {
        &self.past
    }

    pub fn future(&self) -> &[Location] {
        &self.future
    }

    pub fn visit(&mut self, location: Location) {
        let _ = location;
        todo!()
    }

    pub fn back(&mut self) -> Option<&Location> {
        todo!()
    }

    pub fn forward(&mut self) -> Option<&Location> {
        todo!()
    }
}
