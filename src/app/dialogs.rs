use super::dialog::{
    ChooseFolder, ChooseFor, Compress, Confirm, Connect, Dialog, DialogMessage, NewKind, Password,
    PasswordFor, Preferences, Properties, PropertiesPage, RunChoice, conflict_name,
};
use super::effect::{Answer, Effect, JobSpec};
use super::errands::Errand;
use super::files::refresh_rename;
use super::loaded::connecting_to;
use super::lookups::{Lookup, Purpose, Reason};
use super::message::{DropAction, JobId, JobMessage, Message, OpenIn};
use super::questions::{asks_in_vain, belongs};
use super::{App, ToastKind, ids, keys};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use std::path::{Path, PathBuf};
use std::time::Duration;
use zestfiles_core::Control;
use zestfiles_core::archive::{Compression, Destination};
use zestfiles_core::format::DateStyle;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::network::{Credentials, Server};
use zestfiles_core::ops::{Conflict, Decision, OnFailure, Resolution};

pub(super) const DOUBLE_CLICK: Duration = Duration::from_millis(400);

impl App {
    fn dismiss(&mut self) {
        match self.dialogs.pop() {
            Some(Dialog::Conflict { job, .. }) => self.answer(
                job,
                Answer::Decision(Decision {
                    resolution: Resolution::Cancel,
                    for_all: true,
                }),
            ),
            Some(Dialog::Failure { job, .. }) => {
                self.answer(job, Answer::Recovery(OnFailure::Cancel));
            }
            Some(Dialog::Question(asking)) => self.reply_to(asking.job, asking.escape(), true),
            Some(
                Dialog::Properties(_)
                | Dialog::Versions(_)
                | Dialog::Connect(_)
                | Dialog::BulkRename(_),
            ) => {
                self.dialog_control.cancel();
            }
            Some(Dialog::Confirm(Confirm::Overwrite(_))) => self.select_name(),
            Some(Dialog::Choose(_)) => self.stop_choosing(),
            Some(Dialog::Preferences(mut preferences)) => {
                if preferences.recording.take().is_some()
                    || preferences.action.take().is_some()
                    || preferences.server.take().is_some()
                {
                    self.dialogs.push(Dialog::Preferences(preferences));
                }
            }
            _ => {}
        }
    }

    fn answer(&mut self, job: u64, answer: Answer) {
        if let Some(job) = self.jobs.iter_mut().find(|known| known.id == job) {
            job.answer(answer);
        }
    }

    fn preferences(&mut self) -> Option<&mut Preferences> {
        match self.dialogs.last_mut() {
            Some(Dialog::Preferences(preferences)) => Some(preferences),
            _ => None,
        }
    }

    pub(super) fn properties(&mut self) -> Option<&mut Properties> {
        self.dialogs
            .iter_mut()
            .rev()
            .find_map(|dialog| match dialog {
                Dialog::Properties(properties) => Some(&mut **properties),
                _ => None,
            })
    }

