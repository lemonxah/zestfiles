use super::App;
use super::ToastKind;
use super::effect::{Effect, JobSpec};
use super::folders::Moves;
use super::jobs::Job;
use super::message::{Failure, Generation, PaneId};
use super::pane::Pane;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zestfiles_core::Entry;
use zestfiles_core::config::{Config, ViewMode};
use zestfiles_core::entry::display_name;
use zestfiles_core::nav::Location;
use zestfiles_core::selection::Motion;
use zestfiles_core::view::{Arrangement, Group, Pattern};

pub const PATIENCE: Duration = Duration::from_millis(400);

#[derive(Default)]
pub struct Tree {
    open: BTreeSet<PathBuf>,
    branches: HashMap<PathBuf, Vec<Entry>>,
    waiting: HashMap<PathBuf, Instant>,
    depths: Vec<usize>,
    added: usize,
    listing: bool,
    unsure: bool,
}

impl Tree {
    fn close(&mut self, folder: &Path) {
        self.open.retain(|open| !open.starts_with(folder));
        self.branches.retain(|open, _| !open.starts_with(folder));
        self.waiting.retain(|open, _| !open.starts_with(folder));
    }

    fn moved(&mut self, root: &Path, moves: &Moves) {
        if self.open.is_empty() {
            return;
        }
        let new = |path: PathBuf| moves.follow(&path).unwrap_or(path);
        let mut open: BTreeSet<PathBuf> = BTreeSet::new();
        for folder in std::mem::take(&mut self.open).into_iter().map(new) {
            let above = folder.parent();
            if above == Some(root) || above.is_some_and(|above| open.contains(above)) {
                open.insert(folder);
            }
        }
        self.open = open;
        self.waiting = std::mem::take(&mut self.waiting)
            .into_iter()
            .map(|(folder, since)| (new(folder), since))
            .filter(|(folder, _)| self.open.contains(folder))
            .collect();
        self.branches = std::mem::take(&mut self.branches)
            .into_iter()
            .map(|(folder, entries)| (new(folder), entries))
            .filter(|(folder, _)| self.open.contains(folder))
            .map(|(folder, mut entries)| {
                follow(&mut entries, &folder, moves);
                (folder, entries)
            })
            .collect();
    }

    pub(super) fn listing(&mut self, listing: bool) {
        self.listing = listing;
    }

    pub(super) fn reopen(&mut self, other: Self) {
        self.open = other.open;
    }

    pub(super) fn open_all(&mut self, folders: impl IntoIterator<Item = PathBuf>) {
        self.open = folders.into_iter().collect();
    }

    pub(super) fn take_added(&mut self, entries: &mut Vec<Entry>) {
        entries.truncate(entries.len().saturating_sub(self.added));
        self.forget_added();
    }

    pub(super) fn forget_added(&mut self) {
        self.added = 0;
        self.depths.clear();
    }

    pub(super) fn hold(&mut self, depths: Vec<usize>) {
        self.depths = depths;
    }

    pub(super) fn grow(
        &mut self,
        entries: &mut Vec<Entry>,
        whole: Arrangement,
        pattern: &str,
        order: &dyn Fn(&[Entry]) -> Vec<usize>,
    ) -> Arrangement {
        let roots = entries.len();
        let mut growth = Growth {
            tree: self,
            entries,
            pattern: Pattern::new(pattern),
            order,
            rows: Vec::with_capacity(whole.order.len()),
        };
        let groups = if whole.groups.is_empty() {
            for index in whole.order {
                growth.add(index, 0);
            }
            Vec::new()
        } else {
            let mut groups = Vec::with_capacity(whole.groups.len());
            for group in whole.groups {
                let start = growth.rows.len();
                for index in &whole.order[group.range] {
                    growth.add(*index, 0);
                }
                if growth.rows.len() > start {
                    groups.push(Group {
                        label: group.label,
                        range: start..growth.rows.len(),
                    });
                }
            }
            groups
        };
        let (order, depths) = growth.rows.into_iter().unzip();
        self.added = entries.len() - roots;
        self.depths = depths;
        Arrangement { order, groups }
    }
}

fn follow(entries: &mut Vec<Entry>, folder: &Path, moves: &Moves) {
    let places: Vec<Option<PathBuf>> = entries
        .iter()
        .map(|entry| moves.follow(&entry.path))
        .collect();
    if places.iter().all(Option::is_none) {
        return;
    }
    let kept: HashSet<PathBuf> = entries
        .iter()
        .zip(&places)
        .filter(|(_, place)| place.is_none())
        .map(|(entry, _)| entry.path.clone())
        .collect();
    let mut places = places.into_iter();
    entries.retain_mut(|entry| {
        let Some(path) = places.next().flatten() else {
            return true;
        };
        if path.file_name() != entry.path.file_name() {
            entry.name = display_name(&path);
        }
        entry.path = path;
        entry.path.parent() == Some(folder) && !kept.contains(&entry.path)
    });
}

