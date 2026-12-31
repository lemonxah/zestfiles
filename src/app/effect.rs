pub mod reads;

use crate::app::administrator;
use crate::app::archives::{self, Purpose};
use crate::app::chooser::ChooserMessage;
use crate::app::cleaning::OldTrash;
use crate::app::compare;
use crate::app::dialog::{DialogMessage, Facts, Folders, ModeChange};
use crate::app::drives::{self, DriveMessage, DriveTask};
use crate::app::duplicates;
use crate::app::errands::{self, Errand};
use crate::app::folder_icon;
use crate::app::leftovers;
use crate::app::lookups::{self, Lookup};
use crate::app::message::{
    DropAction, DropZone, Dropped, Failure, Generation, JobDone, JobId, JobMessage, Listing,
    Loaded, Message, OpenIn, PaneId, PaneMessage,
};
use crate::app::outside::{Outside, System};
use crate::app::ownership::{self, GroupChange};
use crate::app::quick_look::{self, Task};
use crate::app::relook::{self, Relook};
use crate::app::results::Recheck;
use crate::app::seeker::{self, Seek};
use crate::app::signin::{self, SecretTask};
use crate::app::space;
use crate::app::turns::{self, Turn, Turns};
use crate::app::versions;
use crate::app::windows::WindowMessage;
use crate::app::{defaults, media};
use crate::bus::{self, Awake, Buses};
use iced::Point;
use iced::widget::Id;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use zestfiles_core::actions::Action;
use zestfiles_core::administrator::Caller;
use zestfiles_core::apps::Apps;
use zestfiles_core::apps::browser::Sources;
use zestfiles_core::apps::roles::Role;
use zestfiles_core::archive::{self, Choice, Compression, Destination, Visits};
use zestfiles_core::arrivals::Arrivals;
use zestfiles_core::clipboard::{self, Contents, Files};
use zestfiles_core::config::{self, Config, KeepAwake, OneAtATime};
use zestfiles_core::devices::{self, Device};
use zestfiles_core::drives::Drives;
use zestfiles_core::folder_icons::Store;
use zestfiles_core::icons::IconTheme;
use zestfiles_core::moved::{self, MovedTab};
use zestfiles_core::nav::{self, Location};
use zestfiles_core::network::{self, Attempt, Credentials, Share};
use zestfiles_core::ops::{
    self, Answered, Conflict, Decision, Observer, OnFailure, Question, Reply, Resolution, Transfer,
};
use zestfiles_core::places::{self, Bookmark};
use zestfiles_core::rename::{self, media::Wanted};
use zestfiles_core::search::{Area, Query, SearchChange, Tools};
use zestfiles_core::session::{self, Session};
use zestfiles_core::thumbs::{self, Thumbnailer};
use zestfiles_core::trash::{Trash, TrashItem};
use zestfiles_core::undo::{self, Record};
use zestfiles_core::watch::Watcher;
use zestfiles_core::web;
use zestfiles_core::{
    Control, Entry, Error, Kind, Progress, actions, apps, chooser, entry, icons, preview, process,
    properties, queue, tags, theme, vcs, wallpaper,
};

#[derive(Clone, Debug)]
pub enum JobSpec {
    Transfer {
        action: DropAction,
        sources: Vec<PathBuf>,
        folder: PathBuf,
    },
    GoOn {
        action: DropAction,
        items: Vec<ops::Again>,
        folder: PathBuf,
    },
    FillIn {
        items: Vec<ops::Missing>,
        folder: PathBuf,
        newer: bool,
    },
    Leftovers(Vec<PathBuf>),
    Duplicate(Vec<PathBuf>),
    Trash(Vec<PathBuf>),
    Delete(Vec<PathBuf>),
    EmptyTrash,
    Restore(Vec<TrashItem>),
    Erase(Vec<TrashItem>),
    Extract {
        archive: PathBuf,
        destination: Destination,
        password: Option<String>,
        trash: bool,
    },
    Unpack {
        choice: Choice,
        password: Option<String>,
        purpose: Purpose,
    },
    Compress {
        sources: Vec<PathBuf>,
        target: PathBuf,
        compression: Compression,
    },
    Gather {
        parent: PathBuf,
        name: String,
        sources: Vec<PathBuf>,
    },
    Mode(Vec<ModeChange>),
    Group(GroupChange, Vec<ModeChange>),
    Retag {
        change: tags::Change,
        known: Vec<PathBuf>,
    },
    Download {
        address: String,
        folder: PathBuf,
        picture: Option<Arc<web::SentPicture>>,
    },
    Undo(Box<Record>),
    Redo(Box<Record>),
    Administrator(administrator::Task),
}

#[derive(Clone, Debug)]
pub enum Answer {
    Decision(Decision),
    Recovery(OnFailure),
    Reply(Answered),
    StartNow,
}

#[derive(Clone, Debug)]
pub struct Answers(pub Arc<Mutex<Receiver<Answer>>>);

impl Answers {
    fn wait(&self) -> Option<Answer> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recv()
            .ok()
    }

    fn hurried(&self) -> bool {
        let next = self
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_recv();
        matches!(next, Ok(Answer::StartNow))
    }
}

#[derive(Clone, Debug)]
pub enum Effect {
    Focus(Id),
    SelectText(Id, usize),
    FocusNext(bool),
    FocusArea(bool),
    FocusBar(bool),
    OfferFocus(Id),
    UnlessTyping(zestfiles_core::keymap::Command),
    Scroll(PaneId, f32),
    ScrollTo(Id, f32),
    ScrollBy(Id, f32),
    Locate {
        point: Point,
        zones: Vec<(Id, DropZone)>,
        dropped: Option<Dropped>,
    },
    StartDrag(Vec<PathBuf>),
    AcceptDrop(Option<DropAction>),
    Window {
        size: iced::Size,
        small: bool,
    },
    Exit,

    List {
        pane: PaneId,
        generation: Generation,
        location: Location,
        control: Control,
        watch: Vec<PathBuf>,
    },
    Branch {
        pane: PaneId,
        generation: Generation,
        folder: PathBuf,
        control: Control,
        watch: Option<Vec<PathBuf>>,
    },
    Watch(Vec<PathBuf>),
    Repository {
        pane: PaneId,
        generation: Generation,
        folder: PathBuf,
        control: Control,
    },
    Counts {
        pane: PaneId,
        generation: Generation,
        folders: Vec<PathBuf>,
        remote: bool,
        control: Control,
    },
    Tags {
        pane: PaneId,
        generation: Generation,
        paths: Vec<PathBuf>,
        remote: bool,
        control: Control,
    },
    Search {
        pane: PaneId,
        generation: Generation,
        area: Area,
        query: Box<Query>,
        control: Control,
        delay: Duration,
    },
    Recheck(Box<Recheck>),
    Relook(Box<Relook>),
    Space(Box<space::Work>),
    Duplicates(Box<duplicates::Work>),
    Compare(Box<compare::Work>),
    Versions(PathBuf, Control),
    LoadSearches,
    ChangeSearches(SearchChange),
    Complete {
        pane: PaneId,
        text: String,
        folder: PathBuf,
    },
    Read(reads::Wanted),
    Thumbnails(Vec<(Entry, thumbs::Size)>),
    Preview(Box<Entry>, Option<thumbs::Size>, Control),
    Job {
        id: JobId,
        spec: JobSpec,
        control: Control,
        answers: Answers,
        turns: OneAtATime,
        trash_replaced: bool,
    },
    RefreshTurns,
    NewFolder {
        pane: PaneId,
        parent: PathBuf,
        name: String,
    },
    NewFile {
        pane: PaneId,
        parent: PathBuf,
        name: String,
        template: Option<PathBuf>,
        contents: Option<Vec<u8>>,
    },
    PutBack(Vec<PathBuf>),
    Rename {
        pane: PaneId,
        path: PathBuf,
        name: String,
    },
    BulkRename(Vec<rename::Preview>),
    ReadMedia {
        paths: Vec<PathBuf>,
        wanted: Wanted,
        control: Control,
    },
    Open(Vec<(PathBuf, String)>, Arc<Apps>, String),
    OpenWith(Box<apps::App>, Vec<PathBuf>, String),
    SetDefault(Vec<String>, String),
    Shell {
        command: String,
        paths: Vec<PathBuf>,
        folder: PathBuf,
    },
    Terminal(PathBuf, String),
    Execute(PathBuf, Option<String>),
    RunAction {
        action: Box<Action>,
        folder: PathBuf,
        selection: Vec<Entry>,
        terminal: String,
    },
    NewWindow(Option<String>),
    MoveTab(u64, Box<MovedTab>),
    Attention(Option<String>),
    QuickLook(Box<Task>),
    FolderIcon(Box<folder_icon::Task>),
    Wallpaper {
        command: String,
        file: PathBuf,
    },
    CopyFiles(Files),
    CopyText(String),
    ReadClipboard {
        pane: PaneId,
        folder: PathBuf,
        link: bool,
    },
    ClearClipboard,
    LoadConfig,
    SaveConfig(Box<Edited>),
    LoadTheme(String),
    LoadIcons(String),
    LoadApps,
    LoadPlaces,
    LoadDevices,
    LoadShares,
    Discover,
    SaveBookmarks(Vec<Bookmark>, Vec<Bookmark>),
    SaveSession(Box<Session>),
    CheckChoice(u64, zestfiles_core::chooser::Ask),
    Errand(Errand),
    SweepArchives,
    Tree(PathBuf, bool),
    Mount(Box<Device>, OpenIn),
    Unmount(Box<Device>),
    Eject(Box<Device>),
    Unlock(Box<Device>, String, OpenIn),
    Connect {
        uri: String,
        credentials: Option<Credentials>,
        accept_host: bool,
        open: OpenIn,
        control: Control,
    },
    CountTrash,
    MountImage(PathBuf, OpenIn),
    OldTrash {
        days: u64,
        erase: bool,
    },
    MountShare(Share, OpenIn),
    LoadSupport,
    Disconnect(Share),
    ListFolders(PathBuf, bool),
    Totals(Vec<PathBuf>, Control),
    Details(Box<Entry>, Control),
    Facts(Vec<Entry>, Control),
    Checksums(PathBuf, Control),
    Tag(Vec<PathBuf>, tags::Change),
    PreferencesLists,
    Defaults {
        set: bool,
    },
    Role {
        role: Role,
        own: bool,
    },
    ImportThunar,
    KeepAwake(KeepAwake),
    Notify {
        title: String,
        text: String,
    },
    Drives(DriveTask),
    Secrets(SecretTask),
    Lookup(u64, Lookup),
}

