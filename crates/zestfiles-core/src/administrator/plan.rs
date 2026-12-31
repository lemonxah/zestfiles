use super::start::{Caller, call};
use super::steps::{Access, Existing, Report, Step};
use crate::common::IoContext;
use crate::entry::{self, display_name};
use crate::ops::{
    Conflict, Observer, Resolution, Transfer, check_name, exists, free, free_among, name_of, tidy,
};
use crate::{Control, Error, Progress, Result};
use std::cmp::Reverse;
use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy)]
enum Class {
    Folders,
    Files,
    Mixed,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Done {
    pub targets: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, String)>,
    pub skipped: usize,
    pub cancelled: bool,
}

pub struct Planner<'a> {
    control: &'a Control,
    observer: &'a dyn Observer,
    steps: Vec<Step>,
    targets: Vec<(usize, PathBuf)>,
    decided: HashSet<PathBuf>,
    planned: HashSet<PathBuf>,
    rules: [Option<Resolution>; 3],
    skipped: usize,
}

fn real(path: &Path) -> Result<PathBuf> {
    let path = tidy(path)?;
    let Some(parent) = path.parent() else {
        return Ok(path);
    };
    let name = name_of(&path)?;
    Ok(parent
        .canonicalize()
        .map_or_else(|_| path.clone(), |parent| parent.join(name)))
}

fn folder_at(path: &Path) -> Result<PathBuf> {
    let folder = tidy(path)?;
    Ok(folder.canonicalize().unwrap_or(folder))
}

fn itself(source: &Path) -> Error {
    Error::Invalid(format!(
        "{} cannot be put into itself",
        display_name(source)
    ))
}

impl<'a> Planner<'a> {
    pub fn new(control: &'a Control, observer: &'a dyn Observer) -> Self {
        Self {
            control,
            observer,
            steps: Vec::new(),
            targets: Vec::new(),
            decided: HashSet::new(),
            planned: HashSet::new(),
            rules: [None, None, None],
            skipped: 0,
        }
    }

    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    fn push(&mut self, step: Step, target: PathBuf) {
        self.targets.push((self.steps.len(), target.clone()));
        self.planned.insert(target);
        self.steps.push(step);
    }

    fn free(&self, target: &Path, is_folder: bool) -> Result<PathBuf> {
        let taken = |name: &std::ffi::OsStr| {
            let path = target.with_file_name(name);
            exists(&path) || self.planned.contains(&path)
        };
        let name = free_among(name_of(target)?, is_folder, &taken);
        Ok(target.with_file_name(name))
    }

    fn carry(&mut self, kind: Transfer, from: &Path, to: PathBuf, existing: Existing) {
        let (from, target) = (from.to_path_buf(), to.clone());
        let step = match kind {
            Transfer::Copy => Step::Copy { from, to, existing },
            Transfer::Move => Step::Move { from, to, existing },
            Transfer::Link => Step::Link {
                target: from,
                link: to,
            },
        };
        self.push(step, target);
    }

    pub fn transfer(&mut self, kind: Transfer, sources: &[PathBuf], folder: &Path) -> Result<()> {
        let folder = folder_at(folder)?;
        for source in sources {
            self.control.check()?;
            let source = real(source)?;
            let target = folder.join(name_of(&source)?);
            let found = fs::symlink_metadata(&source).at(&source)?;
            if kind == Transfer::Link {
                let link = self.free(&target, false)?;
                self.carry(kind, &source, link, Existing::Refuse);
            } else if source == target {
                if kind == Transfer::Copy {
                    let copy = self.free(&target, found.is_dir())?;
                    self.carry(kind, &source, copy, Existing::Refuse);
                }
            } else if folder.starts_with(&source) {
                return Err(itself(&source));
            } else {
                self.bring(kind, &source, &found, target)?;
            }
        }
        Ok(())
    }

    fn bring(
        &mut self,
        kind: Transfer,
        source: &Path,
        found: &Metadata,
        target: PathBuf,
    ) -> Result<()> {
        if self.planned.contains(&target) {
            let target = self.free(&target, found.is_dir())?;
            self.carry(kind, source, target, Existing::Refuse);
            return Ok(());
        }
        match fs::symlink_metadata(&target) {
            Ok(old) => self.settle(kind, source, found, target, &old, None),
            Err(_) => {
                self.carry(kind, source, target, Existing::Refuse);
                Ok(())
            }
        }
    }

