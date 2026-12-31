pub(crate) mod borders;
mod patch;
mod rings;
mod walk;

pub use patch::{Patch, Question};
pub use rings::{Slice, What, rings};

use crate::{Control, Result};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Counted,
    Closed,
    Apart,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Total {
    pub bytes: u64,
    pub files: u64,
    pub closed: u64,
    pub apart: u64,
}

impl Total {
    fn add(&mut self, other: Self) {
        self.bytes = self.bytes.saturating_add(other.bytes);
        self.files += other.files;
        self.closed += other.closed;
        self.apart += other.apart;
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub name: Box<OsStr>,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Small {
    pub files: u64,
    pub bytes: u64,
}

#[derive(Clone, Debug)]
pub struct Folder {
    pub name: Box<OsStr>,
    pub inner: Vec<u32>,
    pub files: Vec<File>,
    pub small: Small,
    pub total: Total,
    pub state: State,
    parent: u32,
}

impl Folder {
    fn new(name: &OsStr, parent: u32, state: State) -> Self {
        Self {
            name: name.into(),
            inner: Vec::new(),
            files: Vec::new(),
            small: Small::default(),
            total: Total::default(),
            state,
            parent,
        }
    }

    fn shown_state(&self) -> State {
        match self.total {
            total if total.files > 0 || total.bytes > 0 => self.state,
            total if total.closed > 0 => State::Closed,
            total if total.apart > 0 => State::Apart,
            _ => self.state,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub files: u64,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share {
    pub bytes: u64,
    pub state: State,
}

#[derive(Clone, Debug)]
pub struct Scan {
    root: PathBuf,
    folders: Vec<Folder>,
    tidied: usize,
}

impl Scan {
    pub fn of(root: &Path, control: &Control, tell: &(dyn Fn(Progress) + Sync)) -> Result<Self> {
        walk::walk(root, control, tell)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn folder(&self, id: u32) -> &Folder {
        &self.folders[id as usize]
    }

    pub fn above(&self, id: u32) -> Option<u32> {
        (id != 0).then(|| self.folder(id).parent)
    }

    pub fn find(&self, path: &Path) -> Option<u32> {
        let mut at = 0;
        for part in path.strip_prefix(&self.root).ok()? {
            at = self.child(at, part)?;
        }
        Some(at)
    }

    pub fn counted(&self, path: &Path) -> Option<u32> {
        self.find(path)
            .filter(|id| self.folder(*id).state == State::Counted)
    }

    fn child(&self, id: u32, name: &OsStr) -> Option<u32> {
        let mut inner = self.folder(id).inner.iter().copied();
        inner.find(|inner| *self.folder(*inner).name == *name)
    }

    pub fn what(&self, path: &Path) -> Option<What> {
        let (parent, name) = (path.parent()?, path.file_name()?);
        let id = self.find(parent)?;
        if let Some(inner) = self.child(id, name) {
            return Some(What::Folder(inner));
        }
        let at = self
            .folder(id)
            .files
            .iter()
            .position(|file| *file.name == *name)?;
        Some(What::File {
            folder: id,
            at: at as u32,
        })
    }

    pub fn name(&self, what: What) -> Option<&OsStr> {
        match what {
            What::Folder(id) => Some(&self.folder(id).name),
            What::File { folder, at } => Some(&self.folder(folder).files.get(at as usize)?.name),
            What::Rest { .. } => None,
        }
    }

    pub fn path(&self, id: u32) -> PathBuf {
        let mut names = Vec::new();
        let mut at = id;
        while at != 0 {
            let folder = self.folder(at);
            names.push(&folder.name);
            at = folder.parent;
        }
        let mut path = self.root.clone();
        path.extend(names.into_iter().rev().map(|name| Path::new(&**name)));
        path
    }

    pub fn shares(&self, id: u32) -> HashMap<&OsStr, Share> {
        let folder = self.folder(id);
        let files = folder.files.iter().map(|file| {
            let share = Share {
                bytes: file.bytes,
                state: State::Counted,
            };
            (&*file.name, share)
        });
        let inner = folder.inner.iter().map(|id| {
            let folder = self.folder(*id);
            let share = Share {
                bytes: folder.total.bytes,
                state: folder.shown_state(),
            };
            (&*folder.name, share)
        });
        files.chain(inner).collect()
    }

    pub fn largest(&self, id: u32, most: usize) -> Vec<(PathBuf, u64)> {
        let mut heap = BinaryHeap::with_capacity(most + 1);
        let mut waiting = vec![id];
        while let Some(id) = waiting.pop() {
            let folder = self.folder(id);
            for (at, file) in folder.files.iter().enumerate() {
                if file.bytes > 0 {
                    heap.push(Reverse((file.bytes, id, at)));
                    if heap.len() > most {
                        heap.pop();
                    }
                }
            }
            waiting.extend(&folder.inner);
        }
        heap.into_sorted_vec()
            .into_iter()
            .map(|Reverse((bytes, id, at))| {
                (self.path(id).join(&*self.folder(id).files[at].name), bytes)
            })
            .collect()
    }

    fn sum(&mut self, id: u32) {
        let folder = self.folder(id);
        let mut total = Total {
            bytes: folder.files.iter().map(|file| file.bytes).sum(),
            files: folder.files.len() as u64 + folder.small.files,
            closed: u64::from(folder.state == State::Closed),
            apart: u64::from(folder.state == State::Apart),
        };
        total.bytes += folder.small.bytes;
        for inner in &folder.inner {
            total.add(self.folder(*inner).total);
        }
        self.folders[id as usize].total = total;
    }

    fn sum_above(&mut self, id: u32) {
        let mut at = Some(id);
        while let Some(id) = at {
            self.sum(id);
            at = self.above(id);
        }
    }
}

#[cfg(test)]
mod tests;