#[derive(Clone, Debug)]
pub struct Env {
    pub home: PathBuf,
    pub config_file: PathBuf,
    pub themes: PathBuf,
    pub session_file: PathBuf,
    pub bookmarks_file: PathBuf,
    pub recent_file: PathBuf,
    pub mimeapps_file: PathBuf,
    pub thunar_file: PathBuf,
    pub programs: Sources,
    pub templates: PathBuf,
    pub trash: Trash,
    pub drives: Drives,
    pub thumbnailer: Arc<Thumbnailer>,
    pub archives: Arc<Visits>,
    pub search: Tools,
    pub arrivals: Arrivals,
    pub outside: Arc<dyn Outside>,
    pub folder_icons: Store,
    pub curl: PathBuf,
    pub system: bool,
    pub buses: Buses,
    pub clipboard: Arc<Mutex<Option<Contents>>>,
    pub administrator: Option<Caller>,
    pub staging: PathBuf,
    pub disk_queue: Option<PathBuf>,
}

impl Env {
    pub fn system() -> Self {
        let home = places::home();
        let templates = places::user_folders()
            .into_iter()
            .find(|place| place.icon == "folder-templates")
            .map_or_else(|| home.join("Templates"), |place| place.path);
        Self {
            config_file: config::file(),
            themes: theme::folder(),
            session_file: session::file(),
            bookmarks_file: places::bookmarks_file(),
            recent_file: places::recent_file(),
            mimeapps_file: apps::user_mimeapps(),
            programs: Sources::system(),
            thunar_file: places::config_dir().join("Thunar/uca.xml"),
            templates,
            trash: Trash::system(),
            drives: Drives::system(),
            thumbnailer: Arc::new(Thumbnailer::system()),
            archives: Arc::new(Visits::new(places::cache_dir().join("zestfiles/archives"))),
            search: Tools::system(),
            arrivals: Arrivals::system(),
            outside: Arc::new(System::default()),
            folder_icons: Store::new(places::data_dir().join("zestfiles")),
            curl: web::CURL.into(),
            system: true,
            buses: Buses::usual(),
            clipboard: Arc::default(),
            administrator: None,
            staging: places::cache_dir().join("zestfiles/administrator"),
            disk_queue: queue::folder(),
            home,
        }
    }
}

pub type Emit = Arc<dyn Fn(Message) + Send + Sync>;

#[derive(Clone, Debug)]
pub struct Edited {
    pub before: Config,
    pub config: Config,
}

#[derive(Default)]
struct SaveQueue {
    due: Option<Instant>,
    edited: Option<Edited>,
    running: bool,
}

impl SaveQueue {
    fn add(&mut self, edited: Edited, due: Instant) {
        self.due = Some(due);
        self.edited = Some(match self.edited.take() {
            Some(known) if known.config == edited.before => Edited {
                before: known.before,
                config: edited.config,
            },
            _ => edited,
        });
    }

    fn take(&mut self) -> Option<Edited> {
        self.due.take().and(self.edited.clone())
    }

    fn wrote(&mut self, config: &Config) {
        self.edited = self.edited.take().filter(|_| self.due.is_some());
        if let Some(edited) = &mut self.edited {
            edited.before = config.clone();
        }
    }
}

#[derive(Default)]
struct Saver {
    queue: Mutex<SaveQueue>,
    changed: Condvar,
    writing: Mutex<()>,
}

impl Saver {
    fn write(&self, file: &Path, emit: &Emit) {
        let _writing = lock(&self.writing);
        let Some(Edited { before, config }) = lock(&self.queue).take() else {
            return;
        };
        let result = config::save_changes(file, &before, &config);
        if result.is_ok() {
            lock(&self.queue).wrote(&config);
        }
        let (stored, result) = match result {
            Ok(stored) => (Some(stored).filter(|stored| *stored != config), Ok(())),
            Err(error) => (None, Err(Failure::from(error))),
        };
        emit(Message::Loaded(Loaded::ConfigSaved(
            Box::new(config),
            result,
        )));
        if let Some(stored) = stored {
            emit(Message::Loaded(Loaded::Config(Ok((
                Box::new(stored),
                Vec::new(),
            )))));
        }
    }

    fn work(&self, file: &Path, emit: &Emit) {
        loop {
            let mut queue = lock(&self.queue);
            let Some(due) = queue.due else {
                queue.running = false;
                return;
            };
            let left = due.saturating_duration_since(Instant::now());
            if left.is_zero() {
                drop(queue);
                self.write(file, emit);
            } else {
                drop(self.changed.wait_timeout(queue, left));
            }
        }
    }

    fn load(&self, file: &Path, emit: &Emit) {
        let _writing = lock(&self.writing);
        emit(Message::Loaded(Loaded::Config(
            config::load(file)
                .map(|(config, warnings)| (Box::new(config), warnings))
                .map_err(Failure::from),
        )));
    }
}

#[derive(Default)]
struct ThumbQueue {
    waiting: Mutex<(VecDeque<(Entry, thumbs::Size)>, usize)>,
}

#[derive(Default)]
struct Watches {
    wanted: Mutex<(Vec<PathBuf>, bool)>,
    watcher: Mutex<Option<Watcher>>,
    told: Mutex<Option<String>>,
}

impl Watches {
    fn want(&self, paths: Vec<PathBuf>) {
        *lock(&self.wanted) = (paths, true);
    }

    fn stir(&self) {
        lock(&self.wanted).1 = true;
    }

    fn newest(&self) -> Option<Vec<PathBuf>> {
        let mut wanted = lock(&self.wanted);
        std::mem::take(&mut wanted.1).then(|| wanted.0.clone())
    }

    fn apply(&self, outside: &dyn Outside, emit: &Emit) {
        let mut watcher = lock(&self.watcher);
        if let (Some(paths), Some(watcher)) = (self.newest(), watcher.as_mut()) {
            watcher.set(&outside.near(paths));
            if let Some(problem) = self.news(watcher.is_full()) {
                emit(problem);
            }
        }
    }

    fn news(&self, problem: Option<String>) -> Option<Message> {
        let mut told = lock(&self.told);
        let new = problem.clone().filter(|_| *told != problem);
        *told = problem;
        new.map(unfollowed)
    }
}

fn unfollowed(problem: String) -> Message {
    Message::Loaded(Loaded::Launched(Err(Failure::from(Error::Invalid(
        problem,
    )))))
}

fn show_leftovers(named: Option<(PathBuf, Vec<PathBuf>)>, env: &Env, emit: &Emit) {
    if let Some(found) = named.and_then(|named| {
        leftovers::check(named, env.outside.as_ref(), || {
            thread::sleep(leftovers::SETTLED);
        })
    }) {
        emit(Message::Leftovers(found));
    }
}

fn far_folder(effect: &Effect, outside: &dyn Outside) -> Option<PathBuf> {
    let folder = match effect {
        Effect::List { location, .. } => location.path()?,
        Effect::Branch { folder, .. } => folder,
        _ => return None,
    };
    outside.is_remote(folder).then(|| folder.to_path_buf())
}

#[derive(Default)]
struct Queue {
    waiting: Mutex<VecDeque<Effect>>,
    turn: Mutex<()>,
    bookmarks: AtomicUsize,
}

