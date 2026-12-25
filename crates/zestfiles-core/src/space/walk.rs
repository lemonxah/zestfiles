use super::borders::Borders;
use super::patch::FEW;
use super::{File, Folder, Progress, Scan, Small, State};
use crate::properties::is_virtual;
use crate::{Control, Error, IoContext, Result};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, Metadata};
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const WORKERS: usize = 8;
const EVERY: Duration = Duration::from_millis(100);
const BLOCK: u64 = 512;
const FUSE: i64 = 0x6573_5546;
const KEPT: usize = 400_000;
const LARGE: u64 = 1 << 20;

pub(super) struct Inner {
    pub(super) name: Box<OsStr>,
    pub(super) state: State,
    device: u64,
}

#[derive(Default)]
pub(super) struct Contents {
    pub(super) files: Vec<File>,
    pub(super) small: Small,
    pub(super) inner: Vec<Inner>,
}

pub(super) struct Reader<'a> {
    borders: Borders,
    linked: Mutex<HashSet<(u64, u64)>>,
    guesses: bool,
    kept: AtomicUsize,
    most: usize,
    files: AtomicU64,
    bytes: AtomicU64,
    told: Mutex<Instant>,
    tell: &'a (dyn Fn(Progress) + Sync),
    control: &'a Control,
}

struct Line {
    waiting: Vec<(u32, PathBuf, u64)>,
    working: usize,
    folders: Vec<Folder>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<'a> Reader<'a> {
    pub(super) fn new(
        root: &Path,
        control: &'a Control,
        tell: &'a (dyn Fn(Progress) + Sync),
        most: usize,
    ) -> Self {
        let system = rustix::fs::statfs(root).map(|found| found.f_type);
        Self {
            borders: Borders::around(root),
            linked: Mutex::default(),
            guesses: system.is_ok_and(|system| system == FUSE),
            kept: AtomicUsize::new(0),
            most,
            files: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            told: Mutex::new(Instant::now()),
            tell,
            control,
        }
    }

    fn size(&self, metadata: &Metadata) -> u64 {
        match metadata.blocks() {
            0 if self.guesses => metadata.len(),
            blocks => blocks.saturating_mul(BLOCK),
        }
    }

    fn add(&self, contents: &mut Contents, name: &OsStr, bytes: u64) {
        self.files.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        let keeps = bytes >= LARGE || self.kept.load(Ordering::Relaxed) < self.most;
        if bytes > 0 && keeps {
            self.kept.fetch_add(1, Ordering::Relaxed);
            contents.files.push(File {
                name: name.into(),
                bytes,
            });
        } else {
            contents.small.files += 1;
            contents.small.bytes += bytes;
        }
    }

    fn report(&self) {
        let Ok(mut told) = self.told.try_lock() else {
            return;
        };
        if told.elapsed() >= EVERY {
            *told = Instant::now();
            (self.tell)(Progress {
                files: self.files.load(Ordering::Relaxed),
                bytes: self.bytes.load(Ordering::Relaxed),
            });
        }
    }

    pub(super) fn read(&self, folder: &Path, device: u64) -> io::Result<Contents> {
        let mut contents = Contents::default();
        let closed = self.borders.closed_in(folder);
        for item in fs::read_dir(folder)? {
            if self.control.is_cancelled() {
                break;
            }
            let Ok(item) = item else {
                continue;
            };
            let name = item.file_name();
            if closed.is_some_and(|names| names.contains(&name)) {
                contents.inner.push(Inner {
                    name: name.into(),
                    state: State::Apart,
                    device,
                });
                continue;
            }
            let Ok(metadata) = item.metadata() else {
                continue;
            };
            if metadata.is_dir() {
                let near = metadata.dev() == device || self.borders.opens(folder, &name);
                contents.inner.push(Inner {
                    name: name.into(),
                    state: if near { State::Counted } else { State::Apart },
                    device: metadata.dev(),
                });
            } else if metadata.dev() == device {
                let first = metadata.nlink() < 2
                    || lock(&self.linked).insert((metadata.dev(), metadata.ino()));
                let bytes = if first { self.size(&metadata) } else { 0 };
                self.add(&mut contents, &name, bytes);
            }
        }
        contents.files.shrink_to_fit();
        self.report();
        Ok(contents)
    }

    fn work(&self, line: &Mutex<Line>, more: &Condvar) {
        let mut held = lock(line);
        loop {
            let Some((id, path, device)) = held.waiting.pop() else {
                if held.working == 0 {
                    more.notify_all();
                    return;
                }
                held = more.wait(held).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            held.working += 1;
            drop(held);
            let contents = if self.control.check().is_ok() {
                self.read(&path, device)
            } else {
                Ok(Contents::default())
            };
            held = lock(line);
            held.working -= 1;
            match contents {
                Ok(contents) => held.fill(id, &path, contents),
                Err(_) => held.folders[id as usize].state = State::Closed,
            }
            more.notify_all();
        }
    }
}

impl Line {
    fn fill(&mut self, id: u32, path: &Path, contents: Contents) {
        let first = self.folders.len() as u32;
        let count = contents.inner.len() as u32;
        for (at, inner) in (first..).zip(contents.inner) {
            if inner.state == State::Counted {
                self.waiting
                    .push((at, path.join(&*inner.name), inner.device));
            }
            self.folders.push(Folder::new(&inner.name, id, inner.state));
        }
        let folder = &mut self.folders[id as usize];
        folder.inner = (first..first + count).collect();
        folder.files = contents.files;
        folder.small = contents.small;
    }
}

pub(super) fn walk(
    root: &Path,
    control: &Control,
    tell: &(dyn Fn(Progress) + Sync),
) -> Result<Scan> {
    walk_keeping(root, control, tell, KEPT)
}

pub(super) fn walk_keeping(
    root: &Path,
    control: &Control,
    tell: &(dyn Fn(Progress) + Sync),
    most: usize,
) -> Result<Scan> {
    control.check()?;
    if fs::canonicalize(root).is_ok_and(|real| is_virtual(&real)) {
        return Err(Error::Invalid(format!(
            "The files in {} take up no space on a disk",
            root.display()
        )));
    }
    let top = fs::metadata(root).at(root)?;
    let reader = Reader::new(root, control, tell, most);
    let first = reader.read(root, top.dev()).at(root)?;
    let mut line = Line {
        waiting: Vec::new(),
        working: 0,
        folders: vec![Folder::new(
            root.file_name().unwrap_or(root.as_os_str()),
            0,
            State::Counted,
        )],
    };
    line.fill(0, root, first);
    let (line, more) = (Mutex::new(line), Condvar::new());
    let workers = std::thread::available_parallelism().map_or(2, |count| count.get().min(WORKERS));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| reader.work(&line, &more));
        }
    });
    control.check()?;
    let folders = line
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .folders;
    let mut scan = Scan {
        root: root.to_path_buf(),
        tidied: folders.len().max(FEW),
        folders,
    };
    for id in (0..scan.folders.len() as u32).rev() {
        scan.sum(id);
    }
    Ok(scan)
}
