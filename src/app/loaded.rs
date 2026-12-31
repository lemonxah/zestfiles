use super::closing::WAITING;
use super::dialog::{Connect, Dialog, DialogMessage, Password, PasswordFor};
use super::effect::{DISKS, Effect, JobSpec, MOUNTS};
use super::folder_icon;
use super::jobs::Job;
use super::message::{Failure, FailureKind, JobDone, Loaded, Message, OpenIn, PaneId};
use super::pane::Pane;
use super::{App, Thumb, ToastKind, again, ids};
use crate::ui::icons::Icons;
use crate::ui::style::Style;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use zestfiles_core::entry::display_name;
use zestfiles_core::format::count;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::undo::{self, Change, Record};

fn lowered(title: &str) -> String {
    let mut letters = title.chars();
    letters
        .next()
        .map(|first| first.to_lowercase().chain(letters).collect())
        .unwrap_or_default()
}

fn touched(changes: &[Change]) -> HashSet<PathBuf> {
    let mut folders = HashSet::new();
    let mut add = |path: &Path| {
        if let Some(parent) = path.parent() {
            folders.insert(parent.to_path_buf());
        }
    };
    for change in changes {
        match change {
            Change::Created(path)
            | Change::Mode { path, .. }
            | Change::Group { path, .. }
            | Change::Tagged { path, .. }
            | Change::Made { path, .. }
            | Change::Removed { path, .. } => add(path),
            Change::Copied { to, .. } => add(to),
            Change::Moved { from, to } => {
                add(from);
                add(to);
            }
            Change::Linked { link, .. } => add(link),
            Change::Trashed(item) | Change::Restored(item) => {
                add(&item.original);
                add(&item.file);
            }
        }
    }
    folders
}

impl App {
    pub(super) fn record(&mut self, label: impl Into<String>, changes: Vec<Change>) {
        if !changes.is_empty() {
            self.withdraw_undo();
            self.journal.push(Record {
                label: label.into(),
                changes,
            });
        }
    }

    pub(super) fn withdraw_undo(&mut self) {
        self.toasts
            .retain(|toast| !matches!(toast.action, Some((_, Message::Command(Command::Undo)))));
    }

