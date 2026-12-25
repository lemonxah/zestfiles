use crate::archives::{bundle, pack};
use crate::chooser::{mode, saving, types};
use crate::fence::{Fence, Verdict};
use crate::search::machine;
use crate::support::{PATIENCE, Screen, plain, write};
use iced::keyboard::Modifiers;
use iced::mouse::Button;
use iced::{Point, Rectangle};
use iced_test::selector::Candidate;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use zestfiles::app::dialog::{Confirm, Dialog};
use zestfiles::app::effect::{Effect, JobSpec};
use zestfiles::app::finder::FinderMessage;
use zestfiles::app::folders::FolderMessage;
use zestfiles::app::menu::{Level, MenuEntry};
use zestfiles::app::message::{
    DragMessage, DropAction, JobMessage, Loaded, Message, OpenIn, PaneId, PaneMessage, SidebarItem,
    SidebarMessage, TabMessage,
};
use zestfiles::app::pane::{Pane, Status};
use zestfiles::app::{Start, ids};
use zestfiles_core::Entry;
use zestfiles_core::archive::Format;
use zestfiles_core::chooser::{Mode, Request};
use zestfiles_core::config::{self, Config, ViewMode};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::places;
use zestfiles_core::places::path_to_uri;
use zestfiles_core::search::{Query, SavedSearch, Scope};
use zestfiles_core::session::Session;
use zestfiles_core::view::{GroupKey, SortKey};

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit.max(1) as u64) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    fn within(&mut self, limit: f32) -> f32 {
        self.below(10_000) as f32 / 10_000.0 * limit
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Renames,
    Saves,
    Settings,
}

fn line(effect: &Effect) -> Option<Line> {
    match effect {
        Effect::Rename { .. } => Some(Line::Renames),
        Effect::SaveBookmarks(..)
        | Effect::SaveSession(_)
        | Effect::LoadSearches
        | Effect::ChangeSearches(_)
        | Effect::LoadPlaces => Some(Line::Saves),
        Effect::SaveConfig(_) | Effect::LoadConfig => Some(Line::Settings),
        _ => None,
    }
}

type Trace = BTreeMap<PathBuf, (u64, u64, i64, i64, i64)>;

fn trace(folder: &Path) -> Trace {
    let items = fs::read_dir(folder).into_iter().flatten().flatten();
    items
        .map(|item| item.path())
        .chain([folder.to_path_buf()])
        .filter_map(|path| {
            let own = path != folder;
            let known = if own {
                fs::symlink_metadata(&path).ok()?
            } else {
                fs::metadata(&path).ok()?
            };
            let mark = (
                known.ino(),
                if own { known.size() } else { 0 },
                if own { known.mtime_nsec() } else { 0 },
                if own { known.ctime_nsec() } else { 0 },
                if own { known.mtime() } else { 0 },
            );
            Some((path, mark))
        })
        .collect()
}

struct Letters {
    line: Option<Line>,
    job: Option<u64>,
    messages: VecDeque<Message>,
}

struct Walk {
    screen: Screen,
    fence: Fence,
    left: bool,
    random: Random,
    effects: Vec<Effect>,
    mail: Vec<Letters>,
    wanted: Vec<PathBuf>,
    watched: BTreeMap<PathBuf, Trace>,
    menu: Option<(Option<u64>, HashSet<PathBuf>)>,
    also: HashSet<PathBuf>,
    name: String,
    last: Option<Effect>,
    steps: Vec<String>,
}

impl Drop for Walk {
    fn drop(&mut self) {
        unlock(self.screen.folder.path());
        if std::thread::panicking() {
            let mut text = format!("the walk {} failed after\n", self.name);
            let from = self.steps.len().saturating_sub(80);
            for step in &self.steps[from..] {
                let _ = writeln!(text, "  {step}");
            }
            eprintln!("{text}");
        }
    }
}

const NAMES: [&str; 10] = [
    "a.txt", "b.txt", "c", "d", ".hid", "e.md", "report", "f.txt", "g", "one",
];

const KEYS: [&str; 52] = [
    "up",
    "down",
    "left",
    "right",
    "home",
    "end",
    "pageup",
    "pagedown",
    "enter",
    "enter",
    "escape",
    "escape",
    "tab",
    "shift+tab",
    "space",
    "delete",
    "shift+delete",
    "backspace",
    "f2",
    "f3",
    "f5",
    "f6",
    "f8",
    "shift+f8",
    "f10",
    "menu",
    "ctrl+a",
    "ctrl+c",
    "ctrl+x",
    "ctrl+v",
    "ctrl+z",
    "ctrl+shift+z",
    "ctrl+h",
    "ctrl+f",
    "ctrl+l",
    "ctrl+t",
    "ctrl+w",
    "ctrl+shift+t",
    "ctrl+tab",
    "alt+left",
    "alt+right",
    "alt+up",
    "ctrl+n",
    "shift+down",
    "shift+up",
    "ctrl+space",
    "ctrl+down",
    "shift+end",
    "ctrl+i",
    "ctrl+shift+n",
    "ctrl+d",
    "ctrl+1",
];

