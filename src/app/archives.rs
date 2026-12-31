use super::closing::WAITING;
use super::dialog::{ChooseFor, Dialog, Password, PasswordFor};
use super::effect::{Effect, Env, JobSpec, empty_done, failed, panel_picture};
use super::jobs::Job;
use super::lookups::{Lookup, Next, Opened, Origin};
use super::menu::MenuEntry;
use super::message::{DropAction, FailureKind, JobDone, JobId, Loaded, OpenIn, PaneId};
use super::pane::{Pane, Status};
use super::{App, ToastKind, ids, lookups};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use zestfiles_core::archive::{self, Choice, Destination};
use zestfiles_core::clipboard::Files;
use zestfiles_core::config::Archives;
use zestfiles_core::entry::display_name;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::ops::{
    Answered, Conflict, Decision, Observer, OnFailure, Question, Resolution,
};
use zestfiles_core::preview::{self, Content, Preview};
use zestfiles_core::properties::Totals;
use zestfiles_core::thumbs::{self, Thumbnailer};
use zestfiles_core::trash::Trash;
use zestfiles_core::view::natural_cmp;
use zestfiles_core::{Control, Entry, Error, Progress};

const DRAG_LIMIT: u64 = 256 << 20;
const NAMES: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub enum Purpose {
    Folder(PathBuf),
    Open(PaneId),
    With(String),
    Choose,
    Clipboard,
    Drag(Vec<PathBuf>),
}

pub(super) struct Quiet;

impl Observer for Quiet {
    fn progress(&self, _: &Progress) {}

    fn conflict(&self, _: &Conflict) -> Decision {
        Decision {
            resolution: Resolution::KeepBoth,
            for_all: true,
        }
    }

    fn failure(&self, _: &Path, _: &Error) -> OnFailure {
        OnFailure::Cancel
    }
}

struct Cached<'a> {
    inner: &'a dyn Observer,
    folder: &'a Path,
    asks: bool,
}

impl Observer for Cached<'_> {
    fn progress(&self, progress: &Progress) {
        self.inner.progress(progress);
    }

    fn conflict(&self, conflict: &Conflict) -> Decision {
        self.inner.conflict(conflict)
    }

    fn failure(&self, path: &Path, error: &Error) -> OnFailure {
        self.inner.failure(path, error)
    }

    fn question(&self, question: &Question) -> Answered {
        match question.clone() {
            _ if !self.asks => Answered::default(),
            Question::Room { needed, free, .. } => self.inner.question(&Question::Room {
                folder: self.folder.to_path_buf(),
                needed,
                free,
            }),
            question => self.inner.question(&question),
        }
    }
}

pub(super) fn unpack(
    choice: &Choice,
    password: Option<&str>,
    purpose: &Purpose,
    control: &Control,
    observer: &dyn Observer,
    replaced: Option<&Trash>,
    env: &Env,
) -> JobDone {
    let reasons = |skipped: Vec<archive::Skipped>| {
        skipped
            .into_iter()
            .map(|skipped| (PathBuf::from(skipped.path), skipped.reason))
    };
    if let Purpose::Folder(folder) = purpose {
        let task = archive::Task {
            drives: &env.drives,
            replaced,
            control,
            observer,
        };
        let known = env.archives.current(&choice.archive);
        return match archive::take_out_on(&task, choice, folder, password, known.as_deref()) {
            Ok(unpacked) => {
                let outcome = unpacked.outcome;
                let mut done = JobDone {
                    targets: outcome.targets,
                    changes: outcome.changes,
                    skipped: outcome.skipped.len(),
                    cancelled: outcome.cancelled,
                    unwritten: outcome.unwritten,
                    ..empty_done()
                };
                done.failed.extend(
                    outcome
                        .failed
                        .into_iter()
                        .map(|(path, error)| (path, error.to_string())),
                );
                done.failed.extend(reasons(unpacked.skipped));
                done
            }
            Err(error) => failed(error),
        };
    }
    let read_only = matches!(
        purpose,
        Purpose::Open(_) | Purpose::With(_) | Purpose::Choose
    );
    let task = archive::Task {
        drives: &env.drives,
        replaced: None,
        control,
        observer: &Cached {
            inner: observer,
            folder: env.archives.folder(),
            asks: !matches!(purpose, Purpose::Drag(_)),
        },
    };
    match env.archives.fetch_on(&task, choice, read_only, password) {
        Ok((targets, skipped)) => JobDone {
            targets,
            failed: reasons(skipped).collect(),
            ..empty_done()
        },
        Err(error) => failed(error),
    }
}

