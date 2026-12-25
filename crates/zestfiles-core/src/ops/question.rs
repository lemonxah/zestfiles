use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    Room {
        folder: PathBuf,
        needed: u64,
        free: u64,
    },
    TooLarge {
        folder: PathBuf,
        files: Vec<(PathBuf, u64)>,
        limit: u64,
        file_system: Option<&'static str>,
    },
    Name {
        path: PathBuf,
        name: String,
        reason: String,
        suggested: String,
        file_system: Option<&'static str>,
        can_stay: bool,
    },
    NoTrash {
        paths: Vec<PathBuf>,
        total: usize,
        again: bool,
    },
    Partial {
        path: PathBuf,
        target: PathBuf,
        items: u64,
        total: u64,
        bytes: u64,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Reply {
    #[default]
    Proceed,
    Skip,
    Rename(String),
    Delete,
    Keep,
    Cancel,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answered {
    pub reply: Reply,
    pub for_all: bool,
}
