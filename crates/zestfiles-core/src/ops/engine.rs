mod checks;
mod flush;
mod resume;
mod trashing;

use super::files::{self, Method, OLD, PART, Part, explain, explain_new, found, lstat};
use super::names::{self, exists, hidden, label, name_of};
use super::windows;
use super::{Conflict, Decision, Missing, Observer, OnFailure, Outcome, Resolution, Transfer};
use crate::drives::Drives;
use crate::trash::Trash;
use crate::undo::Change;
use crate::{Control, Error, IoContext, Progress, Result, entry};
use checks::{Checks, Naming, forbidden};
use resume::Resume;
use rustix::fs::{Access, AtFlags, CWD, FileType, Mode, OFlags};
use rustix::io::Errno;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File, Metadata, OpenOptions, Permissions};
use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{
    DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const REPORT_EVERY: Duration = Duration::from_millis(50);

pub(crate) struct Quiet;

impl Observer for Quiet {
    fn progress(&self, _: &Progress) {}

    fn conflict(&self, _: &Conflict) -> Decision {
        Decision {
            resolution: Resolution::Cancel,
            for_all: false,
        }
    }

    fn failure(&self, _: &Path, _: &Error) -> OnFailure {
        OnFailure::Cancel
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Weight {
    items: u64,
    bytes: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Folders,
    Files,
    Mixed,
}

#[derive(Default)]
struct Rules {
    folders: Option<Resolution>,
    files: Option<Resolution>,
    mixed: Option<Resolution>,
}

impl Rules {
    fn of(&mut self, class: Class) -> &mut Option<Resolution> {
        match class {
            Class::Folders => &mut self.folders,
            Class::Files => &mut self.files,
            Class::Mixed => &mut self.mixed,
        }
    }
}

enum Choice {
    Skip,
    Replace,
    Merge { older: bool },
    Automatic,
    Named(OsString),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
}

impl Stamp {
    fn of(metadata: &Metadata) -> Self {
        Self {
            device: metadata.dev(),
            inode: metadata.ino(),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
        }
    }
}

fn is_still(seen: &Metadata, now: &Metadata) -> bool {
    let (before, after) = (Stamp::of(seen), Stamp::of(now));
    files::same_file(seen, now) && seen.created().ok() == now.created().ok()
        || seen.file_type() == now.file_type()
            && (before.size, before.modified) == (after.size, after.modified)
}

fn folded(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

struct Node {
    name: OsString,
    placed: OsString,
    stamp: Stamp,
    children: Option<Vec<Node>>,
    whole: bool,
}

enum Swept {
    Gone,
    Renamed(Vec<Change>),
    Left(Vec<Change>),
}

pub(crate) struct Engine<'a> {
    kind: Transfer,
    control: &'a Control,
    observer: &'a dyn Observer,
    strict: bool,
    renames: bool,
    method: Method,
    remote: bool,
    skip_failures: bool,
    stopping: bool,
    rules: Rules,
    own_rules: Rules,
    brought: HashSet<String>,
    filled: HashSet<String>,
    sources: Vec<PathBuf>,
    home: Option<PathBuf>,
    merging: usize,
    older: usize,
    scanned: bool,
    progress: Progress,
    base: Weight,
    weight: Weight,
    sent: Instant,
    every: Duration,
    links: HashMap<(u64, u64), PathBuf>,
    building: Option<(u64, u64)>,
    drives: Drives,
    trash: Option<Trash>,
    checks: Checks,
    resume: Resume,
    pub(crate) outcome: Outcome,
}

impl<'a> Engine<'a> {
    pub(crate) fn new(kind: Transfer, control: &'a Control, observer: &'a dyn Observer) -> Self {
        Self {
            kind,
            control,
            observer,
            strict: false,
            renames: true,
            method: Method::Clone,
            remote: false,
            skip_failures: false,
            stopping: false,
            rules: Rules::default(),
            own_rules: Rules::default(),
            brought: HashSet::new(),
            filled: HashSet::new(),
            sources: Vec::new(),
            home: std::env::home_dir(),
            merging: 0,
            older: 0,
            scanned: false,
            progress: Progress::default(),
            base: Weight::default(),
            weight: Weight::default(),
            sent: Instant::now(),
            every: REPORT_EVERY,
            links: HashMap::new(),
            building: None,
            drives: Drives::none(),
            trash: None,
            checks: Checks::default(),
            resume: Resume::default(),
            outcome: Outcome::default(),
        }
    }

    pub(crate) fn on(mut self, drives: &Drives) -> Self {
        self.drives = drives.clone();
        self
    }

    pub(crate) fn keeping(mut self, trash: Option<&Trash>) -> Self {
        self.trash = trash.cloned();
        self
    }

    pub(crate) fn strict(kind: Transfer, control: &'a Control) -> Self {
        let mut engine = Self::new(kind, control, &Quiet);
        engine.strict = true;
        engine
    }

    #[cfg(test)]
    pub(crate) fn at_home(mut self, home: &Path) -> Self {
        self.home = Some(home.to_path_buf());
        self
    }

    #[cfg(test)]
    pub(crate) fn without_renames(mut self) -> Self {
        self.renames = false;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_method(mut self, method: Method) -> Self {
        self.method = method;
        self
    }

    #[cfg(test)]
    pub(crate) fn reporting_always(mut self) -> Self {
        self.every = Duration::ZERO;
        self
    }

    fn moving(&self) -> bool {
        self.kind == Transfer::Move
    }

    fn send(&mut self, force: bool) {
        if force || self.sent.elapsed() >= self.every {
            self.observer.progress(&self.progress);
            self.sent = Instant::now();
        }
    }

    fn advance(&mut self, items: u64, bytes: u64) {
        let limit = Weight {
            items: self.base.items + self.weight.items,
            bytes: self.base.bytes + self.weight.bytes,
        };
        self.progress.done_items = (self.progress.done_items + items).min(limit.items);
        self.progress.done_bytes = (self.progress.done_bytes + bytes).min(limit.bytes);
        self.send(false);
    }

    fn enlarge(&mut self, extra: Weight) {
        self.weight.items += extra.items;
        self.weight.bytes += extra.bytes;
        self.progress.total_items += extra.items;
        self.progress.total_bytes += extra.bytes;
    }

    fn show(&mut self, name: &OsStr) {
        self.progress.current.clear();
        self.progress.current.push_str(&name.to_string_lossy());
    }

    fn measure(&mut self, path: &Path) -> Result<Weight> {
        let mut weight = Weight::default();
        let mut waiting = vec![path.to_path_buf()];
        while let Some(path) = waiting.pop() {
            self.control.check()?;
            weight.items += 1;
            let Ok(metadata) = lstat(&path) else {
                continue;
            };
            if metadata.is_file() {
                weight.bytes += metadata.len();
                self.count_room(&path, &metadata);
            } else if metadata.is_dir()
                && let Ok(items) = fs::read_dir(&path)
            {
                waiting.extend(items.flatten().map(|item| item.path()));
            }
            self.send(false);
        }
        Ok(weight)
    }

    fn weigh_transfer(&mut self, source: &Path, folder: &Path) -> Result<Weight> {
        let light = Weight { items: 1, bytes: 0 };
        let rename = self.moving()
            && self.renames
            && match (source.parent().map(fs::metadata), fs::metadata(folder)) {
                (Some(Ok(parent)), Ok(folder)) => parent.dev() == folder.dev(),
                _ => true,
            };
        let refused = source.file_name().is_none()
            || lstat(source).is_ok_and(|found| found.is_dir()) && files::is_inside(folder, source);
        if rename || refused || self.kind == Transfer::Link {
            return Ok(light);
        }
        let known = self.known_target(source);
        self.checks.compare_with(source, folder, known);
        self.measure(source)
    }

    pub(super) fn run(
        &mut self,
        paths: &[PathBuf],
        weigh: impl Fn(&mut Self, &Path) -> Result<Weight>,
        mut act: impl FnMut(&mut Self, &Path) -> Result<()>,
    ) -> Result<()> {
        let result = self.run_all(paths, weigh, &mut act);
        self.send(true);
        match result {
            Err(Error::Cancelled) if !self.strict => {
                self.outcome.cancelled = true;
                self.note_rest(paths);
                Ok(())
            }
            result => result,
        }
    }

    fn run_all(
        &mut self,
        paths: &[PathBuf],
        weigh: impl Fn(&mut Self, &Path) -> Result<Weight>,
        act: &mut impl FnMut(&mut Self, &Path) -> Result<()>,
    ) -> Result<()> {
        let mut weights = Vec::with_capacity(paths.len());
        for path in paths {
            let weight = weigh(self, path)?;
            self.progress.total_items += weight.items;
            self.progress.total_bytes += weight.bytes;
            weights.push(weight);
        }
        self.send(true);
        self.check_drive()?;
        for (at, (path, weight)) in paths.iter().zip(weights).enumerate() {
            self.resume.at = at;
            self.resume.landing = None;
            self.control.check()?;
            self.weight = weight;
            self.scanned = weight.items > 1 || weight.bytes > 0;
            self.show(path.file_name().unwrap_or_default());
            let failures = self.outcome.failed.len();
            self.guard(path, |engine| act(engine, path))?;
            self.note_failures(path, failures);
            self.base.items += self.weight.items;
            self.base.bytes += self.weight.bytes;
            self.progress.done_items = self.base.items;
            self.progress.done_bytes = self.base.bytes;
            self.send(false);
        }
        Ok(())
    }

    fn guard<T>(
        &mut self,
        path: &Path,
        mut act: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Option<T>> {
        let done = (self.progress.done_items, self.progress.done_bytes);
        let marks = (self.outcome.failed.len(), self.outcome.skipped.len());
        loop {
            let error = match act(self) {
                Ok(value) => return Ok(Some(value)),
                Err(error) if self.strict || matches!(error, Error::Cancelled) => {
                    return Err(error);
                }
                Err(error) => error,
            };
            match self.settle_name(path, &error)? {
                Naming::Again => {
                    (self.progress.done_items, self.progress.done_bytes) = done;
                    continue;
                }
                Naming::Skip => {
                    self.outcome.skipped.push(path.to_path_buf());
                    return Ok(None);
                }
                Naming::Report => {}
            }
            let answer = if self.skip_failures {
                OnFailure::Skip
            } else {
                self.observer.failure(path, &error)
            };
            (self.progress.done_items, self.progress.done_bytes) = done;
            match answer {
                OnFailure::Retry => {
                    self.control.check()?;
                    self.outcome.failed.truncate(marks.0);
                    self.outcome.skipped.truncate(marks.1);
                    continue;
                }
                OnFailure::SkipAll => self.skip_failures = true,
                OnFailure::Skip => {}
                OnFailure::Cancel => {
                    self.outcome.failed.push((path.to_path_buf(), error));
                    return Err(Error::Cancelled);
                }
            }
            self.outcome.failed.push((path.to_path_buf(), error));
            return Ok(None);
        }
    }

    pub(super) fn transfer(&mut self, sources: &[PathBuf], folder: &Path) -> Result<()> {
        self.remote = files::is_remote(folder, self.moving());
        self.resume.active = !self.strict && self.kind != Transfer::Link;
        self.sources = sources.to_vec();
        self.aim(folder);
        self.run(
            sources,
            |engine, source| engine.weigh_transfer(source, folder),
            |engine, source| engine.place(source, folder, false, true).map(drop),
        )?;
        self.finish_writing(folder);
        Ok(())
    }

    pub(super) fn fill_in(&mut self, items: &[Missing], root: &Path, newer: bool) -> Result<()> {
        let folders: HashMap<&Path, &Path> = items
            .iter()
            .map(|item| (item.source.as_path(), item.folder.as_path()))
            .collect();
        let sources: Vec<PathBuf> = items.iter().map(|item| item.source.clone()).collect();
        let folder = |source: &Path| folders.get(source).copied().unwrap_or(root);
        self.remote = files::is_remote(root, false);
        self.sources.clone_from(&sources);
        if newer {
            self.rules.files = Some(Resolution::OverwriteOlder);
        }
        self.aim(root);
        self.run(
            &sources,
            |engine, source| engine.weigh_transfer(source, folder(source)),
            |engine, source| engine.place(source, folder(source), false, true).map(drop),
        )?;
        self.finish_writing(root);
        Ok(())
    }

    pub(super) fn duplicate(&mut self, sources: &[PathBuf]) -> Result<()> {
        let folder = sources
            .first()
            .and_then(|source| source.parent())
            .unwrap_or(Path::new("/"));
        self.aim(folder);
        self.run(
            sources,
            |engine, source| engine.measure(source),
            |engine, source| {
                let folder = source.parent().unwrap_or(Path::new("/"));
                engine.remote = files::is_remote(folder, false);
                engine.place(source, folder, true, true).map(drop)
            },
        )?;
        self.finish_writing(folder);
        Ok(())
    }

    fn verb(&self) -> &'static str {
        match self.kind {
            Transfer::Copy => "copied",
            Transfer::Move => "moved",
            Transfer::Link => "linked",
        }
    }

    fn place(
        &mut self,
        source: &Path,
        folder: &Path,
        mut automatic: bool,
        top: bool,
    ) -> Result<bool> {
        self.control.check()?;
        let metadata = lstat(source).at(source)?;
        let name = name_of(source)?;
        self.show(name);
        if self.checks.leaves_out(&metadata) {
            self.leave_out(source, &metadata);
            return Ok(false);
        }
        if self.moving() {
            let home = self.home.as_deref().filter(|_| top);
            files::protect(source, home, "moved")?;
        }
        let is_folder = metadata.is_dir() && self.kind != Transfer::Link;
        if is_folder && files::is_inside(folder, source) {
            return Err(self.itself_error(source));
        }
        if is_folder && let Some(target) = self.known_target(source).filter(|_| top) {
            return self.merge(source, &metadata, &target, true);
        }
        let mut wanted = self.target_name(source)?;
        loop {
            self.check_target_name(source, &metadata, &wanted)?;
            if automatic {
                wanted = names::free(folder, &wanted, metadata.is_dir());
            }
            let target = folder.join(&wanted);
            let mut replace = None;
            if let Some(existing) = found(&target)? {
                if automatic {
                    continue;
                }
                let parent = source.parent().unwrap_or(Path::new("/"));
                if files::same_file(&metadata, &existing)
                    && wanted == name
                    && files::same_folder(parent, folder)
                {
                    if self.moving() {
                        self.advance(1, 0);
                        if top {
                            self.outcome.targets.push(target);
                        }
                        return Ok(false);
                    }
                    automatic = true;
                    continue;
                }
                if self.is_there((source, &metadata), (&target, &existing)) {
                    self.advance(1, metadata.len());
                    return Ok(false);
                }
                match self.decide(source, &metadata, &target, &existing)? {
                    Choice::Skip => {
                        self.outcome.skipped.push(source.to_path_buf());
                        return Ok(false);
                    }
                    Choice::Merge { older } => {
                        self.older += usize::from(older);
                        let result = self.merge(source, &metadata, &target, top);
                        self.older -= usize::from(older);
                        return result;
                    }
                    Choice::Automatic => {
                        automatic = true;
                        continue;
                    }
                    Choice::Named(name) => {
                        wanted = name;
                        continue;
                    }
                    Choice::Replace => {
                        self.check_replace(source, &target, &existing)?;
                        replace = Some(existing);
                    }
                }
            }
            let delivered = self.deliver(source, &metadata, &target, replace.as_ref());
            self.resume.held = None;
            let gone = match delivered {
                Err(Error::Exists(_)) if automatic => continue,
                result => result?,
            };
            self.bring(&target);
            if top {
                self.resume.landing = is_folder.then(|| target.clone());
                self.outcome.targets.push(target);
            }
            if self.stopping {
                return Err(Error::Cancelled);
            }
            return Ok(gone);
        }
    }

    fn itself_error(&self, source: &Path) -> Error {
        Error::Invalid(format!(
            "The folder {} cannot be {} into itself",
            label(source),
            self.verb()
        ))
    }

    fn check_replace(&self, source: &Path, target: &Path, existing: &Metadata) -> Result<()> {
        if !existing.is_dir() {
            return Ok(());
        }
        files::protect(target, self.home.as_deref(), "replaced")?;
        let waiting = self.sources.iter().skip(self.resume.at + 1);
        let holds = |source: &Path| {
            source
                .parent()
                .is_some_and(|parent| files::is_inside(parent, target))
        };
        if holds(source) || waiting.map(PathBuf::as_path).any(holds) {
            return Err(Error::Invalid(format!(
                "The folder {} cannot be replaced because it contains the item to be {}",
                target.display(),
                self.verb()
            )));
        }
        Ok(())
    }

    fn bring(&mut self, target: &Path) {
        self.brought.insert(folded(target));
        for folder in target.ancestors().skip(1) {
            if !self.filled.insert(folded(folder)) {
                break;
            }
        }
    }

    fn has_brought(&self, target: &Path) -> bool {
        !self.brought.is_empty()
            && (self.filled.contains(&folded(target))
                || target
                    .ancestors()
                    .any(|path| self.brought.contains(&folded(path))))
    }

    fn decide(
        &mut self,
        source: &Path,
        metadata: &Metadata,
        target: &Path,
        existing: &Metadata,
    ) -> Result<Choice> {
        let leaf = !metadata.is_dir() || self.kind == Transfer::Link;
        let target_is_folder = fs::metadata(target).is_ok_and(|target| target.is_dir());
        let class = match (leaf, existing.is_dir(), target_is_folder) {
            (false, _, true) => Class::Folders,
            (true, false, _) => Class::Files,
            _ => Class::Mixed,
        };
        let standing = match class {
            Class::Folders if self.merging > 0 => Some(Resolution::Merge),
            Class::Folders => self.rules.folders.clone(),
            Class::Mixed => self.rules.mixed.clone(),
            Class::Files if self.rules.files.is_none() && self.older > 0 => {
                Some(Resolution::OverwriteOlder)
            }
            Class::Files => self.rules.files.clone(),
        };
        let replaces = match standing {
            Some(Resolution::Overwrite) => true,
            Some(Resolution::OverwriteOlder) => class != Class::Folders,
            _ => false,
        };
        let own = self.has_brought(target);
        let standing = if replaces && own {
            self.own_rules.of(class).clone()
        } else {
            standing
        };
        let resolution = match standing {
            Some(resolution) => resolution,
            None => self.ask(source, metadata, target, (class, own))?,
        };
        Ok(match (resolution, class) {
            (Resolution::Cancel, _) => return Err(Error::Cancelled),
            (Resolution::Skip, _) => Choice::Skip,
            (Resolution::Overwrite, _) => Choice::Replace,
            (Resolution::OverwriteOlder, Class::Folders) => Choice::Merge { older: true },
            (Resolution::OverwriteOlder, _) => {
                let times = |of: &Metadata| (of.mtime(), of.mtime_nsec());
                if times(metadata) > times(existing) {
                    Choice::Replace
                } else {
                    Choice::Skip
                }
            }
            (Resolution::Merge, Class::Folders) => Choice::Merge { older: false },
            (Resolution::Merge, _) => Choice::Skip,
            (Resolution::KeepBoth, _) => Choice::Automatic,
            (Resolution::Rename(name), _) => {
                names::check(&name)?;
                Choice::Named(name.into())
            }
        })
    }

    fn ask(
        &mut self,
        source: &Path,
        metadata: &Metadata,
        target: &Path,
        (class, own): (Class, bool),
    ) -> Result<Resolution> {
        let folder = target.parent().unwrap_or(Path::new("/"));
        let name = names::free(folder, name_of(target)?, metadata.is_dir());
        let conflict = Conflict {
            source: entry::read(source)?,
            target: entry::read(target)?,
            suggested_name: name.to_string_lossy().into_owned(),
            own,
            kept: self.keeps(target),
        };
        let decision = self.observer.conflict(&conflict);
        self.control.check()?;
        let sticky = !matches!(
            decision.resolution,
            Resolution::Rename(_) | Resolution::Cancel
        );
        if decision.for_all && sticky {
            let rules = if own {
                &mut self.own_rules
            } else {
                &mut self.rules
            };
            *rules.of(class) = Some(decision.resolution.clone());
        }
        Ok(decision.resolution)
    }

    fn merge(
        &mut self,
        source: &Path,
        metadata: &Metadata,
        target: &Path,
        top: bool,
    ) -> Result<bool> {
        if files::is_inside(target, source) {
            return Err(self.itself_error(source));
        }
        let names = files::names_in(source).at(source)?;
        if !self.scanned {
            self.enlarge(Weight {
                items: names.len() as u64,
                bytes: 0,
            });
        }
        if top {
            self.outcome.targets.push(target.to_path_buf());
            self.resume.landing = Some(target.to_path_buf());
        }
        self.merging += 1;
        let result = self.merge_children(source, target, &names);
        self.merging -= 1;
        let emptied = result?;
        self.advance(1, 0);
        if self.was_begun(target) {
            files::copy_attributes(source, metadata, target, self.moving());
        }
        if !self.moving() || !emptied {
            return Ok(false);
        }
        let removed = self.guard(source, |_| fs::remove_dir(source).at(source))?;
        if removed.is_some() {
            self.outcome.changes.push(Change::Removed {
                path: source.to_path_buf(),
                mode: metadata.mode() & 0o7777,
            });
        }
        Ok(removed.is_some())
    }

    fn merge_children(&mut self, source: &Path, target: &Path, names: &[OsString]) -> Result<bool> {
        let mut emptied = true;
        for name in names {
            let child = source.join(name);
            let gone = self.guard(&child, |engine| engine.place(&child, target, false, false))?;
            emptied &= gone == Some(true);
        }
        Ok(emptied)
    }

    fn deliver(
        &mut self,
        source: &Path,
        metadata: &Metadata,
        target: &Path,
        replace: Option<&Metadata>,
    ) -> Result<bool> {
        match self.kind {
            Transfer::Link => {
                self.link(source, target, replace)?;
                Ok(false)
            }
            Transfer::Copy => {
                self.begin(source, metadata, target, replace.is_none());
                let built = self.build_part(source, target);
                if Self::is_stopped(&built) {
                    self.keep_stopped(source, target);
                }
                let (part, _) = built?;
                self.install(&part.path, target, replace)?;
                part.keep();
                self.outcome.changes.push(Change::Copied {
                    from: source.to_path_buf(),
                    to: target.to_path_buf(),
                });
                Ok(false)
            }
            Transfer::Move => {
                if self.renames && self.may_rename(source, target, replace) {
                    match self.install(source, target, replace) {
                        Ok(()) => {
                            self.outcome.changes.push(Change::Moved {
                                from: source.to_path_buf(),
                                to: target.to_path_buf(),
                            });
                            self.advance(1, 0);
                            return Ok(true);
                        }
                        Err(error) if files::is_crossing(&error) => {}
                        Err(error) => return Err(error),
                    }
                }
                self.carry(source, metadata, target, replace)
            }
        }
    }

    fn link(&mut self, source: &Path, target: &Path, replace: Option<&Metadata>) -> Result<()> {
        let folder = target.parent().unwrap_or(Path::new("/"));
        let create = |path: &Path| {
            symlink(source, path).map_err(|error| match error.kind() {
                io::ErrorKind::AlreadyExists => Error::Exists(path.to_path_buf()),
                _ => explain_new(folder, &label(target), error),
            })
        };
        if replace.is_some() {
            let path = hidden(folder, name_of(target)?, PART);
            create(&path)?;
            let part = Part::own(path);
            self.install(&part.path, target, replace)?;
            part.keep();
        } else {
            create(target)?;
        }
        self.outcome.changes.push(Change::Linked {
            target: source.to_path_buf(),
            link: target.to_path_buf(),
        });
        self.advance(1, 0);
        Ok(())
    }

    fn carry(
        &mut self,
        source: &Path,
        metadata: &Metadata,
        target: &Path,
        replace: Option<&Metadata>,
    ) -> Result<bool> {
        if let Some(parent) = source.parent() {
            rustix::fs::access(parent, Access::WRITE_OK | Access::EXEC_OK).at(parent)?;
        }
        if !self.scanned {
            let weight = self.measure(source)?;
            self.enlarge(Weight {
                items: weight.items.saturating_sub(1),
                bytes: weight.bytes,
            });
        }
        let folder = target.parent().unwrap_or(Path::new("/"));
        let disk = File::open(folder).ok();
        let (part, node) = self.build_part(source, target)?;
        let disk = disk.or_else(|| {
            let openable = metadata.is_dir() || metadata.is_file();
            openable.then(|| File::open(&part.path).ok()).flatten()
        });
        if let Some(disk) = disk
            && !self.flush(disk, source)?
        {
            return Err(Error::Cancelled);
        }
        self.control.check()?;
        self.install(&part.path, target, replace)?;
        part.keep();
        if let Err(error) = self.settle(folder) {
            self.outcome.changes.push(Change::Copied {
                from: source.to_path_buf(),
                to: target.to_path_buf(),
            });
            return Err(error);
        }
        match self.sweep(&node, source, target)? {
            Swept::Gone => {
                self.outcome.changes.push(Change::Moved {
                    from: source.to_path_buf(),
                    to: target.to_path_buf(),
                });
                Ok(true)
            }
            Swept::Renamed(changes) => {
                self.outcome.changes.extend(changes);
                Ok(true)
            }
            Swept::Left(changes) => {
                self.outcome.changes.extend(changes);
                Ok(false)
            }
        }
    }

    fn install(&mut self, fresh: &Path, target: &Path, replace: Option<&Metadata>) -> Result<()> {
        let old = match replace {
            Some(seen) => found(target)?.map(|old| (seen, old)),
            None => None,
        };
        let Some((seen, old)) = old else {
            return files::relocated(fresh, target);
        };
        if !is_still(seen, &old) {
            return Err(Error::Invalid(format!(
                "{} is not the item any more that was to be replaced",
                label(target)
            )));
        }
        let new = lstat(fresh).at(fresh)?;
        let leaves = !new.is_dir() && !old.is_dir();
        if leaves && files::same_file(&new, &old) {
            return fs::remove_file(fresh).map_err(|error| explain(fresh, error));
        }
        if self.install_over_trashed(fresh, target)? {
            return Ok(());
        }
        if leaves {
            return fs::rename(fresh, target).map_err(|error| explain(fresh, error));
        }
        let folder = target.parent().unwrap_or(Path::new("/"));
        let aside = hidden(folder, name_of(target)?, OLD);
        let _lock = super::hold(target);
        files::relocated(target, &aside)?;
        if let Err(error) = files::relocated(fresh, target) {
            if files::relocate(&aside, target).is_err() {
                return Err(Error::Invalid(format!(
                    "{error}. The old item was kept as {}",
                    aside.display()
                )));
            }
            return Err(error);
        }
        if let Err(error) = remove_tree(&aside, &Control::new()) {
            self.outcome.failed.push((aside, error));
        }
        Ok(())
    }

    fn build_part(&mut self, source: &Path, target: &Path) -> Result<(Part, Node)> {
        self.links.clear();
        self.building = None;
        let folder = target.parent().unwrap_or(Path::new("/"));
        let name = name_of(target)?;
        name.clone_into(&mut self.checks.wanted);
        let mut attempts = 0;
        loop {
            let path = hidden(folder, name, PART);
            self.resume.part = Some(path.clone());
            match self.build(source, &path, folder) {
                Err(Error::Exists(taken)) if taken == path && attempts < 20 => attempts += 1,
                result => return result.map(|node| (Part::own(path), node)),
            }
        }
    }

    fn build(&mut self, source: &Path, target: &Path, folder: &Path) -> Result<Node> {
        self.control.check()?;
        let mut metadata = lstat(source).at(source)?;
        let name = name_of(source)?;
        self.show(name);
        let kind = metadata.file_type();
        let refuse = |what: &str| {
            Err(Error::Invalid(format!(
                "{} is a {what} and cannot be copied",
                label(source)
            )))
        };
        let placed = if target.parent() == Some(folder) {
            self.checks.wanted.clone()
        } else {
            name_of(target)?.to_owned()
        };
        let creation = |error: io::Error| match error.kind() {
            io::ErrorKind::AlreadyExists if target.parent() == Some(folder) => {
                Error::Exists(target.to_path_buf())
            }
            io::ErrorKind::AlreadyExists => Error::Invalid(format!(
                "{} has the same name as another item on the target file system",
                label(source)
            )),
            _ if error.raw_os_error() == Some(Errno::INVAL.raw_os_error()) => {
                match windows::problem(&placed) {
                    Some(reason) => forbidden(source, &placed, reason),
                    None => explain_new(folder, &label(source), error),
                }
            }
            _ => explain_new(folder, &label(source), error),
        };
        let mut children = None;
        let mut whole = true;
        if kind.is_dir() {
            if self.building == Some((metadata.dev(), metadata.ino())) {
                return Err(self.itself_error(source));
            }
            if self.moving() && files::is_mount_root(&files::status(CWD, source).at(source)?) {
                return Err(Error::Invalid(format!(
                    "{} is a mount point and cannot be moved",
                    label(source)
                )));
            }
            let names = files::names_in(source).at(source)?;
            DirBuilder::new()
                .mode(0o700)
                .create(target)
                .map_err(creation)?;
            let part = Part::own(target.to_path_buf());
            if self.building.is_none() {
                self.resume.held = super::hold(target);
                let made = lstat(target).at(target)?;
                self.building = Some((made.dev(), made.ino()));
            }
            let mut nodes = Vec::new();
            for name in names {
                let child = source.join(&name);
                if let Ok(found) = lstat(&child)
                    && self.checks.leaves_out(&found)
                {
                    self.leave_out(&child, &found);
                    whole = false;
                    continue;
                }
                let built = self.guard(&child, |engine| {
                    let name = engine.target_name(&child)?;
                    let found = lstat(&child).at(&child)?;
                    engine.check_target_name(&child, &found, &name)?;
                    engine.build(&child, &target.join(&name), folder)
                });
                if Self::is_stopped(&built) {
                    self.stop_folder(part, source, &metadata, target);
                    return Err(Error::Cancelled);
                }
                match built? {
                    Some(node) if self.moving() => nodes.push(node),
                    Some(_) => {}
                    None => whole = false,
                }
            }
            part.keep();
            children = Some(nodes);
        } else if kind.is_symlink() {
            let points_to = fs::read_link(source).at(source)?;
            symlink(points_to, target).map_err(creation)?;
        } else if kind.is_file() {
            metadata = self.copy_file(source, target, &creation)?;
        } else if kind.is_fifo() {
            rustix::fs::mknodat(CWD, target, FileType::Fifo, Mode::from_raw_mode(0o600), 0)
                .map_err(|error| creation(error.into()))?;
        } else if kind.is_socket() {
            return refuse("socket");
        } else {
            return refuse("device");
        }
        files::copy_attributes(source, &metadata, target, self.moving());
        self.advance(1, 0);
        Ok(Node {
            name: name.to_owned(),
            placed,
            stamp: Stamp::of(&metadata),
            children,
            whole,
        })
    }

    fn copy_file(
        &mut self,
        source: &Path,
        target: &Path,
        creation: &dyn Fn(io::Error) -> Error,
    ) -> Result<Metadata> {
        let (input, metadata) = files::open_source(source)?;
        let key = (metadata.dev(), metadata.ino());
        let linked = self.moving() && metadata.nlink() > 1;
        if linked
            && let Some(first) = self.links.get(&key)
            && fs::hard_link(first, target).is_ok()
        {
            self.advance(0, metadata.len());
            return Ok(metadata);
        }
        let output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(target)
            .map_err(creation)?;
        if self.building.is_none() {
            self.resume.held = super::hold(target);
        }
        let part = Part::own(target.to_path_buf());
        files::copy_data(
            &input,
            &output,
            source,
            self.method,
            self.control,
            &mut |bytes| self.advance(0, bytes),
        )?;
        if self.moving() && output.metadata().at(target)?.len() < metadata.len() {
            return Err(Error::Invalid(format!(
                "{} ended before its size was reached, so the original was kept",
                label(source)
            )));
        }
        if self.remote || self.checks.is_remote() {
            self.drives
                .settle(&output)
                .map_err(|error| explain(source, error))?;
        }
        part.keep();
        if linked {
            self.links.insert(key, target.to_path_buf());
        }
        Ok(metadata)
    }

    fn leave_out(&mut self, source: &Path, metadata: &Metadata) {
        self.outcome.skipped.push(source.to_path_buf());
        self.advance(1, metadata.len());
    }

    fn sweep(&mut self, node: &Node, source: &Path, target: &Path) -> Result<Swept> {
        let copied = || {
            Swept::Left(vec![Change::Copied {
                from: source.to_path_buf(),
                to: target.to_path_buf(),
            }])
        };
        let Some(children) = &node.children else {
            let gone = self.persist(source, |_| {
                let now = lstat(source).at(source)?;
                if Stamp::of(&now) != node.stamp {
                    return Err(Error::Invalid(format!(
                        "{} changed while it was being moved, so the original was kept",
                        label(source)
                    )));
                }
                fs::remove_file(source).at(source)
            })?;
            return Ok(if gone { Swept::Gone } else { copied() });
        };
        let mode = lstat(source).map_or(0o700, |now| now.mode() & 0o7777);
        let locked = mode & 0o300 != 0o300;
        if locked {
            let _ = fs::set_permissions(source, Permissions::from_mode(mode | 0o300));
        }
        let mut gone = node.whole;
        let mut renamed = false;
        let mut changes = vec![Change::Created(target.to_path_buf())];
        for child in children {
            let from = source.join(&child.name);
            let to = target.join(&child.placed);
            match self.sweep(child, &from, &to)? {
                Swept::Gone => {
                    renamed |= child.placed != child.name;
                    changes.push(Change::Moved { from, to });
                }
                Swept::Renamed(rest) => {
                    renamed = true;
                    changes.extend(rest);
                }
                Swept::Left(rest) => {
                    gone = false;
                    changes.extend(rest);
                }
            }
        }
        if gone {
            gone = self.persist(source, |_| fs::remove_dir(source).at(source))?;
        }
        if gone && renamed {
            changes.push(Change::Removed {
                path: source.to_path_buf(),
                mode,
            });
            return Ok(Swept::Renamed(changes));
        }
        if gone {
            return Ok(Swept::Gone);
        }
        if locked {
            let _ = fs::set_permissions(source, Permissions::from_mode(mode));
        }
        Ok(Swept::Left(changes))
    }

    fn persist(&mut self, path: &Path, act: impl FnMut(&mut Self) -> Result<()>) -> Result<bool> {
        if self.stopping {
            return Ok(false);
        }
        match self.guard(path, act) {
            Err(Error::Cancelled) => {
                self.stopping = true;
                Ok(false)
            }
            result => Ok(result?.is_some()),
        }
    }

    pub(super) fn delete(&mut self, paths: &[PathBuf], home: Option<&Path>) -> Result<()> {
        self.run(
            paths,
            |engine, path| {
                let mut weight = Weight { items: 1, bytes: 0 };
                if files::protect(path, home, "deleted").is_ok() {
                    weight.items = engine.measure(path)?.items;
                }
                Ok(weight)
            },
            |engine, path| {
                files::protect(path, home, "deleted")?;
                engine.remove(path).map(drop)
            },
        )
    }

    pub(super) fn delete_with<T>(
        &mut self,
        paths: &[PathBuf],
        claim: impl Fn(&Path) -> Result<T>,
    ) -> Result<()> {
        self.run(
            paths,
            |engine, path| engine.measure(path),
            |engine, path| {
                let _claim = claim(path)?;
                engine.remove(path).map(drop)
            },
        )
    }

    pub(super) fn remove(&mut self, path: &Path) -> Result<bool> {
        let parent = path.parent().unwrap_or(Path::new("/"));
        let folder = rustix::fs::open(
            parent,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .at(parent)?;
        self.remove_in(folder.as_fd(), name_of(path)?, path)
    }

    fn remove_in(&mut self, parent: BorrowedFd<'_>, name: &OsStr, path: &Path) -> Result<bool> {
        self.control.check()?;
        let status = files::status(parent, name).at(path)?;
        if files::is_mount_root(&status) {
            return Err(Error::Invalid(format!(
                "{} is a mount point and cannot be deleted",
                label(path)
            )));
        }
        self.show(name);
        if FileType::from_raw_mode(u32::from(status.stx_mode)) != FileType::Directory {
            rustix::fs::unlinkat(parent, name, AtFlags::empty())
                .map_err(|error| explain(path, error.into()))?;
            self.advance(1, 0);
            return Ok(true);
        }
        let mode = u32::from(status.stx_mode) & 0o7777;
        let locked = mode & 0o700 != 0o700 && files::owned(status.stx_uid);
        let open = || {
            rustix::fs::openat(
                parent,
                name,
                OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            )
        };
        let unlocked = Mode::from_raw_mode(mode | 0o700);
        let folder = match open() {
            Err(Errno::ACCESS) if locked => {
                rustix::fs::chmodat(parent, name, unlocked, AtFlags::empty()).at(path)?;
                open()
            }
            result => result,
        }
        .at(path)?;
        if locked {
            let _ = rustix::fs::fchmod(&folder, unlocked);
        }
        let mut emptied = true;
        for child in listing(&folder).at(path)? {
            let child_path = path.join(&child);
            let gone = self.guard(&child_path, |engine| {
                match engine.remove_in(folder.as_fd(), &child, &child_path) {
                    Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => {
                        Ok(true)
                    }
                    result => result,
                }
            });
            match gone {
                Ok(gone) => emptied &= gone == Some(true),
                Err(error) => {
                    if locked {
                        let _ = rustix::fs::fchmod(&folder, Mode::from_raw_mode(mode));
                    }
                    return Err(error);
                }
            }
        }
        if emptied {
            rustix::fs::unlinkat(parent, name, AtFlags::REMOVEDIR)
                .map_err(|error| explain(path, error.into()))?;
            self.advance(1, 0);
        } else if locked {
            let _ = rustix::fs::fchmod(&folder, Mode::from_raw_mode(mode));
        }
        Ok(emptied)
    }
}

fn listing(folder: impl AsFd) -> rustix::io::Result<Vec<OsString>> {
    let mut names = Vec::new();
    for item in rustix::fs::Dir::read_from(folder)? {
        let item = item?;
        let name = item.file_name().to_bytes();
        if name != b"." && name != b".." {
            names.push(OsStr::from_bytes(name).to_owned());
        }
    }
    names.sort_unstable();
    Ok(names)
}

pub(crate) fn discard(path: &Path) {
    let _ = remove_tree(path, &Control::new());
}

pub(crate) fn remove_tree(path: &Path, control: &Control) -> Result<()> {
    Engine::strict(Transfer::Copy, control)
        .remove(path)
        .map(drop)
}

pub(crate) fn transfer_exact(engine: &mut Engine<'_>, source: &Path, target: &Path) -> Result<()> {
    let metadata = lstat(source).at(source)?;
    let folder = target.parent().unwrap_or(Path::new("/"));
    if exists(target) {
        return Err(Error::Exists(target.to_path_buf()));
    }
    if metadata.is_dir() && files::is_inside(folder, source) {
        return Err(engine.itself_error(source));
    }
    if engine.moving() {
        files::protect(source, None, "moved")?;
    }
    engine.remote = files::is_remote(folder, engine.moving());
    engine.deliver(source, &metadata, target, None).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn a_copy_never_descends_into_its_own_output() {
        let root = tempdir().unwrap();
        let source = root.path().join("source");
        fs::create_dir_all(source.join("sub")).unwrap();
        fs::write(source.join("a"), "a").unwrap();
        let control = Control::new();
        let mut engine = Engine::strict(Transfer::Copy, &control);
        let target = source.join("sub/copy");
        let error = engine.build_part(&source, &target).err().unwrap();
        assert!(error.to_string().ends_with("into itself"), "{error}");
        assert_eq!(files::names_in(&source.join("sub")).unwrap().len(), 0);
    }

    #[test]
    fn names_that_collide_on_the_target_are_reported() {
        let root = tempdir().unwrap();
        let source = root.path().join("a");
        fs::write(&source, "a").unwrap();
        let part = root.path().join("part");
        fs::create_dir(&part).unwrap();
        fs::write(part.join("a"), "first").unwrap();
        let control = Control::new();
        let mut engine = Engine::strict(Transfer::Copy, &control);
        let error = engine
            .build(&source, &part.join("a"), root.path())
            .err()
            .unwrap();
        assert_eq!(
            error.to_string(),
            "a has the same name as another item on the target file system"
        );
        assert_eq!(fs::read(part.join("a")).unwrap(), b"first");
    }

    #[test]
    fn a_taken_part_name_is_replaced_by_another() {
        let root = tempdir().unwrap();
        let source = root.path().join("a");
        fs::write(&source, "a").unwrap();
        fs::write(root.path().join(".b.zestfiles-part"), "other").unwrap();
        let control = Control::new();
        let mut engine = Engine::strict(Transfer::Copy, &control);
        let (part, _) = engine
            .build_part(&source, &root.path().join("b"))
            .ok()
            .unwrap();
        let path = part.path.clone();
        assert_eq!(fs::read(&path).unwrap(), b"a");
        drop(part);
        assert!(!exists(&path));
        assert_eq!(
            fs::read(root.path().join(".b.zestfiles-part")).unwrap(),
            b"other"
        );
    }

    #[test]
    fn a_folder_comes_back_when_its_replacement_cannot_take_its_place() {
        let root = tempdir().unwrap();
        let outer = root.path().join("a");
        let target = outer.join("b/c");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("file"), "old").unwrap();
        let seen = lstat(&target).unwrap();
        let control = Control::new();
        let mut engine = Engine::strict(Transfer::Move, &control);
        assert!(engine.install(&outer, &target, Some(&seen)).is_err());
        assert_eq!(fs::read(target.join("file")).unwrap(), b"old");
        assert_eq!(files::names_in(&outer.join("b")).unwrap(), ["c"]);
    }

    #[test]
    fn brought_items_are_known_on_drives_that_ignore_case() {
        let control = Control::new();
        let mut engine = Engine::strict(Transfer::Move, &control);
        engine.bring(Path::new("/to/Album"));
        engine.bring(Path::new("/to/Films/Old/one"));
        for (path, known) in [
            ("/to/album", true),
            ("/to/ALBUM/cover", true),
            ("/to/album 2", false),
            ("/to", true),
            ("/to/films/old", true),
            ("/to/FILMS", true),
            ("/to/films/new", false),
            ("/to/films/old/two", false),
        ] {
            assert_eq!(engine.has_brought(Path::new(path)), known, "{path}");
        }
    }

    #[test]
    fn mount_points_are_neither_removed_nor_carried_away() {
        let root = tempdir().unwrap();
        let mount = Path::new("/proc");
        let control = Control::new();
        let mut engine = Engine::strict(Transfer::Move, &control);
        let error = engine.remove(mount).unwrap_err().to_string();
        assert_eq!(error, "proc is a mount point and cannot be deleted");
        let part = root.path().join("part");
        let error = engine.build(mount, &part, root.path()).err().unwrap();
        assert_eq!(
            error.to_string(),
            "proc is a mount point and cannot be moved"
        );
        assert!(!exists(&part));
    }

    #[test]
    fn a_file_that_ends_early_is_not_moved() {
        let source = Path::new("/sys/kernel/uevent_seqnum");
        let Ok(text) = fs::read(source) else {
            return;
        };
        let size = lstat(source).unwrap().len();
        if text.is_empty() || text.len() as u64 >= size {
            return;
        }
        let root = tempdir().unwrap();
        let control = Control::new();
        let target = root.path().join("copy");
        let mut engine = Engine::strict(Transfer::Copy, &control);
        assert!(engine.build(source, &target, root.path()).is_ok());
        let length = fs::metadata(&target).unwrap().len();
        assert_eq!(length, text.len() as u64, "nothing is added to the end");
        fs::remove_file(&target).unwrap();
        let mut engine = Engine::strict(Transfer::Move, &control);
        let error = engine.build(source, &target, root.path()).err().unwrap();
        assert!(error.to_string().ends_with("the original was kept"));
        assert!(!exists(&target));
    }

    #[test]
    fn refused_items_are_not_scanned() {
        let control = Control::new();
        let mut engine = Engine::new(Transfer::Copy, &control, &Quiet);
        let root = Path::new("/");
        assert_eq!(engine.weigh_transfer(root, root).unwrap().items, 1);
        let home = tempdir().unwrap();
        for name in ["a", "b", "c"] {
            fs::write(home.path().join(name), "").unwrap();
        }
        let paths = [home.path().to_path_buf()];
        engine.delete(&paths, Some(home.path())).unwrap();
        assert_eq!(engine.progress.total_items, 1);
        assert_eq!(engine.outcome.failed.len(), 1);
        assert_eq!(files::names_in(home.path()).unwrap().len(), 3);
    }
}