fn chosen(file: PathBuf, inside: &Path, env: &Env) -> Choice {
    Choice {
        bytes: env
            .archives
            .known(&file)
            .map_or(0, |catalog| catalog.bytes(inside)),
        names: vec![display_name(inside)],
        inside: inside.parent().map(Path::to_path_buf).unwrap_or_default(),
        archive: file,
    }
}

pub(super) fn copy_of(path: &Path, env: &Env, control: &Control) -> Option<Result<PathBuf, Error>> {
    let (file, inside) = env.archives.split(path)?;
    let password = env.archives.password(&file);
    let choice = chosen(file, &inside, env);
    let fetched = env
        .archives
        .fetch(&choice, true, password.as_deref(), control, &Quiet);
    Some(fetched.and_then(|(targets, _)| {
        targets
            .into_iter()
            .next()
            .ok_or_else(|| Error::Invalid(format!("{} could not be read", display_name(path))))
    }))
}

pub(super) fn totals(paths: &[PathBuf], env: &Env) -> Option<Totals> {
    let mut sum = Totals::default();
    for path in paths {
        let (file, inside) = env.archives.split(path)?;
        let found = env.archives.known(&file)?.totals(&inside);
        sum.files += found.files;
        sum.folders += found.folders;
        sum.bytes = sum.bytes.saturating_add(found.bytes);
    }
    (!paths.is_empty()).then_some(sum)
}

pub(super) fn items(folder: &Path, env: &Env) -> Option<usize> {
    let (file, inside) = env.archives.split(folder)?;
    Some(env.archives.known(&file)?.count(&inside))
}

pub(super) struct Item {
    pub entry: Entry,
    pub thumbnailer: Thumbnailer,
}

pub(super) fn item_of(
    entry: &Entry,
    control: &Control,
    env: &Env,
) -> Option<Result<Item, Preview>> {
    let (file, inside) = env.archives.split(&entry.path)?;
    Some(if entry.is_dir() {
        Err(folder_preview(&file, &inside, env))
    } else if archive::is_quick(&file, entry.size) {
        real_item(entry, control, env)
    } else {
        Err(note("Not shown, the item or its archive is too large"))
    })
}

fn folder_preview(file: &Path, inside: &Path, env: &Env) -> Preview {
    let listed = env
        .archives
        .known(file)
        .and_then(|catalog| catalog.entries(file, inside).ok());
    let mut names: Vec<String> = listed
        .into_iter()
        .flatten()
        .map(|entry| entry.name)
        .collect();
    names.sort_by(|a, b| natural_cmp(a, b, false));
    let total = names.len();
    names.truncate(NAMES);
    Preview {
        content: Content::Folder { names, total },
        details: Vec::new(),
    }
}

fn real_item(entry: &Entry, control: &Control, env: &Env) -> Result<Item, Preview> {
    let real = copy_of(&entry.path, env, control)
        .unwrap_or(Err(Error::Cancelled))
        .and_then(|path| zestfiles_core::entry::read(&path));
    match real {
        Ok(entry) => {
            let cache = entry.path.parent().and_then(Path::parent);
            let cache = cache.unwrap_or_else(|| env.archives.folder());
            Ok(Item {
                thumbnailer: Thumbnailer {
                    cache: cache.join("thumbnails"),
                    programs: env.thumbnailer.programs.clone(),
                },
                entry,
            })
        }
        Err(Error::PasswordNeeded | Error::WrongPassword) => {
            Err(note("Open the item to enter the password"))
        }
        Err(error) => Err(note(error.to_string())),
    }
}

fn note(text: impl Into<String>) -> Preview {
    Preview {
        content: Content::None,
        details: vec![("Preview".into(), text.into())],
    }
}

