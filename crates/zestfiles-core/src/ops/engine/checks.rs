use super::{Engine, Metadata, resume};
use crate::drives::{Names, Place};
use crate::ops::names::{self, Numbered, exists, name_of};
use crate::ops::{Answered, Question, Reply, Transfer, windows};
use crate::{Error, Result};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub(super) struct Checks {
    folder: PathBuf,
    place: Option<Place>,
    device: Option<u64>,
    needed: u64,
    origins: HashMap<u64, Origin>,
    beside: Option<(PathBuf, PathBuf)>,
    large: Vec<(PathBuf, u64)>,
    left_out: Option<u64>,
    renamed: HashMap<PathBuf, OsString>,
    given: HashSet<PathBuf>,
    kept: HashSet<PathBuf>,
    all_names: Option<Reply>,
    pub(super) wanted: OsString,
}

#[derive(Clone, Copy, Default)]
struct Origin {
    same: bool,
    cloned: bool,
}

pub(super) enum Naming {
    Again,
    Skip,
    Report,
}

impl Checks {
    pub(super) fn has_coarse_times(&self) -> bool {
        self.place
            .as_ref()
            .is_some_and(|place| place.largest_file().is_some())
    }

    pub(super) fn is_slow(&self) -> bool {
        self.place.as_ref().is_some_and(Place::is_slow)
    }

    pub(super) fn is_remote(&self) -> bool {
        self.place.as_ref().is_some_and(|place| place.remote)
    }

    pub(super) fn leaves_out(&self, metadata: &Metadata) -> bool {
        self.left_out
            .is_some_and(|limit| metadata.is_file() && metadata.len() > limit)
    }

    pub(super) fn compare_with(&mut self, source: &Path, folder: &Path, known: Option<PathBuf>) {
        self.beside = known
            .or_else(|| source.file_name().map(|name| folder.join(name)))
            .filter(|target| self.place.is_some() && exists(target))
            .map(|target| (source.to_path_buf(), target));
    }
}

