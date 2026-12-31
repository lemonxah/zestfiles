use super::{Engine, Metadata, Part, Weight, lstat};
use crate::ops::files;
use crate::ops::{Again, Question, Reply, Transfer};
use crate::undo::Change;
use crate::{Error, Result};
use std::collections::HashMap;
use std::fs::{File, Permissions};
use std::os::unix::fs::{FileExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

const ITEMS: u64 = 100;
const BYTES: u64 = 32 << 20;
const SAMPLE: u64 = 64 << 10;
const SECOND: i128 = 1_000_000_000;

#[derive(Default)]
pub(super) struct Resume {
    pub(super) active: bool,
    pub(super) at: usize,
    pub(super) landing: Option<PathBuf>,
    pub(super) part: Option<PathBuf>,
    pub(super) held: Option<File>,
    known: HashMap<PathBuf, PathBuf>,
    building: Option<(PathBuf, PathBuf)>,
    kept: Option<bool>,
}

fn modified(metadata: &Metadata) -> i128 {
    i128::from(metadata.mtime()) * SECOND + i128::from(metadata.mtime_nsec())
}

pub(super) fn is_alike(source: &Metadata, target: &Metadata, steps_of_two: bool) -> bool {
    let grain = if steps_of_two {
        2 * SECOND
    } else if target.mtime_nsec() == 0 {
        SECOND
    } else if target.mtime_nsec() % 10_000_000 == 0 {
        SECOND / 100
    } else if target.mtime_nsec() % 100 == 0 {
        100
    } else {
        1
    };
    source.is_file()
        && target.is_file()
        && source.len() == target.len()
        && (0..grain).contains(&(modified(source) - modified(target)))
}

fn has_same_ends(source: &Path, target: &Path, size: u64) -> Result<bool> {
    let ((source, _), (target, _)) = (files::open_source(source)?, files::open_source(target)?);
    let length = size.min(SAMPLE);
    let mut parts = [vec![0; length as usize], vec![0; length as usize]];
    for start in [0, size - length] {
        let [one, other] = &mut parts;
        let read = source
            .read_exact_at(one, start)
            .and_then(|()| target.read_exact_at(other, start));
        if read.is_err() || one != other {
            return Ok(false);
        }
    }
    Ok(true)
}

impl Engine<'_> {
    pub(super) fn is_there(&self, source: (&Path, &Metadata), target: (&Path, &Metadata)) -> bool {
        if self.kind != Transfer::Copy || self.merging == 0 {
            return false;
        }
        if source.1.is_symlink() && target.1.is_symlink() {
            return std::fs::read_link(source.0)
                .is_ok_and(|link| std::fs::read_link(target.0).is_ok_and(|other| link == other));
        }
        is_alike(source.1, target.1, self.checks.has_coarse_times())
            && has_same_ends(source.0, target.0, source.1.len()).unwrap_or(false)
    }

    pub(in crate::ops) fn go_on(&mut self, items: &[Again], folder: &Path) -> Result<()> {
        self.resume.known = items
            .iter()
            .filter_map(|item| Some((item.source.clone(), item.target.clone()?)))
            .collect();
        let sources: Vec<PathBuf> = items.iter().map(|item| item.source.clone()).collect();
        self.transfer(&sources, folder)
    }

    pub(super) fn known_target(&self, source: &Path) -> Option<PathBuf> {
        let target = self.resume.known.get(source)?;
        lstat(target)
            .is_ok_and(|found| found.is_dir())
            .then(|| target.clone())
    }

    pub(super) fn was_begun(&self, target: &Path) -> bool {
        self.resume
            .known
            .values()
            .any(|known| target.starts_with(known))
    }

    pub(super) fn begin(&mut self, source: &Path, metadata: &Metadata, target: &Path, new: bool) {
        let may_stay = self.resume.active && metadata.is_dir() && new;
        self.resume.building = may_stay.then(|| (source.to_path_buf(), target.to_path_buf()));
        self.resume.kept = None;
        self.resume.part = None;
    }

    fn keeps_part(&mut self) -> bool {
        if let Some(kept) = self.resume.kept {
            return kept;
        }
        let Some((path, target)) = self.resume.building.clone() else {
            return false;
        };
        let done = Weight {
            items: self.progress.done_items.saturating_sub(self.base.items),
            bytes: self.progress.done_bytes.saturating_sub(self.base.bytes),
        };
        let kept = (done.items >= ITEMS || done.bytes >= BYTES)
            && self
                .observer
                .question(&Question::Partial {
                    path,
                    target,
                    items: done.items,
                    total: self.weight.items,
                    bytes: done.bytes,
                })
                .reply
                == Reply::Keep;
        self.resume.kept = Some(kept);
        kept
    }

    pub(super) fn stop_folder(
        &mut self,
        part: Part,
        source: &Path,
        metadata: &Metadata,
        target: &Path,
    ) {
        if self.keeps_part() {
            part.keep();
            files::copy_attributes(source, metadata, target, false);
            let open = Permissions::from_mode(metadata.mode() & 0o777 | 0o700);
            let _ = std::fs::set_permissions(target, open);
        }
    }

    pub(super) fn keep_stopped(&mut self, source: &Path, target: &Path) {
        let part = match self.resume.part.take() {
            Some(part) if self.resume.kept == Some(true) => Part::own(part),
            _ => return,
        };
        if self.install(&part.path, target, None).is_err() {
            return;
        }
        part.keep();
        self.outcome.changes.push(Change::Copied {
            from: source.to_path_buf(),
            to: target.to_path_buf(),
        });
        if self.merging == 0 {
            self.outcome.targets.push(target.to_path_buf());
            self.resume.landing = Some(target.to_path_buf());
        }
    }

    pub(super) fn note_failures(&mut self, source: &Path, before: usize) {
        if self.resume.active && self.outcome.failed.len() > before {
            let target = self.resume.landing.take();
            self.add_again(source, target);
        }
    }

    pub(super) fn note_rest(&mut self, sources: &[PathBuf]) {
        if !self.resume.active {
            return;
        }
        let mut target = self.resume.landing.take();
        for source in sources.iter().skip(self.resume.at) {
            self.add_again(source, target.take());
        }
    }

    fn add_again(&mut self, source: &Path, target: Option<PathBuf>) {
        if lstat(source).is_ok() {
            self.outcome.again.push(Again {
                source: source.to_path_buf(),
                target,
            });
        }
    }

    pub(super) fn is_stopped<T>(result: &Result<T>) -> bool {
        matches!(result, Err(Error::Cancelled))
    }
}
