use super::browse::{Catalog, Stamp};
use super::pick::{Choice, take_out_on};
use super::{Format, Skipped, Task, names, stage};
use crate::drives::Drives;
use crate::ops::Observer;
use crate::{Control, Error, IoContext, Result};
use std::fs::{self, DirBuilder, File, OpenOptions, Permissions};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

const RUN: &str = "run-";
const LOCK: &str = ".lock";
const PREVIEW_LIMIT: u64 = 8 << 20;
const PREVIEW_READ_LIMIT: u64 = 64 << 20;

static COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub(super) struct Run {
    pub(super) folder: PathBuf,
    lock: PathBuf,
    _held: File,
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = stage::remove_all(&self.folder);
        let _ = fs::remove_file(&self.lock);
    }
}

struct Visit {
    file: PathBuf,
    stamp: Option<Stamp>,
    catalog: Option<Arc<Catalog>>,
    password: Option<String>,
}

struct Ready {
    archive: PathBuf,
    inside: PathBuf,
    stamp: Stamp,
    read_only: bool,
    path: PathBuf,
    state: Option<Tally>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Tally {
    items: usize,
    bytes: u64,
    changed: (i64, i64),
}

fn tally(path: &Path) -> Option<Tally> {
    let mut found = Tally::default();
    let mut waiting = vec![path.to_path_buf()];
    while let Some(path) = waiting.pop() {
        let metadata = fs::symlink_metadata(&path).ok()?;
        found.items += 1;
        found.bytes = found.bytes.wrapping_add(metadata.len());
        found.changed = found.changed.max((metadata.ctime(), metadata.ctime_nsec()));
        if metadata.is_dir() {
            for entry in fs::read_dir(&path).ok()? {
                waiting.push(entry.ok()?.path());
            }
        }
    }
    Some(found)
}

#[derive(Default)]
struct State {
    run: Option<Run>,
    closed: bool,
    visits: Vec<Visit>,
    ready: Vec<Ready>,
}

impl State {
    fn visit(&mut self, file: &Path) -> &mut Visit {
        let index = match self.visits.iter().position(|visit| visit.file == file) {
            Some(index) => index,
            None => {
                self.visits.push(Visit {
                    file: file.to_path_buf(),
                    stamp: None,
                    catalog: None,
                    password: None,
                });
                self.visits.len() - 1
            }
        };
        &mut self.visits[index]
    }

    fn origin(&self, file: &Path) -> Option<(PathBuf, PathBuf)> {
        self.ready
            .iter()
            .find(|ready| ready.path == file)
            .map(|ready| (ready.archive.clone(), ready.inside.clone()))
    }

    fn shown(&self, path: &Path) -> PathBuf {
        let mut shown = path.to_path_buf();
        while let Some(ready) = self
            .ready
            .iter()
            .find(|ready| shown.starts_with(&ready.path))
        {
            let rest = shown.strip_prefix(&ready.path).unwrap_or(Path::new(""));
            let place = ready.archive.join(&ready.inside);
            shown = if rest.as_os_str().is_empty() {
                place
            } else {
                place.join(rest)
            };
        }
        shown
    }

    fn find(&self, path: &Path, itself: bool) -> Option<(PathBuf, PathBuf)> {
        self.visits
            .iter()
            .filter(|visit| visit.catalog.is_some())
            .filter_map(|visit| {
                let shown = self.shown(&visit.file);
                let inside = path
                    .strip_prefix(&shown)
                    .or_else(|_| path.strip_prefix(&visit.file))
                    .ok()?;
                Some((shown.as_os_str().len(), &visit.file, inside))
            })
            .filter(|(_, _, inside)| itself || !inside.as_os_str().is_empty())
            .max_by_key(|(length, _, _)| *length)
            .map(|(_, file, inside)| (file.clone(), inside.to_path_buf()))
    }
}

pub struct Visits {
    folder: PathBuf,
    state: Mutex<State>,
}

impl std::fmt::Debug for Visits {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Visits")
            .field("folder", &self.folder)
            .finish_non_exhaustive()
    }
}

