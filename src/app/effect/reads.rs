use super::{Env, Runtime, lock};
use crate::app::archives;
use crate::app::inside::MOST;
use crate::app::message::{Loaded, Message, PaneId};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};
use zestfiles_core::preview::media::{self, Media};
use zestfiles_core::{Control, Entry, Error, measure, pictures};

pub type Stamp = (Option<SystemTime>, u64);
pub type Reading = (PathBuf, Stamp, Found);

const SIZE_WORKERS: usize = 2;
const MEDIA_WORKERS: usize = 4;
const FAR_MEDIA_WORKERS: usize = 2;
const FRESH: Duration = Duration::from_secs(60);
const KNOWN_LIMIT: usize = 20_000;

pub fn stamp(entry: &Entry) -> Stamp {
    (entry.modified, entry.size)
}

#[derive(Clone, Debug)]
pub struct Folder {
    pub path: PathBuf,
    pub stamp: Stamp,
    pub again: bool,
}

#[derive(Clone, Debug)]
pub enum Wanted {
    Sizes {
        folders: Vec<Folder>,
        control: Control,
    },
    Media {
        pane: PaneId,
        entries: Vec<Entry>,
        remote: bool,
        control: Control,
    },
    Inside {
        folders: Vec<Entry>,
        limit: u64,
        control: Control,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    Size(Option<u64>),
    Media(Box<Media>),
    Inside(Vec<Entry>),
}

struct Line<T> {
    waiting: VecDeque<T>,
    workers: usize,
}

impl<T> Default for Line<T> {
    fn default() -> Self {
        Self {
            waiting: VecDeque::new(),
            workers: 0,
        }
    }
}

impl<T> Line<T> {
    fn missing(&mut self, limit: usize) -> usize {
        let missing = limit.min(self.waiting.len()).saturating_sub(self.workers);
        self.workers += missing;
        missing
    }

    fn next(line: &Mutex<Self>) -> Option<T> {
        let mut line = lock(line);
        let next = line.waiting.pop_front();
        if next.is_none() {
            line.workers -= 1;
        }
        next
    }
}

struct Picture {
    pane: PaneId,
    entry: Entry,
    control: Control,
}

struct Measured {
    stamp: Stamp,
    size: Option<u64>,
    at: Instant,
}

#[derive(Default)]
pub struct Reads {
    sizes: Mutex<Line<(Folder, Control)>>,
    media: Mutex<Line<Picture>>,
    far_media: Mutex<Line<Picture>>,
    measured: Mutex<HashMap<PathBuf, Measured>>,
    seen: Mutex<HashMap<PathBuf, (Stamp, Media)>>,
    told: AtomicBool,
}

fn keep<T>(known: &Mutex<HashMap<PathBuf, T>>, path: &Path, value: T) {
    let mut known = lock(known);
    if known.len() >= KNOWN_LIMIT {
        known.clear();
    }
    known.insert(path.to_path_buf(), value);
}

impl Reads {
    fn measured(&self, folder: &Folder) -> (Option<Option<u64>>, bool) {
        let known = lock(&self.measured);
        match known.get(&folder.path) {
            Some(known) => {
                let fresh = known.stamp == folder.stamp && known.at.elapsed() < FRESH;
                (Some(known.size), fresh && !folder.again)
            }
            None => (None, false),
        }
    }

    fn measure(&self, folder: Folder, control: &Control) -> Option<Reading> {
        if control.is_cancelled() {
            return None;
        }
        let size = if measure::is_allowed(&folder.path) {
            match measure::folder(&folder.path, control) {
                Ok(size) => Some(size),
                Err(Error::Cancelled) => return None,
                Err(_) => None,
            }
        } else {
            None
        };
        keep(
            &self.measured,
            &folder.path,
            Measured {
                stamp: folder.stamp,
                size,
                at: Instant::now(),
            },
        );
        Some((folder.path, folder.stamp, Found::Size(size)))
    }

