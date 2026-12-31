use super::again::GoOn;
use super::archives::Purpose;
use super::dialog::{Confirm, Dialog, Properties};
use super::effect::{Effect, Env, JobSpec, empty_done, failed, kind};
use super::jobs::Job;
use super::menu::MenuEntry;
use super::message::{DropAction, JobDone, Message, PaneId};
use super::pane::Pane;
use super::turns;
use super::{App, ToastKind};
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use zestfiles_core::administrator::{Access, Caller, Done, Planner};
use zestfiles_core::archive::{self, Destination};
use zestfiles_core::common::{is_read_only_drive, is_writable};
use zestfiles_core::entry::display_name;
use zestfiles_core::format::count;
use zestfiles_core::keymap::Command;
use zestfiles_core::ops::{Observer, Transfer, free_name};
use zestfiles_core::rename::Preview;
use zestfiles_core::{Control, Error};

#[derive(Clone, Debug)]
pub enum Task {
    Usual(Box<JobSpec>),
    Rename(Vec<(PathBuf, String)>),
    Folder {
        parent: PathBuf,
        name: String,
    },
    File {
        parent: PathBuf,
        name: String,
        template: Option<PathBuf>,
        contents: Option<Vec<u8>>,
    },
    Access(Vec<(Vec<PathBuf>, Access)>),
}

struct Stage(PathBuf);

type Missing = Vec<(PathBuf, String)>;

fn parent(path: &Path) -> PathBuf {
    path.parent().unwrap_or(Path::new("/")).to_path_buf()
}

fn parents(paths: &[PathBuf]) -> Vec<PathBuf> {
    let found: BTreeSet<PathBuf> = paths.iter().map(|path| parent(path)).collect();
    found.into_iter().collect()
}

fn changed_folders(spec: &JobSpec) -> Vec<PathBuf> {
    match spec {
        JobSpec::Transfer {
            action,
            sources,
            folder,
        } => {
            let mut folders = vec![folder.clone()];
            if *action == DropAction::Move {
                folders.extend(parents(sources));
            }
            folders
        }
        JobSpec::Duplicate(paths) | JobSpec::Trash(paths) | JobSpec::Delete(paths) => {
            parents(paths)
        }
        JobSpec::Gather {
            parent, sources, ..
        } => {
            let mut folders = parents(sources);
            folders.push(parent.clone());
            folders
        }
        JobSpec::Unpack {
            purpose: Purpose::Folder(folder),
            ..
        } => vec![folder.clone()],
        spec => turns::packed(spec)
            .map(Path::to_path_buf)
            .into_iter()
            .collect(),
    }
}

impl Stage {
    fn new(folder: &Path) -> Result<Self, Error> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let at = |path: &Path, source| Error::Io {
            path: path.to_path_buf(),
            source,
        };
        for old in fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = old.file_name().to_string_lossy().into_owned();
            let owner = name.split('-').next().unwrap_or_default().to_string();
            if owner.parse::<u32>().is_ok() && !Path::new("/proc").join(owner).exists() {
                archive::clear(&old.path());
            }
        }
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = folder.join(format!("{}-{number}", std::process::id()));
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&path)
            .map_err(|error| at(&path, error))?;
        let path = path.canonicalize().map_err(|error| at(&path, error))?;
        Ok(Self(path))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        archive::clear(&self.0);
    }
}

impl Task {
    pub fn title(&self, home: &Path) -> String {
        let title = match self {
            Self::Usual(spec) => spec.title(home),
            Self::Rename(names) => match names.as_slice() {
                [(path, name)] => format!("Rename “{}” to “{name}”", display_name(path)),
                many => format!("Rename {}", count(many.len(), "item", "items")),
            },
            Self::Folder { name, .. } | Self::File { name, .. } => format!("Create “{name}”"),
            Self::Access(changes) => {
                let paths: BTreeSet<&PathBuf> =
                    changes.iter().flat_map(|(paths, _)| paths).collect();
                format!(
                    "Change the access to {}",
                    count(paths.len(), "item", "items")
                )
            }
        };
        format!("{title} as administrator")
    }

    pub fn touched(&self) -> Vec<PathBuf> {
        match self {
            Self::Usual(spec) => match &**spec {
                JobSpec::Transfer { sources, .. }
                | JobSpec::Duplicate(sources)
                | JobSpec::Delete(sources)
                | JobSpec::Gather { sources, .. } => sources.clone(),
                _ => Vec::new(),
            },
            Self::Rename(names) => names.iter().map(|(path, _)| path.clone()).collect(),
            Self::Folder { parent, name } | Self::File { parent, name, .. } => {
                vec![parent.join(name)]
            }
            Self::Access(changes) => changes
                .iter()
                .flat_map(|(paths, _)| paths.clone())
                .collect(),
        }
    }

