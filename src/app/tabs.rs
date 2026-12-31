use super::App;
use super::effect::next_id;
use super::menu::Menu;
use super::message::{Message, OpenIn, PaneId, TabMessage};
use super::pane::Pane;
use super::{ToastKind, effect::Effect};
use iced::Size;
use std::path::PathBuf;
use zestfiles_core::nav::Location;

const TAB_LIMIT: usize = 100;

impl App {
    fn tab_shown(&mut self) {
        self.thumbs_stale = true;
        self.scroll_stale = true;
    }

    fn estimated_viewport(&self) -> Size {
        let panels = self.panels();
        let width =
            self.window.width - panels.beside(panels.sidebar) - panels.beside(panels.preview);
        Size::new(
            width.max(200.0),
            (self.window.height - super::TOOLBAR_HEIGHT - super::status_height(self.style.size))
                .max(100.0),
        )
    }

    pub(super) fn new_pane(&mut self, location: Location) -> Pane {
        let mut pane = Pane::new(next_id(), location, &self.config, self.estimated_viewport());
        pane.apply_view(&self.session, &self.config);
        pane.wanted = self.chooser.as_ref().map(|chooser| chooser.wanted());
        pane
    }

    pub fn add_tab(&mut self, location: Location) -> Option<PaneId> {
        let pane = self.new_pane(location);
        self.insert_tab(pane)
    }

    fn has_all_tabs(&mut self) -> bool {
        let full = self.tabs.len() >= TAB_LIMIT;
        if full {
            self.toast(ToastKind::Error, "Too many tabs are open");
        }
        full
    }

    pub(super) fn insert_tab(&mut self, pane: Pane) -> Option<PaneId> {
        if self.has_all_tabs() {
            return None;
        }
        let id = pane.id;
        let tab = super::Tab {
            id: next_id(),
            panes: vec![pane],
            focused: 0,
            ratio: 0.5,
            comparison: None,
        };
        let at = if self.tabs.is_empty() {
            0
        } else {
            self.active + 1
        };
        self.tabs.insert(at, tab);
        self.active = at;
        self.load(id);
        self.tab_shown();
        Some(id)
    }

    pub fn add_tab_showing(&mut self, paths: Vec<PathBuf>) {
        let Some(parent) = paths.first().and_then(|path| path.parent()) else {
            self.add_tab(Location::Path("/".into()));
            return;
        };
        let id = self.add_tab(Location::Path(parent.to_path_buf()));
        if let Some(pane) = id.and_then(|id| self.find_pane_mut(id)) {
            pane.select_later(paths);
        }
    }

    pub fn add_pane(&mut self, location: Location) {
        if self.tab().panes.len() > 1 {
            return;
        }
        let pane = self.new_pane(location);
        self.insert_pane(pane);
    }

    pub(super) fn insert_pane(&mut self, pane: Pane) {
        let id = pane.id;
        let tab = self.tab_mut();
        tab.panes.push(pane);
        tab.focused = 1;
        tab.ratio = 0.5;
        for pane in &mut tab.panes {
            pane.viewport.width = (pane.viewport.width / 2.0).max(150.0);
        }
        self.load(id);
    }

    pub fn toggle_split(&mut self) {
        if self.tab().panes.len() > 1 {
            self.close_comparison(self.active);
            let other = 1 - self.tab().focused.min(1);
            let tab = self.tab_mut();
            let closed = tab.panes.remove(other);
            closed.control.cancel();
            let closed = closed.id;
            tab.focused = 0;
            for pane in &mut tab.panes {
                pane.viewport.width *= 2.0;
            }
            self.drop_lookups(closed);
        } else {
            let location = self.pane().location().clone();
            self.add_pane(location);
        }
        self.tab_shown();
    }

    pub fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            self.handle(Message::CloseRequested);
            return;
        }
        let tab = self.tabs.remove(index);
        for pane in &tab.panes {
            pane.control.cancel();
            self.drop_lookups(pane.id);
        }
        self.closed.push((tab.panes[0].location().clone(), index));
        if self.closed.len() > 30 {
            self.closed.remove(0);
        }
        if self.active > index || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        self.tab_shown();
    }

    pub fn reopen_tab(&mut self) {
        if !self.closed.is_empty()
            && !self.has_all_tabs()
            && let Some((location, index)) = self.closed.pop()
        {
            self.active = index.saturating_sub(1).min(self.tabs.len() - 1);
            self.add_tab(location);
            let from = self.active;
            self.move_tab(from, index);
        }
    }

    fn move_tab(&mut self, from: usize, to: usize) {
        let to = to.min(self.tabs.len() - 1);
        if from >= self.tabs.len() || from == to {
            return;
        }
        let active = self.tab().id;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = self
            .tabs
            .iter()
            .position(|tab| tab.id == active)
            .unwrap_or(0);
    }

    pub fn step_tab(&mut self, by: isize) {
        let count = self.tabs.len() as isize;
        self.active = (self.active as isize + by).rem_euclid(count) as usize;
        self.tab_shown();
    }

    pub(super) fn tab_message(&mut self, message: TabMessage) {
        match message {
            TabMessage::Select(index) => {
                if index < self.tabs.len() {
                    self.active = index;
                    self.tab_shown();
                }
            }
            TabMessage::Close(index) => {
                self.menu = None;
                self.close_tab(index);
            }
            TabMessage::CloseOthers(index) => {
                self.menu = None;
                if let Some(keep) = self.tabs.get(index).map(|tab| tab.id) {
                    while let Some(other) = self.tabs.iter().position(|tab| tab.id != keep) {
                        self.close_tab(other);
                    }
                }
            }
            TabMessage::Duplicate(index) => {
                self.menu = None;
                if let Some(tab) = self.tabs.get(index) {
                    let location = tab.pane().location().clone();
                    self.active = index;
                    self.add_tab(location);
                }
            }
            TabMessage::New => {
                self.menu = None;
                let location = self.pane().location().clone();
                self.add_tab(location);
            }
            TabMessage::Move { from, to } => {
                self.menu = None;
                self.move_tab(from, to);
            }
            TabMessage::Menu(index, point) => {
                self.menu = Some(Menu::new(point, self.tab_menu(index)));
            }
            TabMessage::SplitResized(ratio) => {
                self.tab_mut().ratio = ratio.clamp(0.15, 0.85);
            }
        }
    }

    pub(super) fn move_split(&mut self, by: f32) {
        if self.tab().panes.len() > 1 {
            let ratio = self.tab().ratio + by;
            self.tab_message(TabMessage::SplitResized(ratio));
        }
    }

    pub(super) fn asked_here(&self, open: OpenIn) -> OpenIn {
        match open {
            OpenIn::Here => OpenIn::Pane(self.pane().id),
            open => open,
        }
    }

    pub fn go(&mut self, open: OpenIn, location: Location) {
        let location = self.settled(location);
        match open {
            _ if self.chooser.is_some() => {
                let id = self.pane().id;
                self.navigate(id, location);
            }
            OpenIn::Here => {
                let id = self.pane().id;
                self.navigate(id, location);
            }
            OpenIn::Pane(id) if self.find_pane(id).is_some() => self.navigate(id, location),
            OpenIn::Pane(_) | OpenIn::NewTab => {
                self.add_tab(location);
            }
            OpenIn::OtherPane => match self.tab().other().map(|pane| pane.id) {
                Some(id) => self.navigate(id, location),
                None => self.add_pane(location),
            },
            OpenIn::NewWindow => self
                .effects
                .push(Effect::NewWindow(Some(self.lasting(&location).to_text()))),
        }
    }
}
