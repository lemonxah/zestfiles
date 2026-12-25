use super::effect::{Effect, JobSpec};
use super::lookups::{Lookup, Purpose};
use super::menu::Menu;
use super::message::{DragMessage, DropAction, DropZone, Dropped, OpenIn, PaneId};
use super::outside::Outside;
use super::pane::{Band, Press};
use super::{App, Drag, DropTarget, Stopped, ToastKind, ids};
use crate::ui::files::{is_arrow, is_grip};
use crate::ui::pointer::{Kind, Pointer};
use iced::keyboard::Modifiers;
use iced::mouse::Button;
use iced::{Point, Rectangle};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use zestfiles_core::config::Config;
use zestfiles_core::nav::Location;

const DRAG_DISTANCE: f32 = 6.0;
const PULL_LIMIT: f32 = 60.0;
const EDGE: f32 = 28.0;
pub const OPEN_AFTER: Duration = Duration::from_millis(900);

impl App {
    pub(super) fn pointer(&mut self, id: PaneId, pointer: Pointer) {
        self.cursor = pointer.window;
        let config = self.config.clone();
        let modifiers = self.modifiers;
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        if pane.viewport.width != pointer.bounds.width {
            pane.viewport = pointer.bounds;
        }
        let gone = matches!(pointer.kind, Kind::Leave | Kind::Lost);
        pane.pointer = (!gone).then_some(pointer.window);
        let geometry = pane.geometry(&config);
        let content = Point::new(pointer.point.x, pointer.point.y + pane.offset);
        let index = geometry.item(content);
        let path = index
            .and_then(|index| pane.entry(index))
            .map(|entry| entry.path.clone());
        if pointer.kind == Kind::Press(Button::Left) {
            pane.clicks = [pane.clicks[1].take(), path.clone()];
            self.stopped_drag = None;
        }
        let clicks = matches!(pointer.kind, Kind::Press(Button::Left) | Kind::DoubleClick);
        if clicks
            && let Some(folder) = &path
            && self
                .find_pane(id)
                .is_some_and(|pane| is_arrow(self, pane, &geometry, index, content))
        {
            if pointer.kind != Kind::DoubleClick {
                self.focus_pane(id);
                self.menu = None;
                self.commit_rename(id);
                self.toggle_folder(id, folder);
            }
            return;
        }
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        match pointer.kind {
            Kind::Press(Button::Left) => {
                let framed = path.as_ref().is_some_and(|path| {
                    self.find_pane(id).is_some_and(|pane| {
                        !pane.selection.contains(path)
                            && !is_grip(self, pane, &geometry, index, content)
                    })
                });
                self.focus_pane(id);
                self.menu = None;
                self.commit_rename(id);
                let Some(pane) = self.find_pane_mut(id) else {
                    return;
                };
                match path {
                    Some(path) => {
                        let frame = framed.then(|| (content, pane.band_base(modifiers)));
                        let mut collapse = false;
                        if modifiers.shift() {
                            pane.with_selection(|selection, order| {
                                selection.extend_to(order, &path, modifiers.control());
                            });
                        } else if modifiers.control() {
                            pane.selection.toggle(&path);
                        } else if pane.selection.contains(&path) {
                            collapse = true;
                        } else {
                            pane.selection.set_only(&path);
                        }
                        pane.press = Some(Press {
                            path,
                            start: pointer.window,
                            collapse,
                            frame,
                        });
                    }
                    None => {
                        let keep = modifiers.control() || modifiers.shift();
                        if !keep {
                            pane.selection.clear();
                        }
                        pane.band = Some(Band {
                            start: content,
                            end: content,
                            base: pane.band_base(modifiers),
                            pull: 0.0,
                        });
                    }
                }
            }
            Kind::Wheel(steps) => self.zoom(id, steps),
            Kind::DoubleClick => {
                if pane.clicks[0] != path
                    || (config.behaviour.single_click && !self.clicked_before(path.as_deref()))
                    || modifiers.control()
                    || modifiers.shift()
                {
                    return;
                }
                if let Some(pane) = self.find_pane_mut(id) {
                    pane.press = None;
                    pane.band = None;
                }
                if let Some(path) = path {
                    self.open_paths(&[path]);
                }
            }
            Kind::Press(Button::Middle) => {
                if let Some(entry) = index.and_then(|index| pane.entry(index))
                    && entry.is_dir()
                {
                    let open = if config.behaviour.middle_click_opens_tab {
                        OpenIn::NewTab
                    } else {
                        OpenIn::NewWindow
                    };
                    let location = Location::Path(entry.path.clone());
                    self.open_behind(open, location);
                }
            }
            Kind::Press(Button::Right) => {
                self.focus_pane(id);
                self.commit_rename(id);
                let Some(pane) = self.find_pane_mut(id) else {
                    return;
                };
                match path {
                    Some(path) => {
                        if !pane.selection.contains(&path) {
                            pane.selection.set_only(&path);
                        }
                    }
                    None => pane.selection.clear(),
                }
                self.menu = Some(Menu::new(pointer.window, self.context_menu()));
            }
            Kind::Press(Button::Back) => self.step_history(id, false),
            Kind::Press(Button::Forward) => self.step_history(id, true),
            Kind::Press(Button::Other(_)) | Kind::Release(_) if !left_release(pointer.kind) => {}
            Kind::Move => self.pointer_moved(id, pointer, content),
            Kind::Leave => {}
            Kind::Lost => {
                pane.press = None;
                pane.band = None;
                if self.drag.as_ref().is_some_and(|drag| !drag.native) {
                    self.drag = None;
                }
            }
            _ => self.pointer_released(id, pointer),
        }
    }

