use super::{Engine, Weight, files, label};
use crate::ops::{Question, Reply};
use crate::trash::{Trash, TrashItem};
use crate::undo::Change;
use crate::{Error, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

struct Verdicts {
    copied: HashSet<PathBuf>,
    delete: HashSet<PathBuf>,
    skip: HashSet<PathBuf>,
    rest: Option<Reply>,
}

impl Engine<'_> {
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
        files::protect(path, std::env::home_dir().as_deref(), "deleted")?;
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