fn files(home: &Path) {
    machine(home);
    bundle(home, "bundle.zip", None);
    let tree = home.parent().unwrap().join("outer");
    write(tree.join("in/plain.txt"), "plain");
    fs::copy(home.join("bundle.zip"), tree.join("inner.zip")).unwrap();
    pack(
        &[tree.join("in"), tree.join("inner.zip")],
        &home.join("nested.zip"),
        Format::Zip,
        None,
    );
    write(home.join("one/a.txt"), "aaaa");
    write(home.join("one/deep/x.txt"), "x");
    write(home.join("one/deep/y.txt"), "yy");
    write(home.join("two/b.txt"), "b");
    write(home.join("locked/kept.txt"), "kept");
    write(home.join("many/first.txt"), "first");
    for number in 0..120 {
        write(home.join(format!("many/file {number}.txt")), "");
    }
    symlink(home.join("one"), home.join("link")).unwrap();
    fs::set_permissions(home.join("locked"), fs::Permissions::from_mode(0o555)).unwrap();
}

fn unlock(folder: &Path) {
    let _ = fs::set_permissions(folder, fs::Permissions::from_mode(0o755));
    for item in fs::read_dir(folder).into_iter().flatten().flatten() {
        if item.file_type().is_ok_and(|kind| kind.is_dir()) {
            unlock(&item.path());
        }
    }
}

const PLACES: [&str; 11] = [
    "folder",
    "levels",
    "recent",
    "tag",
    "trash",
    "archive",
    "nested archive",
    "search",
    "saved search",
    "read-only folder",
    "many files",
];

const CHOOSERS: [&str; 3] = ["open", "save", "folder"];

fn settings(random: &mut Random) -> Config {
    let mut config = plain();
    config.view.mode = *random.pick(&[ViewMode::Icons, ViewMode::Compact, ViewMode::Details]);
    config.interface.tree = random.chance(40);
    config.interface.preview = random.chance(40);
    config.view.show_hidden = random.chance(30);
    config.view.git_status = false;
    config.view.thumbnails = random.chance(30);
    config.behaviour.confirm_trash = random.chance(50);
    config.behaviour.confirm_delete = random.chance(70);
    config.appearance.font_size = *random.pick(&[11.0, 14.0, 14.0, 20.0]);
    config
}

fn request(kind: &str) -> Request {
    match kind {
        "open" => Request {
            filters: types(),
            multiple: true,
            ..mode(Mode::Open)
        },
        "save" => saving("a.txt"),
        _ => mode(Mode::Folder),
    }
}

fn check_selection(pane: &Pane) {
    assert_eq!(
        pane.every_selected().len(),
        pane.selection.len(),
        "files are selected that are not shown in {:?}: {:?}",
        pane.location(),
        pane.selection
    );
}

impl Walk {
    fn start(seed: u64) -> Self {
        let mut random = Random(seed);
        let place = seed as usize % (PLACES.len() + CHOOSERS.len());
        let chooser = place.checked_sub(PLACES.len()).map(|at| CHOOSERS[at]);
        let mut config = settings(&mut random);
        if PLACES.get(place) == Some(&"levels") {
            config.view.mode = ViewMode::Details;
        }
        let mut screen = Screen::start(config, Session::default(), files, |_| Start {
            choose: chooser.map(|kind| Box::new(request(kind))),
            ..Start::default()
        });
        for name in ["alpha.txt", "one/a.txt", "two/b.txt"] {
            let path = screen.path(name);
            places::add_recent(&screen.app.env.recent_file, &path, "text/plain").unwrap();
        }
        let _ = xattr::set(screen.path("beta.txt"), "user.xdg.tags", b"red");
        for name in ["gone.txt", "Pictures"] {
            let path = screen.path(name);
            if name.ends_with(".txt") {
                write(&path, "gone");
            }
            screen.app.start_job(JobSpec::Trash(vec![path]));
        }
        screen.pump();
        screen.settle();
        screen.performed.clear();
        screen.by_hand = true;
        screen.hold_back(|effect| {
            !matches!(
                effect,
                Effect::Focus(_)
                    | Effect::SelectText(..)
                    | Effect::FocusNext(_)
                    | Effect::FocusArea(_)
                    | Effect::FocusBar(_)
                    | Effect::OfferFocus(_)
                    | Effect::UnlessTyping(_)
                    | Effect::Scroll(..)
                    | Effect::ScrollTo(..)
                    | Effect::ScrollBy(..)
                    | Effect::Locate { .. }
                    | Effect::StartDrag(_)
                    | Effect::AcceptDrop(_)
                    | Effect::Window { .. }
                    | Effect::Exit
            )
        });
        let fence = Fence::new(&screen.app.env, screen.folder.path());
        let mut walk = Self {
            screen,
            fence,
            left: false,
            random,
            effects: Vec::new(),
            mail: Vec::new(),
            wanted: Vec::new(),
            watched: BTreeMap::new(),
            menu: None,
            also: HashSet::new(),
            name: format!("{seed} ({})", chooser.unwrap_or_else(|| PLACES[place])),
            last: None,
            steps: Vec::new(),
        };
        walk.send(Message::Command(Command::Reload));
        if let Some(place) = PLACES.get(place) {
            walk.open(place);
        }
        walk.rest();
        walk
    }

