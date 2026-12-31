use super::App;
use super::effect::{Effect, Emit};
use super::message::{Generation, Listing, Message, PaneId, PaneMessage};
use super::pane::Pane;
use super::results::is_under;
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use zestfiles_core::nav::Location;
use zestfiles_core::{Entry, tags};

#[derive(Clone, Debug)]
pub struct Relook {
    pub pane: PaneId,
    pub generation: Generation,
    pub tag: String,
    pub paths: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct Relooked {
    pub asked: Vec<PathBuf>,
    pub found: Vec<Entry>,
}

pub fn run(wanted: Relook, emit: &Emit) {
    let found = wanted
        .paths
        .iter()
        .filter_map(|path| tags::look(path, &wanted.tag))
        .collect();
    let relooked = Relooked {
        asked: wanted.paths,
        found,
    };
    emit(Message::Pane(
        wanted.pane,
        PaneMessage::Relooked(wanted.generation, Box::new(relooked)),
    ));
}

impl Pane {
    fn tag(&self) -> Option<&str> {
        match self.location() {
            Location::Tag(tag) if !self.is_asking() => Some(tag),
            _ => None,
        }
    }

    fn lists_under(&self, paths: &HashSet<PathBuf>) -> impl Iterator<Item = &Path> {
        self.roots()
            .iter()
            .map(|entry| entry.path.as_path())
            .filter(|path| is_under(path, paths))
    }
}

impl App {
    pub(super) fn lists_touched(&mut self, touched: &[PathBuf]) {
        let paths: HashSet<PathBuf> = touched.iter().cloned().collect();
        let recent = paths.contains(&self.env.recent_file);
        let mut stale = Vec::new();
        let mut looks = Vec::new();
        for pane in self.tabs.iter().flat_map(|tab| &tab.panes) {
            if pane.is_duplicates() {
                if pane.lists_under(&paths).next().is_some() {
                    stale.push(pane.id);
                }
            } else if *pane.location() == Location::Recent && !pane.is_asking() {
                if recent || pane.lists_under(&paths).next().is_some() {
                    stale.push(pane.id);
                }
            } else if pane.tag().is_some() {
                let folders = pane.result_folders();
                let known =
                    |path: &&PathBuf| path.parent().is_some_and(|folder| folders.contains(folder));
                let wanted: BTreeSet<PathBuf> = paths
                    .iter()
                    .filter(known)
                    .cloned()
                    .chain(pane.lists_under(&paths).map(Path::to_path_buf))
                    .collect();
                looks.push((pane.id, wanted));
            }
        }
        for id in stale {
            self.load(id);
        }
        for (id, wanted) in looks {
            if let Some(pane) = self.find_pane_mut(id) {
                pane.missed.extend(wanted);
            }
            self.look_again(id);
        }
    }

    fn look_again(&mut self, id: PaneId) {
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let Some(tag) = pane.tag().map(str::to_string) else {
            pane.missed.clear();
            return;
        };
        if pane.tree.is_listing() || pane.missed.is_empty() {
            return;
        }
        let look = Relook {
            pane: id,
            generation: pane.generation,
            tag,
            paths: std::mem::take(&mut pane.missed).into_iter().collect(),
        };
        self.effects.push(Effect::Relook(Box::new(look)));
    }

    pub(super) fn follow_list(&mut self, id: PaneId) {
        let follows = self.find_pane(id).is_some_and(|pane| {
            !pane.is_asking()
                && matches!(
                    pane.location(),
                    Location::Recent
                        | Location::Tag(_)
                        | Location::Largest(_)
                        | Location::Duplicates(_)
                )
        });
        if follows {
            self.effects.push(Effect::Watch(self.watched()));
        }
        self.look_again(id);
    }

    pub(super) fn relooked(&mut self, id: PaneId, generation: Generation, relooked: Relooked) {
        let Some(pane) = self
            .current(id, generation)
            .filter(|pane| pane.tag().is_some())
        else {
            return;
        };
        let asked: HashSet<PathBuf> = relooked.asked.into_iter().collect();
        let mut entries: Vec<Entry> = pane
            .roots()
            .iter()
            .filter(|entry| !asked.contains(&entry.path))
            .cloned()
            .collect();
        entries.extend(relooked.found);
        entries.sort_by(|one, two| one.path.cmp(&two.path));
        if entries == pane.roots() {
            return;
        }
        let listing = Listing {
            entries,
            trashed: Vec::new(),
            usage: pane.usage,
            writable: pane.writable,
            snapshots: pane.snapshots,
        };
        if self.is_held(id) {
            if let Some(pane) = self.find_pane_mut(id) {
                pane.missed.extend(asked);
            }
            return;
        }
        self.pane_message(id, PaneMessage::Listed(generation, Ok(Box::new(listing))));
    }
}
