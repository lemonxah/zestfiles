use crate::app::compare::Compared;
use crate::app::duplicates::Duplicates;
use crate::app::hold::Hold;
use crate::app::known::Known;
use crate::app::layout::{Geometry, cell_size, with_details};
use crate::app::message::{Generation, PaneId};
use crate::app::space::Map;
use crate::app::tree::{Tree, outermost};
use iced::keyboard::Modifiers;
use iced::{Point, Rectangle, Size};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use zestfiles_core::chooser::Wanted;
use zestfiles_core::config::{Config, ViewMode};
use zestfiles_core::devices::Usage;
use zestfiles_core::nav::{History, Location};
use zestfiles_core::search::{Outcome, Query, Scope, Source};
use zestfiles_core::selection::{Layout, Selection};
use zestfiles_core::session::Session;
use zestfiles_core::trash::TrashItem;
use zestfiles_core::vcs::Repository;
use zestfiles_core::view::{Arrangement, Filter, GroupKey, Sort, SortKey, Value, arrange};
use zestfiles_core::{Control, Entry};

pub use zestfiles_core::search::{Form as SearchForm, Period};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug, Default)]
pub struct SearchState {
    pub query: Query,
    pub running: bool,
    pub found: usize,
    pub problem: Option<String>,
    pub form: SearchForm,
    pub scope: Scope,
    pub read_disks: bool,
    pub source: Option<Source>,
    pub outcome: Outcome,
    pub saved: Option<String>,
    pub returns: bool,
    pub checking: bool,
    pub waiting: HashSet<PathBuf>,
    pub waiting_folders: HashSet<PathBuf>,
}

impl SearchState {
    pub fn is_asking(&self) -> bool {
        self.query.has_text() || self.query.has_filters()
    }

    pub fn with(&self, query: Query) -> Self {
        Self {
            query,
            form: self.form.clone(),
            scope: self.scope,
            read_disks: self.read_disks,
            returns: self.returns,
            ..Self::default()
        }
    }