    pub(super) fn job_done(&mut self, job: Job, done: JobDone) {
        let Some((job, done)) = self.unpacked(job, done) else {
            return;
        };
        let mut folders = touched(&done.changes);
        self.results_of_job(&job.spec, &done);
        let again = self
            .offer_administrator(&job, &done)
            .or_else(|| again::offer(&job, &done));
        if let Some((sources, folder)) = job.spec.copied() {
            folders.insert(folder.to_path_buf());
            folders.extend(
                sources
                    .iter()
                    .filter_map(|path| path.parent().map(Path::to_path_buf)),
            );
        }
        match &job.spec {
            JobSpec::Trash(paths) | JobSpec::Delete(paths) | JobSpec::Leftovers(paths) => folders
                .extend(
                    paths
                        .iter()
                        .filter_map(|path| path.parent().map(Path::to_path_buf)),
                ),
            JobSpec::Undo(record) | JobSpec::Redo(record) => {
                folders.extend(touched(&record.changes));
            }
            _ => {}
        }
        folders.extend(
            done.touched
                .iter()
                .filter_map(|path| path.parent().map(Path::to_path_buf)),
        );

        let retagged = done.changes.len();
        self.icons_after_job(&job.spec, &done);
        let moved = undo::moves(&done.changes, false);
        let trashed = done
            .changes
            .iter()
            .filter(|change| matches!(change, Change::Trashed(_)))
            .count();
        match &job.spec {
            JobSpec::Undo(_) | JobSpec::Redo(_) => {
                let undo = matches!(job.spec, JobSpec::Undo(_));
                let (reverted, remaining) = if undo {
                    (done.reverted, done.remaining)
                } else {
                    (done.remaining, done.reverted)
                };
                if let Some(record) = if undo { &reverted } else { &remaining } {
                    self.follow_changes(&record.changes, undo);
                    self.show_tags(&record.changes, undo);
                }
                if let Some(record) = reverted {
                    self.journal.finish_undo(*record);
                }
                if let Some(record) = remaining {
                    self.journal.finish_redo(*record);
                }
            }
            _ => {
                let label = lowered(&job.spec.title(&self.env.home));
                self.leave_trashed(&done.changes);
                self.record(label, done.changes);
            }
        }
        self.leave_removed(&job.spec, &moved);
        if job.clears_clipboard && done.error.is_none() && !done.cancelled {
            self.clipboard = None;
            self.effects.push(Effect::ClearClipboard);
        }

        if let JobSpec::Retag { change, .. } = &job.spec {
            self.follow_tag(change);
        }
        let folders: Vec<PathBuf> = folders.into_iter().collect();
        let pane = self.pane();
        let chose_others = match job.choices.get(&pane.id) {
            Some(before) => *before != pane.selection.choices(),
            None => pane.chose_others(),
        };
        let shown = if chose_others { &[] } else { &done.targets[..] };
        self.reload_showing(&folders, shown);
        self.effects.push(Effect::LoadPlaces);

        if let Some(note) = done.note {
            self.toast(ToastKind::Info, note);
        }
        let failures = done.failed.len();
        match (&job.spec, &done.error) {
            (
                JobSpec::Extract {
                    archive,
                    destination,
                    trash,
                    ..
                },
                Some(Failure {
                    kind: kind @ (FailureKind::PasswordNeeded | FailureKind::WrongPassword),
                    ..
                }),
            ) => {
                self.dialogs.push(Dialog::Password(Password {
                    purpose: PasswordFor::Extract {
                        archive: archive.clone(),
                        destination: destination.clone(),
                        trash: *trash,
                    },
                    password: String::new(),
                    shown: false,
                    wrong: *kind == FailureKind::WrongPassword,
                    busy: false,
                }));
                self.effects.push(Effect::Focus(ids::dialog()));
                self.tell(WAITING, job.title, job.started);
                return;
            }
            (_, Some(failure)) if failure.kind != FailureKind::Cancelled => {
                self.toast_offer(ToastKind::Error, failure.text.clone(), again);
            }
            (_, Some(_)) => self.toast(ToastKind::Info, format!("{} was cancelled", job.title)),
            _ if done.cancelled => {
                let mut text = format!("{} was cancelled", job.title);
                if done.unwritten {
                    text.push_str(
                        ". The drive may still be writing, eject it before you remove it",
                    );
                }
                self.toast_offer(ToastKind::Info, text, again);
            }
            _ if failures > 0 => {
                let (path, text) = &done.failed[0];
                let text = if path.as_os_str().is_empty() || failures == 1 {
                    text.clone()
                } else {
                    format!("{} failed. First: {text}", count(failures, "item", "items"))
                };
                self.toast_offer(ToastKind::Error, text, again);
            }
            _ if done.unwritten => self.toast(
                ToastKind::Info,
                "The drive may still be writing. Eject it before you remove it",
            ),
            (JobSpec::Trash(_), _) if trashed > 0 => self.toast_with(
                ToastKind::Success,
                format!("{} moved to trash", count(trashed, "item", "items")),
                Some(("Undo".into(), Message::Command(Command::Undo))),
            ),
            (JobSpec::Undo(record), _) => {
                self.toast(ToastKind::Success, format!("Undid {}", record.label));
            }
            (JobSpec::Redo(record), _) => {
                self.toast(ToastKind::Success, format!("Redid {}", record.label));
            }
            (JobSpec::Retag { change, .. }, _) => {
                self.toast(ToastKind::Success, super::tags::result(change, retagged))
            }
            (JobSpec::Extract { archive, .. }, _) => {
                if trashed > 0 {
                    self.toast_with(
                        ToastKind::Success,
                        format!(
                            "“{}” was extracted and moved to the trash",
                            display_name(archive)
                        ),
                        Some(("Undo".into(), Message::Command(Command::Undo))),
                    );
                }
                if self.config.behaviour.open_extracted {
                    self.go_to_archive_result(&done.targets);
                }
            }
            _ => {}
        }
        let finished = done.error.is_none() && failures == 0 && !done.cancelled;
        self.tell_end(finished, job);
    }

    pub(super) fn tell_end(&mut self, finished: bool, job: Job) {
        let state = if finished { "Finished" } else { "Not finished" };
        self.tell(state, job.title, job.started);
    }