pub(super) fn start_run(folder: &Path) -> Result<Run> {
    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)
        .at(folder)?;
    fs::set_permissions(folder, Permissions::from_mode(0o700)).at(folder)?;
    loop {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let count = COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!("{RUN}{:x}-{now:x}-{count:x}", std::process::id());
        let lock = folder.join(format!("{name}{LOCK}"));
        let held = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&lock)
            .at(&lock)?;
        if held.try_lock().is_err() {
            continue;
        }
        let folder = folder.join(name);
        DirBuilder::new().mode(0o700).create(&folder).at(&folder)?;
        return Ok(Run {
            folder,
            lock,
            _held: held,
        });
    }
}

pub fn sweep(folder: &Path) {
    let Ok(found) = fs::read_dir(folder) else {
        return;
    };
    let names: Vec<String> = found
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.starts_with(RUN))
        .collect();
    for name in &names {
        if let Some(run) = name.strip_suffix(LOCK) {
            let lock = folder.join(name);
            if File::open(&lock).is_ok_and(|file| file.try_lock().is_ok()) {
                let _ = stage::remove_all(&folder.join(run));
                let _ = fs::remove_file(&lock);
            }
        } else if fs::symlink_metadata(folder.join(format!("{name}{LOCK}"))).is_err() {
            let _ = stage::remove_all(&folder.join(name));
        }
    }
}

fn protect(path: &Path) -> Result<()> {
    let mut waiting = vec![path.to_path_buf()];
    while let Some(path) = waiting.pop() {
        let metadata = fs::symlink_metadata(&path).at(&path)?;
        if metadata.is_dir() {
            for entry in fs::read_dir(&path).at(&path)? {
                waiting.push(entry.at(&path)?.path());
            }
        } else if metadata.is_file() {
            fs::set_permissions(&path, Permissions::from_mode(0o400)).at(&path)?;
        }
    }
    Ok(())
}