pub(super) fn show_preview(
    entry: &Entry,
    picture: Option<thumbs::Size>,
    control: &Control,
    env: &Env,
    loaded: &dyn Fn(Loaded),
) -> bool {
    let Some(item) = item_of(entry, control, env) else {
        return false;
    };
    let show = |preview| {
        if !control.is_cancelled() {
            loaded(Loaded::Preview(entry.path.clone(), Box::new(preview)));
        }
    };
    let item = match item {
        Ok(item) => item,
        Err(preview) => {
            show(preview);
            return true;
        }
    };
    show(preview::load(&item.entry, control).unwrap_or_else(|error| note(error.to_string())));
    let picture =
        picture.and_then(|size| panel_picture(&item.entry, size, control, &item.thumbnailer));
    if let Some(picture) = picture
        && !control.is_cancelled()
    {
        loaded(Loaded::PreviewPicture(entry.path.clone(), picture));
    }
    true
}

impl App {
    pub(super) fn in_archive(&self, paths: &[PathBuf]) -> bool {
        paths
            .first()
            .is_some_and(|path| self.env.archives.split(path).is_some())
    }

    pub fn place_of(&self, location: &Location) -> Option<PathBuf> {
        match location {
            Location::Path(path) => Some(path.clone()),
            other => other.place().map(|path| self.env.archives.shown(&path)),
        }
    }

    pub(super) fn settled(&self, location: Location) -> Location {
        match location.place() {
            Some(place) => match self.env.archives.folder_at(&place) {
                Some((file, inside)) => Location::Archive { file, inside },
                None => location,
            },
            None => location,
        }
    }

    pub(super) fn above(&self, location: &Location) -> Option<Location> {
        if let Location::Archive { file, inside } = location
            && inside.as_os_str().is_empty()
            && let Some((outer, inside)) = self.env.archives.origin(file)
        {
            return Some(Location::Archive {
                file: outer,
                inside: inside.parent()?.to_path_buf(),
            });
        }
        location.parent()
    }

    pub(super) fn lasting(&self, location: &Location) -> Location {
        let mut location = location.clone();
        while let Location::Archive { file, .. } = &location
            && let Some((outer, inside)) = self.env.archives.origin(file)
        {
            location = Location::Archive {
                file: outer,
                inside: inside.parent().map(Path::to_path_buf).unwrap_or_default(),
            };
        }
        location
    }

    pub(super) fn real_folder(&self, pane: &Pane) -> Option<PathBuf> {
        match self.lasting(pane.location()) {
            Location::Path(path) => Some(path),
            Location::Archive { file, .. } => file.parent().map(Path::to_path_buf),
            _ => None,
        }
    }

    pub(super) fn beside(&self, pane: &Pane) -> Option<PathBuf> {
        self.real_folder(pane)
            .filter(|folder| !self.is_in_trash(folder))
    }

    pub(super) fn is_nested(&self, file: &Path) -> bool {
        self.env.archives.origin(file).is_some()
    }

    pub(super) fn archive_at(&self, path: &Path) -> Option<PathBuf> {
        let mut panes = self.tab().panes.iter();
        panes.find_map(|pane| match self.lasting(pane.location()) {
            Location::Archive { file, .. } if path.starts_with(&file) => Some(file),
            _ => None,
        })
    }

    pub(super) fn is_copy(&self, path: &Path) -> bool {
        path.starts_with(self.env.archives.folder())
    }

    pub(super) fn close_visits(&mut self) {
        if self.drag.is_none() {
            for job in &mut self.jobs {
                if let JobSpec::Unpack {
                    purpose: Purpose::Drag(_),
                    ..
                } = job.spec
                {
                    job.control.cancel();
                }
            }
        }
        if self.drag.is_some() || self.menu.is_some() || !self.dialogs.is_empty() {
            return;
        }
        let shown: Vec<&Path> = self
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter_map(|pane| match pane.location() {
                Location::Archive { file, .. } => Some(file.as_path()),
                _ => None,
            })
            .collect();
        self.env.archives.keep_only(&shown);
    }

    pub(super) fn mount_image(&mut self, file: PathBuf) {
        if self.sidebar.busy.insert(file.clone()) {
            let open = self.asked_here(OpenIn::Here);
            self.effects.push(Effect::MountImage(file, open));
        }
    }

    fn choices(&self, paths: &[PathBuf]) -> Vec<Choice> {
        let mut choices: Vec<Choice> = Vec::new();
        for path in paths {
            let Some((file, inside)) = self.env.archives.split(path) else {
                continue;
            };
            let choice = chosen(file, &inside, &self.env);
            let same = choices
                .iter_mut()
                .find(|known| known.archive == choice.archive && known.inside == choice.inside);
            match same {
                Some(known) => {
                    known.names.extend(choice.names);
                    known.bytes = known.bytes.saturating_add(choice.bytes);
                }
                None => choices.push(choice),
            }
        }
        choices
    }

