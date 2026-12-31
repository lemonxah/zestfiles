use super::effect::{Effect, Emit, Env};
use super::menu::{Menu, MenuEntry};
use super::menus::{check, item};
use super::message::{
    Failure, Generation, Listing, Message, OpenIn, PaneId, PaneMessage, SidebarItem,
};
use super::pane::{Pane, Status, default_zoom};
use super::{App, ToastKind};
use iced::Point;
use std::collections::{BTreeSet, HashMap};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zestfiles_core::config::{Config, ViewMode};
use zestfiles_core::entry::read;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::session::Session;
use zestfiles_core::space::{Patch, Progress, Question, Scan, Share, State, What};
use zestfiles_core::view::{GroupKey, SortKey};
use zestfiles_core::{Control, Entry, Error};

pub const LISTED: usize = 500;
pub const HUES: usize = 8;
const NO_FOLDER: &str = "Open a folder to see what takes up space in it";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpotKind {
    Folder,
    File,
    Rest,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Spot {
    pub path: PathBuf,
    pub kind: SpotKind,
    pub bytes: u64,
    pub files: u64,
}

impl Spot {
    pub fn of(scan: &Scan, what: What, bytes: u64) -> Self {
        match what {
            What::Folder(id) => {
                let total = scan.folder(id).total;
                Self {
                    path: scan.path(id),
                    kind: SpotKind::Folder,
                    bytes,
                    files: total.files,
                }
            }
            What::File { folder, at } => {
                let file = &scan.folder(folder).files[at as usize];
                Self {
                    path: scan.path(folder).join(&*file.name),
                    kind: SpotKind::File,
                    bytes,
                    files: 1,
                }
            }
            What::Rest { folder, items } => Self {
                path: scan.path(folder),
                kind: SpotKind::Rest,
                bytes,
                files: items,
            },
        }
    }
}

#[derive(Clone, Debug)]
pub enum SpaceMessage {
    Counted(u64, Progress),
    Scanned(u64, Result<Arc<Scan>, Failure>),
    Looked(u64, Vec<Arc<Patch>>),
    Hovered(Option<Spot>),
    Picked(Spot),
    Behind(Spot),
    Menu(Option<Spot>, Point),
    Up,
    List(bool),
    Again,
    Duplicates,
    Close,
}

#[derive(Clone, Debug)]
pub enum Work {
    Scan {
        pane: PaneId,
        number: u64,
        folder: PathBuf,
        control: Control,
    },
    Look {
        pane: PaneId,
        number: u64,
        questions: Vec<Question>,
        control: Control,
    },
    Largest {
        pane: PaneId,
        generation: Generation,
        files: Vec<PathBuf>,
        control: Control,
    },
}

pub fn run(work: Work, env: &Env, emit: &Emit) {
    match work {
        Work::Scan {
            pane,
            number,
            folder,
            control,
        } => {
            env.outside.visit(&folder);
            let tell = |message| emit(Message::Space(pane, message));
            let result = Scan::of(&folder, &control, &|progress| {
                tell(SpaceMessage::Counted(number, progress));
            });
            match result {
                Err(Error::Cancelled) => {}
                result => tell(SpaceMessage::Scanned(
                    number,
                    result.map(Arc::new).map_err(Failure::from),
                )),
            }
        }
        Work::Look {
            pane,
            number,
            questions,
            control,
        } => {
            let patches = questions
                .into_iter()
                .filter_map(|question| question.answer(&control).ok())
                .map(Arc::new)
                .collect();
            emit(Message::Space(pane, SpaceMessage::Looked(number, patches)));
        }
        Work::Largest {
            pane,
            generation,
            files,
            control,
        } => {
            let entries = files
                .into_iter()
                .take_while(|_| !control.is_cancelled())
                .filter_map(|path| read(&path).ok())
                .collect();
            let listing = Listing {
                entries,
                trashed: Vec::new(),
                usage: None,
                writable: false,
                snapshots: false,
            };
            emit(Message::Pane(
                pane,
                PaneMessage::Listed(generation, Ok(Box::new(listing))),
            ));
        }
    }
}

#[derive(Default)]
struct Painted {
    folder: PathBuf,
    names: HashMap<OsString, usize>,
}

impl Painted {
    fn paint(&mut self, scan: &Scan, id: u32, folder: &Path) {
        let shares = scan.shares(id);
        if self.folder != folder {
            self.folder = folder.to_path_buf();
            self.names.clear();
        }
        let counts = |name: &OsStr| shares.get(name).is_some_and(|share| share.bytes > 0);
        self.names.retain(|name, _| counts(name));
        let mut largest: Vec<(&OsStr, u64)> = shares
            .iter()
            .map(|(name, share)| (*name, share.bytes))
            .filter(|(name, bytes)| *bytes > 0 && !self.names.contains_key(*name))
            .collect();
        largest.sort_by(|one, other| other.1.cmp(&one.1).then(one.0.cmp(other.0)));
        let mut taken: Vec<usize> = self.names.values().copied().collect();
        taken.sort_unstable();
        let free = (0..HUES).filter(|hue| taken.binary_search(hue).is_err());
        for ((name, _), hue) in largest.into_iter().zip(free) {
            self.names.insert(name.to_os_string(), hue);
        }
    }
}

struct Task {
    number: u64,
    folder: PathBuf,
    control: Control,
}

#[derive(Default)]
pub struct Map {
    pub scan: Option<Arc<Scan>>,
    pub revision: u64,
    pub progress: Progress,
    problem: Option<(PathBuf, String)>,
    pub hovered: Option<Spot>,
    pub most: u64,
    shares: HashMap<PathBuf, Share>,
    painted: Painted,
    task: Option<Task>,
    again: bool,
    stale: BTreeSet<PathBuf>,
    looking: Option<u64>,
    control: Control,
}

impl Drop for Map {
    fn drop(&mut self) {
        self.control.cancel();
        self.stop();
    }
}

impl Map {
    fn stop(&mut self) {
        if let Some(task) = self.task.take() {
            task.control.cancel();
        }
    }

    pub fn problem(&self, folder: &Path) -> Option<&str> {
        self.problem
            .as_ref()
            .filter(|(failed, _)| failed == folder)
            .map(|(_, text)| text.as_str())
    }

    pub fn is_counting(&self) -> bool {
        self.task.is_some()
    }

    pub fn shown(&self, folder: &Path) -> Option<(&Arc<Scan>, u32)> {
        let scan = self.scan.as_ref()?;
        Some((scan, scan.counted(folder)?))
    }

    pub fn taken(&self, path: &Path) -> Option<u64> {
        self.shares
            .get(path)
            .filter(|share| share.state == State::Counted)
            .map(|share| share.bytes)
    }

    fn changed(&mut self) {
        self.revision += 1;
        self.hovered = None;
    }

    pub fn is_looking(&self) -> bool {
        self.task.is_some() || self.looking.is_some()
    }

    pub fn hue(&self, name: &OsStr) -> Option<usize> {
        self.painted.names.get(name).copied()
    }

    pub fn hue_of(&self, path: &Path) -> Option<usize> {
        let inside = path.strip_prefix(&self.painted.folder).ok()?;
        self.hue(inside.iter().next()?)
    }

    fn fill(&mut self, folder: &Path, entries: &[Entry]) {
        self.shares.clear();
        self.most = 0;
        let Some(scan) = &self.scan else {
            return;
        };
        if let Some(id) = scan.counted(folder) {
            self.painted.paint(scan, id, folder);
        }
        let mut folders: HashMap<&Path, _> = HashMap::new();
        for entry in entries {
            let (Some(parent), Some(name)) = (entry.path.parent(), entry.path.file_name()) else {
                continue;
            };
            let known = folders.entry(parent).or_insert_with(|| {
                let id = scan.find(parent);
                id.map(|id| scan.shares(id)).unwrap_or_default()
            });
            if let Some(share) = known.get(name) {
                self.most = self.most.max(share.bytes);
                self.shares.insert(entry.path.clone(), *share);
            }
        }
    }
}

impl Pane {
    pub fn mapped_folder(&self) -> Option<&Path> {
        match self.location() {
            Location::Path(folder) | Location::Largest(folder) => Some(folder),
            _ => None,
        }
    }

    pub fn shows_map(&self) -> bool {
        self.map.is_some() && !self.is_asking() && self.mapped_folder().is_some()
    }

    pub fn is_largest(&self) -> bool {
        matches!(self.location(), Location::Largest(_)) && !self.is_asking()
    }

    pub fn share(&self, path: &Path) -> Option<Share> {
        let map = self.map.as_ref().filter(|_| self.shows_map())?;
        map.shares.get(path).copied()
    }

    pub fn taken(&self, entry: &Entry) -> Option<u64> {
        self.map
            .as_ref()
            .filter(|_| self.shows_map())?
            .taken(&entry.path)
    }

    pub(super) fn fill_map(&mut self) {
        if !self.shows_map() {
            return;
        }
        let folder = self.mapped_folder().map(Path::to_path_buf);
        if let (Some(map), Some(folder)) = (&mut self.map, folder) {
            map.fill(&folder, &self.entries);
        }
    }

    pub(super) fn view_for_map(&mut self, config: &Config) {
        if self.map.is_none() || self.mapped_folder().is_none() {
            return;
        }
        self.mode = ViewMode::Details;
        self.zoom = default_zoom(self.mode, config);
        self.group = GroupKey::None;
        self.sort.key = SortKey::Size;
        self.sort.descending = true;
        self.sort.folders_first = false;
    }
}

impl App {
    fn with_views<T>(
        &mut self,
        id: PaneId,
        work: impl FnOnce(&mut Pane, &Session, &Config) -> T,
    ) -> Option<T> {
        let config = self.config.clone();
        let session = std::mem::take(&mut self.session);
        let result = self
            .find_pane_mut(id)
            .map(|pane| work(pane, &session, &config));
        self.session = session;
        result
    }

    pub(super) fn toggle_map(&mut self) {
        let id = self.pane().id;
        if self.pane().map.is_some() {
            self.close_map(id);
        } else {
            self.open_map(id);
        }
    }

    pub(super) fn show_largest(&mut self) {
        let pane = self.pane();
        let (id, largest) = (pane.id, pane.is_largest());
        if pane.mapped_folder().is_some() {
            self.list_largest(id, !largest);
        } else {
            self.toast(ToastKind::Info, NO_FOLDER);
        }
    }

    fn list_largest(&mut self, id: PaneId, largest: bool) {
        let Some(pane) = self.find_pane(id) else {
            return;
        };
        let Some(folder) = pane.mapped_folder().map(Path::to_path_buf) else {
            return;
        };
        let place = if largest {
            Location::Largest(folder)
        } else {
            Location::Path(folder)
        };
        if *pane.location() != place || pane.is_asking() {
            self.navigate(id, place);
        }
    }

    fn map_up(&mut self, id: PaneId) {
        let Some(pane) = self.find_pane(id) else {
            return;
        };
        let above = pane.mapped_folder().and_then(Path::parent);
        let Some(above) = above.map(Path::to_path_buf) else {
            return;
        };
        let place = if pane.is_largest() {
            Location::Largest(above)
        } else {
            Location::Path(above)
        };
        self.navigate(id, place);
    }

    fn open_map(&mut self, id: PaneId) {
        if self.pane().mapped_folder().is_none() {
            self.toast(ToastKind::Info, NO_FOLDER);
            return;
        }
        if self.pane().search.is_some() {
            self.close_search(id);
        }
        self.with_views(id, |pane, _, config| {
            pane.map = Some(Box::default());
            pane.hold = None;
            pane.offset = 0.0;
            pane.view_for_map(config);
            pane.arrange(config);
        });
        self.survey(id);
        self.menu = None;
        self.scroll_stale = true;
        self.thumbs_stale = true;
    }

    pub(super) fn close_map(&mut self, id: PaneId) {
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        pane.map = None;
        let location = pane.location().clone();
        self.menu = None;
        if let Location::Largest(folder) = location {
            self.navigate(id, Location::Path(folder));
            return;
        }
        self.with_views(id, |pane, session, config| {
            pane.apply_view(session, config);
            pane.hold = None;
            pane.arrange(config);
        });
        self.show_branches(id);
        self.scroll_stale = true;
        self.scroll_to_cursor(id);
        self.thumbs_stale = true;
    }

    pub(super) fn map_folder(&mut self, folder: PathBuf) {
        let id = self.pane().id;
        let same = self.pane().folder() == Some(&*folder);
        if same && self.pane().map.is_none() {
            self.open_map(id);
        } else if !same {
            if let Some(pane) = self.find_pane_mut(id) {
                pane.map.get_or_insert_default();
            }
            self.navigate(id, Location::Path(folder));
        }
    }

    pub(super) fn survey(&mut self, id: PaneId) {
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        if pane.is_asking() {
            return;
        }
        let Some(folder) = pane.mapped_folder().map(Path::to_path_buf) else {
            pane.map = None;
            return;
        };
        if pane.map.is_none() && pane.is_largest() {
            pane.map = Some(Box::default());
            let config = self.config.clone();
            if let Some(pane) = self.find_pane_mut(id) {
                pane.view_for_map(&config);
            }
        }
        let number = self.surveys + 1;
        let Some(map) = self.find_pane_mut(id).and_then(|pane| pane.map.as_mut()) else {
            return;
        };
        let again = std::mem::take(&mut map.again);
        let coming = map
            .task
            .as_ref()
            .is_some_and(|task| folder.starts_with(&task.folder));
        let known = coming || map.shown(&folder).is_some() || map.problem(&folder).is_some();
        if known && !again {
            return;
        }
        map.stop();
        map.problem = None;
        map.progress = Progress::default();
        let control = Control::new();
        map.task = Some(Task {
            number,
            folder: folder.clone(),
            control: control.clone(),
        });
        self.surveys = number;
        self.effects.push(Effect::Space(Box::new(Work::Scan {
            pane: id,
            number,
            folder,
            control,
        })));
    }

    pub(super) fn survey_again(&mut self) {
        for pane in &mut self.tab_mut().panes {
            if let Some(map) = &mut pane.map {
                map.again = true;
            }
        }
    }

    pub(super) fn touch_maps(&mut self, folders: &[PathBuf]) {
        let mut stale = Vec::new();
        for pane in self.tabs.iter_mut().flat_map(|tab| &mut tab.panes) {
            let Some(map) = &mut pane.map else {
                continue;
            };
            let Some(scan) = &map.scan else {
                map.stale.extend(folders.iter().cloned());
                continue;
            };
            let known = folders
                .iter()
                .filter_map(|folder| folder.ancestors().find(|above| scan.find(above).is_some()))
                .map(Path::to_path_buf);
            map.stale.extend(known);
            stale.push(pane.id);
        }
        for id in stale {
            self.look_at_map(id);
        }
    }

    fn look_at_map(&mut self, id: PaneId) {
        let number = self.surveys + 1;
        let Some(map) = self.find_pane_mut(id).and_then(|pane| pane.map.as_mut()) else {
            return;
        };
        let Some(scan) = map.scan.as_ref().filter(|_| map.looking.is_none()) else {
            return;
        };
        let questions: Vec<Question> = std::mem::take(&mut map.stale)
            .iter()
            .filter_map(|folder| scan.ask(folder))
            .collect();
        if questions.is_empty() {
            return;
        }
        map.looking = Some(number);
        let control = map.control.clone();
        self.surveys = number;
        self.effects.push(Effect::Space(Box::new(Work::Look {
            pane: id,
            number,
            questions,
            control,
        })));
    }

    fn map_changed(&mut self, id: PaneId) {
        let config = self.config.clone();
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        if let Some(map) = &mut pane.map {
            map.changed();
        }
        if pane.is_largest() {
            self.load(id);
            return;
        }
        pane.arrange(&config);
        self.thumbs_stale = true;
    }

    pub(super) fn load_largest(&mut self, id: PaneId) {
        let Some(pane) = self.find_pane_mut(id) else {
            return;
        };
        let (Some(folder), Some(map)) = (pane.mapped_folder(), &pane.map) else {
            return;
        };
        let Some((scan, shown)) = map.shown(folder) else {
            if let Some(problem) = map.problem(folder) {
                pane.status = Status::Failed(problem.to_string());
            }
            return;
        };
        let largest = scan.largest(shown, LISTED);
        let work = Work::Largest {
            pane: id,
            generation: pane.generation,
            files: largest.into_iter().map(|(path, _)| path).collect(),
            control: pane.control.clone(),
        };
        self.effects.push(Effect::Space(Box::new(work)));
    }

    pub(super) fn space_message(&mut self, id: PaneId, message: SpaceMessage) {
        let Some(map) = self.find_pane_mut(id).and_then(|pane| pane.map.as_mut()) else {
            return;
        };
        match message {
            SpaceMessage::Counted(number, progress) => {
                if map.task.as_ref().is_some_and(|task| task.number == number) {
                    map.progress = progress;
                }
            }
            SpaceMessage::Scanned(number, result) => {
                let Some(folder) = map
                    .task
                    .take_if(|task| task.number == number)
                    .map(|task| task.folder.clone())
                else {
                    return;
                };
                match result {
                    Ok(scan) => {
                        let part = map
                            .scan
                            .as_ref()
                            .is_some_and(|known| known.counted(scan.root()).is_some());
                        match &mut map.scan {
                            Some(known) if part => {
                                let patch = Patch::whole(Arc::unwrap_or_clone(scan));
                                Arc::make_mut(known).apply(patch);
                            }
                            known => *known = Some(scan),
                        }
                    }
                    Err(failure) => map.problem = Some((folder, failure.text)),
                }
                self.map_changed(id);
                self.look_at_map(id);
            }
            SpaceMessage::Looked(number, patches) => {
                if map.looking != Some(number) {
                    return;
                }
                map.looking = None;
                if let Some(scan) = &mut map.scan {
                    let scan = Arc::make_mut(scan);
                    for patch in patches {
                        scan.apply(Arc::unwrap_or_clone(patch));
                    }
                }
                self.map_changed(id);
                self.look_at_map(id);
            }
            SpaceMessage::Hovered(spot) => map.hovered = spot,
            SpaceMessage::Picked(spot) => self.pick_spot(id, spot),
            SpaceMessage::Behind(spot) => {
                if spot.kind == SpotKind::Folder {
                    self.open_behind(OpenIn::NewTab, Location::Path(spot.path));
                }
            }
            SpaceMessage::Menu(spot, point) => self.spot_menu(id, spot, point),
            SpaceMessage::Up => {
                self.focus_pane(id);
                self.map_up(id);
            }
            SpaceMessage::List(largest) => {
                self.focus_pane(id);
                self.list_largest(id, largest);
            }
            SpaceMessage::Again => {
                map.again = true;
                self.focus_pane(id);
                self.load(id);
            }
            SpaceMessage::Duplicates => {
                self.focus_pane(id);
                self.show_duplicates();
            }
            SpaceMessage::Close => {
                self.focus_pane(id);
                self.close_map(id);
            }
        }
    }

    fn select_spot(&mut self, id: PaneId, path: &Path) -> bool {
        let Some(pane) = self.find_pane_mut(id) else {
            return false;
        };
        let listed = pane.index_of(path).is_some();
        if listed {
            pane.selection.set_only(path);
            self.scroll_to_cursor(id);
        }
        listed
    }

    fn pick_spot(&mut self, id: PaneId, spot: Spot) {
        self.focus_pane(id);
        match spot.kind {
            SpotKind::File => {
                if !self.select_spot(id, &spot.path) {
                    self.show_containing(&spot.path);
                }
            }
            SpotKind::Folder | SpotKind::Rest => {
                let Some(pane) = self.find_pane(id) else {
                    return;
                };
                if pane.mapped_folder() != Some(&*spot.path) {
                    let place = if pane.is_largest() {
                        Location::Largest(spot.path)
                    } else {
                        Location::Path(spot.path)
                    };
                    self.navigate(id, place);
                }
            }
        }
    }

    fn spot_menu(&mut self, id: PaneId, spot: Option<Spot>, point: Point) {
        self.focus_pane(id);
        let entries = match spot {
            Some(Spot {
                path,
                kind: SpotKind::File,
                ..
            }) => {
                if self.select_spot(id, &path) {
                    self.context_menu()
                } else {
                    vec![
                        item(
                            "Open",
                            "document-open",
                            Message::OpenPaths(vec![path.clone()]),
                        ),
                        item(
                            "Show in folder",
                            "folder-open",
                            Message::ShowContaining(path.clone()),
                        ),
                        MenuEntry::Separator,
                        item(
                            "Copy path",
                            "edit-copy",
                            Message::CopyText(path.to_string_lossy().into_owned()),
                        ),
                    ]
                }
            }
            Some(spot) if spot.kind == SpotKind::Folder => {
                if self.select_spot(id, &spot.path) {
                    self.context_menu()
                } else {
                    self.sidebar_menu(&SidebarItem::Folder(spot.path))
                }
            }
            _ => {
                if let Some(pane) = self.find_pane_mut(id) {
                    pane.selection.clear();
                }
                self.context_menu()
            }
        };
        self.menu = Some(Menu::new(point, entries));
    }

    pub fn offers_map(&self) -> bool {
        self.chooser.is_none() && self.pane().mapped_folder().is_some()
    }

    pub(super) fn map_entry(&self) -> MenuEntry {
        check(
            Command::DiskUsage.title(),
            self.pane().map.is_some(),
            Message::Command(Command::DiskUsage),
        )
        .when(self.offers_map())
    }

    pub(super) fn map_entry_of(&self, folder: &Path) -> Option<MenuEntry> {
        self.chooser.is_none().then(|| {
            item(
                Command::DiskUsage.title(),
                "chart-pie",
                Message::MapFolder(folder.to_path_buf()),
            )
        })
    }
}
