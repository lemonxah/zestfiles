use super::App;
use super::effect::Effect;
use super::effect::reads::{Folder, Found, Reading, Stamp, Wanted, stamp};
use super::message::{Message, PaneId, PaneMessage};
use super::pane::Pane;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;
use zestfiles_core::config::{Column, Config, FolderSizes, View, ViewMode};
use zestfiles_core::nav::Location;
use zestfiles_core::preview::media::{Media, has_details};
use zestfiles_core::view::{SortKey, Value};
use zestfiles_core::{Control, Entry};

pub const REST: Duration = Duration::from_millis(1200);
const SORTED_LIMIT: usize = 5000;

#[derive(Default)]
pub struct Known {
    sizes: HashMap<PathBuf, Option<u64>>,
    media: HashMap<PathBuf, (Stamp, Media)>,
    asked: HashMap<PathBuf, Stamp>,
    touched: HashSet<PathBuf>,
    renewed: bool,
    checked: bool,
    wanted: Vec<PathBuf>,
    unsorted: bool,
    control: Control,
}

impl Drop for Known {
    fn drop(&mut self) {
        self.control.cancel();
    }
}

impl Known {
    pub fn size(&self, path: &Path) -> Option<u64> {
        self.sizes.get(path).copied().flatten()
    }

    pub fn is_measuring(&self, path: &Path) -> bool {
        self.asked.contains_key(path) && !self.sizes.contains_key(path)
    }

    pub fn media(&self, path: &Path) -> Option<&Media> {
        self.media.get(path).map(|(_, media)| media)
    }

    pub fn value(&self, key: SortKey, entry: &Entry) -> Option<Value> {
        if key == SortKey::Size {
            let size = self.size(&entry.path)?;
            return Some(Value::Number(size.into()));
        }
        self.media(&entry.path)?.value(key)
    }

    pub fn arranged(&mut self) {
        self.checked = false;
        self.unsorted = false;
    }

    fn renew(&mut self) {
        self.renewed = true;
        self.checked = false;
    }

    fn touch(&mut self, paths: &[PathBuf]) -> bool {
        let inside: Vec<PathBuf> = self
            .asked
            .keys()
            .filter(|folder| paths.iter().any(|path| path.starts_with(folder)))
            .cloned()
            .collect();
        let any = !inside.is_empty();
        for folder in inside {
            self.asked.remove(&folder);
            self.touched.insert(folder);
        }
        self.checked &= !any;
        any
    }

    fn take(&mut self, (path, stamp, found): &Reading, key: SortKey) {
        match found {
            Found::Inside(_) => {}
            Found::Size(size) => {
                if self.asked.contains_key(path) {
                    let old = self.sizes.insert(path.clone(), *size);
                    self.unsorted |= key == SortKey::Size && old != Some(*size);
                }
            }
            Found::Media(media) => {
                if let Some(at) = self.wanted.iter().position(|wanted| wanted == path) {
                    self.wanted.remove(at);
                    self.media.insert(path.clone(), (*stamp, (**media).clone()));
                    self.unsorted |= key.is_media();
                }
            }
        }
    }
}

fn shows(pane: &Pane, config: &Config, wanted: impl Fn(Column) -> bool) -> bool {
    pane.mode == ViewMode::Details
        && pane
            .columns(config)
            .iter()
            .any(|entry| wanted(entry.column))
}

impl App {
    pub(super) fn note_use(&mut self, message: &Message) {
        if matches!(
            message,
            Message::Pane(
                _,
                PaneMessage::Pointer(_) | PaneMessage::Scrolled { .. } | PaneMessage::Zoom(_)
            ) | Message::Key { .. }
                | Message::Menu(_)
                | Message::Command(_)
        ) {
            self.used = self.now;
        }
    }

    pub(super) fn is_unsorted(&self) -> bool {
        self.tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .any(|pane| pane.known.unsorted)
    }

    pub(super) fn sort_known(&mut self) {
        let rests = self.now.saturating_duration_since(self.used) >= REST
            && self.drag.is_none()
            && self.menu.is_none()
            && self.dialogs.is_empty();
        let active = self.active;
        for (index, tab) in self.tabs.iter_mut().enumerate() {
            for pane in &mut tab.panes {
                let held = pane.press.is_some() || pane.band.is_some() || pane.rename.is_some();
                if pane.known.unsorted && !held && (rests || index != active) {
                    pane.arrange(&self.config);
                    self.thumbs_stale = true;
                }
            }
        }
    }

    pub(super) fn known_read(&mut self, found: &[Reading]) {
        for (folder, stamp, found) in found {
            if let Found::Inside(pictures) = found {
                self.inside_read(folder, *stamp, pictures.clone());
            }
        }
        for pane in self.tabs.iter_mut().flat_map(|tab| &mut tab.panes) {
            let key = pane.sort.key;
            for reading in found {
                pane.known.take(reading, key);
            }
        }
    }

    pub(super) fn renew_sizes(&mut self) {
        for pane in &mut self.tab_mut().panes {
            pane.known.renew();
        }
    }

