use crate::undo::Change;
use crate::{Entry, Result};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Part {
    #[default]
    Name,
    Extension,
    Both,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Case {
    Lower,
    Upper,
    Title,
    Sentence,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Start,
    End,
    At(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateSource {
    Modified,
    Created,
    Now,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rule {
    Replace {
        find: String,
        with: String,
        regex: bool,
        case_sensitive: bool,
    },
    Insert {
        text: String,
        place: Place,
    },
    Remove {
        start: usize,
        count: usize,
    },
    Number {
        start: i64,
        step: i64,
        width: usize,
        place: Place,
        separator: String,
    },
    Date {
        source: DateSource,
        format: String,
        place: Place,
        separator: String,
    },
    Case(Case),
    Template(String),
    Trim,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Problem {
    Invalid(String),
    Duplicate,
    Exists,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preview {
    pub path: PathBuf,
    pub old: String,
    pub new: String,
    pub problem: Option<Problem>,
}

impl Preview {
    pub fn changed(&self) -> bool {
        self.old != self.new
    }
}

pub fn preview(entries: &[Entry], rules: &[Rule], part: Part) -> Result<Vec<Preview>> {
    let _ = (entries, rules, part);
    todo!()
}

pub fn apply(previews: &[Preview]) -> Result<Vec<Change>> {
    let _ = previews;
    todo!()
}
