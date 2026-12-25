use super::effect::Effect;
use super::folder_icon::Task;
use super::menu::Menu;
use super::message::{Message, OpenIn, PaneId, PaneMessage};
use super::pane::{LocationEdit, SearchForm, SearchState, Status, default_zoom, zoom_step};
use super::{App, Drag, ToastKind, ids};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use zestfiles_core::Control;
use zestfiles_core::config::{ColumnWidth, ViewMode};
use zestfiles_core::format::parse_size;
use zestfiles_core::nav::{Input, Location, parse_input};
use zestfiles_core::search::Query;
use zestfiles_core::session::FolderView;
use zestfiles_core::view::SortKey;

impl App {
    pub fn load(&mut self, id: PaneId) {
        self.follow_in_tree();
        let watch = self.watched();
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        pane.control.cancel();
        pane.control = Control::default();
        pane.generation += 1;
        if pane.entries.is_empty() {
            pane.status = Status::Loading;
        }
        let effect = match &mut pane.search {
            Some(search) if !search.query.text.is_empty() || filters(&search.query) => {
                let root = match pane.history.current() {
                    Location::Path(path) => path.clone(),
                    _ => return,
                };
                search.running = true;
                search.found = 0;
                search.problem = None;
                Effect::Search {
                    pane: id,
                    generation: pane.generation,
                    root,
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
        self.effects.push(effect);
        if self.find_pane(id).map(|pane| pane.location()) == Some(&Location::Network)
            && !self.sidebar.discovered
        {
            self.discover();
        }
    }

    pub fn navigate(&mut self, id: PaneId, location: Location) {
        let came_from = self.find_pane(id).and_then(|pane| {
            let folder = pane.folder()?;
            let above = location.path()?;
            folder
                .ancestors()
                .find(|inner| inner.parent() == Some(above))
                .map(Path::to_path_buf)
        });
        self.leave(id);
        if let Some(pane) = self.find_pane_mut(id) {
            pane.history.visit(location);
        }
        self.arrive(id, came_from);
    }

    fn leave(&mut self, id: PaneId) {
        if let Some(pane) = self.find_pane_mut(id) {
            let at = (pane.offset, pane.selection.cursor().map(Path::to_path_buf));
            let location = pane.location().clone();
            pane.positions.insert(location, at);
        }
    }

    fn arrive(&mut self, id: PaneId, select: Option<PathBuf>) {
        let config = self.config.clone();
        let session = std::mem::take(&mut self.session);
        if let Some(pane) = self.find_pane_mut(id) {
            pane.entries.clear();
            pane.arrangement = Default::default();
            pane.selection.clear();
            pane.filter = None;
            pane.search = None;
            pane.location_edit = None;
            pane.rename = None;
            pane.repository = None;
            pane.counts.clear();
            pane.tags.clear();
            pane.lines.clear();
            pane.trashed.clear();
            pane.usage = None;
            pane.writable = false;
            pane.band = None;
            pane.press = None;
            pane.offset = 0.0;
            pane.slow = false;
            pane.status = Status::Loading;
            pane.apply_view(&session, &config);
            pane.select_after = select.into_iter().collect();
        }
        self.session = session;
        self.scroll_stale = true;
        self.sidebar.followed = None;
        self.load(id);
        self.session_stale =
            self.config.behaviour.start_in == zestfiles_core::config::StartIn::LastSession;
    }

    pub fn step_history(&mut self, id: PaneId, forward: bool) {
        self.leave(id);
        let moved = self.find_pane_mut(id).is_some_and(|pane| {
            if forward {
                pane.history.forward().is_some()
            } else {
                pane.history.back().is_some()
            }
        });
        if moved {
            self.arrive(id, None);
        }
    }

    pub fn go_up(&mut self, id: PaneId) {
        if let Some(parent) = self.find_pane(id).and_then(|pane| pane.location().parent()) {
            self.navigate(id, parent);
        }
    }

    pub fn go_input(&mut self, id: PaneId, text: &str) {
        let current = self
            .find_pane(id)
            .and_then(|pane| pane.folder())
            .map_or_else(|| self.env.home.clone(), Path::to_path_buf);
        match parse_input(text, &current, &self.env.home) {
            Input::Location(location) => self.navigate(id, location),
            Input::File(path) => {
                if let Some(parent) = path.parent() {
                    self.navigate(id, Location::Path(parent.to_path_buf()));
                    if let Some(pane) = self.find_pane_mut(id) {
                        pane.select_after = vec![path];
                    }
                }
            }
            Input::Remote(uri) => self.connect(uri, None, OpenIn::Here),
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
            pane.select_after = vec![path.to_path_buf()];
        }
    }

    pub fn reload_showing(&mut self, folders: &[PathBuf], select: &[PathBuf]) {
        let current = self.pane().id;
        let affected: Vec<PaneId> = self
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter(|pane| match pane.location() {
                Location::Path(path) => folders.iter().any(|folder| folder == path),
                _ => true,
            })
            .map(|pane| pane.id)
            .collect();
        for id in affected {
            if let Some(pane) = self.find_pane_mut(id) {
                let here: Vec<PathBuf> = select
                    .iter()
                    .filter(|path| path.parent() == pane.folder())
                    .cloned()
                    .collect();
                if !here.is_empty() && id == current {
                    pane.select_after = here;
                }
            }
            self.load(id);
        }
    }

    pub fn remember_view(&mut self, id: PaneId) {
        if !self.config.behaviour.remember_folders {
            return;
        }
        let Some(pane) = self.find_pane(id) else {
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
            change(pane);
            pane.arrange(&config);
        }
        self.remember_view(id);
        self.scroll_to_cursor(id);
        self.thumbs_stale = true;
        self.menu = None;
    }

    pub fn set_mode(&mut self, id: PaneId, mode: ViewMode) {
        let zoom = default_zoom(mode, &self.config);
        self.change_view(id, |pane| {
            if pane.mode != mode {
                pane.mode = mode;
                pane.zoom = zoom;
            }
        });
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
        let pane = self.pane_mut();
        let mut text = pane.location().to_text();
        if let Some(path) = pane.folder()
            && let Ok(rest) = path.strip_prefix(&home)
        {
            text = if rest.as_os_str().is_empty() {
                "~".into()
            } else {
                format!("~/{}", rest.display())
            };
        }
        if !text.ends_with('/') && pane.folder().is_some() {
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

    pub fn open_search(&mut self) {
        let hidden = self.config.view.show_hidden;
        let pane = self.pane_mut();
        if pane.folder().is_none() {
            return;
        }
        if pane.search.is_none() {
            let mut search = SearchState::default();
            search.query.recursive = true;
            search.query.hidden = hidden;
            pane.search = Some(search);
        }
        let id = ids::search(pane.id);
        self.effects.push(Effect::Focus(id));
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
                        pane.lines.clear();
                        self.thumbs_changed(id, &listing.entries);
                        let Some(pane) = self.find_pane_mut(id) else {
                            return;
                        };
                        pane.entries = listing.entries;
                        pane.arrange(&config);
                        self.listed(id, first);
                    }
                    Err(failure) => {
                        pane.entries.clear();
                        pane.arrange(&config);
                        pane.status = Status::Failed(failure.text);
                    }
                }
                self.thumbs_stale = true;
            }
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
                    pane.tags = tags.into_iter().collect();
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
                    pane.entries.clear();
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
                    pane.sort.descending = matches!(
                        key,
                        SortKey::Size | SortKey::Modified | SortKey::Created | SortKey::Accessed
                    );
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
            PaneMessage::ResizeColumn(column, width) => {
                if let Some(entry) = self
                    .config
                    .view
                    .columns
                    .iter_mut()
                    .find(|entry| entry.column == column)
                {
                    entry.width = width.clamp(40.0, 1200.0);
                }
            }
            PaneMessage::ResizeColumnDone => self.save_config(),
            PaneMessage::ToggleColumn(column) => {
                self.menu = None;
                self.change_config(|config| {
                    let columns = &mut config.view.columns;
                    match columns.iter().position(|entry| entry.column == column) {
                        Some(at) if column != zestfiles_core::config::Column::Name => {
                            columns.remove(at);
                        }
                        Some(_) => {}
                        None => columns.push(ColumnWidth::from(column)),
                    }
                });
            }
            PaneMessage::MoveColumn { column, by } => {
                self.menu = None;
                self.change_config(|config| {
                    let columns = &mut config.view.columns;
                    if let Some(at) = columns.iter().position(|entry| entry.column == column) {
                        let to = (at as i32 + by).clamp(0, columns.len() as i32 - 1) as usize;
                        let entry = columns.remove(at);
                        columns.insert(to, entry);
                    }
                });
            }
            PaneMessage::ColumnMenu(point) => {
                self.menu = Some(Menu::new(point, self.column_menu()));
            }
            PaneMessage::FilterChanged(text) => {
                if let Some(pane) = self.find_pane_mut(id) {
                    pane.filter = Some(text);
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
            PaneMessage::LocationEdit => {
                self.focus_pane(id);
                self.edit_location();
            }
            PaneMessage::LocationEdited(text) => {
                let folder = self
                    .find_pane(id)
                    .and_then(|pane| pane.folder())
                    .map_or_else(|| self.env.home.clone(), Path::to_path_buf);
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
                    let searches = |query: &Query| !query.text.is_empty() || filters(query);
                    let before = pane.search.take().unwrap_or_default();
                    let load = searches(&query) || searches(&before.query);
                    pane.search = Some(SearchState {
                        query: *query,
                        form: before.form,
                        ..SearchState::default()
                    });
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
                query.min_size = parse_size(&form.least);
                query.max_size = parse_size(&form.most);
                if form.period != search.form.period {
                    (query.modified_after, query.modified_before) =
                        form.period.limits(SystemTime::now());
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
                        contents: search.query.contents,
                        recursive: search.query.recursive,
                        hidden,
                        ..Query::default()
                    };
                    self.pane_message(id, PaneMessage::SearchEdited(Box::new(query)));
                }
            }
            PaneMessage::SearchClosed => {
                if let Some(pane) = self.find_pane_mut(id)
                    && pane.search.take().is_some()
                {
                    pane.lines.clear();
                    pane.entries.clear();
                    pane.arrange(&config);
                    pane.status = Status::Loading;
                    self.load(id);
                }
            }
            PaneMessage::SearchHits(generation, hits) => {
                if let Some(pane) = self.current(id, generation) {
                    let first = pane.search.as_ref().is_some_and(|search| search.found == 0);
                    if first {
                        pane.entries.clear();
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
                    self.thumbs_stale = true;
                }
            }
            PaneMessage::SearchDone(generation, result) => {
                if let Some(pane) = self.current(id, generation) {
                    pane.status = Status::Ready;
                    pane.slow = false;
                    if let Some(search) = &mut pane.search {
                        search.running = false;
                        if search.found == 0 {
                            pane.entries.clear();
                            pane.lines.clear();
                        }
                        search.problem = result.err().map(|failure| failure.text);
                    }
                    pane.arrange(&config);
                }
            }
        }
    }

    fn current(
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
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let wanted = std::mem::take(&mut pane.select_after);
        let present: Vec<PathBuf> = wanted
            .iter()
            .filter(|path| pane.index_of(path).is_some())
            .cloned()
            .collect();
        if !present.is_empty() {
            pane.selection.set_many(present);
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
        let Some(pane) = self.find_pane(id) else {
            return;
        };
        let generation = pane.generation;
        let control = pane.control.clone();
        let mut effects = Vec::new();
        if let Some(folder) = pane.folder()
            && config.view.git_status
        {
            effects.push(Effect::Repository {
                pane: id,
                generation,
                folder: folder.to_path_buf(),
                control: control.clone(),
            });
        }
        if config.view.folder_counts {
            let folders: Vec<PathBuf> = pane
                .entries
                .iter()
                .filter(|entry| entry.is_dir())
                .map(|entry| entry.path.clone())
                .collect();
            if !folders.is_empty() {
                effects.push(Effect::Counts {
                    pane: id,
                    generation,
                    folders,
                    control: control.clone(),
                });
            }
        }
        let near = config.view.remote_thumbnails
            || !pane
                .folder()
                .is_some_and(zestfiles_core::network::is_remote);
        let folders: Vec<PathBuf> = pane
            .entries
            .iter()
            .filter(|entry| near && entry.is_dir())
            .map(|entry| entry.path.clone())
            .collect();
        if !folders.is_empty() {
            effects.push(Effect::FolderIcon(Box::new(Task::Describe(
                folders,
                control.clone(),
            ))));
        }
        if !pane.entries.is_empty() {
            effects.push(Effect::Tags {
                pane: id,
                generation,
                paths: pane
                    .entries
                    .iter()
                    .map(|entry| entry.path.clone())
                    .collect(),
                control,
            });
        }
        self.effects.extend(effects);
    }

    pub(super) fn drop_drag(&mut self) -> Option<Drag> {
        self.drag.take()
    }

    pub fn reload_all(&mut self) {
        let panes: Vec<PaneId> = self.tab().panes.iter().map(|pane| pane.id).collect();
        for id in panes {
            self.load(id);
        }
        self.handle(Message::Sidebar(super::message::SidebarMessage::Refresh));
    }
}

pub fn filters(query: &Query) -> bool {
    query.kind != Default::default()
        || query.min_size.is_some()
        || query.max_size.is_some()
        || query.modified_after.is_some()
        || query.modified_before.is_some()
}
