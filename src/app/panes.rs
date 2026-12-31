use super::effect::Effect;
use super::folder_icon::folders;
use super::lookups::{Lookup, Reason};
use super::menu::Menu;
use super::message::{Message, OpenIn, PaneId, PaneMessage};
use super::pane::{LocationEdit, SearchForm, Status, default_zoom, zoom_step};
use super::{App, Drag, ToastKind, ids};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use zestfiles_core::Control;
use zestfiles_core::config::ViewMode;
use zestfiles_core::nav::{Input, Location, guess};
use zestfiles_core::search::Query;
use zestfiles_core::session::FolderView;

impl App {
    pub fn load(&mut self, id: PaneId) {
        if self.is_held(id) {
            return;
        }
        self.follow_in_tree();
        self.survey(id);
        let watch = self.watched();
        let area = self.find_pane(id).and_then(|pane| self.search_area(pane));
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        pane.control.cancel();
        pane.control = Control::default();
        pane.generation += 1;
        if pane.entries.is_empty() {
            pane.status = Status::Loading;
        }
        if pane.is_largest() {
            pane.tree.listing(false);
            self.load_largest(id);
            return;
        }
        if pane.is_duplicates() {
            pane.tree.listing(false);
            self.load_duplicates(id);
            return;
        }
        let effect = match &mut pane.search {
            Some(search) if search.is_asking() => {
                let Some(area) = area else {
                    return;
                };
                search.begin();
                Effect::Search {
                    pane: id,
                    generation: pane.generation,
                    area,
                    query: Box::new(search.query.clone()),
                    control: pane.control.clone(),
                    delay: Duration::from_millis(250),
                }
            }
            _ => Effect::List {
                pane: id,
                generation: pane.generation,
                location: pane.history.current().clone(),
                control: pane.control.clone(),
                watch,
            },
        };
        let lists = matches!(effect, Effect::List { .. });
        self.effects.push(effect);
        if let Some(pane) = self.find_pane_mut(id) {
            pane.tree.listing(lists);
        }
        if lists {
            self.load_branches(id);
        }
        if self.find_pane(id).map(|pane| pane.location()) == Some(&Location::Network)
            && !self.sidebar.discovered
        {
            self.discover();
        }
    }

    pub fn navigate(&mut self, id: PaneId, location: Location) {
        let location = self.settled(location);
        let came_from = self.find_pane(id).and_then(|pane| {
            let folder = self.place_of(pane.location())?;
            let above = self.place_of(&location)?;
            folder
                .ancestors()
                .find(|inner| inner.parent() == Some(&above))
                .map(Path::to_path_buf)
        });
        self.leave(id);
        if let Some(pane) = self.find_pane_mut(id) {
            pane.history.visit(location);
        }
        self.arrive(id, came_from);
    }

    pub(super) fn leave(&mut self, id: PaneId) {
        self.drop_lookups(id);
        if let Some(pane) = self.find_pane_mut(id) {
            let at = (pane.offset, pane.selection.cursor().map(Path::to_path_buf));
            let location = pane.location().clone();
            pane.positions.insert(location, at);
        }
    }

    pub(super) fn arrive(&mut self, id: PaneId, select: Option<PathBuf>) {
        let config = self.config.clone();
        let session = std::mem::take(&mut self.session);
        if let Some(pane) = self.find_pane_mut(id) {
            pane.clear_entries();
            pane.arrangement = Default::default();
            pane.selection.clear();
            pane.filter = None;
            pane.search = None;
            pane.location_edit = None;
            pane.rename = None;
            pane.hold = None;
            pane.repository = None;
            pane.counts.clear();
            pane.known = Default::default();
            pane.tree = Default::default();
            pane.tags.clear();
            pane.lines.clear();
            pane.trashed.clear();
            pane.usage = None;
            pane.writable = false;
            pane.snapshots = false;
            pane.administrator &= pane.folder().is_some();
            pane.read_only.clear();
            pane.granted.clear();
            pane.band = None;
            pane.press = None;
            pane.offset = 0.0;
            pane.slow = false;
            pane.status = Status::Loading;
            if let Some(map) = &mut pane.map {
                map.hovered = None;
            }
            pane.leave_duplicates();
            pane.apply_view(&session, &config);
            pane.select_later(select.into_iter().collect());
        }
        self.session = session;
        self.scroll_stale = true;
        self.sidebar.followed = None;
        self.load(id);
        self.follow_comparison(id);
        self.session_stale =
            self.config.behaviour.start_in == zestfiles_core::config::StartIn::LastSession;
    }

