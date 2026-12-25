use super::effect::Effect;
use super::effect::reads::{Stamp, Wanted, stamp};
use super::pane::Pane;
use super::{App, Thumb};
use iced::widget::image::Handle;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use zestfiles_core::config::ViewMode;
use zestfiles_core::nav::Location;
use zestfiles_core::{Control, Entry};

pub const MOST: usize = 4;
pub const LEAST_ZOOM: u32 = 48;
const LIMIT: usize = 4000;
const PANES: usize = 2;

#[derive(Default)]
pub struct Inside {
    known: HashMap<PathBuf, ([Option<Stamp>; PANES], Vec<Entry>)>,
    wanted: Vec<PathBuf>,
    control: Control,
}

impl Drop for Inside {
    fn drop(&mut self) {
        self.control.cancel();
    }
}

impl Inside {
    fn pictures(&self, folder: &Path) -> &[Entry] {
        self.known
            .get(folder)
            .map_or(&[], |(_, pictures)| pictures.as_slice())
    }

    fn is_new(&self, folder: &Entry) -> bool {
        self.known
            .get(&folder.path)
            .is_none_or(|(known, _)| !known.contains(&Some(stamp(folder))))
    }

    pub(super) fn renew(&mut self) {
        for (stamps, _) in self.known.values_mut() {
            *stamps = [None; PANES];
        }
        self.wanted.clear();
    }

    pub(super) fn touch(&mut self, folders: &[PathBuf]) {
        for folder in folders {
            if let Some((stamps, _)) = self.known.get_mut(folder) {
                *stamps = [None; PANES];
            }
            self.wanted.retain(|wanted| wanted != folder);
        }
    }

    fn put(&mut self, folder: &Path, stamp: Stamp, pictures: Vec<Entry>) -> Vec<PathBuf> {
        self.wanted.retain(|wanted| wanted != folder);
        if self.known.len() >= LIMIT {
            self.known.clear();
        }
        let (stamps, shown) = self.known.entry(folder.to_path_buf()).or_default();
        *stamps = [Some(stamp), stamps[0]];
        let old = std::mem::replace(shown, pictures.clone());
        old.iter()
            .filter(|old| {
                pictures.iter().all(|new| {
                    new.path != old.path || (new.modified, new.size) != (old.modified, old.size)
                })
            })
            .map(|old| old.path.clone())
            .collect()
    }
}

impl App {
    fn looks_inside(&self, pane: &Pane, folder: &Entry) -> bool {
        self.config.view.folder_previews
            && self.config.view.thumbnails
            && pane.mode == ViewMode::Icons
            && pane.zoom >= LEAST_ZOOM
            && !matches!(pane.location(), Location::Archive { .. })
            && folder.is_dir()
            && folder.link_target.is_none()
    }

    pub(super) fn pictures_inside(&self, pane: &Pane, folder: &Entry) -> &[Entry] {
        if self.looks_inside(pane, folder) {
            self.inside.pictures(&folder.path)
        } else {
            &[]
        }
    }

    pub fn previews_inside(&self, pane: &Pane, folder: &Entry) -> Vec<Handle> {
        self.pictures_inside(pane, folder)
            .iter()
            .filter_map(|picture| match self.thumbs.get(&picture.path) {
                Some(Thumb::Ready(_, handle)) => Some(handle.clone()),
                _ => None,
            })
            .collect()
    }

    pub(super) fn inside_read(&mut self, folder: &Path, stamp: Stamp, pictures: Vec<Entry>) {
        for path in self.inside.put(folder, stamp, pictures) {
            self.thumbs.remove(&path);
        }
        self.thumbs_stale = true;
    }

    pub(super) fn request_inside(&mut self) {
        let mut folders: Vec<Entry> = Vec::new();
        for pane in &self.tab().panes {
            let shown = pane
                .geometry(&self.config)
                .visible(pane.offset, pane.viewport.height);
            folders.extend(
                shown
                    .into_iter()
                    .filter_map(|index| pane.entry(index))
                    .filter(|entry| self.looks_inside(pane, entry))
                    .filter(|entry| self.inside.is_new(entry))
                    .cloned(),
            );
        }
        let mut seen = HashSet::new();
        folders.retain(|entry| seen.insert(entry.path.clone()));
        if folders
            .iter()
            .map(|entry| &entry.path)
            .eq(&self.inside.wanted)
        {
            return;
        }
        self.inside.control.cancel();
        self.inside.control = Control::default();
        self.inside.wanted = folders.iter().map(|entry| entry.path.clone()).collect();
        if folders.is_empty() {
            return;
        }
        self.effects.push(Effect::Read(Wanted::Inside {
            folders,
            limit: self.config.view.thumbnail_limit_mb.saturating_mul(1 << 20),
            control: self.inside.control.clone(),
        }));
    }
}