    fn read(&self, picture: Picture, env: &Env) -> Option<Reading> {
        let Picture { entry, control, .. } = picture;
        if control.is_cancelled() {
            return None;
        }
        env.outside.visit(&entry.path);
        let stamp = stamp(&entry);
        let media = match media::read(&entry, &control) {
            Err(Error::Cancelled) => return None,
            found => found.unwrap_or_default(),
        };
        keep(&self.seen, &entry.path, (stamp, media.clone()));
        Some((entry.path, stamp, Found::Media(Box::new(media))))
    }
}

fn parted(entries: Vec<Entry>, env: &Env) -> (Vec<Entry>, Vec<Entry>) {
    let paths = entries.iter().map(|entry| entry.path.clone()).collect();
    let near: HashSet<PathBuf> = env.outside.near(paths).into_iter().collect();
    entries
        .into_iter()
        .partition(|entry| near.contains(&entry.path))
}

impl Runtime {
    pub(super) fn read(&self, wanted: Wanted) {
        let mut known: Vec<Reading> = Vec::new();
        match wanted {
            Wanted::Sizes { folders, control } => {
                let mut left = Vec::new();
                for folder in folders {
                    let (size, fresh) = self.reads.measured(&folder);
                    if let Some(size) = size {
                        known.push((folder.path.clone(), folder.stamp, Found::Size(size)));
                    }
                    if !fresh {
                        left.push((folder, control.clone()));
                    }
                }
                self.tell(known);
                let missing = {
                    let mut line = lock(&self.reads.sizes);
                    line.waiting.retain(|(_, control)| !control.is_cancelled());
                    line.waiting.extend(left);
                    line.missing(SIZE_WORKERS)
                };
                for _ in 0..missing {
                    let (reads, emit) = (self.reads.clone(), self.emit.clone());
                    let env = self.env.clone();
                    self.background(move || {
                        while let Some((folder, control)) = Line::next(&reads.sizes) {
                            let place = std::slice::from_ref(&folder.path);
                            let found = match archives::totals(place, &env) {
                                Some(totals) => {
                                    let size = Found::Size(Some(totals.bytes));
                                    Some((folder.path, folder.stamp, size))
                                }
                                None if env.outside.is_remote(&folder.path) => {
                                    Some((folder.path, folder.stamp, Found::Size(None)))
                                }
                                None => reads.measure(folder, &control),
                            };
                            if let Some(found) = found {
                                emit(Message::Loaded(Loaded::Read(vec![found])));
                            }
                        }
                    });
                }
            }
            Wanted::Inside {
                folders,
                limit,
                control,
            } => {
                let (env, emit) = (self.env.clone(), self.emit.clone());
                self.background(move || {
                    let fits = |entry: &Entry| {
                        (1..=limit).contains(&entry.size) && env.thumbnailer.supports(&entry.mime)
                    };
                    let tell = |folder: Entry, found| {
                        let stamp = stamp(&folder);
                        let found = (folder.path, stamp, Found::Inside(found));
                        emit(Message::Loaded(Loaded::Read(vec![found])));
                    };
                    let (near, far) = parted(folders, &env);
                    far.into_iter().for_each(|folder| tell(folder, Vec::new()));
                    for folder in near {
                        let found = pictures::inside(&folder.path, MOST, fits, &control);
                        if control.is_cancelled() {
                            return;
                        }
                        tell(folder, found);
                    }
                });
            }
            Wanted::Media {
                pane,
                entries,
                remote,
                control,
            } => {
                let mut left = Vec::new();
                {
                    let seen = lock(&self.reads.seen);
                    for entry in entries {
                        let stamp = stamp(&entry);
                        match seen.get(&entry.path).filter(|(known, _)| *known == stamp) {
                            Some((_, media)) => {
                                let media = Found::Media(Box::new(media.clone()));
                                known.push((entry.path, stamp, media));
                            }
                            None => left.push(entry),
                        }
                    }
                }
                let (near, mut far) = parted(left, &self.env);
                if !remote {
                    known.extend(far.drain(..).map(|entry| {
                        let stamp = stamp(&entry);
                        (entry.path, stamp, Found::Media(Box::default()))
                    }));
                }
                self.tell(known);
                let picture = |entry| Picture {
                    pane,
                    entry,
                    control: control.clone(),
                };
                let near = near.into_iter().map(picture).collect();
                let far = far.into_iter().map(picture).collect();
                self.read_media(|reads| &reads.media, pane, near, MEDIA_WORKERS);
                self.read_media(|reads| &reads.far_media, pane, far, FAR_MEDIA_WORKERS);
            }
        }
    }