    pub fn step_history(&mut self, id: PaneId, forward: bool) {
        self.move_in_history(id, if forward { 1 } else { -1 });
    }

    pub fn go_up(&mut self, id: PaneId) {
        if let Some(parent) = self
            .find_pane(id)
            .and_then(|pane| self.above(pane.location()))
        {
            self.navigate(id, parent);
        }
    }

    pub fn go_input(&mut self, id: PaneId, text: &str) {
        let current = self
            .find_pane(id)
            .and_then(|pane| self.place_of(pane.location()))
            .unwrap_or_else(|| self.env.home.clone());
        match guess(text, &current, &self.env.home) {
            Input::Location(Location::Path(_)) => self.look_up(Lookup::Find {
                text: text.to_string(),
                folder: current,
                reason: Reason::Go(id),
            }),
            known => self.go_found(id, known),
        }
    }

    pub(super) fn go_found(&mut self, id: PaneId, found: Input) {
        match found {
            Input::Location(location) => self.navigate(id, location),
            Input::File(path) => {
                self.chooser_typed(&path);
                if let Some(parent) = path.parent() {
                    self.navigate(id, Location::Path(parent.to_path_buf()));
                    if let Some(pane) = self.find_pane_mut(id) {
                        pane.select_later(vec![path]);
                    }
                }
            }
            Input::Remote(uri) => self.connect(uri, None, OpenIn::Pane(id)),
            Input::Missing(path) => {
                self.toast(
                    ToastKind::Error,
                    format!("{} does not exist", path.display()),
                );
                return;
            }
        }
        if let Some(pane) = self.find_pane_mut(id) {
            pane.location_edit = None;
        }
    }

    pub fn show_containing(&mut self, path: &Path) {
        let Some(parent) = path.parent() else {
            return;
        };
        let id = self.pane().id;
        self.navigate(id, Location::Path(parent.to_path_buf()));
        if let Some(pane) = self.find_pane_mut(id) {
            pane.select_later(vec![path.to_path_buf()]);
        }
    }

    pub fn reload_showing(&mut self, folders: &[PathBuf], select: &[PathBuf]) {
        self.touch_sizes(folders);
        self.touch_maps(folders);
        self.touch_comparisons(folders);
        self.inside.touch(folders);
        let current = self.pane().id;
        let affected: Vec<PaneId> = self
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter(|pane| match pane.location() {
                _ if pane.is_asking() => false,
                Location::Path(_) => folders.iter().any(|folder| pane.shows_folder(folder)),
                _ => true,
            })
            .map(|pane| pane.id)
            .collect();
        for id in affected {
            if let Some(pane) = self.find_pane_mut(id) {
                let here: Vec<PathBuf> = select
                    .iter()
                    .filter(|path| {
                        path.parent()
                            .is_some_and(|folder| pane.shows_folder(folder))
                    })
                    .cloned()
                    .collect();
                if !here.is_empty() && id == current {
                    pane.select_later(here);
                }
                if pane.waits_for_renaming() {
                    continue;
                }
            }
            self.load(id);
        }
    }

    pub fn remember_view(&mut self, id: PaneId) {
        if !self.config.behaviour.remember_folders {
            return;
        }
        let Some(pane) = self.find_pane(id).filter(|pane| pane.map.is_none()) else {
            return;
        };
        let Some(path) = pane.folder() else {
            return;
        };
        let view = FolderView {
            path: path.to_path_buf(),
            mode: pane.mode,
            sort: pane.sort,
            group: pane.group,
            zoom: (pane.zoom != default_zoom(pane.mode, &self.config)).then_some(pane.zoom),
        };
        self.session.remember(view);
        self.session_stale = true;
    }

