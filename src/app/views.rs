use super::message::{Message, PaneId};
use super::pane::Pane;
use super::{App, ToastKind};
use std::path::PathBuf;
use zestfiles_core::config::{View, ViewMode};
use zestfiles_core::nav::Location;
use zestfiles_core::session::FolderView;
use zestfiles_core::view::{GroupKey, Sort};

type Look = (ViewMode, Sort, GroupKey, u32);

#[derive(Clone, Debug)]
pub struct OldViews {
    folders: Vec<FolderView>,
    view: View,
    panes: Vec<(PaneId, Location, Look)>,
}

#[derive(Clone, Debug)]
pub enum ViewsMessage {
    UseForAll,
    ForgetAll,
    Restore(Box<OldViews>),
}

fn look(pane: &Pane) -> Look {
    (pane.mode, pane.sort, pane.group, pane.zoom)
}

impl App {
    fn old_views(&self) -> OldViews {
        OldViews {
            folders: self.session.folders.clone(),
            view: self.config.view.clone(),
            panes: self
                .tabs
                .iter()
                .flat_map(|tab| &tab.panes)
                .map(|pane| (pane.id, pane.location().clone(), look(pane)))
                .collect(),
        }
    }

    pub(super) fn views_message(&mut self, message: ViewsMessage) {
        self.menu = None;
        match message {
            ViewsMessage::UseForAll => {
                let old = self.old_views();
                self.session.folders.clear();
                self.use_as_default();
                self.show_views(old, "All folders use this view now");
            }
            ViewsMessage::ForgetAll => {
                let old = self.old_views();
                self.session.folders.clear();
                self.show_views(old, "All folders use the default view now");
            }
            ViewsMessage::Restore(old) => self.restore_views(*old),
        }
    }

    fn show_views(&mut self, old: OldViews, text: &str) {
        self.session_stale = true;
        self.show_looks(|_| None);
        let undo = Message::Views(ViewsMessage::Restore(Box::new(old)));
        self.toast_with(ToastKind::Success, text, Some(("Undo".into(), undo)));
    }

    fn restore_views(&mut self, old: OldViews) {
        let newer = std::mem::replace(&mut self.session.folders, old.folders);
        let changed: Vec<PathBuf> = newer.iter().map(|view| view.path.clone()).collect();
        for view in newer {
            self.session.remember(view);
        }
        self.session_stale = true;
        let view = old.view;
        self.change_config(|config| {
            config.view.mode = view.mode;
            config.view.sort = view.sort;
            config.view.group = view.group;
            config.view.icon_size = view.icon_size;
            config.view.compact_icon_size = view.compact_icon_size;
            config.view.details_icon_size = view.details_icon_size;
        });
        self.show_looks(|pane| {
            let since = |path| changed.iter().any(|folder| folder == path);
            old.panes
                .iter()
                .find(|(id, location, _)| {
                    *id == pane.id
                        && location == pane.location()
                        && !pane.folder().is_some_and(since)
                })
                .map(|(_, _, look)| *look)
        });
    }

    fn show_looks(&mut self, known: impl Fn(&Pane) -> Option<Look>) {
        let config = self.config.clone();
        let mut listed = Vec::new();
        for pane in self.tabs.iter_mut().flat_map(|tab| &mut tab.panes) {
            let before = look(pane);
            match known(pane) {
                Some(look) => (pane.mode, pane.sort, pane.group, pane.zoom) = look,
                None => pane.apply_view(&self.session, &config),
            }
            if (before.1, before.2) != (pane.sort, pane.group) {
                pane.hold = None;
            }
            if before.0 != pane.mode {
                listed.push(pane.id);
            }
            pane.arrange(&config);
        }
        for id in listed {
            self.show_branches(id);
        }
        self.thumbs_stale = true;
    }
}