struct Growth<'a> {
    tree: &'a Tree,
    entries: &'a mut Vec<Entry>,
    pattern: Pattern,
    order: &'a dyn Fn(&[Entry]) -> Vec<usize>,
    rows: Vec<(usize, usize)>,
}

impl Growth<'_> {
    fn add(&mut self, index: usize, depth: usize) -> bool {
        let start = self.rows.len();
        self.rows.push((index, depth));
        let entry = &self.entries[index];
        let mut kept = self.pattern.is_empty() || self.pattern.matches(&entry.name);
        let children = self
            .tree
            .branches
            .get(&entry.path)
            .filter(|_| entry.is_dir() && self.tree.open.contains(&entry.path));
        if let Some(children) = children {
            let offset = self.entries.len();
            let order = (self.order)(children);
            self.entries.extend(children.iter().cloned());
            for child in order {
                kept |= self.add(offset + child, depth + 1);
            }
        }
        if !kept {
            self.rows.truncate(start);
        }
        kept
    }
}

impl Pane {
    pub fn expands(&self) -> bool {
        self.mode == ViewMode::Details
            && matches!(self.location(), Location::Path(_))
            && !self.shows_folders()
    }

    pub fn is_open(&self, folder: &Path) -> bool {
        self.expands() && self.tree.open.contains(folder)
    }

    pub fn is_slow(&self, folder: &Path, now: Instant) -> bool {
        self.tree
            .waiting
            .get(folder)
            .is_some_and(|since| now.saturating_duration_since(*since) >= PATIENCE)
    }

    pub fn open_folders(&self) -> impl Iterator<Item = &PathBuf> {
        self.tree.open.iter().filter(|_| self.expands())
    }

    pub fn shows_folder(&self, folder: &Path) -> bool {
        self.folder() == Some(folder) || self.is_open(folder)
    }

    pub fn depth(&self, index: usize) -> usize {
        self.tree.depths.get(index).copied().unwrap_or(0)
    }

    pub fn roots(&self) -> &[Entry] {
        &self.entries[..self.entries.len().saturating_sub(self.tree.added)]
    }

    pub fn top(&self) -> impl Iterator<Item = &Entry> {
        (0..self.len())
            .filter(|index| self.depth(*index) == 0)
            .filter_map(|index| self.entry(index))
    }

    pub fn parent_row(&self, index: usize) -> Option<usize> {
        let depth = self.depth(index).checked_sub(1)?;
        (0..index).rev().find(|above| self.depth(*above) == depth)
    }

    pub(super) fn set_entries(&mut self, mut entries: Vec<Entry>) {
        self.tree.forget_added();
        if let Some(hold) = &mut self.hold {
            hold.before_the_answer(&mut entries);
        }
        self.entries = entries;
    }

    pub(super) fn clear_entries(&mut self) {
        self.tree.forget_added();
        self.entries.clear();
    }

    pub(super) fn follow_moves(&mut self, moves: &Moves) {
        let Some(root) = self.folder().map(Path::to_path_buf) else {
            return;
        };
        let root = moves.follow(&root).unwrap_or(root);
        self.tree.moved(&root, moves);
        self.selection.follow(|path| moves.follow_above(path));
    }

    pub(super) fn selected_in(&self, folder: &Path) -> bool {
        self.selection
            .cursor()
            .is_some_and(|cursor| cursor != folder && cursor.starts_with(folder))
    }

    fn close_folder(&mut self, folder: &Path, config: &Config) {
        if self.selected_in(folder) {
            self.selection.set_only(folder);
        }
        self.tree.close(folder);
        self.arrange(config);
    }
}

pub fn outermost(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let all: HashSet<PathBuf> = paths.iter().cloned().collect();
    paths
        .into_iter()
        .filter(|path| !path.ancestors().skip(1).any(|above| all.contains(above)))
        .collect()
}

impl App {
    pub(super) fn awaits_folders(&self) -> bool {
        self.tab()
            .panes
            .iter()
            .any(|pane| pane.expands() && !pane.tree.waiting.is_empty())
    }

    pub(super) fn toggle_folder(&mut self, id: PaneId, folder: &Path) {
        let config = self.config.clone();
        let now = self.now;
        let Some(pane) = self.find_pane_mut(id).filter(|pane| pane.expands()) else {
            return;
        };
        if pane.tree.open.contains(folder) {
            pane.close_folder(folder, &config);
            self.effects.push(Effect::Watch(self.watched()));
        } else {
            pane.tree.open.insert(folder.to_path_buf());
            pane.tree.waiting.insert(folder.to_path_buf(), now);
            let (generation, control) = (pane.generation, pane.control.clone());
            let watch = self.watched();
            self.effects.push(Effect::Branch {
                pane: id,
                generation,
                folder: folder.to_path_buf(),
                control,
                watch: Some(watch),
            });
        }
        self.thumbs_stale = true;
    }

    pub(super) fn close_folders_in(&mut self, place: &Path) {
        for pane in self.tabs.iter_mut().flat_map(|tab| &mut tab.panes) {
            if pane.tree.open.iter().any(|open| open.starts_with(place)) {
                pane.close_folder(place, &self.config);
            }
        }
    }