    pub fn set_view_default(&mut self) {
        self.use_as_default();
        self.toast(ToastKind::Success, "This view is now the default");
    }

    pub(super) fn use_as_default(&mut self) {
        let pane = self.pane();
        let (mode, sort, group, zoom) = (pane.mode, pane.sort, pane.group, pane.zoom);
        self.change_config(|config| {
            config.view.mode = mode;
            config.view.sort = sort;
            config.view.group = group;
            match mode {
                ViewMode::Icons => config.view.icon_size = zoom,
                ViewMode::Compact => config.view.compact_icon_size = zoom,
                ViewMode::Details => config.view.details_icon_size = zoom,
            }
        });
    }

    fn change_view(&mut self, id: PaneId, change: impl FnOnce(&mut super::pane::Pane)) {
        let config = self.config.clone();
        if let Some(pane) = self.find_pane_mut(id) {
            let order = (pane.sort, pane.group);
            change(pane);
            if order != (pane.sort, pane.group) {
                pane.hold = None;
            }
            pane.arrange(&config);
        }
        self.remember_view(id);
        self.scroll_to_cursor(id);
        self.thumbs_stale = true;
        self.menu = None;
    }

    pub fn set_mode(&mut self, id: PaneId, mode: ViewMode) {
        if self.find_pane(id).is_some_and(|pane| pane.map.is_some()) {
            self.close_map(id);
        }
        let changes = self.find_pane(id).is_some_and(|pane| pane.mode != mode);
        let zoom = default_zoom(mode, &self.config);
        self.change_view(id, |pane| {
            if pane.mode != mode {
                pane.mode = mode;
                pane.zoom = zoom;
            }
        });
        if changes {
            self.show_branches(id);
        }
    }

    pub fn zoom(&mut self, id: PaneId, by: i32) {
        self.change_view(id, |pane| {
            for _ in 0..by.unsigned_abs() {
                pane.zoom = zoom_step(pane.zoom, by);
            }
        });
    }

    pub fn reset_zoom(&mut self, id: PaneId) {
        let config = self.config.clone();
        self.change_view(id, |pane| pane.zoom = default_zoom(pane.mode, &config));
    }

    pub fn scroll_to_cursor(&mut self, id: PaneId) {
        let config = self.config.clone();
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let Some(index) = pane
            .selection
            .cursor()
            .map(Path::to_path_buf)
            .and_then(|path| pane.index_of(&path))
        else {
            return;
        };
        let geometry = pane.geometry(&config);
        if let Some(offset) = geometry.reveal(index, pane.offset, pane.viewport.height) {
            pane.offset = offset;
            self.effects.push(Effect::Scroll(id, offset));
            self.thumbs_stale = true;
        }
    }

    pub fn edit_location(&mut self) {
        let home = self.env.home.clone();
        let place = self.place_of(self.pane().location());
        let pane = self.pane_mut();
        let mut text = pane.location().to_text();
        if let Some(path) = &place
            && let Ok(rest) = path.strip_prefix(&home)
        {
            text = if rest.as_os_str().is_empty() {
                "~".into()
            } else {
                format!("~/{}", rest.display())
            };
        }
        if !text.ends_with('/') && place.is_some() {
            text.push('/');
        }
        pane.location_edit = Some(LocationEdit {
            text,
            ..LocationEdit::default()
        });
        let id = ids::location(pane.id);
        self.effects.push(Effect::SelectText(id, usize::MAX));
    }

    pub(super) fn leave_other_addresses(&mut self) {
        let current = self.pane().id;
        for pane in self.tabs.iter_mut().flat_map(|tab| &mut tab.panes) {
            if pane.id != current {
                pane.location_edit = None;
            }
        }
    }

