use super::bookmarks::Place;
use super::dialog::{Dialog, DialogMessage, NewKind};
use super::effect::{Effect, Emit, Env, next_id};
use super::message::{Message, OpenIn, PaneId, SidebarMessage};
use super::{App, ToastKind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;
use zestfiles_core::entry::{self, Entry};
use zestfiles_core::nav::{self, Input, Location};
use zestfiles_core::ops;

const SLOW: Duration = Duration::from_millis(400);
const LASTS: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, PartialEq)]
pub enum Errand {
    Find {
        text: String,
        folder: PathBuf,
        reason: Reason,
    },
    Read {
        paths: Vec<PathBuf>,
        purpose: Purpose,
    },
    Name {
        parent: PathBuf,
        kind: NewKind,
        sources: Vec<PathBuf>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Go(PaneId),
    Start(PaneId),
    Restore(PaneId),
    Choose,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    Open,
    Properties,
    Enter(PaneId),
    Bookmarks,
    BookmarksAt(Place),
}

#[derive(Clone, Debug)]
pub enum Answer {
    Found(Input),
    Entries(Vec<Entry>),
    Name(String),
}

#[derive(Clone, Debug)]
pub enum ErrandMessage {
    Slow(u64),
    Cancel(u64),
    Done(u64, Answer),
}

#[derive(Clone, Debug)]
pub struct Waiting {
    pub id: u64,
    pub errand: Errand,
}

impl Errand {
    fn pane(&self) -> Option<PaneId> {
        match self {
            Self::Find {
                reason: Reason::Go(id) | Reason::Start(id) | Reason::Restore(id),
                ..
            } => Some(*id),
            _ => None,
        }
    }

    fn holds(&self, pane: PaneId) -> bool {
        let opens = |id: &PaneId| *id == pane;
        matches!(self, Self::Find { reason: Reason::Start(id) | Reason::Restore(id), .. } if opens(id))
    }

    fn place(&self, home: &Path) -> String {
        match self {
            Self::Find { text, folder, .. } => match nav::guess(text, folder, home) {
                Input::Location(location) => location.to_text(),
                _ => text.clone(),
            },
            Self::Read { paths, .. } => paths
                .first()
                .map(|path| path.display().to_string())
                .unwrap_or_default(),
            Self::Name { parent, .. } => parent.display().to_string(),
        }
    }

    fn run(&self, env: &Env) -> Answer {
        match self {
            Self::Find { text, folder, .. } => {
                if let Input::Location(Location::Path(path)) = nav::guess(text, folder, &env.home) {
                    env.outside.visit(&path);
                }
                Answer::Found(nav::parse_input(text, folder, &env.home))
            }
            Self::Read { paths, .. } => Answer::Entries(
                paths
                    .iter()
                    .filter_map(|path| {
                        env.outside.visit(path);
                        entry::read(path).ok()
                    })
                    .collect(),
            ),
            Self::Name { parent, kind, .. } => {
                env.outside.visit(parent);
                Answer::Name(ops::free_name(parent, kind.suggestion()))
            }
        }
    }
}

pub(super) fn work(id: u64, errand: &Errand, env: &Env, emit: &Emit) {
    let say = |message| emit(Message::Errand(message));
    let (sender, receiver) = channel();
    thread::scope(|scope| {
        scope.spawn(move || {
            let _ = sender.send(errand.run(env));
        });
        let mut answer = receiver.recv_timeout(SLOW);
        if matches!(answer, Err(RecvTimeoutError::Timeout)) {
            say(ErrandMessage::Slow(id));
            answer = receiver.recv().map_err(RecvTimeoutError::from);
        }
        if let Ok(answer) = answer {
            say(ErrandMessage::Done(id, answer));
        }
    });
}

impl App {
    pub(super) fn ask(&mut self, errand: Errand) {
        if let Errand::Find { reason, .. } = &errand {
            self.drop_finds(*reason);
        }
        let id = next_id();
        self.errands.push(Waiting {
            id,
            errand: errand.clone(),
        });
        self.effects.push(Effect::Errand(id, errand));
    }

    pub(super) fn is_held(&self, pane: PaneId) -> bool {
        self.errands
            .iter()
            .any(|waiting| waiting.errand.holds(pane))
    }

    pub(super) fn drop_errands(&mut self, pane: PaneId) {
        self.drop_where(|errand| errand.pane() == Some(pane));
    }

    pub(super) fn stop_going(&mut self, pane: PaneId) {
        self.drop_finds(Reason::Go(pane));
    }

    pub(super) fn stop_choosing(&mut self) {
        self.drop_finds(Reason::Choose);
    }

    fn drop_finds(&mut self, stopped: Reason) {
        self.drop_where(
            |errand| matches!(errand, Errand::Find { reason, .. } if *reason == stopped),
        );
    }

    fn drop_where(&mut self, dropped: impl Fn(&Errand) -> bool) {
        let errands = std::mem::take(&mut self.errands);
        let (gone, kept): (Vec<_>, Vec<_>) = errands
            .into_iter()
            .partition(|waiting| dropped(&waiting.errand));
        self.errands = kept;
        for waiting in gone {
            self.stop_waiting(waiting.id);
        }
    }

    fn stop_waiting(&mut self, id: u64) {
        self.toasts.retain(|toast| toast.id != id);
    }

