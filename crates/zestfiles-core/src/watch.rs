use crate::common::IoContext;
use crate::{Error, Result};
use notify::event::{AccessKind, AccessMode, EventKind, ModifyKind};
use notify::{
    Config, ErrorKind, Event, EventKindMask, RecommendedWatcher, RecursiveMode, Watcher as _,
};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

const QUIET: Duration = Duration::from_millis(120);
const LONGEST: Duration = Duration::from_millis(600);
const SET_WAIT: Duration = Duration::from_millis(250);
const LINK_LIMIT: usize = 40;
const SETTLE_LIMIT: usize = 32;
const BURST: usize = 1024;

enum Message {
    Set {
        paths: Vec<PathBuf>,
        sent: Instant,
        done: Sender<()>,
    },
    Event(notify::Result<Event>),
    Stop,
}

pub struct Watcher {
    messages: Sender<Message>,
    stopped: Arc<AtomicBool>,
    problems: Arc<Mutex<Vec<String>>>,
    waiting: Option<Receiver<()>>,
}

impl Watcher {
    pub fn new(changed: impl Fn(Vec<PathBuf>) + Send + 'static) -> Result<Self> {
        let (messages, inbox) = channel();
        let events = messages.clone();
        let config = Config::default()
            .with_event_kinds(EventKindMask::CORE | EventKindMask::ACCESS_CLOSE)
            .with_follow_symlinks(false);
        let backend = RecommendedWatcher::new(
            move |event| {
                let _ = events.send(Message::Event(event));
            },
            config,
        )
        .map_err(|error| {
            Error::Invalid(format!("Changes are not followed: {}", explain(&error)))
        })?;
        let stopped = Arc::new(AtomicBool::new(false));
        let problems = Arc::new(Mutex::new(Vec::new()));
        let worker = Worker {
            backend,
            wanted: Vec::new(),
            traces: Vec::new(),
            spots: HashMap::new(),
            installed: BTreeMap::new(),
            failed: BTreeMap::new(),
            faults: Vec::new(),
            stale: BTreeSet::new(),
            touched: BTreeSet::new(),
            unsettled: false,
            pending: BTreeSet::new(),
            first: None,
            last: None,
            problems: problems.clone(),
        };
        let halt = stopped.clone();
        thread::Builder::new()
            .name("zestfiles-watch".into())
            .spawn(move || worker.run(&inbox, &halt, changed))
            .map_err(|error| Error::Invalid(format!("Changes are not followed: {error}")))?;
        Ok(Self {
            messages,
            stopped,
            problems,
            waiting: None,
        })
    }

    pub fn set(&mut self, paths: &[PathBuf]) {
        let busy = self
            .waiting
            .take()
            .filter(|done| done.try_recv() == Err(TryRecvError::Empty));
        let (done, answer) = channel();
        let sent = self.messages.send(Message::Set {
            paths: paths.to_vec(),
            sent: Instant::now(),
            done,
        });
        if sent.is_err() {
            return;
        }
        let wait = if busy.is_some() {
            Duration::ZERO
        } else {
            SET_WAIT
        };
        if answer.recv_timeout(wait) == Err(RecvTimeoutError::Timeout) {
            self.waiting = Some(answer);
        }
    }

    pub fn is_full(&self) -> Option<String> {
        self.problems()
            .iter()
            .any(|problem| problem.ends_with(FULL))
            .then(|| format!("Changes are not followed: {FULL}"))
    }

    pub fn problems(&self) -> Vec<String> {
        self.problems
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        let _ = self.messages.send(Message::Stop);
    }
}

fn unfollowed(path: &Path, reason: &str) -> String {
    format!("{}: changes are not followed, {reason}", path.display())
}

const FULL: &str = "the limit of watched folders is reached (fs.inotify.max_user_watches)";

fn explain(error: &notify::Error) -> String {
    match &error.kind {
        ErrorKind::MaxFilesWatch => FULL.into(),
        ErrorKind::PathNotFound => "no such file or folder".into(),
        ErrorKind::Io(source) => match source.raw_os_error() {
            Some(libc::EMFILE) => {
                "the limit of programs that follow changes is reached (fs.inotify.max_user_instances)"
                    .into()
            }
            Some(libc::ENOSPC) => FULL.into(),
            _ if source.kind() == io::ErrorKind::PermissionDenied => "permission denied".into(),
            _ => source.to_string(),
        },
        ErrorKind::Generic(text) => text.clone(),
        _ => "the system refused".into(),
    }
}