    fn settle(
        &mut self,
        kind: Transfer,
        source: &Path,
        found: &Metadata,
        target: PathBuf,
        old: &Metadata,
        inside: Option<&Resolution>,
    ) -> Result<()> {
        let folder = target.is_dir();
        let class = match (found.is_dir(), old.is_dir()) {
            (true, real) if folder && (real || inside.is_none()) => Class::Folders,
            (false, false) => Class::Files,
            _ => Class::Mixed,
        };
        let standing = match (class, inside) {
            (Class::Folders, Some(_)) => inside.cloned(),
            (Class::Files, Some(Resolution::OverwriteOlder)) => inside.cloned(),
            _ => self.rules[class as usize].clone(),
        };
        let resolution = match standing {
            Some(resolution) => resolution,
            None => self.ask(source, found, &target, class)?,
        };
        self.decided.insert(target.clone());
        match (resolution, class) {
            (Resolution::Cancel, _) => return Err(Error::Cancelled),
            (Resolution::Merge | Resolution::OverwriteOlder, Class::Folders)
                if inside.is_some() =>
            {
                self.look_inside(kind, source, &target, inside)?;
            }
            (rule @ (Resolution::Merge | Resolution::OverwriteOlder), Class::Folders) => {
                let target = target.canonicalize().at(&target)?;
                if target.starts_with(source) || source.starts_with(&target) {
                    return Err(itself(source));
                }
                self.look_inside(kind, source, &target, Some(&rule))?;
                self.carry(kind, source, target, Existing::Merge);
            }
            (Resolution::Overwrite, _) => self.replace(kind, source, target)?,
            (Resolution::OverwriteOlder, _) => {
                let time = |of: &Metadata| (of.mtime(), of.mtime_nsec());
                if time(found) > time(old) {
                    self.replace(kind, source, target)?;
                } else {
                    self.skipped += 1;
                }
            }
            (Resolution::Skip | Resolution::Merge, _) => self.skipped += 1,
            (Resolution::KeepBoth, _) => {
                let target = self.free(&target, found.is_dir())?;
                self.carry(kind, source, target, Existing::Refuse);
            }
            (Resolution::Rename(name), _) => {
                check_name(&name)?;
                self.bring(kind, source, found, target.with_file_name(name))?;
            }
        }
        Ok(())
    }

    fn replace(&mut self, kind: Transfer, source: &Path, target: PathBuf) -> Result<()> {
        if source.starts_with(&target) {
            return Err(Error::Invalid(format!(
                "{} cannot be replaced because it contains the item",
                target.display()
            )));
        }
        self.carry(kind, source, target, Existing::Replace);
        Ok(())
    }

    fn look_inside(
        &mut self,
        kind: Transfer,
        source: &Path,
        target: &Path,
        rule: Option<&Resolution>,
    ) -> Result<()> {
        let Ok(items) = fs::read_dir(source) else {
            return Ok(());
        };
        let mut items: Vec<PathBuf> = items.flatten().map(|item| item.path()).collect();
        items.sort_unstable();
        for item in items {
            self.control.check()?;
            let inner = target.join(name_of(&item)?);
            if let (Ok(found), Ok(old)) =
                (fs::symlink_metadata(&item), fs::symlink_metadata(&inner))
            {
                self.settle(kind, &item, &found, inner, &old, rule)?;
            }
        }
        Ok(())
    }

    fn ask(
        &mut self,
        source: &Path,
        found: &Metadata,
        target: &Path,
        class: Class,
    ) -> Result<Resolution> {
        let suggested = self.free(target, found.is_dir())?;
        let decision = self.observer.conflict(&Conflict {
            source: entry::read(source)?,
            target: entry::read(target)?,
            suggested_name: display_name(&suggested),
            own: false,
            kept: false,
        });
        self.control.check()?;
        let lasts = !matches!(
            decision.resolution,
            Resolution::Rename(_) | Resolution::Cancel
        );
        if decision.for_all && lasts {
            self.rules[class as usize] = Some(decision.resolution.clone());
        }
        Ok(decision.resolution)
    }

    pub fn delete(&mut self, paths: &[PathBuf]) -> Result<()> {
        for path in paths {
            let path = real(path)?;
            self.steps.push(Step::Delete { path });
        }
        Ok(())
    }