    pub(super) fn dialog_message(&mut self, message: DialogMessage) {
        match message {
            DialogMessage::Close => {
                self.dismiss();
                return;
            }
            DialogMessage::Submit
            | DialogMessage::Resolve(_)
            | DialogMessage::Reply(_)
            | DialogMessage::Recover(_)
            | DialogMessage::Execute(_)
                if self.is_unread() =>
            {
                return;
            }
            DialogMessage::Submit => {
                self.submit();
                return;
            }
            DialogMessage::OpenWebsite => {
                self.dismiss();
                self.open_address(super::dialog::WEBSITE.into());
                return;
            }
            DialogMessage::TrustServer => {
                if let Some(Dialog::Connect(connect)) = self.dialogs.last()
                    && connect.question.is_some()
                    && !self.has_just_changed()
                {
                    self.connect_as_typed(connect.clone(), true);
                }
                return;
            }
            DialogMessage::Tag(message) => {
                self.tag_message(message);
                return;
            }
            DialogMessage::UseAsDefault => {
                self.effects.push(Effect::Defaults { set: true });
                return;
            }
            DialogMessage::Role(role, own) => {
                self.effects.push(Effect::Role { role, own });
                return;
            }
            DialogMessage::FileBrowser(browser) => {
                self.file_browser = Some(*browser);
                return;
            }
            DialogMessage::Media(found) => {
                self.media_read(*found);
                return;
            }
            DialogMessage::ImportThunar => {
                self.effects.push(Effect::ImportThunar);
                return;
            }
            DialogMessage::ImportedActions(result) => {
                match result {
                    Ok(actions) => {
                        let known = self.config.actions.clone();
                        let new: Vec<_> = actions
                            .into_iter()
                            .filter(|action| {
                                !known.iter().any(|old| {
                                    old.name == action.name && old.command == action.command
                                })
                            })
                            .collect();
                        let count = new.len();
                        self.change_config(|config| config.actions.extend(new));
                        self.toast(
                            ToastKind::Info,
                            format!(
                                "{} imported",
                                zestfiles_core::format::count(count, "action", "actions")
                            ),
                        );
                    }
                    Err(failure) => self.toast(ToastKind::Error, failure.text),
                }
                return;
            }
            DialogMessage::ResetShortcut(command) => {
                self.change_config(|config| {
                    config.keys.remove(command.name());
                });
                return;
            }
            DialogMessage::Unbind(command) => {
                self.change_config(|config| {
                    config.keys.insert(command.name().to_string(), Vec::new());
                });
                return;
            }
            DialogMessage::Record(command) => {
                if let Some(preferences) = self.preferences() {
                    preferences.recording = command;
                    preferences.another = false;
                }
                return;
            }
            DialogMessage::RecordAnother(command) => {
                if let Some(preferences) = self.preferences() {
                    preferences.recording = Some(command);
                    preferences.another = true;
                }
                return;
            }
            DialogMessage::DateFormat(format) => {
                if zestfiles_core::format::is_date_format(&format) {
                    let style = DateStyle::Custom(format.clone());
                    self.change_config(|config| config.view.date_style = style);
                }
                if let Some(preferences) = self.preferences() {
                    preferences.date_format = Some(format);
                }
                return;
            }
            DialogMessage::ConfigFolder => {
                self.dialogs
                    .retain(|dialog| !matches!(dialog, Dialog::Preferences(_)));
                let file = self.env.config_file.clone();
                self.effects.push(Effect::Errand(Errand::ShowFile(file)));
                return;
            }
            DialogMessage::EditServer(index) => {
                let server = index
                    .and_then(|index| self.config.servers.get(index).cloned())
                    .unwrap_or_default();
                if let Some(preferences) = self.preferences() {
                    preferences.server = Some((index, server));
                }
                self.effects.push(Effect::Focus(ids::dialog()));
                return;
            }
            DialogMessage::ServerSaved => {
                self.save_server();
                return;
            }
            DialogMessage::OpensWith(id) => {
                let Some(properties) = self.properties() else {
                    return;
                };
                if let Some(mime) = properties.mime.clone() {
                    properties.opens_with = Some(id.clone());
                    self.effects.push(Effect::SetDefault(vec![mime], id));
                }
                return;
            }
            DialogMessage::Facts(path, facts) => {
                if let Some(properties) = self.properties()
                    && properties
                        .entries
                        .first()
                        .is_some_and(|entry| entry.path == path)
                {
                    if facts.mime.is_some() {
                        properties.mime.clone_from(&facts.mime);
                    }
                    properties.facts = Some(*facts);
                    self.refresh_applications();
                }
                return;
            }
            DialogMessage::ActionRemoved(_) | DialogMessage::ServerRemoved(_)
                if self.strikes_twice() =>
            {
                return;
            }
            DialogMessage::ServerRemoved(index) => {
                self.change_config(|config| {
                    if index < config.servers.len() {
                        config.servers.remove(index);
                    }
                });
                return;
            }
            DialogMessage::ActionRemoved(index) => {
                self.change_config(|config| {
                    if index < config.actions.len() {
                        config.actions.remove(index);
                    }
                });
                return;
            }
            DialogMessage::EditAction(index) => {
                let action = index
                    .and_then(|index| self.config.actions.get(index).cloned())
                    .unwrap_or_default();
                if let Some(preferences) = self.preferences() {
                    preferences.action = Some((index, action));
                }
                self.effects.push(Effect::Focus(ids::dialog()));
                return;
            }
            DialogMessage::ActionSaved => {
                let edited = self
                    .preferences()
                    .and_then(|preferences| preferences.action.take());
                if let Some((index, mut action)) = edited {
                    for list in [&mut action.patterns, &mut action.mimes] {
                        for text in list.iter_mut() {
                            *text = text.trim().to_string();
                        }
                        list.retain(|text| !text.is_empty());
                    }
                    if action.name.trim().is_empty() || action.command.trim().is_empty() {
                        self.toast(ToastKind::Error, "An action needs a name and a command");
                        if let Some(preferences) = self.preferences() {
                            preferences.action = Some((index, action));
                        }
                        return;
                    }
                    self.change_config(|config| match index {
                        Some(index) if index < config.actions.len() => {
                            config.actions[index] = action;
                        }
                        _ => config.actions.push(action),
                    });
                }
                return;
            }
            DialogMessage::Execute(choice)
                if matches!(self.dialogs.last(), Some(Dialog::Launcher(_))) =>
            {
                self.answer_launcher(choice);
                return;
            }
            DialogMessage::Execute(choice) => {
                if let Some(Dialog::Executable(path)) = self.dialogs.pop() {
                    let terminal = self.config.behaviour.terminal.clone();
                    self.effects.push(match choice {
                        RunChoice::Run => Effect::Execute(path, None),
                        RunChoice::RunInTerminal => Effect::Execute(path, Some(terminal)),
                        RunChoice::Open => {
                            let name = zestfiles_core::entry::display_name(&path);
                            let kind = zestfiles_core::entry::Kind::File;
                            let mime = zestfiles_core::mime::for_name(&name, kind).to_string();
                            Effect::Open(vec![(path, mime)], self.apps.clone(), terminal)
                        }
                    });
                }
                return;
            }
            DialogMessage::Recover(choice) => {
                if let Some(Dialog::Failure { job, .. }) = self.dialogs.last() {
                    let job = *job;
                    self.dialogs.pop();
                    self.answer(job, Answer::Recovery(choice));
                }
                return;
            }
            DialogMessage::Reply(reply) => {
                self.reply(reply);
                return;
            }
            DialogMessage::ConnectShare(share) => {
                if let Some(Dialog::Connect(connect)) = self.dialogs.last_mut()
                    && !connect.busy
                {
                    connect.uri.clone_from(&share.uri);
                    let credentials = connect.ask_credentials.then(|| connect.credentials.clone());
                    let open = connect.open.unwrap_or(OpenIn::Here);
                    self.connect(share.uri, credentials, open);
                }
                return;
            }
            DialogMessage::Resolve(resolution) => {
                if let Some(Dialog::Conflict { job, for_all, .. }) = self.dialogs.last() {
                    let (job, for_all) = (*job, *for_all);
                    self.dialogs.pop();
                    self.answer(
                        job,
                        Answer::Decision(Decision {
                            resolution,
                            for_all,
                        }),
                    );
                }
                return;
            }
            DialogMessage::ChooseFolder(folder) => {
                self.stop_choosing();
                let hidden = self.config.view.show_hidden;
                if let Some(Dialog::Choose(choose)) = self.dialogs.last_mut() {
                    *choose = ChooseFolder::new(choose.purpose.clone(), folder.clone());
                    self.effects.push(Effect::ListFolders(folder, hidden));
                    self.effects.push(Effect::ScrollTo(ids::dialog_list(), 0.0));
                }
                return;
            }
            DialogMessage::ChooseInside(folder) => {
                self.dialog_message(DialogMessage::ChooseFolder(folder));
                if let Some(Dialog::Choose(choose)) = self.dialogs.last_mut() {
                    choose.inside = true;
                }
                return;
            }
            DialogMessage::ChooseListed(folder, result) => {
                let choose = self
                    .dialogs
                    .iter_mut()
                    .rev()
                    .find_map(|dialog| match dialog {
                        Dialog::Choose(choose) if choose.folder == folder => Some(choose),
                        _ => None,
                    });
                if let Some(choose) = choose {
                    choose.listing = false;
                    match result {
                        Ok(found) => {
                            choose.folders = found.list;
                            choose.writable = found.writable;
                            if std::mem::take(&mut choose.inside) && !choose.folders.is_empty() {
                                let first = ids::dialog_part("first");
                                self.effects.push(Effect::Focus(first));
                            }
                        }
                        Err(failure) => {
                            choose.writable = false;
                            choose.problem = Some(failure.text);
                        }
                    }
                }
                return;
            }
            DialogMessage::ChooseNewFolder => {
                if let Some(Dialog::Choose(choose)) = self.dialogs.last()
                    && choose.writable
                {
                    let parent = choose.folder.clone();
                    self.new_item_in(parent, NewKind::Folder, Vec::new());
                }
                return;
            }
            DialogMessage::OpenWithFilter(filter) => {
                self.filter_apps(filter);
                return;
            }
            DialogMessage::OpenWithSelect(id) => {
                let now = self.now;
                let mut twice = false;
                if let Some(Dialog::OpenWith(open)) = self.dialogs.last_mut() {
                    twice = open.clicked.as_ref().is_some_and(|(last, at)| {
                        *last == id && now.duration_since(*at) < DOUBLE_CLICK
                    });
                    open.clicked = Some((id.clone(), now));
                    open.selected = Some(id);
                    open.command.clear();
                }
                if twice {
                    self.submit();
                }
                return;
            }
            DialogMessage::Versions(message) => {
                self.versions_message(message);
                return;
            }
            DialogMessage::Step(by) => {
                self.step_app(by);
                self.step_version(by);
                return;
            }
            DialogMessage::ComputeChecksums => {
                let control = self.dialog_control.clone();
                if let Some(Dialog::Properties(properties)) = self.dialogs.last_mut()
                    && properties.checksum_progress.is_none()
                    && let [entry] = properties.entries.as_slice()
                    && !entry.is_dir()
                {
                    properties.checksum_progress = Some(0.0);
                    properties.problem = None;
                    self.effects
                        .push(Effect::Checksums(entry.path.clone(), control));
                }
                return;
            }
            _ => {}
        }
        self.edit_dialog(message);
    }

