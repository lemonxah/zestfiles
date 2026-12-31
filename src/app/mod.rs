pub mod access;
pub mod administrator;
pub mod again;
pub mod archives;
pub mod areas;
pub mod bookmarks;
pub mod chooser;
pub mod cleaning;
pub mod closing;
pub mod columns;
pub mod commands;
pub mod compare;
pub mod defaults;
pub mod dialog;
mod dialogs;
pub mod drives;
pub mod duplicates;
pub mod effect;
pub mod errands;
pub mod files;
pub mod finder;
pub mod folder_icon;
mod folder_menu;
pub mod folders;
pub mod hidden;
pub mod hold;
pub mod ids;
pub mod inside;
pub mod jobs;
pub mod keys;
pub mod known;
pub mod layout;
pub mod leftovers;
mod loaded;
pub mod lookups;
mod media;
pub mod menu;
pub mod menus;
pub mod message;
pub mod opening;
pub mod outside;
pub mod ownership;
pub mod pane;
pub mod panels;
pub mod panes;
pub mod pointer;
pub mod questions;
pub mod quick_look;
mod recent;
pub mod relook;
mod results;
mod seeker;
mod sidebar;
pub mod signin;
pub mod space;
mod tabs;
pub mod tags;
mod targets;
pub mod toolbar;
pub mod tree;
mod turns;
pub mod versions;
pub mod views;
mod visited;
pub mod web_drop;
pub mod wheel;
pub mod windows;

use crate::ui::icons::Icons;
use crate::ui::style::Style;
use dialog::Dialog;
use effect::{Edited, Effect, Env, JobSpec, next_id};
use iced::keyboard::Modifiers;
use iced::{Point, Size};
use jobs::Job;
use lookups::{Lookup, Purpose, Reason, Waiting};
use menu::{Menu, MenuMessage};
use message::{
    DropAction, DropZone, Failure, JobMessage, Message, PaneId, PaneMessage, SidebarItem,
};
use pane::Pane;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use zestfiles_core::Control;
use zestfiles_core::apps::Apps;
use zestfiles_core::apps::browser::FileBrowser;
use zestfiles_core::apps::launcher::Shown;
use zestfiles_core::clipboard::Files;
use zestfiles_core::config::{Config, KeepAwake, OneAtATime, Section, StartIn};
use zestfiles_core::devices::{Device, Usage};
use zestfiles_core::keymap::Keymap;
use zestfiles_core::moved::MovedTab;
use zestfiles_core::nav::{self, Input, Location};
use zestfiles_core::network::{Host, Share, Support};
use zestfiles_core::places::{Bookmark, Place};
use zestfiles_core::preview::Preview;
use zestfiles_core::search::SavedSearch;
use zestfiles_core::session::{SavedTab, Session};
use zestfiles_core::theme::Theme;
use zestfiles_core::undo::Journal;

pub struct Tab {
    pub id: u64,
    pub panes: Vec<Pane>,
    pub focused: usize,
    pub ratio: f32,
    pub comparison: Option<Box<compare::Comparing>>,
}

impl Tab {
    pub fn pane(&self) -> &Pane {
        &self.panes[self.focused.min(self.panes.len() - 1)]
    }

    pub fn pane_mut(&mut self) -> &mut Pane {
        let index = self.focused.min(self.panes.len() - 1);
        &mut self.panes[index]
    }