impl Visits {
    pub fn new(folder: PathBuf) -> Self {
        Self {
            folder,
            state: Mutex::default(),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn catalog(&self, file: &Path, control: &Control) -> Result<Arc<Catalog>> {
        let stamp = Stamp::of(file)?;
        let password = {
            let mut state = self.state();
            let visit = state.visit(file);
            if visit.stamp == Some(stamp)
                && let Some(catalog) = &visit.catalog
            {
                return Ok(catalog.clone());
            }
            visit.password.clone()
        };
        let catalog = Arc::new(Catalog::read(file, password.as_deref(), control)?);
        let mut state = self.state();
        let visit = state.visit(file);
        visit.stamp = Some(stamp);
        visit.catalog = Some(catalog.clone());
        Ok(catalog)
    }

    pub fn known(&self, file: &Path) -> Option<Arc<Catalog>> {
        let state = self.state();
        let visit = state.visits.iter().find(|visit| visit.file == file)?;
        visit.catalog.clone()
    }

    pub fn current(&self, file: &Path) -> Option<Arc<Catalog>> {
        let stamp = Stamp::of(file).ok()?;
        let state = self.state();
        let visit = state.visits.iter().find(|visit| visit.file == file)?;
        visit.catalog.clone().filter(|_| visit.stamp == Some(stamp))
    }

    pub fn password(&self, file: &Path) -> Option<String> {
        let state = self.state();
        let visit = state.visits.iter().find(|visit| visit.file == file)?;
        visit.password.clone()
    }

    pub fn set_password(&self, file: &Path, password: Option<String>) {
        self.state().visit(file).password = password;
    }

    pub fn split(&self, path: &Path) -> Option<(PathBuf, PathBuf)> {
        self.state().find(path, false)
    }

    pub fn folder_at(&self, path: &Path) -> Option<(PathBuf, PathBuf)> {
        self.state().find(path, true)
    }

    pub fn shown(&self, path: &Path) -> PathBuf {
        self.state().shown(path)
    }

    pub fn origin(&self, file: &Path) -> Option<(PathBuf, PathBuf)> {
        self.state().origin(file)
    }

    pub fn keep_only(&self, files: &[&Path]) {
        let mut state = self.state();
        if state.visits.is_empty() {
            return;
        }
        let mut kept: Vec<PathBuf> = files.iter().map(|file| file.to_path_buf()).collect();
        let mut index = 0;
        while let Some(file) = kept.get(index) {
            if let Some((outer, _)) = state.origin(file)
                && !kept.contains(&outer)
            {
                kept.push(outer);
            }
            index += 1;
        }
        state.visits.retain(|visit| kept.contains(&visit.file));
    }

    fn place(&self) -> Result<PathBuf> {
        let mut state = self.state();
        if state.closed {
            return Err(Error::Cancelled);
        }
        if state.run.as_ref().is_none_or(|run| !run.folder.is_dir()) {
            state.run = Some(start_run(&self.folder)?);
            state.ready.clear();
        }
        let run = match &state.run {
            Some(run) => run.folder.clone(),
            None => return Err(Error::Cancelled),
        };
        drop(state);
        let count = COUNTER.fetch_add(1, Ordering::Relaxed);
        let place = run.join(format!("{count:x}"));
        DirBuilder::new().mode(0o700).create(&place).at(&place)?;
        Ok(place)
    }

    pub fn fetch(
        &self,
        choice: &Choice,
        read_only: bool,
        password: Option<&str>,
        control: &Control,
        observer: &dyn Observer,
    ) -> Result<(Vec<PathBuf>, Vec<Skipped>)> {
        let task = Task {
            drives: &Drives::none(),
            replaced: None,
            control,
            observer,
        };
        self.fetch_on(&task, choice, read_only, password)
    }

    pub fn fetch_on(
        &self,
        task: &Task<'_>,
        choice: &Choice,
        read_only: bool,
        password: Option<&str>,
    ) -> Result<(Vec<PathBuf>, Vec<Skipped>)> {
        let stamp = Stamp::of(&choice.archive)?;
        let wanted: Vec<PathBuf> = choice
            .names
            .iter()
            .map(|name| choice.inside.join(name))
            .collect();
        let known: Vec<(PathBuf, Option<Tally>)> = {
            let state = self.state();
            wanted
                .iter()
                .filter_map(|inside| {
                    state.ready.iter().rfind(|ready| {
                        ready.inside == *inside
                            && ready.archive == choice.archive
                            && ready.stamp == stamp
                            && ready.read_only == read_only
                    })
                })
                .map(|ready| (ready.path.clone(), ready.state))
                .collect()
        };
        let known: Vec<PathBuf> = known
            .into_iter()
            .filter(|(path, state)| state.is_some() && tally(path) == *state)
            .map(|(path, _)| path)
            .collect();
        if known.len() == wanted.len() {
            return Ok((known, Vec::new()));
        }
        let place = self.place()?;
        let result = take_out_on(task, choice, &place, password, None).and_then(|unpacked| {
            if unpacked.outcome.cancelled {
                return Err(Error::Cancelled);
            }
            if let Some((_, error)) = unpacked.outcome.failed.into_iter().next() {
                return Err(error);
            }
            if read_only {
                for path in &unpacked.outcome.targets {
                    protect(path)?;
                }
            }
            Ok((unpacked.outcome.targets, unpacked.skipped))
        });
        let (targets, skipped) = match result {
            Ok(done) => done,
            Err(error) => {
                let _ = stage::remove_all(&place);
                return Err(error);
            }
        };
        let states: Vec<Option<Tally>> = targets.iter().map(|path| tally(path)).collect();
        let mut state = self.state();
        for (path, tally) in targets.iter().zip(states) {
            let Some(name) = path.file_name() else {
                continue;
            };
            let name = name.to_string_lossy();
            state.ready.push(Ready {
                archive: choice.archive.clone(),
                inside: choice.inside.join(name.as_ref()),
                stamp,
                read_only,
                path: path.clone(),
                state: tally,
            });
        }
        Ok((targets, skipped))
    }

    pub fn close(&self) {
        let mut state = self.state();
        state.closed = true;
        state.visits.clear();
        state.ready.clear();
        state.run = None;
        super::near::forget();
    }
}

pub fn is_quick(file: &Path, size: u64) -> bool {
    let picks_single_items = matches!(
        names::detect(file),
        Some(Format::Zip | Format::Jar | Format::Iso)
    );
    size <= PREVIEW_LIMIT
        && (picks_single_items
            || fs::metadata(file).is_ok_and(|metadata| metadata.len() <= PREVIEW_READ_LIMIT))
}
