use super::dialog::{Confirm, Dialog, DialogMessage};
use super::effect::{Effect, Env};
use super::lookups::{Lookup, Origin};
use super::menu::{MenuEntry, tidy};
use super::message::{Message, OpenIn, SidebarMessage};
use super::pane::Pane;
use super::{App, Start, ids};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use zestfiles_core::Entry;
use zestfiles_core::chooser::{Answer, Ask, Mode, Reply, Request, Wanted, load_session};
use zestfiles_core::config::ToolbarItem;
use zestfiles_core::entry::extension;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::{self, Input, Location};
use zestfiles_core::places::path_to_uri;
use zestfiles_core::session::{self, SavedTab, Session};

const SEALED: &str = "Items in an archive cannot be chosen. Extract them first";

#[derive(Clone, Debug)]
pub enum ChooserMessage {
    Name(String),
    Filter(usize),
    Choice(usize, String),
    Accept,
    Cancel,
    Checked(u64, Reply),
    Abandoned,
}

pub struct Chooser {
    pub request: Request,
    pub name: String,
    pub filter: usize,
    pub values: Vec<String>,
    pub problem: Option<String>,
    pub outcome: Option<Answer>,
    exact: Option<(String, OsString)>,
    check: u64,
    accepting: bool,
    picked: Option<PathBuf>,
    awaited: Vec<PathBuf>,
    clicked: Option<PathBuf>,
    place: Option<Location>,
}

impl Chooser {
    fn new(request: Request) -> Self {
        let mut chooser = Self {
            name: String::new(),
            filter: request.start(),
            values: request
                .choices
                .iter()
                .map(|choice| choice.start())
                .collect(),
            problem: None,
            outcome: None,
            exact: None,
            check: 0,
            accepting: false,
            picked: None,
            awaited: request.file.clone().into_iter().collect(),
            clicked: None,
            place: None,
            request,
        };
        chooser.suggest();
        chooser
    }

    pub fn wanted(&self) -> Wanted {
        self.request.wanted(self.filter)
    }

    pub fn saves(&self) -> bool {
        self.request.mode == Mode::Save
    }

    fn asks_name(&self) -> bool {
        self.saves() && self.name.is_empty()
    }

    fn several(&self) -> bool {
        self.request.multiple && matches!(self.request.mode, Mode::Open | Mode::Folder)
    }

    fn suggest(&mut self) {
        self.take_name(&self.request.suggested());
    }

    fn take_name(&mut self, name: &OsStr) {
        self.name = name.to_string_lossy().into_owned();
        self.exact = Some((self.name.clone(), name.to_os_string()));
    }

    fn typed_name(&self) -> OsString {
        match &self.exact {
            Some((shown, exact)) if *shown == self.name => exact.clone(),
            _ => self.name.clone().into(),
        }
    }

    fn stem(&self) -> usize {
        let letters = self.name.chars().count();
        extension(&self.name).map_or(letters, |ending| letters - ending.chars().count() - 1)
    }

    fn opens(&self, pane: &Pane) -> bool {
        pane.selected().iter().any(|entry| entry.is_dir()) || !self.saves() && !is_sealed(pane)
    }

    fn drops(&self, message: &Message, opens: bool) -> bool {
        match message {
            Message::Command(Command::Open) => !opens,
            Message::Command(
                Command::SelectAll | Command::InvertSelection | Command::SelectPattern,
            ) => !self.several(),
            Message::Command(command) | Message::Here(command) => blocked(*command),
            Message::Go(open, _) | Message::Sidebar(SidebarMessage::Open(open, _)) => {
                *open != OpenIn::Here
            }
            Message::SetViewDefault
            | Message::Views(_)
            | Message::Window(_)
            | Message::FolderIcon(_)
            | Message::Tab(_)
            | Message::Dialog(DialogMessage::Tag(_))
            | Message::Sidebar(
                SidebarMessage::Hidden(_)
                | SidebarMessage::Preferences
                | SidebarMessage::RemoveServer(_),
            ) => true,
            _ => false,
        }
    }