    fn edit_dialog(&mut self, message: DialogMessage) {
        let last = self.dialogs.len().checked_sub(1);
        let place = match &message {
            DialogMessage::Totals(..)
            | DialogMessage::ChecksumProgress(..)
            | DialogMessage::Checksums(..)
            | DialogMessage::Details(..) => self
                .dialogs
                .iter()
                .rposition(|dialog| matches!(dialog, Dialog::Properties(_))),
            DialogMessage::PreferencesLists { .. } => self
                .dialogs
                .iter()
                .rposition(|dialog| matches!(dialog, Dialog::Preferences(_))),
            _ => last,
        };
        let Some(dialog) = place.and_then(|place| self.dialogs.get_mut(place)) else {
            return;
        };
        match (dialog, message) {
            (Dialog::Conflict { for_all, .. }, DialogMessage::ForAll(all)) => *for_all = all,
            (Dialog::Conflict { name, .. }, DialogMessage::Text(text)) => *name = text,
            (Dialog::Question(asking), DialogMessage::ForAll(all)) => asking.for_all = all,
            (Dialog::Question(asking), DialogMessage::Text(text)) => asking.name = text,
            (Dialog::New(new), DialogMessage::Text(text)) => {
                let path = new.parent.join(&text);
                let taken = self
                    .tabs
                    .iter()
                    .flat_map(|tab| &tab.panes)
                    .any(|pane| pane.find(&path).is_some());
                new.problem = zestfiles_core::ops::check_name(&text)
                    .err()
                    .filter(|_| !text.is_empty())
                    .map(|error| error.to_string());
                if new.problem.is_none() && !text.is_empty() && taken {
                    new.problem = Some(format!("“{text}” already exists"));
                }
                new.name = text;
            }
            (
                Dialog::Password(Password { shown, .. })
                | Dialog::Connect(Connect { shown, .. })
                | Dialog::Compress(Compress { shown, .. }),
                DialogMessage::ShowPassword { on, field },
            ) => {
                *shown = on;
                self.effects.extend(field.map(Effect::Focus));
            }
            (Dialog::BulkRename(rename), DialogMessage::Rename(form)) => {
                if rename.form.mode != form.mode {
                    self.effects.push(Effect::Focus(ids::dialog()));
                }
                rename.form = *form;
                refresh_rename(rename);
                self.effects
                    .extend(super::media::request(rename, &self.dialog_control));
            }
            (Dialog::Compress(compress), message) => match message {
                DialogMessage::Text(text) => {
                    compress.problem = zestfiles_core::ops::check_name(&text)
                        .err()
                        .filter(|_| !text.is_empty())
                        .map(|error| error.to_string());
                    compress.name = text;
                }
                DialogMessage::CompressFormat(format) => compress.format = format,
                DialogMessage::CompressLevel(level) => compress.level = level.clamp(1, 9),
                DialogMessage::CompressPassword(password) => compress.password = password,
                DialogMessage::CompressRepeated(password) => compress.repeated = password,
                _ => {}
            },
            (Dialog::Password(password), DialogMessage::Text(text)) => {
                password.password = text;
                password.wrong = false;
            }
            (Dialog::Connect(connect), DialogMessage::ConnectEdited(edited)) if !connect.busy => {
                let moved = connect.uri != edited.uri;
                *connect = Connect {
                    problem: None,
                    question: None,
                    ..*edited
                };
                if moved {
                    connect.shares.clear();
                }
            }
            (Dialog::Connect(connect), DialogMessage::ConnectProtocol(protocol))
                if !connect.busy =>
            {
                connect.set_protocol(protocol);
                connect.shares.clear();
                connect.problem = None;
                connect.question = None;
                self.effects.push(Effect::Focus(ids::dialog()));
            }
            (Dialog::OpenWith(open), message) => match message {
                DialogMessage::OpenWithDefault(default) => open.make_default = default,
                DialogMessage::OpenWithCommand(command) => open.command = command,
                _ => {}
            },
            (Dialog::Choose(choose), DialogMessage::Text(text)) => {
                let current = Location::Path(choose.folder.clone()).to_text();
                choose.address = (text != current).then_some(text);
                choose.problem = None;
            }
            (Dialog::Pattern(pattern), DialogMessage::Text(text)) => *pattern = text,
            (Dialog::BookmarkName { name, .. }, DialogMessage::Text(text)) => *name = text,
            (Dialog::FolderName(folder), DialogMessage::Text(text)) => {
                folder.problem = zestfiles_core::ops::check_name(&text)
                    .err()
                    .filter(|_| !text.is_empty())
                    .map(|error| error.to_string());
                folder.name = text;
            }
            (Dialog::SearchName { name, .. }, DialogMessage::Text(text)) => *name = text,
            (Dialog::SaveSearch(save), DialogMessage::Text(text)) => save.search.name = text,
            (Dialog::Properties(properties), message) => match message {
                DialogMessage::PropertiesPage(page) => {
                    properties.page = page;
                    if page == PropertiesPage::Checksums && properties.checksums.is_none() {
                        self.dialog_message(DialogMessage::ComputeChecksums);
                    }
                }
                DialogMessage::Totals(path, totals, counting) if properties.shows(&path) => {
                    properties.totals = totals;
                    properties.counting = counting;
                }
                DialogMessage::Permission(bits, on) => properties.permit(bits, on),
                DialogMessage::Octal(text) => properties.type_octal(&text),
                DialogMessage::Recursive(recursive) => {
                    properties.recursive = recursive;
                    properties.show_octal();
                }
                DialogMessage::Group(group) => {
                    properties.new_group = group.filter(|_| group != properties.group());
                }
                DialogMessage::Owner(owner) => {
                    properties.new_owner = owner.filter(|_| owner != properties.owner());
                }
                DialogMessage::GroupInside(inside) => properties.group_inside = inside,
                DialogMessage::ChecksumProgress(path, progress) if properties.shows(&path) => {
                    properties.checksum_progress = Some(progress);
                }
                DialogMessage::Checksums(path, result) if properties.shows(&path) => {
                    properties.checksum_progress = None;
                    match result {
                        Ok(checksums) => properties.checksums = Some(checksums),
                        Err(failure) => properties.problem = Some(failure.text),
                    }
                }
                DialogMessage::Expected(expected) => properties.expected = expected,
                DialogMessage::Details(path, details) if properties.shows(&path) => {
                    properties.details = details;
                }
                _ => {}
            },
            (Dialog::Preferences(preferences), message) => match message {
                DialogMessage::PreferencesPage(page) => {
                    preferences.page = page;
                    preferences.recording = None;
                    preferences.action = None;
                    preferences.server = None;
                }
                DialogMessage::PreferencesFilter(filter) => preferences.filter = filter,
                DialogMessage::PreferencesLists {
                    themes,
                    icon_themes,
                    fonts,
                } => {
                    preferences.themes = themes;
                    preferences.icon_themes = icon_themes;
                    preferences.fonts = fonts;
                }
                DialogMessage::ActionEdited(action) => {
                    if let Some((_, edited)) = &mut preferences.action {
                        *edited = *action;
                    }
                }
                DialogMessage::ActionClosed => preferences.action = None,
                DialogMessage::ServerEdited(server) => {
                    if let Some((_, edited)) = &mut preferences.server {
                        *edited = *server;
                    }
                }
                DialogMessage::ServerClosed => preferences.server = None,
                _ => {}
            },
            _ => {}
        }
    }