    fn take(&mut self, paths: &[PathBuf], purpose: &Purpose) -> bool {
        if !self.in_archive(paths) {
            return false;
        }
        for choice in self.choices(paths) {
            self.start_job(JobSpec::Unpack {
                password: self.env.archives.password(&choice.archive),
                purpose: purpose.clone(),
                choice,
            });
        }
        true
    }

    pub(super) fn takes_out(&mut self, spec: JobSpec) -> Option<JobSpec> {
        match spec {
            JobSpec::Transfer {
                sources, folder, ..
            } if self.in_archive(&sources) => {
                self.take(&sources, &Purpose::Folder(folder));
                None
            }
            spec => Some(spec),
        }
    }

    pub(super) fn open_inside(&mut self, entries: &[Entry], from: &Origin) -> bool {
        let paths = |folders: bool| -> Vec<PathBuf> {
            entries
                .iter()
                .filter(|entry| entry.is_dir() == folders)
                .map(|entry| entry.path.clone())
                .collect()
        };
        let (folders, files) = (paths(true), paths(false));
        if !self.in_archive(&files) && !self.in_archive(&folders) {
            return false;
        }
        self.take(&files, &Purpose::Open(from.pane));
        self.open_places(folders.into_iter().map(Location::Path), from);
        true
    }

    pub(super) fn stays(&self, from: &Origin) -> bool {
        self.find_pane(from.pane)
            .is_some_and(|pane| *pane.location() == from.location)
    }

    pub(super) fn open_places(&mut self, places: impl Iterator<Item = Location>, from: &Origin) {
        for (index, place) in places.enumerate() {
            if index == 0 && self.stays(from) {
                self.navigate(from.pane, place);
            } else {
                self.open_behind(OpenIn::NewTab, place);
            }
        }
    }

    pub(super) fn open_with_inside(&mut self, app: &str, paths: &[PathBuf]) -> bool {
        self.take(paths, &Purpose::With(app.to_string()))
    }

    pub(super) fn choose_program_inside(&mut self, paths: &[PathBuf]) -> bool {
        self.take(paths, &Purpose::Choose)
    }

    pub(super) fn sort_archives(&mut self, files: Vec<Entry>, next: Next) {
        if files.is_empty() || self.config.behaviour.archives == Archives::Open {
            self.open_files(files);
            self.archives_found(Vec::new(), next);
        } else {
            self.look_up(Lookup::Archives { files, next });
        }
    }

    pub(super) fn archives_found(&mut self, found: Vec<Opened>, next: Next) {
        let mut files = Vec::new();
        let mut archives: Vec<PathBuf> = Vec::new();
        let mut locked: HashSet<PathBuf> = HashSet::new();
        for found in found {
            match found.archive {
                Some(archive) if archives.contains(&archive) => {}
                Some(archive) => {
                    if found.locked {
                        locked.insert(archive.clone());
                    }
                    archives.push(archive);
                }
                None => files.push(found.entry),
            }
        }
        self.open_files(files);
        match next {
            Next::Open { from, folders } => {
                let extracts = self.config.behaviour.archives == Archives::Extract;
                let (extracted, browsed): (Vec<_>, Vec<_>) =
                    archives.into_iter().partition(|file| {
                        extracts && !locked.contains(file) && !self.is_in_trash(file)
                    });
                if !extracted.is_empty() {
                    self.extract(extracted, &Destination::OwnFolder);
                }
                let folders = folders.into_iter().map(Location::Path);
                self.open_places(folders.chain(browsed.into_iter().map(browse)), &from);
            }
            Next::Unpacked(id) => self.browse_unpacked(id, archives),
        }
    }

    fn browse_unpacked(&mut self, id: PaneId, archives: Vec<PathBuf>) {
        let outer = archives
            .first()
            .and_then(|file| self.env.archives.origin(file))
            .map(|(outer, _)| outer);
        let mut places = archives.into_iter().map(browse);
        let stays = self.find_pane(id).is_some_and(|pane| {
            matches!(pane.location(), Location::Archive { file, .. } if Some(file) == outer.as_ref())
        });
        if stays && let Some(place) = places.next() {
            self.navigate(id, place);
        }
        for place in places {
            self.open_behind(OpenIn::NewTab, place);
        }
    }