    fn prune(&self, entries: Vec<MenuEntry>, opens: bool) -> Vec<MenuEntry> {
        tidy(
            entries
                .into_iter()
                .filter_map(|entry| match entry {
                    MenuEntry::Item { message, .. } if self.drops(&message, opens) => None,
                    MenuEntry::Submenu {
                        label,
                        icon,
                        entries,
                    } => {
                        let entries = self.prune(entries, opens);
                        (!entries.is_empty()).then_some(MenuEntry::Submenu {
                            label,
                            icon,
                            entries,
                        })
                    }
                    entry => Some(entry),
                })
                .collect(),
        )
    }
}

fn blocked(command: Command) -> bool {
    matches!(
        command,
        Command::NewTab
            | Command::ReopenTab
            | Command::NextTab
            | Command::PreviousTab
            | Command::TabOne
            | Command::TabTwo
            | Command::TabThree
            | Command::TabFour
            | Command::TabFive
            | Command::TabSix
            | Command::TabSeven
            | Command::TabEight
            | Command::TabNine
            | Command::MoveTabLeft
            | Command::MoveTabRight
            | Command::MoveTabToWindow
            | Command::NewWindow
            | Command::OpenInNewTab
            | Command::OpenInNewWindow
            | Command::OpenInOtherPane
            | Command::SplitView
            | Command::CompareSides
            | Command::CopyMissingLeft
            | Command::CopyMissingRight
            | Command::OtherPane
            | Command::MoveSplitLeft
            | Command::MoveSplitRight
            | Command::CopyToOtherPane
            | Command::MoveToOtherPane
            | Command::Preferences
            | Command::Shortcuts
            | Command::About
            | Command::ChangeIcon
            | Command::SetWallpaper
            | Command::Administrator
            | Command::DiskUsage
            | Command::LargestFiles
            | Command::FindDuplicates
            | Command::OlderVersions
            | Command::SelectOlderCopies
            | Command::SelectNewerCopies
    )
}

fn is_sealed(pane: &Pane) -> bool {
    matches!(pane.location(), Location::Archive { .. })
}

fn shown_folder(pane: &Pane) -> Option<&Path> {
    pane.folder().filter(|_| !pane.searches_elsewhere())
}

fn name_in<'a>(pane: &Pane, path: &'a Path) -> &'a OsStr {
    if is_sealed(pane) {
        return path.file_name().unwrap_or_default();
    }
    shown_folder(pane)
        .and_then(|folder| path.strip_prefix(folder).ok())
        .unwrap_or(path)
        .as_os_str()
}

impl Start {
    pub fn env(&self, env: Env) -> Env {
        if self.choose.is_none() {
            return env;
        }
        Env {
            session_file: env.session_file.with_file_name("chooser.toml"),
            ..env
        }
    }

    pub fn session(&self, env: &Env) -> Session {
        if self.choose.is_some() {
            load_session(&env.session_file)
        } else {
            session::load(&env.session_file)
        }
    }
}

impl App {
    pub(super) fn start_chooser(&mut self, start: Start) -> Start {
        let Some(request) = start.choose else {
            return start;
        };
        let request = *request;
        let home = &self.env.home;
        let last =
            self.session
                .tabs
                .first()
                .and_then(|tab| match nav::guess(&tab.location, home, home) {
                    Input::Location(Location::Path(path)) => Some(path),
                    _ => None,
                });
        let file = request.file.clone();
        let beside = file.as_deref().and_then(Path::parent);
        let folders: Vec<PathBuf> = beside
            .map(Path::to_path_buf)
            .into_iter()
            .chain(request.folder.clone())
            .chain(last)
            .collect();
        self.chooser = Some(Box::new(Chooser::new(request)));
        if let Some(first) = folders.first() {
            let pane = self.new_pane(Location::Path(first.clone()));
            self.look_up(Lookup::Begin {
                pane: pane.id,
                file,
                folders,
            });
            self.insert_tab(pane);
        }
        Start {
            fresh: true,
            ..Start::default()
        }
    }

    pub(super) fn chooser_opened(&mut self) {
        if self.chooser.as_ref().is_some_and(|chooser| chooser.saves()) {
            self.select_name();
        }
    }

    pub(super) fn select_name(&mut self) {
        if let Some(chooser) = self.chooser.as_ref().filter(|_| self.dialogs.is_empty()) {
            self.effects
                .push(Effect::SelectText(ids::chooser("name"), chooser.stem()));
        }
    }

