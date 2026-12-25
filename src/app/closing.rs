use super::archives::Purpose;
use super::dialog::{Confirm, Dialog, Password, PasswordFor};
use super::effect::Effect;
use super::message::JobMessage;
use super::questions::belongs;
use super::{App, ToastKind, ids, keys};
use iced::Size;
use iced::keyboard::{Key, Modifiers};
use std::time::{Duration, Instant};
use zestfiles_core::format::count;
use zestfiles_core::keymap::Command;

const PATIENCE: Duration = Duration::from_secs(10);
const CHOOSER_PATIENCE: Duration = Duration::from_secs(4);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Closing {
    pub small: bool,
    pub stopping: Option<Instant>,
}

fn extracts(dialog: &Dialog) -> bool {
    matches!(
        dialog,
        Dialog::Password(Password {
            purpose: PasswordFor::Extract { .. }
                | PasswordFor::Archive {
                    waiting: Some((_, Purpose::Folder(_))),
                    ..
                },
            ..
        })
    )
}

impl App {
    fn drop_close_dialog(&mut self) {
        self.dialogs.retain(|dialog| {
            !matches!(
                dialog,
                Dialog::Confirm(Confirm::Close { .. } | Confirm::Finishing)
            )
        });
    }

    pub(super) fn is_finishing(&self) -> bool {
        self.dialogs
            .iter()
            .any(|dialog| matches!(dialog, Dialog::Confirm(Confirm::Finishing)))
    }

    pub(super) fn close_requested(&mut self) {
        self.chooser_closes();
        if self.jobs.is_empty() || self.leaving.stopping.is_some() {
            self.close();
            return;
        }
        let jobs = self.jobs.len();
        self.dialogs
            .retain(|dialog| !matches!(dialog, Dialog::Confirm(_)));
        self.dialogs.push(Dialog::Confirm(Confirm::Close { jobs }));
    }

    pub(super) fn stop_and_close(&mut self) {
        self.drop_close_dialog();
        self.leaving.stopping = Some(self.now);
        let jobs: Vec<u64> = self.jobs.iter().map(|job| job.id).collect();
        for job in jobs {
            self.job_message(job, JobMessage::Cancel);
        }
    }

    pub(super) fn keep_running(&mut self) {
        self.drop_close_dialog();
        if self.jobs.is_empty() {
            self.close();
            return;
        }
        if self.leaving.small {
            return;
        }
        let jobs = &self.jobs;
        self.dialogs
            .retain(|dialog| extracts(dialog) || jobs.iter().any(|job| belongs(dialog, job.id)));
        if self.chooser.is_some() {
            self.toasts.clear();
            self.dialogs.insert(0, Dialog::Confirm(Confirm::Finishing));
            self.effects.push(Effect::Focus(ids::dialog()));
            return;
        }
        self.store_session();
        self.effects
            .push(Effect::SaveSession(Box::new(self.session.clone())));
        self.leaving.small = true;
        self.menu = None;
        self.drag = None;
        self.toasts.retain(|toast| toast.kind == ToastKind::Error);
        self.effects.push(Effect::Window {
            size: self.small_size(),
            small: true,
        });
    }

    pub(super) fn show_files(&mut self) {
        if !std::mem::take(&mut self.leaving.small) {
            return;
        }
        self.thumbs_stale = true;
        self.scroll_stale = true;
        self.effects.push(Effect::Window {
            size: Size::new(self.session.width, self.session.height),
            small: false,
        });
    }

    fn small_size(&self) -> Size {
        let unit = self.config.appearance.font_size / 14.0;
        Size::new(
            (480.0 * unit).clamp(460.0, 760.0).round(),
            (330.0 * unit).clamp(320.0, 500.0).round(),
        )
    }

    pub(super) fn small_title(&self) -> String {
        match self.jobs.len() {
            0 => "Tasks — zestfiles".into(),
            many => format!("{} — zestfiles", count(many, "task", "tasks")),
        }
    }

    pub(super) fn small_key(&mut self, key: &Key, modified: &Key, modifiers: Modifiers) {
        let closes = keys::shortcuts(key, modified, modifiers)
            .iter()
            .any(|shortcut| self.keymap.command(shortcut) == Some(Command::CloseWindow));
        if closes {
            self.close_requested();
        }
    }

    pub(super) fn end_when_done(&mut self) {
        if self.closing {
            return;
        }
        let finishing = self.is_finishing();
        let failed = self
            .toasts
            .iter()
            .any(|toast| toast.kind == ToastKind::Error);
        if self.jobs.is_empty() && (self.leaving.small || finishing && failed) {
            self.drop_close_dialog();
        }
        let ended = match self.leaving.stopping {
            Some(since) => {
                let patience = if self.chooser.is_some() {
                    CHOOSER_PATIENCE
                } else {
                    PATIENCE
                };
                self.jobs.is_empty() || self.now.saturating_duration_since(since) > patience
            }
            None => {
                let left = usize::from(finishing);
                (self.leaving.small || finishing)
                    && self.jobs.is_empty()
                    && self.dialogs.len() == left
                    && !failed
            }
        };
        if ended {
            self.close();
        }
    }

    pub(super) fn tell_waiting(&mut self, job: u64) {
        let after = self.config.behaviour.notify_after_seconds;
        let Some(job) = self.jobs.iter().find(|known| known.id == job) else {
            return;
        };
        let long = self.now.saturating_duration_since(job.started).as_secs() >= after;
        if after > 0 && !self.focused && (long || self.leaving.small) {
            self.effects.push(Effect::Notify {
                title: "Waiting for an answer".into(),
                text: job.title.clone(),
            });
        }
    }
}