    fn pointer_moved(&mut self, id: PaneId, pointer: Pointer, content: Point) {
        let config = self.config.clone();
        if self.drag.as_ref().is_some_and(|drag| !drag.native) {
            self.drag_message(DragMessage::Motion(pointer.window));
            return;
        }
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        if let Some(press) = &mut pane.press {
            if press.start.distance(pointer.window) <= DRAG_DISTANCE {
                return;
            }
            let frame = press.frame.take();
            pane.press = None;
            let Some((start, base)) = frame else {
                let paths = pane.selected_paths();
                if !paths.is_empty() {
                    self.start_drag(paths, pointer.window);
                }
                return;
            };
            pane.band = Some(Band {
                start,
                end: content,
                base,
                pull: 0.0,
            });
        }
        let Some(mut band) = pane.band.take() else {
            return;
        };
        let below = pointer.point.y - pane.viewport.height;
        band.pull = if pointer.point.y < 0.0 {
            pointer.point.y
        } else {
            below.max(0.0)
        }
        .clamp(-PULL_LIMIT, PULL_LIMIT);
        band.end = content;
        pane.band = Some(band);
        self.select_band(id, &config);
    }

    fn select_band(&mut self, id: PaneId, config: &Config) {
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let Some(band) = &pane.band else {
            return;
        };
        let mut area = band.area();
        area.width = area.width.max(1.0);
        area.height = area.height.max(1.0);
        let mut paths: Vec<PathBuf> = pane
            .geometry(config)
            .within(area)
            .into_iter()
            .filter_map(|index| pane.entry(index).map(|entry| entry.path.clone()))
            .collect();
        paths.extend(band.base.iter().cloned());
        if paths.is_empty() {
            pane.selection.clear();
        } else {
            pane.selection.set_many(paths);
        }
    }

    fn scroll_by(&mut self, id: PaneId, by: f32) -> f32 {
        let config = self.config.clone();
        let Some(pane) = self.find_pane_mut(id) else {
            return 0.0;
        };
        let limit = (pane.geometry(&config).height - pane.viewport.height).max(0.0);
        let offset = (pane.offset + by).clamp(0.0, limit);
        let moved = offset - pane.offset;
        if moved != 0.0 {
            pane.offset = offset;
            self.effects.push(Effect::Scroll(id, offset));
            self.thumbs_stale = true;
        }
        moved
    }

    pub(super) fn pull_bands(&mut self) {
        let config = self.config.clone();
        let pulled: Vec<(PaneId, f32)> = self
            .tab()
            .panes
            .iter()
            .filter_map(|pane| Some((pane.id, pane.band.as_ref()?.pull)))
            .filter(|(_, pull)| *pull != 0.0)
            .collect();
        for (id, pull) in pulled {
            let moved = self.scroll_by(id, pull / 4.0);
            if let Some(band) = self
                .find_pane_mut(id)
                .and_then(|pane| pane.band.as_mut())
                .filter(|_| moved != 0.0)
            {
                band.end.y += moved;
                self.select_band(id, &config);
            }
        }
    }