    fn plan(
        self,
        planner: &mut Planner<'_>,
        control: &Control,
        observer: &dyn Observer,
        env: &Env,
    ) -> Result<(Option<Stage>, Missing), Error> {
        let mut missing = Vec::new();
        let mut stage = None;
        match self {
            Self::Rename(names) => planner.rename(&names)?,
            Self::Folder { parent, name } => {
                planner.new_folder(&parent, &name)?;
            }
            Self::File {
                parent,
                name,
                template,
                contents: None,
            } => planner.new_file(&parent, &name, template.as_deref())?,
            Self::File {
                parent,
                name,
                contents: Some(contents),
                ..
            } => {
                let place = stage.insert(Stage::new(&env.staging)?);
                let file = place.0.join("contents");
                fs::write(&file, contents)
                    .and_then(|()| fs::set_permissions(&file, fs::Permissions::from_mode(0o644)))
                    .map_err(|source| Error::Io {
                        path: file.clone(),
                        source,
                    })?;
                planner.new_file(&parent, &free_name(&parent, &name), Some(&file))?;
            }
            Self::Access(changes) => {
                for (paths, access) in changes {
                    planner.access(&paths, access)?;
                }
            }
            Self::Usual(spec) => match *spec {
                JobSpec::Transfer {
                    action,
                    sources,
                    folder,
                } => planner.transfer(kind(action), &sources, &folder)?,
                JobSpec::Duplicate(sources) => {
                    for source in sources {
                        let folder = parent(&source);
                        planner.transfer(Transfer::Copy, &[source], &folder)?;
                    }
                }
                JobSpec::Delete(paths) => planner.delete(&paths)?,
                JobSpec::Gather {
                    parent,
                    name,
                    sources,
                } => planner.gather(&parent, &name, &sources)?,
                JobSpec::Compress {
                    sources,
                    target,
                    compression,
                } => {
                    let place = stage.insert(Stage::new(&env.staging)?);
                    let made = place.0.join(target.file_name().unwrap_or_default());
                    let progress = |progress: &_| observer.progress(progress);
                    let made = archive::create(&sources, &made, &compression, control, &progress)?;
                    planner.place(&made, &parent(&target))?;
                }
                JobSpec::Extract {
                    archive,
                    destination,
                    password,
                    trash: false,
                } => {
                    let place = stage.insert(Stage::new(&env.staging)?);
                    let own = place.0.join(archive::own_folder(&archive));
                    fs::create_dir(&own).map_err(|source| Error::Io {
                        path: own.clone(),
                        source,
                    })?;
                    let task = archive::Task {
                        drives: &env.drives,
                        replaced: None,
                        control,
                        observer,
                    };
                    let extracted = archive::extract_on(
                        &task,
                        &archive,
                        &Destination::Folder(own.clone()),
                        password.as_deref(),
                        env.archives.current(&archive).as_deref(),
                    )?;
                    let skipped = extracted.skipped.into_iter();
                    missing.extend(skipped.map(|item| (item.path.into(), item.reason)));
                    let spread = match (&destination, extracted.created.as_slice()) {
                        (Destination::Folder(_), _) | (Destination::Here, [_]) => true,
                        (Destination::OwnFolder, [only]) => {
                            only.is_dir() && only.file_name() == own.file_name()
                        }
                        _ => false,
                    };
                    let folder = match destination {
                        Destination::Folder(folder) => folder,
                        _ => parent(&archive),
                    };
                    if spread {
                        for item in &extracted.created {
                            planner.place(item, &folder)?;
                        }
                    } else {
                        planner.place(&own, &folder)?;
                    }
                }
                _ => {
                    return Err(Error::Invalid(
                        "This cannot be done as administrator".into(),
                    ));
                }
            },
        }
        Ok((stage, missing))
    }
}

fn carry_out(
    task: Task,
    control: &Control,
    observer: &dyn Observer,
    env: &Env,
) -> Result<Done, Error> {
    let caller = match &env.administrator {
        Some(caller) => caller.clone(),
        None => Caller::system()?,
    };
    let mut planner = Planner::new(control, observer);
    let (_stage, missing) = task.plan(&mut planner, control, observer, env)?;
    let mut done = planner.carry_out(&caller)?;
    done.failed.extend(missing);
    Ok(done)
}

pub(super) fn work(task: Task, control: &Control, observer: &dyn Observer, env: &Env) -> JobDone {
    let mut touched = task.touched();
    let result = carry_out(task, control, observer, env);
    if let Ok(done) = &result {
        touched.extend(done.targets.iter().cloned());
    }
    match result {
        Ok(done) => JobDone {
            targets: done.targets,
            skipped: done.skipped,
            failed: done.failed,
            cancelled: done.cancelled,
            touched,
            ..empty_done()
        },
        Err(error) => JobDone {
            touched,
            ..failed(error)
        },
    }
}