    pub(super) fn record_shortcut(
        &mut self,
        command: Command,
        key: &Key,
        modified: &Key,
        modifiers: Modifiers,
    ) {
        if matches!(
            key,
            Key::Named(
                Named::Control
                    | Named::Shift
                    | Named::Alt
                    | Named::Super
                    | Named::AltGraph
                    | Named::Meta
            )
        ) {
            return;
        }
        let shortcut = keys::shortcuts(key, modified, modifiers).pop();
        let another = self.preferences().is_some_and(|preferences| {
            preferences.recording = None;
            preferences.another
        });
        if *key == Key::Named(Named::Escape) && modifiers.is_empty() {
            return;
        }
        let Some(shortcut) = shortcut else {
            return;
        };
        let taken = self
            .keymap
            .command(&shortcut)
            .filter(|other| *other != command);
        let text = shortcut.to_string();
        let remaining: Option<Vec<String>> = taken.map(|other| {
            self.keymap
                .shortcuts(other)
                .into_iter()
                .filter(|bound| **bound != shortcut)
                .map(ToString::to_string)
                .collect()
        });
        let mut shortcuts: Vec<String> = if another {
            self.keymap
                .shortcuts(command)
                .into_iter()
                .filter(|bound| **bound != shortcut)
                .map(ToString::to_string)
                .collect()
        } else {
            Vec::new()
        };
        shortcuts.push(text.clone());
        self.change_config(|config| {
            config.keys.insert(command.name().to_string(), shortcuts);
            if let (Some(other), Some(remaining)) = (taken, remaining) {
                config.keys.insert(other.name().to_string(), remaining);
            }
        });
        if let Some(other) = taken {
            self.toast(
                ToastKind::Info,
                format!("{text} was removed from “{}”", other.title()),
            );
        }
    }

