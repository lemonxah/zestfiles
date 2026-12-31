use super::{Engine, Metadata, Weight, exists, files, label};
use crate::ops::{Question, Reply};
use crate::trash::{Trash, TrashItem};
use crate::undo::Change;
use crate::{Control, Error, Result};
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

struct Verdicts {
    copied: HashSet<PathBuf>,
    delete: HashSet<PathBuf>,
    skip: HashSet<PathBuf>,
    rest: Option<Reply>,
}

impl Engine<'_> {
    pub(super) fn keeps(&self, target: &Path) -> bool {
        self.trash
            .as_ref()
            .is_some_and(|trash| trash.ways(&[target.to_path_buf()]).0.is_empty())
    }

    pub(super) fn may_rename(
        &self,
        source: &Path,
        target: &Path,
        replace: Option<&Metadata>,
    ) -> bool {
        if replace.is_none() || self.trash.is_none() {
            return true;
        }
        let device = |path: &Path| Some(fs::metadata(path.parent()?).ok()?.dev());
        device(source) == device(target)
    }

    pub(super) fn install_over_trashed(&mut self, fresh: &Path, target: &Path) -> Result<bool> {
        let Some(trash) = &self.trash else {
            return Ok(false);
        };
        let item = match trash.put_under(target, self.control) {
            Err(Error::NoTrash(_)) => return Ok(false),
            result => result?,
        };
        let Err(error) = files::relocated(fresh, target) else {
            self.outcome.changes.push(Change::Trashed(item));
            return Ok(true);
        };
        if !exists(target) && trash.restore_under(&item, &Control::new()).is_ok() {
            return Err(error);
        }
        self.outcome.changes.push(Change::Trashed(item));
        Err(Error::Invalid(format!(
            "{error}. The old item is in the trash"
        )))
    }

    fn ask_before(&mut self, trash: &Trash, paths: &[PathBuf]) -> Result<Verdicts> {
        let (without, copied) = trash.ways(paths);
        let mut verdicts = Verdicts {
            copied,
            delete: HashSet::new(),
            skip: HashSet::new(),
            rest: None,
        };
        if without.is_empty() {
            return Ok(verdicts);
        }
        let answered = self.ask_question(&Question::NoTrash {
            paths: without.clone(),
            total: paths.len(),
            again: false,
        })?;
        match answered.reply {
            Reply::Delete => verdicts.delete.extend(without),
            Reply::Skip => verdicts.skip.extend(without),
            _ => {}
        }
        Ok(verdicts)
    }

    fn put(&mut self, trash: &Trash, path: &Path, verdicts: &mut Verdicts) -> Result<()> {
        if verdicts.skip.contains(path) {
            self.outcome.skipped.push(path.to_path_buf());
            return Ok(());
        }
        let error = match self.exactly(|engine| trash.put_with(path, engine)) {
            Ok(item) => {
                self.outcome.changes.push(Change::Trashed(item));
                return Ok(());
            }
            Err(error @ Error::NoTrash(_)) => error,
            Err(error) => return Err(error),
        };
        if !verdicts.delete.contains(path) {
            let reply = match verdicts.rest.clone() {
                Some(reply) => reply,
                None => {
                    let total = self.progress.total_items as usize;
                    let answered = self.ask_question(&Question::NoTrash {
                        paths: vec![path.to_path_buf()],
                        total,
                        again: total > self.progress.done_items as usize + 1,
                    })?;
                    if answered.for_all {
                        verdicts.rest = Some(answered.reply.clone());
                    }
                    answered.reply
                }
            };
            match reply {
                Reply::Delete => {}
                Reply::Skip => {
                    self.outcome.skipped.push(path.to_path_buf());
                    return Ok(());
                }
                _ => return Err(error),
            }
        }
        files::protect(path, self.home.as_deref(), "deleted")?;
        self.remove(path).map(drop)
    }

    pub(in crate::ops) fn trash(&mut self, trash: &Trash, paths: &[PathBuf]) -> Result<()> {
        let mut verdicts = match self.ask_before(trash, paths) {
            Err(Error::Cancelled) => {
                self.outcome.cancelled = true;
                return Ok(());
            }
            result => result?,
        };
        let (delete, copied) = (verdicts.delete.clone(), verdicts.copied.clone());
        self.run(
            paths,
            |engine, path| {
                if copied.contains(path) {
                    engine.measure(path)
                } else if delete.contains(path) {
                    engine.measure_items(path)
                } else {
                    Ok(Weight { items: 1, bytes: 0 })
                }
            },
            |engine, path| engine.put(trash, path, &mut verdicts),
        )
    }

    pub(crate) fn restore(&mut self, trash: &Trash, items: &[TrashItem]) -> Result<()> {
        let files: Vec<PathBuf> = items.iter().map(|item| item.file.clone()).collect();
        let original = |file: &Path| items.iter().find(|item| item.file == file);
        self.run(
            &files,
            |engine, file| match original(file) {
                Some(item) if trash.leaves_drive(item) => engine.measure(file),
                _ => Ok(Weight { items: 1, bytes: 0 }),
            },
            |engine, file| {
                let item = original(file).ok_or_else(|| {
                    Error::Invalid(format!("{} is not in the trash", label(file)))
                })?;
                let restored = engine.exactly(|engine| trash.restore_with(item, engine))?;
                engine.outcome.changes.push(Change::Restored(TrashItem {
                    original: restored.clone(),
                    ..item.clone()
                }));
                engine.outcome.targets.push(restored);
                Ok(())
            },
        )
    }

    pub(crate) fn exactly<T>(&mut self, act: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let known = self.outcome.changes.len();
        let strict = std::mem::replace(&mut self.strict, true);
        let result = act(self);
        self.strict = strict;
        self.outcome.changes.truncate(known);
        result
    }

    fn measure_items(&mut self, path: &Path) -> Result<Weight> {
        Ok(Weight {
            items: self.measure(path)?.items,
            bytes: 0,
        })
    }
}
