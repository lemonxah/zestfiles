use super::dialog::{Dialog, DialogMessage, list_row};
use super::dialogs::DOUBLE_CLICK;
use super::effect::{Effect, Emit, JobSpec};
use super::ids;
use super::message::{DropAction, Failure, Message};
use super::{App, ToastKind};
use std::path::PathBuf;
use std::time::Instant;
use zestfiles_core::nav::Location;
use zestfiles_core::versions::{self, Found, Version};
use zestfiles_core::{Control, Error};

#[derive(Clone, Debug, PartialEq)]
pub struct Versions {
    pub path: PathBuf,
    pub folder: bool,
    pub found: Option<Result<Found, String>>,
    pub selected: usize,
    clicked: Option<(usize, Instant)>,
}

#[derive(Clone, Debug)]
pub enum VersionsMessage {
    Found(PathBuf, Result<Found, Failure>),
    Select(usize),
    Open,
    Show,
}

pub fn run(path: PathBuf, control: &Control, emit: &Emit) {
    let result = match versions::find(&path, control) {
        Err(Error::Cancelled) => return,
        result => result.map_err(Failure::from),
    };
    emit(Message::Dialog(DialogMessage::Versions(
        VersionsMessage::Found(path, result),
    )));
}

impl Versions {
    pub fn list(&self) -> &[Version] {
        match &self.found {
            Some(Ok(found)) => &found.versions,
            _ => &[],
        }
    }

    pub fn chosen(&self) -> Option<&Version> {
        self.list().get(self.selected)
    }

    pub fn can_restore(&self) -> bool {
        self.chosen()
            .is_some_and(|version| version.path.file_name() == self.path.file_name())
    }
}

impl App {
    pub(super) fn show_versions(&mut self) {
        let pane = self.pane();
        let wanted = match pane.selected().as_slice() {
            [] => pane.folder().map(|folder| (folder.to_path_buf(), true)),
            [entry] => Some((entry.path.clone(), entry.is_dir() && !entry.is_symlink())),
            _ => None,
        };
        let Some((path, folder)) = wanted else {
            self.toast(ToastKind::Info, "Select one file or folder first");
            return;
        };
        let elsewhere = *self.pane().location() == Location::Trash
            || self.in_archive(std::slice::from_ref(&path));
        if elsewhere {
            self.toast(
                ToastKind::Info,
                "Older versions exist only of files in folders",
            );
            return;
        }
        self.dialog_control.cancel();
        self.dialog_control = Control::default();
        self.effects
            .push(Effect::Versions(path.clone(), self.dialog_control.clone()));
        self.dialogs.push(Dialog::Versions(Versions {
            path,
            folder,
            found: None,
            selected: 0,
            clicked: None,
        }));
    }

    fn versions_mut(&mut self) -> Option<&mut Versions> {
        self.dialogs
            .iter_mut()
            .rev()
            .find_map(|dialog| match dialog {
                Dialog::Versions(versions) => Some(versions),
                _ => None,
            })
    }

    pub(super) fn versions_message(&mut self, message: VersionsMessage) {
        let now = self.now;
        let Some(versions) = self.versions_mut() else {
            return;
        };
        match message {
            VersionsMessage::Found(path, result) => {
                if versions.path == path {
                    versions.found = Some(result.map_err(|failure| failure.text));
                    versions.selected = 0;
                }
            }
            VersionsMessage::Select(at) => {
                let twice = versions.clicked.is_some_and(|(last, time)| {
                    last == at && now.duration_since(time) < DOUBLE_CLICK
                });
                versions.clicked = Some((at, now));
                versions.selected = at;
                if twice {
                    self.versions_message(VersionsMessage::Open);
                }
            }
            VersionsMessage::Open => {
                let Some(path) = versions.chosen().map(|version| version.path.clone()) else {
                    return;
                };
                if versions.folder {
                    self.close_versions();
                    let id = self.pane().id;
                    self.navigate(id, Location::Path(path));
                } else {
                    self.open_paths(&[path]);
                }
            }
            VersionsMessage::Show => {
                if let Some(path) = versions.chosen().map(|version| version.path.clone()) {
                    self.close_versions();
                    self.show_containing(&path);
                }
            }
        }
    }

    fn close_versions(&mut self) {
        self.dialog_control.cancel();
        self.dialogs
            .retain(|dialog| !matches!(dialog, Dialog::Versions(_)));
    }

    pub(super) fn step_version(&mut self, by: i32) {
        let row = list_row(self.style.size);
        let Some(Dialog::Versions(versions)) = self.dialogs.last_mut() else {
            return;
        };
        let last = versions.list().len().saturating_sub(1);
        let step = by.unsigned_abs() as usize;
        versions.selected = if by < 0 {
            versions.selected.saturating_sub(step)
        } else {
            (versions.selected + step).min(last)
        };
        let above = versions.selected.saturating_sub(2) as f32;
        self.effects
            .push(Effect::ScrollTo(ids::dialog_list(), above * row));
    }

    pub(super) fn restore_version(&mut self, versions: &Versions) {
        let (Some(version), Some(folder)) = (versions.chosen(), versions.path.parent()) else {
            return;
        };
        if !versions.can_restore() {
            return;
        }
        let spec = JobSpec::Transfer {
            action: DropAction::Copy,
            sources: vec![version.path.clone()],
            folder: folder.to_path_buf(),
        };
        self.close_versions();
        self.start_job(spec);
    }
}
