use super::App;
use super::effect::{Effect, JobSpec};
use super::folders::moved_path;
use super::message::{Generation, JobDone, PaneId};
use super::pane::Pane;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use zestfiles_core::config::Config;
use zestfiles_core::search::{Area, Hit, Query};
use zestfiles_core::undo::Change;
use zestfiles_core::{Control, Entry};

const WATCHED: usize = 256;

#[derive(Clone, Debug)]
pub struct Recheck {
    pub pane: PaneId,
    pub generation: Generation,
    pub area: Area,
    pub query: Box<Query>,
    pub shown: Vec<PathBuf>,
    pub fresh: Vec<PathBuf>,
    pub folders: Vec<PathBuf>,
    pub contents: bool,
    pub foreign: bool,
    pub renames_only: bool,
    pub control: Control,
}

#[derive(Clone, Debug)]
pub struct Checked {
    pub generation: Generation,
    pub asked: Vec<PathBuf>,
    pub hits: Vec<Hit>,
    pub changed: bool,
}

#[derive(Default)]
struct Look {
    shown: Vec<PathBuf>,
    fresh: Vec<PathBuf>,
    folders: Vec<PathBuf>,
}

pub(super) fn mentioned(changes: &[Change]) -> (HashSet<PathBuf>, Vec<(PathBuf, PathBuf)>) {
    let mut paths = HashSet::new();
    let mut moves = Vec::new();
    for change in changes {
        match change {
            Change::Created(path)
            | Change::Mode { path, .. }
            | Change::Group { path, .. }
            | Change::Made { path, .. }
            | Change::Removed { path, .. } => {
                paths.insert(path.clone());
            }
            Change::Copied { to, .. } => {
                paths.insert(to.clone());
            }
            Change::Moved { from, to } => {
                paths.extend([from.clone(), to.clone()]);
                moves.push((from.clone(), to.clone()));
            }
            Change::Linked { link, .. } => {
                paths.insert(link.clone());
            }
            Change::Trashed(item) | Change::Restored(item) => {
                paths.insert(item.original.clone());
            }
        }
    }
    (paths, moves)
}

pub(super) fn is_under(path: &Path, folders: &HashSet<PathBuf>) -> bool {
    path.ancestors().any(|folder| folders.contains(folder))
}

impl Pane {
    pub fn result_folders(&self) -> HashSet<&Path> {
        let mut folders = HashSet::new();
        if self.is_asking() {
            for entry in &self.entries {
                folders.extend(entry.path.parent());
                if folders.len() >= WATCHED {
                    break;
                }
            }
        }
        folders
    }
}

impl App {
    fn searching_panes(&self) -> Vec<PaneId> {
        self.tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter(|pane| pane.is_asking())
            .map(|pane| pane.id)
            .collect()
    }

    pub(super) fn results_changed(&mut self, changes: &[Change], others: &[PathBuf]) {
        let (mut paths, moves) = mentioned(changes);
        let folders: Vec<PathBuf> = paths.iter().cloned().collect();
        paths.extend(others.iter().cloned());
        if paths.is_empty() {
            return;
        }
        for id in self.searching_panes() {
            let Some(pane) = self.find_pane_mut(id) else {
                continue;
            };
            let mut shown = Vec::new();
            let mut fresh: HashSet<PathBuf> = paths.clone();
            let mut chosen = Vec::new();
            for entry in &pane.entries {
                if !is_under(&entry.path, &paths) {
                    continue;
                }
                shown.push(entry.path.clone());
                let targets: Vec<PathBuf> = moves
                    .iter()
                    .flat_map(|(from, to)| {
                        [
                            moved_path(&entry.path, from, to),
                            moved_path(&entry.path, to, from),
                        ]
                    })
                    .flatten()
                    .collect();
                if pane.selection.contains(&entry.path) {
                    chosen.extend(targets.iter().cloned());
                }
                fresh.extend(targets);
            }
            for path in &shown {
                fresh.remove(path);
            }
            if !chosen.is_empty() && pane.hold.is_none() {
                pane.select_after = chosen;
            }
            let look = Look {
                shown,
                fresh: fresh.into_iter().collect(),
                folders: folders.clone(),
            };
            self.recheck(id, look, true, false);
        }
    }

