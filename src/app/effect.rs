use crate::app::dialog::{DialogMessage, Facts, Folders, ModeChange};
use crate::app::leftovers;
use crate::app::message::{
    DropAction, DropZone, Dropped, Failure, Generation, JobDone, JobId, JobMessage, Listing,
    Loaded, Message, OpenIn, PaneId, PaneMessage,
};
use crate::app::turns::{self, Turn, Turns};
use crate::bus::{self, Awake, Buses};
use iced::Point;
use iced::widget::Id;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use zestfiles_core::actions::Action;
use zestfiles_core::apps::Apps;
use zestfiles_core::archive::{self, Compression, Destination};
use zestfiles_core::clipboard::{self, Contents, Files};
use zestfiles_core::config::{self, Config, KeepAwake, OneAtATime};
use zestfiles_core::devices::{self, Device};
use zestfiles_core::drives::Drives;
use zestfiles_core::icons::IconTheme;
use zestfiles_core::nav::{self, Location};
use zestfiles_core::network::{self, Attempt, Credentials, Share};
use zestfiles_core::ops::{
    self, Answered, Conflict, Decision, Observer, OnFailure, Question, Reply, Resolution, Transfer,
};
use zestfiles_core::places::{self, Bookmark};
use zestfiles_core::rename;
use zestfiles_core::search::{self, Query};
use zestfiles_core::session::{self, Session};
use zestfiles_core::thumbs::{self, Thumbnailer};
use zestfiles_core::trash::{Trash, TrashItem};
use zestfiles_core::undo::{self, Record};
use zestfiles_core::watch::Watcher;
use zestfiles_core::{
    Control, Entry, Error, Kind, Progress, actions, apps, entry, icons, preview, process,
    properties, tags, theme, vcs,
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
    Undo(Box<Record>),
    Redo(Box<Record>),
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
    UnlessTyping(zestfiles_core::keymap::Command),
    Scroll(PaneId, f32),
    ScrollTo(Id, f32),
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
        control: Control,
    },
    Tags {
        pane: PaneId,
        generation: Generation,
        paths: Vec<PathBuf>,
        control: Control,
    },
    Search {
        pane: PaneId,
        generation: Generation,
        root: PathBuf,
        query: Box<Query>,
        control: Control,
        delay: Duration,
    },
    Complete {
        pane: PaneId,
        text: String,
        folder: PathBuf,
    },
    Thumbnails(Vec<(Entry, thumbs::Size)>),
    Preview(Box<Entry>, Option<thumbs::Size>, Control),
    Job {
        id: JobId,
        spec: JobSpec,
        control: Control,
        answers: Answers,
        turns: OneAtATime,
    },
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
    CopyFiles(Files),
    CopyText(String),
    ReadClipboard {
        pane: PaneId,
        link: bool,
    },
    ClearClipboard,
    LoadConfig,
    SaveConfig(Box<Config>),
    LoadTheme(String),
    LoadIcons(String),
    LoadApps,
    LoadPlaces,
    LoadDevices,
    LoadShares,
    Discover,
    SaveBookmarks(Vec<Bookmark>),
    SaveSession(Box<Session>),
    ClearRecent,
    Tree(PathBuf, bool),
    Mount(Box<Device>, OpenIn),
    Unmount(Box<Device>),
    Eject(Box<Device>),
    Unlock(Box<Device>, String),
    Connect {
        uri: String,
        credentials: Option<Credentials>,
        accept_host: bool,
        open: OpenIn,
        control: Control,
    },
    CountTrash,
    MountShare(Share, OpenIn),
    LoadSupport,
    Disconnect(Share),
    ListFolders(PathBuf, bool),
    Totals(Vec<PathBuf>, Control),
    Details(Box<Entry>, Control),
    Facts(Vec<Entry>, Control),
    Checksums(PathBuf, Control),
    ToggleTag(Vec<PathBuf>, String),
    PreferencesLists,
    ImportThunar,
    KeepAwake(KeepAwake),
    Notify {
        title: String,
        text: String,
    },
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
    pub templates: PathBuf,
    pub trash: Trash,
    pub drives: Drives,
    pub thumbnailer: Arc<Thumbnailer>,
    pub system: bool,
    pub buses: Buses,
    pub clipboard: Arc<Mutex<Option<Contents>>>,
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
            thunar_file: places::config_dir().join("Thunar/uca.xml"),
            templates,
            trash: Trash::system(),
            drives: Drives::system(),
            thumbnailer: Arc::new(Thumbnailer::system()),
            system: true,
            buses: Buses::usual(),
            clipboard: Arc::default(),
            home,
        }
    }
}

