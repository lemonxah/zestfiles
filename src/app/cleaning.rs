use super::dialog::{Confirm, Dialog};
use super::effect::Effect;
use super::message::Failure;
use super::{App, ToastKind};
use std::time::{Duration, Instant};
use zestfiles_core::format::count;
use zestfiles_core::nav::Location;
use zestfiles_core::trash::Erased;

pub const AGAIN: Duration = Duration::from_secs(6 * 3600);

#[derive(Default)]
pub struct Cleaning {
    checked: Option<Instant>,
    running: bool,
}

#[derive(Clone, Debug)]
pub enum OldTrash {
    Found(usize),
    Erased(Result<Erased, Failure>),
}

impl App {
    pub(super) fn asks_by_itself(&self) -> bool {
        matches!(
            self.dialogs.last(),
            Some(Dialog::Confirm(Confirm::OldTrash { .. }))
        )
    }

    fn may_clean_trash(&self) -> bool {
        let days = self.config.behaviour.trash_days;
        let accepted = self.session.trash_days_accepted;
        days > 0 && accepted > 0 && days >= accepted
    }

    pub(super) fn clean_trash(&mut self) {
        let days = self.config.behaviour.trash_days;
        let recent = self
            .cleaning
            .checked
            .is_some_and(|checked| self.now.duration_since(checked) < AGAIN);
        if days == 0
            || recent
            || self.cleaning.running
            || self.chooser.is_some()
            || self.leaving.small
        {
            return;
        }
        self.cleaning.checked = Some(self.now);
        self.cleaning.running = true;
        self.effects.push(Effect::OldTrash {
            days,
            erase: self.may_clean_trash(),
        });
    }

    pub(super) fn trash_days_changed(&mut self) {
        self.dialogs
            .retain(|dialog| !matches!(dialog, Dialog::Confirm(Confirm::OldTrash { .. })));
        if self.config.behaviour.trash_days == 0 && self.session.trash_days_accepted != 0 {
            self.session.trash_days_accepted = 0;
            self.session_stale = true;
        }
        self.cleaning.checked = None;
        self.clean_trash();
    }

    pub(super) fn accept_trash_days(&mut self, days: u64) {
        if days != self.config.behaviour.trash_days {
            return;
        }
        self.session.trash_days_accepted = days;
        self.session_stale = true;
        self.cleaning.checked = None;
        self.clean_trash();
    }

    pub(super) fn keep_old_trash(&mut self) {
        self.dialogs
            .retain(|dialog| !matches!(dialog, Dialog::Confirm(Confirm::OldTrash { .. })));
        self.change_config(|config| config.behaviour.trash_days = 0);
    }

    pub(super) fn old_trash(&mut self, days: u64, found: OldTrash) {
        self.cleaning.running = false;
        match found {
            OldTrash::Erased(result) => self.old_trash_erased(result),
            OldTrash::Found(_) if days != self.config.behaviour.trash_days => {}
            OldTrash::Found(0) => {}
            OldTrash::Found(_) if !self.focused || self.leaving.small => {
                self.cleaning.checked = None;
            }
            OldTrash::Found(items) => self
                .dialogs
                .push(Dialog::Confirm(Confirm::OldTrash { items, days })),
        }
        if days != self.config.behaviour.trash_days {
            self.cleaning.checked = None;
            self.clean_trash();
        }
    }

    fn old_trash_erased(&mut self, result: Result<Erased, Failure>) {
        let erased = match result {
            Ok(erased) => erased,
            Err(failure) => {
                self.toast(ToastKind::Error, failure.text);
                return;
            }
        };
        if let Some(first) = erased.failed.first() {
            self.toast(
                ToastKind::Error,
                format!(
                    "{} could not be removed from the trash. First: {first}",
                    count(erased.failed.len(), "old item", "old items")
                ),
            );
        }
        if erased.count == 0 {
            return;
        }
        self.forget_icons(&erased.gone);
        self.toast(
            ToastKind::Info,
            format!(
                "{} removed from the trash",
                count(erased.count, "old item", "old items")
            ),
        );
        self.effects.push(Effect::LoadPlaces);
        let shown: Vec<_> = self
            .tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter(|pane| *pane.location() == Location::Trash)
            .map(|pane| pane.id)
            .collect();
        for id in shown {
            self.load(id);
        }
    }
}
