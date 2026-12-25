use super::walk::{Contents, Reader};
use super::{Folder, Scan, State};
use crate::{Control, Error, Result};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const KEPT_AGAIN: usize = 50_000;
pub(super) const FEW: usize = 1000;

#[derive(Clone, Debug)]
pub struct Question {
    folder: PathBuf,
    known: HashMap<Box<OsStr>, State>,
}

#[derive(Clone, Debug)]
enum News {
    Gone,
    Closed,
    Whole(Box<Scan>),
    Inside {
        contents: Box<ContentsOf>,
        scans: Vec<(Box<OsStr>, State, Option<Scan>)>,
        left: Vec<Box<OsStr>>,
    },
}

#[derive(Clone, Debug)]
struct ContentsOf {
    files: Vec<super::File>,
    small: super::Small,
}

#[derive(Clone, Debug)]
pub struct Patch {
    folder: PathBuf,
    news: News,
}

impl Patch {
    pub fn whole(scan: Scan) -> Self {
        Self {
            folder: scan.root.clone(),
            news: News::Whole(Box::new(scan)),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }
}

impl Question {
    pub fn answer(self, control: &Control) -> Result<Patch> {
        let news = self.look(control)?;
        control.check()?;
        Ok(Patch {
            folder: self.folder,
            news,
        })
    }

    fn look(&self, control: &Control) -> Result<News> {
        let folder = &self.folder;
        let quiet = |_| {};
        let device = match fs::symlink_metadata(folder) {
            Ok(found) => found.dev(),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(News::Gone),
            Err(_) => return Ok(News::Closed),
        };
        let reader = Reader::new(folder, control, &quiet, KEPT_AGAIN);
        let Contents {
            files,
            small,
            inner,
        } = match reader.read(folder, device) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(News::Gone),
            Err(_) => return Ok(News::Closed),
        };
        let mut left = self.known.clone();
        let mut scans = Vec::new();
        for inner in inner {
            let before = left.remove(&inner.name);
            let same = match inner.state {
                State::Apart => before == Some(State::Apart),
                _ => matches!(before, Some(State::Counted | State::Closed)),
            };
            if same {
                continue;
            }
            let scan = match inner.state {
                State::Counted => match Scan::of(&folder.join(&*inner.name), control, &quiet) {
                    Ok(scan) => Some(scan),
                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                    Err(_) => None,
                },
                _ => None,
            };
            let state = match (inner.state, &scan) {
                (State::Counted, None) => State::Closed,
                (state, _) => state,
            };
            scans.push((inner.name, state, scan));
        }
        Ok(News::Inside {
            contents: Box::new(ContentsOf { files, small }),
            scans,
            left: left.into_keys().collect(),
        })
    }
}

impl Scan {
    pub fn ask(&self, folder: &Path) -> Option<Question> {
        let id = self.find(folder)?;
        if self.folder(id).state == State::Apart {
            return None;
        }
        let known = self.folder(id).inner.iter().map(|id| {
            let folder = self.folder(*id);
            (folder.name.clone(), folder.state)
        });
        Some(Question {
            folder: folder.to_path_buf(),
            known: known.collect(),
        })
    }

    pub fn apply(&mut self, patch: Patch) -> bool {
        let Some(id) = self.find(&patch.folder) else {
            return false;
        };
        match patch.news {
            News::Whole(scan) if id == 0 => {
                *self = *scan;
                return true;
            }
            News::Whole(scan) => self.graft(id, *scan),
            News::Gone if id == 0 => return false,
            News::Gone => {
                let above = self.folder(id).parent;
                self.folders[above as usize]
                    .inner
                    .retain(|inner| *inner != id);
                self.sum_above(above);
                self.tidy();
                return true;
            }
            News::Closed => {
                let folder = &mut self.folders[id as usize];
                *folder = Folder::new(&folder.name, folder.parent, State::Closed);
            }
            News::Inside {
                contents,
                scans,
                left,
            } => {
                let replaced: Vec<u32> = left
                    .iter()
                    .chain(scans.iter().map(|(name, ..)| name))
                    .filter_map(|name| self.child(id, name))
                    .collect();
                let folder = &mut self.folders[id as usize];
                folder.state = State::Counted;
                folder.files = contents.files;
                folder.small = contents.small;
                folder.inner.retain(|inner| !replaced.contains(inner));
                for (name, state, scan) in scans {
                    let new = self.folders.len() as u32;
                    self.folders.push(Folder::new(&name, id, state));
                    self.folders[id as usize].inner.push(new);
                    match scan {
                        Some(scan) => self.graft(new, scan),
                        None => self.sum(new),
                    }
                }
            }
        }
        self.sum_above(id);
        self.tidy();
        true
    }

    fn graft(&mut self, id: u32, scan: Scan) {
        let shift = self.folders.len() as u32 - 1;
        let place = |inner: u32| if inner == 0 { id } else { inner + shift };
        for (at, mut folder) in scan.folders.into_iter().enumerate() {
            for inner in &mut folder.inner {
                *inner = place(*inner);
            }
            if at == 0 {
                let old = &self.folders[id as usize];
                folder.name = old.name.clone();
                folder.parent = old.parent;
                self.folders[id as usize] = folder;
            } else {
                folder.parent = place(folder.parent);
                self.folders.push(folder);
            }
        }
    }

    fn tidy(&mut self) {
        if self.folders.len() < self.tidied * 2 {
            return;
        }
        let mut order = vec![0u32];
        let mut at = 0;
        while at < order.len() {
            order.extend(&self.folders[order[at] as usize].inner);
            at += 1;
        }
        let new: HashMap<u32, u32> = order.iter().copied().zip(0..).collect();
        let folders = order.iter().map(|old| {
            let mut folder = self.folders[*old as usize].clone();
            folder.parent = new.get(&folder.parent).copied().unwrap_or(0);
            for inner in &mut folder.inner {
                *inner = new[inner];
            }
            folder
        });
        self.folders = folders.collect();
        self.tidied = self.folders.len().max(FEW);
    }
}