    pub(super) fn results_of_job(&mut self, spec: &JobSpec, done: &JobDone) {
        let mut others: Vec<PathBuf> = Vec::new();
        let mut changes = done.changes.clone();
        match spec {
            JobSpec::Transfer { sources, .. } => others.extend(sources.iter().cloned()),
            JobSpec::GoOn { items, .. } => {
                others.extend(items.iter().map(|item| item.source.clone()));
            }
            JobSpec::Trash(paths) | JobSpec::Delete(paths) | JobSpec::Leftovers(paths) => {
                others.extend(paths.iter().cloned());
            }
            JobSpec::Undo(record) | JobSpec::Redo(record) => {
                changes.extend(record.changes.iter().cloned());
            }
            _ => {}
        }
        others.extend(done.touched.iter().chain(&done.targets).cloned());
        self.results_changed(&changes, &others);
    }

    pub(super) fn results_touched(&mut self, touched: &[PathBuf]) {
        let paths: HashSet<PathBuf> = touched.iter().cloned().collect();
        for id in self.searching_panes() {
            let Some(pane) = self.find_pane(id) else {
                continue;
            };
            let shown: HashSet<&Path> = pane
                .entries
                .iter()
                .map(|entry| entry.path.as_path())
                .filter(|path| is_under(path, &paths))
                .collect();
            let folders = pane.result_folders();
            let fresh: Vec<PathBuf> = paths
                .iter()
                .filter(|path| {
                    !shown.contains(path.as_path())
                        && (path.parent().is_some_and(|folder| folders.contains(folder))
                            || path.parent() == pane.folder())
                })
                .cloned()
                .collect();
            let shown: Vec<PathBuf> = shown.into_iter().map(Path::to_path_buf).collect();
            if !shown.is_empty() || !fresh.is_empty() {
                let look = Look {
                    shown,
                    folders: fresh.clone(),
                    fresh,
                };
                self.recheck(id, look, true, true);
            }
        }
    }

    pub(super) fn recheck_results(&mut self) {
        for id in self.searching_panes() {
            let shown: Vec<PathBuf> = self
                .find_pane(id)
                .into_iter()
                .flat_map(|pane| &pane.entries)
                .map(|entry| entry.path.clone())
                .collect();
            if !shown.is_empty() {
                let look = Look {
                    shown,
                    ..Look::default()
                };
                self.recheck(id, look, false, false);
            }
        }
    }

    fn recheck(&mut self, id: PaneId, look: Look, contents: bool, foreign: bool) {
        let Some(area) = self.find_pane(id).and_then(|pane| self.search_area(pane)) else {
            return;
        };
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let (generation, control) = (pane.generation, pane.control.clone());
        let renaming = pane.hold.is_some();
        let Some(search) = &mut pane.search else {
            return;
        };
        if search.running || search.checking || renaming {
            if contents {
                search.waiting.extend(look.shown);
                search.waiting.extend(look.fresh);
                search.waiting_folders.extend(look.folders);
            }
            return;
        }
        search.checking = true;
        let renames_only = foreign && search.query.contents;
        let query = Box::new(search.query.clone());
        self.effects.push(Effect::Recheck(Box::new(Recheck {
            pane: id,
            generation,
            area,
            query,
            shown: look.shown,
            fresh: look.fresh,
            folders: look.folders,
            contents,
            foreign,
            renames_only,
            control,
        })));
    }