type Identity = (u64, u64);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Follow {
    Contents,
    File(OsString),
    Entry(OsString),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Spot {
    folder: PathBuf,
    identity: Identity,
    follow: Follow,
    needed: bool,
}

impl Spot {
    fn new(folder: &Path, follow: Follow, needed: bool) -> Self {
        let identity = fs::metadata(folder)
            .map(|metadata| (metadata.dev(), metadata.ino()))
            .unwrap_or_default();
        Self {
            folder: folder.to_path_buf(),
            identity,
            follow,
            needed,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Trace {
    exists: bool,
    spots: Vec<Spot>,
}

fn names(path: &Path) -> impl DoubleEndedIterator<Item = OsString> {
    path.components().filter_map(|component| match component {
        Component::Normal(name) => Some(name.to_os_string()),
        Component::ParentDir => Some("..".into()),
        _ => None,
    })
}

fn trace(path: &Path) -> Trace {
    let mut trace = Trace::default();
    let Ok(absolute) = std::path::absolute(path) else {
        return trace;
    };
    let mut parts: VecDeque<OsString> = names(&absolute).collect();
    let mut at = PathBuf::from("/");
    let mut links = 0;
    while let Some(part) = parts.pop_front() {
        if part == ".." {
            at.pop();
            continue;
        }
        let next = at.join(&part);
        match fs::symlink_metadata(&next) {
            Ok(metadata) if metadata.is_symlink() => {
                links += 1;
                trace.spots.push(Spot::new(&at, Follow::Entry(part), false));
                let Ok(target) = fs::read_link(&next) else {
                    return trace;
                };
                if links > LINK_LIMIT {
                    return trace;
                }
                if target.is_absolute() {
                    at = PathBuf::from("/");
                }
                for name in names(&target).rev() {
                    parts.push_front(name);
                }
            }
            Ok(metadata) if metadata.is_dir() => at = next,
            Ok(_) if parts.is_empty() => {
                trace.spots.push(Spot::new(&at, Follow::File(part), true));
                trace.exists = true;
                return trace;
            }
            _ => {
                trace.spots.push(Spot::new(&at, Follow::Entry(part), true));
                return trace;
            }
        }
    }
    if let (Some(parent), Some(name)) = (at.parent(), at.file_name()) {
        let follow = Follow::Entry(name.to_os_string());
        trace.spots.push(Spot::new(parent, follow, false));
    }
    trace.spots.push(Spot::new(&at, Follow::Contents, true));
    trace.exists = true;
    trace
}

struct Worker {
    backend: RecommendedWatcher,
    wanted: Vec<PathBuf>,
    traces: Vec<Trace>,
    spots: HashMap<PathBuf, Vec<(usize, Follow)>>,
    installed: BTreeMap<PathBuf, Identity>,
    failed: BTreeMap<PathBuf, String>,
    faults: Vec<String>,
    stale: BTreeSet<PathBuf>,
    touched: BTreeSet<usize>,
    unsettled: bool,
    pending: BTreeSet<PathBuf>,
    first: Option<Instant>,
    last: Option<Instant>,
    problems: Arc<Mutex<Vec<String>>>,
}

fn told_at(first: Instant, last: Instant) -> Instant {
    (last + QUIET).min(first + LONGEST)
}

impl Worker {
    fn run(mut self, inbox: &Receiver<Message>, halt: &AtomicBool, changed: impl Fn(Vec<PathBuf>)) {
        loop {
            let message = match self.due() {
                Some(due) => inbox.recv_timeout(due.saturating_duration_since(Instant::now())),
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match message {
                Ok(message) => {
                    if !self.receive(message, inbox) {
                        return;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if self.due().is_some_and(|due| due <= Instant::now()) {
                self.first = None;
                self.last = None;
                let batch: Vec<PathBuf> = std::mem::take(&mut self.pending).into_iter().collect();
                if halt.load(Ordering::Acquire) {
                    return;
                }
                changed(batch);
            }
        }
    }

    fn due(&self) -> Option<Instant> {
        Some(told_at(self.first?, self.last?))
    }

    fn receive(&mut self, message: Message, inbox: &Receiver<Message>) -> bool {
        let mut set = None;
        let mut next = Some(message);
        let mut count = 0;
        while let Some(message) = next {
            match message {
                Message::Stop => return false,
                Message::Event(event) => self.handle(event),
                Message::Set { paths, sent, done } => set = Some((paths, sent, done)),
            }
            count += 1;
            next = if count < BURST {
                inbox.try_recv().ok()
            } else {
                None
            };
        }
        if self.unsettled {
            self.replan();
        }
        if let Some((paths, sent, done)) = set {
            self.replace(&paths, sent);
            let _ = done.send(());
        }
        true
    }

    fn report(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        let mut any = false;
        for path in paths {
            self.pending.insert(path);
            any = true;
        }
        if any {
            let now = Instant::now();
            self.first.get_or_insert(now);
            self.last = Some(now);
        }
    }

    fn handle(&mut self, event: notify::Result<Event>) {
        let event = match event {
            Ok(event) => event,
            Err(error) => {
                let fault = format!("Some changes may be missed: {}", explain(&error));
                if !self.faults.contains(&fault) {
                    self.faults.push(fault);
                    self.publish();
                }
                return;
            }
        };
        if event.need_rescan() {
            self.touched.extend(0..self.wanted.len());
            self.unsettled = true;
            return;
        }
        let structural = match event.kind {
            EventKind::Access(AccessKind::Close(AccessMode::Write))
            | EventKind::Modify(ModifyKind::Data(_) | ModifyKind::Metadata(_)) => false,
            EventKind::Access(_) => return,
            _ => true,
        };
        let mut reports = Vec::new();
        for path in &event.paths {
            if let Some(own) = self.spots.get(path) {
                if structural {
                    self.stale.insert(path.clone());
                    self.unsettled = true;
                }
                for (index, follow) in own {
                    if *follow == Follow::Contents {
                        reports.push(self.wanted[*index].clone());
                    }
                }
            }
            let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
                continue;
            };
            for (index, follow) in self.spots.get(folder).into_iter().flatten() {
                match follow {
                    Follow::Contents => reports.push(self.wanted[*index].join(name)),
                    Follow::File(file) if file == name && !structural => {
                        reports.push(self.wanted[*index].clone());
                    }
                    Follow::File(entry) | Follow::Entry(entry) if entry == name => {
                        if structural {
                            self.touched.insert(*index);
                            self.unsettled = true;
                        } else if !self.failed.is_empty() {
                            self.unsettled = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        self.report(reports);
    }

    fn replan(&mut self) {
        let before: Vec<bool> = self.traces.iter().map(|trace| trace.exists).collect();
        let added = self.settle();
        let touched = std::mem::take(&mut self.touched);
        let mut reports = Vec::new();
        for (index, (path, trace)) in self.wanted.iter().zip(&self.traces).enumerate() {
            let existed = before.get(index).copied().unwrap_or(false);
            let renewed = trace.spots.iter().any(|spot| {
                !matches!(spot.follow, Follow::Entry(_)) && added.contains(&spot.folder)
            });
            let known = existed || trace.exists;
            if existed != trace.exists || known && (renewed || touched.contains(&index)) {
                reports.push(path.clone());
            }
        }
        self.report(reports);
    }

    fn replace(&mut self, paths: &[PathBuf], sent: Instant) {
        let mut wanted: Vec<PathBuf> = Vec::new();
        let mut seen = BTreeSet::new();
        for path in paths {
            if !path.as_os_str().is_empty() && seen.insert(path) {
                wanted.push(path.clone());
            }
        }
        let old = std::mem::replace(&mut self.wanted, wanted);
        self.traces.clear();
        self.faults.clear();
        self.settle();
        self.touched.clear();

        let wanted: BTreeSet<&Path> = self.wanted.iter().map(PathBuf::as_path).collect();
        self.pending.retain(|path| {
            wanted.contains(path.as_path())
                || path.parent().is_some_and(|folder| wanted.contains(folder))
        });
        if self.pending.is_empty() {
            self.first = None;
            self.last = None;
        }
        if sent.elapsed() >= SET_WAIT {
            let late: Vec<PathBuf> = self
                .wanted
                .iter()
                .zip(&self.traces)
                .filter(|(path, trace)| trace.exists && !old.contains(path))
                .map(|(path, _)| path.clone())
                .collect();
            self.report(late);
        }
    }

    fn settle(&mut self) -> BTreeSet<PathBuf> {
        let mut added = BTreeSet::new();
        self.failed.clear();
        self.unsettled = false;
        for _ in 0..SETTLE_LIMIT {
            let traces: Vec<Trace> = self.wanted.iter().map(|path| trace(path)).collect();
            let folders: BTreeMap<PathBuf, Identity> = traces
                .iter()
                .flat_map(|trace| &trace.spots)
                .map(|spot| (spot.folder.clone(), spot.identity))
                .collect();
            let gone: Vec<PathBuf> = self
                .installed
                .iter()
                .filter(|(folder, identity)| {
                    self.stale.contains(*folder) || folders.get(*folder) != Some(*identity)
                })
                .map(|(folder, _)| folder.clone())
                .collect();
            let settled = traces == self.traces
                && gone.is_empty()
                && folders.keys().all(|folder| {
                    self.installed.contains_key(folder) || self.failed.contains_key(folder)
                });
            self.stale.clear();
            self.traces = traces;
            if settled {
                break;
            }
            for folder in gone {
                let _ = self.backend.unwatch(&folder);
                self.installed.remove(&folder);
            }
            for (folder, identity) in folders {
                if self.installed.contains_key(&folder) || self.failed.contains_key(&folder) {
                    continue;
                }
                match self.backend.watch(&folder, RecursiveMode::NonRecursive) {
                    Ok(()) => {
                        self.installed.insert(folder.clone(), identity);
                        added.insert(folder);
                    }
                    Err(error) if matches!(error.kind, ErrorKind::PathNotFound) => {}
                    Err(error) => {
                        self.failed.insert(folder, explain(&error));
                    }
                }
            }
        }
        self.spots.clear();
        for (index, trace) in self.traces.iter().enumerate() {
            for spot in &trace.spots {
                self.spots
                    .entry(spot.folder.clone())
                    .or_default()
                    .push((index, spot.follow.clone()));
            }
        }
        self.publish();
        added
    }

    fn publish(&self) {
        let mut problems = Vec::new();
        for (path, trace) in self.wanted.iter().zip(&self.traces) {
            for spot in trace.spots.iter().filter(|spot| spot.needed) {
                if !self.installed.contains_key(&spot.folder) {
                    let reason = self
                        .failed
                        .get(&spot.folder)
                        .map_or("no such file or folder", String::as_str);
                    problems.push(unfollowed(path, reason));
                }
            }
        }
        problems.extend(self.faults.iter().cloned());
        *self.problems.lock().unwrap_or_else(PoisonError::into_inner) = problems;
    }
}

pub fn mounts(changed: impl Fn() -> bool + Send + 'static) -> Result<()> {
    let table = PathBuf::from("/proc/self/mountinfo");
    let file = std::fs::File::open(&table).at(&table)?;
    std::thread::Builder::new()
        .name("zestfiles-mounts".into())
        .spawn(move || {
            loop {
                let mut waiting = [PollFd::new(&file, PollFlags::PRI | PollFlags::ERR)];
                match poll(&mut waiting, None) {
                    Err(Errno::INTR) => {}
                    Err(_) => return,
                    Ok(_) if !changed() => return,
                    Ok(_) => {}
                }
            }
        })
        .at(&table)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::{TempDir, tempdir};

    const PATIENCE: Duration = Duration::from_secs(10);
    const CALM: Duration = Duration::from_millis(500);

    struct Follower {
        watcher: Watcher,
        batches: Receiver<Vec<PathBuf>>,
        paths: Vec<PathBuf>,
    }

    impl Follower {
        fn new(paths: &[&Path]) -> Self {
            let (sender, batches) = channel();
            let watcher = Watcher::new(move |batch| {
                let _ = sender.send(batch);
            })
            .unwrap();
            let mut follower = Self {
                watcher,
                batches,
                paths: Vec::new(),
            };
            follower.set(paths);
            follower
        }

        fn set(&mut self, paths: &[&Path]) {
            let paths: Vec<PathBuf> = paths.iter().map(|path| path.to_path_buf()).collect();
            let started = Instant::now();
            self.watcher.set(&paths);
            if let Some(done) = self.watcher.waiting.take() {
                done.recv_timeout(PATIENCE).unwrap();
            }
            let reports_new = started.elapsed() >= SET_WAIT
                && paths.iter().any(|path| !self.paths.contains(path));
            self.paths = paths;
            if reports_new {
                self.rest();
            }
        }

        fn expect(&self, path: &Path) -> BTreeSet<PathBuf> {
            let started = Instant::now();
            let mut seen = BTreeSet::new();
            while !seen.contains(path) {
                let left = PATIENCE.saturating_sub(started.elapsed());
                match self.batches.recv_timeout(left) {
                    Ok(batch) => seen.extend(batch),
                    Err(_) => panic!("{} was not reported, only {seen:?}", path.display()),
                }
            }
            seen
        }

        fn rest(&self) -> BTreeSet<PathBuf> {
            let mut seen = BTreeSet::new();
            while let Ok(batch) = self.batches.recv_timeout(CALM) {
                seen.extend(batch);
            }
            seen
        }

        fn expect_only(&self, path: &Path) {
            let mut seen = self.expect(path);
            seen.extend(self.rest());
            assert_eq!(seen, BTreeSet::from([path.to_path_buf()]));
        }

        fn silent(&self) {
            assert_eq!(self.rest(), BTreeSet::new());
        }
    }

    fn folder() -> (TempDir, PathBuf) {
        let folder = tempdir().unwrap();
        let path = folder.path().to_path_buf();
        (folder, path)
    }

    fn written_by_another_program(file: &Path, text: &str) {
        let status = std::process::Command::new("sh")
            .args(["-c", "printf %s \"$1\" > \"$2\"", "sh", text])
            .arg(file)
            .status()
            .unwrap();
        assert!(status.success());
    }

    fn replace(file: &Path, text: &str) {
        let temporary = file.with_extension("new");
        fs::write(&temporary, text).unwrap();
        fs::rename(&temporary, file).unwrap();
    }

    #[test]
    fn a_folder_reports_what_happens_to_its_entries() {
        let (_guard, root) = folder();
        let follower = Follower::new(&[&root]);
        let file = root.join("a file\n.txt");
        fs::write(&file, "1").unwrap();
        follower.expect_only(&file);
        fs::write(&file, "2").unwrap();
        follower.expect_only(&file);
        fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
        follower.expect_only(&file);
        let moved = root.join("moved");
        fs::rename(&file, &moved).unwrap();
        let mut seen = follower.expect(&moved);
        seen.extend(follower.rest());
        assert_eq!(seen, BTreeSet::from([file, moved.clone()]));
        fs::remove_file(&moved).unwrap();
        follower.expect_only(&moved);
        let sub = root.join("sub");
        fs::create_dir(&sub).unwrap();
        follower.expect_only(&sub);
        assert_eq!(follower.watcher.problems(), Vec::<String>::new());
    }

    #[test]
    fn names_that_are_not_utf8_are_reported() {
        let (_guard, root) = folder();
        let follower = Follower::new(&[&root]);
        let file = root.join(std::ffi::OsStr::from_bytes(b"-\xff\xfe"));
        fs::write(&file, "").unwrap();
        follower.expect_only(&file);
    }

    #[test]
    fn folders_are_not_followed_below_the_first_level() {
        let (_guard, root) = folder();
        fs::create_dir(root.join("sub")).unwrap();
        fs::write(root.join("sub/file"), "1").unwrap();
        let follower = Follower::new(&[&root]);
        fs::write(root.join("sub/file"), "2").unwrap();
        fs::write(root.join("sub/other"), "2").unwrap();
        follower.silent();
    }

    #[test]
    fn reading_is_not_a_change() {
        let (_guard, root) = folder();
        let file = root.join("file");
        written_by_another_program(&file, "1");
        let follower = Follower::new(&[&root, &file]);
        for _ in 0..5 {
            fs::read(&file).unwrap();
            fs::read_dir(&root).unwrap().count();
        }
        follower.silent();
    }

    #[test]
    fn changes_are_collected_for_a_moment_but_never_for_long() {
        let first = Instant::now();
        let after = |millis| Duration::from_millis(millis);
        let wait = |last| told_at(first, first + last) - first;
        assert!((after(50)..after(300)).contains(&wait(after(0))));
        assert!(wait(after(100)) > wait(after(0)));
        assert!(wait(after(60_000)) < after(3_000));
    }

    #[test]
    fn many_changes_arrive_in_few_batches_without_repeats() {
        let (_guard, root) = folder();
        let follower = Follower::new(&[&root]);
        let mut expected = BTreeSet::new();
        for index in 0..300 {
            let file = root.join(format!("file {index}"));
            fs::write(&file, "1").unwrap();
            fs::write(&file, "2").unwrap();
            expected.insert(file);
        }
        let mut seen = BTreeSet::new();
        let mut batches = 0;
        while seen.len() < expected.len() {
            let batch = follower.batches.recv_timeout(PATIENCE).unwrap();
            let unique: BTreeSet<PathBuf> = batch.iter().cloned().collect();
            assert_eq!(unique.len(), batch.len());
            seen.extend(unique);
            batches += 1;
        }
        assert_eq!(seen, expected);
        assert!(batches < 40, "{batches} batches");
    }

    #[test]
    fn constant_change_is_still_reported() {
        let (_guard, root) = folder();
        let follower = Follower::new(&[&root]);
        let file = root.join("log");
        let halt = Arc::new(AtomicBool::new(false));
        let stop = halt.clone();
        let target = file.clone();
        let writer = thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                fs::write(&target, "x").unwrap();
                thread::sleep(Duration::from_millis(15));
            }
        });
        let batches: Vec<_> = (0..3)
            .map(|_| follower.batches.recv_timeout(PATIENCE))
            .collect();
        halt.store(true, Ordering::Relaxed);
        writer.join().unwrap();
        for batch in batches {
            assert_eq!(batch.unwrap(), std::slice::from_ref(&file));
        }
    }

    #[test]
    fn a_file_reports_only_itself() {
        let (_guard, root) = folder();
        let file = root.join("config.toml");
        written_by_another_program(&file, "1");
        let follower = Follower::new(&[&file]);
        fs::write(root.join("other"), "1").unwrap();
        fs::remove_file(root.join("other")).unwrap();
        follower.silent();
        fs::write(&file, "2").unwrap();
        follower.expect_only(&file);
    }

    #[test]
    fn a_file_survives_repeated_atomic_replaces() {
        let (_guard, root) = folder();
        let file = root.join("config.toml");
        fs::write(&file, "0").unwrap();
        let follower = Follower::new(&[&file]);
        for round in 0..4 {
            replace(&file, &format!("{round}"));
            follower.expect_only(&file);
        }
        fs::write(&file, "in place").unwrap();
        follower.expect_only(&file);
    }

    #[test]
    fn a_file_survives_delete_and_create() {
        let (_guard, root) = folder();
        let file = root.join("config.toml");
        fs::write(&file, "0").unwrap();
        let follower = Follower::new(&[&file]);
        for _ in 0..3 {
            fs::remove_file(&file).unwrap();
            follower.expect_only(&file);
            fs::write(&file, "1").unwrap();
            follower.expect_only(&file);
        }
        fs::rename(&file, root.join("away")).unwrap();
        follower.expect_only(&file);
        fs::write(root.join("away"), "2").unwrap();
        follower.silent();
    }

    #[test]
    fn a_link_reports_changes_to_its_target() {
        let (_guard, root) = folder();
        let (_other, dotfiles) = folder();
        let target = dotfiles.join("config.toml");
        fs::write(&target, "0").unwrap();
        let link = root.join("config.toml");
        symlink(&target, &link).unwrap();
        let follower = Follower::new(&[&link]);
        fs::write(&target, "1").unwrap();
        follower.expect_only(&link);
        for round in 0..3 {
            replace(&target, &format!("{round}"));
            follower.expect_only(&link);
        }
        fs::write(dotfiles.join("other"), "").unwrap();
        fs::write(root.join("other"), "").unwrap();
        follower.silent();
        fs::remove_file(&target).unwrap();
        follower.expect_only(&link);
        fs::write(&target, "back").unwrap();
        follower.expect_only(&link);
    }

    #[test]
    fn a_link_that_points_elsewhere_is_followed_to_the_new_target() {
        let (_guard, root) = folder();
        let first = root.join("first/config");
        let second = root.join("second/config");
        for file in [&first, &second] {
            fs::create_dir(file.parent().unwrap()).unwrap();
            fs::write(file, "0").unwrap();
        }
        fs::create_dir(root.join("home")).unwrap();
        let link = root.join("home/config");
        symlink("../first/config", &link).unwrap();
        let follower = Follower::new(&[&link]);
        symlink("../second/config", root.join("home/next")).unwrap();
        fs::rename(root.join("home/next"), &link).unwrap();
        follower.expect_only(&link);
        fs::write(&first, "1").unwrap();
        follower.silent();
        fs::write(&second, "1").unwrap();
        follower.expect_only(&link);
    }

    #[test]
    fn a_file_below_a_linked_folder_is_followed() {
        let (_guard, root) = folder();
        fs::create_dir(root.join("real")).unwrap();
        fs::write(root.join("real/file"), "0").unwrap();
        symlink("real", root.join("linked")).unwrap();
        let file = root.join("linked/file");
        let linked = root.join("linked");
        let follower = Follower::new(&[&file, &linked]);
        replace(&root.join("real/file"), "1");
        let mut seen = follower.expect(&file);
        seen.extend(follower.rest());
        assert_eq!(seen, BTreeSet::from([file, linked.join("file.new")]));
        fs::write(root.join("real/new"), "").unwrap();
        follower.expect_only(&linked.join("new"));
    }

    #[test]
    fn the_same_folder_under_two_names_reports_both() {
        let (_guard, root) = folder();
        let real = root.join("real");
        let linked = root.join("linked");
        fs::create_dir(&real).unwrap();
        symlink("real", &linked).unwrap();
        let follower = Follower::new(&[&real, &linked]);
        fs::write(real.join("x"), "").unwrap();
        let mut seen = follower.expect(&linked.join("x"));
        seen.extend(follower.rest());
        assert_eq!(seen, BTreeSet::from([real.join("x"), linked.join("x")]));
    }

    #[test]
    fn a_missing_file_is_reported_when_it_appears() {
        let (_guard, root) = folder();
        let file = root.join("a/b/c/config.toml");
        let follower = Follower::new(&[&file]);
        assert_eq!(follower.watcher.problems(), Vec::<String>::new());
        fs::write(root.join("unrelated"), "").unwrap();
        fs::create_dir(root.join("a")).unwrap();
        follower.silent();
        fs::create_dir_all(root.join("a/b/c")).unwrap();
        fs::write(&file, "1").unwrap();
        follower.expect_only(&file);
        replace(&file, "2");
        follower.expect_only(&file);
        fs::remove_dir_all(root.join("a")).unwrap();
        follower.expect_only(&file);
        fs::create_dir_all(root.join("a/b/c")).unwrap();
        fs::write(&file, "3").unwrap();
        follower.expect_only(&file);
    }

    #[test]
    fn a_missing_link_target_is_reported_when_it_appears() {
        let (_guard, root) = folder();
        let link = root.join("link");
        symlink("later/target", &link).unwrap();
        let follower = Follower::new(&[&link]);
        fs::create_dir(root.join("later")).unwrap();
        fs::write(root.join("later/target"), "").unwrap();
        follower.expect_only(&link);
    }

    #[test]
    fn a_deleted_folder_is_reported_and_followed_when_it_returns() {
        let (_guard, root) = folder();
        let sub = root.join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("file"), "").unwrap();
        let follower = Follower::new(&[&sub]);
        for _ in 0..3 {
            fs::remove_dir_all(&sub).unwrap();
            assert!(follower.expect(&sub).contains(&sub));
            follower.rest();
            fs::create_dir(&sub).unwrap();
            follower.expect_only(&sub);
            fs::write(sub.join("file"), "").unwrap();
            follower.expect_only(&sub.join("file"));
        }
    }

    #[test]
    fn a_folder_replaced_at_once_is_followed_again() {
        let (_guard, root) = folder();
        let sub = root.join("sub");
        for _ in 0..3 {
            fs::create_dir_all(&sub).unwrap();
            let follower = Follower::new(&[&sub]);
            fs::remove_dir(&sub).unwrap();
            fs::create_dir(&sub).unwrap();
            follower.expect_only(&sub);
            fs::write(sub.join("file"), "").unwrap();
            follower.expect_only(&sub.join("file"));
            fs::remove_dir_all(&sub).unwrap();
        }
    }

    #[test]
    fn a_renamed_folder_is_reported_and_no_longer_followed() {
        let (_guard, root) = folder();
        let sub = root.join("sub");
        let away = root.join("away");
        fs::create_dir(&sub).unwrap();
        let follower = Follower::new(&[&sub]);
        fs::rename(&sub, &away).unwrap();
        follower.expect_only(&sub);
        fs::write(away.join("file"), "").unwrap();
        follower.silent();
        fs::rename(&away, &sub).unwrap();
        follower.expect_only(&sub);
        fs::write(sub.join("second"), "").unwrap();
        follower.expect_only(&sub.join("second"));
    }

    #[test]
    fn a_renamed_parent_makes_the_folder_disappear() {
        let (_guard, root) = folder();
        let sub = root.join("parent/sub");
        fs::create_dir_all(&sub).unwrap();
        let follower = Follower::new(&[&sub]);
        fs::rename(root.join("parent"), root.join("away")).unwrap();
        follower.expect_only(&sub);
        fs::rename(root.join("away"), root.join("parent")).unwrap();
        follower.expect_only(&sub);
    }

    #[test]
    fn a_new_set_ends_the_old_reports() {
        let (_guard, root) = folder();
        let (old, new) = (root.join("old"), root.join("new"));
        fs::create_dir(&old).unwrap();
        fs::create_dir(&new).unwrap();
        let mut follower = Follower::new(&[&old]);
        fs::write(old.join("pending"), "").unwrap();
        follower.set(&[&new]);
        fs::write(old.join("later"), "").unwrap();
        follower.silent();
        fs::write(new.join("file"), "").unwrap();
        follower.expect_only(&new.join("file"));
        follower.set(&[]);
        fs::write(new.join("file"), "").unwrap();
        follower.silent();
        follower.set(&[&old, &new, &old]);
        fs::write(old.join("again"), "").unwrap();
        follower.expect_only(&old.join("again"));
    }

    #[test]
    fn setting_the_same_paths_again_loses_nothing() {
        let (_guard, root) = folder();
        let mut follower = Follower::new(&[&root]);
        let file = root.join("file");
        fs::write(&file, "").unwrap();
        follower.expect(&file);
        for index in 0..20 {
            let file = root.join(format!("{index}"));
            fs::write(&file, "").unwrap();
            follower.set(&[&root]);
            follower.expect(&file);
        }
        follower.rest();
        follower.set(&[&root]);
        follower.silent();
    }

    #[test]
    fn a_file_and_its_folder_can_be_followed_together() {
        let (_guard, root) = folder();
        let file = root.join("file");
        fs::write(&file, "").unwrap();
        let mut follower = Follower::new(&[&root, &file]);
        replace(&file, "1");
        let mut seen = follower.expect(&file);
        seen.extend(follower.rest());
        assert_eq!(seen, BTreeSet::from([file.clone(), root.join("file.new")]));
        follower.set(&[&file]);
        fs::write(root.join("other"), "").unwrap();
        follower.silent();
        fs::write(&file, "2").unwrap();
        follower.expect_only(&file);
    }

    #[test]
    fn dropping_the_watcher_ends_its_thread() {
        let (_guard, root) = folder();
        let Follower {
            watcher, batches, ..
        } = Follower::new(&[&root]);
        fs::write(root.join("file"), "").unwrap();
        drop(watcher);
        assert_eq!(
            batches.recv_timeout(PATIENCE),
            Err(RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_blocked_callback_blocks_neither_set_nor_drop() {
        let (_guard, root) = folder();
        let (release, gate) = channel::<()>();
        let (sender, batches) = channel();
        let mut watcher = Watcher::new(move |batch| {
            let _ = sender.send(batch);
            let _ = gate.recv();
        })
        .unwrap();
        watcher.set(std::slice::from_ref(&root));
        fs::write(root.join("file"), "").unwrap();
        batches.recv_timeout(PATIENCE).unwrap();
        let started = Instant::now();
        for _ in 0..20 {
            watcher.set(&[]);
        }
        drop(watcher);
        assert!(started.elapsed() < Duration::from_secs(3));
        drop(release);
        assert_eq!(
            batches.recv_timeout(PATIENCE),
            Err(RecvTimeoutError::Disconnected)
        );
    }

    #[test]
    fn a_folder_that_was_set_late_is_reported_once() {
        let (_guard, root) = folder();
        let (sub, next) = (root.join("sub"), root.join("next"));
        fs::create_dir(&sub).unwrap();
        fs::create_dir(&next).unwrap();
        let (release, gate) = channel::<()>();
        let (sender, batches) = channel();
        let mut watcher = Watcher::new(move |batch| {
            let _ = sender.send(batch);
            let _ = gate.recv();
        })
        .unwrap();
        watcher.set(std::slice::from_ref(&sub));
        fs::write(sub.join("file"), "").unwrap();
        batches.recv_timeout(PATIENCE).unwrap();
        watcher.set(std::slice::from_ref(&next));
        release.send(()).unwrap();
        assert_eq!(batches.recv_timeout(PATIENCE).unwrap(), [next]);
        drop(release);
        assert!(batches.recv_timeout(CALM).is_err());
    }

    #[test]
    fn unreadable_folders_are_a_problem_until_they_open() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        let (_guard, root) = folder();
        let closed = root.join("closed");
        fs::create_dir(&closed).unwrap();
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o000)).unwrap();
        let below = closed.join("file");
        let follower = Follower::new(&[&closed, &below]);
        let problems = follower.watcher.problems();
        assert_eq!(
            problems,
            [
                format!(
                    "{}: changes are not followed, permission denied",
                    closed.display()
                ),
                format!(
                    "{}: changes are not followed, permission denied",
                    below.display()
                ),
            ]
        );
        fs::set_permissions(&closed, fs::Permissions::from_mode(0o700)).unwrap();
        follower.expect(&closed);
        assert_eq!(follower.watcher.problems(), Vec::<String>::new());
        fs::write(&below, "").unwrap();
        follower.expect(&below);
    }

    #[test]
    fn a_used_up_limit_is_told_apart_from_other_problems() {
        let (_guard, root) = folder();
        let closed = root.join("closed");
        let watcher = Watcher::new(|_| {}).unwrap();
        let problems = |reasons: &[notify::Error]| {
            *watcher.problems.lock().unwrap() = reasons
                .iter()
                .map(|reason| unfollowed(&closed, &explain(reason)))
                .collect();
            watcher.is_full()
        };
        let denied = || io::Error::from(io::ErrorKind::PermissionDenied);
        let full = || io::Error::from_raw_os_error(libc::ENOSPC);
        assert_eq!(problems(&[]), None);
        assert_eq!(problems(&[notify::Error::io(denied())]), None);
        for error in [
            notify::Error::new(ErrorKind::MaxFilesWatch),
            notify::Error::io(full()),
        ] {
            let text = problems(&[notify::Error::io(denied()), error]).unwrap();
            assert!(text.starts_with("Changes are not followed: the limit"));
        }
    }

    #[test]
    fn link_loops_and_odd_paths_are_harmless() {
        let (_guard, root) = folder();
        symlink("b", root.join("a")).unwrap();
        symlink("a", root.join("b")).unwrap();
        fs::write(root.join("plain"), "").unwrap();
        let looped = root.join("a");
        let below = root.join("plain/below");
        let follower = Follower::new(&[&looped, &below, Path::new(""), Path::new("/")]);
        fs::remove_file(root.join("b")).unwrap();
        fs::write(root.join("b"), "").unwrap();
        follower.expect(&looped);
        fs::remove_file(root.join("plain")).unwrap();
        fs::create_dir(root.join("plain")).unwrap();
        fs::write(&below, "").unwrap();
        follower.expect(&below);
    }

    #[test]
    fn tracing_resolves_dots_and_links() {
        let (_guard, root) = folder();
        let root = fs::canonicalize(root).unwrap();
        fs::create_dir_all(root.join("deep/er")).unwrap();
        fs::write(root.join("deep/file"), "").unwrap();
        symlink("deep/er", root.join("link")).unwrap();
        let found = trace(&root.join("link/../file"));
        assert!(found.exists);
        assert_eq!(
            found.spots,
            [
                Spot::new(&root, Follow::Entry("link".into()), false),
                Spot::new(&root.join("deep"), Follow::File("file".into()), true),
            ]
        );
        let missing = trace(&root.join("deep/none/below"));
        assert!(!missing.exists);
        assert_eq!(
            missing.spots,
            [Spot::new(
                &root.join("deep"),
                Follow::Entry("none".into()),
                true
            )]
        );
        assert_eq!(trace(Path::new("/")).spots.len(), 1);
    }

    #[test]
    fn errors_are_explained_in_plain_words() {
        for (kind, text) in [
            (ErrorKind::MaxFilesWatch, "max_user_watches"),
            (
                ErrorKind::Io(io::Error::from_raw_os_error(libc::ENOSPC)),
                "max_user_watches",
            ),
            (
                ErrorKind::Io(io::Error::from_raw_os_error(libc::EMFILE)),
                "max_user_instances",
            ),
            (
                ErrorKind::Io(io::Error::from_raw_os_error(libc::EACCES)),
                "permission denied",
            ),
            (ErrorKind::PathNotFound, "no such file"),
            (ErrorKind::Generic("text".into()), "text"),
            (ErrorKind::WatchNotFound, "refused"),
        ] {
            let message = explain(&notify::Error::new(kind));
            assert!(message.contains(text), "{message}");
        }
    }
}