impl JobSpec {
    pub fn plain(&self) -> &Self {
        match self {
            Self::Administrator(Task::Usual(spec)) => spec,
            spec => spec,
        }
    }
}

impl Pane {
    pub fn can_change(&self) -> bool {
        self.writable || self.administrator
    }

    pub fn needs_administrator(&self) -> bool {
        self.folder().is_some() && self.is_listed() && !self.can_change()
    }

    pub(super) fn administers(&self, folder: &Path) -> bool {
        self.administrator
            && self.folder().is_some_and(|own| {
                folder == own || (folder.starts_with(own) && !is_writable(folder))
            })
    }
}

impl Properties {
    pub fn owner(&self) -> Option<u32> {
        let first = self.entries.first()?.uid;
        let same = self.entries.iter().all(|entry| entry.uid == first);
        same.then_some(first)
    }

    pub fn owner_change(&self) -> Option<(Vec<PathBuf>, u32)> {
        self.accounts.as_ref()?;
        let owner = match self.new_owner {
            Some(owner) => owner,
            None if self.group_inside => self.owner()?,
            None => return None,
        };
        let paths: Vec<PathBuf> = self
            .entries
            .iter()
            .filter(|entry| entry.uid != owner || self.group_inside && entry.is_dir())
            .map(|entry| entry.path.clone())
            .collect();
        (!paths.is_empty()).then_some((paths, owner))
    }

    fn access_changes(&self) -> Vec<(Vec<PathBuf>, Access)> {
        let mut changes = Vec::new();
        if let Some((paths, owner)) = self.owner_change() {
            let access = Access {
                owner: Some(owner),
                inside: self.group_inside,
                ..Access::default()
            };
            changes.push((paths, access));
        }
        if let Some(change) = self.group_change() {
            let access = Access {
                group: Some(change.group),
                inside: change.inside,
                ..Access::default()
            };
            changes.push((change.paths, access));
        }
        for change in self.mode_changes() {
            let mode = change.mode;
            let access = Access {
                files: Some(if change.inside { mode & 0o666 } else { mode }),
                folders: Some(mode),
                inside: change.inside,
                ..Access::default()
            };
            changes.push((change.paths, access));
        }
        changes
    }
}

impl App {
    pub(super) fn is_administered(&self, folder: &Path) -> bool {
        self.tab().panes.iter().any(|pane| pane.administers(folder))
    }

    pub(super) fn as_administrator(&mut self, spec: JobSpec) -> Option<JobSpec> {
        let folders = changed_folders(&spec);
        if !folders.iter().any(|folder| self.is_administered(folder)) {
            return Some(spec);
        }
        match spec {
            JobSpec::Trash(paths) => {
                self.dialogs.push(Dialog::Confirm(Confirm::Delete(paths)));
                None
            }
            JobSpec::Transfer { .. }
            | JobSpec::Duplicate(_)
            | JobSpec::Delete(_)
            | JobSpec::Gather { .. }
            | JobSpec::Extract { trash: false, .. }
            | JobSpec::Compress { .. } => Some(JobSpec::Administrator(Task::Usual(spec.into()))),
            _ => {
                self.toast(
                    ToastKind::Error,
                    "This cannot be done as administrator. Put the files in a folder of your own \
                     first and move them from there",
                );
                None
            }
        }
    }

    pub(super) fn create(&mut self, effect: Effect) {
        let task = match &effect {
            Effect::NewFolder { parent, name, .. } if self.is_administered(parent) => {
                Task::Folder {
                    parent: parent.clone(),
                    name: name.clone(),
                }
            }
            Effect::NewFile {
                parent,
                name,
                template,
                contents,
                ..
            } if self.is_administered(parent) => Task::File {
                parent: parent.clone(),
                name: name.clone(),
                template: template.clone(),
                contents: contents.clone(),
            },
            _ => {
                self.effects.push(effect);
                return;
            }
        };
        if matches!(self.dialogs.last(), Some(Dialog::New(new)) if new.busy) {
            self.dialogs.pop();
        }
        self.start_job(JobSpec::Administrator(task));
    }

    pub(super) fn renames_as_administrator(&mut self, previews: &[Preview]) -> bool {
        let names: Vec<(PathBuf, String)> = previews
            .iter()
            .filter(|preview| preview.changed())
            .map(|preview| (preview.path.clone(), preview.new.clone()))
            .collect();
        self.renamed_as_administrator(names)
    }

    pub(super) fn renamed_as_administrator(&mut self, names: Vec<(PathBuf, String)>) -> bool {
        let wanted = names
            .iter()
            .any(|(path, _)| self.is_administered(&parent(path)));
        if wanted {
            self.start_job(JobSpec::Administrator(Task::Rename(names)));
        }
        wanted
    }