    fn read_media(
        &self,
        line: fn(&Reads) -> &Mutex<Line<Picture>>,
        pane: PaneId,
        pictures: Vec<Picture>,
        workers: usize,
    ) {
        let missing = {
            let mut line = lock(line(&self.reads));
            line.waiting
                .retain(|picture| picture.pane != pane && !picture.control.is_cancelled());
            line.waiting.extend(pictures);
            line.missing(workers)
        };
        for _ in 0..missing {
            let (reads, emit) = (self.reads.clone(), self.emit.clone());
            let env = self.env.clone();
            self.background(move || {
                while let Some(picture) = Line::next(line(&reads)) {
                    if media::needs_program(&picture.entry)
                        && !reads.told.swap(true, Ordering::Relaxed)
                    {
                        emit(Message::Loaded(Loaded::Notice(
                            "Install ffprobe, part of FFmpeg, to see the details of audio and \
                             video"
                                .into(),
                        )));
                    }
                    if let Some(found) = reads.read(picture, &env) {
                        emit(Message::Loaded(Loaded::Read(vec![found])));
                    }
                }
            });
        }
    }

    fn tell(&self, known: Vec<Reading>) {
        if !known.is_empty() {
            (self.emit)(Message::Loaded(Loaded::Read(known)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::tempdir;

    fn folder(path: &Path, again: bool) -> Folder {
        Folder {
            path: path.to_path_buf(),
            stamp: (None, 0),
            again,
        }
    }

    #[test]
    fn a_measured_folder_is_known_until_it_changes() {
        let root = tempdir().unwrap();
        fs::write(root.path().join("a"), "12345").unwrap();
        let reads = Reads::default();
        assert_eq!(reads.measured(&folder(root.path(), false)), (None, false));
        let found = reads.measure(folder(root.path(), false), &Control::new());
        assert_eq!(found.unwrap().2, Found::Size(Some(5)));
        let known = |folder: &Folder| reads.measured(folder);
        assert_eq!(known(&folder(root.path(), false)), (Some(Some(5)), true));
        assert_eq!(known(&folder(root.path(), true)), (Some(Some(5)), false));
        let mut changed = folder(root.path(), false);
        changed.stamp.1 = 9;
        assert_eq!(known(&changed), (Some(Some(5)), false));
    }

    #[test]
    fn a_cancelled_folder_is_neither_reported_nor_kept() {
        let root = tempdir().unwrap();
        let reads = Reads::default();
        let control = Control::new();
        control.cancel();
        assert_eq!(reads.measure(folder(root.path(), false), &control), None);
        assert!(lock(&reads.measured).is_empty());
    }

    #[test]
    fn the_number_of_workers_is_limited() {
        let line = Mutex::new(Line::default());
        lock(&line).waiting.extend([1, 2, 3, 4, 5]);
        assert_eq!(lock(&line).missing(2), 2);
        assert_eq!(lock(&line).missing(2), 0);
        for _ in 0..2 {
            while Line::next(&line).is_some() {}
        }
        lock(&line).waiting.push_back(6);
        assert_eq!(lock(&line).missing(2), 1);
    }
}