pub type Emit = Arc<dyn Fn(Message) + Send + Sync>;

#[derive(Default)]
struct SaveQueue {
    next: Option<(Box<Config>, Instant)>,
    running: bool,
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
        let next = lock(&self.queue).next.take();
        if let Some((config, _)) = next {
            let result = config::save(file, &config).map_err(Failure::from);
            emit(Message::Loaded(Loaded::ConfigSaved(config, result)));
        }
    }

    fn work(&self, file: &Path, emit: &Emit) {
        loop {
            let mut queue = lock(&self.queue);
            let Some((_, due)) = &queue.next else {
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
    waiting: Mutex<Option<Vec<PathBuf>>>,
    turn: Mutex<()>,
}

#[derive(Default)]
struct Queue {
    waiting: Mutex<VecDeque<Effect>>,
    turn: Mutex<()>,
}

pub struct Runtime {
    pub env: Arc<Env>,
    pub emit: Emit,
    pending: Arc<(Mutex<usize>, Condvar)>,
    watcher: Arc<Mutex<Option<Watcher>>>,
    thumbs: Arc<ThumbQueue>,
    saver: Arc<Saver>,
    saves: Arc<Queue>,
    watches: Arc<Watches>,
    turns: Arc<Turns>,
    awake: Arc<Awake>,
    last: Arc<(Mutex<usize>, Condvar)>,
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
const SAVE_DELAY: Duration = Duration::from_millis(400);
const LAST: Duration = Duration::from_secs(3);
pub const MOUNTS: &str = "/proc/self/mountinfo";
pub const DISKS: &str = "/dev/disk/by-uuid";

impl Runtime {
    pub fn new(env: Arc<Env>, emit: Emit) -> Self {
        let sender = emit.clone();
        let watcher =
            Watcher::new(move |paths| sender(Message::Loaded(Loaded::Changed(paths)))).ok();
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
        Self {
            save_delay: if env.system {
                SAVE_DELAY
            } else {
                Duration::ZERO
            },
            env,
            emit,
            pending: Arc::default(),
            watcher: Arc::new(Mutex::new(watcher)),
            thumbs: Arc::default(),
            saver: Arc::default(),
            saves: Arc::default(),
            watches: Arc::default(),
            turns: Arc::default(),
            awake: Arc::default(),
            last: Arc::default(),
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
            (self.emit)(Message::Loaded(Loaded::Notice(error.to_string())));
        }
    }

    fn finish_saves(&self) {
        let _turn = lock(&self.saves.turn);
        loop {
            let next = lock(&self.saves.waiting).pop_front();
            let Some(save) = next else {
                break;
            };
            work(save, &self.env, &self.emit, &self.watcher);
        }
    }

    pub fn run(&self, effect: Effect) {
        match effect {
            Effect::Thumbnails(wanted) => self.thumbnails(wanted),
            Effect::Watch(paths) => {
                let watcher = self.watcher.clone();
                let watches = self.watches.clone();
                *lock(&watches.waiting) = Some(paths);
                self.background(move || {
                    let _turn = lock(&watches.turn);
                    let newest = lock(&watches.waiting).take();
                    if let Some(paths) = newest {
                        watch(&watcher, &paths);
                    }
                });
            }
            save @ (Effect::SaveBookmarks(_) | Effect::SaveSession(_)) => {
                let env = self.env.clone();
                let emit = self.emit.clone();
                let watcher = self.watcher.clone();
                let saves = self.saves.clone();
                lock(&saves.waiting).push_back(save);
                self.background(move || {
                    let _turn = lock(&saves.turn);
                    let next = lock(&saves.waiting).pop_front();
                    if let Some(save) = next {
                        work(save, &env, &emit, &watcher);
                    }
                });
            }
            Effect::Job {
                id,
                spec,
                control,
                answers,
                turns: mode,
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
                    job(id, spec, &control, &answers, &turn, &env, &emit);
                });
            }
            last @ (Effect::Notify { .. } | Effect::ClearClipboard) => {
                *lock(&self.last.0) += 1;
                let running = Pending(self.last.clone());
                let (env, emit) = (self.env.clone(), self.emit.clone());
                let watcher = self.watcher.clone();
                self.background(move || {
                    let _running = running;
                    work(last, &env, &emit, &watcher);
                });
            }
            Effect::KeepAwake(what) => {
                let (awake, env) = (self.awake.clone(), self.env.clone());
                awake.want(what);
                self.background(move || awake.apply(&env.buses.system));
            }
            Effect::SaveConfig(config) => self.save_config(config),
            Effect::LoadConfig => {
                let (saver, env, emit) = self.saving();
                self.background(move || saver.load(&env.config_file, &emit));
            }
            effect => {
                let env = self.env.clone();
                let emit = self.emit.clone();
                let watcher = self.watcher.clone();
                self.background(move || work(effect, &env, &emit, &watcher));
            }
        }
    }

    fn saving(&self) -> (Arc<Saver>, Arc<Env>, Emit) {
        (self.saver.clone(), self.env.clone(), self.emit.clone())
    }

    fn save_config(&self, config: Box<Config>) {
        let mut queue = lock(&self.saver.queue);
        queue.next = Some((config, Instant::now() + self.save_delay));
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
    }

    fn thumbnails(&self, wanted: Vec<(Entry, thumbs::Size)>) {
        let mut waiting = self
            .thumbs
            .waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let dropped: Vec<PathBuf> = waiting
            .0
            .drain(..)
            .map(|(entry, _)| entry.path)
            .filter(|path| !wanted.iter().any(|(entry, _)| entry.path == *path))
            .collect();
        waiting.0.extend(wanted);
        let missing = THUMB_WORKERS.min(waiting.0.len()).saturating_sub(waiting.1);
        waiting.1 += missing;
        drop(waiting);
        for path in dropped {
            (self.emit)(Message::Loaded(Loaded::Thumbnail {
                path,
                thumbnail: None,
            }));
        }
        for _ in 0..missing {
            let queue = self.thumbs.clone();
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

fn watch(watcher: &Mutex<Option<Watcher>>, paths: &[PathBuf]) {
    let local: Vec<PathBuf> = paths
        .iter()
        .filter(|path| !network::is_remote(path))
        .cloned()
        .collect();
    if let Some(watcher) = watcher
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_mut()
    {
        watcher.set(&local);
    }
}

struct JobObserver<'a> {
    id: JobId,
    emit: &'a Emit,
    answers: &'a Answers,
    turn: &'a Turn<'a>,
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

fn empty_done() -> JobDone {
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
    }
}

fn finish(result: Result<ops::Outcome, Error>) -> JobDone {
    match result {
        Ok(outcome) => JobDone {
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

fn failed(error: Error) -> JobDone {
    let failure = Failure::from(error);
    JobDone {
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
) -> Loaded {
    let result = if network::needs_share(&uri) {
        network::server_shares(&uri, credentials, control).map(|shares| Loaded::ServerShares {
            uri: uri.clone(),
            shares,
        })
    } else {
        network::attempt(&uri, credentials, accept_host, control).map(|attempt| match attempt {
            Attempt::Mounted(path) => Loaded::Arrived(open, Ok(Location::Path(path))),
            Attempt::UnknownHost(question) => Loaded::UnknownHost {
                uri: uri.clone(),
                question,
            },
        })
    };
    result.unwrap_or_else(|error| Loaded::ConnectFailed {
        uri,
        failure: error.into(),
    })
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

fn kind(action: DropAction) -> Transfer {
    match action {
        DropAction::Copy => Transfer::Copy,
        DropAction::Move => Transfer::Move,
        DropAction::Link => Transfer::Link,
    }
}

fn job(
    id: JobId,
    spec: JobSpec,
    control: &Control,
    answers: &Answers,
    turn: &Turn<'_>,
    env: &Env,
    emit: &Emit,
) {
    let observer = JobObserver {
        id,
        emit,
        answers,
        turn,
    };
    let progress = |progress: &Progress| observer.progress(progress);
    let done = match spec {
        JobSpec::Transfer {
            action,
            sources,
            folder,
        } => finish(ops::transfer_on(
            &env.drives,
            kind(action),
            &sources,
            &folder,
            control,
            &observer,
        )),
        JobSpec::GoOn {
            action,
            items,
            folder,
        } => finish(ops::go_on(
            &env.drives,
            kind(action),
            &items,
            &folder,
            control,
            &observer,
        )),
        JobSpec::Leftovers(paths) => finish(ops::clear_leftovers(&paths, control, &observer)),
        JobSpec::Duplicate(sources) => {
            finish(ops::duplicate_on(&env.drives, &sources, control, &observer))
        }
        JobSpec::Trash(paths) => finish(ops::trash_with(&env.trash, &paths, control, &observer)),
        JobSpec::Delete(paths) => finish(ops::delete(&paths, control, &observer)),
        JobSpec::EmptyTrash => match env.trash.empty(control) {
            Ok(_) => empty_done(),
            Err(error) => failed(error),
        },
        JobSpec::Restore(items) => {
            finish(ops::restore_with(&env.trash, &items, control, &observer))
        }
        JobSpec::Erase(items) => {
            let mut done = empty_done();
            for item in items {
                match env.trash.erase(&item, control) {
                    Ok(()) => {}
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
        } => match archive::extract_with_report(
            &archive,
            &destination,
            password.as_deref(),
            control,
            &progress,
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
        JobSpec::Compress {
            sources,
            target,
            compression,
        } => match archive::create(&sources, &target, &compression, control, &progress) {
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
            &parent, &name, &sources, control, &observer,
        )),
        JobSpec::Mode(wanted) => {
            let mut done = empty_done();
            for ModeChange {
                paths,
                mode,
                inside,
            } in wanted
            {
                let files = if inside { mode & 0o666 } else { mode };
                match properties::set_mode(&paths, Some(files), Some(mode), inside, control) {
                    Ok(changes) => done.changes.extend(changes),
                    Err(error) => {
                        done = JobDone {
                            changes: done.changes,
                            ..failed(error)
                        };
                        break;
                    }
                }
            }
            done
        }
        JobSpec::Undo(record) => revert(undo::undo_with(&env.trash, *record, control)),
        JobSpec::Redo(record) => revert(undo::redo_with(&env.trash, *record, control)),
    };
    emit(Message::Job(id, JobMessage::Done(Box::new(done))));
}

fn list(location: &Location, control: &Control, env: &Env) -> Result<Listing, Error> {
    let plain = |entries| Listing {
        entries,
        trashed: Vec::new(),
        usage: None,
        writable: false,
    };
    match location {
        Location::Path(path) => {
            let entries = entry::list(path, control)?;
            Ok(Listing {
                entries,
                trashed: Vec::new(),
                usage: devices::usage(path).ok(),
                writable: zestfiles_core::common::is_writable(path),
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
        Location::Tag(tag) => Ok(plain(tags::find(&env.home, tag, control)?)),
        Location::Network => Ok(plain(Vec::new())),
        Location::Search { root, .. } => Ok(plain(entry::list(root, control)?)),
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

fn work(effect: Effect, env: &Env, emit: &Emit, watcher: &Mutex<Option<Watcher>>) {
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
        | Effect::KeepAwake(_)
        | Effect::Watch(_)
        | Effect::Thumbnails(_)
        | Effect::LoadConfig
        | Effect::SaveConfig(_) => {}
        Effect::List {
            pane,
            generation,
            location,
            control,
            watch: watched,
        } => {
            watch(watcher, &watched);
            let result = list(&location, &control, env);
            let named = match (&location, &result) {
                (Location::Path(folder), Ok(listing)) => leftovers::named(folder, &listing.entries),
                _ => None,
            };
            if !control.is_cancelled() {
                emit(Message::Pane(
                    pane,
                    PaneMessage::Listed(generation, result.map(Box::new).map_err(Failure::from)),
                ));
                if let Some(found) = named.and_then(leftovers::check) {
                    emit(Message::Leftovers(found));
                }
            }
        }
        Effect::Repository {
            pane,
            generation,
            folder,
            control,
        } => {
            let repository = if network::is_remote(&folder) {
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
            control,
        } => {
            for batch in folders.chunks(64) {
                let mut counts = Vec::with_capacity(batch.len());
                for folder in batch {
                    if control.is_cancelled() {
                        return;
                    }
                    if let Ok(items) = std::fs::read_dir(folder) {
                        counts.push((folder.clone(), items.count()));
                    }
                }
                emit(Message::Pane(pane, PaneMessage::Counts(generation, counts)));
            }
        }
        Effect::Tags {
            pane,
            generation,
            paths,
            control,
        } => {
            let mut found = Vec::new();
            for path in paths {
                if control.is_cancelled() {
                    return;
                }
                let tags = tags::read(&path);
                if !tags.is_empty() {
                    found.push((path, tags));
                }
            }
            emit(Message::Pane(pane, PaneMessage::Tags(generation, found)));
        }
        Effect::Search {
            pane,
            generation,
            root,
            query,
            control,
            delay,
        } => {
            thread::sleep(delay);
            if control.is_cancelled() {
                return;
            }
            let found = |hits| {
                if !control.is_cancelled() {
                    emit(Message::Pane(
                        pane,
                        PaneMessage::SearchHits(generation, hits),
                    ));
                }
            };
            let result = search::run(root, &query, &control, &found);
            if !control.is_cancelled() {
                emit(Message::Pane(
                    pane,
                    PaneMessage::SearchDone(generation, result.map_err(Failure::from)),
                ));
            }
        }
        Effect::Complete { pane, text, folder } => {
            let completions = nav::complete(&text, &folder, &env.home);
            emit(Message::Pane(
                pane,
                PaneMessage::Completions(text, completions),
            ));
        }
        Effect::Preview(entry, picture, control) => {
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
            let picture = picture
                .and_then(|size| env.thumbnailer.create(&entry, size, &control).ok())
                .and_then(|file| std::fs::read(file).ok());
            if let Some(bytes) = picture
                && !control.is_cancelled()
            {
                loaded(Loaded::PreviewPicture(
                    entry.path,
                    iced::widget::image::Handle::from_bytes(bytes),
                ));
            }
        }
        Effect::NewFolder { pane, parent, name } => loaded(Loaded::Created {
            pane,
            rename: false,
            result: ops::create_folder(&parent, &name).map_err(Failure::from),
        }),
        Effect::NewFile {
            pane,
            parent,
            name,
            template,
            contents,
        } => loaded(Loaded::Created {
            pane,
            rename: false,
            result: match contents {
                Some(contents) => ops::write_new_file(&parent, &name, &contents),
                None => ops::create_file(&parent, &name, template.as_deref()),
            }
            .map_err(Failure::from),
        }),
        Effect::PutBack(paths) => emit(Message::Leftovers(leftovers::put_back(&paths))),
        Effect::Rename { pane, path, name } => loaded(Loaded::Renamed(
            pane,
            ops::rename(&path, &name).map_err(Failure::from),
        )),
        Effect::BulkRename(previews) => loaded(Loaded::BulkRenamed(
            rename::apply(&previews).map_err(Failure::from),
        )),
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
                launched(
                    std::env::current_exe()
                        .map_err(|error| Error::Invalid(error.to_string()))
                        .and_then(|program| {
                            process::spawn_detached(
                                Process::new(program).arg("--new-window").args(location),
                            )
                        }),
                );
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
        Effect::ReadClipboard { pane, link } => {
            let contents = if env.system {
                clipboard::read().map_err(Failure::from)
            } else {
                Ok(lock(&env.clipboard).clone())
            };
            loaded(Loaded::Clipboard {
                pane,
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
        Effect::LoadPlaces => {
            let bookmarks = places::read_bookmarks(&env.bookmarks_file).map_err(Failure::from);
            let folders: Vec<PathBuf> = bookmarks
                .iter()
                .flatten()
                .filter_map(Bookmark::path)
                .collect();
            loaded(Loaded::Places {
                bookmarks,
                trash_empty: env.trash.is_empty(),
            });
            loaded(Loaded::MissingPlaces(
                folders
                    .into_iter()
                    .filter(|folder| !network::is_remote(folder) && !folder.is_dir())
                    .collect(),
            ));
        }
        Effect::LoadDevices => {
            if env.system {
                let devices = devices::list(&Control::default()).unwrap_or_default();
                loaded(Loaded::Devices(
                    devices
                        .into_iter()
                        .map(|device| {
                            let usage = device
                                .mount
                                .as_deref()
                                .and_then(|mount| devices::usage(mount).ok());
                            (device, usage)
                        })
                        .collect(),
                ));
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
                if let Ok(text) = std::fs::read_to_string(env.home.join(".ssh/config")) {
                    hosts.extend(network::ssh_hosts(&text));
                }
                loaded(Loaded::Hosts(hosts));
            } else {
                loaded(Loaded::Hosts(Vec::new()));
            }
        }
        Effect::SaveBookmarks(bookmarks) => {
            saved(places::write_bookmarks(&env.bookmarks_file, &bookmarks));
        }
        Effect::SaveSession(session) => saved(session::save(&env.session_file, &session)),
        Effect::ClearRecent => saved(places::clear_recent(&env.recent_file)),
        Effect::Tree(folder, hidden) => {
            let folders = subfolders(&folder, hidden).unwrap_or_default();
            loaded(Loaded::Tree(folder, folders));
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
                let name = device.label.clone();
                let result = devices::eject(&device, &Control::default());
                loaded(Loaded::Settled(device.node));
                match result {
                    Ok(()) => loaded(Loaded::Notice(format!("{name} can be removed"))),
                    Err(error) => launched(Err(error)),
                }
            }
        }
        Effect::Unlock(device, passphrase) => {
            if env.system {
                match devices::unlock(&device, &passphrase, &Control::default()) {
                    Ok(path) => {
                        loaded(Loaded::Arrived(OpenIn::Here, Ok(Location::Path(path))));
                    }
                    Err(error) => loaded(Loaded::UnlockFailed(error.into())),
                }
            }
        }
        Effect::Connect {
            uri,
            credentials,
            accept_host,
            open,
            control,
        } => {
            if env.system {
                loaded(connect(
                    uri,
                    credentials.as_ref(),
                    accept_host,
                    open,
                    &control,
                ));
            }
        }
        Effect::CountTrash => {
            if let Ok(items) = env.trash.list() {
                loaded(Loaded::TrashCounted(items.len()));
            }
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
                loaded(Loaded::Shares(network::shares()));
            }
        }
        Effect::ListFolders(folder, hidden) => {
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
            let report = |totals| emit(Message::Dialog(DialogMessage::Totals(totals, true)));
            if let Ok(totals) = properties::totals(&paths, &control, &report) {
                emit(Message::Dialog(DialogMessage::Totals(totals, false)));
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
            let facts = facts(&entries, first);
            if !control.is_cancelled() {
                emit(Message::Dialog(DialogMessage::Facts(
                    first.path.clone(),
                    Box::new(facts),
                )));
            }
        }
        Effect::Checksums(path, control) => {
            let report =
                |fraction| emit(Message::Dialog(DialogMessage::ChecksumProgress(fraction)));
            let result = properties::checksums(&path, &control, &report);
            if !control.is_cancelled() {
                emit(Message::Dialog(DialogMessage::Checksums(
                    result.map_err(Failure::from),
                )));
            }
        }
        Effect::ToggleTag(paths, tag) => {
            let paths: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
            match tags::toggle(&paths, &tag) {
                Ok(_) => loaded(Loaded::Changed(
                    paths.iter().map(|path| path.to_path_buf()).collect(),
                )),
                Err(error) => launched(Err(error)),
            }
        }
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
        Effect::ImportThunar => {
            let result = std::fs::read_to_string(&env.thunar_file)
                .map_err(|_| Error::Invalid("No Thunar actions were found".into()))
                .and_then(|text| actions::import_thunar(&text));
            emit(Message::Dialog(DialogMessage::ImportedActions(
                result.map_err(Failure::from),
            )));
        }
        Effect::Notify { title, text } => {
            bus::notify(&env.buses.session, &title, &text);
        }
    }
}

fn facts(entries: &[Entry], first: &Entry) -> Facts {
    let same = |id: fn(&Entry) -> u32| entries.iter().all(|entry| id(entry) == id(first));
    let place = if first.kind == Kind::BrokenLink {
        first.path.parent()
    } else {
        Some(first.path.as_path())
    };
    Facts {
        owner: same(|entry| entry.uid).then(|| properties::user_name(first.uid)),
        group: same(|entry| entry.gid).then(|| properties::group_name(first.gid)),
        usage: place.and_then(|path| devices::usage(path).ok()),
        mime: (entries.len() == 1 && first.kind == Kind::File)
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
    let mut groups: Vec<(&apps::App, Vec<PathBuf>)> = Vec::new();
    let mut unknown = Vec::new();
    for (path, mime) in files {
        let exact = zestfiles_core::mime::for_path(path);
        let app = installed
            .default_for(&exact)
            .or_else(|| installed.default_for(mime));
        match app {
            Some(app) => {
                let _ = places::add_recent(&env.recent_file, path, &exact);
                match groups.iter_mut().find(|(known, _)| known.id == app.id) {
                    Some((_, paths)) => paths.push(path.clone()),
                    None => groups.push((app, vec![path.clone()])),
                }
            }
            None => unknown.push(path.clone()),
        }
    }
    let terminal = apps::detect_terminal(terminal);
    for (app, paths) in groups {
        apps::launch(app, &paths, &terminal)?;
    }
    Ok(unknown)
}

pub fn next_id() -> u64 {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed) as u64
}