    pub(super) fn chooser_closes(&mut self) {
        if let Some(chooser) = &mut self.chooser
            && !std::mem::take(&mut chooser.accepting)
        {
            chooser.outcome = None;
        }
    }

    pub(super) fn store_chosen_folder(&mut self) {
        let Some(answer) = self
            .chooser
            .as_ref()
            .and_then(|chooser| chooser.outcome.as_ref())
        else {
            return;
        };
        let folder = shown_folder(self.pane()).map(Path::to_path_buf);
        let folder = folder.or_else(|| {
            let path = zestfiles_core::places::uri_to_path(answer.uris.first()?)?;
            path.parent().map(Path::to_path_buf)
        });
        if let Some(folder) = folder {
            self.session.active = 0;
            self.session.tabs = vec![SavedTab {
                location: Location::Path(folder).to_text(),
                split: None,
            }];
        }
    }

    pub fn toolbar_items(&self) -> Vec<ToolbarItem> {
        let mut items = self.config.interface.toolbar.clone();
        if self.chooser.is_none() || items.is_empty() {
            return items;
        }
        items.retain(|item| *item != ToolbarItem::SplitView);
        if !items.contains(&ToolbarItem::NewFolder) {
            let at = items
                .iter()
                .position(|item| *item == ToolbarItem::Menu)
                .unwrap_or(items.len());
            items.insert(at, ToolbarItem::NewFolder);
        }
        items
    }

