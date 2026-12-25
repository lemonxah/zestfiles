use super::{Engine, Weight, files};
use crate::ops::{Question, Reply};
use crate::trash::Trash;
use crate::undo::Change;
use crate::{Error, Result};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

struct Verdicts {
    delete: HashSet<PathBuf>,
    skip: HashSet<PathBuf>,
    rest: Option<Reply>,
}

impl Engine<'_> {
    fn ask_before(&mut self, trash: &Trash, paths: &[PathBuf]) -> Result<Verdicts> {
        let mut verdicts = Verdicts {
            delete: HashSet::new(),
            skip: HashSet::new(),
            rest: None,
        };
        let without = trash.refused(paths);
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
        if !verdicts.delete.contains(path) {
            let error = match trash.put(path) {
                Ok(item) => {
                    self.outcome.changes.push(Change::Trashed(item));
                    return Ok(());
                }
                Err(error @ Error::NoTrash(_)) => error,
                Err(error) => return Err(error),
            };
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
        let delete = verdicts.delete.clone();
        self.run(
            paths,
            |engine, path| {
                if delete.contains(path) {
                    engine.measure_items(path)
                } else {
                    Ok(Weight { items: 1, bytes: 0 })
                }
            },
            |engine, path| engine.put(trash, path, &mut verdicts),
        )
    }

    fn measure_items(&mut self, path: &Path) -> Result<Weight> {
        Ok(Weight {
            items: self.measure(path)?.items,
            bytes: 0,
        })
    }
}