impl Engine<'_> {
    pub(super) fn ask_question(&mut self, question: &Question) -> Result<Answered> {
        if self.strict {
            return Ok(Answered::default());
        }
        let answered = self.observer.question(question);
        self.control.check()?;
        match answered.reply {
            Reply::Cancel => Err(Error::Cancelled),
            _ => Ok(answered),
        }
    }

    pub(super) fn aim(&mut self, folder: &Path) {
        if self.strict || self.kind == Transfer::Link {
            return;
        }
        self.checks = Checks {
            folder: folder.to_path_buf(),
            place: self.drives.place(folder),
            device: fs::metadata(folder).ok().map(|found| found.dev()),
            ..Checks::default()
        };
    }

    fn origin(&mut self, path: &Path, metadata: &Metadata) -> Origin {
        if let Some(known) = self.checks.origins.get(&metadata.dev()) {
            return *known;
        }
        let origin = match (&self.checks.place, self.drives.place(path)) {
            (Some(target), Some(source)) => Origin {
                same: target.is_same(&source),
                cloned: target.clones_from(&source),
            },
            _ => Origin {
                same: self.checks.device == Some(metadata.dev()),
                cloned: false,
            },
        };
        self.checks.origins.insert(metadata.dev(), origin);
        origin
    }

    pub(super) fn count_room(&mut self, path: &Path, metadata: &Metadata) {
        let Some(place) = &self.checks.place else {
            return;
        };
        let size = metadata.len();
        if place.largest_file().is_some_and(|limit| size > limit) {
            self.checks.large.push((path.to_path_buf(), size));
        }
        let keeps_holes = place.keeps_holes();
        if self.origin(path, metadata).cloned {
            return;
        }
        let stored = metadata.blocks().saturating_mul(512);
        let mut room = if keeps_holes && stored > 0 {
            size.min(stored)
        } else {
            size
        };
        if let Some((from, to)) = &self.checks.beside
            && let Ok(inner) = path.strip_prefix(from)
        {
            let other = if inner.as_os_str().is_empty() {
                to.clone()
            } else {
                to.join(inner)
            };
            if let Ok(other) = super::lstat(&other)
                && other.is_file()
                && (self.trash.is_none()
                    || resume::is_alike(metadata, &other, self.checks.has_coarse_times()))
            {
                room = room.saturating_sub(other.len());
            }
        }
        self.checks.needed += room;
    }

    pub(super) fn check_drive(&mut self) -> Result<()> {
        let Some(place) = self.checks.place.clone() else {
            return Ok(());
        };
        let folder = self.checks.folder.clone();
        let files = std::mem::take(&mut self.checks.large);
        if let (Some(limit), false) = (place.largest_file(), files.is_empty()) {
            let size: u64 = files.iter().map(|(_, size)| size).sum();
            let answered = self.ask_question(&Question::TooLarge {
                folder: folder.clone(),
                files,
                limit,
                file_system: place.title(),
            })?;
            if answered.reply == Reply::Skip {
                self.checks.left_out = Some(limit);
                self.checks.needed = self.checks.needed.saturating_sub(size);
            }
        }
        self.check_room(&folder, self.checks.needed)
    }

    pub(in crate::ops) fn check_room(&mut self, folder: &Path, needed: u64) -> Result<()> {
        if needed == 0 {
            return Ok(());
        }
        let free = self.drives.place(folder).and_then(|place| place.room());
        if let Some(free) = free.filter(|free| needed > *free) {
            self.ask_question(&Question::Room {
                folder: folder.to_path_buf(),
                needed,
                free,
            })?;
        }
        Ok(())
    }

    pub(super) fn target_name(&self, source: &Path) -> Result<OsString> {
        match self.checks.renamed.get(source) {
            Some(name) => Ok(name.clone()),
            None => name_of(source).map(OsStr::to_owned),
        }
    }

    pub(super) fn check_target_name(
        &mut self,
        source: &Path,
        metadata: &Metadata,
        name: &OsStr,
    ) -> Result<()> {
        let rules = self.checks.place.as_ref().map(Place::names);
        if matches!(rules, None | Some(Names::Free))
            || self.checks.kept.contains(source)
            || self.origin(source, metadata).same
        {
            return Ok(());
        }
        match windows::problem(name) {
            Some(reason) => Err(forbidden(source, name, reason)),
            None => Ok(()),
        }
    }

    fn suggest(&self, source: &Path, name: &OsStr) -> OsString {
        let folder = source.parent().unwrap_or(Path::new("/"));
        let is_folder = super::lstat(source).is_ok_and(|found| found.is_dir());
        let first = windows::replacement(name);
        let numbered = Numbered::new(&first, is_folder, names::NAME_LIMIT);
        let mut number = numbered.next;
        let mut name = first;
        loop {
            let path = folder.join(&name);
            if !exists(&path) && !self.checks.given.contains(&path) {
                return name;
            }
            name = numbered.name(number);
            number += 1;
        }
    }

    fn give_name(&mut self, source: &Path, name: OsString) -> Naming {
        let folder = source.parent().unwrap_or(Path::new("/"));
        self.checks.given.insert(folder.join(&name));
        self.checks.renamed.insert(source.to_path_buf(), name);
        Naming::Again
    }

    pub(super) fn settle_name(&mut self, source: &Path, error: &Error) -> Result<Naming> {
        let Error::ForbiddenName { name, reason, .. } = error else {
            return Ok(Naming::Report);
        };
        if self.checks.kept.contains(source) {
            return Ok(Naming::Report);
        }
        let suggested = self.suggest(source, name);
        let reply = match self.checks.all_names.clone() {
            Some(Reply::Rename(_)) => Reply::Rename(suggested.to_string_lossy().into_owned()),
            Some(reply) => reply,
            None => {
                let place = self.checks.place.clone().unwrap_or_default();
                let answered = self.ask_question(&Question::Name {
                    path: source.to_path_buf(),
                    name: name.to_string_lossy().into_owned(),
                    reason: reason.clone(),
                    suggested: suggested.to_string_lossy().into_owned(),
                    file_system: place.title(),
                    can_stay: place.names() == Names::WindowsOnly,
                })?;
                if answered.for_all {
                    self.checks.all_names = Some(answered.reply.clone());
                }
                answered.reply
            }
        };
        Ok(match reply {
            Reply::Rename(name) => {
                names::check(&name)?;
                self.give_name(source, name.into())
            }
            Reply::Skip => Naming::Skip,
            _ => {
                self.checks.kept.insert(source.to_path_buf());
                Naming::Again
            }
        })
    }
}

pub(super) fn forbidden(source: &Path, name: &OsStr, reason: String) -> Error {
    Error::ForbiddenName {
        path: source.to_path_buf(),
        name: name.to_owned(),
        reason,
    }
}