    pub(super) fn renew_known(&mut self, id: PaneId) {
        if let Some(pane) = self.find_pane_mut(id) {
            pane.known.renew();
        }
    }

    pub(super) fn touch_sizes(&mut self, paths: &[PathBuf]) {
        for pane in self.tabs.iter_mut().flat_map(|tab| &mut tab.panes) {
            self.thumbs_stale |= pane.known.touch(paths);
        }
    }

    pub(super) fn count_items(&mut self, id: PaneId) {
        let Some(pane) = self.find_pane(id) else {
            return;
        };
        let folders: Vec<PathBuf> = pane
            .listed()
            .filter(|entry| entry.is_dir())
            .map(|entry| entry.path.clone())
            .collect();
        self.count_folders(id, folders);
    }

    pub(super) fn count_folders(&mut self, id: PaneId, folders: Vec<PathBuf>) {
        if self.config.view.folder_sizes != FolderSizes::Items {
            return;
        }
        let Some(pane) = self.find_pane(id) else {
            return;
        };
        if !folders.is_empty() {
            self.effects.push(Effect::Counts {
                pane: id,
                generation: pane.generation,
                folders,
                remote: self.config.view.remote_thumbnails,
                control: pane.control.clone(),
            });
        }
    }

    pub(super) fn known_settings_changed(&mut self, old: &View) {
        let sizes = old.folder_sizes != self.config.view.folder_sizes;
        let remote = old.remote_thumbnails != self.config.view.remote_thumbnails;
        let mut panes = Vec::new();
        for pane in self.tabs.iter_mut().flat_map(|tab| &mut tab.panes) {
            if remote {
                pane.known = Known::default();
            }
            panes.push(pane.id);
        }
        for id in panes.into_iter().filter(|_| sizes) {
            self.count_items(id);
        }
    }

    pub(super) fn request_known(&mut self) {
        let config = &self.config;
        let mut effects = Vec::new();
        let index = self.active.min(self.tabs.len() - 1);
        for pane in &mut self.tabs[index].panes {
            effects.extend(sizes(pane, config));
            effects.extend(media(pane, config));
        }
        self.effects.extend(effects.into_iter().map(Effect::Read));
    }
}

fn sizes(pane: &mut Pane, config: &Config) -> Option<Wanted> {
    if pane.shows_map() {
        return None;
    }
    if std::mem::replace(&mut pane.known.checked, true) {
        return None;
    }
    if config.view.folder_sizes != FolderSizes::Size {
        if !pane.known.asked.is_empty() {
            pane.known = Known::default();
            pane.arrange(config);
            pane.known.checked = true;
        }
        return None;
    }
    if pane.sort.key != SortKey::Size && !shows(pane, config, |column| column == Column::Size) {
        pane.known.checked = false;
        return None;
    }
    let renewed = std::mem::take(&mut pane.known.renewed);
    let touched = std::mem::take(&mut pane.known.touched);
    let known = &pane.known;
    let folders: Vec<Folder> = pane
        .listed()
        .filter(|entry| entry.is_dir() && entry.link_target.is_none())
        .filter(|entry| renewed || known.asked.get(&entry.path) != Some(&stamp(entry)))
        .map(|entry| Folder {
            path: entry.path.clone(),
            stamp: stamp(entry),
            again: renewed || touched.contains(&entry.path),
        })
        .collect();
    if folders.is_empty() {
        return None;
    }
    for folder in &folders {
        pane.known.asked.insert(folder.path.clone(), folder.stamp);
    }
    Some(Wanted::Sizes {
        folders,
        control: pane.known.control.clone(),
    })
}

fn media(pane: &mut Pane, config: &Config) -> Option<Wanted> {
    let is_media = |column: Column| column.sort_key().is_some_and(SortKey::is_media);
    let sorted = pane.sort.key.is_media();
    let real = !matches!(pane.location(), Location::Archive { .. });
    if !real || !sorted && !shows(pane, config, is_media) {
        pane.known.wanted.clear();
        return None;
    }
    let visible = pane
        .geometry(config)
        .visible(pane.offset, pane.viewport.height);
    let shown: HashSet<usize> = visible.iter().copied().collect();
    let rest = (0..pane.len())
        .filter(|index| sorted && !shown.contains(index))
        .take(SORTED_LIMIT);
    let entries: Vec<Entry> = visible
        .iter()
        .copied()
        .chain(rest)
        .filter_map(|index| pane.entry(index))
        .filter(|entry| has_details(entry))
        .filter(|entry| {
            pane.known
                .media
                .get(&entry.path)
                .is_none_or(|(known, _)| *known != stamp(entry))
        })
        .cloned()
        .collect();
    let paths: Vec<PathBuf> = entries.iter().map(|entry| entry.path.clone()).collect();
    if paths.iter().eq(pane.known.wanted.iter()) {
        return None;
    }
    pane.known.wanted = paths;
    (!entries.is_empty()).then(|| Wanted::Media {
        pane: pane.id,
        entries,
        remote: config.view.remote_thumbnails,
        control: pane.known.control.clone(),
    })
}