    pub fn rename(&mut self, wanted: &[(PathBuf, String)]) -> Result<()> {
        let mut waiting: Vec<(PathBuf, PathBuf)> = Vec::new();
        for (path, name) in wanted {
            check_name(name)?;
            let path = real(path)?;
            let to = path.with_file_name(name);
            if to != path {
                waiting.push((path, to));
            }
        }
        waiting.sort_by_key(|(from, _)| Reverse(from.components().count()));
        while !waiting.is_empty() {
            let sources: HashSet<PathBuf> = waiting.iter().map(|(from, _)| from.clone()).collect();
            let (blocked, ready): (Vec<_>, Vec<_>) = waiting
                .into_iter()
                .partition(|(_, to)| sources.contains(to));
            let stuck = ready.is_empty();
            for (from, to) in ready {
                self.carry(Transfer::Move, &from, to, Existing::Refuse);
            }
            waiting = blocked;
            if stuck && let Some((from, _)) = waiting.first_mut() {
                let aside = self.free(from, false)?;
                self.steps.push(Step::Move {
                    from: std::mem::replace(from, aside.clone()),
                    to: aside,
                    existing: Existing::Refuse,
                });
            }
        }
        Ok(())
    }

    pub fn new_folder(&mut self, parent: &Path, name: &str) -> Result<PathBuf> {
        check_name(name)?;
        let path = folder_at(parent)?.join(name);
        self.push(Step::Folder { path: path.clone() }, path.clone());
        Ok(path)
    }

    pub fn new_file(&mut self, parent: &Path, name: &str, contents: Option<&Path>) -> Result<()> {
        check_name(name)?;
        let path = folder_at(parent)?.join(name);
        match contents {
            Some(from) => {
                let from = from.canonicalize().at(from)?;
                self.carry(Transfer::Copy, &from, path, Existing::Refuse);
            }
            None => self.push(Step::File { path: path.clone() }, path),
        }
        Ok(())
    }

    pub fn place(&mut self, source: &Path, folder: &Path) -> Result<()> {
        let folder = folder_at(folder)?;
        let name = free(&folder, name_of(source)?, source.is_dir());
        self.carry(Transfer::Copy, source, folder.join(name), Existing::Refuse);
        Ok(())
    }

    pub fn gather(&mut self, parent: &Path, name: &str, sources: &[PathBuf]) -> Result<()> {
        let folder = self.new_folder(parent, name)?;
        for source in sources {
            let source = real(source)?;
            let is_folder = fs::symlink_metadata(&source).at(&source)?.is_dir();
            let target = self.free(&folder.join(name_of(&source)?), is_folder)?;
            self.carry(Transfer::Move, &source, target, Existing::Refuse);
            self.targets.pop();
        }
        Ok(())
    }

    pub fn access(&mut self, paths: &[PathBuf], access: Access) -> Result<()> {
        for path in paths {
            let path = real(path)?;
            self.steps.push(Step::Access { path, access });
        }
        Ok(())
    }

    pub fn carry_out(self, caller: &Caller) -> Result<Done> {
        self.control.check()?;
        let mut done = Done {
            skipped: self.skipped,
            ..Done::default()
        };
        if self.steps.is_empty() {
            return Ok(done);
        }
        let mut progress = Progress::default();
        let mut finished = HashSet::new();
        let result = call(
            caller,
            &self.steps,
            self.control,
            &mut |report| match report {
                Report::Total { items, bytes } => {
                    progress.total_items = items;
                    progress.total_bytes = bytes;
                    self.observer.progress(&progress);
                }
                Report::Progress {
                    items,
                    bytes,
                    current,
                } => {
                    progress.done_items = items;
                    progress.done_bytes = bytes;
                    progress.current = display_name(&current);
                    self.observer.progress(&progress);
                }
                Report::Failed { path, reason } => done.failed.push((path, reason)),
                Report::Stayed { path } if !self.decided.contains(&path) => {
                    let reason = format!("{} already exists and was kept", path.display());
                    done.failed.push((path, reason));
                }
                Report::Done { step } => {
                    finished.insert(step);
                }
                _ => {}
            },
        );
        done.cancelled = result?;
        done.targets = self
            .targets
            .into_iter()
            .filter(|(step, _)| finished.contains(step))
            .map(|(_, target)| target)
            .collect();
        Ok(done)
    }
}

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
