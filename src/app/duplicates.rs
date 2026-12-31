use super::effect::{Effect, Emit, Env};
use super::folders::Moves;
use super::menu::MenuEntry;
use super::menus::{check, item};
use super::message::{Failure, Generation, Listing, Message, OpenIn, PaneId, PaneMessage};
use super::pane::{Pane, Status, default_zoom};
use super::{App, ToastKind};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zestfiles_core::config::{Config, ViewMode};
use zestfiles_core::duplicates::{self, Copy, Found, Progress};
use zestfiles_core::format::{Units, size};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::view::{Arrangement, Group, GroupKey, SortKey};
use zestfiles_core::{Control, Entry, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keep {
    Newest,
    Oldest,
}

#[derive(Clone, Debug)]
pub enum DuplicatesMessage {
    Counted(u64, Progress),
    Found(u64, Result<Arc<Found>, Failure>),
    Select(Keep),
    Again,
    Close,
}

#[derive(Clone, Debug)]
pub enum Work {
    Find {
        pane: PaneId,
        number: u64,
        folder: PathBuf,
        hidden: bool,
        control: Control,
    },
    Check {
        pane: PaneId,
        generation: Generation,
        found: Arc<Found>,
        control: Control,
    },
}

pub fn run(work: Work, env: &Env, emit: &Emit) {
    match work {
        Work::Find {
            pane,
            number,
            folder,
            hidden,
            control,
        } => {
            env.outside.visit(&folder);
            let mut without = env.trash.folders();
            without.retain(|trash| !folder.starts_with(trash));
            let task = duplicates::Task {
                root: &folder,
                hidden,
                without: &without,
                drives: &env.drives,
            };
            let tell = |message| emit(Message::Duplicates(pane, message));
            let result = duplicates::find(&task, &control, &|progress| {
                tell(DuplicatesMessage::Counted(number, progress));
            });
            match result {
                Err(Error::Cancelled) => {}
                result => tell(DuplicatesMessage::Found(
                    number,
                    result.map(Arc::new).map_err(Failure::from),
                )),
            }
        }
        Work::Check {
            pane,
            generation,
            found,
            control,
        } => {
            let entries = found.still_there(&control);
            if control.is_cancelled() {
                return;
            }
            let listing = Listing {
                entries,
                trashed: Vec::new(),
                usage: None,
                writable: false,
                snapshots: false,
            };
            emit(Message::Pane(
                pane,
                PaneMessage::Listed(generation, Ok(Box::new(listing))),
            ));
        }
    }
}

struct Task {
    number: u64,
    control: Control,
}

#[derive(Default)]
pub struct Duplicates {
    folder: PathBuf,
    hidden: bool,
    found: Option<Arc<Found>>,
    problem: Option<String>,
    task: Option<Task>,
    again: bool,
    pub progress: Progress,
    sets: HashMap<PathBuf, usize>,
    copies: HashMap<usize, u64>,
}

impl Drop for Duplicates {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Duplicates {
    fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.control.cancel();
        }
    }

    pub(super) fn is_done(&self) -> bool {
        self.task.is_none() && self.found.is_some()
    }

    pub fn is_searching(&self) -> bool {
        self.task.is_some()
    }

    pub fn unread(&self) -> u64 {
        self.found.as_ref().map_or(0, |found| found.unread)
    }

    fn learn(&mut self) {
        self.sets.clear();
        if let Some(found) = &self.found {
            for (at, set) in found.sets.iter().enumerate() {
                self.sets
                    .extend(set.copies.iter().map(|copy| (copy.path.clone(), at)));
            }
        }
    }

    pub(super) fn moved(&mut self, moves: &Moves) {
        let Some(found) = &mut self.found else {
            return;
        };
        let mut fresh = Vec::new();
        for (at, set) in found.sets.iter().enumerate() {
            for copy in &set.copies {
                for path in moves.others(&copy.path) {
                    if !self.sets.contains_key(&path) {
                        self.sets.insert(path.clone(), at);
                        let modified = copy.modified;
                        fresh.push((at, Copy { path, modified }));
                    }
                }
            }
        }
        if !fresh.is_empty() {
            let found = Arc::make_mut(found);
            for (at, copy) in fresh {
                found.sets[at].copies.push(copy);
            }
        }
    }

    pub(super) fn count(&mut self, entries: &[Entry]) {
        self.copies.clear();
        for entry in entries {
            if let Some(set) = self.sets.get(&entry.path) {
                *self.copies.entry(*set).or_default() += 1;
            }
        }
    }

    pub(super) fn spare(&self, entry: &Entry) -> Option<u64> {
        let set = self.sets.get(&entry.path)?;
        let copies = self.copies.get(set).copied()?;
        Some(entry.size.saturating_mul(copies.saturating_sub(1)))
    }

    pub(super) fn arrange(
        &self,
        entries: &[Entry],
        all: &Arrangement,
        matching: &Arrangement,
        units: Units,
    ) -> Arrangement {
        let set = |index: &usize| self.sets.get(&entries[*index].path).copied();
        let mut wanted: HashMap<usize, usize> = HashMap::new();
        for at in matching.order.iter().filter_map(set) {
            let next = wanted.len();
            wanted.entry(at).or_insert(next);
        }
        let mut members: Vec<Vec<usize>> = vec![Vec::new(); wanted.len()];
        for index in &all.order {
            if let Some(place) = set(index).and_then(|at| wanted.get(&at)) {
                members[*place].push(*index);
            }
        }
        let mut arrangement = Arrangement::default();
        for files in members.into_iter().filter(|files| files.len() > 1) {
            let bytes = entries[files[0]].size;
            let spare = bytes.saturating_mul(files.len() as u64 - 1);
            let start = arrangement.order.len();
            arrangement.order.extend(files);
            arrangement.groups.push(Group {
                label: format!(
                    "{} each, {} to free",
                    size(bytes, units),
                    size(spare, units)
                ),
                range: start..arrangement.order.len(),
            });
        }
        arrangement
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub sets: usize,
    pub spare: u64,
    pub whole: usize,
}

impl Pane {
    pub fn duplicates_folder(&self) -> Option<&Path> {
        match self.location() {
            Location::Duplicates(folder) if !self.is_asking() => Some(folder),
            _ => None,
        }
    }

    pub fn is_duplicates(&self) -> bool {
        self.duplicates_folder().is_some()
    }

    pub(super) fn view_for_duplicates(&mut self, config: &Config) {
        if self.duplicates_folder().is_some() {
            self.mode = ViewMode::Details;
            self.zoom = default_zoom(self.mode, config);
            self.group = GroupKey::None;
            self.sort.key = SortKey::Size;
            self.sort.descending = true;
            self.sort.folders_first = false;
        }
    }

    pub(super) fn leave_duplicates(&mut self) {
        let unfinished = self
            .duplicates
            .as_ref()
            .is_some_and(|state| !state.is_done());
        if unfinished && !self.is_duplicates() {
            self.duplicates = None;
        }
    }

    pub fn duplicates_summary(&self) -> Summary {
        let mut summary = Summary::default();
        for group in &self.arrangement.groups {
            let mut entries = group.range.clone().filter_map(|index| self.entry(index));
            let Some(first) = entries.next() else {
                continue;
            };
            let more = group.range.len() as u64 - 1;
            summary.sets += 1;
            summary.spare = summary.spare.saturating_add(first.size * more);
            if self.selection.contains(&first.path)
                && entries.all(|entry| self.selection.contains(&entry.path))
            {
                summary.whole += 1;
            }
        }
        summary
    }

    fn all_but(&self, keep: Keep) -> Vec<PathBuf> {
        let mut chosen = Vec::new();
        for group in &self.arrangement.groups {
            let files: Vec<&Entry> = group
                .range
                .clone()
                .filter_map(|index| self.entry(index))
                .collect();
            let kept = files.iter().copied().reduce(|best, entry| {
                let better = match keep {
                    Keep::Newest => entry.modified > best.modified,
                    Keep::Oldest => entry.modified < best.modified,
                };
                if better { entry } else { best }
            });
            chosen.extend(
                files
                    .iter()
                    .filter(|entry| kept.is_some_and(|kept| kept.path != entry.path))
                    .map(|entry| entry.path.clone()),
            );
        }
        chosen
    }
}

impl App {
    pub(super) fn show_duplicates(&mut self) {
        let pane = self.pane();
        let id = pane.id;
        if let Some(folder) = pane.duplicates_folder() {
            let folder = folder.to_path_buf();
            self.navigate(id, Location::Path(folder));
        } else if let Some(folder) = pane.mapped_folder().filter(|_| !pane.is_asking()) {
            let folder = folder.to_path_buf();
            self.navigate(id, Location::Duplicates(folder));
        } else {
            self.toast(
                ToastKind::Info,
                "Open a folder to look for duplicate files in it",
            );
        }
    }

    pub(super) fn select_copies(&mut self, keep: Keep) {
        let id = self.pane().id;
        if !self.pane().is_duplicates() {
            self.toast(
                ToastKind::Info,
                "Copies are selected in the list of duplicate files",
            );
            return;
        }
        if let Some(pane) = self.find_pane_mut(id) {
            let chosen = pane.all_but(keep);
            pane.selection.set_many(chosen);
        }
    }

    pub(super) fn search_duplicates_again(&mut self) {
        for pane in &mut self.tab_mut().panes {
            if let Some(state) = &mut pane.duplicates {
                state.again = true;
            }
        }
    }

    pub(super) fn hidden_duplicates(&mut self) {
        let panes: Vec<PaneId> = self
            .panes()
            .filter(|pane| pane.is_duplicates())
            .map(|pane| pane.id)
            .collect();
        for id in panes {
            self.load(id);
        }
    }

    pub(super) fn duplicates_moved(&mut self, moves: &Moves) {
        for pane in self.tabs.iter_mut().flat_map(|tab| &mut tab.panes) {
            if let Some(state) = &mut pane.duplicates {
                state.moved(moves);
            }
        }
    }

    pub(super) fn load_duplicates(&mut self, id: PaneId) {
        let hidden = self.config.view.show_hidden;
        let number = self.surveys + 1;
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let Some(folder) = pane.duplicates_folder().map(Path::to_path_buf) else {
            return;
        };
        let (generation, control) = (pane.generation, pane.control.clone());
        let state = pane.duplicates.get_or_insert_default();
        if state.folder != folder {
            **state = Duplicates::default();
            state.again = true;
        }
        let again = std::mem::take(&mut state.again) || state.hidden != hidden;
        if !again {
            if let Some(problem) = &state.problem {
                pane.status = Status::Failed(problem.clone());
            } else if let Some(found) = &state.found {
                let found = found.clone();
                self.effects.push(Effect::Duplicates(Box::new(Work::Check {
                    pane: id,
                    generation,
                    found,
                    control,
                })));
            }
            return;
        }
        state.stop();
        state.folder.clone_from(&folder);
        state.hidden = hidden;
        state.problem = None;
        state.progress = Progress::default();
        let control = Control::new();
        state.task = Some(Task {
            number,
            control: control.clone(),
        });
        self.surveys = number;
        self.effects.push(Effect::Duplicates(Box::new(Work::Find {
            pane: id,
            number,
            folder,
            hidden,
            control,
        })));
    }

    pub(super) fn duplicates_message(&mut self, id: PaneId, message: DuplicatesMessage) {
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let shown = pane.is_duplicates();
        let folder = pane.duplicates_folder().map(Path::to_path_buf);
        let Some(state) = &mut pane.duplicates else {
            return;
        };
        match message {
            DuplicatesMessage::Counted(number, progress) => {
                if state
                    .task
                    .as_ref()
                    .is_some_and(|task| task.number == number)
                {
                    state.progress = progress;
                }
            }
            DuplicatesMessage::Found(number, result) => {
                if state.task.take_if(|task| task.number == number).is_none() {
                    return;
                }
                match result {
                    Ok(found) => state.found = Some(found),
                    Err(failure) => {
                        state.found = None;
                        state.problem = Some(failure.text);
                    }
                }
                state.learn();
                if shown {
                    self.load(id);
                }
            }
            DuplicatesMessage::Select(keep) => {
                self.focus_pane(id);
                self.select_copies(keep);
            }
            DuplicatesMessage::Again => {
                state.again = true;
                self.focus_pane(id);
                self.load(id);
            }
            DuplicatesMessage::Close => {
                self.focus_pane(id);
                if let Some(folder) = folder {
                    self.navigate(id, Location::Path(folder));
                }
            }
        }
    }

    pub(super) fn duplicates_entry(&self) -> MenuEntry {
        let pane = self.pane();
        let offered = pane.is_duplicates() || pane.mapped_folder().is_some();
        check(
            Command::FindDuplicates.title(),
            pane.is_duplicates(),
            Message::Command(Command::FindDuplicates),
        )
        .when(self.chooser.is_none() && offered)
    }

    pub(super) fn duplicates_entry_of(&self, folder: &Path) -> Option<MenuEntry> {
        self.chooser.is_none().then(|| {
            item(
                Command::FindDuplicates.title(),
                "duplicates",
                Message::Go(OpenIn::Here, Location::Duplicates(folder.to_path_buf())),
            )
        })
    }
}