    fn connect_as_typed(&mut self, connect: Connect, trusted: bool) {
        if connect.busy || connect.uri.trim().is_empty() {
            return;
        }
        match zestfiles_core::network::normalise_uri(&connect.uri) {
            Ok(uri) => {
                let credentials = connect.ask_credentials.then_some(connect.credentials);
                let open = connect.open.unwrap_or(OpenIn::Here);
                self.connect_with(uri, credentials, trusted, open);
            }
            Err(error) => {
                if let Some(Dialog::Connect(open)) = self.dialogs.last_mut() {
                    open.problem = Some(error.to_string());
                }
            }
        }
    }

    fn submit(&mut self) {
        let Some(dialog) = self.dialogs.last().cloned() else {
            return;
        };
        match dialog {
            Dialog::Conflict {
                job,
                conflict,
                name,
                for_all,
            } => {
                let Ok(renamed) = conflict_name(&conflict, &name) else {
                    return;
                };
                let for_all = for_all && renamed.is_none();
                let resolution = match renamed {
                    Some(name) => Resolution::Rename(name),
                    None if self.can_merge(job, &conflict) => Resolution::Merge,
                    None => Resolution::KeepBoth,
                };
                self.dialogs.pop();
                self.answer(
                    job,
                    Answer::Decision(Decision {
                        for_all,
                        resolution,
                    }),
                );
            }
            Dialog::Failure { job, .. } => {
                self.dialogs.pop();
                self.answer(job, Answer::Recovery(OnFailure::Skip));
            }
            Dialog::Question(_) => self.reply_by_enter(),
            Dialog::Confirm(Confirm::Finishing) => {}
            Dialog::Confirm(confirm) => {
                self.dialogs.pop();
                match confirm {
                    Confirm::Trash(paths) => {
                        self.start_job(JobSpec::Trash(paths));
                    }
                    Confirm::Delete(paths) => {
                        self.start_job(JobSpec::Delete(paths));
                    }
                    Confirm::Erase(items) => {
                        self.start_job(JobSpec::Erase(items));
                    }
                    Confirm::EmptyTrash => {
                        self.start_job(JobSpec::EmptyTrash);
                    }
                    Confirm::ClearRecent => {
                        self.effects.push(Effect::Errand(Errand::ClearRecent));
                    }
                    Confirm::Open(opening) => self.open_agreed(opening),
                    Confirm::OldTrash { days, .. } => self.accept_trash_days(days),
                    Confirm::Close { .. } => self.keep_running(),
                    Confirm::CloseTabs { ask_again } => self.close_with_tabs(ask_again),
                    Confirm::Finishing => {}
                    Confirm::Overwrite(path) => self.finish_choosing(vec![path]),
                    Confirm::Leftovers(paths) => self.remove_leftovers(paths),
                }
            }
            Dialog::New(new) => {
                if new.problem.is_some() || new.name.is_empty() || new.busy {
                    return;
                }
                if let Some(Dialog::New(open)) = self.dialogs.last_mut() {
                    open.busy = true;
                }
                match new.kind {
                    NewKind::Folder => self.create(Effect::NewFolder {
                        pane: new.pane,
                        parent: new.parent,
                        name: new.name,
                    }),
                    NewKind::File => self.create(Effect::NewFile {
                        pane: new.pane,
                        parent: new.parent,
                        name: new.name,
                        template: None,
                        contents: None,
                    }),
                    NewKind::FolderWithSelection => {
                        self.dialogs.pop();
                        self.start_job(JobSpec::Gather {
                            parent: new.parent,
                            name: new.name,
                            sources: new.sources,
                        });
                    }
                }
            }
            Dialog::BulkRename(rename) => {
                if rename.ready() {
                    self.dialogs.pop();
                    self.dialog_control.cancel();
                    if self.renames_as_administrator(&rename.previews) {
                        return;
                    }
                    self.renaming += 1;
                    self.effects.push(Effect::BulkRename(rename.previews));
                }
            }
            Dialog::Compress(compress) => {
                if compress.problem.is_some()
                    || compress.name.is_empty()
                    || compress.passwords_differ()
                {
                    return;
                }
                self.dialogs.pop();
                let extension = compress.format.extension();
                let suffix = format!(".{extension}");
                let name = if compress.name.ends_with(&suffix) {
                    compress.name
                } else {
                    compress.name + &suffix
                };
                let password = (compress.format.supports_password()
                    && !compress.password.is_empty())
                .then_some(compress.password);
                self.start_job(JobSpec::Compress {
                    sources: compress.sources,
                    target: compress.folder.join(name),
                    compression: Compression {
                        format: compress.format,
                        level: Some(compress.level),
                        password,
                    },
                });
            }
            Dialog::Password(password) => {
                if password.password.is_empty() || password.busy {
                    return;
                }
                match password.purpose {
                    PasswordFor::Extract {
                        archive,
                        destination,
                        trash,
                    } => {
                        self.dialogs.pop();
                        self.start_job(JobSpec::Extract {
                            archive,
                            destination,
                            trash,
                            password: Some(password.password),
                        });
                    }
                    PasswordFor::Unlock(device) => {
                        if let Some(Dialog::Password(open)) = self.dialogs.last_mut() {
                            open.busy = true;
                        }
                        let open = self.asked_here(OpenIn::Here);
                        self.effects
                            .push(Effect::Unlock(device, password.password, open));
                    }
                    PasswordFor::Archive { file, waiting } => {
                        self.dialogs.pop();
                        self.unlock_archive(&file, waiting, password.password);
                    }
                }
            }
            Dialog::Connect(connect) => {
                if connect.question.is_none() {
                    self.connect_as_typed(connect, false);
                }
            }
            Dialog::OpenWith(open) => {
                if !open.command.trim().is_empty() {
                    self.dialogs.pop();
                    let folder = open
                        .paths
                        .first()
                        .and_then(|path| path.parent())
                        .unwrap_or(Path::new("/"))
                        .to_path_buf();
                    self.effects.push(Effect::Shell {
                        command: open.command,
                        paths: open.paths,
                        folder,
                    });
                } else if let Some(id) = open.selected {
                    self.dialogs.pop();
                    if open.make_default {
                        self.effects
                            .push(Effect::SetDefault(vec![open.mime], id.clone()));
                    }
                    self.handle(Message::OpenWith {
                        app: id,
                        paths: open.paths,
                    });
                }
            }
            Dialog::Versions(versions) => self.restore_version(&versions),
            Dialog::ChangeIcon(_) => {}
            Dialog::WebDrop(state) => self.save_dropped(state.curl.is_some()),
            Dialog::Executable(_) => {
                self.dialog_message(DialogMessage::Execute(RunChoice::Run));
            }
            Dialog::Launcher(_) => self.answer_launcher(RunChoice::Run),
            Dialog::BrokenLink {
                path, removable, ..
            } => {
                if removable {
                    self.dialogs.pop();
                    self.start_job(JobSpec::Trash(vec![path]));
                }
            }
            Dialog::FolderName(_) => self.submit_folder_name(),
            Dialog::Choose(choose) => {
                if let Some(address) = &choose.address {
                    self.choose_address(address, &choose.folder);
                    return;
                }
                if !choose.ready() {
                    return;
                }
                self.dialogs.pop();
                match choose.purpose {
                    ChooseFor::Transfer { action, paths } => {
                        self.remember_target(&choose.folder);
                        self.start_job(JobSpec::Transfer {
                            action,
                            sources: paths,
                            folder: choose.folder,
                        });
                    }
                    ChooseFor::Extract(archives) => {
                        self.extract(archives, &Destination::Folder(choose.folder));
                    }
                }
            }
            Dialog::Pattern(pattern) => {
                self.dialogs.pop();
                if pattern.is_empty() {
                    return;
                }
                let id = self.pane().id;
                let count = self
                    .pane_mut()
                    .with_selection(|selection, order| selection.select_pattern(order, &pattern));
                if count == 0 {
                    self.toast(ToastKind::Info, format!("Nothing matches “{pattern}”"));
                }
                self.scroll_to_cursor(id);
            }
            Dialog::BookmarkName { uri, name } => {
                self.dialogs.pop();
                let mut bookmarks = self.sidebar.bookmarks.clone();
                if let Some(bookmark) = bookmarks.iter_mut().find(|known| known.uri == uri) {
                    bookmark.label = (!name.trim().is_empty()).then(|| name.trim().to_string());
                }
                self.save_bookmarks(bookmarks);
            }
            Dialog::SaveSearch(save) => self.submit_saved_search(*save),
            Dialog::SearchName { from, name } => self.submit_search_name(from, &name),
            Dialog::Properties(properties) => {
                self.dismiss();
                if properties.accounts.is_some() {
                    self.access_as_administrator(&properties);
                    return;
                }
                let changes = properties.mode_changes();
                if let Some(group) = properties.group_change() {
                    self.start_job(JobSpec::Group(group, changes));
                } else if !changes.is_empty() {
                    self.start_job(JobSpec::Mode(changes));
                }
            }
            Dialog::Preferences(preferences) => {
                if preferences.action.is_some() {
                    self.dialog_message(DialogMessage::ActionSaved);
                } else if preferences.server.is_some() {
                    self.save_server();
                }
            }
            Dialog::Tag(dialog) => self.submit_tag(dialog),
            Dialog::About => self.dismiss(),
        }
    }