    pub(super) fn drag_waits(&mut self) {
        let now = self.now;
        let Some(drag) = &self.drag else {
            return;
        };
        let point = drag.point;
        if let Some((id, pull)) = drag.edge {
            if self.scroll_by(id, pull) != 0.0 {
                self.effects.push(Effect::Locate {
                    point,
                    zones: self.zones(),
                    dropped: None,
                });
            }
            return;
        }
        if drag.action.is_none() || now.duration_since(drag.since) < OPEN_AFTER {
            return;
        }
        let Some(target) = &drag.over else {
            return;
        };
        let id = match (&target.zone, target.item) {
            (DropZone::Pane(id), Some(_)) => *id,
            (DropZone::Folder(_), _) => self.pane().id,
            _ => return,
        };
        if let Some(folder) = target.folder.clone()
            && self.find_pane(id).and_then(|pane| pane.folder()) != Some(folder.as_path())
        {
            if let Some(drag) = &mut self.drag {
                drag.over = None;
                drag.action = None;
                drag.since = now;
            }
            self.navigate(id, Location::Path(folder));
        }
    }

    fn pointer_released(&mut self, id: PaneId, pointer: Pointer) {
        let single = self.config.behaviour.single_click;
        let modifiers = self.modifiers;
        if self.drag.as_ref().is_some_and(|drag| !drag.native) {
            if let Some(drag) = &self.drag {
                let paths = drag.paths.clone();
                let action = drag.action.unwrap_or(DropAction::Move);
                self.drag_message(DragMessage::Drop {
                    point: pointer.window,
                    paths,
                    action,
                });
            }
            return;
        }
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        pane.band = None;
        if let Some(press) = pane.press.take() {
            if press.collapse {
                pane.selection.set_only(&press.path);
            }
            if single && !modifiers.control() && !modifiers.shift() {
                self.open_clicked(press.path);
            }
        }
    }

    pub fn open_behind(&mut self, open: OpenIn, location: Location) {
        let active = self.active;
        self.go(open, location);
        self.active = active;
        self.thumbs_stale = true;
    }