    pub fn open_filter(&mut self) {
        let pane = self.pane_mut();
        pane.filter.get_or_insert_with(String::new);
        let id = ids::filter(pane.id);
        self.effects.push(Effect::Focus(id));
    }

    pub(super) fn pane_message(&mut self, id: PaneId, message: PaneMessage) {
        let config = self.config.clone();
        match message {
            PaneMessage::Focus => self.focus_pane(id),
            PaneMessage::Listed(generation, result) => {
                let Some(pane) = self.find_pane_mut(id) else {
                    return;
                };
                if pane.generation != generation {
                    return;
                }
                pane.slow = false;
                pane.tree.listing(false);
                match result {
                    Ok(listing) => {
                        let first = pane.status != Status::Ready;
                        pane.status = Status::Ready;
                        pane.trashed = listing
                            .trashed
                            .into_iter()
                            .map(|item| (item.file.clone(), item))
                            .collect();
                        pane.usage = listing.usage;
                        pane.writable = listing.writable;
                        pane.snapshots = listing.snapshots;
                        pane.lines.clear();
                        if first {
                            self.check_administrator(id);
                        }
                        self.thumbs_changed(id, &listing.entries);
                        let Some(pane) = self.find_pane_mut(id) else {
                            return;
                        };
                        pane.set_entries(listing.entries);
                        pane.arrange(&config);
                        self.listed(id, first);
                    }
                    Err(failure) => {
                        pane.clear_entries();
                        pane.arrange(&config);
                        pane.status = Status::Failed(failure.text);
                        self.not_listed(id, failure.kind);
                    }
                }
                self.thumbs_stale = true;
            }
            PaneMessage::Branched {
                generation,
                folder,
                result,
            } => self.branched(id, generation, &folder, result),
            PaneMessage::Granted {
                generation,
                folder,
                paths,
            } => {
                if let Some(pane) = self.current(id, generation) {
                    pane.granted.retain(|path| path.parent() != Some(&*folder));
                    pane.granted.extend(paths);
                }
            }
            PaneMessage::ToggleFolder(folder) => self.toggle_folder(id, &folder),
            PaneMessage::Repository(generation, repository) => {
                if let Some(pane) = self.current(id, generation) {
                    pane.repository = repository.map(|repository| *repository);
                }
            }
            PaneMessage::Counts(generation, counts) => {
                if let Some(pane) = self.current(id, generation) {
                    pane.counts.extend(counts);
                }
            }
            PaneMessage::Tags(generation, tags) => {
                if let Some(pane) = self.current(id, generation) {
                    for (path, tags) in tags {
                        if tags.is_empty() {
                            pane.tags.remove(&path);
                        } else {
                            pane.tags.insert(path, tags);
                        }
                    }
                }
            }
            PaneMessage::Pointer(pointer) => self.pointer(id, pointer),
            PaneMessage::Scrolled { offset, viewport } => {
                if let Some(pane) = self.find_pane_mut(id)
                    && (pane.offset != offset || pane.viewport != viewport)
                {
                    pane.offset = offset;
                    pane.viewport = viewport;
                    self.thumbs_stale = true;
                }
            }
            PaneMessage::Placed(area) => {
                if let Some(pane) = self.find_pane_mut(id) {
                    pane.origin = area.position();
                    pane.viewport = area.size();
                    self.thumbs_stale = true;
                }
            }
            PaneMessage::Slow(generation) => {
                if let Some(pane) = self.current(id, generation)
                    && pane.is_waiting()
                {
                    pane.slow = true;
                    pane.clear_entries();
                    pane.arrange(&config);
                }
            }
            PaneMessage::Zoom(by) => self.zoom(id, by),
            PaneMessage::SetZoom(zoom) => {
                self.change_view(id, |pane| pane.zoom = zoom.clamp(16, 256));
            }
            PaneMessage::SetMode(mode) => self.set_mode(id, mode),
            PaneMessage::SortBy(key) => self.change_view(id, |pane| {
                if pane.sort.key == key {
                    pane.sort.descending = !pane.sort.descending;
                } else {
                    pane.sort.key = key;
                    pane.sort.descending = key.starts_descending();
                }
            }),
            PaneMessage::SetSort { key, descending } => self.change_view(id, |pane| {
                pane.sort.key = key;
                pane.sort.descending = descending;
            }),
            PaneMessage::FoldersFirst(first) => {
                self.change_view(id, |pane| pane.sort.folders_first = first);
            }
            PaneMessage::GroupBy(group) => self.change_view(id, |pane| pane.group = group),
            PaneMessage::ResizeColumn(column, width) => self.resize_column(id, column, width),
            PaneMessage::ResizeColumnDone => self.save_config(),
            PaneMessage::ToggleColumn(column) => self.toggle_column(id, column),
            PaneMessage::MoveColumn { column, by } => self.move_column(id, column, by),
            PaneMessage::PlaceColumn { column, after } => self.place_column(id, column, after),
            PaneMessage::CarryColumn { column, after } => {
                self.place_column(id, column, after);
                self.effects
                    .push(Effect::Focus(ids::column_button(id, column)));
            }
            PaneMessage::WidenColumn(column, width) => {
                self.resize_column(id, column, width);
                self.save_config();
            }
            PaneMessage::Relooked(generation, relooked) => {
                self.relooked(id, generation, *relooked);
            }
            PaneMessage::ColumnMenu(point) => {
                if !self.pane().shows_map() {
                    self.menu = Some(Menu::new(point, self.column_menu()));
                }
            }
            PaneMessage::FilterChanged(text) => {
                if let Some(pane) = self.find_pane_mut(id) {
                    pane.filter = Some(text);
                    pane.hold = None;
                    pane.arrange(&config);
                }
                self.thumbs_stale = true;
            }
            PaneMessage::FilterClosed => {
                if let Some(pane) = self.find_pane_mut(id) {
                    pane.filter = None;
                    pane.arrange(&config);
                }
                self.scroll_to_cursor(id);
                self.thumbs_stale = true;
            }
            PaneMessage::FieldLeft => self.leave_field(id),
            PaneMessage::LocationEdit => {
                self.focus_pane(id);
                self.edit_location();
            }
            PaneMessage::LocationEdited(text) => {
                self.stop_going(id);
                let folder = self
                    .find_pane(id)
                    .and_then(|pane| self.place_of(pane.location()))
                    .unwrap_or_else(|| self.env.home.clone());
                if let Some(pane) = self.find_pane_mut(id) {
                    pane.location_edit = Some(LocationEdit {
                        text: text.clone(),
                        ..LocationEdit::default()
                    });
                    self.effects.push(Effect::Complete {
                        pane: id,
                        text,
                        folder,
                    });
                }
            }
            PaneMessage::LocationSubmitted => {
                let edit = self
                    .find_pane(id)
                    .and_then(|pane| pane.location_edit.clone());
                if let Some(edit) = edit {
                    let text = edit
                        .highlighted
                        .and_then(|index| edit.completions.get(index).cloned())
                        .unwrap_or(edit.text);
                    self.go_input(id, &text);
                }
            }
            PaneMessage::LocationClosed => {
                self.stop_going(id);
                if let Some(pane) = self.find_pane_mut(id) {
                    pane.location_edit = None;
                }
            }
            PaneMessage::Completions(text, completions) => {
                if let Some(edit) = self
                    .find_pane_mut(id)
                    .and_then(|pane| pane.location_edit.as_mut())
                    && edit.text == text
                {
                    edit.completions = completions;
                    edit.highlighted = None;
                }
            }
            PaneMessage::CompletionStep(by) => {
                if let Some(edit) = self
                    .find_pane_mut(id)
                    .and_then(|pane| pane.location_edit.as_mut())
                    && !edit.completions.is_empty()
                {
                    let count = edit.completions.len() as i32;
                    let next = match edit.highlighted {
                        Some(at) => (at as i32 + by).rem_euclid(count),
                        None if by > 0 => 0,
                        None => count - 1,
                    };
                    edit.highlighted = Some(next as usize);
                }
            }
            PaneMessage::CompletionPicked(text) => {
                self.pane_message(id, PaneMessage::LocationEdited(text));
                self.effects.push(Effect::Focus(ids::location(id)));
            }
            PaneMessage::RenameEdited(text) => {
                if let Some(rename) = self.find_pane_mut(id).and_then(|pane| pane.rename.as_mut()) {
                    rename.text = text;
                }
            }
            PaneMessage::RenameSubmitted => self.finish_rename(id),
            PaneMessage::RenameClosed => {
                if let Some(pane) = self.find_pane_mut(id) {
                    pane.rename = None;
                }
            }
            PaneMessage::SearchEdited(query) => {
                if let Some(pane) = self.find_pane_mut(id) {
                    let before = pane.search.take().unwrap_or_default();
                    let next = before.with(*query);
                    let load = next.is_asking() || before.is_asking();
                    pane.search = Some(next);
                    if load {
                        self.load(id);
                    }
                }
            }
            PaneMessage::SearchForm(form) => {
                let Some(search) = self.find_pane_mut(id).and_then(|pane| pane.search.as_mut())
                else {
                    return;
                };
                let mut query = search.query.clone();
                form.apply_sizes(&mut query);
                if !form.same_times(&search.form) {
                    (query.modified_after, query.modified_before) = form.times(SystemTime::now());
                }
                search.form = *form;
                if query != search.query {
                    self.pane_message(id, PaneMessage::SearchEdited(Box::new(query)));
                }
            }
            PaneMessage::SearchReset => {
                let hidden = self.config.view.show_hidden;
                if let Some(search) = self.find_pane_mut(id).and_then(|pane| pane.search.as_mut()) {
                    search.form = SearchForm {
                        open: search.form.open,
                        ..SearchForm::default()
                    };
                    let query = Query {
                        text: search.query.text.clone(),
                        name: search.query.name.clone(),
                        contents: search.query.contents,
                        recursive: search.query.recursive,
                        hidden,
                        ..Query::default()
                    };
                    self.pane_message(id, PaneMessage::SearchEdited(Box::new(query)));
                }
            }
            PaneMessage::SearchClosed => self.close_search(id),
            PaneMessage::Finder(message) => self.finder_message(id, message),
            PaneMessage::HistoryMenu { forward, point } => {
                self.focus_pane(id);
                self.open_history(forward, point);
            }
            PaneMessage::HistoryJump(by) => self.jump_in_history(id, by),
            PaneMessage::SearchHits(generation, hits) => {
                let parents = super::access::parents(hits.iter().map(|hit| &hit.entry));
                let launchers = super::opening::launchers(hits.iter().map(|hit| &hit.entry));
                let folders = folders(hits.iter().map(|hit| &hit.entry));
                if let Some(pane) = self.current(id, generation) {
                    let first = pane.search.as_ref().is_some_and(|search| search.found == 0);
                    if first {
                        pane.clear_entries();
                        pane.lines.clear();
                        pane.selection.clear();
                    }
                    if let Some(search) = &mut pane.search {
                        search.found += hits.len();
                    }
                    pane.status = Status::Ready;
                    pane.slow = false;
                    for hit in hits {
                        if let Some(line) = hit.line {
                            pane.lines.insert(hit.entry.path.clone(), line);
                        }
                        pane.entries.push(hit.entry);
                    }
                    pane.arrange(&config);
                    self.check_parents(id, parents);
                    self.show_launchers(id, launchers);
                    self.describe_folders(id, folders);
                    self.thumbs_stale = true;
                }
            }
            PaneMessage::SearchDone(generation, result) => {
                let keeps = self.has_menu_on(id);
                if let Some(pane) = self.current(id, generation) {
                    pane.status = Status::Ready;
                    pane.slow = false;
                    if pane.search.as_ref().is_some_and(|search| search.found == 0) {
                        pane.clear_entries();
                        pane.lines.clear();
                    }
                    if let Some(search) = &mut pane.search {
                        search.running = false;
                        match result {
                            Ok(outcome) => search.outcome = outcome,
                            Err(failure) => search.problem = Some(failure.text),
                        }
                    }
                    pane.arrange(&config);
                    if !keeps && pane.selection.is_empty() {
                        let wanted = pane.shown_of(&pane.select_after);
                        let known: HashSet<&PathBuf> = wanted.iter().collect();
                        pane.select_after.retain(|path| !known.contains(path));
                        if !wanted.is_empty() {
                            pane.selection.show(wanted);
                        }
                    }
                    self.load_tags(id);
                    self.recheck_waiting(id);
                    self.effects.push(Effect::Watch(self.watched()));
                }
            }
        }
    }