    fn open(&mut self, place: &str) {
        let home = self.screen.home();
        let archive = |file: PathBuf| Location::Archive {
            file,
            inside: PathBuf::new(),
        };
        let location = match place {
            "recent" => Location::Recent,
            "tag" => Location::Tag("red".into()),
            "trash" => Location::Trash,
            "archive" => archive(home.join("bundle.zip")),
            "nested archive" => archive(home.join("nested.zip")),
            "read-only folder" => Location::Path(home.join("locked")),
            "many files" => Location::Path(home.join("many")),
            _ => Location::Path(home.clone()),
        };
        self.send(Message::Go(OpenIn::Here, location));
        self.rest();
        let id = self.screen.app.pane().id;
        match place {
            "levels" => {
                for folder in ["one", "one/deep", "two"] {
                    let folder = home.join(folder);
                    self.send(Message::Pane(id, PaneMessage::ToggleFolder(folder)));
                    self.rest();
                }
            }
            "nested archive" => {
                let inner = self.screen.app.pane().entries.iter();
                let inner = inner
                    .filter(|entry| entry.name == "inner.zip")
                    .map(|entry| entry.path.clone())
                    .collect();
                self.send(Message::OpenPaths(inner));
            }
            "search" => {
                self.send(Message::Command(Command::Search));
                let query = Query {
                    text: "t".into(),
                    recursive: true,
                    ..Query::default()
                };
                self.send(Message::Pane(
                    id,
                    PaneMessage::SearchEdited(Box::new(query)),
                ));
            }
            "saved search" => {
                let search = SavedSearch {
                    name: "all".into(),
                    scope: Scope::Home,
                    text: "a".into(),
                    subfolders: true,
                    ..SavedSearch::default()
                };
                self.send(Message::Sidebar(SidebarMessage::Open(
                    OpenIn::Here,
                    SidebarItem::Search(Box::new(search)),
                )));
            }
            _ => {}
        }
    }

    fn send(&mut self, message: Message) {
        self.screen.dispatch(message);
        self.come_back();
        self.gather(None);
    }

    fn come_back(&mut self) {
        let away: Vec<PaneId> = self
            .screen
            .app
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter(|pane| !self.fence.may_show(pane.location()))
            .map(|pane| pane.id)
            .collect();
        for pane in away {
            let home = Location::Path(self.screen.home());
            self.screen.app.navigate(pane, home);
            self.screen.settle();
        }
    }

    fn blocked(&self) -> usize {
        let asks = |message: &Message| {
            matches!(
                message,
                Message::Job(
                    _,
                    JobMessage::Conflict(_) | JobMessage::Failed { .. } | JobMessage::Question(_)
                )
            )
        };
        let asking: HashSet<u64> = self
            .mail
            .iter()
            .filter(|letters| letters.messages.iter().any(asks))
            .filter_map(|letters| letters.job)
            .collect();
        let waiting = self.screen.app.jobs.iter();
        let waiting = waiting
            .filter(|job| job.waiting || job.paused || job.queued)
            .filter(|job| !asking.contains(&job.id));
        asking.len() + waiting.count()
    }

    fn collect(&mut self) {
        for mut effect in std::mem::take(&mut self.screen.held) {
            let watch = match &mut effect {
                Effect::Watch(paths) => Some(std::mem::take(paths)),
                Effect::List { watch, .. } => Some(std::mem::take(watch)),
                Effect::Branch { watch, .. } => watch.take(),
                _ => None,
            };
            self.wanted = watch.unwrap_or(std::mem::take(&mut self.wanted));
            self.effects.push(effect);
        }
    }

    fn gather(&mut self, line: Option<Line>) {
        self.collect();
        let started = Instant::now();
        let mut fresh = Letters {
            line,
            job: None,
            messages: VecDeque::new(),
        };
        loop {
            let running = self.screen.runtime.pending();
            while let Ok(message) = self.screen.receiver.try_recv() {
                let Message::Job(id, _) = &message else {
                    fresh.messages.push_back(message);
                    continue;
                };
                let id = *id;
                match self.mail.iter_mut().find(|known| known.job == Some(id)) {
                    Some(known) => known.messages.push_back(message),
                    None => self.mail.push(Letters {
                        line: None,
                        job: Some(id),
                        messages: VecDeque::from([message]),
                    }),
                }
            }
            if running <= self.blocked() {
                break;
            }
            assert!(
                started.elapsed() < PATIENCE,
                "{running} effects do not end, {} wait, the last is {:?}, the tasks are {:?}",
                self.blocked(),
                self.last,
                self.screen
                    .app
                    .jobs
                    .iter()
                    .map(|job| (job.id, &job.spec, job.waiting, job.paused, job.queued))
                    .collect::<Vec<_>>()
            );
            std::thread::sleep(Duration::from_micros(200));
        }
        if !fresh.messages.is_empty() {
            self.mail.push(fresh);
        }
        self.notice();
    }

    fn follow(&mut self, paths: Vec<PathBuf>) {
        self.notice();
        let mut known = std::mem::take(&mut self.watched);
        self.watched = paths
            .into_iter()
            .filter(|path| self.fence.holds(path))
            .map(|path| {
                let seen = known.remove(&path).unwrap_or_else(|| trace(&path));
                (path, seen)
            })
            .collect();
    }

    fn notice(&mut self) {
        let mut changed = BTreeSet::new();
        for (folder, seen) in &mut self.watched {
            let now = trace(folder);
            if now != *seen {
                let differs = |path: &&PathBuf| now.get(*path) != seen.get(*path);
                changed.extend(now.keys().chain(seen.keys()).filter(differs).cloned());
                *seen = now;
            }
        }
        if !changed.is_empty() {
            let changed = Message::Loaded(Loaded::Changed(changed.into_iter().collect()));
            self.mail.push(Letters {
                line: None,
                job: None,
                messages: VecDeque::from([changed]),
            });
        }
    }