    pub(super) fn stop_drag(&mut self) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        if drag.native {
            self.stopped_drag = Some(if drag.own {
                Stopped::Own
            } else {
                Stopped::Foreign
            });
            self.effects.push(Effect::AcceptDrop(None));
        }
        true
    }

    fn start_drag(&mut self, paths: Vec<PathBuf>, point: Point) {
        self.menu = None;
        self.stopped_drag = None;
        let inside = self.in_archive(&paths);
        self.drag = Some(Drag {
            paths: paths.clone(),
            copy_only: inside,
            own: true,
            native: self.native_drag && !inside,
            point,
            over: None,
            action: None,
            since: self.now,
            edge: None,
        });
        if inside {
            self.drag_out(&paths);
        } else if self.native_drag {
            self.effects.push(Effect::StartDrag(paths));
        }
    }

    fn zones(&self) -> Vec<(iced::widget::Id, DropZone)> {
        let mut zones: Vec<DropZone> = self
            .tab()
            .panes
            .iter()
            .map(|pane| DropZone::Pane(pane.id))
            .collect();
        zones.extend((0..self.tabs.len()).map(DropZone::Tab));
        for pane in &self.tab().panes {
            if let Some(folder) = self.real_folder(pane) {
                zones.extend(
                    zestfiles_core::nav::crumbs(&folder, &self.env.home)
                        .into_iter()
                        .map(|crumb| DropZone::Folder(crumb.path)),
                );
            }
        }
        zones.push(DropZone::Folder(self.env.home.clone()));
        zones.push(DropZone::Folder("/".into()));
        zones.extend(
            self.sidebar
                .places
                .iter()
                .map(|place| DropZone::Folder(place.path.clone())),
        );
        zones.extend(
            self.sidebar
                .bookmarks
                .iter()
                .filter_map(|bookmark| bookmark.path())
                .filter(|path| !self.sidebar.missing.contains(path))
                .map(DropZone::Folder),
        );
        zones.extend(
            self.sidebar
                .devices
                .iter()
                .filter_map(|(device, _)| device.mount.clone())
                .map(DropZone::Folder),
        );
        zones.extend(
            self.sidebar
                .shares
                .iter()
                .filter(|share| share.mounted)
                .map(|share| DropZone::Folder(share.path.clone())),
        );
        for (folder, children) in &self.sidebar.tree {
            zones.push(DropZone::Folder(folder.clone()));
            zones.extend(
                children
                    .iter()
                    .map(|(path, _)| DropZone::Folder(path.clone())),
            );
        }
        zones.push(DropZone::Trash);
        zones.push(DropZone::Bookmarks);
        zones.extend((0..self.sidebar.bookmarks.len()).map(DropZone::BookmarkRow));
        let mut seen = std::collections::HashSet::new();
        zones
            .into_iter()
            .map(|zone| (ids::zone(&zone), zone))
            .filter(|(id, _)| seen.insert(id.clone()))
            .collect()
    }

    pub(super) fn drag_message(&mut self, message: DragMessage) {
        if let Some(stopped) = self.stopped_drag {
            match message {
                DragMessage::Motion(_) | DragMessage::Files { .. } => return,
                DragMessage::Leave if stopped == Stopped::Own => return,
                DragMessage::Drop { .. }
                | DragMessage::DropText { .. }
                | DragMessage::DropOther { .. } => {
                    self.stopped_drag = None;
                    return;
                }
                DragMessage::Leave | DragMessage::Finished(_) => self.stopped_drag = None,
                _ => {}
            }
        }
        match message {
            DragMessage::Ready => self.native_drag = true,
            DragMessage::Refused => {
                if let Some(drag) = &mut self.drag {
                    drag.native = false;
                }
            }
            DragMessage::Motion(point) => {
                if self.drag.is_none() {
                    self.drag = Some(Drag {
                        paths: Vec::new(),
                        copy_only: false,
                        own: false,
                        native: true,
                        point,
                        over: None,
                        action: None,
                        since: self.now,
                        edge: None,
                    });
                }
                if let Some(drag) = &mut self.drag {
                    drag.point = point;
                }
                self.effects.push(Effect::Locate {
                    point,
                    zones: self.zones(),
                    dropped: None,
                });
            }
            DragMessage::Files { paths, copy_only } => {
                if let Some(drag) = self.drag.as_mut().filter(|drag| !drag.own) {
                    drag.paths = paths;
                    drag.copy_only = copy_only;
                    self.refresh_drop_action();
                }
            }
            DragMessage::Leave => match &mut self.drag {
                Some(drag) if drag.own => {
                    drag.over = None;
                    drag.action = None;
                    drag.edge = None;
                }
                _ => self.drag = None,
            },
            DragMessage::Drop {
                point,
                paths,
                action,
            } => self.effects.push(Effect::Locate {
                point,
                zones: self.zones(),
                dropped: Some(Dropped::Files(paths, action)),
            }),
            DragMessage::DropText { point, text } => self.effects.push(Effect::Locate {
                point,
                zones: self.zones(),
                dropped: Some(Dropped::Text(text)),
            }),
            DragMessage::DropOther { point, dropped } => self.effects.push(Effect::Locate {
                point,
                zones: self.zones(),
                dropped: Some(dropped),
            }),
            DragMessage::Finished(_) => {
                self.drag = None;
            }
            DragMessage::Located {
                point,
                zones,
                dropped,
            } => {
                let target = self.target(point, &zones);
                match dropped {
                    None => {
                        let edge = self.edge(point);
                        if let Some(drag) = &mut self.drag {
                            drag.edge = edge;
                        }
                        self.drag_over(target);
                    }
                    Some(Dropped::Files(paths, action)) => {
                        let drag = self.drop_drag();
                        let copy_only = drag.as_ref().is_some_and(|drag| drag.copy_only);
                        let drag = drag.filter(|drag| drag.own);
                        let own = drag.is_some();
                        if !own && self.dialogs.is_empty() && self.show_dropped(&paths) {
                            return;
                        }
                        let paths = match drag {
                            Some(drag) if self.in_archive(&drag.paths) => drag.paths,
                            _ => paths,
                        };
                        if let Some(target) = target {
                            let foreign = (!own).then_some(action);
                            self.dropped(&target, paths, foreign, copy_only);
                        }
                    }
                    Some(Dropped::Text(text)) => {
                        self.drop_drag();
                        if let Some(folder) = self.folder_for_drop(target) {
                            self.write_dropped(
                                folder,
                                "Dropped text.txt".into(),
                                text.into_bytes(),
                            );
                        }
                    }
                    Some(Dropped::Link { url, title }) => {
                        self.drop_drag();
                        if let Some(folder) = self.folder_for_drop(target) {
                            self.link_dropped(folder, &url, title);
                        }
                    }
                    Some(Dropped::Data { address, picture }) => {
                        self.drop_drag();
                        if let Some(folder) = self.folder_for_drop(target) {
                            self.picture_dropped(folder, address, picture);
                        }
                    }
                }
            }
            DragMessage::Perform {
                action,
                paths,
                folder,
            } => {
                self.menu = None;
                self.start_job(JobSpec::Transfer {
                    action,
                    sources: paths,
                    folder,
                });
            }
        }
    }

    fn folder_for_drop(&mut self, target: Option<DropTarget>) -> Option<PathBuf> {
        let folder = target?.folder?;
        let locked = self
            .panes()
            .any(|pane| !pane.can_change() && pane.folder() == Some(&*folder) && pane.is_listed());
        if locked {
            let text = super::access::read_only(&folder);
            if self.pane().folder() == Some(&*folder) {
                self.toast_read_only(text);
            } else {
                self.toast(ToastKind::Error, text);
            }
            return None;
        }
        Some(folder)
    }

    fn edge(&self, point: Point) -> Option<(PaneId, f32)> {
        if !self.dialogs.is_empty() {
            return None;
        }
        let pane = self
            .tab()
            .panes
            .iter()
            .find(|pane| pane.area().contains(point))?;
        let area = pane.area();
        let above = point.y - area.y;
        let below = area.y + area.height - point.y;
        let limit = pane.geometry(&self.config).height - pane.viewport.height;
        if above < EDGE && pane.offset > 0.0 {
            Some((pane.id, (above - EDGE) / 3.0))
        } else if below < EDGE && pane.offset < limit {
            Some((pane.id, (EDGE - below) / 3.0))
        } else {
            None
        }
    }

    pub fn target(&self, point: Point, zones: &[(DropZone, Rectangle)]) -> Option<DropTarget> {
        if !self.dialogs.is_empty() {
            return None;
        }
        if let Some(gap) = self.bookmark_gap(point, zones) {
            return Some(gap);
        }
        let (zone, _) = zones
            .iter()
            .filter(|(zone, _)| !matches!(zone, DropZone::BookmarkRow(_)))
            .filter(|(_, bounds)| bounds.contains(point))
            .min_by(|(_, a), (_, b)| a.area().total_cmp(&b.area()))?;
        let mut target = DropTarget {
            zone: zone.clone(),
            folder: None,
            item: None,
        };
        match zone {
            DropZone::Trash
            | DropZone::Bookmarks
            | DropZone::BookmarkRow(_)
            | DropZone::BookmarkGap(_) => {}
            DropZone::Folder(path) => target.folder = Some(path.clone()),
            DropZone::Tab(index) => {
                let pane = self.tabs.get(*index)?.pane();
                target.folder = Some(pane.folder()?.to_path_buf());
            }
            DropZone::Pane(id) => {
                let pane = self
                    .find_pane(*id)
                    .filter(|pane| !matches!(pane.location(), Location::Archive { .. }))?;
                let index = pane.item_at(&pane.geometry(&self.config), point);
                let over = index.and_then(|index| pane.entry(index)).filter(|entry| {
                    entry.is_dir()
                        && !self
                            .drag
                            .as_ref()
                            .is_some_and(|drag| drag.paths.contains(&entry.path))
                });
                match (over, pane.location()) {
                    (Some(entry), _) if pane.trashed.is_empty() => {
                        target.item = index;
                        target.folder = Some(entry.path.clone());
                    }
                    (_, Location::Trash) => target.zone = DropZone::Trash,
                    (_, Location::Path(path)) if pane.search.is_none() => {
                        let above = index.and_then(|index| pane.parent_row(index));
                        let folder = above.and_then(|above| pane.entry(above));
                        target.item = above;
                        target.folder =
                            Some(folder.map_or_else(|| path.clone(), |entry| entry.path.clone()));
                    }
                    _ => return None,
                }
            }
        }
        Some(target)
    }

    fn carries_folder(&self) -> bool {
        self.carries_folder_among(usize::MAX)
    }

    pub(super) fn carries_folder_among(&self, limit: usize) -> bool {
        let Some(drag) = &self.drag else {
            return false;
        };
        drag.paths.iter().take(limit).any(|path| {
            let known = self.tabs.iter().flat_map(|tab| &tab.panes);
            match known.filter_map(|pane| pane.find(path)).next() {
                Some(entry) => entry.is_dir(),
                None => self.env.outside.is_remote(path) || path.is_dir(),
            }
        })
    }

    fn drag_over(&mut self, target: Option<DropTarget>) {
        let modifiers = self.modifiers;
        let now = self.now;
        let inside = self
            .drag
            .as_ref()
            .is_some_and(|drag| self.in_archive(&drag.paths));
        let folders = target
            .as_ref()
            .is_some_and(|target| target.zone == DropZone::Bookmarks)
            && self.carries_folder();
        let stays = self.drag.as_ref().is_some_and(|drag| {
            !drag.paths.is_empty() && drag.paths.iter().all(|path| self.is_in_trash(path))
        });
        let outside = self.env.outside.as_ref();
        let Some(drag) = &mut self.drag else {
            return;
        };
        if let Some(DropTarget {
            zone: DropZone::Tab(index),
            ..
        }) = &target
            && *index < self.tabs.len()
        {
            self.active = *index;
        }
        let action = target.as_ref().and_then(|target| match &target.zone {
            DropZone::Trash | DropZone::Bookmarks | DropZone::BookmarkGap(_) if inside => None,
            DropZone::Trash => (!stays).then_some(DropAction::Move),
            DropZone::BookmarkGap(_) => Some(DropAction::Link),
            DropZone::Bookmarks => match &drag.over {
                Some(over) if over.zone == DropZone::Bookmarks => drag.action,
                _ if drag.paths.is_empty() => Some(DropAction::Link),
                _ => folders.then_some(DropAction::Link),
            },
            _ => {
                let folder = target.folder.as_deref()?;
                if drag.paths.iter().any(|path| folder.starts_with(path)) {
                    return None;
                }
                let action = match choose_action(modifiers, &drag.paths, folder, outside) {
                    _ if inside => DropAction::Copy,
                    DropAction::Move if drag.copy_only => DropAction::Copy,
                    action => action,
                };
                let stays = action == DropAction::Move
                    && !drag.paths.is_empty()
                    && drag.paths.iter().all(|path| path.parent() == Some(folder));
                (!stays).then_some(action)
            }
        });
        let changed = drag.action != action;
        if drag.over != target {
            drag.since = now;
        }
        drag.over = target;
        drag.action = action;
        if drag.native && (changed || !drag.own) {
            self.effects.push(Effect::AcceptDrop(action));
        }
    }

    pub(super) fn refresh_drop_action(&mut self) {
        if let Some(target) = self.drag.as_ref().and_then(|drag| drag.over.clone()) {
            self.drag_over(Some(target));
        }
    }

    fn dropped(
        &mut self,
        target: &DropTarget,
        paths: Vec<PathBuf>,
        foreign: Option<DropAction>,
        copy_only: bool,
    ) {
        if paths.is_empty() {
            return;
        }
        match &target.zone {
            zone if self.in_archive(&paths) => {
                if !matches!(zone, DropZone::Trash | DropZone::Bookmarks)
                    && let Some(folder) = target.folder.clone()
                {
                    self.start_job(JobSpec::Transfer {
                        action: DropAction::Copy,
                        sources: paths,
                        folder,
                    });
                }
            }
            DropZone::Trash => {
                let kept = paths.into_iter().filter(|path| !self.is_in_trash(path));
                let paths: Vec<PathBuf> = kept.collect();
                if !paths.is_empty() {
                    self.start_job(JobSpec::Trash(paths));
                }
            }
            DropZone::BookmarkGap(gap) => {
                let place = self.place_of_gap(*gap);
                self.look_up(Lookup::Read {
                    paths,
                    purpose: Purpose::BookmarksAt(place),
                });
            }
            DropZone::Bookmarks => {
                self.look_up(Lookup::Read {
                    paths,
                    purpose: Purpose::Bookmarks,
                });
            }
            _ => {
                let Some(folder) = target.folder.clone() else {
                    return;
                };
                if paths.iter().any(|path| folder.starts_with(path)) {
                    return;
                }
                let action = match foreign {
                    Some(action) if self.modifiers.is_empty() => action,
                    _ => {
                        let outside = self.env.outside.as_ref();
                        choose_action(self.modifiers, &paths, &folder, outside)
                    }
                };
                let action = match action {
                    DropAction::Move if copy_only => DropAction::Copy,
                    action => action,
                };
                if action == DropAction::Move
                    && paths.iter().all(|path| path.parent() == Some(&folder))
                {
                    return;
                }
                if self.config.behaviour.ask_on_drop && self.modifiers.is_empty() {
                    let entries = self.drop_menu(&paths, &folder, copy_only);
                    self.menu = Some(Menu::new(self.cursor, entries));
                    return;
                }
                self.start_job(JobSpec::Transfer {
                    action,
                    sources: paths,
                    folder,
                });
            }
        }
    }
}