    pub(super) fn recheck_waiting(&mut self, id: PaneId) {
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let Some(search) = &mut pane.search else {
            return;
        };
        let waiting = std::mem::take(&mut search.waiting);
        let folders = std::mem::take(&mut search.waiting_folders);
        if waiting.is_empty() {
            return;
        }
        let shown = pane
            .entries
            .iter()
            .filter(|entry| is_under(&entry.path, &waiting))
            .map(|entry| entry.path.clone())
            .collect();
        let look = Look {
            shown,
            fresh: waiting.into_iter().collect(),
            folders: folders.into_iter().collect(),
        };
        self.recheck(id, look, true, false);
    }

    pub(super) fn rechecked(
        &mut self,
        id: PaneId,
        Checked {
            generation,
            asked,
            hits,
            changed,
        }: Checked,
    ) {
        let config = self.config.clone();
        if self.current(id, generation).is_none() {
            return;
        }
        let entries: Vec<Entry> = hits.iter().map(|hit| hit.entry.clone()).collect();
        self.thumbs_changed(id, &entries);
        let Some(pane) = self.current(id, generation) else {
            return;
        };
        if let Some(search) = &mut pane.search {
            search.checking = false;
        }
        let known: HashMap<&Path, &Entry> = if changed {
            HashMap::new()
        } else {
            pane.entries
                .iter()
                .map(|entry| (entry.path.as_path(), entry))
                .collect()
        };
        let fresh: Vec<Entry> = entries
            .into_iter()
            .filter(|entry| known.get(entry.path.as_path()) != Some(&entry))
            .collect();
        self.apply_check(id, asked, hits, &config);
        self.read_tags(id, fresh.iter().map(|entry| entry.path.clone()).collect());
        self.show_launchers(id, super::opening::launchers(&fresh));
        self.describe_folders(id, super::folder_icon::folders(&fresh));
        self.check_parents(id, super::access::parents(&fresh));
        self.recheck_waiting(id);
    }

    fn apply_check(&mut self, id: PaneId, asked: Vec<PathBuf>, hits: Vec<Hit>, config: &Config) {
        let keeps = self.has_menu_on(id);
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let asked: HashSet<PathBuf> = asked.into_iter().collect();
        let mut hits: HashMap<PathBuf, Hit> = hits
            .into_iter()
            .map(|hit| (hit.entry.path.clone(), hit))
            .collect();
        let mut gone = Vec::new();
        let mut changed = false;
        let lines = &mut pane.lines;
        pane.entries.retain_mut(|entry| {
            if !asked.contains(&entry.path) && !hits.contains_key(&entry.path) {
                return true;
            }
            let Some(hit) = hits.remove(&entry.path) else {
                gone.push(entry.path.clone());
                lines.remove(&entry.path);
                return false;
            };
            if let Some(line) = hit.line {
                changed |= lines.get(&entry.path) != Some(&line);
                lines.insert(entry.path.clone(), line);
            }
            changed |= *entry != hit.entry;
            *entry = hit.entry;
            true
        });
        if !changed && gone.is_empty() && hits.is_empty() {
            pane.select_after.clear();
            return;
        }
        if pane.select_after.is_empty()
            && let ([gone], 1) = (gone.as_slice(), hits.len())
            && pane.selection.contains(gone)
        {
            pane.select_after = hits.keys().cloned().collect();
        }
        for (path, hit) in hits {
            if let Some(line) = hit.line {
                pane.lines.insert(path, line);
            }
            pane.entries.push(hit.entry);
        }
        let found = pane.entries.len();
        if let Some(search) = &mut pane.search {
            search.found = found;
        }
        pane.arrange(config);
        let wanted: Vec<PathBuf> = std::mem::take(&mut pane.select_after)
            .into_iter()
            .filter(|path| !keeps && pane.index_of(path).is_some())
            .collect();
        if !wanted.is_empty() {
            pane.selection.set_many(wanted);
            self.scroll_to_cursor(id);
        }
        self.thumbs_stale = true;
        self.effects.push(Effect::Watch(self.watched()));
    }
}