    fn changed(&mut self, paths: &[PathBuf]) {
        let theme_file = self.theme_file();
        let trash = self.sidebar.trash_folders.clone();
        let mut folders = Vec::new();
        for path in paths {
            if *path == self.env.config_file {
                self.effects.push(Effect::LoadConfig);
            } else if *path == theme_file {
                self.effects
                    .push(Effect::LoadTheme(self.config.appearance.theme.clone()));
            } else if *path == self.env.folder_icons.file() {
                self.effects
                    .push(Effect::FolderIcon(Box::new(folder_icon::Task::Load)));
            } else if *path == self.env.bookmarks_file {
                self.effects.push(Effect::LoadPlaces);
            } else if *path == self.env.searches_file() {
                self.effects.push(Effect::LoadSearches);
            } else if path.as_path() == Path::new(MOUNTS) || path.starts_with(DISKS) {
                self.effects
                    .extend([Effect::LoadPlaces, Effect::LoadDevices, Effect::LoadShares]);
            } else if trash.iter().any(|trash| path.starts_with(trash)) {
                self.effects.push(Effect::LoadPlaces);
                folders.push(path.clone());
            } else {
                folders.push(path.clone());
                folders.extend(path.parent().map(Path::to_path_buf));
            }
        }
        if self.env.system
            && zestfiles_core::icons::watch_paths(self.icons.name())
                .iter()
                .any(|watched| paths.iter().any(|path| path.starts_with(watched)))
        {
            self.effects
                .push(Effect::LoadIcons(self.config.appearance.icon_theme.clone()));
        }
        if folders.is_empty() {
            return;
        }
        self.touch_maps(&folders);
        self.touch_comparisons(&folders);
        self.results_touched(paths);
        self.lists_touched(paths);
        if self
            .sidebar
            .bookmarks
            .iter()
            .filter_map(|bookmark| bookmark.path())
            .any(|path| folders.contains(&path))
        {
            self.effects.push(Effect::LoadPlaces);
        }
        let panes: Vec<PaneId> = self
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter(|pane| match pane.location() {
                Location::Path(_) => {
                    !pane.is_asking() && folders.iter().any(|folder| pane.shows_folder(folder))
                }
                Location::Archive { file, .. } => folders.contains(file),
                Location::Trash => folders
                    .iter()
                    .any(|folder| trash.iter().any(|trash| folder.starts_with(trash))),
                _ => false,
            })
            .map(|pane| pane.id)
            .collect();
        for id in panes {
            self.load(id);
        }
        if self.config.interface.tree {
            let hidden = self.config.view.show_hidden;
            let open: Vec<PathBuf> = self
                .sidebar
                .tree_open
                .iter()
                .filter(|folder| folders.contains(folder))
                .cloned()
                .collect();
            for folder in open {
                self.effects.push(Effect::Tree(folder, hidden));
            }
        }
    }

    fn trash_folders_found(&mut self, folders: Vec<PathBuf>) {
        if self.sidebar.trash_folders == folders {
            return;
        }
        self.sidebar.trash_folders = folders;
        self.effects.push(Effect::Watch(self.watched()));
        let panes = self.tabs.iter().flat_map(|tab| &tab.panes);
        let shown: Vec<PaneId> = panes
            .filter(|pane| *pane.location() == Location::Trash)
            .map(|pane| pane.id)
            .collect();
        for id in shown {
            self.load(id);
        }
    }

    fn renamed(&mut self, pane: PaneId, old: &Path, result: Result<(PathBuf, Change), Failure>) {
        self.renaming = self.renaming.saturating_sub(1);
        match result {
            Ok((path, change)) => {
                if let Change::Moved { from, to } = &change {
                    self.settle_rename(pane, from, to);
                }
                self.results_changed(std::slice::from_ref(&change), &[]);
                let moved_on = self.find_pane(pane).is_some_and(|pane| {
                    let old = match &change {
                        Change::Moved { from, .. } => pane.selection.contains(from),
                        _ => true,
                    };
                    !pane.selection.is_empty() && !old
                });
                self.follow_changes(std::slice::from_ref(&change), false);
                self.record(format!("rename to “{}”", display_name(&path)), vec![change]);
                match path.parent() {
                    Some(parent) if moved_on => {
                        self.reload_showing(&[parent.to_path_buf()], &[]);
                    }
                    _ => self.show_new(pane, &path),
                }
            }
            Err(failure) => {
                let hold = self.find_pane_mut(pane).and_then(|pane| pane.hold.as_mut());
                if let Some(hold) = hold {
                    hold.not_renamed(old);
                }
                self.toast(ToastKind::Error, failure.text);
            }
        }
    }