    fn run_one(&mut self) {
        let mut at = self.random.below(self.effects.len());
        if let Some(wanted) = line(&self.effects[at]) {
            let first = |effect: &Effect| line(effect) == Some(wanted);
            at = self.effects.iter().position(first).unwrap();
        }
        let mut effect = self.effects.remove(at);
        match self.fence.verdict(&effect) {
            Verdict::Run => {}
            Verdict::Skip => return,
            Verdict::Outside => {
                self.left = true;
                return;
            }
        }
        if matches!(
            effect,
            Effect::Watch(_) | Effect::List { .. } | Effect::Branch { .. }
        ) {
            self.follow(self.wanted.clone());
        }
        if let Effect::Search { delay, .. } = &mut effect {
            *delay = Duration::ZERO;
        }
        if matches!(effect, Effect::Watch(_)) {
            return;
        }
        let line = line(&effect);
        self.last = Some(effect.clone());
        self.screen.runtime.run(effect);
        self.gather(line);
    }

    fn deliver_one(&mut self) {
        let mut at = self.random.below(self.mail.len());
        if let Some(wanted) = self.mail[at].line {
            let first = |letters: &Letters| letters.line == Some(wanted);
            at = self.mail.iter().position(first).unwrap();
        }
        let message = self.mail[at].messages.pop_front();
        if self.mail[at].messages.is_empty() {
            self.mail.remove(at);
        }
        if let Some(message) = message {
            let count = self.destroying().len();
            self.send(message);
            let cache = self.screen.app.env.archives.folder();
            for paths in &self.destroying()[count..] {
                assert!(
                    paths.iter().all(|path| path.starts_with(cache)),
                    "an answer used {paths:?}"
                );
            }
        }
    }

    fn rest(&mut self) {
        let mut turns = 0;
        while !self.ended() && !(self.effects.is_empty() && self.mail.is_empty()) {
            turns += 1;
            assert!(
                turns < 5000,
                "it does not come to rest, {} effects like {:?}",
                self.effects.len(),
                self.effects.last()
            );
            let runs = !self.effects.is_empty() && (self.mail.is_empty() || self.random.chance(50));
            if runs {
                self.run_one();
            } else {
                self.deliver_one();
            }
        }
    }

    fn destroying(&self) -> Vec<Vec<PathBuf>> {
        self.screen
            .performed
            .iter()
            .filter_map(|effect| match effect {
                Effect::Job {
                    spec: JobSpec::Trash(paths) | JobSpec::Delete(paths),
                    ..
                } => Some(paths.clone()),
                Effect::CopyFiles(files) => Some(files.paths.clone()),
                Effect::Job {
                    spec: JobSpec::Erase(items),
                    ..
                } => Some(items.iter().map(|item| item.file.clone()).collect()),
                _ => None,
            })
            .collect()
    }

    fn named(&self) -> HashSet<PathBuf> {
        let app = &self.screen.app;
        if let Some((_, paths)) = &self.menu {
            return paths.clone();
        }
        match app.dialogs.last() {
            Some(Dialog::Confirm(Confirm::Trash(paths) | Confirm::Delete(paths))) => {
                paths.iter().cloned().collect()
            }
            Some(Dialog::Confirm(Confirm::Erase(items))) => {
                items.iter().map(|item| item.file.clone()).collect()
            }
            Some(Dialog::BrokenLink { path, .. }) => HashSet::from([path.clone()]),
            Some(_) => HashSet::new(),
            None => app.pane().every_selected().into_iter().collect(),
        }
    }

    fn act(&mut self, name: String, act: impl FnOnce(&mut Self)) {
        self.steps.push(name);
        let mut named = self.named();
        let before = self.destroying().len();
        act(self);
        named.extend(self.also.drain());
        self.come_back();
        self.gather(None);
        for paths in &self.destroying()[before..] {
            for path in paths {
                assert!(
                    named.contains(path),
                    "{} is used, but {named:?} was selected",
                    path.display()
                );
            }
        }
    }
    fn step(&mut self) {
        let app = &self.screen.app;
        let choice = self.random.below(100);
        match choice {
            _ if app.menu.is_some() && self.random.chance(60) => self.use_menu(),
            _ if !app.dialogs.is_empty() && self.random.chance(60) => self.use_dialog(),
            0..25 => {
                let key = *self.random.pick(&KEYS);
                self.act(format!("key {key}"), |walk| walk.screen.key(key));
            }
            25..50 => self.click(),
            50..60 if app.dialogs.is_empty() => {
                let command = *self.random.pick(Command::ALL);
                self.act(format!("command {}", command.name()), |walk| {
                    walk.screen.dispatch(Message::Command(command));
                });
            }
            60..75 => self.change_disk(),
            75..80 => self.write(),
            80..85 => self.travel(),
            85..88 => {
                let (width, height) = *self.random.pick(&[
                    (1200.0, 800.0),
                    (420.0, 300.0),
                    (700.0, 500.0),
                    (900.0, 340.0),
                ]);
                self.act(format!("resize {width}x{height}"), |walk| {
                    walk.screen.resize(width, height);
                });
            }
            88..91 => {
                let lines = self.random.within(12.0) - 6.0;
                self.act(format!("wheel {lines}"), |walk| walk.screen.wheel(lines));
            }
            91..95 if app.dialogs.is_empty() => self.change_view(),
            95..98 if app.dialogs.is_empty() => self.change_tabs(),
            _ => self.drop_files(),
        }
    }