    pub(super) fn drag_out(&mut self, paths: &[PathBuf]) {
        if !self.native_drag {
            return;
        }
        let choices = self.choices(paths);
        let [choice] = choices.as_slice() else {
            return;
        };
        let locked = self
            .env
            .archives
            .known(&choice.archive)
            .is_none_or(|catalog| catalog.is_encrypted())
            && self.env.archives.password(&choice.archive).is_none();
        if choice.bytes <= DRAG_LIMIT && !locked {
            self.take(paths, &Purpose::Drag(paths.to_vec()));
        }
    }

    pub(super) fn waits_for_copies(&mut self) -> bool {
        let copying = self.jobs.iter().any(|job| {
            matches!(
                job.spec,
                JobSpec::Unpack {
                    purpose: Purpose::Clipboard,
                    ..
                }
            )
        });
        if copying {
            self.toast(
                ToastKind::Info,
                "The copied items are still being extracted",
            );
        }
        copying
    }

    pub(super) fn unpacked(&mut self, job: Job, done: JobDone) -> Option<(Job, JobDone)> {
        let JobSpec::Unpack {
            choice, purpose, ..
        } = &job.spec
        else {
            return Some((job, done));
        };
        if job.spec.ends_with_window() && self.is_leaving() {
            return None;
        }
        if let Some(failure) = &done.error {
            if matches!(purpose, Purpose::Drag(_)) {
                return None;
            }
            let waiting = Some((choice.clone(), purpose.clone()));
            let file = choice.archive.clone();
            if self.ask_for(&file, failure.kind, waiting) {
                self.tell(WAITING, job.title, job.started);
                return None;
            }
            return Some((job, done));
        }
        if matches!(purpose, Purpose::Folder(_)) || done.cancelled {
            return Some((job, done));
        }
        if let Some((_, reason)) = done.failed.first() {
            self.toast(ToastKind::Error, reason.clone());
        }
        let purpose = purpose.clone();
        if purpose == Purpose::Clipboard {
            self.tell_end(done.failed.is_empty(), job);
        }
        if !done.targets.is_empty() {
            self.hand_over(purpose, done.targets);
        }
        None
    }

    fn hand_over(&mut self, purpose: Purpose, targets: Vec<PathBuf>) {
        let terminal = self.config.behaviour.terminal.clone();
        match purpose {
            Purpose::Folder(_) => {}
            Purpose::Open(id) => self.look_up(Lookup::Read {
                paths: targets,
                purpose: lookups::Purpose::Unpacked(id),
            }),
            Purpose::With(app) => {
                if let Some(app) = self.apps.get(&app).cloned() {
                    self.effects
                        .push(Effect::OpenWith(Box::new(app), targets, terminal));
                }
            }
            Purpose::Choose => self.open_with(targets),
            Purpose::Clipboard => {
                let files = Files {
                    paths: targets,
                    cut: false,
                };
                self.clipboard = Some(files.clone());
                self.effects.push(Effect::CopyFiles(files));
            }
            Purpose::Drag(paths) => {
                let native = self.native_drag;
                if let Some(drag) = &mut self.drag
                    && native
                    && drag.own
                    && !drag.native
                    && drag.paths == paths
                {
                    drag.native = true;
                    self.effects.push(Effect::StartDrag(targets));
                }
            }
        }
    }

    fn ask_for(
        &mut self,
        file: &Path,
        kind: FailureKind,
        waiting: Option<(Choice, Purpose)>,
    ) -> bool {
        if !matches!(
            kind,
            FailureKind::PasswordNeeded | FailureKind::WrongPassword
        ) {
            return false;
        }
        self.env.archives.set_password(file, None);
        let asked = self.dialogs.iter().any(|dialog| {
            matches!(dialog, Dialog::Password(Password { purpose: PasswordFor::Archive { file: known, .. }, .. }) if known == file)
        });
        if asked && waiting.is_none() {
            return true;
        }
        self.dialogs.push(Dialog::Password(Password {
            purpose: PasswordFor::Archive {
                file: file.to_path_buf(),
                waiting,
            },
            password: String::new(),
            shown: false,
            wrong: kind == FailureKind::WrongPassword,
            busy: false,
        }));
        self.effects.push(Effect::Focus(ids::dialog()));
        true
    }