fn left_release(kind: Kind) -> bool {
    kind == Kind::Release(Button::Left)
}

fn choose_action(
    modifiers: Modifiers,
    sources: &[PathBuf],
    folder: &Path,
    outside: &dyn Outside,
) -> DropAction {
    if modifiers.control() && modifiers.shift() || modifiers.alt() {
        return DropAction::Link;
    }
    if modifiers.control() {
        return DropAction::Copy;
    }
    if modifiers.shift() {
        return DropAction::Move;
    }
    let mut places: Vec<PathBuf> = sources
        .iter()
        .filter_map(|path| path.parent())
        .map(Path::to_path_buf)
        .collect();
    places.dedup();
    if places.is_empty() {
        return DropAction::Copy;
    }
    places.push(folder.to_path_buf());
    let wanted = places.len();
    let near = outside.near(places);
    if near.len() < wanted {
        return DropAction::Copy;
    }
    let device = |path: &Path| std::fs::symlink_metadata(path).ok().map(|data| data.dev());
    let target = device(folder);
    if target.is_some() && near.iter().all(|place| device(place) == target) {
        DropAction::Move
    } else {
        DropAction::Copy
    }
}

#[cfg(test)]
mod tests {
    use super::super::outside::System;
    use super::*;

    #[test]
    fn files_are_moved_on_their_own_disk_and_copied_to_another() {
        let folder = tempfile::tempdir().unwrap();
        let here = [folder.path().join("from/a.txt")];
        std::fs::create_dir(folder.path().join("from")).unwrap();
        let elsewhere = [PathBuf::from("/proc/version")];
        let mixed = [here[0].clone(), elsewhere[0].clone()];
        let act = |modifiers, sources: &[PathBuf]| {
            choose_action(modifiers, sources, folder.path(), &System::default())
        };
        let plain = Modifiers::empty();
        assert_eq!(act(plain, &here), DropAction::Move);
        assert_eq!(act(plain, &elsewhere), DropAction::Copy);
        assert_eq!(act(plain, &mixed), DropAction::Copy);
        assert_eq!(act(plain, &[]), DropAction::Copy);
        for (modifiers, action) in [
            (Modifiers::CTRL, DropAction::Copy),
            (Modifiers::SHIFT, DropAction::Move),
            (Modifiers::ALT, DropAction::Link),
            (Modifiers::CTRL | Modifiers::SHIFT, DropAction::Link),
        ] {
            assert_eq!(act(modifiers, &here), action, "{modifiers:?}");
            assert_eq!(act(modifiers, &elsewhere), action, "{modifiers:?}");
        }
    }
}
