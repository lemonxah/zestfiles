use super::dialog::Dialog;
use super::effect::Effect;
use super::menu::MenuEntry;
use super::menus::item;
use super::message::{Failure, Generation, Message, OpenIn, PaneId, PaneMessage, SidebarMessage};
use super::pane::{Pane, SearchState, Status};
use super::results::Checked;
use super::{App, ToastKind, ids};
use std::time::SystemTime;
use zestfiles_core::nav::Location;
use zestfiles_core::search::{Area, SavedSearch, Scope, SearchChange, Source, TypeFilter};

#[derive(Clone, Debug)]
pub enum FinderMessage {
    Scope(Scope),
    ReadDisks(bool),
    Source(Generation, Source),
    Place(Generation, bool),
    Rechecked(Checked),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SaveSearch {
    pub search: SavedSearch,
    pub pane: PaneId,
}

impl Pane {
    pub fn searches_elsewhere(&self) -> bool {
        self.search
            .as_ref()
            .is_some_and(|search| search.scope != Scope::Folder && search.is_asking())
    }

    pub fn is_asking(&self) -> bool {
        self.search.as_ref().is_some_and(SearchState::is_asking)
    }
}

impl App {
    pub fn search_area(&self, pane: &Pane) -> Option<Area> {
        let search = pane.search.as_ref()?;
        Some(match search.scope {
            Scope::Folder => Area::Folder(pane.folder()?.to_path_buf()),
            Scope::Home => Area::Folder(self.env.home.clone()),
            Scope::Everywhere => Area::Disks {
                index: !search.read_disks,
            },
        })
    }

    pub fn open_search(&mut self) {
        let id = self.pane().id;
        if self.pane().search.is_none() {
            let folder = self.pane().folder().is_some();
            if !folder {
                self.navigate(id, Location::Path(self.env.home.clone()));
            }
            let mut search = SearchState {
                scope: if folder { Scope::Folder } else { Scope::Home },
                returns: !folder,
                ..SearchState::default()
            };
            search.query.recursive = true;
            search.query.hidden = self.config.view.show_hidden;
            self.pane_mut().search = Some(search);
        }
        self.effects.push(Effect::Focus(ids::search(id)));
    }

    pub(super) fn close_search(&mut self, id: PaneId) {
        let config = self.config.clone();
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let Some(search) = pane.search.take() else {
            return;
        };
        if search.returns && pane.history.abandon() {
            self.arrive(id, None);
            return;
        }
        pane.lines.clear();
        pane.clear_entries();
        pane.arrange(&config);
        pane.status = Status::Loading;
        self.load(id);
    }

    pub(super) fn finder_message(&mut self, id: PaneId, message: FinderMessage) {
        match message {
            FinderMessage::Scope(scope) => self.change_search(id, |search| {
                search.scope = scope;
                search.read_disks = false;
            }),
            FinderMessage::ReadDisks(read) => {
                self.change_search(id, |search| search.read_disks = read);
            }
            FinderMessage::Source(generation, source) => {
                if let Some(pane) = self.current(id, generation)
                    && let Some(search) = &mut pane.search
                {
                    search.source = Some(source);
                }
            }
            FinderMessage::Place(generation, writable) => {
                if let Some(pane) = self.current(id, generation)
                    && !pane.searches_elsewhere()
                {
                    pane.writable = writable;
                }
            }
            FinderMessage::Rechecked(checked) => self.rechecked(id, checked),
        }
    }

    pub(super) fn search_follows(&mut self, id: PaneId, folder: Location) -> bool {
        let Some(pane) = self.find_pane_mut(id) else {
            return false;
        };
        let elsewhere = pane.searches_elsewhere();
        let Some(search) = pane.search.clone() else {
            return false;
        };
        pane.history.replace(folder);
        if elsewhere {
            self.effects.push(Effect::Watch(self.watched()));
            return true;
        }
        let asks = search.is_asking();
        self.arrive(id, None);
        if let Some(pane) = self.find_pane_mut(id) {
            pane.search = Some(search);
        }
        if asks {
            self.load(id);
        }
        true
    }

    fn change_search(&mut self, id: PaneId, change: impl FnOnce(&mut SearchState)) {
        let Some(search) = self.find_pane_mut(id).and_then(|pane| pane.search.as_mut()) else {
            return;
        };
        let mut next = search.with(search.query.clone());
        change(&mut next);
        let asks = next.is_asking();
        *search = next;
        if asks {
            self.load(id);
        }
        self.effects.push(Effect::OfferFocus(ids::search(id)));
    }

    pub fn save_search(&mut self) {
        let pane = self.pane();
        let id = pane.id;
        let Some(search) = pane.search.as_ref().filter(|search| search.is_asking()) else {
            self.toast(
                ToastKind::Info,
                "Search for something first, then save the search",
            );
            return;
        };
        let name = search
            .saved
            .clone()
            .unwrap_or_else(|| suggested_name(search));
        let mut saved = SavedSearch::new(
            &name,
            search.scope,
            pane.folder(),
            &search.query,
            &search.form,
        );
        saved.read_disks = search.read_disks;
        self.dialogs.push(Dialog::SaveSearch(Box::new(SaveSearch {
            search: saved,
            pane: id,
        })));
        self.effects
            .push(Effect::SelectText(ids::dialog(), usize::MAX));
    }