    pub(super) fn load_branches(&mut self, id: PaneId) {
        let Some(pane) = self.find_pane(id) else {
            return;
        };
        let effects: Vec<Effect> = pane
            .open_folders()
            .map(|folder| Effect::Branch {
                pane: id,
                generation: pane.generation,
                folder: folder.clone(),
                control: pane.control.clone(),
                watch: None,
            })
            .collect();
        self.effects.extend(effects);
    }

    pub(super) fn show_branches(&mut self, id: PaneId) {
        if self
            .find_pane(id)
            .is_some_and(|pane| pane.open_folders().next().is_some())
        {
            self.effects.push(Effect::Watch(self.watched()));
            self.load_branches(id);
        }
    }

    fn moves_folders(&self) -> bool {
        let reverts = |job: &Job| matches!(job.spec, JobSpec::Undo(_) | JobSpec::Redo(_));
        self.renaming > 0 || self.jobs.iter().any(reverts)
    }

    pub(super) fn look_for_moved_folders(&mut self) {
        if self.moves_folders() {
            return;
        }
        let unsure: Vec<PaneId> = self
            .tabs
            .iter_mut()
            .flat_map(|tab| &mut tab.panes)
            .filter_map(|pane| std::mem::take(&mut pane.tree.unsure).then_some(pane.id))
            .collect();
        for id in unsure {
            self.load(id);
        }
    }

    pub(super) fn branched(
        &mut self,
        id: PaneId,
        generation: Generation,
        folder: &Path,
        result: Result<Vec<Entry>, Option<Failure>>,
    ) {
        let config = self.config.clone();
        let moving = self.moves_folders();
        let Some(pane) = self
            .find_pane_mut(id)
            .filter(|pane| pane.generation == generation && pane.tree.open.contains(folder))
        else {
            return;
        };
        pane.tree.waiting.remove(folder);
        let entries = match result {
            Ok(mut entries) => {
                if let Some(hold) = &mut pane.hold {
                    hold.before_the_answer(&mut entries);
                }
                entries
            }
            Err(None) if moving => {
                pane.tree.unsure = true;
                return;
            }
            Err(failure) => {
                pane.close_folder(folder, &config);
                self.thumbs_stale = true;
                if let Some(failure) = failure {
                    self.toast(ToastKind::Error, failure.text);
                }
                return;
            }
        };
        self.thumbs_stale = true;
        self.thumbs_changed(id, &entries);
        let keeps = self.has_menu_on(id);
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let paths: Vec<PathBuf> = entries.iter().map(|entry| entry.path.clone()).collect();
        let launchers = super::opening::launchers(&entries);
        let folders = super::folder_icon::folders(&entries);
        let known = pane.tree.branches.insert(folder.to_path_buf(), entries);
        if known.is_none() || !pane.tree.listing {
            pane.arrange(&config);
        }
        if !pane.select_after.is_empty() && !pane.tree.listing {
            let moved_on = pane.every_selected() != pane.selected_so_far;
            if keeps || moved_on {
                pane.select_after.clear();
            }
        }
        let mut wanted = pane.shown_of(&pane.select_after);
        wanted.retain(|path| path.parent() == Some(folder));
        let selects = !pane.tree.listing && !wanted.is_empty();
        if selects {
            let known: HashSet<&PathBuf> = wanted.iter().collect();
            pane.select_after.retain(|path| !known.contains(path));
            if pane.selects_more {
                wanted.extend(pane.every_selected());
            }
            pane.selection.set_many(wanted);
            pane.selected_so_far = pane.every_selected();
            pane.selects_more = true;
        }
        self.read_tags(id, paths);
        self.describe_folders(id, folders.clone());
        self.count_folders(id, folders);
        self.check_parents(id, BTreeSet::from([folder.to_path_buf()]));
        self.show_launchers(id, launchers);
        if selects {
            self.scroll_to_cursor(id);
        }
    }

    pub(super) fn step_folder(&mut self, motion: Motion) -> bool {
        let pane = self.pane();
        let id = pane.id;
        let Some(index) = pane
            .selection
            .cursor()
            .filter(|_| pane.expands())
            .and_then(|path| pane.index_of(path))
        else {
            return false;
        };
        let Some(entry) = pane.entry(index) else {
            return false;
        };
        let (path, folder) = (entry.path.clone(), entry.is_dir());
        let open = folder && pane.is_open(&path);
        let (toggles, next) = match motion {
            Motion::Right if open => {
                let inside = pane.depth(index + 1) > pane.depth(index);
                (false, inside.then_some(index + 1))
            }
            Motion::Right => (folder, None),
            Motion::Left if open => (true, None),
            Motion::Left => (false, pane.parent_row(index)),
            _ => return false,
        };
        if toggles {
            self.toggle_folder(id, &path);
        }
        let pane = self.pane_mut();
        let next = next.and_then(|index| pane.entry(index).map(|entry| entry.path.clone()));
        if let Some(path) = next {
            pane.selection.set_only(&path);
        }
        self.scroll_to_cursor(id);
        true
    }
}