    fn choose_address(&mut self, address: &str, folder: &Path) {
        self.look_up(Lookup::Find {
            text: address.to_string(),
            folder: folder.to_path_buf(),
            reason: Reason::Choose,
        });
    }

    pub fn can_merge(&self, job: JobId, conflict: &Conflict) -> bool {
        let links = self.jobs.iter().any(|known| {
            known.id == job
                && matches!(
                    known.spec,
                    JobSpec::Transfer {
                        action: DropAction::Link,
                        ..
                    }
                )
        });
        conflict.can_merge() && !links
    }

    pub fn may_ask_again(&self, job: JobId, conflict: &Conflict) -> bool {
        if let Some(several) = self.takes_several(job) {
            return several || self.can_merge(job, conflict);
        }
        let sources = self
            .jobs
            .iter()
            .find(|known| known.id == job)
            .and_then(|known| match known.spec.plain() {
                JobSpec::Transfer { sources, .. } | JobSpec::Gather { sources, .. } => {
                    Some(sources.as_slice())
                }
                _ => None,
            });
        match sources {
            Some([only]) => *only != conflict.source.path || self.can_merge(job, conflict),
            _ => true,
        }
    }

    fn save_server(&mut self) {
        let Some((index, server)) = self
            .preferences()
            .and_then(|preferences| preferences.server.clone())
        else {
            return;
        };
        let uri = match zestfiles_core::network::normalise_uri(&server.uri) {
            Ok(uri) => uri,
            Err(error) => {
                self.toast(ToastKind::Error, error.to_string());
                return;
            }
        };
        if let Some(preferences) = self.preferences() {
            preferences.server = None;
        }
        let server = Server {
            name: server.name.trim().to_string(),
            uri,
        };
        self.change_config(|config| match index {
            Some(index) if index < config.servers.len() => config.servers[index] = server,
            _ => config.servers.push(server),
        });
    }