    pub fn knows_search(&self, name: &str) -> bool {
        self.sidebar
            .searches
            .iter()
            .any(|search| search.name == name.trim())
    }

    pub(super) fn submit_saved_search(&mut self, save: SaveSearch) {
        let name = save.search.name.trim().to_string();
        if name.is_empty() {
            return;
        }
        self.dialogs.pop();
        if let Some(search) = self
            .find_pane_mut(save.pane)
            .and_then(|pane| pane.search.as_mut())
        {
            search.saved = Some(name.clone());
        }
        self.effects.push(Effect::Focus(ids::search(save.pane)));
        self.effects
            .push(Effect::ChangeSearches(SearchChange::Save(Box::new(
                SavedSearch {
                    name,
                    ..save.search
                },
            ))));
    }

    pub(super) fn submit_search_name(&mut self, from: String, to: &str) {
        let to = to.trim().to_string();
        if to.is_empty() || to != from && self.knows_search(&to) {
            return;
        }
        self.dialogs.pop();
        if from == to {
            return;
        }
        for search in self
            .tabs
            .iter_mut()
            .flat_map(|tab| &mut tab.panes)
            .filter_map(|pane| pane.search.as_mut())
        {
            if search.saved.as_ref() == Some(&from) {
                search.saved = Some(to.clone());
            }
        }
        self.effects
            .push(Effect::ChangeSearches(SearchChange::Rename { from, to }));
    }

    pub(super) fn searches_loaded(&mut self, searches: Result<Vec<SavedSearch>, Failure>) {
        match searches {
            Ok(searches) => {
                self.sidebar.searches = searches;
                self.sidebar.searches_problem = None;
            }
            Err(failure) => {
                if self.sidebar.searches_problem.as_ref() != Some(&failure.text) {
                    self.toast(ToastKind::Error, failure.text.clone());
                }
                self.sidebar.searches_problem = Some(failure.text);
            }
        }
    }

    pub(super) fn open_saved_search(&mut self, open: OpenIn, saved: &SavedSearch) {
        let folder = saved
            .folder()
            .filter(|_| saved.scope == Scope::Folder)
            .unwrap_or_else(|| self.env.home.clone());
        let place = Location::Path(folder);
        let before = self.pane().location().clone();
        let open = if self.chooser.is_some() {
            OpenIn::Here
        } else {
            open
        };
        let id = match open {
            OpenIn::Here | OpenIn::Pane(_) => {
                let id = self.pane().id;
                self.navigate(id, place.clone());
                id
            }
            OpenIn::OtherPane => {
                let other = self.tab().other().map(|pane| pane.id);
                self.go(open, place.clone());
                other.unwrap_or_else(|| self.pane().id)
            }
            OpenIn::NewTab | OpenIn::NewWindow => {
                let Some(id) = self.add_tab(place.clone()) else {
                    return;
                };
                id
            }
        };
        let search = SearchState {
            query: saved.query(SystemTime::now()),
            form: saved.filters.clone(),
            scope: saved.scope,
            read_disks: saved.read_disks,
            saved: Some(saved.name.clone()),
            returns: open == OpenIn::Here && saved.scope != Scope::Folder && before != place,
            ..SearchState::default()
        };
        if let Some(pane) = self.find_pane_mut(id) {
            pane.search = Some(search);
        }
        self.load(id);
    }
}

impl App {
    pub(super) fn search_menu(
        &self,
        search: &SavedSearch,
        open: impl Fn(OpenIn, &str, &'static str) -> MenuEntry,
    ) -> Vec<MenuEntry> {
        let act = |label: &str, icon, message| item(label, icon, Message::Sidebar(message));
        vec![
            open(OpenIn::Here, "Open", "document-open"),
            open(OpenIn::NewTab, "Open in new tab", "tab-new"),
            open(
                OpenIn::OtherPane,
                "Open in other pane",
                "view-split-left-right",
            ),
            MenuEntry::Separator,
            act(
                "Rename…",
                "document-edit",
                SidebarMessage::RenameSearch(search.name.clone()),
            ),
            MenuEntry::Separator,
            act(
                "Remove search",
                "edit-delete",
                SidebarMessage::RemoveSearch(search.name.clone()),
            )
            .dangerous(),
        ]
    }
}

fn suggested_name(search: &SearchState) -> String {
    let query = &search.query;
    let mut parts: Vec<&str> = vec![query.text.trim()];
    if query.contents {
        parts.push(query.name.trim());
    }
    if query.kind == TypeFilter::Endings {
        parts.push(search.form.endings.trim());
    }
    parts.retain(|part| !part.is_empty());
    let name = parts.join(", ");
    if name.is_empty() {
        "Search".into()
    } else {
        name.chars().take(60).collect()
    }
}

pub fn searched(message: FinderMessage) -> PaneMessage {
    PaneMessage::Finder(message)
}