    pub(super) fn not_listed(&mut self, id: PaneId, kind: FailureKind) {
        let here = self.tab().panes.iter().find(|pane| pane.id == id);
        if let Some(Location::Archive { file, .. }) = here.map(|pane| pane.location().clone()) {
            self.ask_for(&file, kind, None);
        }
    }

    pub(super) fn unlock_archive(
        &mut self,
        file: &Path,
        waiting: Option<(Choice, Purpose)>,
        password: String,
    ) {
        self.env.archives.set_password(file, Some(password.clone()));
        if let Some((choice, purpose)) = waiting {
            self.start_job(JobSpec::Unpack {
                choice,
                password: Some(password),
                purpose,
            });
        }
        let closed: Vec<PaneId> = self
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter(|pane| matches!(pane.status, Status::Failed(_)))
            .filter(|pane| matches!(pane.location(), Location::Archive { file: known, .. } if known == file))
            .map(|pane| pane.id)
            .collect();
        for id in closed {
            self.load(id);
        }
    }

    pub(super) fn archive_command(&mut self, command: Command) -> bool {
        let Location::Archive { file, inside } = self.pane().location().clone() else {
            return false;
        };
        let selected = self.pane().selected_paths();
        let folder = self.real_folder(self.pane());
        let beside = self.beside(self.pane());
        match command {
            Command::Cut
            | Command::Paste
            | Command::PasteLink
            | Command::PasteInto
            | Command::MoveTo
            | Command::MoveToOtherPane
            | Command::Duplicate
            | Command::CreateLink
            | Command::Rename
            | Command::NewFolder
            | Command::NewFolderWithSelection
            | Command::NewFile
            | Command::Trash
            | Command::Delete
            | Command::Compress => self.toast(
                ToastKind::Error,
                "Archives are read-only here. Extract the items to change them",
            ),
            Command::AddBookmark => {
                self.toast(
                    ToastKind::Error,
                    "Folders in an archive cannot be bookmarked",
                );
            }
            Command::ChangeIcon => {
                self.toast(
                    ToastKind::Error,
                    "Folders in an archive have no icon of their own",
                );
            }
            Command::SetWallpaper => {
                self.toast(
                    ToastKind::Error,
                    "Extract the picture to use it as the wallpaper",
                );
            }
            Command::Copy => {
                self.take(&selected, &Purpose::Clipboard);
            }
            Command::CopyPath if selected.is_empty() => {
                if let Some(place) = self.place_of(&Location::Archive { file, inside }) {
                    self.effects
                        .push(Effect::CopyText(place.to_string_lossy().into_owned()));
                }
            }
            Command::Search => self.open_filter(),
            Command::Properties if selected.is_empty() => {
                if !self.is_nested(&file) {
                    self.look_up(Lookup::Read {
                        paths: vec![file],
                        purpose: lookups::Purpose::Properties,
                    });
                }
            }
            Command::OpenTerminal => {
                if let Some(folder) = folder {
                    self.effects.push(Effect::Terminal(
                        folder,
                        self.config.behaviour.terminal.clone(),
                    ));
                }
            }
            Command::OpenWith if !selected.is_empty() => {
                let paths = self.paths_to_open_with();
                if self.pane().selected().into_iter().all(Entry::is_dir) {
                    self.toast(
                        ToastKind::Info,
                        "Extract the folder to open it with another program",
                    );
                } else {
                    self.open_with(paths);
                }
            }
            Command::ExtractHere | Command::ExtractTo if !selected.is_empty() => match beside {
                Some(folder) if command == Command::ExtractHere => {
                    self.take(&selected, &Purpose::Folder(folder));
                }
                _ => self.choose_folder(ChooseFor::Transfer {
                    action: DropAction::Copy,
                    paths: selected,
                }),
            },
            Command::ExtractHere | Command::ExtractToFolder
                if beside.is_none() || self.is_nested(&file) =>
            {
                self.choose_folder(ChooseFor::Extract(vec![file]));
            }
            Command::ExtractHere => self.extract(vec![file], &Destination::Here),
            Command::ExtractToFolder => self.extract(vec![file], &Destination::OwnFolder),
            Command::ExtractTo => self.choose_folder(ChooseFor::Extract(vec![file])),
            Command::ExtractAndTrash if !selected.is_empty() => self.toast(
                ToastKind::Error,
                "Clear the selection to extract everything and move the archive to the trash",
            ),
            Command::ExtractAndTrash if beside.is_none() || self.is_nested(&file) => self.toast(
                ToastKind::Error,
                "This archive cannot be moved to the trash from here",
            ),
            Command::ExtractAndTrash => self.extract_and_trash(vec![file]),
            _ => return false,
        }
        true
    }