    fn renamed_several(&mut self, result: Result<Vec<Change>, Failure>) {
        self.renaming = self.renaming.saturating_sub(1);
        match result {
            Ok(changes) => {
                let folders: Vec<PathBuf> = touched(&changes).into_iter().collect();
                let targets: Vec<PathBuf> = changes
                    .iter()
                    .filter_map(|change| match change {
                        Change::Moved { to, .. } => Some(to.clone()),
                        _ => None,
                    })
                    .collect();
                let label = format!("rename {}", count(targets.len(), "item", "items"));
                let selection = &self.pane().selection;
                let still = selection.is_empty()
                    || changes.iter().any(|change| {
                        matches!(change, Change::Moved { from, .. } if selection.contains(from))
                    });
                self.results_changed(&changes, &[]);
                self.follow_changes(&changes, false);
                self.record(label, changes);
                self.reload_showing(&folders, if still { &targets } else { &[] });
            }
            Err(failure) => self.toast(ToastKind::Error, failure.text),
        }
    }

    pub(super) fn loaded(&mut self, loaded: Loaded) {
        match loaded {
            Loaded::Changed(paths) => self.changed(&paths),
            Loaded::Read(found) => self.known_read(&found),
            Loaded::ConfigSaved(config, result) => {
                if self.saving.as_ref() == Some(&*config) {
                    self.saving = None;
                }
                self.report(result);
            }
            Loaded::Config(Ok(_)) if self.saving.is_some() => {}
            Loaded::Config(Ok((config, warnings))) => {
                self.stored = (*config).clone();
                self.configure(*config, false);
                for warning in warnings {
                    self.toast(ToastKind::Error, warning);
                }
            }
            Loaded::Config(Err(failure)) => self.toast(ToastKind::Error, failure.text),
            Loaded::Theme(theme, warning) => {
                self.theme = *theme;
                self.style = Style::new(&self.theme, &self.config);
                if let Some(warning) = warning {
                    self.toast(ToastKind::Error, warning);
                }
            }
            Loaded::Icons(theme) => {
                self.icons = Icons::new(theme);
                self.effects.push(Effect::Watch(self.watched()));
            }
            Loaded::Apps(apps) => {
                self.apps = apps;
                self.refresh_applications();
            }
            Loaded::Places {
                bookmarks,
                saves,
                trash_empty,
            } => {
                match bookmarks {
                    _ if saves != self.sidebar.bookmark_saves => {}
                    Ok(bookmarks) => {
                        self.sidebar.bookmarks = bookmarks;
                        self.sidebar.bookmarks_problem = None;
                    }
                    Err(failure) => {
                        if self.sidebar.bookmarks_problem.as_ref() != Some(&failure.text) {
                            self.toast(ToastKind::Error, failure.text.clone());
                        }
                        self.sidebar.bookmarks_problem = Some(failure.text);
                    }
                }
                self.sidebar.trash_empty = trash_empty;
            }
            Loaded::MissingPlaces(missing) => self.sidebar.missing = missing,
            Loaded::TrashFolders(folders) => self.trash_folders_found(folders),
            Loaded::Searches(searches) => self.searches_loaded(searches),
            Loaded::Devices(devices) => self.devices_loaded(devices),
            Loaded::Templates(templates) => self.sidebar.templates = templates,
            Loaded::Shares(shares) => self.sidebar.shares = shares,
            Loaded::Hosts(hosts) => {
                self.sidebar.hosts = hosts;
                self.sidebar.discovering = false;
                self.sidebar.discovered = true;
            }
            Loaded::Tree(folder, hidden, children) => {
                let wanted = hidden == self.config.view.show_hidden;
                if wanted && self.sidebar.tree_open.contains(&folder) {
                    self.sidebar.tree.insert(folder, children);
                }
            }
            Loaded::Thumbnail { path, thumbnail } => match thumbnail {
                None => {
                    if self.thumbs.get(&path) == Some(&Thumb::Waiting) {
                        self.thumbs.remove(&path);
                    }
                }
                Some(file) if file.as_os_str().is_empty() => {
                    self.thumbs.insert(path, Thumb::Missing);
                }
                Some(file) => {
                    let handle = iced::widget::image::Handle::from_path(&file);
                    self.thumbs.insert(path, Thumb::Ready(file, handle));
                }
            },
            Loaded::Preview(path, preview) => {
                if self.previews(&path) {
                    self.preview = Some((path, *preview));
                }
            }
            Loaded::PreviewPicture(path, picture) => {
                if self.previews(&path) {
                    self.preview_picture = Some((path, picture));
                }
            }
            Loaded::Clipboard {
                pane,
                folder,
                link,
                contents,
            } => match contents {
                Ok(contents) => self.pasted_into(pane, folder.into(), link, contents),
                Err(failure) => self.toast(ToastKind::Error, failure.text),
            },
            Loaded::ClipboardChanged => self.clipboard = None,
            Loaded::Errand(report) => self.errand_done(report),
            Loaded::Settled(path) => {
                self.sidebar.busy.remove(&path);
                self.effects.push(Effect::LoadShares);
            }
            Loaded::OldTrash(days, found) => self.old_trash(days, found),
            Loaded::TrashCounted(items) => self.sidebar.trash_items = Some(items),
            Loaded::Arrived(open, result) => {
                self.reload_places();
                match result {
                    Ok(location) => self.go(open, location),
                    Err(failure) => self.toast(ToastKind::Error, failure.text),
                }
            }
            Loaded::Connected { uri, open, path } => {
                self.reload_places();
                self.forget_connecting(&uri);
                if let Some(waiting) = self.connecting(&uri, true)
                    && let Dialog::Connect(connect) = self.dialogs.remove(waiting)
                {
                    self.keep_password(&connect);
                    if connect.remember {
                        self.remember_server(&connect);
                    }
                }
                self.go(open, Location::Path(path));
            }
            Loaded::ConnectFailed { uri, open, failure } => {
                self.connect_failed(uri, open, failure);
            }
            Loaded::ServerShares { uri, open, shares } => {
                let connect = self.connect_dialog(uri, open);
                connect.problem = shares
                    .is_empty()
                    .then(|| "This server has no shared folders".to_string());
                connect.shares = shares;
            }
            Loaded::UnknownHost {
                uri,
                open,
                question,
            } => {
                self.connect_dialog(uri, open).question = Some(question);
                self.asked_since = Some(self.now);
            }
            Loaded::Support(support) => self.sidebar.support = support,
            Loaded::Unlocked { node, open, result } => {
                self.reload_places();
                let waiting = self.unlocking(&node);
                match result {
                    Ok(path) => {
                        if let Some(waiting) = waiting {
                            self.dialogs.remove(waiting);
                        }
                        self.go(open, Location::Path(path));
                    }
                    Err(failure) => {
                        let wrong = failure.kind == FailureKind::WrongPassword;
                        let dialog = waiting.and_then(|waiting| self.dialogs.get_mut(waiting));
                        let told = wrong && dialog.is_some();
                        if let Some(Dialog::Password(password)) = dialog {
                            password.busy = false;
                            password.wrong = wrong;
                            self.effects
                                .push(Effect::SelectText(ids::dialog(), usize::MAX));
                        }
                        if !told {
                            self.toast(ToastKind::Error, failure.text);
                        }
                    }
                }
            }
            Loaded::Created {
                pane,
                asked,
                result,
            } => match result {
                Ok((path, change)) => {
                    self.results_changed(std::slice::from_ref(&change), &[]);
                    self.record(format!("create “{}”", display_name(&path)), vec![change]);
                    if let Some(waiting) = self.waiting_new(asked) {
                        self.dialogs.remove(waiting);
                        if let Some(Dialog::Choose(_)) =
                            waiting.checked_sub(1).and_then(|at| self.dialogs.get(at))
                        {
                            if let Some(parent) = path.parent() {
                                self.reload_showing(&[parent.to_path_buf()], &[]);
                            }
                            self.dialog_message(DialogMessage::ChooseFolder(path));
                            return;
                        }
                    }
                    self.show_new(pane, &path);
                }
                Err(failure) => {
                    let waiting = self.waiting_new(asked);
                    match waiting.and_then(|waiting| self.dialogs.get_mut(waiting)) {
                        Some(Dialog::New(new)) => {
                            new.busy = false;
                            new.problem = Some(failure.text);
                            self.effects.push(Effect::Focus(ids::dialog()));
                        }
                        _ => self.toast(ToastKind::Error, failure.text),
                    }
                }
            },
            Loaded::Renamed(pane, old, result) => self.renamed(pane, &old, result),
            Loaded::BulkRenamed(result) => self.renamed_several(result),
            Loaded::NoApplication(paths) => self.open_with(paths),
            Loaded::Launched(result) => {
                self.report(result);
            }
            Loaded::Saved(result) => self.report(result),
            Loaded::Notice(text) => {
                self.toast(ToastKind::Info, text);
                self.effects.push(Effect::LoadDevices);
            }
            Loaded::NoDevices(problem) => self.no_devices(&problem),
            Loaded::Tagged {
                title,
                changes,
                files,
                problems,
            } => {
                self.record(lowered(&title), changes);
                self.tagged(files, &problems);
            }
        }
    }