    pub(super) fn current(
        &mut self,
        id: PaneId,
        generation: super::message::Generation,
    ) -> Option<&mut super::pane::Pane> {
        self.find_pane_mut(id)
            .filter(|pane| pane.generation == generation)
    }

    pub fn focus_pane(&mut self, id: PaneId) {
        let tab = self.tab_mut();
        if let Some(index) = tab.panes.iter().position(|pane| pane.id == id) {
            tab.focused = index;
        }
    }

    fn listed(&mut self, id: PaneId, first: bool) {
        let config = self.config.clone();
        let keeps = !first && self.has_menu_on(id);
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let mut wanted = std::mem::take(&mut pane.select_after);
        let replaces = first || !pane.chose_others();
        wanted.retain(|_| replaces && !keeps);
        let present = pane.shown_of(&wanted);
        let known: HashSet<&PathBuf> = present.iter().collect();
        wanted.retain(|path| {
            !known.contains(path) && path.parent().is_some_and(|folder| pane.is_open(folder))
        });
        pane.selects_more = !present.is_empty();
        pane.select_after = wanted;
        if !present.is_empty() {
            pane.selection.show(present);
            self.scroll_to_cursor(id);
        } else if first
            && let Some((offset, cursor)) = pane.positions.get(pane.history.current()).cloned()
        {
            if let Some(cursor) = cursor.filter(|path| pane.index_of(path).is_some()) {
                pane.selection.set_only(&cursor);
            }
            pane.offset = offset;
            self.effects.push(Effect::Scroll(id, offset));
        } else if first {
            pane.offset = 0.0;
            self.effects.push(Effect::Scroll(id, 0.0));
        }
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        pane.choices_before = pane.selection.choices();
        let folders = folders(pane.roots());
        let in_archive = matches!(pane.location(), Location::Archive { .. });
        let repository = pane
            .folder()
            .filter(|_| config.view.git_status)
            .map(|folder| Effect::Repository {
                pane: id,
                generation: pane.generation,
                folder: folder.to_path_buf(),
                control: pane.control.clone(),
            });
        self.effects.extend(repository);
        self.count_items(id);
        if in_archive {
            self.renew_known(id);
            return;
        }
        self.describe_folders(id, folders);
        self.load_tags(id);
        self.check_listed(id);
        self.look_at_launchers(id);
        self.follow_list(id);
    }

    pub(super) fn drop_drag(&mut self) -> Option<Drag> {
        self.drag.take()
    }

    pub(super) fn reload_listed(&mut self) {
        let panes: Vec<PaneId> = self
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter(|pane| !pane.is_asking())
            .map(|pane| pane.id)
            .collect();
        for id in panes {
            self.load(id);
        }
    }

    pub fn reload_all(&mut self) {
        self.renew_sizes();
        self.survey_again();
        self.search_duplicates_again();
        self.renew_comparisons(false);
        self.inside.renew();
        let panes: Vec<PaneId> = self.tab().panes.iter().map(|pane| pane.id).collect();
        for id in panes {
            self.load(id);
        }
        self.handle(Message::Sidebar(super::message::SidebarMessage::Refresh));
    }
}

pub fn filters(query: &Query) -> bool {
    query.has_filters()
}
