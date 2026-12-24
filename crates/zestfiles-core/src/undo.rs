use crate::trash::TrashItem;
use crate::{Control, Result};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Created(PathBuf),
    Copied { from: PathBuf, to: PathBuf },
    Moved { from: PathBuf, to: PathBuf },
    Linked { target: PathBuf, link: PathBuf },
    Trashed(TrashItem),
    Restored(TrashItem),
    Mode { path: PathBuf, old: u32, new: u32 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub label: String,
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, Default)]
pub struct Journal {
    done: Vec<Record>,
    undone: Vec<Record>,
}

impl Journal {
    pub fn push(&mut self, record: Record) {
        let _ = record;
        todo!()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.done.last().map(|record| record.label.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.undone.last().map(|record| record.label.as_str())
    }

    pub fn take_undo(&mut self) -> Option<Record> {
        self.done.pop()
    }

    pub fn take_redo(&mut self) -> Option<Record> {
        self.undone.pop()
    }

    pub fn finish_undo(&mut self, record: Record) {
        self.undone.push(record);
    }

    pub fn finish_redo(&mut self, record: Record) {
        self.done.push(record);
    }
}

#[derive(Debug)]
pub struct Reverted {
    pub record: Record,
    pub touched: Vec<PathBuf>,
    pub failed: Vec<String>,
}

pub fn undo(record: Record, control: &Control) -> Result<Reverted> {
    let _ = (record, control);
    todo!()
}

pub fn redo(record: Record, control: &Control) -> Result<Reverted> {
    let _ = (record, control);
    todo!()
}
