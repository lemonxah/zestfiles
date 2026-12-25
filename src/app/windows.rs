use super::dialog::{Confirm, Dialog};
use super::effect::Effect;
use super::message::{Failure, Message, OpenIn, PaneId};
use super::pane::Pane;
use super::{App, Start, Tab, ToastKind};
use std::path::Path;
use zestfiles_core::config::{Config, OpenFoldersIn, StartIn};
use zestfiles_core::instance::Request;
use zestfiles_core::moved::{MovedPane, MovedTab, Place};
use zestfiles_core::nav::{Input, Location, parse_input};
use zestfiles_core::places::path_to_uri;

#[derive(Clone, Debug)]
pub enum WindowMessage {
    Asked(Box<Request>),
    MoveTab(usize),
    TabMoved(u64, Result<(), Failure>),
    CloseTabInstead,
    AskAgain(bool),
}

fn address(text: &str, current: &Path, home: &Path) -> String {
    match parse_input(text, current, home) {
        Input::Location(Location::Path(path)) | Input::File(path) => path_to_uri(&path),
        Input::Location(location) => location.to_text(),
        Input::Remote(uri) => uri,
        Input::Missing(path) if path.is_absolute() => path_to_uri(&path),
        Input::Missing(_) => text.to_string(),
    }
}

pub fn request(config: &Config, start: &Start, current: &Path, home: &Path) -> Option<Request> {
    let named = !start.locations.is_empty() || !start.select.is_empty();
    let shared = config.behaviour.open_folders_in == OpenFoldersIn::Tab
        && named
        && !start.fresh
        && start.tab.is_none();
    shared.then(|| Request {
        locations: start
            .locations
            .iter()
            .map(|text| address(text, current, home))
            .collect(),
        select: start.select.clone(),
        properties: start.properties,
        token: None,
    })
}

fn moved(pane: &Pane) -> MovedPane {
    let places = |places: &[Location]| places.iter().map(Place::from).collect();
    let cursor = pane.selection.cursor();
    let mut selection = pane.selected_paths();
    if let Some(at) = selection.iter().position(|path| Some(&**path) == cursor) {
        selection[..=at].rotate_right(1);
    }
    MovedPane {
        past: places(pane.history.past()),
        current: Place::from(pane.location()),
        future: places(pane.history.future()),
        mode: pane.mode,
        sort: pane.sort,
        group: pane.group,
        zoom: pane.zoom,
        offset: pane.offset,
        filter: pane.filter.clone(),
        selection,
    }
}

impl App {
    pub(super) fn window_message(&mut self, message: WindowMessage) {
        match message {
            WindowMessage::Asked(request) => self.take_request(*request),
            WindowMessage::MoveTab(index) => {
                self.menu = None;
                self.move_to_window(index);
            }
            WindowMessage::TabMoved(id, result) => self.tab_moved(id, result),
            WindowMessage::CloseTabInstead => {
                self.dialogs
                    .retain(|dialog| !matches!(dialog, Dialog::Confirm(Confirm::CloseTabs { .. })));
                if self.tabs.len() > 1 {
                    self.close_tab(self.active);
                }
            }
            WindowMessage::AskAgain(on) => {
                if let Some(Dialog::Confirm(Confirm::CloseTabs { ask_again })) =
                    self.dialogs.last_mut()
                {
                    *ask_again = on;
                }
            }
        }
    }

    pub(super) fn start_folder(&self) -> Option<String> {
        let behaviour = &self.config.behaviour;
        (behaviour.start_in == StartIn::Folder && !behaviour.start_folder.trim().is_empty())
            .then(|| address(&behaviour.start_folder, &self.env.home, &self.env.home))
    }

    fn take_request(&mut self, request: Request) {
        if self.closing {
            return;
        }
        self.menu = None;
        self.show(Start {
            locations: request.locations,
            select: request.select,
            properties: request.properties,
            ..Start::default()
        });
        self.effects.push(Effect::Attention(request.token));
    }

    pub(super) fn move_to_window(&mut self, index: usize) {
        if self.tabs.len() < 2 {
            return;
        }
        if let Some(tab) = self.tabs.get(index) {
            self.effects.push(Effect::MoveTab(
                tab.id,
                Box::new(MovedTab {
                    panes: tab.panes.iter().map(moved).collect(),
                    focused: tab.focused,
                    ratio: tab.ratio,
                }),
            ));
        }
    }

    fn tab_moved(&mut self, id: u64, result: Result<(), Failure>) {
        if let Err(failure) = result {
            self.toast(ToastKind::Error, failure.text);
            return;
        }
        if self.tabs.len() > 1
            && let Some(index) = self.tabs.iter().position(|tab| tab.id == id)
        {
            self.close_tab(index);
            self.closed.pop();
        }
    }

    pub(super) fn take_tab(&mut self, tab: MovedTab) {
        let mut ids: Vec<PaneId> = Vec::new();
        for pane in tab.panes.into_iter().take(2) {
            let Some(history) = pane.history() else {
                continue;
            };
            let location = history.current().clone();
            let id = if ids.is_empty() {
                self.add_tab(location.clone())
            } else {
                self.add_pane(location.clone());
                self.pane().id
            };
            ids.push(id);
            if let Some(shown) = self.find_pane_mut(id) {
                shown.history = history;
                shown.mode = pane.mode;
                shown.sort = pane.sort;
                shown.group = pane.group;
                shown.zoom = pane.zoom.clamp(16, 256);
                shown.filter = pane.filter;
                shown.select_after = pane.selection;
                shown
                    .positions
                    .insert(location, (pane.offset.max(0.0), None));
            }
        }
        if ids.is_empty() {
            return;
        }
        let shown: &mut Tab = self.tab_mut();
        shown.focused = tab.focused.min(shown.panes.len() - 1);
        shown.ratio = if tab.ratio.is_finite() {
            tab.ratio.clamp(0.15, 0.85)
        } else {
            0.5
        };
    }

    pub(super) fn set_wallpaper(&mut self) {
        let file = match self.pane().selected().as_slice() {
            [entry] if entry.mime.starts_with("image/") => entry.path.clone(),
            _ => {
                self.toast(ToastKind::Info, "Select one picture");
                return;
            }
        };
        self.effects.push(Effect::Wallpaper {
            command: self.config.behaviour.wallpaper_command.trim().to_string(),
            file,
        });
    }

    pub(super) fn close_or_ask(&mut self) {
        if self.tabs.len() < 2 || !self.config.behaviour.confirm_close_tabs {
            self.handle(Message::CloseNow);
            return;
        }
        self.dialogs
            .retain(|dialog| !matches!(dialog, Dialog::Confirm(_)));
        self.dialogs
            .push(Dialog::Confirm(Confirm::CloseTabs { ask_again: true }));
    }

    pub(super) fn close_with_tabs(&mut self, ask_again: bool) {
        if !ask_again {
            self.change_config(|config| config.behaviour.confirm_close_tabs = false);
        }
        self.handle(Message::CloseNow);
    }

    pub(super) fn connect_all(&mut self, uris: Vec<String>, first: OpenIn) {
        for (index, uri) in uris.into_iter().enumerate() {
            let open = if index == 0 { first } else { OpenIn::NewTab };
            self.connect(uri, None, open);
        }
    }
}