    pub(super) fn remember_server(&mut self, connect: &Connect) {
        let server = Server {
            name: connect.name.trim().to_string(),
            uri: zestfiles_core::network::normalise_uri(&connect.uri)
                .unwrap_or_else(|_| connect.uri.clone()),
        };
        self.change_config(|config| {
            config.servers.retain(|known| known.uri != server.uri);
            config.servers.push(server);
        });
    }

    pub fn connect(&mut self, uri: String, credentials: Option<Credentials>, open: OpenIn) {
        self.connect_with(uri, credentials, false, open);
    }

    fn connect_with(
        &mut self,
        uri: String,
        credentials: Option<Credentials>,
        accept_host: bool,
        open: OpenIn,
    ) {
        let control = Control::default();
        match self.dialogs.last_mut() {
            Some(Dialog::Connect(connect)) if connect.leads_to(&uri) => {
                connect.busy = true;
                connect.problem = None;
                self.dialog_control = control.clone();
            }
            _ => self.toast(ToastKind::Info, connecting_to(&uri)),
        }
        let open = self.asked_here(open);
        self.effects.push(Effect::Connect {
            uri,
            credentials,
            accept_host,
            open,
            control,
        });
    }

    pub(super) fn job_message(&mut self, id: u64, message: JobMessage) {
        let now = self.now;
        let Some(position) = self.jobs.iter().position(|job| job.id == id) else {
            return;
        };
        let job = &mut self.jobs[position];
        if job.control.is_cancelled() && asks_in_vain(&message, self.leaving.stopping.is_some()) {
            job.answer(Answer::Recovery(OnFailure::Cancel));
            return;
        }
        match message {
            JobMessage::Progress(progress) => job.update(progress, now),
            JobMessage::Conflict(conflict) => {
                job.waiting = true;
                self.thumbs_stale = true;
                self.dialogs.push(Dialog::Conflict {
                    job: id,
                    name: conflict.suggested_name.clone(),
                    conflict,
                    for_all: false,
                });
                self.tell_waiting(id);
            }
            JobMessage::Failed { path, text } => {
                job.waiting = true;
                self.dialogs.push(Dialog::Failure {
                    job: id,
                    path,
                    text,
                });
                self.tell_waiting(id);
            }
            JobMessage::Question(question) => {
                job.waiting = true;
                self.ask(id, *question);
                self.tell_waiting(id);
            }
            JobMessage::Queued(queued) => job.queued = queued,
            JobMessage::StartNow => job.start_now(),
            JobMessage::Decide(decision) => job.answer(Answer::Decision(decision)),
            JobMessage::Recover(choice) => job.answer(Answer::Recovery(choice)),
            JobMessage::Pause => {
                job.paused = true;
                job.control.pause();
                job.reset_speed();
                self.effects.push(Effect::RefreshTurns);
            }
            JobMessage::Resume => {
                job.paused = false;
                job.control.resume();
                job.reset_speed();
                self.effects.push(Effect::RefreshTurns);
            }
            JobMessage::Cancel => {
                job.control.cancel();
                if job.waiting {
                    job.answer(Answer::Recovery(OnFailure::Cancel));
                }
                self.dialogs.retain(|dialog| !belongs(dialog, id));
            }
            JobMessage::Done(done) => {
                let job = self.jobs.remove(position);
                self.dialogs.retain(|dialog| !belongs(dialog, id));
                self.job_done(job, *done);
            }
        }
    }

    pub fn go_to_archive_result(&mut self, targets: &[PathBuf]) {
        if let [target] = targets {
            self.look_up(Lookup::Read {
                paths: vec![target.clone()],
                purpose: Purpose::Enter(self.pane().id),
            });
        }
    }
}