    fn file_name(&mut self) -> PathBuf {
        let folders = ["", "one", "two", "one/deep", "locked", "Documents"];
        let folder = *self.random.pick(&folders);
        self.screen.path(folder).join(*self.random.pick(&NAMES))
    }

    fn change_disk(&mut self) {
        let path = self.file_name();
        let listed: Vec<PathBuf> = self
            .screen
            .app
            .pane()
            .listed()
            .map(|entry| entry.path.clone())
            .filter(|path| path.starts_with(self.screen.home()))
            .collect();
        let known = if listed.is_empty() || self.random.chance(20) {
            path.clone()
        } else {
            self.random.pick(&listed).clone()
        };
        let own = |path: &Path| self.fence.holds(path) && !self.screen.home().starts_with(path);
        if !own(&path) || !own(&known) {
            return;
        }
        let act = self.random.below(5);
        let size = self.random.below(5000);
        let name = match act {
            0 => format!("disk: write {}", path.display()),
            1 => format!("disk: folder {}", path.display()),
            2 => format!("disk: remove {}", known.display()),
            3 => format!("disk: move {} to {}", known.display(), path.display()),
            _ => format!("disk: change {}", known.display()),
        };
        self.act(name, |walk| {
            match act {
                0 => {
                    let _ = fs::write(&path, vec![b'x'; size]);
                }
                1 => {
                    let _ = fs::create_dir(&path);
                }
                2 if known.is_dir() && !known.is_symlink() => {
                    unlock(&known);
                    let _ = fs::remove_dir_all(&known);
                }
                2 => {
                    let _ = fs::remove_file(&known);
                }
                3 => {
                    let _ = fs::rename(&known, &path);
                }
                _ if known.is_file() => {
                    let _ = fs::write(&known, vec![b'y'; size]);
                }
                _ => {}
            }
            walk.gather(None);
        });
    }

    fn point(&mut self) -> Option<(Point, PathBuf)> {
        let pane = self.screen.app.pane();
        let area = pane.area();
        let geometry = pane.geometry(&self.screen.app.config);
        let shown: Vec<(Point, PathBuf)> = (0..pane.len())
            .filter_map(|index| Some((geometry.rect(index)?, pane.entry(index)?)))
            .map(|(rect, entry)| {
                let point = Point::new(
                    area.x + rect.x + rect.width.min(120.0) / 2.0,
                    area.y + rect.center_y() - pane.offset,
                );
                (point, entry.path.clone())
            })
            .filter(|(point, _)| area.contains(*point))
            .collect();
        (!shown.is_empty()).then(|| self.random.pick(&shown).clone())
    }

    fn click(&mut self) {
        let size = self.screen.window();
        let anywhere = Point::new(
            self.random.within(size.width),
            self.random.within(size.height),
        );
        let point = match self.point() {
            Some((point, path)) if self.random.chance(75) => {
                self.also.insert(path);
                point
            }
            _ => anywhere,
        };
        let button = *self.random.pick(&[
            Button::Left,
            Button::Left,
            Button::Left,
            Button::Right,
            Button::Right,
            Button::Middle,
        ]);
        let modifiers = *self.random.pick(&[
            Modifiers::empty(),
            Modifiers::empty(),
            Modifiers::CTRL,
            Modifiers::SHIFT,
        ]);
        let how = self.random.below(10);
        let name = match how {
            0 => format!("double click at {point:?}"),
            1 => format!("drag from {point:?} to {anywhere:?} with {modifiers:?}"),
            _ => format!("{button:?} click at {point:?} with {modifiers:?}"),
        };
        self.act(name, |walk| match how {
            0 => {
                walk.screen.move_to(point);
                for _ in 0..2 {
                    walk.screen.press(Button::Left);
                    walk.screen.release(Button::Left);
                }
            }
            1 => {
                walk.screen.hold(modifiers);
                walk.screen.move_to(point);
                walk.screen.press(Button::Left);
                let selected = walk.screen.app.pane().every_selected();
                walk.also.extend(selected);
                walk.screen.move_to(anywhere);
                walk.screen.release(Button::Left);
                walk.screen.hold(Modifiers::empty());
            }
            _ => {
                walk.screen.hold(modifiers);
                walk.screen.click_at(point, button);
                walk.screen.hold(Modifiers::empty());
            }
        });
    }

    fn write(&mut self) {
        let text = *self
            .random
            .pick(&["a", "t", ".", "/", "one", "x y", "é", "~/", "*.txt"]);
        self.act(format!("write {text}"), |walk| walk.screen.write(text));
    }

    fn use_menu(&mut self) {
        let levels = self.screen.app.menu_levels();
        let rows: Vec<(Vec<usize>, Rectangle)> = levels
            .iter()
            .flat_map(|level: &Level| {
                level.rows.iter().map(|(index, row)| {
                    let mut path = level.path.clone();
                    path.push(*index);
                    (path, *row)
                })
            })
            .collect();
        if rows.is_empty() || self.random.chance(15) {
            let key = *self
                .random
                .pick(&["down", "up", "right", "left", "enter", "escape"]);
            self.act(format!("menu key {key}"), |walk| walk.screen.key(key));
            return;
        }
        let (path, row) = self.random.pick(&rows).clone();
        let menu = self.screen.app.menu.as_ref().unwrap();
        let label = menu.get(&path).map(MenuEntry::label).unwrap_or_default();
        let name = format!("menu entry {label}");
        self.act(name, |walk| {
            walk.screen.click_at(row.center(), Button::Left);
        });
    }

