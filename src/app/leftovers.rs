use super::dialog::{Confirm, Dialog};
use super::effect::{Effect, JobSpec};
use super::message::{Failure, Message};
use super::outside::Outside;
use super::{App, ToastKind};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;
use zestfiles_core::common::is_writable;
use zestfiles_core::entry::{Entry, display_name};
use zestfiles_core::format::count;
use zestfiles_core::nav::Location;
use zestfiles_core::ops::{self, Leftover};

pub(super) const SETTLED: Duration = Duration::from_millis(60);

#[derive(Clone, Debug)]
pub enum LeftoverMessage {
    Found(PathBuf, Vec<Leftover>),
    Ask(Vec<PathBuf>),
    PutBack(Vec<PathBuf>),
    IsBack(Result<Vec<PathBuf>, Failure>),
}

pub(super) fn named(folder: &Path, entries: &[Entry]) -> Option<(PathBuf, Vec<PathBuf>)> {
    let named: Vec<PathBuf> = entries
        .iter()
        .filter(|entry| ops::is_leftover_name(&entry.path))
        .map(|entry| entry.path.clone())
        .collect();
    (!named.is_empty()).then(|| (folder.to_path_buf(), named))
}

pub(super) fn check(
    (folder, named): (PathBuf, Vec<PathBuf>),
    outside: &dyn Outside,
    settle: impl FnOnce(),
) -> Option<LeftoverMessage> {
    if outside.is_remote(&folder) || !is_writable(&folder) {
        return None;
    }
    let mut found: Vec<Leftover> = named
        .iter()
        .filter_map(|path| ops::leftover(path))
        .collect();
    if !found.is_empty() {
        settle();
        found.retain(|item| ops::leftover(&item.path).is_some());
    }
    (!found.is_empty()).then_some(LeftoverMessage::Found(folder, found))
}

pub(super) fn put_back(paths: &[PathBuf]) -> LeftoverMessage {
    let mut back = Vec::new();
    for path in paths {
        match ops::put_back(path) {
            Ok(original) => back.push(original),
            Err(error) => return LeftoverMessage::IsBack(Err(error.into())),
        }
    }
    LeftoverMessage::IsBack(Ok(back))
}

impl App {
    pub(super) fn leftover_message(&mut self, message: LeftoverMessage) {
        match message {
            LeftoverMessage::Found(..) if self.chooser.is_some() || self.leaving.small => {}
            LeftoverMessage::Found(folder, found) => self.found_leftovers(&folder, found),
            LeftoverMessage::Ask(paths) => {
                self.dialogs
                    .push(Dialog::Confirm(Confirm::Leftovers(paths)));
            }
            LeftoverMessage::PutBack(paths) => self.effects.push(Effect::PutBack(paths)),
            LeftoverMessage::IsBack(Ok(paths)) => {
                let folders: HashSet<PathBuf> = paths
                    .iter()
                    .filter_map(|path| path.parent().map(Path::to_path_buf))
                    .collect();
                let folders: Vec<PathBuf> = folders.into_iter().collect();
                self.reload_showing(&folders, &paths);
            }
            LeftoverMessage::IsBack(Err(failure)) => self.toast(ToastKind::Error, failure.text),
        }
    }

    fn found_leftovers(&mut self, folder: &Path, found: Vec<Leftover>) {
        let new: Vec<Leftover> = found
            .into_iter()
            .filter(|item| self.leftovers.insert(item.path.clone()))
            .collect();
        let place = Location::Path(folder.to_path_buf()).title(&self.env.home);
        let (lost, garbage): (Vec<Leftover>, Vec<Leftover>) =
            new.into_iter().partition(|item| item.must_return);
        if !garbage.is_empty() {
            let text = format!(
                "A stopped task left {} in “{place}”",
                count(garbage.len(), "hidden item", "hidden items")
            );
            let paths = garbage.into_iter().map(|item| item.path).collect();
            self.toast_offer(
                ToastKind::Info,
                text,
                Some((
                    "Remove…".into(),
                    Message::Leftovers(LeftoverMessage::Ask(paths)),
                )),
            );
        }
        if !lost.is_empty() {
            let text = match lost.as_slice() {
                [
                    Leftover {
                        original: Some(original),
                        ..
                    },
                ] => format!(
                    "“{}” is missing, a task that replaced or renamed it was stopped",
                    display_name(original)
                ),
                many => format!(
                    "{} in “{place}” are missing, a task that replaced or renamed them was stopped",
                    count(many.len(), "item", "items")
                ),
            };
            let paths = lost.into_iter().map(|item| item.path).collect();
            self.toast_offer(
                ToastKind::Error,
                text,
                Some((
                    "Restore".into(),
                    Message::Leftovers(LeftoverMessage::PutBack(paths)),
                )),
            );
        }
    }

    pub(super) fn remove_leftovers(&mut self, paths: Vec<PathBuf>) {
        self.start_job(JobSpec::Leftovers(paths));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;

    #[derive(Debug)]
    struct Near;

    impl Outside for Near {
        fn is_remote(&self, _: &Path) -> bool {
            false
        }
    }

    #[test]
    fn an_item_that_is_locked_right_after_it_was_made_is_not_offered() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().to_path_buf();
        let parts = [".one.zestfiles-part", ".two.zestfiles-part"].map(|name| folder.join(name));
        for part in &parts {
            std::fs::create_dir(part).unwrap();
        }
        let owner = File::open(&parts[0]).unwrap();
        let named = || (folder.clone(), parts.to_vec());
        let paths = |message| match message {
            Some(LeftoverMessage::Found(place, found)) if place == folder => {
                found.into_iter().map(|item| item.path).collect()
            }
            _ => Vec::new(),
        };
        assert_eq!(paths(check(named(), &Near, || {})), parts);
        let locked = check(named(), &Near, || owner.lock().unwrap());
        assert_eq!(paths(locked), parts[1..]);
    }
}