    pub fn begin(&mut self) {
        self.running = true;
        self.found = 0;
        self.problem = None;
        self.source = None;
        self.outcome = Outcome::default();
        self.checking = false;
        self.waiting.clear();
        self.waiting_folders.clear();
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocationEdit {
    pub text: String,
    pub completions: Vec<String>,
    pub highlighted: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineRename {
    pub path: PathBuf,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Press {
    pub path: PathBuf,
    pub start: Point,
    pub collapse: bool,
    pub frame: Option<(Point, Vec<PathBuf>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Band {
    pub start: Point,
    pub end: Point,
    pub base: Vec<PathBuf>,
    pub pull: f32,
}

impl Band {
    pub fn area(&self) -> Rectangle {
        Rectangle::new(
            Point::new(self.start.x.min(self.end.x), self.start.y.min(self.end.y)),
            Size::new(
                (self.start.x - self.end.x).abs(),
                (self.start.y - self.end.y).abs(),
            ),
        )
    }
}

pub struct Pane {
    pub id: PaneId,
    pub history: History,
    pub status: Status,
    pub generation: Generation,
    pub control: Control,
    pub entries: Vec<Entry>,
    pub arrangement: Arrangement,
    pub selection: Selection,
    pub mode: ViewMode,
    pub sort: Sort,
    pub group: GroupKey,
    pub zoom: u32,
    pub filter: Option<String>,
    pub search: Option<SearchState>,
    pub location_edit: Option<LocationEdit>,
    pub rename: Option<InlineRename>,
    pub missed: BTreeSet<PathBuf>,
    pub hold: Option<Hold>,
    pub trashed: HashMap<PathBuf, TrashItem>,
    pub usage: Option<Usage>,
    pub map: Option<Box<Map>>,
    pub duplicates: Option<Box<Duplicates>>,
    pub compared: Option<Box<Compared>>,
    pub writable: bool,
    pub snapshots: bool,
    pub administrator: bool,
    pub read_only: HashSet<PathBuf>,
    pub granted: HashSet<PathBuf>,
    pub repository: Option<Repository>,
    pub counts: HashMap<PathBuf, usize>,
    pub known: Known,
    pub(super) tree: Tree,
    pub tags: HashMap<PathBuf, Vec<String>>,
    pub lines: HashMap<PathBuf, (usize, String)>,
    pub offset: f32,
    pub origin: Point,
    pub viewport: Size,
    pub slow: bool,
    pub pointer: Option<Point>,
    pub hovered: Option<usize>,
    pub press: Option<Press>,
    pub(super) clicks: [Option<PathBuf>; 2],
    pub band: Option<Band>,
    pub select_after: Vec<PathBuf>,
    pub choices_before: u64,
    pub selects_more: bool,
    pub positions: HashMap<Location, (f32, Option<PathBuf>)>,
    pub wanted: Option<Wanted>,
    typed: Option<(String, Instant)>,
}

impl Pane {
    pub fn new(id: PaneId, location: Location, config: &Config, viewport: Size) -> Self {
        let mut pane = Self {
            id,
            history: History::new(location),
            status: Status::Loading,
            generation: 0,
            control: Control::default(),
            entries: Vec::new(),
            arrangement: Arrangement::default(),
            selection: Selection::default(),
            mode: config.view.mode,
            sort: config.view.sort,
            group: config.view.group,
            zoom: 0,
            filter: None,
            search: None,
            location_edit: None,
            rename: None,
            missed: BTreeSet::new(),
            hold: None,
            trashed: HashMap::new(),
            usage: None,
            map: None,
            duplicates: None,
            compared: None,
            writable: false,
            snapshots: false,
            administrator: false,
            read_only: HashSet::new(),
            granted: HashSet::new(),
            repository: None,
            counts: HashMap::new(),
            known: Known::default(),
            tree: Tree::default(),
            tags: HashMap::new(),
            lines: HashMap::new(),
            offset: 0.0,
            origin: Point::ORIGIN,
            viewport,
            slow: false,
            pointer: None,
            hovered: None,
            press: None,
            clicks: [None, None],
            band: None,
            select_after: Vec::new(),
            choices_before: 0,
            selects_more: false,
            positions: HashMap::new(),
            wanted: None,
            typed: None,
        };
        pane.zoom = default_zoom(pane.mode, config);
        pane
    }

    pub fn location(&self) -> &Location {
        self.history.current()
    }

    pub fn folder(&self) -> Option<&Path> {
        self.location().path()
    }

    pub fn lists_everything(&self) -> bool {
        self.status == Status::Ready && self.folder().is_some() && !self.is_asking()
    }

    pub fn accepts_files(&self) -> bool {
        self.folder().is_some() && self.can_change() && self.search.is_none()
    }

    pub fn found(&self, search: &SearchState) -> usize {
        if self.wanted.is_some() {
            self.len()
        } else {
            search.found
        }
    }

    pub fn has_results(&self) -> bool {
        self.search.as_ref().is_some_and(|search| search.found > 0)
    }

    pub fn shows_folders(&self) -> bool {
        self.has_results()
            || matches!(
                self.location(),
                Location::Recent
                    | Location::Tag(_)
                    | Location::Search { .. }
                    | Location::Largest(_)
                    | Location::Duplicates(_)
            )
    }

    pub fn is_listed(&self) -> bool {
        self.status == Status::Ready && !self.is_asking()
    }

    pub fn is_waiting(&self) -> bool {
        match &self.search {
            Some(search) if search.running => search.found == 0,
            _ => self.status == Status::Loading,
        }
    }

    pub fn apply_view(&mut self, session: &Session, config: &Config) {
        let saved = self
            .folder()
            .filter(|_| config.behaviour.remember_folders)
            .and_then(|path| session.folder(path));
        match saved {
            Some(view) => {
                self.mode = view.mode;
                self.sort = view.sort;
                self.group = view.group;
                self.zoom = view.zoom.unwrap_or_else(|| default_zoom(view.mode, config));
            }
            None => {
                self.mode = config.view.mode;
                self.sort = config.view.sort;
                self.group = config.view.group;
                self.zoom = default_zoom(self.mode, config);
            }
        }
        let newest = match self.location() {
            Location::Recent => Some(SortKey::Modified),
            Location::Trash => Some(SortKey::Deleted),
            _ => None,
        };
        if let Some(key) = newest {
            self.sort.key = key;
            self.sort.descending = true;
            self.sort.folders_first = false;
        }
        self.view_for_map(config);
        self.view_for_duplicates(config);
    }

    pub fn shows_hidden(&self, config: &Config) -> bool {
        let asked = |search: &SearchState| search.query.hidden;
        config.view.show_hidden || self.shows_map() || self.search.as_ref().is_some_and(asked)
    }

    pub fn arrange(&mut self, config: &Config) {
        let filter = Filter {
            show_hidden: self.shows_hidden(config) || self.is_duplicates(),
            pattern: self.filter.clone().unwrap_or_default(),
        };
        let now = SystemTime::now();
        self.tree.take_added(&mut self.entries);
        self.fill_map();
        let mapped = self.shows_map();
        let map = self.map.as_ref().filter(|_| mapped);
        let listed = self.is_duplicates();
        if let Some(state) = self.duplicates.as_mut().filter(|_| listed) {
            state.count(&self.entries);
        }
        let duplicates = self.duplicates.as_ref().filter(|_| listed);
        let known = |entry: &Entry| match self.sort.key {
            SortKey::Size if let Some(state) = duplicates => {
                state.spare(entry).map(|bytes| Value::Number(bytes.into()))
            }
            SortKey::Size if let Some(map) = map => map
                .taken(&entry.path)
                .map(|bytes| Value::Number(bytes.into())),
            SortKey::Deleted => self.trashed.get(&entry.path)?.deleted.map(Into::into),
            key => self.known.value(key, entry),
        };
        let wanted = self.wanted.as_ref();
        let compared = self.compared.as_ref();
        let keep = |entries: &[Entry], arrangement: Arrangement| {
            let kept = match wanted {
                Some(wanted) => wanted.keep(entries, arrangement),
                None => arrangement,
            };
            match compared {
                Some(compared) => compared.keep(entries, kept),
                None => kept,
            }
        };
        let every = Filter {
            pattern: String::new(),
            ..filter.clone()
        };
        self.arrangement = if let Some(state) = duplicates {
            let sorted = |filter| {
                arrange(
                    &self.entries,
                    filter,
                    &self.sort,
                    GroupKey::None,
                    now,
                    &known,
                )
            };
            let units = config.view.units;
            state.arrange(&self.entries, &sorted(&every), &sorted(&filter), units)
        } else if self.open_folders().next().is_some() {
            let whole = arrange(&self.entries, &every, &self.sort, self.group, now, &known);
            let whole = keep(&self.entries, whole);
            let order = |entries: &[Entry]| {
                let level = arrange(entries, &every, &self.sort, GroupKey::None, now, &known);
                keep(entries, level).order
            };
            self.tree
                .grow(&mut self.entries, whole, &filter.pattern, &order)
        } else {
            let whole = arrange(&self.entries, &filter, &self.sort, self.group, now, &known);
            keep(&self.entries, whole)
        };
        if let Some(hold) = &self.hold {
            let folder = self
                .folder()
                .filter(|_| self.open_folders().next().is_some());
            let (held, depths) = hold.apply(&self.entries, &self.arrangement, folder);
            self.arrangement = held;
            self.tree.hold(depths);
        }
        self.known.arranged();
        self.hovered = None;
        let order: Vec<&Path> = self
            .arrangement
            .order
            .iter()
            .map(|index| self.entries[*index].path.as_path())
            .collect();
        self.selection.retain_existing(&order);
        if let Some(rename) = &self.rename
            && self.index_of(&rename.path).is_none()
        {
            self.rename = None;
        }
    }

    pub fn len(&self) -> usize {
        self.arrangement.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.arrangement.order.is_empty()
    }

    pub fn entry(&self, index: usize) -> Option<&Entry> {
        self.entries.get(*self.arrangement.order.get(index)?)
    }

    pub fn listed(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter()
    }

    pub fn find(&self, path: &Path) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.path == path)
    }

    pub(super) fn by_path(&self) -> HashMap<&Path, &Entry> {
        self.entries
            .iter()
            .map(|entry| (entry.path.as_path(), entry))
            .collect()
    }

    pub fn index_of(&self, path: &Path) -> Option<usize> {
        self.arrangement
            .order
            .iter()
            .position(|index| self.entries[*index].path == path)
    }

    pub(super) fn select_later(&mut self, paths: Vec<PathBuf>) {
        self.select_after = paths;
        self.choices_before = self.selection.choices();
    }

    pub(super) fn chose_others(&self) -> bool {
        self.selection.choices() != self.choices_before
    }

    pub(super) fn shown_of(&self, paths: &[PathBuf]) -> Vec<PathBuf> {
        if paths.is_empty() {
            return Vec::new();
        }
        let shown: HashSet<&Path> = self.order().into_iter().collect();
        paths
            .iter()
            .filter(|path| shown.contains(path.as_path()))
            .cloned()
            .collect()
    }

    pub fn order(&self) -> Vec<&Path> {
        self.arrangement
            .order
            .iter()
            .map(|index| self.entries[*index].path.as_path())
            .collect()
    }

    pub fn selected(&self) -> Vec<&Entry> {
        if self.selection.is_empty() {
            return Vec::new();
        }
        self.arrangement
            .order
            .iter()
            .map(|index| &self.entries[*index])
            .filter(|entry| self.selection.contains(&entry.path))
            .collect()
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        outermost(self.every_selected())
    }

    pub fn every_selected(&self) -> Vec<PathBuf> {
        self.selected()
            .into_iter()
            .map(|entry| entry.path.clone())
            .collect()
    }

    pub fn band_base(&self, modifiers: Modifiers) -> Vec<PathBuf> {
        if modifiers.control() || modifiers.shift() {
            self.every_selected()
        } else {
            Vec::new()
        }
    }

    pub fn with_selection<T>(&mut self, work: impl FnOnce(&mut Selection, &[&Path]) -> T) -> T {
        let order: Vec<&Path> = self
            .arrangement
            .order
            .iter()
            .map(|index| self.entries[*index].path.as_path())
            .collect();
        work(&mut self.selection, &order)
    }

    pub fn geometry(&self, config: &Config) -> Geometry {
        let icon = self.zoom as f32;
        let font = config.appearance.font_size;
        let lines = match (self.shows_folders(), self.mode) {
            (false, _) => 0,
            (true, ViewMode::Icons) if !self.lines.is_empty() => 2,
            _ => 1,
        };
        let cell = cell_size(self.mode, icon, font, config.appearance.compact_rows);
        let cell = with_details(self.mode, cell, icon, font, lines);
        Geometry::new(
            self.mode,
            cell,
            self.viewport.width,
            self.len(),
            &self.arrangement.groups,
        )
    }

    pub fn area(&self) -> Rectangle {
        Rectangle::new(self.origin, self.viewport)
    }

    pub fn item_at(&self, geometry: &Geometry, window: Point) -> Option<usize> {
        if !self.area().contains(window) {
            return None;
        }
        geometry.item(Point::new(
            window.x - self.origin.x,
            window.y - self.origin.y + self.offset,
        ))
    }

    pub fn settle(&mut self, config: &Config) -> bool {
        let geometry = self.geometry(config);
        let limit = (geometry.height - self.viewport.height).max(0.0);
        let beyond = self.offset > limit;
        self.offset = self.offset.min(limit);
        self.hovered = self
            .pointer
            .filter(|_| self.band.is_none())
            .and_then(|pointer| self.item_at(&geometry, pointer));
        beyond
    }

    pub fn layout(&self, config: &Config) -> Layout {
        let geometry = self.geometry(config);
        Layout {
            columns: geometry.columns,
            rows_per_page: geometry.rows_per_page(self.viewport.height),
        }
    }

    pub fn typed(&mut self, text: &str, now: Instant) -> String {
        let so_far = match self.typed.take() {
            Some((typed, at)) if now.duration_since(at) < Duration::from_millis(1000) => typed,
            _ => String::new(),
        };
        let typed = so_far + text;
        self.typed = Some((typed.clone(), now));
        typed
    }

    pub fn is_typing(&self, now: Instant) -> bool {
        self.typed
            .as_ref()
            .is_some_and(|(_, at)| now.duration_since(*at) < Duration::from_millis(1000))
    }
}

pub fn default_zoom(mode: ViewMode, config: &Config) -> u32 {
    match mode {
        ViewMode::Icons => config.view.icon_size,
        ViewMode::Compact => config.view.compact_icon_size,
        ViewMode::Details => config.view.details_icon_size,
    }
}

pub const ZOOM_STEPS: [u32; 10] = [16, 22, 32, 48, 64, 80, 96, 128, 192, 256];

pub fn zoom_step(current: u32, by: i32) -> u32 {
    let next = if by > 0 {
        ZOOM_STEPS.iter().copied().find(|step| *step > current)
    } else {
        ZOOM_STEPS
            .iter()
            .rev()
            .copied()
            .find(|step| *step < current)
    };
    next.unwrap_or(current)
}