    fn dialog(&mut self) -> Option<Rectangle> {
        [ids::dialog_frame(), ids::setting("properties")]
            .into_iter()
            .find(|id| self.screen.is_shown(id))
            .map(|id| self.screen.bounds(id))
    }

    fn use_dialog(&mut self) {
        if self.random.chance(40) {
            let key = *self.random.pick(&[
                "enter",
                "escape",
                "tab",
                "tab",
                "shift+tab",
                "space",
                "down",
                "up",
            ]);
            self.act(format!("dialog key {key}"), |walk| walk.screen.key(key));
            return;
        }
        if self.random.chance(20) {
            self.write();
            return;
        }
        let window = Rectangle::new(Point::ORIGIN, self.screen.window());
        let frame = self.dialog().unwrap_or(window);
        let texts: Vec<(String, Rectangle)> = self
            .screen
            .texts()
            .into_iter()
            .filter(|(_, bounds)| frame.contains(bounds.center()))
            .collect();
        if texts.is_empty() {
            return;
        }
        let (text, bounds) = self.random.pick(&texts).clone();
        self.act(format!("dialog click on {text}"), |walk| {
            walk.screen.click_at(bounds.center(), Button::Left);
        });
    }

    fn travel(&mut self) {
        let home = self.screen.home();
        let archive = Location::Archive {
            file: home.join("bundle.zip"),
            inside: PathBuf::new(),
        };
        let folder = |name: &str| Location::Path(home.join(name).components().collect());
        let place = self
            .random
            .pick(&[
                folder(""),
                folder("one"),
                folder("one/deep"),
                folder("locked"),
                folder("many"),
                folder("missing"),
                Location::Recent,
                Location::Trash,
                Location::Tag("red".into()),
                archive,
            ])
            .clone();
        let open = *self.random.pick(&[
            OpenIn::Here,
            OpenIn::Here,
            OpenIn::Here,
            OpenIn::NewTab,
            OpenIn::OtherPane,
        ]);
        self.act(format!("go {open:?} to {place:?}"), |walk| {
            walk.screen.dispatch(Message::Go(open, place));
        });
    }

    fn change_view(&mut self) {
        let id = self.screen.app.pane().id;
        let folders: Vec<PathBuf> = self
            .screen
            .app
            .pane()
            .listed()
            .filter(|entry| entry.is_dir())
            .map(|entry| entry.path.clone())
            .collect();
        let message = match self.random.below(6) {
            0 => PaneMessage::SetMode(*self.random.pick(&[
                ViewMode::Icons,
                ViewMode::Compact,
                ViewMode::Details,
            ])),
            1 => PaneMessage::SortBy(*self.random.pick(&[
                SortKey::Name,
                SortKey::Size,
                SortKey::Modified,
                SortKey::Type,
                SortKey::Dimensions,
            ])),
            2 => PaneMessage::GroupBy(*self.random.pick(&[
                GroupKey::None,
                GroupKey::Name,
                GroupKey::Type,
                GroupKey::Size,
            ])),
            3 => PaneMessage::Zoom(*self.random.pick(&[-1, 1])),
            4 => PaneMessage::Finder(FinderMessage::Scope(
                *self.random.pick(&[Scope::Folder, Scope::Home]),
            )),
            _ if folders.is_empty() => return,
            _ => PaneMessage::ToggleFolder(self.random.pick(&folders).clone()),
        };
        self.act(format!("view {message:?}"), |walk| {
            walk.screen.dispatch(Message::Pane(id, message));
        });
    }

    fn change_tabs(&mut self) {
        let count = self.screen.app.tabs.len();
        let (one, two) = (self.random.below(count), self.random.below(count));
        let message = match self.random.below(6) {
            0 => TabMessage::Select(one),
            1 if count > 1 => TabMessage::Close(one),
            2 => TabMessage::Duplicate(one),
            3 => TabMessage::Move { from: one, to: two },
            4 => TabMessage::New,
            _ => TabMessage::Menu(one, Point::new(100.0, 20.0)),
        };
        self.act(format!("tab {message:?}"), |walk| {
            walk.screen.dispatch(Message::Tab(message));
        });
    }

    fn drop_files(&mut self) {
        let source = self.file_name();
        let size = self.screen.window();
        let point = Point::new(
            self.random.within(size.width),
            self.random.within(size.height),
        );
        let action = *self.random.pick(&[DropAction::Copy, DropAction::Move]);
        let name = format!("drop {} at {point:?} to {action:?}", source.display());
        let paths = vec![source];
        self.also.extend(paths.iter().cloned());
        self.act(name, |walk| {
            walk.screen.dispatch(Message::Drag(DragMessage::Files {
                paths: paths.clone(),
                copy_only: false,
            }));
            walk.screen
                .dispatch(Message::Drag(DragMessage::Motion(point)));
            walk.screen.dispatch(Message::Drag(DragMessage::Drop {
                point,
                paths,
                action,
            }));
        });
    }