    pub fn other(&self) -> Option<&Pane> {
        (self.panes.len() > 1).then(|| &self.panes[1 - self.focused.min(1)])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Success,
    Error,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub id: u64,
    pub kind: ToastKind,
    pub text: String,
    pub action: Option<(String, Message)>,
    pub other: Option<(String, Message)>,
    pub expires: Instant,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Thumb {
    Waiting,
    Ready(PathBuf, iced::widget::image::Handle),
    Missing,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Drag {
    pub paths: Vec<PathBuf>,
    pub copy_only: bool,
    pub own: bool,
    pub native: bool,
    pub point: Point,
    pub over: Option<DropTarget>,
    pub action: Option<DropAction>,
    pub since: Instant,
    pub edge: Option<(PaneId, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stopped {
    Own,
    Foreign,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DropTarget {
    pub zone: DropZone,
    pub folder: Option<PathBuf>,
    pub item: Option<usize>,
}

#[derive(Default)]
pub struct Sidebar {
    pub places: Vec<Place>,
    pub bookmarks: Vec<Bookmark>,
    pub bookmarks_problem: Option<String>,
    pub bookmark_saves: usize,
    pub searches: Vec<SavedSearch>,
    pub searches_problem: Option<String>,
    pub trash_empty: bool,
    pub trash_folders: Vec<PathBuf>,
    pub trash_items: Option<usize>,
    pub devices: Vec<(Device, Option<Usage>)>,
    pub drives: drives::Drives,
    pub vault: Option<bool>,
    pub templates: Vec<PathBuf>,
    pub shares: Vec<Share>,
    pub hosts: Vec<Host>,
    pub support: Vec<Support>,
    pub discovering: bool,
    pub discovered: bool,
    pub collapsed: HashSet<Section>,
    pub busy: HashSet<PathBuf>,
    pub missing: HashSet<PathBuf>,
    pub tree_open: HashSet<PathBuf>,
    pub tree: HashMap<PathBuf, Vec<(PathBuf, String)>>,
    pub followed: Option<PathBuf>,
    pub marked: Cell<bool>,
}

pub struct App {
    pub env: Arc<Env>,
    pub config: Config,
    pub theme: Theme,
    pub style: Style,
    pub icons: Icons,
    pub keymap: Keymap,
    pub session: Session,
    pub apps: Arc<Apps>,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub closed: Vec<(Location, usize)>,
    pub sidebar: Sidebar,
    pub jobs: Vec<Job>,
    pub journal: Journal,
    pub dialogs: Vec<Dialog>,
    list_closed: bool,
    key_held: bool,
    pub asked_since: Option<Instant>,
    stopped_drag: Option<Stopped>,
    pub menu: Option<Menu>,
    pub toasts: Vec<Toast>,
    pub clipboard: Option<Files>,
    pub thumbs: HashMap<PathBuf, Thumb>,
    pub file_browser: Option<FileBrowser>,
    pub launchers: HashMap<PathBuf, Shown>,
    pub drag: Option<Drag>,
    pub native_drag: bool,
    pub preview: Option<(PathBuf, Preview)>,
    pub preview_picture: Option<(PathBuf, iced::widget::image::Handle)>,
    pub preview_since: Instant,
    preview_of: Option<(PathBuf, Option<SystemTime>, u64)>,
    preview_control: Control,
    pub quick_look: Option<quick_look::QuickLook>,
    pub folder_icons: folder_icon::FolderIcons,
    dialog_control: Control,
    saving: Option<Config>,
    stored: Config,
    pub lookups: Vec<Waiting>,
    pub window: Size,
    cleaning: cleaning::Cleaning,
    pub inside: inside::Inside,
    pub focused: bool,
    pub modifiers: Modifiers,
    pub cursor: Point,
    pub now: Instant,
    used: Instant,
    surveys: u64,
    thumbs_stale: bool,
    scroll_stale: bool,
    session_stale: bool,
    pub closing: bool,
    pub leaving: closing::Closing,
    leftovers: HashSet<PathBuf>,
    renaming: usize,
    looks: u64,
    awake: KeepAwake,
    pub chooser: Option<Box<chooser::Chooser>>,
    effects: Vec<Effect>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Start {
    pub locations: Vec<String>,
    pub select: Vec<PathBuf>,
    pub properties: bool,
    pub fresh: bool,
    pub choose: Option<Box<zestfiles_core::chooser::Request>>,
    pub tab: Option<Box<MovedTab>>,
}

pub const TOOLBAR_HEIGHT: f32 = 48.0;
pub const TABS_HEIGHT: f32 = 36.0;
pub const STATUS_HEIGHT: f32 = 28.0;

pub fn tabs_height(size: f32) -> f32 {
    TABS_HEIGHT.max((size * 1.8).round())
}

pub fn status_height(size: f32) -> f32 {
    STATUS_HEIGHT.max((size * 1.4).round())
}
pub const DETAILS_HEADER: f32 = 30.0;

impl App {
    pub fn new(env: Arc<Env>, config: Config, session: Session, start: Start) -> Self {
        let (theme, warning) =
            zestfiles_core::theme::load_or_default(&config.appearance.theme, &env.themes);
        let (keymap, mut warnings) = Keymap::with_overrides(&config.keys);
        warnings.extend(warning);
        warnings.extend(keymap.unusable(&config.actions));
        let mut app = Self {
            style: Style::new(&theme, &config),
            theme,
            icons: Icons::default(),
            keymap,
            window: Size::new(session.width, session.height),
            apps: Arc::default(),
            tabs: Vec::new(),
            active: 0,
            closed: Vec::new(),
            sidebar: Sidebar::default(),
            jobs: Vec::new(),
            journal: Journal::default(),
            dialogs: Vec::new(),
            list_closed: false,
            key_held: false,
            asked_since: None,
            stopped_drag: None,
            menu: None,
            toasts: Vec::new(),
            clipboard: None,
            thumbs: HashMap::new(),
            file_browser: None,
            launchers: HashMap::new(),
            drag: None,
            native_drag: false,
            preview: None,
            preview_picture: None,
            preview_since: Instant::now(),
            preview_of: None,
            preview_control: Control::default(),
            quick_look: None,
            folder_icons: folder_icon::FolderIcons::default(),
            dialog_control: Control::default(),
            saving: None,
            stored: config.clone(),
            lookups: Vec::new(),
            focused: true,
            modifiers: Modifiers::empty(),
            cursor: Point::ORIGIN,
            now: Instant::now(),
            used: Instant::now(),
            surveys: 0,
            cleaning: Default::default(),
            inside: Default::default(),
            thumbs_stale: true,
            scroll_stale: false,
            session_stale: false,
            closing: false,
            leaving: closing::Closing::default(),
            leftovers: HashSet::new(),
            renaming: 0,
            looks: 0,
            awake: KeepAwake::No,
            chooser: None,
            effects: Vec::new(),
            env,
            config,
            session,
        };
        for warning in warnings {
            app.toast(ToastKind::Error, warning);
        }
        app.start(start);
        app
    }

    fn start(&mut self, start: Start) {
        let mut start = self.start_chooser(start);
        self.effects.extend([
            Effect::LoadIcons(self.config.appearance.icon_theme.clone()),
            Effect::LoadApps,
            Effect::LoadSearches,
            Effect::LoadPlaces,
            Effect::FolderIcon(Box::new(folder_icon::Task::Load)),
            Effect::LoadDevices,
            Effect::LoadShares,
            Effect::SweepArchives,
        ]);
        if self.env.system {
            self.sidebar.places = zestfiles_core::places::user_folders();
        }
        let restore = start.locations.is_empty()
            && start.select.is_empty()
            && !start.fresh
            && self.config.behaviour.start_in == StartIn::LastSession;
        if restore {
            let saved = self.session.tabs.clone();
            let home = self.env.home.clone();
            for tab in saved {
                self.open_text(&tab.location, &home, Reason::Restore, false);
                if let Some(split) = tab.split {
                    self.open_text(&split, &home, Reason::Restore, true);
                    if let Some(tab) = self.tabs.last_mut() {
                        tab.focused = 0;
                    }
                }
            }
            self.active = self.session.active.min(self.tabs.len().saturating_sub(1));
        }
        if let Some(tab) = start.tab.take() {
            self.take_tab(*tab);
        }
        let mut current = std::env::current_dir().unwrap_or_else(|_| self.env.home.clone());
        if self.tabs.is_empty()
            && start.locations.is_empty()
            && start.select.is_empty()
            && let Some(folder) = self.start_folder()
        {
            start.locations.push(folder);
            current.clone_from(&self.env.home);
        }
        self.show(start, &current);
        self.clean_trash();
    }

    fn show(&mut self, start: Start, current: &Path) {
        let mut remote = Vec::new();
        for text in &start.locations {
            match nav::guess(text, current, &self.env.home) {
                Input::Location(_) => self.open_text(text, current, Reason::Start, false),
                Input::File(path) => self.add_tab_showing(vec![path]),
                Input::Remote(uri) => remote.push(uri),
                Input::Missing(path) => {
                    self.toast(
                        ToastKind::Error,
                        format!("{} does not exist", path.display()),
                    );
                }
            }
        }
        let mut folders: Vec<Vec<PathBuf>> = Vec::new();
        for path in &start.select {
            match folders
                .iter_mut()
                .find(|known| known[0].parent() == path.parent())
            {
                Some(known) => known.push(path.clone()),
                None => folders.push(vec![path.clone()]),
            }
        }
        for paths in folders {
            self.add_tab_showing(paths);
        }
        let open = if self.tabs.is_empty() {
            self.add_tab(Location::Path(self.env.home.clone()));
            message::OpenIn::Here
        } else {
            message::OpenIn::NewTab
        };
        self.connect_all(remote, open);
        if start.properties {
            self.look_up(Lookup::Read {
                paths: start.select,
                purpose: Purpose::Properties,
            });
        }
    }

    pub fn title(&self) -> String {
        if let Some(chooser) = &self.chooser {
            return chooser.request.title().into();
        }
        if self.leaving.small {
            return self.small_title();
        }
        format!(
            "{} — zestfiles",
            self.pane().location().title(&self.env.home)
        )
    }

    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active.min(self.tabs.len() - 1)]
    }

    pub fn tab_mut(&mut self) -> &mut Tab {
        let index = self.active.min(self.tabs.len() - 1);
        &mut self.tabs[index]
    }

    pub fn pane(&self) -> &Pane {
        self.tab().pane()
    }

    pub fn pane_mut(&mut self) -> &mut Pane {
        self.tab_mut().pane_mut()
    }

    pub fn find_pane(&self, id: PaneId) -> Option<&Pane> {
        self.tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .find(|pane| pane.id == id)
    }

    pub fn find_pane_mut(&mut self, id: PaneId) -> Option<&mut Pane> {
        self.tabs
            .iter_mut()
            .flat_map(|tab| &mut tab.panes)
            .find(|pane| pane.id == id)
    }

    pub fn toast(&mut self, kind: ToastKind, text: impl Into<String>) {
        self.toast_with(kind, text, None);
    }

    pub fn toast_with(
        &mut self,
        kind: ToastKind,
        text: impl Into<String>,
        action: Option<(String, Message)>,
    ) {
        let text = text.into();
        self.toasts.retain(|toast| toast.text != text);
        if self.toasts.len() >= 4 {
            self.toasts.remove(0);
        }
        let seconds = match kind {
            ToastKind::Error => 9,
            _ if action.is_some() => 8,
            _ => 4,
        };
        self.toasts.push(Toast {
            id: next_id(),
            kind,
            text,
            action,
            other: None,
            expires: self.now + Duration::from_secs(seconds),
        });
    }

    pub fn report(&mut self, result: Result<(), Failure>) {
        if let Err(failure) = result {
            self.toast(ToastKind::Error, failure.text);
        }
    }

    pub fn start_job(&mut self, spec: JobSpec) -> u64 {
        let spec = self.takes_out(spec);
        let Some(spec) = spec.and_then(|spec| self.as_administrator(spec)) else {
            return self.jobs.last().map_or(0, |job| job.id);
        };
        let id = next_id();
        let (mut job, answers) = Job::new(id, spec.title(&self.env.home), spec.clone(), self.now);
        let panes = self.panes();
        job.choices = panes
            .map(|pane| (pane.id, pane.selection.choices()))
            .collect();
        self.effects.push(Effect::Job {
            id,
            spec,
            control: job.control.clone(),
            answers,
            turns: self.config.behaviour.one_at_a_time,
            trash_replaced: self.config.behaviour.trash_replaced,
        });
        self.jobs.push(job);
        id
    }

    pub fn tick_every(&self) -> Option<Duration> {
        let scrolls = self.drag.as_ref().is_some_and(|drag| drag.edge.is_some())
            || self
                .tab()
                .panes
                .iter()
                .any(|pane| pane.band.as_ref().is_some_and(|band| band.pull != 0.0));
        if scrolls {
            Some(Duration::from_millis(16))
        } else if self.drag.is_some()
            || self.jobs.iter().any(|job| job.moves(self.now))
            || self.leaving.stopping.is_some()
            || self.toasts.iter().any(|toast| !self.keeps(toast))
            || self.awaits_preview()
            || self.is_unsorted()
            || self.awaits_folders()
            || self
                .quick_look
                .as_ref()
                .is_some_and(|look| look.is_waiting())
        {
            Some(Duration::from_millis(250))
        } else {
            None
        }
    }

    fn keeps(&self, toast: &Toast) -> bool {
        toast.kind == ToastKind::Error && (self.leaving.small || self.is_finishing())
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    pub fn handle(&mut self, message: Message) {
        let dialogs = self.dialogs.len();
        self.note_use(&message);
        match message {
            Message::Nothing => {}
            Message::Command(command) => {
                self.menu = None;
                self.command(command);
            }
            Message::Here(command) => {
                self.menu = None;
                self.command_here(command);
            }
            Message::Key {
                key,
                modified,
                modifiers,
                text,
                held,
            } => {
                self.modifiers = modifiers;
                self.key_held = held;
                if self.leaving.small && self.dialogs.is_empty() {
                    self.small_key(&key, &modified, modifiers);
                } else {
                    self.key(&key, &modified, modifiers, text.as_deref());
                }
            }
            Message::Modifiers(modifiers) => {
                self.modifiers = modifiers;
                self.refresh_drop_action();
            }
            Message::Resized(size) => {
                self.window = size;
                self.menu = None;
                self.thumbs_stale = true;
            }
            Message::Focused(focused) => {
                self.focused = focused;
                if focused {
                    self.recheck_results();
                    self.effects.extend([
                        Effect::LoadPlaces,
                        Effect::LoadDevices,
                        Effect::LoadShares,
                    ]);
                    self.read_defaults();
                } else {
                    self.modifiers = Modifiers::empty();
                }
                if focused {
                    self.clean_trash();
                }
            }
            Message::Opened(_) => self.chooser_opened(),
            Message::From(_, message) => return self.handle(*message),
            Message::ListClosed => self.list_closed = true,
            Message::CloseRequested => self.close_requested(),
            Message::CloseNow => self.stop_and_close(),
            Message::KeepRunning => self.keep_running(),
            Message::ShowFiles => self.show_files(),
            Message::Tick => {
                let mut toasts = std::mem::take(&mut self.toasts);
                toasts.retain(|toast| toast.expires > self.now || self.keeps(toast));
                self.toasts = toasts;
                self.drag_waits();
                self.pull_bands();
                self.sort_known();
            }
            Message::MountImage(file) => {
                self.menu = None;
                self.mount_image(file);
            }
            Message::Go(open, location) => {
                self.menu = None;
                self.show_files();
                self.go(open, location);
            }
            Message::GoInput(pane, text) => self.go_input(pane, &text),
            Message::OpenPaths(paths) => {
                self.menu = None;
                self.open_paths(&paths);
            }
            Message::OpenWith { app, paths } => {
                self.menu = None;
                self.open_with_message(&app, paths);
            }
            Message::RunAction(action) => {
                self.menu = None;
                self.run_action(action);
            }
            Message::NewFromTemplate(template) => {
                self.menu = None;
                self.new_from_template(template);
            }
            Message::KeepOldTrash => self.keep_old_trash(),
            Message::SetViewDefault => {
                self.menu = None;
                self.set_view_default();
            }
            Message::ToggleTag(tag) => self.toggle_tag(tag),
            Message::Restore(items) => {
                self.menu = None;
                self.start_job(JobSpec::Restore(items));
            }
            Message::Erase(items) => {
                self.menu = None;
                self.start_job(JobSpec::Erase(items));
            }
            Message::ShowContaining(path) => {
                self.menu = None;
                self.show_containing(&path);
            }
            Message::CopyText(text) => {
                self.menu = None;
                self.effects.push(Effect::CopyText(text));
            }
            Message::Folder(message) => self.folder_message(message),
            Message::Pane(id, message) => self.pane_message(id, message),
            Message::Tab(message) => self.tab_message(message),
            Message::Window(message) => self.window_message(message),
            Message::QuickLook(message) => self.quick_look_message(message),
            Message::FolderIcon(message) => self.folder_icon_message(message),
            Message::WebDrop(message) => self.web_drop_message(message),
            Message::Views(message) => self.views_message(message),
            Message::Space(pane, message) => self.space_message(pane, message),
            Message::Duplicates(pane, message) => self.duplicates_message(pane, message),
            Message::Compare(tab, message) => self.compare_message(tab, message),
            Message::MapFolder(folder) => {
                self.menu = None;
                self.map_folder(folder);
            }
            Message::Sidebar(message) => self.sidebar_message(message),
            Message::Dialog(message) => self.dialog_message(message),
            Message::Menu(message) => self.menu_message(message),
            Message::Job(_, JobMessage::Cancel)
            | Message::ToastAction(_)
            | Message::ToastOther(_)
                if self.strikes_twice() => {}
            Message::Job(id, message) => self.job_message(id, message),
            Message::Drag(message) => self.drag_message(message),
            Message::CloseToast(id) => self.toasts.retain(|toast| toast.id != id),
            Message::ToastAction(id) => {
                if let Some(position) = self.toasts.iter().position(|toast| toast.id == id)
                    && let Some((_, message)) = self.toasts.remove(position).action
                {
                    self.handle(message);
                }
            }
            Message::ToastOther(id) => {
                if let Some(position) = self.toasts.iter().position(|toast| toast.id == id)
                    && let Some((_, message)) = self.toasts.remove(position).other
                {
                    self.handle(message);
                }
            }
            Message::Drives(message) => self.drive_message(message),
            Message::Secrets(message) => self.secret_message(message),
            Message::Lookup(message) => self.lookup_message(message),
            Message::GoOn(wanted) => self.go_on(*wanted),
            Message::Leftovers(message) => self.leftover_message(message),
            Message::Configure(config) => self.configure(*config, true),
            Message::Loaded(loaded) => self.loaded(loaded),
            Message::Chooser(message) => self.chooser_message(message),
        }
        if self.dialogs.len() > dialogs {
            self.menu = None;
        }
        self.check_menu();
        self.refocus(dialogs);
        self.settle();
    }

    fn refocus(&mut self, dialogs: usize) {
        if self.dialogs.len() != dialogs && !self.dialogs.is_empty() {
            self.asked_since = Some(self.now);
        }
        let focused = self
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::Focus(_) | Effect::SelectText(..)));
        if focused || self.dialogs.is_empty() || self.dialogs.len() == dialogs {
            return;
        }
        self.effects
            .push(Effect::Focus(if self.dialogs.len() > dialogs {
                ids::nothing()
            } else {
                ids::dialog()
            }));
    }

    fn settle(&mut self) {
        self.end_when_done();
        self.keep_awake();
        if self.closing {
            return;
        }
        self.leave_other_addresses();
        self.close_visits();
        self.release_holds();
        self.look_for_moved_folders();
        self.settle_chooser();
        self.refresh_preview();
        self.settle_quick_look();
        let index = self.active.min(self.tabs.len() - 1);
        for pane in &mut self.tabs[index].panes {
            if pane.settle(&self.config) {
                self.effects.push(Effect::Scroll(pane.id, pane.offset));
                self.thumbs_stale = true;
            }
        }
        if self.follow_in_tree() {
            self.effects.push(Effect::Watch(self.watched()));
        }
        if std::mem::take(&mut self.thumbs_stale) {
            self.request_inside();
            self.request_thumbnails();
            self.request_known();
        }
        if std::mem::take(&mut self.scroll_stale) {
            let offsets: Vec<Effect> = self
                .tab()
                .panes
                .iter()
                .map(|pane| Effect::Scroll(pane.id, pane.offset))
                .collect();
            self.effects.extend(offsets);
        }
        if !self.leaving.small && std::mem::take(&mut self.session_stale) {
            self.store_session();
            self.effects
                .push(Effect::SaveSession(Box::new(self.session.clone())));
        }
    }

    fn close(&mut self) {
        self.closing = true;
        if !self.leaving.small {
            self.store_session();
            self.effects
                .push(Effect::SaveSession(Box::new(self.session.clone())));
        }
        self.effects.push(Effect::Exit);
    }

    pub fn store_session(&mut self) {
        self.session.width = self.window.width;
        self.session.height = self.window.height;
        if self.chooser.is_some() {
            self.store_chosen_folder();
            return;
        }
        self.session.active = self.active;
        self.session.tabs = self
            .tabs
            .iter()
            .map(|tab| SavedTab {
                location: self.lasting(tab.panes[0].location()).to_text(),
                split: tab
                    .panes
                    .get(1)
                    .map(|pane| self.lasting(pane.location()).to_text()),
            })
            .collect();
    }

    fn menu_message(&mut self, message: MenuMessage) {
        match message {
            MenuMessage::Open(menu) => self.menu = Some(menu),
            MenuMessage::Close => self.menu = None,
            MenuMessage::Pointer(pointer) => {
                let levels = self.menu_levels();
                if let Some(message) = self
                    .menu
                    .as_mut()
                    .and_then(|menu| menu.pointer(&levels, pointer))
                {
                    self.menu_message(message);
                }
            }
            MenuMessage::Scroll(lines) => {
                let levels = self.menu_levels();
                if let Some(menu) = &mut self.menu {
                    let depth = match menu::spot(&levels, menu.pointer) {
                        menu::Spot::Row(path) => path.len() - 1,
                        menu::Spot::Above(depth)
                        | menu::Spot::Below(depth)
                        | menu::Spot::Gap(depth) => depth,
                        menu::Spot::Outside => return,
                    };
                    let steps = menu.wheel.take(lines);
                    menu.scroll(&levels, depth, -steps as isize);
                }
            }
            MenuMessage::Hover(path) => {
                if let Some(menu) = &mut self.menu {
                    menu.open = path;
                }
            }
            MenuMessage::Choose(path) => {
                let chosen = match self.menu.as_ref().and_then(|menu| menu.get(&path)) {
                    Some(menu::MenuEntry::Item {
                        message,
                        enabled: true,
                        ..
                    }) => Some(message.clone()),
                    Some(menu::MenuEntry::Submenu { .. }) => {
                        if let Some(menu) = &mut self.menu {
                            menu.open = path;
                        }
                        None
                    }
                    _ => None,
                };
                if let Some(message) = chosen {
                    self.menu = None;
                    self.handle(message);
                }
            }
        }
    }

    pub fn configure(&mut self, config: Config, save: bool) {
        if config == self.config {
            return;
        }
        let old = std::mem::replace(&mut self.config, config);
        let new = &self.config;
        if old.appearance.theme != new.appearance.theme {
            self.effects
                .push(Effect::LoadTheme(new.appearance.theme.clone()));
            self.effects.push(Effect::Watch(self.watched()));
        }
        if old.appearance.icon_theme != self.config.appearance.icon_theme {
            self.effects
                .push(Effect::LoadIcons(self.config.appearance.icon_theme.clone()));
        }
        let known = self.keymap.unusable(&old.actions);
        if old.keys != self.config.keys {
            let (keymap, warnings) = Keymap::with_overrides(&self.config.keys);
            self.keymap = keymap;
            for warning in warnings {
                self.toast(ToastKind::Error, warning);
            }
        }
        for warning in self.keymap.unusable(&self.config.actions) {
            if !known.contains(&warning) {
                self.toast(ToastKind::Error, warning);
            }
        }
        self.follow_edited_rows(&old);
        self.style = Style::new(&self.theme, &self.config);
        let view_changed = old.view != self.config.view;
        let hidden_changed = old.view.show_hidden != self.config.view.show_hidden;
        let config = self.config.clone();
        for pane in self.tabs.iter_mut().flat_map(|tab| &mut tab.panes) {
            if view_changed {
                if old.view.mode != config.view.mode
                    || old.view.sort != config.view.sort
                    || old.view.group != config.view.group
                    || pane::default_zoom(pane.mode, &old) != pane::default_zoom(pane.mode, &config)
                {
                    pane.apply_view(&self.session, &config);
                }
                pane.arrange(&config);
            }
        }
        self.known_settings_changed(&old.view);
        if old.view.mode != config.view.mode {
            let panes: Vec<PaneId> = self
                .tabs
                .iter()
                .flat_map(|tab| &tab.panes)
                .map(|pane| pane.id)
                .collect();
            for id in panes {
                self.show_branches(id);
            }
        }
        if old.behaviour.trash_days != config.behaviour.trash_days {
            self.trash_days_changed();
        }
        if hidden_changed {
            self.hidden_duplicates();
            self.renew_comparisons(true);
            let open: Vec<PathBuf> = self.sidebar.tree_open.iter().cloned().collect();
            for folder in open {
                self.effects
                    .push(Effect::Tree(folder, config.view.show_hidden));
            }
        }
        if old.interface.hidden_places != config.interface.hidden_places {
            self.sidebar.followed = None;
        }
        if !old.view.thumbnails && config.view.thumbnails {
            self.thumbs
                .retain(|_, thumb| matches!(thumb, Thumb::Ready(..)));
        }
        let remote = old.view.remote_thumbnails != config.view.remote_thumbnails;
        if remote || old.view.thumbnail_limit_mb != config.view.thumbnail_limit_mb {
            self.thumbs.clear();
        }
        if remote {
            self.preview_of = None;
        }
        if remote || !old.view.git_status && config.view.git_status {
            self.reload_listed();
        }
        if config.behaviour.one_at_a_time == OneAtATime::Never {
            self.jobs.iter_mut().for_each(Job::start_now);
        }
        self.thumbs_stale = true;
        if save {
            self.save_config();
        }
    }

    fn follow_edited_rows(&mut self, old: &Config) {
        fn follow<T: PartialEq>(index: &mut Option<usize>, old: &[T], new: &[T]) {
            let row = index.and_then(|index| old.get(index));
            if index.and_then(|index| new.get(index)) != row {
                *index = row.and_then(|row| new.iter().position(|known| known == row));
            }
        }
        for dialog in &mut self.dialogs {
            let Dialog::Preferences(preferences) = dialog else {
                continue;
            };
            if let Some((index, _)) = &mut preferences.action {
                follow(index, &old.actions, &self.config.actions);
            }
            if let Some((index, _)) = &mut preferences.server {
                follow(index, &old.servers, &self.config.servers);
            }
        }
    }

    pub(super) fn save_config(&mut self) {
        if self.chooser.is_some() {
            return;
        }
        self.saving = Some(self.config.clone());
        let before = std::mem::replace(&mut self.stored, self.config.clone());
        self.effects.push(Effect::SaveConfig(Box::new(Edited {
            before,
            config: self.config.clone(),
        })));
    }

    pub fn change_config(&mut self, change: impl FnOnce(&mut Config)) {
        let mut config = self.config.clone();
        change(&mut config);
        self.configure(config, true);
    }

    pub(super) fn watched(&self) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter_map(|pane| match pane.location() {
                Location::Path(path) => Some(path.clone()),
                Location::Archive { file, .. } => file.parent().map(Path::to_path_buf),
                _ => None,
            })
            .collect();
        for pane in self.tabs.iter().flat_map(|tab| &tab.panes) {
            paths.extend(pane.open_folders().cloned());
        }
        paths.extend(self.sidebar.tree_open.iter().cloned());
        for pane in self.tabs.iter().flat_map(|tab| &tab.panes) {
            paths.extend(pane.result_folders().into_iter().map(Path::to_path_buf));
            if *pane.location() == Location::Recent {
                paths.push(self.env.recent_file.clone());
            }
        }
        paths.extend(self.config_paths());
        if self.env.system {
            paths.extend(zestfiles_core::icons::watch_paths(self.icons.name()));
            paths.push(effect::DISKS.into());
        }
        paths.sort();
        paths.dedup();
        paths
    }

    fn theme_file(&self) -> PathBuf {
        zestfiles_core::theme::file(&self.config.appearance.theme, &self.env.themes)
    }

    fn config_paths(&self) -> Vec<PathBuf> {
        let mut paths = vec![
            self.env.config_file.clone(),
            self.theme_file(),
            self.env.bookmarks_file.clone(),
            self.env.searches_file(),
            self.env.folder_icons.file(),
        ];
        let trash = self.sidebar.trash_folders.iter();
        paths.extend(trash.map(|folder| folder.join("files")));
        paths
    }

    pub(crate) fn is_in_trash(&self, path: &Path) -> bool {
        let mut folders = self.sidebar.trash_folders.iter();
        folders.any(|folder| path.starts_with(folder) && path != folder)
    }

    pub fn is_current_place(&self, item: &SidebarItem) -> bool {
        let current = self.pane().location();
        match item {
            SidebarItem::Place(location) => location == current,
            SidebarItem::Bookmark(bookmark) => bookmark
                .path()
                .is_some_and(|path| current.path() == Some(&path)),
            SidebarItem::Device(device) => {
                device.mount.is_some() && current.path() == device.mount.as_deref()
            }
            SidebarItem::Share(share) => current.path() == Some(&share.path),
            SidebarItem::Host(_) => false,
            SidebarItem::Tag(tag) => *current == Location::Tag(tag.clone()),
            SidebarItem::Folder(folder) => current.path() == Some(folder),
            SidebarItem::Search(search) => self
                .pane()
                .search
                .as_ref()
                .is_some_and(|shown| shown.saved.as_ref() == Some(&search.name)),
        }
    }
}

pub fn pane_message(id: PaneId, message: PaneMessage) -> Message {
    Message::Pane(id, message)
}
