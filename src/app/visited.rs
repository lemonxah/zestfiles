use super::App;
use super::menu::{Menu, MenuEntry};
use super::menus::item;
use super::message::{Message, PaneId, PaneMessage};
use crate::ui::pathbar::symbol_for;
use iced::Point;
use std::path::Path;
use zestfiles_core::nav::Location;

impl App {
    pub fn history_menu(&self, forward: bool) -> Vec<MenuEntry> {
        let pane = self.pane();
        let home = &self.env.home;
        let places: Vec<&Location> = if forward {
            pane.history.future().iter().rev().collect()
        } else {
            pane.history.past().iter().rev().collect()
        };
        let titles: Vec<String> = places.iter().map(|place| place.title(home)).collect();
        places
            .iter()
            .enumerate()
            .map(|(at, place)| {
                let steps = at as isize + 1;
                let title = &titles[at];
                let shared = places
                    .iter()
                    .zip(&titles)
                    .any(|(other, known)| known == title && other != place);
                let above = self.place_of(place);
                let label = match above.as_deref().and_then(Path::parent) {
                    Some(parent) if shared => {
                        format!("{title} in {}", Location::Path(parent.into()).title(home))
                    }
                    _ => title.clone(),
                };
                item(
                    label,
                    symbol_for(place, home),
                    Message::Pane(
                        pane.id,
                        PaneMessage::HistoryJump(if forward { steps } else { -steps }),
                    ),
                )
            })
            .collect()
    }

    pub(super) fn open_history(&mut self, forward: bool, point: Point) {
        let entries = self.history_menu(forward);
        if !entries.is_empty() {
            self.menu = Some(Menu::new(point, entries));
        }
    }

    pub(super) fn jump_in_history(&mut self, id: PaneId, by: isize) {
        self.menu = None;
        self.move_in_history(id, by);
    }

    pub(super) fn move_in_history(&mut self, id: PaneId, by: isize) {
        if !self
            .find_pane(id)
            .is_some_and(|pane| pane.history.reaches(by))
        {
            return;
        }
        self.leave(id);
        if let Some(pane) = self.find_pane_mut(id) {
            pane.history.jump(by);
        }
        self.arrive(id, None);
    }
}