impl Queue {
    fn push(&self, save: Effect) {
        let counts = matches!(save, Effect::SaveBookmarks(..));
        let mut waiting = lock(&self.waiting);
        waiting.push_back(save);
        if counts {
            self.bookmarks.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn drain(&self, env: &Env, emit: &Emit) {
        loop {
            let next = lock(&self.waiting).pop_front();
            let Some(save) = next else {
                break;
            };
            work(save, env, emit);
        }
    }
}

pub struct Runtime {
    pub env: Arc<Env>,
    pub emit: Emit,
    pending: Arc<(Mutex<usize>, Condvar)>,
    thumbs: Arc<ThumbQueue>,
    far_thumbs: Arc<ThumbQueue>,
    reads: Arc<reads::Reads>,
    saver: Arc<Saver>,
    saves: Arc<Queue>,
    renames: Mutex<HashMap<Option<PathBuf>, Arc<Queue>>>,
    watches: Arc<Watches>,
    turns: Arc<Turns>,
    awake: Arc<Awake>,
    last: Arc<(Mutex<usize>, Condvar)>,
    devices: Arc<Newest>,
    shares: Arc<Newest>,
    pub save_delay: Duration,
}

struct Pending(Arc<(Mutex<usize>, Condvar)>);

impl Drop for Pending {
    fn drop(&mut self) {
        *self.0.0.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        self.0.1.notify_all();
    }
}

const THUMB_WORKERS: usize = 6;
const FAR_THUMB_WORKERS: usize = 3;
const SAVE_DELAY: Duration = Duration::from_millis(400);
const LAST: Duration = Duration::from_secs(3);
const WINDOW_LIMIT: Duration = Duration::from_secs(10);
pub const MOUNTS: &str = "/proc/self/mountinfo";
pub const DISKS: &str = "/dev/disk/by-uuid";

#[derive(Default)]
struct Newest {
    asked: AtomicU64,
    shown: Mutex<u64>,
}

impl Newest {
    fn ticket(&self) -> u64 {
        self.asked.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn pass(&self, ticket: u64, show: impl FnOnce()) {
        let mut shown = lock(&self.shown);
        if ticket >= *shown {
            *shown = ticket;
            show();
        }
    }
}

impl Runtime {
    pub fn new(env: Arc<Env>, emit: Emit) -> Self {
        let sender = emit.clone();
        let watcher = Watcher::new(move |paths| sender(Message::Loaded(Loaded::Changed(paths))))
            .inspect_err(|error| emit(unfollowed(error.to_string())))
            .ok();
        if env.system {
            let sender = emit.clone();
            let followed = zestfiles_core::watch::mounts(move || {
                sender(Message::Loaded(Loaded::Changed(vec![MOUNTS.into()])));
                true
            });
            if let Err(error) = followed {
                emit(Message::Loaded(Loaded::Notice(error.to_string())));
            }
        }
        let turns = Arc::new(Turns::shared(env.disk_queue.clone()));
        Self {
            save_delay: if env.system {
                SAVE_DELAY
            } else {
                Duration::ZERO
            },
            env,
            emit,
            pending: Arc::default(),
            thumbs: Arc::default(),
            far_thumbs: Arc::default(),
            reads: Arc::default(),
            saver: Arc::default(),
            saves: Arc::default(),
            renames: Mutex::default(),
            watches: Arc::new(Watches {
                wanted: Mutex::default(),
                watcher: Mutex::new(watcher),
                told: Mutex::default(),
            }),
            turns,
            awake: Arc::default(),
            last: Arc::default(),
            devices: Arc::default(),
            shares: Arc::default(),
        }
    }

    pub fn pending(&self) -> usize {
        *self
            .pending
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn background(&self, work: impl FnOnce() + Send + 'static) {
        *self
            .pending
            .0
            .lock()
            .unwrap_or_else(PoisonError::into_inner) += 1;
        let pending = Pending(self.pending.clone());
        let spawned = thread::Builder::new()
            .name("zestfiles-work".into())
            .spawn(move || {
                let _pending = pending;
                work();
            });
        if let Err(error) = spawned {
            let error = Failure::from(Error::Invalid(error.to_string()));
            (self.emit)(Message::Loaded(Loaded::Launched(Err(error))));
        }
    }

    fn in_turn(&self, queue: &Arc<Queue>, effect: Effect) {
        let env = self.env.clone();
        let emit = self.emit.clone();
        let queue = queue.clone();
        queue.push(effect);
        self.background(move || {
            let _turn = lock(&queue.turn);
            let next = lock(&queue.waiting).pop_front();
            if let Some(effect) = next {
                work(effect, &env, &emit);
            }
        });
    }

    fn finish_saves(&self) {
        let _turn = lock(&self.saves.turn);
        self.saves.drain(&self.env, &self.emit);
    }

    pub fn run(&self, effect: Effect) {
        match effect {
            Effect::Thumbnails(wanted) => self.thumbnails(wanted),
            Effect::Read(wanted) => self.read(wanted),
            Effect::Watch(paths) => {
                let watches = self.watches.clone();
                watches.want(paths);
                let env = self.env.clone();
                let emit = self.emit.clone();
                self.background(move || watches.apply(env.outside.as_ref(), &emit));
            }
            mut effect @ (Effect::List { .. } | Effect::Branch { .. }) => {
                let watches = self.watches.clone();
                match &mut effect {
                    Effect::List { watch, .. } => watches.want(std::mem::take(watch)),
                    Effect::Branch { watch, .. } => watch.take().into_iter().for_each(|paths| {
                        watches.want(paths);
                    }),
                    _ => {}
                }
                let env = self.env.clone();
                let emit = self.emit.clone();
                self.background(move || {
                    let outside = env.outside.as_ref();
                    watches.apply(outside, &emit);
                    let asleep = far_folder(&effect, outside);
                    work(effect, &env, &emit);
                    if asleep.is_some_and(|folder| !outside.is_remote(&folder)) {
                        watches.stir();
                        watches.apply(outside, &emit);
                    }
                });
            }
            save @ (Effect::SaveBookmarks(..)
            | Effect::SaveSession(_)
            | Effect::LoadSearches
            | Effect::ChangeSearches(_)) => self.in_turn(&self.saves, save),
            Effect::Rename { pane, path, name } => {
                let place = self.env.outside.server(&path);
                let queue = lock(&self.renames).entry(place).or_default().clone();
                self.in_turn(&queue, Effect::Rename { pane, path, name });
            }
            Effect::LoadPlaces => {
                let env = self.env.clone();
                let emit = self.emit.clone();
                let saves = self.saves.clone();
                self.background(move || {
                    let turn = lock(&saves.turn);
                    let count = saves.bookmarks.load(Ordering::SeqCst);
                    saves.drain(&env, &emit);
                    let bookmarks = places::read_bookmarks(&env.bookmarks_file);
                    drop(turn);
                    load_places(bookmarks.map_err(Failure::from), count, &env, &emit);
                });
            }
            Effect::Job {
                id,
                spec,
                control,
                answers,
                turns: mode,
                trash_replaced,
            } => {
                let (env, emit) = (self.env.clone(), self.emit.clone());
                let turns = self.turns.clone();
                self.background(move || {
                    let disks = turns::disks(&spec, mode, &env);
                    let turn = turns.take(
                        id,
                        disks,
                        &control,
                        || answers.hurried(),
                        |waits| emit(Message::Job(id, JobMessage::Queued(waits))),
                    );
                    let replaced = trash_replaced.then_some(&env.trash);
                    let observer = JobObserver {
                        id,
                        emit: &emit,
                        answers: &answers,
                        turn: &turn,
                        last: RefCell::default(),
                    };
                    job(spec, replaced, &control, &observer, &env);
                });
            }
            Effect::RefreshTurns => self.turns.refresh(),
            last @ (Effect::Notify { .. } | Effect::ClearClipboard) => {
                *lock(&self.last.0) += 1;
                let running = Pending(self.last.clone());
                let (env, emit) = (self.env.clone(), self.emit.clone());
                self.background(move || {
                    let _running = running;
                    work(last, &env, &emit);
                });
            }
            Effect::KeepAwake(what) => {
                let (awake, env) = (self.awake.clone(), self.env.clone());
                awake.want(what);
                self.background(move || awake.apply(&env.buses.system));
            }
            effect @ (Effect::LoadDevices | Effect::LoadShares) => {
                let newest = match effect {
                    Effect::LoadDevices => self.devices.clone(),
                    _ => self.shares.clone(),
                };
                let ticket = newest.ticket();
                let (env, emit) = (self.env.clone(), self.emit.clone());
                self.background(move || {
                    let gate: Emit = Arc::new(move |message| {
                        newest.pass(ticket, || emit(message));
                    });
                    work(effect, &env, &gate);
                });
            }
            Effect::SaveConfig(edited) => self.save_config(*edited),
            Effect::LoadConfig => {
                let (saver, env, emit) = self.saving();
                self.background(move || saver.load(&env.config_file, &emit));
            }
            effect => {
                let env = self.env.clone();
                let emit = self.emit.clone();
                self.background(move || work(effect, &env, &emit));
            }
        }
    }

    fn saving(&self) -> (Arc<Saver>, Arc<Env>, Emit) {
        (self.saver.clone(), self.env.clone(), self.emit.clone())
    }

    fn save_config(&self, edited: Edited) {
        let mut queue = lock(&self.saver.queue);
        queue.add(edited, Instant::now() + self.save_delay);
        if std::mem::replace(&mut queue.running, true) {
            return;
        }
        drop(queue);
        let (saver, env, emit) = self.saving();
        self.background(move || saver.work(&env.config_file, &emit));
    }

    pub fn finish(&self) {
        self.saver.write(&self.env.config_file, &self.emit);
        self.saver.changed.notify_all();
        self.finish_saves();
        let running = lock(&self.last.0);
        drop(
            self.last
                .1
                .wait_timeout_while(running, LAST, |running| *running > 0),
        );
        self.env.archives.close();
    }

    fn thumbnails(&self, wanted: Vec<(Entry, thumbs::Size)>) {
        let paths = wanted.iter().map(|(entry, _)| entry.path.clone()).collect();
        let near: HashSet<PathBuf> = self.env.outside.near(paths).into_iter().collect();
        let (near, far) = wanted
            .into_iter()
            .partition(|(entry, _)| near.contains(&entry.path));
        self.thumbnails_from(&self.thumbs, near, THUMB_WORKERS);
        self.thumbnails_from(&self.far_thumbs, far, FAR_THUMB_WORKERS);
    }

    fn thumbnails_from(
        &self,
        queue: &Arc<ThumbQueue>,
        wanted: Vec<(Entry, thumbs::Size)>,
        workers: usize,
    ) {
        let mut waiting = queue.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        let dropped: Vec<PathBuf> = waiting
            .0
            .drain(..)
            .map(|(entry, _)| entry.path)
            .filter(|path| !wanted.iter().any(|(entry, _)| entry.path == *path))
            .collect();
        waiting.0.extend(wanted);
        let missing = workers.min(waiting.0.len()).saturating_sub(waiting.1);
        waiting.1 += missing;
        drop(waiting);
        for path in dropped {
            (self.emit)(Message::Loaded(Loaded::Thumbnail {
                path,
                thumbnail: None,
            }));
        }
        for _ in 0..missing {
            let queue = queue.clone();
            let env = self.env.clone();
            let emit = self.emit.clone();
            self.background(move || {
                loop {
                    let next = {
                        let mut waiting =
                            queue.waiting.lock().unwrap_or_else(PoisonError::into_inner);
                        let next = waiting.0.pop_front();
                        if next.is_none() {
                            waiting.1 -= 1;
                        }
                        next
                    };
                    let Some((entry, size)) = next else {
                        return;
                    };
                    env.outside.visit(&entry.path);
                    let thumbnail = env.thumbnailer.cached(&entry, size).or_else(|| {
                        env.thumbnailer
                            .create(&entry, size, &Control::default())
                            .ok()
                    });
                    emit(Message::Loaded(Loaded::Thumbnail {
                        path: entry.path,
                        thumbnail: thumbnail.or_else(|| Some(PathBuf::new())),
                    }));
                }
            });
        }
    }
}

struct JobObserver<'a> {
    id: JobId,
    emit: &'a Emit,
    answers: &'a Answers,
    turn: &'a Turn<'a>,
    last: RefCell<Progress>,
}

impl JobObserver<'_> {
    fn wait(&self) -> Option<Answer> {
        self.turn.asking(true);
        let answer = self.answers.wait();
        self.turn.asking(false);
        answer
    }
}

impl Observer for JobObserver<'_> {
    fn progress(&self, progress: &Progress) {
        *self.last.borrow_mut() = progress.clone();
        (self.emit)(Message::Job(
            self.id,
            JobMessage::Progress(progress.clone()),
        ));
    }

    fn conflict(&self, conflict: &Conflict) -> Decision {
        (self.emit)(Message::Job(
            self.id,
            JobMessage::Conflict(Box::new(conflict.clone())),
        ));
        loop {
            match self.wait() {
                Some(Answer::Decision(decision)) => return decision,
                Some(Answer::Recovery(OnFailure::Cancel)) | None => {
                    return Decision {
                        resolution: Resolution::Cancel,
                        for_all: true,
                    };
                }
                Some(_) => {}
            }
        }
    }

    fn failure(&self, path: &Path, error: &Error) -> OnFailure {
        (self.emit)(Message::Job(
            self.id,
            JobMessage::Failed {
                path: path.to_path_buf(),
                text: error.to_string(),
            },
        ));
        loop {
            match self.wait() {
                Some(Answer::Recovery(choice)) => return choice,
                Some(Answer::Decision(Decision {
                    resolution: Resolution::Cancel,
                    ..
                }))
                | None => return OnFailure::Cancel,
                Some(_) => {}
            }
        }
    }

    fn question(&self, question: &Question) -> Answered {
        (self.emit)(Message::Job(
            self.id,
            JobMessage::Question(Box::new(question.clone())),
        ));
        let cancelled = Answered {
            reply: Reply::Cancel,
            for_all: true,
        };
        loop {
            match self.wait() {
                Some(Answer::Reply(answered)) => return answered,
                Some(Answer::Recovery(OnFailure::Cancel)) | None => return cancelled,
                Some(_) => {}
            }
        }
    }
}

pub(super) fn empty_done() -> JobDone {
    JobDone {
        targets: Vec::new(),
        changes: Vec::new(),
        skipped: 0,
        failed: Vec::new(),
        cancelled: false,
        error: None,
        reverted: None,
        remaining: None,
        touched: Vec::new(),
        unwritten: false,
        again: Vec::new(),
        denied: false,
        note: None,
    }
}

fn is_denied(error: &Error) -> bool {
    matches!(error, Error::Io { source, .. } if source.kind() == ErrorKind::PermissionDenied)
}

fn finish(result: Result<ops::Outcome, Error>) -> JobDone {
    match result {
        Ok(outcome) => JobDone {
            denied: outcome.failed.iter().any(|(_, error)| is_denied(error)),
            targets: outcome.targets,
            changes: outcome.changes,
            skipped: outcome.skipped.len(),
            failed: outcome
                .failed
                .into_iter()
                .map(|(path, error)| (path, error.to_string()))
                .collect(),
            cancelled: outcome.cancelled,
            unwritten: outcome.unwritten,
            again: outcome.again,
            ..empty_done()
        },
        Err(error) => failed(error),
    }
}

pub(super) fn failed(error: Error) -> JobDone {
    let denied = is_denied(&error);
    let failure = Failure::from(error);
    JobDone {
        denied,
        cancelled: failure.kind == crate::app::message::FailureKind::Cancelled,
        error: Some(failure),
        ..empty_done()
    }
}

fn connect(
    uri: String,
    credentials: Option<&Credentials>,
    accept_host: bool,
    open: OpenIn,
    control: &Control,
    outside: &dyn Outside,
) -> Option<Loaded> {
    let result = if network::needs_share(&uri) {
        let shares = outside.shares(&uri, credentials, control)?;
        shares.map(|shares| Loaded::ServerShares {
            uri: uri.clone(),
            open,
            shares,
        })
    } else {
        let attempt = outside.attempt(&uri, credentials, accept_host, control)?;
        attempt.map(|attempt| match attempt {
            Attempt::Mounted(path) => Loaded::Connected {
                uri: uri.clone(),
                open,
                path,
            },
            Attempt::UnknownHost(question) => Loaded::UnknownHost {
                uri: uri.clone(),
                open,
                question,
            },
        })
    };
    Some(result.unwrap_or_else(|error| Loaded::ConnectFailed {
        uri,
        open,
        failure: error.into(),
    }))
}

fn revert(result: Result<undo::Reverted, Error>) -> JobDone {
    match result {
        Ok(reverted) => JobDone {
            failed: reverted
                .failed
                .into_iter()
                .map(|text| (PathBuf::new(), text))
                .collect(),
            remaining: (!reverted.remaining.is_empty()).then(|| {
                Box::new(Record {
                    label: reverted.record.label.clone(),
                    changes: reverted.remaining,
                })
            }),
            reverted: Some(Box::new(reverted.record)),
            touched: reverted.touched,
            ..empty_done()
        },
        Err(error) => failed(error),
    }
}

pub(super) fn kind(action: DropAction) -> Transfer {
    match action {
        DropAction::Copy => Transfer::Copy,
        DropAction::Move => Transfer::Move,
        DropAction::Link => Transfer::Link,
    }
}

fn trash_extracted(
    archive: &Path,
    done: &mut JobDone,
    control: &Control,
    observer: &JobObserver<'_>,
    env: &Env,
) {
    let kept = format!(
        "“{}” was not moved to the trash",
        entry::display_name(archive)
    );
    if done.changes.is_empty() || !done.failed.is_empty() || done.unwritten {
        done.note = Some(kept);
        return;
    }
    let trashed = archive::volumes(archive).and_then(|volumes| {
        done.touched.extend(volumes.iter().cloned());
        ops::trash_with(&env.trash, &volumes, control, observer)
    });
    match trashed {
        Ok(outcome) => {
            done.changes.extend(outcome.changes);
            done.note = outcome.cancelled.then_some(kept);
            done.failed.extend(
                outcome
                    .failed
                    .into_iter()
                    .map(|(path, error)| (path, error.to_string())),
            );
        }
        Err(error) => done.failed.push((archive.to_path_buf(), error.to_string())),
    }
}

fn job(
    spec: JobSpec,
    replaced: Option<&Trash>,
    control: &Control,
    observer: &JobObserver<'_>,
    env: &Env,
) {
    let progress = |progress: &Progress| observer.progress(progress);
    let packed = turns::packed(&spec).map(Path::to_path_buf);
    let unwanted = match &spec {
        JobSpec::Extract {
            archive,
            trash: true,
            ..
        } => Some(archive.clone()),
        _ => None,
    };
    let mut done = match spec {
        JobSpec::Transfer {
            action,
            sources,
            folder,
        } => finish(ops::transfer_on(
            &env.drives,
            replaced,
            kind(action),
            &sources,
            &folder,
            control,
            observer,
        )),
        JobSpec::FillIn {
            items,
            folder,
            newer,
        } => finish(ops::fill_in(
            &env.drives,
            replaced,
            &items,
            &folder,
            newer,
            control,
            observer,
        )),
        JobSpec::GoOn {
            action,
            items,
            folder,
        } => finish(ops::go_on(
            &env.drives,
            replaced,
            kind(action),
            &items,
            &folder,
            control,
            observer,
        )),
        JobSpec::Leftovers(paths) => finish(ops::clear_leftovers(&paths, control, observer)),
        JobSpec::Duplicate(sources) => {
            finish(ops::duplicate_on(&env.drives, &sources, control, observer))
        }
        JobSpec::Trash(paths) => finish(ops::trash_with(&env.trash, &paths, control, observer)),
        JobSpec::Delete(paths) => finish(ops::delete(&paths, control, observer)),
        JobSpec::EmptyTrash => {
            let mut gone = Vec::new();
            let done = match env.trash.empty_into(control, &mut gone) {
                Ok(_) => empty_done(),
                Err(error) => failed(error),
            };
            JobDone {
                touched: gone,
                ..done
            }
        }
        JobSpec::Restore(items) => finish(ops::restore_with(&env.trash, &items, control, observer)),
        JobSpec::Erase(items) => {
            let mut done = empty_done();
            for item in items {
                match env.trash.erase(&item, control) {
                    Ok(()) => done.touched.push(item.original),
                    Err(Error::Cancelled) => {
                        done.cancelled = true;
                        break;
                    }
                    Err(error) => done.failed.push((item.original, error.to_string())),
                }
            }
            done
        }
        JobSpec::Extract {
            archive,
            destination,
            password,
            ..
        } => match archive::extract_on(
            &archive::Task {
                drives: &env.drives,
                replaced,
                control,
                observer,
            },
            &archive,
            &destination,
            password.as_deref(),
            env.archives.current(&archive).as_deref(),
        ) {
            Ok(extracted) => JobDone {
                changes: extracted
                    .created
                    .iter()
                    .cloned()
                    .map(undo::Change::Created)
                    .collect(),
                targets: extracted.created,
                failed: extracted
                    .skipped
                    .into_iter()
                    .map(|skipped| (skipped.path.into(), skipped.reason))
                    .collect(),
                ..empty_done()
            },
            Err(error) => failed(error),
        },
        JobSpec::Unpack {
            choice,
            password,
            purpose,
        } => archives::unpack(
            &choice,
            password.as_deref(),
            &purpose,
            control,
            observer,
            replaced,
            env,
        ),
        JobSpec::Compress {
            sources,
            target,
            compression,
        } => match archive::create_on(
            &archive::Task {
                drives: &env.drives,
                replaced: None,
                control,
                observer,
            },
            &sources,
            &target,
            &compression,
        ) {
            Ok(path) => JobDone {
                targets: vec![path.clone()],
                changes: vec![undo::Change::Created(path)],
                ..empty_done()
            },
            Err(error) => failed(error),
        },
        JobSpec::Gather {
            parent,
            name,
            sources,
        } => finish(ops::folder_from_selection(
            &parent, &name, &sources, control, observer,
        )),
        JobSpec::Administrator(task) => administrator::work(task, control, observer, env),
        JobSpec::Mode(modes) => ownership::work(None, modes, control),
        JobSpec::Group(group, modes) => ownership::work(Some(group), modes, control),
        JobSpec::Retag { change, known } => {
            match tags::change_everywhere(&env.home, &known, &change, control, &progress) {
                Ok(changed) => JobDone {
                    changes: changed.changes,
                    failed: changed
                        .failed
                        .into_iter()
                        .map(|(path, error)| (path, error.to_string()))
                        .collect(),
                    cancelled: changed.cancelled,
                    ..empty_done()
                },
                Err(error) => failed(error),
            }
        }
        JobSpec::Download {
            address,
            folder,
            picture,
        } => {
            let task = web::Task {
                drives: &env.drives,
                control,
                observer,
            };
            let curl = process::find_program(&env.curl)
                .ok_or_else(|| Error::MissingProgram(web::CURL.into()));
            let saved = match picture {
                Some(picture) => web::save_picture(&task, curl, &address, &folder, &picture),
                None => curl.and_then(|curl| web::save(&task, &curl, &address, &folder)),
            };
            match saved {
                Ok(saved) => JobDone {
                    targets: vec![saved.path],
                    changes: vec![saved.change],
                    note: saved.note,
                    ..empty_done()
                },
                Err(error) => failed(error),
            }
        }
        JobSpec::Undo(record) => revert(undo::undo_on(&env.trash, *record, control, observer)),
        JobSpec::Redo(record) => revert(undo::redo_with(&env.trash, *record, control)),
    };
    if let Some(folder) = packed.filter(|_| !done.changes.is_empty()) {
        let shown = observer.last.borrow().clone();
        match ops::write_out(&env.drives, &folder, shown, control, observer) {
            Ok(finished) => done.unwritten = !finished,
            Err(error) => done.failed.push((folder, error.to_string())),
        }
    }
    if let Some(archive) = unwanted.filter(|_| done.error.is_none() && !done.cancelled) {
        trash_extracted(&archive, &mut done, control, observer, env);
    }
    (observer.emit)(Message::Job(observer.id, JobMessage::Done(Box::new(done))));
}

pub(super) fn panel_picture(
    entry: &Entry,
    size: thumbs::Size,
    control: &Control,
    thumbnailer: &Thumbnailer,
) -> Option<iced::widget::image::Handle> {
    if thumbs::font::is_font(&entry.mime) {
        let side = size.pixels();
        let large = thumbnailer.large(entry, (side, side), control).ok()?;
        return Some(iced::widget::image::Handle::from_rgba(
            large.width,
            large.height,
            large.pixels,
        ));
    }
    let file = thumbnailer.create(entry, size, control).ok()?;
    std::fs::read(file)
        .ok()
        .map(iced::widget::image::Handle::from_bytes)
}

fn granted(
    pane: PaneId,
    generation: Generation,
    folder: &Path,
    entries: &[Entry],
    env: &Env,
) -> Option<Message> {
    if env.outside.is_remote(folder) {
        return None;
    }
    let paths = super::access::granted(entries, |path| zestfiles_core::common::is_writable(path));
    (!paths.is_empty()).then(|| {
        let folder = folder.to_path_buf();
        Message::Pane(
            pane,
            PaneMessage::Granted {
                generation,
                folder,
                paths,
            },
        )
    })
}

fn list(location: &Location, control: &Control, env: &Env) -> Result<Listing, Error> {
    let plain = |entries| Listing {
        entries,
        trashed: Vec::new(),
        usage: None,
        writable: false,
        snapshots: false,
    };
    match location {
        Location::Path(path) => {
            env.outside.visit(path);
            let entries = entry::list(path, control)?;
            Ok(Listing {
                entries,
                trashed: Vec::new(),
                usage: network::usage(path),
                writable: zestfiles_core::common::is_writable(path),
                snapshots: zestfiles_core::versions::are_possible(path),
            })
        }
        Location::Trash => {
            let mut listing = plain(Vec::new());
            for mut trashed in env.trash.list()? {
                trashed.entry.name = entry::display_name(&trashed.item.original);
                trashed.entry.hidden = false;
                listing.entries.push(trashed.entry);
                listing.trashed.push(trashed.item);
            }
            Ok(listing)
        }
        Location::Recent => Ok(plain(places::read_recent(&env.recent_file, 200)?)),
        Location::Tag(tag) => Ok(plain(tags::find(
            &env.home,
            &env.trash.folders(),
            tag,
            control,
        )?)),
        Location::Network | Location::Largest(_) | Location::Duplicates(_) => Ok(plain(Vec::new())),
        Location::Search { root, .. } => {
            env.outside.visit(root);
            Ok(plain(entry::list(root, control)?))
        }
        Location::Archive { file, inside } => {
            env.outside.visit(file);
            let catalog = env.archives.catalog(file, control)?;
            Ok(plain(catalog.entries(&env.archives.shown(file), inside)?))
        }
    }
}

fn subfolders(folder: &Path, hidden: bool) -> Result<Vec<(PathBuf, String)>, Error> {
    let mut folders: Vec<(PathBuf, String)> = entry::list(folder, &Control::default())?
        .into_iter()
        .filter(|entry| entry.is_dir() && (hidden || !entry.hidden))
        .map(|entry| (entry.path, entry.name))
        .collect();
    folders.sort_by(|a, b| zestfiles_core::view::natural_cmp(&a.1, &b.1, false));
    Ok(folders)
}

fn load_places(bookmarks: Result<Vec<Bookmark>, Failure>, saves: usize, env: &Env, emit: &Emit) {
    let loaded = |message| emit(Message::Loaded(message));
    let folders: Vec<PathBuf> = bookmarks
        .iter()
        .flatten()
        .filter_map(Bookmark::path)
        .collect();
    loaded(Loaded::TrashFolders(env.trash.folders()));
    loaded(Loaded::Places {
        bookmarks,
        saves,
        trash_empty: env.trash.is_empty(),
    });
    loaded(Loaded::MissingPlaces(
        folders
            .into_iter()
            .filter(|folder| !env.outside.is_remote(folder) && !folder.is_dir())
            .collect(),
    ));
    if env.outside.is_remote(&env.templates) {
        env.outside.visit(&env.templates);
        loaded(Loaded::Templates(places::templates(&env.templates)));
    }
}

fn work(effect: Effect, env: &Env, emit: &Emit) {
    let loaded = |message| emit(Message::Loaded(message));
    let launched = |result: Result<(), Error>| {
        emit(Message::Loaded(Loaded::Launched(
            result.map_err(Failure::from),
        )))
    };
    let saved = |result: Result<(), Error>| {
        emit(Message::Loaded(Loaded::Saved(
            result.map_err(Failure::from),
        )))
    };
    match effect {
        Effect::Focus(_)
        | Effect::FocusNext(_)
        | Effect::FocusArea(_)
        | Effect::FocusBar(_)
        | Effect::OfferFocus(_)
        | Effect::UnlessTyping(_)
        | Effect::SelectText(..)
        | Effect::Scroll(..)
        | Effect::ScrollTo(..)
        | Effect::Locate { .. }
        | Effect::StartDrag(_)
        | Effect::AcceptDrop(_)
        | Effect::Window { .. }
        | Effect::Exit
        | Effect::Job { .. }
        | Effect::RefreshTurns
        | Effect::KeepAwake(_)
        | Effect::Attention(_)
        | Effect::ScrollBy(..)
        | Effect::Watch(_)
        | Effect::Thumbnails(_)
        | Effect::Read(_)
        | Effect::LoadConfig
        | Effect::LoadPlaces
        | Effect::SaveConfig(_) => {}
        Effect::List {
            pane,
            generation,
            location,
            control,
            watch: _,
        } => {
            let result = list(&location, &control, env);
            let (named, granted) = match (&location, &result) {
                (Location::Path(folder), Ok(listing)) => (
                    leftovers::named(folder, &listing.entries),
                    granted(pane, generation, folder, &listing.entries, env),
                ),
                _ => (None, None),
            };
            if !control.is_cancelled() {
                granted.into_iter().for_each(|message| emit(message));
                emit(Message::Pane(
                    pane,
                    PaneMessage::Listed(generation, result.map(Box::new).map_err(Failure::from)),
                ));
                show_leftovers(named, env, emit);
            }
        }
        Effect::Branch {
            pane,
            generation,
            folder,
            control,
            watch: _,
        } => {
            env.outside.visit(&folder);
            let result = entry::list(&folder, &control);
            let gone = std::fs::metadata(&folder).map_or_else(
                |error| error.kind() == std::io::ErrorKind::NotFound,
                |found| !found.is_dir(),
            );
            let result = match result {
                _ if gone => Err(None),
                result => result.map_err(|error| Some(Failure::from(error))),
            };
            let named = result
                .as_ref()
                .ok()
                .and_then(|entries| leftovers::named(&folder, entries));
            let granted = result
                .as_ref()
                .ok()
                .and_then(|entries| granted(pane, generation, &folder, entries, env));
            if !control.is_cancelled() {
                granted.into_iter().for_each(|message| emit(message));
                emit(Message::Pane(
                    pane,
                    PaneMessage::Branched {
                        generation,
                        folder,
                        result,
                    },
                ));
                show_leftovers(named, env, emit);
            }
        }
        Effect::Repository {
            pane,
            generation,
            folder,
            control,
        } => {
            let repository = if env.outside.is_remote(&folder) {
                None
            } else {
                vcs::read(&folder, &control)
            };
            emit(Message::Pane(
                pane,
                PaneMessage::Repository(generation, repository.map(Box::new)),
            ));
        }
        Effect::Counts {
            pane,
            generation,
            folders,
            remote,
            control,
        } => {
            let folders = if remote {
                folders
            } else {
                env.outside.near(folders)
            };
            for batch in folders.chunks(64) {
                let mut counts = Vec::with_capacity(batch.len());
                for folder in batch {
                    if control.is_cancelled() {
                        return;
                    }
                    let items = archives::items(folder, env).or_else(|| {
                        env.outside.visit(folder);
                        Some(std::fs::read_dir(folder).ok()?.count())
                    });
                    counts.extend(items.map(|items| (folder.clone(), items)));
                }
                emit(Message::Pane(pane, PaneMessage::Counts(generation, counts)));
            }
        }
        Effect::Tags {
            pane,
            generation,
            paths,
            remote,
            control,
        } => {
            let mut found = Vec::new();
            let paths = if remote {
                paths
            } else {
                env.outside.near(paths)
            };
            for path in paths {
                if control.is_cancelled() {
                    return;
                }
                env.outside.visit(&path);
                let tags = tags::read(&path);
                found.push((path, tags));
            }
            emit(Message::Pane(pane, PaneMessage::Tags(generation, found)));
        }
        Effect::Search {
            pane,
            generation,
            area,
            query,
            control,
            delay,
        } => {
            thread::sleep(delay);
            if control.is_cancelled() {
                return;
            }
            seeker::seek(
                Seek {
                    pane,
                    generation,
                    area,
                    query,
                    control,
                },
                env,
                emit,
            );
        }
        Effect::Recheck(recheck) => seeker::recheck(&recheck, env, emit),
        Effect::Relook(wanted) => relook::run(*wanted, emit),
        Effect::Space(work) => space::run(*work, env, emit),
        Effect::Duplicates(work) => duplicates::run(*work, env, emit),
        Effect::Compare(work) => compare::run(*work, env, emit),
        Effect::Versions(path, control) => versions::run(path, &control, emit),
        Effect::LoadSearches => seeker::load_searches(env, emit),
        Effect::ChangeSearches(change) => seeker::change_searches(&change, env, emit),
        Effect::Complete { pane, text, folder } => {
            if let nav::Input::Location(Location::Path(path)) =
                nav::guess(&text, &folder, &env.home)
            {
                env.outside.visit(&path);
            }
            let completions = nav::complete(&text, &folder, &env.home);
            emit(Message::Pane(
                pane,
                PaneMessage::Completions(text, completions),
            ));
        }
        Effect::Preview(entry, picture, control) => {
            env.outside.visit(&entry.path);
            if archives::show_preview(&entry, picture, &control, env, &loaded) {
                return;
            }
            let preview = preview::load(&entry, &control).unwrap_or_else(|error| {
                let text = error.to_string();
                let place = format!("{}: ", entry.path.display());
                preview::Preview {
                    content: preview::Content::None,
                    details: vec![(
                        "Problem".into(),
                        text.strip_prefix(&place).unwrap_or(&text).to_string(),
                    )],
                }
            });
            if control.is_cancelled() {
                return;
            }
            loaded(Loaded::Preview(entry.path.clone(), Box::new(preview)));
            let picture =
                picture.and_then(|size| panel_picture(&entry, size, &control, &env.thumbnailer));
            if let Some(picture) = picture
                && !control.is_cancelled()
            {
                loaded(Loaded::PreviewPicture(entry.path, picture));
            }
        }
        Effect::NewFolder { pane, parent, name } => {
            env.outside.visit(&parent);
            loaded(Loaded::Created {
                pane,
                asked: true,
                result: ops::create_folder(&parent, &name).map_err(Failure::from),
            });
        }
        Effect::NewFile {
            pane,
            parent,
            name,
            template,
            contents,
        } => loaded(Loaded::Created {
            pane,
            asked: contents.is_none() && template.is_none(),
            result: match contents {
                Some(contents) => {
                    env.outside.visit(&parent);
                    let name = ops::allowed_name(&env.drives, &parent, &name);
                    ops::write_new_file(&parent, &name, &contents)
                }
                None => {
                    let name = match &template {
                        Some(_) => ops::free_name(&parent, &name),
                        None => name,
                    };
                    ops::create_file(&parent, &name, template.as_deref())
                }
            }
            .map_err(Failure::from),
        }),
        Effect::PutBack(paths) => emit(Message::Leftovers(leftovers::put_back(&paths))),
        Effect::Rename { pane, path, name } => {
            env.outside.visit(&path);
            let result = ops::rename(&path, &name).map_err(Failure::from);
            loaded(Loaded::Renamed(pane, path, result));
        }
        Effect::BulkRename(previews) => loaded(Loaded::BulkRenamed(
            rename::apply(&previews).map_err(Failure::from),
        )),
        Effect::ReadMedia {
            paths,
            wanted,
            control,
        } => media::work(&paths, wanted, &control, env, emit),
        Effect::Open(files, installed, terminal) => {
            if env.system {
                match open(&files, &installed, &terminal, env) {
                    Ok(unknown) if !unknown.is_empty() => {
                        loaded(Loaded::NoApplication(unknown));
                    }
                    result => launched(result.map(|_| ())),
                }
            }
        }
        Effect::OpenWith(app, paths, terminal) => {
            if env.system {
                launched(apps::launch(
                    &app,
                    &paths,
                    &apps::detect_terminal(&terminal),
                ));
            }
        }
        Effect::SetDefault(mimes, id) => {
            let result = mimes
                .iter()
                .try_for_each(|mime| apps::set_default(&env.mimeapps_file, mime, &id));
            saved(result);
            if env.system {
                loaded(Loaded::Apps(Arc::new(Apps::system())));
            }
        }
        Effect::Shell {
            command,
            paths,
            folder,
        } => {
            if env.system {
                launched(process::spawn_detached(
                    Process::new("sh")
                        .arg("-c")
                        .arg(format!("{command} \"$@\""))
                        .arg("sh")
                        .args(&paths)
                        .current_dir(folder),
                ));
            }
        }
        Effect::Terminal(folder, terminal) => {
            if env.system {
                launched(apps::open_terminal(&folder, &terminal));
            }
        }
        Effect::Execute(path, terminal) => {
            if env.system {
                launched(match terminal {
                    None => apps::run_executable(&path),
                    Some(terminal) => {
                        let terminal = apps::detect_terminal(&terminal);
                        match terminal.split_first() {
                            Some((program, args)) => process::spawn_detached(
                                Process::new(program)
                                    .args(args)
                                    .arg(&path)
                                    .current_dir(path.parent().unwrap_or(Path::new("/"))),
                            ),
                            None => Err(Error::Invalid("No terminal was found".into())),
                        }
                    }
                });
            }
        }
        Effect::RunAction {
            action,
            folder,
            selection,
            terminal,
        } => {
            if env.system {
                let selection: Vec<&Entry> = selection.iter().collect();
                launched(action.run(&folder, &selection, &apps::detect_terminal(&terminal)));
            }
        }
        Effect::NewWindow(location) => {
            if env.system {
                launched(process::own_program().and_then(|program| {
                    process::spawn_detached(
                        Process::new(program).arg("--new-window").args(location),
                    )
                }));
            }
        }
        Effect::MoveTab(id, tab) => {
            let result = if env.system {
                process::own_program().and_then(|program| moved::send(&program, &tab, WINDOW_LIMIT))
            } else {
                Ok(())
            };
            emit(Message::Window(WindowMessage::TabMoved(
                id,
                result.map_err(Failure::from),
            )));
        }
        Effect::QuickLook(task) => quick_look::work(*task, env, &**emit),
        Effect::FolderIcon(task) => folder_icon::work(*task, env, &**emit),
        Effect::Wallpaper { command, file } => {
            if env.system || !command.is_empty() {
                launched(wallpaper::set(&command, &file));
            }
        }
        Effect::CopyFiles(files) => {
            if env.system {
                saved(clipboard::write(&files));
            } else {
                *lock(&env.clipboard) = Some(Contents::Files(files));
            }
        }
        Effect::CopyText(text) => {
            if env.system {
                saved(clipboard::write_text(&text));
            } else {
                *lock(&env.clipboard) = Some(Contents::Text(text));
            }
        }
        Effect::ReadClipboard { pane, folder, link } => {
            let contents = if env.system {
                clipboard::read().map_err(Failure::from)
            } else {
                Ok(lock(&env.clipboard).clone())
            };
            loaded(Loaded::Clipboard {
                pane,
                folder: folder.into(),
                link,
                contents,
            });
        }
        Effect::ClearClipboard => {
            if env.system {
                saved(clipboard::clear());
            } else {
                *lock(&env.clipboard) = None;
            }
        }
        Effect::LoadTheme(name) => {
            let (theme, warning) = theme::load_or_default(&name, &env.themes);
            loaded(Loaded::Theme(Box::new(theme), warning));
        }
        Effect::LoadIcons(name) => {
            if env.system {
                let name = match name.as_str() {
                    "auto" | "" => icons::system_theme_name(),
                    _ => name,
                };
                loaded(Loaded::Icons(Arc::new(IconTheme::load(&name))));
            }
        }
        Effect::LoadApps => {
            if env.system {
                loaded(Loaded::Apps(Arc::new(Apps::system())));
            }
        }
        Effect::LoadDevices => {
            if env.system {
                let devices = match devices::list(&Control::default()) {
                    Ok(devices) => devices,
                    Err(error) => return loaded(Loaded::NoDevices(error.to_string())),
                };
                let usages = drives::usages(&devices);
                loaded(Loaded::Devices(devices.into_iter().zip(usages).collect()));
            }
        }
        Effect::LoadShares => {
            if env.system {
                loaded(Loaded::Shares(network::shares()));
            }
        }
        Effect::Discover => {
            if env.system {
                let mut hosts = network::discover(&Control::default()).unwrap_or_else(|error| {
                    saved(Err(error));
                    Vec::new()
                });
                hosts.extend(network::ssh_hosts(&network::ssh_config(&env.home)));
                loaded(Loaded::Hosts(hosts));
            } else {
                loaded(Loaded::Hosts(Vec::new()));
            }
        }
        Effect::SaveBookmarks(before, after) => {
            let result = places::change_bookmarks(&env.bookmarks_file, &before, &after);
            let differs = !matches!(result, Ok(false));
            saved(result.map(drop));
            if differs {
                loaded(Loaded::Changed(vec![env.bookmarks_file.clone()]));
            }
        }
        Effect::CheckChoice(number, ask) => {
            ask.places().for_each(|path| env.outside.visit(path));
            let reply = chooser::check(&ask, &env.home);
            emit(Message::Chooser(ChooserMessage::Checked(number, reply)));
        }
        Effect::SaveSession(session) => saved(session::save(&env.session_file, &session)),
        Effect::Errand(errand) => errands::work(errand, env, emit),
        Effect::SweepArchives => archive::sweep(env.archives.folder()),
        Effect::Tree(folder, hidden) => {
            env.outside.visit(&folder);
            let folders = subfolders(&folder, hidden).unwrap_or_default();
            loaded(Loaded::Tree(folder, hidden, folders));
        }
        Effect::Mount(device, open) => {
            if env.system {
                let result = devices::mount(&device, &Control::default());
                loaded(Loaded::Settled(device.node));
                loaded(Loaded::Arrived(
                    open,
                    result.map(Location::Path).map_err(Failure::from),
                ));
            }
        }
        Effect::Unmount(device) => {
            if env.system {
                let name = device.label.clone();
                drives::step_out(device.mount.as_deref(), &env.home);
                let result = devices::unmount(&device, &Control::default());
                loaded(Loaded::Settled(device.node));
                match result {
                    Ok(()) => loaded(Loaded::Notice(format!("{name} was unmounted"))),
                    Err(error) => launched(Err(error)),
                }
            }
        }
        Effect::Eject(device) => {
            if env.system {
                let devices = devices::list(&Control::default()).unwrap_or_default();
                for mount in drives::mounts_of_disk(&devices, &device) {
                    drives::step_out(Some(&mount), &env.home);
                }
                let result = devices::eject(&device, &Control::default());
                let ejected = DriveMessage::Ejected(device, result.map_err(Failure::from));
                emit(Message::Drives(ejected));
            }
        }
        Effect::Unlock(device, passphrase, open) => {
            if env.system {
                let result = devices::unlock(&device, &passphrase, &Control::default());
                loaded(Loaded::Unlocked {
                    node: device.node,
                    open,
                    result: result.map_err(Failure::from),
                });
            }
        }
        Effect::Connect {
            uri,
            credentials,
            accept_host,
            open,
            control,
        } => {
            let attempt = |credentials: Option<&Credentials>| {
                let outside = env.outside.as_ref();
                connect(
                    uri.clone(),
                    credentials,
                    accept_host,
                    open,
                    &control,
                    outside,
                )
            };
            let result = signin::connect(env, &uri, credentials.as_ref(), &control, attempt);
            if let Some(message) = result {
                emit(message);
            }
        }
        Effect::CountTrash => {
            if let Ok(items) = env.trash.list() {
                loaded(Loaded::TrashCounted(items.len()));
            }
        }
        Effect::MountImage(file, open) => {
            if env.system {
                let result = devices::mount_image(&file, &Control::default());
                loaded(Loaded::Settled(file));
                loaded(Loaded::Arrived(
                    open,
                    result.map(Location::Path).map_err(Failure::from),
                ));
            }
        }
        Effect::OldTrash { days, erase } => {
            let now = SystemTime::now();
            let found = if erase {
                OldTrash::Erased(
                    env.trash
                        .erase_older_than(days, now, &Control::default())
                        .map_err(Failure::from),
                )
            } else {
                OldTrash::Found(
                    env.trash
                        .older_than(days, now)
                        .map_or(0, |items| items.len()),
                )
            };
            loaded(Loaded::OldTrash(days, found));
        }
        Effect::MountShare(share, open) => {
            if env.system {
                let result = network::mount_share(&share, &Control::default());
                loaded(Loaded::Settled(share.path));
                loaded(Loaded::Arrived(
                    open,
                    result.map(Location::Path).map_err(Failure::from),
                ));
            }
        }
        Effect::LoadSupport => {
            if env.system {
                loaded(Loaded::Support(network::support()));
            }
        }
        Effect::Disconnect(share) => {
            if env.system {
                let result = network::disconnect(&share, &Control::default());
                loaded(Loaded::Settled(share.path));
                match result {
                    Ok(()) => loaded(Loaded::Notice(format!("{} was disconnected", share.label))),
                    Err(error) => launched(Err(error)),
                }
            }
        }
        Effect::ListFolders(folder, hidden) => {
            env.outside.visit(&folder);
            let folders = subfolders(&folder, hidden)
                .map(|list| Folders {
                    writable: zestfiles_core::common::is_writable(&folder),
                    list,
                })
                .map_err(Failure::from);
            emit(Message::Dialog(DialogMessage::ChooseListed(
                folder, folders,
            )));
        }
        Effect::Totals(paths, control) => {
            let Some(first) = paths.first() else {
                return;
            };
            let report = |totals, counting| {
                if !control.is_cancelled() {
                    emit(Message::Dialog(DialogMessage::Totals(
                        first.clone(),
                        totals,
                        counting,
                    )));
                }
            };
            if let Some(totals) = archives::totals(&paths, env) {
                report(totals, false);
                return;
            }
            paths.iter().for_each(|path| env.outside.visit(path));
            if let Ok(totals) = properties::totals(&paths, &control, &|totals| report(totals, true))
            {
                report(totals, false);
            }
        }
        Effect::Details(entry, control) => {
            if let Ok(preview) = preview::load(&entry, &control) {
                emit(Message::Dialog(DialogMessage::Details(
                    entry.path,
                    preview.details,
                )));
            }
        }
        Effect::Facts(entries, control) => {
            let Some(first) = entries.first() else {
                return;
            };
            let facts = facts(&entries, first, env.outside.is_remote(&first.path));
            if !control.is_cancelled() {
                emit(Message::Dialog(DialogMessage::Facts(
                    first.path.clone(),
                    Box::new(facts),
                )));
            }
        }
        Effect::Checksums(path, control) => {
            let report = |fraction| {
                emit(Message::Dialog(DialogMessage::ChecksumProgress(
                    path.clone(),
                    fraction,
                )));
            };
            let result = match archives::copy_of(&path, env, &control) {
                Some(copy) => copy.and_then(|copy| properties::checksums(&copy, &control, &report)),
                None => properties::checksums(&path, &control, &report),
            };
            if !control.is_cancelled() {
                emit(Message::Dialog(DialogMessage::Checksums(
                    path.clone(),
                    result.map_err(Failure::from),
                )));
            }
        }
        Effect::Tag(paths, change) => loaded(crate::app::tags::change(paths, &change)),
        Effect::PreferencesLists => emit(Message::Dialog(DialogMessage::PreferencesLists {
            themes: theme::available(&env.themes)
                .into_iter()
                .map(|name| {
                    let theme = theme::load(&name, &env.themes).ok();
                    (name, theme)
                })
                .collect(),
            fonts: if env.system { fonts() } else { Vec::new() },
            icon_themes: if env.system {
                icons::installed()
            } else {
                Vec::new()
            },
        })),
        Effect::Defaults { set } => defaults::work(set, env, emit),
        Effect::Role { role, own } => defaults::assign(role, own, env, emit),
        Effect::ImportThunar => {
            let result = std::fs::read_to_string(&env.thunar_file)
                .map_err(|_| Error::Invalid("No Thunar actions were found".into()))
                .and_then(|text| actions::import_thunar(&text));
            emit(Message::Dialog(DialogMessage::ImportedActions(
                result.map_err(Failure::from),
            )));
        }
        Effect::Drives(task) => drives::work(task, env, emit),
        Effect::Secrets(task) => signin::work(task, env, emit),
        Effect::Lookup(id, lookup) => lookups::work(id, &lookup, env, emit),
        Effect::Notify { title, text } => {
            bus::notify(&env.buses.session, &title, &text);
        }
    }
}

fn facts(entries: &[Entry], first: &Entry, remote: bool) -> Facts {
    let same = |id: fn(&Entry) -> u32| entries.iter().all(|entry| id(entry) == id(first));
    let place = if first.kind == Kind::BrokenLink {
        first.path.parent()
    } else {
        Some(first.path.as_path())
    };
    Facts {
        owner: same(|entry| entry.uid).then(|| properties::user_name(first.uid)),
        group: same(|entry| entry.gid).then(|| properties::group_name(first.gid)),
        groups: zestfiles_core::ownership::own_groups(),
        usage: place.and_then(network::usage),
        mime: (entries.len() == 1 && first.kind == Kind::File && !remote)
            .then(|| zestfiles_core::mime::for_path(&first.path).to_string()),
    }
}

fn fonts() -> Vec<String> {
    let mut system = iced::advanced::graphics::text::font_system()
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    let mut names: Vec<String> = system
        .raw()
        .db()
        .faces()
        .filter_map(|face| face.families.first().map(|(name, _)| name.clone()))
        .filter(|name| name != "Iced-Icons")
        .collect();
    names.sort_by_cached_key(|name| (name.to_lowercase(), name.clone()));
    names.dedup();
    names
}

fn lock<T>(value: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

fn open(
    files: &[(PathBuf, String)],
    installed: &Apps,
    terminal: &str,
    env: &Env,
) -> Result<Vec<PathBuf>, Error> {
    let terminal = apps::detect_terminal(terminal);
    let mut groups: Vec<(&apps::App, Vec<PathBuf>)> = Vec::new();
    let mut unknown = Vec::new();
    for (path, mime) in files {
        let exact = crate::app::opening::exact_type(path, mime);
        let app = installed
            .default_for(&exact)
            .or_else(|| installed.default_for(mime));
        match app {
            Some(app) => {
                if !path.starts_with(env.archives.folder()) {
                    let _ = places::add_recent(&env.recent_file, path, &exact);
                }
                match groups.iter_mut().find(|(known, _)| known.id == app.id) {
                    Some((_, paths)) => paths.push(path.clone()),
                    None => groups.push((app, vec![path.clone()])),
                }
            }
            None => unknown.push(path.clone()),
        }
    }
    for (app, paths) in groups {
        apps::launch(app, &paths, &terminal)?;
    }
    Ok(unknown)
}

pub fn next_id() -> u64 {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed) as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_older_reading_never_replaces_a_newer_one() {
        let newest = Newest::default();
        let [first, second, third] = [(); 3].map(|()| newest.ticket());
        let mut seen = Vec::new();
        for ticket in [first, third, second, third, first] {
            newest.pass(ticket, || seen.push(ticket));
        }
        assert_eq!(seen, [first, third, third]);
    }

    #[test]
    fn a_used_up_watch_limit_is_told_once() {
        let watches = Watches::default();
        let told = |problem: Option<&str>| {
            watches
                .news(problem.map(String::from))
                .map(|message| match message {
                    Message::Loaded(Loaded::Launched(Err(failure))) => failure.text,
                    other => panic!("{other:?}"),
                })
        };
        assert_eq!(told(None), None);
        assert_eq!(told(Some("full")).as_deref(), Some("full"));
        assert_eq!(told(Some("full")), None);
        assert_eq!(told(None), None);
        assert_eq!(told(Some("full")).as_deref(), Some("full"));
    }
}