    pub(super) fn errand_message(&mut self, message: ErrandMessage) {
        let id = match &message {
            ErrandMessage::Slow(id) | ErrandMessage::Cancel(id) | ErrandMessage::Done(id, _) => *id,
        };
        let Some(at) = self.errands.iter().position(|waiting| waiting.id == id) else {
            return;
        };
        match message {
            ErrandMessage::Slow(_) => {
                let errand = &self.errands[at].errand;
                if errand.pane().is_some_and(|pane| errand.holds(pane)) {
                    return;
                }
                let text = format!("Waiting for {}", errand.place(&self.env.home));
                let cancel = Message::Errand(ErrandMessage::Cancel(id));
                self.toast_with(ToastKind::Info, text, Some(("Cancel".into(), cancel)));
                let expires = self.now + LASTS;
                if let Some(toast) = self.toasts.last_mut() {
                    toast.id = id;
                    toast.expires = expires;
                }
            }
            ErrandMessage::Cancel(_) => {
                self.errands.remove(at);
                self.stop_waiting(id);
            }
            ErrandMessage::Done(_, answer) => {
                let waiting = self.errands.remove(at);
                self.stop_waiting(id);
                self.answered(waiting.errand, answer);
            }
        }
    }

    fn answered(&mut self, errand: Errand, answer: Answer) {
        match (errand, answer) {
            (Errand::Find { reason, text, .. }, Answer::Found(found)) => match reason {
                Reason::Go(pane) => self.go_found(pane, found),
                Reason::Choose => self.chosen(&text, found),
                Reason::Start(pane) => self.started(pane, found),
                Reason::Restore(pane) => {
                    let location = match found {
                        Input::Location(location) => location,
                        Input::File(path) => self.folder_of(&path),
                        _ => Location::Path(self.env.home.clone()),
                    };
                    self.settle_at(pane, location, Vec::new());
                }
            },
            (Errand::Read { purpose, .. }, Answer::Entries(entries)) => {
                if entries.is_empty() {
                    return;
                }
                match purpose {
                    Purpose::Open => self.open_entries(entries),
                    Purpose::Properties => self.open_properties(entries),
                    Purpose::Enter(pane) => {
                        if entries[0].is_dir() && self.find_pane(pane).is_some() {
                            self.navigate(pane, Location::Path(entries[0].path.clone()));
                        }
                    }
                    Purpose::BookmarksAt(place) => {
                        let folders = entries.into_iter().filter(Entry::is_dir);
                        self.insert_bookmarks(folders.map(|folder| folder.path).collect(), &place);
                    }
                    Purpose::Bookmarks => {
                        for folder in entries.into_iter().filter(Entry::is_dir) {
                            self.handle(Message::Sidebar(SidebarMessage::AddBookmark(folder.path)));
                        }
                    }
                }
            }
            (
                Errand::Name {
                    parent,
                    kind,
                    sources,
                },
                Answer::Name(name),
            ) => self.name_new_item(parent, kind, sources, name),
            _ => {}
        }
    }

    fn folder_of(&self, path: &Path) -> Location {
        Location::Path(
            path.parent()
                .map_or_else(|| self.env.home.clone(), Path::to_path_buf),
        )
    }

    fn settle_at(&mut self, pane: PaneId, location: Location, select: Vec<PathBuf>) {
        let config = self.config.clone();
        let session = std::mem::take(&mut self.session);
        if let Some(pane) = self.find_pane_mut(pane)
            && *pane.location() != location
        {
            pane.history = nav::History::new(location);
            pane.apply_view(&session, &config);
        }
        self.session = session;
        self.load(pane);
        if let Some(pane) = self.find_pane_mut(pane) {
            pane.select_after = select;
        }
    }

    fn started(&mut self, pane: PaneId, found: Input) {
        let home = Location::Path(self.env.home.clone());
        match found {
            Input::Location(location) => self.settle_at(pane, location, Vec::new()),
            Input::File(path) => {
                let folder = self.folder_of(&path);
                self.settle_at(pane, folder, vec![path]);
            }
            Input::Remote(uri) => {
                self.settle_at(pane, home, Vec::new());
                self.connect(uri, None, OpenIn::Here);
            }
            Input::Missing(path) => {
                self.toast(
                    ToastKind::Error,
                    format!("{} does not exist", path.display()),
                );
                let at = self
                    .tabs
                    .iter()
                    .position(|tab| tab.panes.iter().any(|known| known.id == pane));
                match at {
                    Some(at) if self.tabs.len() > 1 => {
                        self.close_tab(at);
                        self.closed.pop();
                    }
                    _ => self.settle_at(pane, home, Vec::new()),
                }
            }
        }
    }

    pub(super) fn open_text(
        &mut self,
        text: &str,
        folder: &Path,
        reason: fn(PaneId) -> Reason,
        split: bool,
    ) {
        let location = match nav::guess(text, folder, &self.env.home) {
            Input::Location(location) => location,
            _ => Location::Path(self.env.home.clone()),
        };
        let unseen = location.path().is_some();
        let pane = self.new_pane(location);
        if unseen {
            self.ask(Errand::Find {
                text: text.to_string(),
                folder: folder.to_path_buf(),
                reason: reason(pane.id),
            });
        }
        if split {
            self.insert_pane(pane);
        } else {
            self.insert_tab(pane);
        }
    }

    fn chosen(&mut self, address: &str, found: Input) {
        let problem = match found {
            Input::Location(Location::Path(path)) => {
                self.dialog_message(DialogMessage::ChooseFolder(path));
                return;
            }
            Input::Location(_) => format!("{address} is not a folder"),
            Input::File(path) => format!("{} is not a folder", path.display()),
            Input::Missing(path) => format!("{} does not exist", path.display()),
            Input::Remote(uri) => format!("{uri} is not connected"),
        };
        if let Some(Dialog::Choose(open)) = self.dialogs.last_mut() {
            open.problem = Some(problem);
        }
    }
}