    pub(super) fn access_as_administrator(&mut self, properties: &Properties) {
        let changes = properties.access_changes();
        if !changes.is_empty() {
            self.start_job(JobSpec::Administrator(Task::Access(changes)));
        }
    }

    pub fn may_administer(&self, pane: &Pane) -> bool {
        self.chooser.is_none() && pane.needs_administrator()
    }

    pub(super) fn toggle_administrator(&mut self) {
        if self.pane().administrator {
            self.pane_mut().administrator = false;
            self.toast(
                ToastKind::Info,
                "Changes are made with your own rights again",
            );
            return;
        }
        let pane = self.pane();
        let folder = pane
            .folder()
            .filter(|_| !pane.searches_elsewhere())
            .map(Path::to_path_buf);
        let Some(folder) = folder.filter(|folder| !self.env.outside.is_remote(folder)) else {
            self.toast(
                ToastKind::Error,
                "Only folders on this computer can be changed as administrator",
            );
            return;
        };
        if is_read_only_drive(&folder) {
            self.toast(
                ToastKind::Error,
                "The drive of this folder is mounted read-only. An administrator cannot change \
                 it either",
            );
            return;
        }
        if self.env.administrator.is_none()
            && let Err(error) = Caller::system()
        {
            self.toast(ToastKind::Error, error.to_string());
            return;
        }
        self.pane_mut().administrator = true;
        self.toast(
            ToastKind::Info,
            "Changes in this folder are made as administrator. The password is asked for each task",
        );
    }

    pub(super) fn check_administrator(&mut self, id: PaneId) {
        let Some(pane) = self.find_pane(id).filter(|pane| pane.administrator) else {
            return;
        };
        let outside = &self.env.outside;
        let stays = !pane.writable
            && pane
                .folder()
                .is_some_and(|folder| !outside.is_remote(folder));
        if let Some(pane) = self.find_pane_mut(id) {
            pane.administrator = stays;
        }
    }

    pub(super) fn toast_read_only(&mut self, problem: String) {
        let offer = || {
            let command = Message::Command(Command::Administrator);
            ("As administrator".into(), command)
        };
        let action = self.may_administer(self.pane()).then(offer);
        self.toast_with(ToastKind::Error, problem, action);
    }

    pub(super) fn administrator_entry(&self) -> MenuEntry {
        let mut entry = self.entry_for(Command::Administrator);
        if let MenuEntry::Item { checked, .. } = &mut entry {
            *checked = Some(self.pane().administrator);
        }
        entry
    }

    pub(super) fn administrator_offer(&self) -> Option<MenuEntry> {
        let pane = self.pane();
        let others = || {
            pane.folder().is_some() && pane.selected().into_iter().any(super::access::is_of_others)
        };
        let offered = pane.administrator || self.may_administer(pane) || others();
        (offered && self.chooser.is_none()).then(|| self.administrator_entry())
    }

    pub(super) fn offer_administrator(
        &self,
        job: &Job,
        done: &JobDone,
    ) -> Option<(String, Message)> {
        let spec = &job.spec;
        let (JobSpec::Delete(paths) | JobSpec::Transfer { sources: paths, .. }) = spec else {
            return None;
        };
        let remote = |path: &Path| self.env.outside.is_remote(path);
        let folder = spec.copied().map(|(_, folder)| folder);
        if !done.denied
            || done.cancelled
            || paths.first().is_none_or(|path| remote(path))
            || folder.is_some_and(remote)
        {
            return None;
        }
        let spec = match spec {
            JobSpec::Delete(paths) => {
                let left = paths.iter().filter(|path| path.symlink_metadata().is_ok());
                JobSpec::Delete(left.cloned().collect())
            }
            JobSpec::Transfer {
                action,
                sources,
                folder,
            } => {
                let failed = |source: &&PathBuf| {
                    done.again
                        .iter()
                        .any(|item| item.source.starts_with(source))
                };
                JobSpec::Transfer {
                    action: *action,
                    sources: sources.iter().filter(failed).cloned().collect(),
                    folder: folder.clone(),
                }
            }
            _ => return None,
        };
        let (JobSpec::Delete(paths) | JobSpec::Transfer { sources: paths, .. }) = &spec else {
            return None;
        };
        if paths.is_empty() {
            return None;
        }
        if self.env.administrator.is_none() && Caller::system().is_err() {
            return None;
        }
        Some((
            "As administrator".into(),
            Message::GoOn(Box::new(GoOn {
                spec: JobSpec::Administrator(Task::Usual(spec.into())),
                cut: job.clears_clipboard,
            })),
        ))
    }
}