    fn show_new(&mut self, pane: PaneId, path: &Path) {
        if self.find_pane(pane).is_some_and(Pane::is_asking) {
            self.reload_showing(
                &path
                    .parent()
                    .map(Path::to_path_buf)
                    .into_iter()
                    .collect::<Vec<_>>(),
                &[],
            );
            return;
        }
        if let Some(pane) = self.find_pane_mut(pane) {
            pane.select_later(vec![path.to_path_buf()]);
        }
        self.load(pane);
        if let Some(parent) = path.parent() {
            self.reload_showing(&[parent.to_path_buf()], &[path.to_path_buf()]);
        }
    }

    fn waiting_new(&self, asked: bool) -> Option<usize> {
        self.dialogs
            .iter()
            .rposition(|dialog| asked && matches!(dialog, Dialog::New(new) if new.busy))
    }

    fn reload_places(&mut self) {
        self.effects.push(Effect::LoadDevices);
        self.effects.push(Effect::LoadShares);
    }

    fn unlocking(&self, node: &Path) -> Option<usize> {
        self.dialogs.iter().rposition(|dialog| {
            matches!(
                dialog,
                Dialog::Password(Password {
                    purpose: PasswordFor::Unlock(device),
                    busy: true,
                    ..
                }) if device.node == node
            )
        })
    }