    fn walk(&mut self, steps: usize) {
        for _ in 0..steps {
            self.step();
            if self.ended() {
                return;
            }
            self.check();
            for _ in 0..self.random.below(5) {
                let runs =
                    !self.effects.is_empty() && (self.mail.is_empty() || self.random.chance(50));
                if runs {
                    self.run_one();
                } else if !self.mail.is_empty() {
                    self.deliver_one();
                }
                if self.ended() {
                    return;
                }
                self.check();
            }
            if self.random.chance(15) {
                self.settled();
            }
            if self.ended() {
                return;
            }
        }
        self.settled();
    }

    fn ended(&self) -> bool {
        self.left || self.screen.exited || self.screen.app.closing
    }

    fn settled(&mut self) {
        self.steps.push("rest".into());
        self.rest();
        if !self.ended() {
            self.check();
            self.check_rest();
        }
    }

    fn check(&mut self) {
        let app = &self.screen.app;
        if app.menu.is_none() {
            self.menu = None;
        } else if let Some(menu) = &app.menu
            && self.menu.as_ref().is_none_or(|(id, _)| *id != menu.check)
        {
            let mut named = app.pane().every_selected();
            trashed_by(&menu.entries, &mut named);
            self.steps.push(format!("  menu on {named:?}"));
            self.menu = Some((menu.check, named.into_iter().collect()));
        }
        assert!(app.active < app.tabs.len(), "the active tab exists");
        for tab in &app.tabs {
            assert!(tab.focused < tab.panes.len(), "the active pane exists");
            for pane in &tab.panes {
                self.check_pane(pane);
            }
        }
        let mut panes = app.tab().panes.iter();
        assert!(
            panes.all(|pane| pane.hovered.is_none_or(|index| index < pane.len())),
            "the pointer is over a file that is not shown"
        );
        let window = Rectangle::new(Point::ORIGIN, self.screen.window());
        assert_eq!(app.window, self.screen.window());
        for level in app.menu_levels() {
            assert!(
                holds(window, level.bounds),
                "the menu {:?} leaves the window {window:?}",
                level.bounds
            );
        }
        if !app.dialogs.is_empty() && !app.leaving.small {
            let settings = matches!(app.dialogs.last(), Some(Dialog::Preferences(_)));
            let frame = self.dialog();
            assert!(settings || frame.is_some(), "the dialog is shown");
            assert!(
                frame.is_none_or(|frame| holds(window, frame)),
                "the dialog {frame:?} leaves the window {window:?}"
            );
        }
        let focused = self.screen.find_all(|candidate| match candidate {
            Candidate::Focusable {
                id, state, bounds, ..
            } if state.is_focused() => Some(format!("{id:?} at {bounds:?}")),
            _ => None,
        });
        let app = &self.screen.app;
        let connects = matches!(app.dialogs.last(), Some(Dialog::Connect(connect)) if connect.busy);
        assert!(
            focused.len() <= 1 || connects,
            "the focus is at {focused:?}"
        );
    }

    fn check_pane(&self, pane: &Pane) {
        let count = pane.entries.len();
        assert!(
            pane.arrangement.order.iter().all(|index| *index < count),
            "every row has a file"
        );
        let order: HashSet<&Path> = pane.order().into_iter().collect();
        assert_eq!(order.len(), pane.len(), "no file is shown twice");
        for path in [pane.selection.cursor(), pane.selection.anchor()] {
            assert!(
                path.is_none_or(|path| order.contains(path)),
                "the cursor is at {path:?}, which is not shown in {:?}",
                pane.location()
            );
        }
        if pane.open_folders().next().is_none() {
            check_selection(pane);
        }
        if let Some(rename) = &pane.rename {
            assert!(
                order.contains(rename.path.as_path()),
                "{} is renamed, but not shown",
                rename.path.display()
            );
        }
    }

    fn check_rest(&mut self) {
        let app = &self.screen.app;
        for job in &app.jobs {
            let asked = app.dialogs.iter().any(|dialog| match dialog {
                Dialog::Conflict { job: id, .. } | Dialog::Failure { job: id, .. } => *id == job.id,
                Dialog::Question(asking) => asking.job == job.id,
                _ => false,
            });
            assert!(
                asked || job.paused || job.queued,
                "the task {:?} waits without a question",
                job.spec
            );
        }
        for tab in &app.tabs {
            for pane in &tab.panes {
                self.check_listing(pane);
            }
        }
        assert!(app.lookups.is_empty(), "{:?} is awaited", app.lookups);
        let bookmarks = places::read_bookmarks(&app.env.bookmarks_file).unwrap();
        assert_eq!(app.sidebar.bookmarks, bookmarks);
        if app.env.config_file.exists() {
            let (config, warnings) = config::load(&app.env.config_file).unwrap();
            assert_eq!(app.config, config, "the settings are saved");
            assert_eq!(warnings, Vec::<String>::new());
        }
    }

