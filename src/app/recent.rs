use super::dialog::{Confirm, Dialog};
use super::effect::Effect;
use super::errands::Errand;
use super::message::{Failure, PaneId};
use super::pane::Pane;
use super::{App, ToastKind};
use std::path::PathBuf;
use zestfiles_core::nav::Location;
use zestfiles_core::undo::Change;

impl App {
    pub(super) fn panes(&self) -> impl Iterator<Item = &Pane> {
        self.tabs.iter().flat_map(|tab| &tab.panes)
    }

    pub(super) fn remove_recent(&mut self) {
        if *self.pane().location() != Location::Recent {
            self.toast(ToastKind::Info, "Open Recent to remove files from it");
            return;
        }
        let paths = self.pane().selected_paths();
        if !paths.is_empty() {
            self.effects
                .push(Effect::Errand(Errand::RemoveRecent(paths)));
        }
    }

    pub(super) fn ask_clear_recent(&mut self) {
        self.dialogs.push(Dialog::Confirm(Confirm::ClearRecent));
    }

    pub(super) fn move_recent(&mut self, moves: Vec<(PathBuf, PathBuf)>) {
        let shown = self
            .panes()
            .any(|pane| *pane.location() == Location::Recent);
        if shown && !moves.is_empty() {
            self.effects.push(Effect::Errand(Errand::MoveRecent(moves)));
        }
    }

    pub(super) fn renamed_in_recent(&mut self, changes: &[Change]) {
        let moves = changes
            .iter()
            .filter_map(|change| match change {
                Change::Moved { from, to } => Some((from.clone(), to.clone())),
                _ => None,
            })
            .collect();
        self.move_recent(moves);
    }

    pub(super) fn recent_changed(&mut self, result: Result<(), Failure>, select: &[PathBuf]) {
        self.report(result);
        let panes: Vec<PaneId> = self
            .panes()
            .filter(|pane| *pane.location() == Location::Recent)
            .map(|pane| pane.id)
            .collect();
        for id in panes {
            if let Some(pane) = self.find_pane_mut(id)
                && !select.is_empty()
            {
                pane.select_after = select.to_vec();
            }
            self.load(id);
        }
    }
}