    fn connecting(&self, uri: &str, busy: bool) -> Option<usize> {
        self.dialogs.iter().rposition(|dialog| {
            matches!(dialog, Dialog::Connect(connect)
                if connect.leads_to(uri) && (connect.busy || !busy))
        })
    }

    fn connect_failed(&mut self, uri: String, open: OpenIn, failure: Failure) {
        self.forget_connecting(&uri);
        let waiting = self.connecting(&uri, true);
        if failure.kind == FailureKind::Cancelled {
            if let Some(Dialog::Connect(connect)) =
                waiting.and_then(|waiting| self.dialogs.get_mut(waiting))
            {
                connect.busy = false;
            }
            return;
        }
        let asks = matches!(
            failure.kind,
            FailureKind::PasswordNeeded | FailureKind::WrongPassword
        );
        if !asks && waiting.is_none() {
            self.toast(ToastKind::Error, failure.text);
            return;
        }
        if asks {
            self.look_for_vault();
        }
        let connect = self.connect_dialog(uri, open);
        if asks {
            connect.ask_credentials = true;
            connect.problem = if std::mem::take(&mut connect.credentials.anonymous) {
                Some("This server does not accept guests".to_string())
            } else {
                (failure.kind == FailureKind::WrongPassword)
                    .then(|| "The user name or password is wrong".to_string())
            };
            self.effects.push(Effect::Focus(ids::dialog_secret()));
        } else {
            connect.problem = Some(failure.text);
        }
    }

    fn forget_connecting(&mut self, uri: &str) {
        let text = connecting_to(uri);
        self.toasts.retain(|toast| toast.text != text);
    }

    pub(super) fn connect_dialog(&mut self, uri: String, open: OpenIn) -> &mut Connect {
        self.forget_connecting(&uri);
        let known = self
            .connecting(&uri, true)
            .or_else(|| self.connecting(&uri, false));
        let dialog = match known {
            Some(known) => self.dialogs.remove(known),
            None => Dialog::Connect(Connect {
                uri: zestfiles_core::network::normalise_uri(&uri).unwrap_or(uri),
                ..Connect::default()
            }),
        };
        self.dialogs.push(dialog);
        match self.dialogs.last_mut() {
            Some(Dialog::Connect(connect)) => {
                connect.busy = false;
                connect.open.get_or_insert(open);
                connect
            }
            _ => unreachable!("the connect dialog was just opened"),
        }
    }
}

pub(super) fn connecting_to(uri: &str) -> String {
    let shown = zestfiles_core::network::normalise_uri(uri);
    format!("Connecting to {}", shown.as_deref().unwrap_or(uri))
}