    fn check_listing(&self, pane: &Pane) {
        let app = &self.screen.app;
        assert!(!pane.is_waiting(), "{:?} still loads", pane.location());
        check_selection(pane);
        let running = pane.search.as_ref().is_some_and(|search| search.running);
        assert!(!running, "the search in {:?} still runs", pane.location());
        if pane.is_asking() {
            return;
        }
        let later = Instant::now() + Duration::from_secs(3600);
        for folder in pane.open_folders() {
            assert!(
                !pane.is_slow(folder, later),
                "{} still loads",
                folder.display()
            );
        }
        let listed = |entries: &[Entry]| -> BTreeSet<PathBuf> {
            entries.iter().map(|entry| entry.path.clone()).collect()
        };
        match pane.location() {
            Location::Path(folder) if folder.is_dir() => {
                assert_eq!(pane.status, Status::Ready, "{}", folder.display());
                let (shown, wanted) = (listed(pane.roots()), inside(folder));
                let differs: Vec<&PathBuf> = shown.symmetric_difference(&wanted).collect();
                assert!(
                    differs.is_empty(),
                    "the list of {} differs from the disk in {differs:?}",
                    folder.display()
                );
                if pane.filter.is_none() && pane.wanted.is_none() && pane.hold.is_none() {
                    let hidden = pane.shows_hidden(&app.config);
                    let mut wanted = Vec::new();
                    rows(pane, folder, hidden, &mut wanted);
                    let mut shown = pane.order();
                    shown.sort();
                    wanted.sort();
                    assert_eq!(shown, wanted, "the rows of {}", folder.display());
                }
                for entry in &pane.entries {
                    let known = fs::symlink_metadata(&entry.path).ok();
                    if let Some(known) = known.filter(fs::Metadata::is_file) {
                        assert_eq!(entry.size, known.len(), "{}", entry.path.display());
                    }
                }
            }
            Location::Path(folder) => {
                assert!(
                    matches!(pane.status, Status::Failed(_)),
                    "{} is gone",
                    folder.display()
                );
            }
            Location::Recent => {
                let known = fs::read_to_string(&app.env.recent_file).unwrap();
                for entry in &pane.entries {
                    let address = path_to_uri(&entry.path);
                    assert!(known.contains(&address), "{address} is not a recent file");
                }
            }
            Location::Trash => {
                let trash = app.env.trash.list().unwrap();
                assert_eq!(pane.entries.len(), trash.len(), "the trash");
            }
            _ => {}
        }
    }
}

fn trashed_by(entries: &[MenuEntry], found: &mut Vec<PathBuf>) {
    for entry in entries {
        match entry {
            MenuEntry::Item {
                message: Message::Folder(FolderMessage::Trash(path)),
                ..
            } => found.push(path.clone()),
            MenuEntry::Submenu { entries, .. } => trashed_by(entries, found),
            _ => {}
        }
    }
}

fn holds(outer: Rectangle, inner: Rectangle) -> bool {
    inner.x >= outer.x - 0.5
        && inner.y >= outer.y - 0.5
        && inner.x + inner.width <= outer.x + outer.width + 0.5
        && inner.y + inner.height <= outer.y + outer.height + 0.5
}

fn inside(folder: &Path) -> BTreeSet<PathBuf> {
    let items = fs::read_dir(folder).into_iter().flatten().flatten();
    items.map(|item| item.path()).collect()
}

fn rows(pane: &Pane, folder: &Path, hidden: bool, found: &mut Vec<PathBuf>) {
    for path in inside(folder) {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.starts_with('.') && !hidden {
            continue;
        }
        if pane.is_open(&path) {
            rows(pane, &path, hidden, found);
        }
        found.push(path);
    }
}

fn walk(place: usize) {
    let kinds = PLACES.len() + CHOOSERS.len();
    for round in 0..2 {
        Walk::start((place + round * kinds) as u64).walk(60);
    }
}

#[test]
fn a_walk_from_a_folder() {
    walk(0);
}

#[test]
fn a_walk_from_folder_levels() {
    walk(1);
}

#[test]
fn a_walk_from_recent_files() {
    walk(2);
}

#[test]
fn a_walk_from_a_tag() {
    walk(3);
}

#[test]
fn a_walk_from_the_trash() {
    walk(4);
}

#[test]
fn a_walk_from_an_archive() {
    walk(5);
}

#[test]
fn a_walk_from_an_archive_in_an_archive() {
    walk(6);
}

#[test]
fn a_walk_from_a_search() {
    walk(7);
}

#[test]
fn a_walk_from_a_saved_search() {
    walk(8);
}

#[test]
fn a_walk_from_a_read_only_folder() {
    walk(9);
}

#[test]
fn a_walk_from_a_folder_with_many_files() {
    walk(10);
}

#[test]
fn a_walk_from_a_chooser_that_opens() {
    walk(11);
}

#[test]
fn a_walk_from_a_chooser_that_saves() {
    walk(12);
}

#[test]
fn a_walk_from_a_chooser_for_folders() {
    walk(13);
}

#[test]
#[ignore = "takes minutes"]
fn many_long_walks() {
    let number = |name: &str, other: u64| {
        let text = std::env::var(name).ok();
        text.and_then(|text| text.parse().ok()).unwrap_or(other)
    };
    let first = number("WALK_FROM", 1000);
    let count = number("WALKS", 280);
    let steps = number("WALK_STEPS", 150) as usize;
    let next = AtomicU64::new(first);
    let failed = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                loop {
                    let seed = next.fetch_add(1, Ordering::Relaxed);
                    if seed >= first + count {
                        return;
                    }
                    let result = std::panic::catch_unwind(|| Walk::start(seed).walk(steps));
                    if result.is_err() {
                        failed.lock().unwrap().push(seed);
                    }
                }
            });
        }
    });
    let mut failed = failed.into_inner().unwrap();
    failed.sort_unstable();
    assert_eq!(failed, Vec::<u64>::new(), "these walks fail");
}