    pub(super) fn sealed(&self, entries: &[Entry]) -> Option<String> {
        let inside = entries
            .first()
            .is_some_and(|entry| self.env.archives.split(&entry.path).is_some());
        inside.then(|| "Items in an archive cannot be changed here.".to_string())
    }

    pub(super) fn refuses_action(&mut self) -> bool {
        let inside = matches!(self.pane().location(), Location::Archive { .. });
        if inside {
            self.toast(
                ToastKind::Error,
                "Extract the items to use your own actions on them",
            );
        }
        inside
    }

    pub(super) fn takes_several(&self, job: JobId) -> Option<bool> {
        let job = self.jobs.iter().find(|known| known.id == job)?;
        match &job.spec {
            JobSpec::Unpack { choice, .. } => Some(choice.names.len() > 1),
            _ => None,
        }
    }

    pub(super) fn extract_all_entries(&self, file: &Path) -> Vec<MenuEntry> {
        let own = format!("Extract all to “{}/”", archive::stem(file));
        let beside = self.beside(self.pane()).is_some() && !self.is_nested(file);
        vec![
            self.entry_as(Command::ExtractHere, "Extract all here")
                .when(beside),
            self.entry_as(Command::ExtractToFolder, &own).when(beside),
            self.entry_as(Command::ExtractTo, "Extract all to…"),
            self.entry_as(
                Command::ExtractAndTrash,
                "Extract all here and trash the archive",
            )
            .when(beside),
        ]
    }

    pub(super) fn archive_menu(&self, selected: &[&Entry]) -> Option<Vec<MenuEntry>> {
        let pane = self.pane();
        let Location::Archive { file, .. } = pane.location() else {
            return None;
        };
        let nested = self.is_nested(file);
        let ready = pane.status == Status::Ready;
        if selected.is_empty() {
            let mut entries = self.extract_all_entries(file);
            entries.extend([
                MenuEntry::Separator,
                self.entry_for(Command::SelectAll)
                    .when(ready && !pane.is_empty()),
                self.sort_menu(),
                self.group_menu(),
                self.view_menu(),
                MenuEntry::Separator,
                self.entry_for(Command::CopyPath),
                self.entry_for(Command::Properties).when(!nested),
            ]);
            return Some(entries);
        }
        let folders = selected.iter().all(|entry| entry.is_dir());
        let files = selected.iter().all(|entry| !entry.is_dir());
        let mut entries = vec![self.entry_for(Command::Open)];
        if folders {
            entries.push(self.entry_for(Command::OpenInNewTab));
            entries.push(self.entry_for(Command::OpenInNewWindow).when(!nested));
            entries.push(self.entry_for(Command::OpenInOtherPane));
        }
        if files {
            entries.push(self.open_with_menu(selected));
        }
        if selected.len() == 1 {
            entries.push(self.entry_for(Command::QuickLook));
        }
        entries.extend([
            MenuEntry::Separator,
            self.entry_as(Command::ExtractHere, "Extract here")
                .when(self.beside(self.pane()).is_some()),
            self.entry_as(Command::ExtractTo, "Extract to…"),
            MenuEntry::Separator,
            self.entry_for(Command::Copy),
            self.send_menu(DropAction::Copy, &pane.selected_paths()),
            MenuEntry::Submenu {
                label: "Copy as text".into(),
                icon: "",
                entries: vec![
                    self.entry_for(Command::CopyPath),
                    self.entry_for(Command::CopyName),
                ],
            },
            MenuEntry::Separator,
            self.entry_for(Command::Properties),
        ]);
        Some(entries)
    }
}

pub(super) fn browse(file: PathBuf) -> Location {
    Location::Archive {
        file,
        inside: PathBuf::new(),
    }
}
