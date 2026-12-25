use super::bookmarks::Place;
use super::dialog::{Dialog, DialogMessage, NewKind};
use super::effect::{Effect, Emit, Env, next_id};
use super::message::{Failure, Message, OpenIn, PaneId, SidebarMessage};
use super::pane::Pane;
use super::{App, ToastKind};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;
use zestfiles_core::common::is_writable;
use zestfiles_core::entry::{self, Entry, display_name};
use zestfiles_core::nav::{self, Input, Location};
use zestfiles_core::{Error, archive, ops};

const SLOW: Duration = Duration::from_millis(400);
const LASTS: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, PartialEq)]
pub enum Lookup {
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
    Begin {
        pane: PaneId,
        file: Option<PathBuf>,
        folders: Vec<PathBuf>,
    },
    Archives {
        files: Vec<Entry>,
        next: Next,
    },
    Siblings(Vec<Entry>),
    Nearest {
        pane: PaneId,
        place: PathBuf,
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
pub struct Origin {
    pub pane: PaneId,
    pub location: Location,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    Open { from: Origin, agreed: bool },
    Choose(Origin),
    Unpacked(PaneId),
    Properties,
    Enter(PaneId),
    Bookmarks,
    BookmarksAt(Place),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    Open { from: Origin, folders: Vec<PathBuf> },
    Unpacked(PaneId),
}

#[derive(Clone, Debug)]
pub struct Opened {
    pub entry: Entry,
    pub archive: Option<PathBuf>,
    pub locked: bool,
}

#[derive(Clone, Debug)]
pub enum Answer {
    Found(Input),
    Entries(Vec<Entry>, Option<Failure>),
    Name(String),
    Begins(Option<PathBuf>, Vec<PathBuf>),
    Archives(Vec<Opened>),
    Names(HashSet<PathBuf>),
    Nearest(Option<PathBuf>),
}

#[derive(Clone, Debug)]
pub enum LookupMessage {
    Slow(u64),
    Cancel(u64),
    Done(u64, Answer),
}

#[derive(Clone, Debug)]
pub struct Waiting {
    pub id: u64,
    pub lookup: Lookup,
}

impl Origin {
    pub fn pane(pane: &Pane) -> Self {
        Self {
            pane: pane.id,
            location: pane.location().clone(),
        }
    }
}

fn read(path: &Path) -> Result<Entry, Failure> {
    entry::read(path).map_err(|error| match error {
        Error::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound => {
            Error::Invalid(format!("{} does not exist", display_name(path))).into()
        }
        error => error.into(),
    })
}

fn begins(file: Option<&PathBuf>, folders: &[PathBuf], env: &Env) -> Answer {
    let is_there = |file: &&PathBuf| {
        env.outside.visit(file);
        file.exists()
    };
    if let Some(file) = file.filter(is_there) {
        return Answer::Begins(file.parent().map(Path::to_path_buf), vec![file.clone()]);
    }
    let folder = folders.iter().find(|folder| {
        env.outside.visit(folder);
        folder.is_dir()
    });
    Answer::Begins(folder.cloned(), Vec::new())
}

fn first_part(file: &Path) -> PathBuf {
    let first = archive::first_volume(file);
    if first.is_file() {
        first
    } else {
        file.to_path_buf()
    }
}

fn siblings(entries: &[Entry], env: &Env) -> HashSet<PathBuf> {
    let folders: HashSet<&Path> = entries
        .iter()
        .filter_map(|entry| entry.path.parent())
        .collect();
    folders
        .into_iter()
        .flat_map(|folder| {
            env.outside.visit(folder);
            std::fs::read_dir(folder).into_iter().flatten().flatten()
        })
        .map(|item| item.path())
        .collect()
}

fn nearest(place: &Path) -> Option<PathBuf> {
    if place.exists() {
        return None;
    }
    let above = place.ancestors().skip(1).find(|folder| folder.is_dir());
    above.map(Path::to_path_buf)
}

impl Lookup {
    fn pane(&self) -> Option<PaneId> {
        match self {
            Self::Find {
                reason: Reason::Go(id) | Reason::Start(id) | Reason::Restore(id),
                ..
            }
            | Self::Begin { pane: id, .. }
            | Self::Nearest { pane: id, .. } => Some(*id),
            _ => None,
        }
    }

    fn holds(&self, pane: PaneId) -> bool {
        match self {
            Self::Find {
                reason: Reason::Start(id) | Reason::Restore(id),
                ..
            }
            | Self::Begin { pane: id, .. } => *id == pane,
            _ => false,
        }
    }

    fn place(&self, home: &Path) -> String {
        match self {
            Self::Find { text, folder, .. } => match nav::guess(text, folder, home) {
                Input::Location(location) => location.to_text(),
                _ => text.clone(),
            },
            Self::Read { paths, .. } => shown(paths.first()),
            Self::Name { parent, .. } => parent.display().to_string(),
            Self::Nearest { place, .. } => place.display().to_string(),
            Self::Begin { file, folders, .. } => shown(file.as_ref().or(folders.first())),
            Self::Archives { files: entries, .. } | Self::Siblings(entries) => {
                shown(entries.first().map(|entry| &entry.path))
            }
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
            Self::Read { paths, .. } => {
                let mut problem = None;
                let entries = paths
                    .iter()
                    .filter_map(|path| {
                        env.outside.visit(path);
                        read(path)
                            .map_err(|failure| {
                                problem.get_or_insert(failure);
                            })
                            .ok()
                    })
                    .collect();
                Answer::Entries(entries, problem)
            }
            Self::Name { parent, kind, .. } => {
                env.outside.visit(parent);
                Answer::Name(ops::free_name(parent, kind.suggestion()))
            }
            Self::Begin { file, folders, .. } => begins(file.as_ref(), folders, env),
            Self::Archives { files, .. } => Answer::Archives(
                files
                    .iter()
                    .map(|file| {
                        env.outside.visit(&file.path);
                        let archive =
                            archive::opens_as_folder(&file.path).then(|| first_part(&file.path));
                        let folder = archive.as_deref().and_then(Path::parent);
                        Opened {
                            locked: folder.is_some_and(|folder| !is_writable(folder)),
                            entry: file.clone(),
                            archive,
                        }
                    })
                    .collect(),
            ),
            Self::Siblings(entries) => Answer::Names(siblings(entries, env)),
            Self::Nearest { place, .. } => {
                env.outside.visit(place);
                Answer::Nearest(nearest(place))
            }
        }
    }
}

fn shown(path: Option<&PathBuf>) -> String {
    path.map(|path| path.display().to_string())
        .unwrap_or_default()
}

pub(super) fn work(id: u64, lookup: &Lookup, env: &Env, emit: &Emit) {
    let say = |message| emit(Message::Lookup(message));
    let (sender, receiver) = channel();
    thread::scope(|scope| {
        scope.spawn(move || {
            let _ = sender.send(lookup.run(env));
        });
        let mut answer = receiver.recv_timeout(SLOW);
        if matches!(answer, Err(RecvTimeoutError::Timeout)) {
            say(LookupMessage::Slow(id));
            answer = receiver.recv().map_err(RecvTimeoutError::from);
        }
        if let Ok(answer) = answer {
            say(LookupMessage::Done(id, answer));
        }
    });
}

impl App {
    pub(super) fn look_up(&mut self, lookup: Lookup) {
        if let Lookup::Find { reason, .. } = &lookup {
            self.drop_finds(*reason);
        }
        let id = next_id();
        self.lookups.push(Waiting {
            id,
            lookup: lookup.clone(),
        });
        self.effects.push(Effect::Lookup(id, lookup));
    }

    pub(super) fn read_entries(&mut self, paths: &[PathBuf], purpose: Purpose) {
        let shown = self.pane().by_path();
        let known: Option<Vec<Entry>> = paths
            .iter()
            .map(|path| shown.get(path.as_path()).copied().cloned())
            .collect();
        match known {
            Some(entries) => self.entries_read(purpose, entries, None),
            None => self.look_up(Lookup::Read {
                paths: paths.to_vec(),
                purpose,
            }),
        }
    }

    pub(super) fn is_held(&self, pane: PaneId) -> bool {
        self.lookups
            .iter()
            .any(|waiting| waiting.lookup.holds(pane))
    }

    pub(super) fn drop_lookups(&mut self, pane: PaneId) {
        self.drop_where(|lookup| lookup.pane() == Some(pane));
    }

    pub(super) fn stop_going(&mut self, pane: PaneId) {
        self.drop_finds(Reason::Go(pane));
    }

    pub(super) fn stop_choosing(&mut self) {
        self.drop_finds(Reason::Choose);
    }

    fn drop_finds(&mut self, stopped: Reason) {
        self.drop_where(
            |lookup| matches!(lookup, Lookup::Find { reason, .. } if *reason == stopped),
        );
    }

    fn drop_where(&mut self, dropped: impl Fn(&Lookup) -> bool) {
        let lookups = std::mem::take(&mut self.lookups);
        let (gone, kept): (Vec<_>, Vec<_>) = lookups
            .into_iter()
            .partition(|waiting| dropped(&waiting.lookup));
        self.lookups = kept;
        for waiting in gone {
            self.stop_waiting(waiting.id);
        }
    }

    fn stop_waiting(&mut self, id: u64) {
        self.toasts.retain(|toast| toast.id != id);
    }

    pub(super) fn lookup_message(&mut self, message: LookupMessage) {
        let id = match &message {
            LookupMessage::Slow(id) | LookupMessage::Cancel(id) | LookupMessage::Done(id, _) => *id,
        };
        let Some(at) = self.lookups.iter().position(|waiting| waiting.id == id) else {
            return;
        };
        match message {
            LookupMessage::Slow(_) => {
                let lookup = &self.lookups[at].lookup;
                if lookup.pane().is_some_and(|pane| lookup.holds(pane)) {
                    return;
                }
                let text = format!("Waiting for {}", lookup.place(&self.env.home));
                let cancel = Message::Lookup(LookupMessage::Cancel(id));
                self.toast_with(ToastKind::Info, text, Some(("Cancel".into(), cancel)));
                let expires = self.now + LASTS;
                if let Some(toast) = self.toasts.last_mut() {
                    toast.id = id;
                    toast.expires = expires;
                }
            }
            LookupMessage::Cancel(_) => {
                self.lookups.remove(at);
                self.stop_waiting(id);
            }
            LookupMessage::Done(_, answer) => {
                let waiting = self.lookups.remove(at);
                self.stop_waiting(id);
                self.answered(waiting.lookup, answer);
            }
        }
    }

    fn answered(&mut self, lookup: Lookup, answer: Answer) {
        match (lookup, answer) {
            (Lookup::Find { reason, text, .. }, Answer::Found(found)) => match reason {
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
            (Lookup::Read { purpose, .. }, Answer::Entries(entries, problem)) => {
                self.entries_read(purpose, entries, problem);
            }
            (Lookup::Begin { pane, .. }, Answer::Begins(folder, select)) => {
                let folder = folder.unwrap_or_else(|| self.env.home.clone());
                self.settle_at(pane, Location::Path(folder), select);
            }
            (Lookup::Archives { next, .. }, Answer::Archives(files)) => {
                self.archives_found(files, next);
            }
            (Lookup::Nearest { pane, .. }, Answer::Nearest(Some(folder))) => {
                self.leave_for(pane, Location::Path(folder));
            }
            (Lookup::Siblings(entries), Answer::Names(names)) => {
                self.rename_several(entries, Some(names));
            }
            (
                Lookup::Name {
                    parent,
                    kind,
                    sources,
                },
                Answer::Name(name),
            ) => self.name_new_item(parent, kind, sources, name),
            _ => {}
        }
    }

    fn entries_read(&mut self, purpose: Purpose, entries: Vec<Entry>, problem: Option<Failure>) {
        if entries.is_empty() {
            let asked = !matches!(purpose, Purpose::Enter(_));
            if let Some(problem) = problem.filter(|_| asked) {
                self.report(Err(problem));
            }
            return;
        }
        match purpose {
            Purpose::Open { from, agreed } => {
                if let Some(entries) = self.before_opening(entries, agreed) {
                    self.open_entries(entries, from);
                }
            }
            Purpose::Choose(from) => self.choose_entries(&entries, &from),
            Purpose::Unpacked(pane) => {
                if let Some(files) = self.before_opening(entries, true) {
                    self.sort_archives(files, Next::Unpacked(pane));
                }
            }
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
            pane.select_later(select);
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
                self.connect(uri, None, OpenIn::Pane(pane));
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
            self.look_up(Lookup::Find {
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