    pub fn nothing_fits(&self) -> Option<&'static str> {
        let chooser = self.chooser.as_ref()?;
        let pane = self.pane();
        let shown = pane.shows_hidden(&self.config);
        pane.entries
            .iter()
            .any(|entry| shown || !entry.hidden)
            .then_some(match chooser.request.mode {
                Mode::Folder | Mode::SaveFiles => "No folders here",
                Mode::Open | Mode::Save => "No files of this type here",
            })
    }

    pub fn can_accept(&self) -> bool {
        let Some(chooser) = &self.chooser else {
            return false;
        };
        let pane = self.pane();
        let chosen = !pane.selection.is_empty();
        match chooser.request.mode {
            Mode::Open => chosen,
            Mode::Folder | Mode::SaveFiles => chosen || shown_folder(pane).is_some(),
            Mode::Save => !chooser.name.is_empty(),
        }
    }

    pub(super) fn chooser_command(&mut self, command: Command) -> bool {
        let Some(chooser) = &self.chooser else {
            return false;
        };
        let pane = self.pane();
        match command {
            Command::OpenInNewTab => self.accept_choice(),
            Command::Open if chooser.saves() && pane.selection.is_empty() => self.accept_choice(),
            Command::Cancel
                if self.menu.is_none()
                    && self.drag.is_none()
                    && pane.rename.is_none()
                    && pane.location_edit.is_none()
                    && pane.filter.is_none()
                    && pane.search.is_none() =>
            {
                self.handle(Message::CloseRequested);
            }
            command => return blocked(command),
        }
        true
    }

    pub(super) fn chooser_key(&mut self, key: &Key, modifiers: Modifiers) -> bool {
        let Some(chooser) = &self.chooser else {
            return false;
        };
        if *key != Key::Named(Named::Tab) || modifiers.control() {
            return false;
        }
        if chooser.saves() && modifiers.shift() {
            self.select_name();
        } else {
            self.effects.push(Effect::FocusBar(!modifiers.shift()));
        }
        true
    }

    pub(super) fn chooser_message(&mut self, message: ChooserMessage) {
        let Some(chooser) = &mut self.chooser else {
            return;
        };
        match message {
            ChooserMessage::Name(name) => {
                chooser.name = name;
                chooser.problem = None;
                chooser.check += 1;
            }
            ChooserMessage::Filter(filter) => {
                chooser.filter = filter;
                chooser.problem = None;
                let wanted = chooser.wanted();
                let config = self.config.clone();
                let pane = self.pane_mut();
                let id = pane.id;
                pane.wanted = Some(wanted);
                pane.hold = None;
                pane.arrange(&config);
                self.scroll_to_cursor(id);
                self.thumbs_stale = true;
            }
            ChooserMessage::Choice(index, value) => {
                if let Some(known) = chooser.values.get_mut(index) {
                    *known = value;
                }
            }
            ChooserMessage::Accept => self.accept_choice(),
            ChooserMessage::Cancel => self.handle(Message::CloseRequested),
            ChooserMessage::Abandoned => {
                chooser.outcome = None;
                self.handle(Message::CloseNow);
            }
            ChooserMessage::Checked(number, reply) => {
                if number == chooser.check {
                    self.checked(reply);
                }
            }
        }
    }

    fn checked(&mut self, reply: Reply) {
        match reply {
            Reply::Ready(paths) => self.finish_choosing(paths),
            Reply::Exists(path) => {
                self.dialogs
                    .retain(|dialog| !matches!(dialog, Dialog::Confirm(_)));
                self.dialogs.push(Dialog::Confirm(Confirm::Overwrite(path)));
            }
            Reply::Enter(folder) => {
                self.go(OpenIn::Here, Location::Path(folder));
                if let Some(chooser) = &mut self.chooser {
                    chooser.suggest();
                }
                self.select_name();
            }
            Reply::Problem(text) => self.chooser_problem(text),
        }
    }

    fn chooser_problem(&mut self, text: impl Into<String>) {
        if let Some(chooser) = &mut self.chooser {
            chooser.problem = Some(text.into());
        }
    }

    pub(super) fn finish_choosing(&mut self, paths: Vec<PathBuf>) {
        let Some(chooser) = &mut self.chooser else {
            return;
        };
        let request = &chooser.request;
        chooser.outcome = Some(Answer {
            uris: paths.iter().map(|path| path_to_uri(path)).collect(),
            choices: request
                .choices
                .iter()
                .map(|choice| choice.id.clone())
                .zip(chooser.values.iter().cloned())
                .collect(),
            filter: (!request.filters.is_empty()).then_some(chooser.filter + 1),
        });
        chooser.accepting = true;
        self.handle(Message::CloseRequested);
    }

    fn check_choice(&mut self, ask: Ask) {
        if let Some(chooser) = &mut self.chooser {
            chooser.check += 1;
            chooser.problem = None;
            self.effects.push(Effect::CheckChoice(chooser.check, ask));
        }
    }

    pub fn accept_choice(&mut self) {
        let Some(chooser) = &self.chooser else {
            return;
        };
        let pane = self.pane();
        let here = shown_folder(pane).map(Path::to_path_buf);
        let sealed = is_sealed(pane);
        let (folders, files): (Vec<&Entry>, Vec<&Entry>) = pane
            .selected()
            .into_iter()
            .partition(|entry| entry.is_dir());
        let paths = |entries: &[&Entry]| -> Vec<PathBuf> {
            entries.iter().map(|entry| entry.path.clone()).collect()
        };
        let ask = match chooser.request.mode {
            Mode::Open => match (files.as_slice(), folders.as_slice()) {
                ([], []) => Err("Select a file"),
                ([], [folder]) => {
                    let folder = folder.path.clone();
                    self.go(OpenIn::Here, Location::Path(folder));
                    return;
                }
                _ if sealed => Err(SEALED),
                (files, []) => Ok(Ask::Open(paths(files))),
                _ => Err("Folders are selected. Select only files"),
            },
            Mode::Folder if folders.is_empty() => here
                .map(|folder| Ask::Open(vec![folder]))
                .ok_or("Select a folder"),
            Mode::Folder | Mode::SaveFiles if sealed && !folders.is_empty() => Err(SEALED),
            Mode::Folder => Ok(Ask::Open(paths(&folders))),
            Mode::Save => {
                let name = chooser.typed_name();
                let whole = name.as_bytes().starts_with(b"/")
                    || name.as_bytes().starts_with(b"~/")
                    || name.as_bytes().starts_with(b"file:///");
                match here.or_else(|| whole.then(|| "/".into())) {
                    _ if name.is_empty() => Err("Type a name"),
                    Some(folder) => Ok(Ask::Save { folder, name }),
                    None => Err("Choose a folder to save in"),
                }
            }
            Mode::SaveFiles => match folders.as_slice() {
                [folder] => Some(folder.path.clone()),
                _ => here,
            }
            .map(|folder| Ask::SaveFiles {
                folder,
                names: chooser.request.files.clone(),
            })
            .ok_or("Choose a folder to save in"),
        };
        match ask {
            Ok(ask) => self.check_choice(ask),
            Err(text) => {
                if self.chooser.as_ref().is_some_and(|open| open.asks_name()) {
                    self.select_name();
                }
                self.chooser_problem(text);
            }
        }
    }

    pub(super) fn choose_entries(&mut self, entries: &[Entry], from: &Origin) {
        if !self.stays(from) {
            return;
        }
        match entries {
            [folder] if folder.is_dir() => {
                self.go(OpenIn::Here, Location::Path(folder.path.clone()));
            }
            entries => {
                let selected: Vec<PathBuf> =
                    entries.iter().map(|entry| entry.path.clone()).collect();
                if self.pane().selected_paths() != selected {
                    self.pane_mut().selection.set_many(selected);
                }
                if let [entry] = entries {
                    let name = name_in(self.pane(), &entry.path).to_os_string();
                    if let Some(chooser) = self.chooser.as_mut().filter(|open| open.saves()) {
                        chooser.take_name(&name);
                    }
                }
                self.accept_choice();
            }
        }
    }

    pub(super) fn open_clicked(&mut self, path: PathBuf) {
        let folder = self.pane().find(&path).is_some_and(Entry::is_dir);
        match &mut self.chooser {
            Some(chooser) if !folder => chooser.clicked = Some(path),
            Some(chooser) => {
                chooser.clicked = None;
                self.open_paths(&[path]);
            }
            None => self.open_paths(&[path]),
        }
    }

    pub(super) fn clicked_before(&self, path: Option<&Path>) -> bool {
        self.chooser
            .as_ref()
            .is_some_and(|chooser| path.is_some() && chooser.clicked.as_deref() == path)
    }

    pub(super) fn chooser_typed(&mut self, path: &Path) {
        let Some(chooser) = &mut self.chooser else {
            return;
        };
        match (chooser.request.mode, path.file_name()) {
            (Mode::Open, _) => self.check_choice(Ask::Open(vec![path.to_path_buf()])),
            (Mode::Save, Some(name)) => {
                chooser.take_name(name);
                self.select_name();
            }
            _ => {}
        }
    }

    pub(super) fn show_dropped(&mut self, paths: &[PathBuf]) -> bool {
        let several = match &self.chooser {
            Some(chooser) => chooser.several(),
            None => return false,
        };
        if let Some(first) = paths.first() {
            self.show_containing(first);
            if several {
                self.pane_mut().select_later(paths.to_vec());
            }
            if let Some(chooser) = &mut self.chooser
                && chooser.saves()
                && let Some(name) = first.file_name()
            {
                chooser.take_name(name);
            }
        }
        true
    }

    pub(super) fn settle_chooser(&mut self) {
        let Some(mut chooser) = self.chooser.take() else {
            return;
        };
        let pane = self.pane_mut();
        if !chooser.several()
            && pane.selection.len() > 1
            && let Some(cursor) = pane.selection.cursor().map(Path::to_path_buf)
        {
            pane.selection.set_only(&cursor);
        }
        let selected = pane.selected();
        let picked = match selected.as_slice() {
            [entry] if !entry.is_dir() => Some(entry.path.clone()),
            _ => None,
        };
        let awaited = std::mem::replace(&mut chooser.awaited, pane.select_after.clone());
        let pressed = pane.press.as_ref().map(|press| &press.path);
        let clicked = picked.is_some() && picked.as_ref() == pressed;
        let changed = picked != chooser.picked;
        let replaced = |old: &PathBuf| pane.find(old).is_none();
        let moved = pane.rename.is_some() || chooser.picked.as_ref().is_some_and(replaced);
        if let Some(path) = picked
            .as_ref()
            .filter(|path| clicked || (changed && !moved && !awaited.contains(path)))
            && chooser.saves()
        {
            chooser.take_name(name_in(pane, path));
        }
        if changed {
            chooser.picked = picked;
            chooser.problem = None;
        }
        if chooser.place.as_ref() != Some(pane.location()) {
            chooser.place = Some(pane.location().clone());
            chooser.problem = None;
        }
        let opens = chooser.opens(self.pane());
        self.menu = self.menu.take().and_then(|mut menu| {
            menu.entries = chooser.prune(menu.entries, opens);
            (!menu.entries.is_empty()).then_some(menu)
        });
        self.chooser = Some(chooser);
    }
}
