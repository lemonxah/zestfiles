use super::dialog::{Confirm, Dialog, FolderName, NewKind};
use super::effect::{Effect, JobSpec};
use super::errands::Errand;
use super::lookups::{Lookup, Purpose};
use super::menu::MenuEntry;
use super::menus::item;
use super::message::{DropAction, Failure, Message, PaneId, SidebarItem};
use super::results::{is_under, mentioned};
use super::{App, ToastKind, ids};
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use zestfiles_core::entry::display_name;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::undo::{self, Change};

#[derive(Clone, Debug)]
pub enum FolderMessage {
    Paste(PathBuf),
    New(PathBuf),
    Rename(PathBuf),
    Trash(PathBuf),
    Properties(PathBuf),
    Send {
        action: DropAction,
        paths: Vec<PathBuf>,
        folder: PathBuf,
    },
}

pub(super) fn moved_path(path: &Path, from: &Path, to: &Path) -> Option<PathBuf> {
    let rest = path.strip_prefix(from).ok()?;
    Some(if rest.as_os_str().is_empty() {
        to.to_path_buf()
    } else {
        to.join(rest)
    })
}

pub(super) fn place_of(target: &SidebarItem) -> Option<PathBuf> {
    match target {
        SidebarItem::Place(Location::Path(path)) | SidebarItem::Folder(path) => Some(path.clone()),
        SidebarItem::Bookmark(bookmark) => bookmark.path(),
        SidebarItem::Device(device) => device.mount.clone(),
        SidebarItem::Share(share) => share.mounted.then(|| share.path.clone()),
        SidebarItem::Place(_)
        | SidebarItem::Host(_)
        | SidebarItem::Tag(_)
        | SidebarItem::Search(_) => None,
    }
}

impl App {
    pub(super) fn paste_entry(&self, folder: &Path) -> MenuEntry {
        item(
            Command::PasteInto.title(),
            "edit-paste",
            Message::Folder(FolderMessage::Paste(folder.to_path_buf())),
        )
    }

    pub(super) fn new_folder_entry(&self, folder: &Path) -> MenuEntry {
        item(
            "New folder…",
            "folder-new",
            Message::Folder(FolderMessage::New(folder.to_path_buf())),
        )
    }

    pub(super) fn properties_entry(&self, folder: &Path) -> MenuEntry {
        item(
            "Properties",
            "document-properties",
            Message::Folder(FolderMessage::Properties(folder.to_path_buf())),
        )
    }

    pub(super) fn can_rename_folder(&self, folder: &Path) -> bool {
        folder.parent().is_some()
            && !self.env.home.starts_with(folder)
            && self.archive_at(folder).is_none()
    }

    pub(super) fn folder_file_entries(&self, folder: &Path) -> Vec<MenuEntry> {
        if let Some(archive) = self.archive_at(folder) {
            return if archive == folder {
                vec![MenuEntry::Separator, self.properties_entry(folder)]
            } else {
                Vec::new()
            };
        }
        let path = folder.to_path_buf();
        let movable = self.can_rename_folder(folder);
        vec![
            MenuEntry::Separator,
            self.new_folder_entry(folder),
            self.paste_entry(folder),
            MenuEntry::Separator,
            item(
                "Rename folder…",
                "document-edit",
                Message::Folder(FolderMessage::Rename(path.clone())),
            )
            .when(movable),
            item(
                Command::Trash.title(),
                "user-trash",
                Message::Folder(FolderMessage::Trash(path)),
            )
            .when(movable),
            MenuEntry::Separator,
            self.properties_entry(folder),
        ]
    }

    pub(super) fn sidebar_file_entries(&self, target: &SidebarItem) -> Vec<MenuEntry> {
        let Some(folder) = place_of(target) else {
            return Vec::new();
        };
        match target {
            SidebarItem::Folder(_) => self.folder_file_entries(&folder),
            SidebarItem::Place(_) => vec![
                MenuEntry::Separator,
                self.new_folder_entry(&folder),
                self.paste_entry(&folder),
                MenuEntry::Separator,
                self.properties_entry(&folder),
            ],
            _ => vec![
                MenuEntry::Separator,
                self.paste_entry(&folder),
                MenuEntry::Separator,
                self.properties_entry(&folder),
            ],
        }
    }

    pub(super) fn paste_into_selected(&mut self) {
        match self.selected_folder().map(Path::to_path_buf) {
            Some(folder) => self.folder_message(FolderMessage::Paste(folder)),
            None => self.toast(ToastKind::Info, "Select one folder to paste into it"),
        }
    }

    pub(super) fn folder_message(&mut self, message: FolderMessage) {
        self.menu = None;
        match message {
            FolderMessage::Paste(folder) => {
                if self.waits_for_copies() {
                    return;
                }
                let pane = self.pane().id;
                self.effects
                    .push(Effect::Errand(Errand::Paste { pane, folder }));
            }
            FolderMessage::New(folder) => self.new_item_in(folder, NewKind::Folder, Vec::new()),
            FolderMessage::Rename(path) => {
                self.dialogs.push(Dialog::FolderName(FolderName {
                    name: display_name(&path),
                    path,
                    problem: None,
                    busy: false,
                }));
                self.effects
                    .push(Effect::SelectText(ids::dialog(), usize::MAX));
            }
            FolderMessage::Trash(path) => {
                if self.config.behaviour.confirm_trash {
                    self.dialogs
                        .push(Dialog::Confirm(Confirm::Trash(vec![path])));
                } else {
                    self.start_job(JobSpec::Trash(vec![path]));
                }
            }
            FolderMessage::Properties(path) => {
                self.look_up(Lookup::Read {
                    paths: vec![path],
                    purpose: Purpose::Properties,
                });
            }
            FolderMessage::Send {
                action,
                paths,
                folder,
            } => {
                self.remember_target(&folder);
                self.start_job(JobSpec::Transfer {
                    action,
                    sources: paths,
                    folder,
                });
            }
        }
    }

    pub(super) fn submit_folder_name(&mut self) {
        let Some(Dialog::FolderName(open)) = self.dialogs.last_mut() else {
            return;
        };
        if open.busy || open.problem.is_some() || open.name.is_empty() {
            return;
        }
        if open.name == display_name(&open.path) {
            self.dialogs.pop();
            return;
        }
        open.busy = true;
        let errand = Errand::RenameFolder(open.path.clone(), open.name.clone());
        self.renaming += 1;
        self.effects.push(Effect::Errand(errand));
    }

    pub(super) fn folder_renamed(
        &mut self,
        old: &Path,
        result: Result<(PathBuf, Change), Failure>,
    ) {
        self.renaming = self.renaming.saturating_sub(1);
        let waiting = self.dialogs.iter().rposition(
            |dialog| matches!(dialog, Dialog::FolderName(name) if name.busy && name.path == old),
        );
        match (result, waiting) {
            (Ok((path, change)), waiting) => {
                if let Some(waiting) = waiting {
                    self.dialogs.remove(waiting);
                }
                self.results_changed(std::slice::from_ref(&change), &[]);
                self.record(format!("rename to “{}”", display_name(&path)), vec![change]);
                self.follow_moves(&[(old.to_path_buf(), path.clone())]);
                if let Some(parent) = path.parent() {
                    self.reload_showing(&[parent.to_path_buf()], std::slice::from_ref(&path));
                }
            }
            (Err(failure), Some(waiting)) => {
                if let Some(Dialog::FolderName(name)) = self.dialogs.get_mut(waiting) {
                    name.busy = false;
                    name.problem = Some(failure.text);
                }
                self.effects.push(Effect::Focus(ids::dialog()));
            }
            (Err(failure), None) => self.toast(ToastKind::Error, failure.text),
        }
    }

    pub(super) fn follow_moves(&mut self, moves: &[(PathBuf, PathBuf)]) {
        let hidden = self.config.view.show_hidden;
        let followed = |path: &Path| -> Option<PathBuf> {
            let last = moves.iter().fold(path.to_path_buf(), |path, (from, to)| {
                moved_path(&path, from, to).unwrap_or(path)
            });
            (last != path).then_some(last)
        };
        for pane in self.tabs.iter_mut().flat_map(|tab| &mut tab.panes) {
            for (from, to) in moves {
                pane.follow_move(from, to);
            }
        }
        let panes: Vec<(PaneId, Location)> = self
            .panes()
            .filter_map(|pane| {
                let location = match self.lasting(pane.location()) {
                    Location::Path(path) => Location::Path(followed(&path)?),
                    Location::Archive { file, inside } => Location::Archive {
                        file: followed(&file)?,
                        inside,
                    },
                    _ => return None,
                };
                Some((pane.id, location))
            })
            .collect();
        for (id, location) in panes {
            if self
                .find_pane(id)
                .is_some_and(super::pane::Pane::searches_elsewhere)
            {
                self.search_follows(id, location);
                continue;
            }
            let tree = self
                .find_pane_mut(id)
                .map(|pane| std::mem::take(&mut pane.tree));
            if !self.search_follows(id, location.clone()) {
                self.navigate(id, location);
            }
            if let Some((pane, tree)) = self.find_pane_mut(id).zip(tree) {
                pane.tree.reopen(tree);
            }
            self.show_branches(id);
        }
        let open: Vec<(PathBuf, PathBuf)> = self
            .sidebar
            .tree_open
            .iter()
            .filter_map(|folder| Some((folder.clone(), followed(folder)?)))
            .collect();
        for (old, _) in &open {
            self.sidebar.tree_open.remove(old);
            self.sidebar.tree.remove(old);
        }
        for (_, new) in open {
            self.sidebar.tree_open.insert(new.clone());
            self.effects.push(Effect::Tree(new, hidden));
        }
        self.refresh_tree(moves.iter().flat_map(|(from, to)| [from, to]));
        self.move_icons(moves);
    }

    fn refresh_tree<'a>(&mut self, changed: impl Iterator<Item = &'a PathBuf>) {
        if !self.config.interface.tree {
            return;
        }
        let hidden = self.config.view.show_hidden;
        let open = &self.sidebar.tree_open;
        let folders: BTreeSet<&Path> = changed
            .filter_map(|path| path.parent())
            .filter(|folder| open.contains(*folder))
            .collect();
        self.effects.extend(
            folders
                .into_iter()
                .map(|folder| Effect::Tree(folder.to_path_buf(), hidden)),
        );
    }

    pub(super) fn follow_changes(&mut self, changes: &[Change], undone: bool) {
        let moves = undo::moves(changes, undone);
        self.follow_moves(&moves);
        self.move_recent(moves);
    }

    pub(super) fn leave_removed(&mut self, spec: &JobSpec, moved: &[(PathBuf, PathBuf)]) {
        let removed: HashSet<PathBuf> = match spec {
            JobSpec::Delete(paths) | JobSpec::Trash(paths) => paths.iter().cloned().collect(),
            JobSpec::Undo(record) | JobSpec::Redo(record) => mentioned(&record.changes).0,
            JobSpec::Transfer {
                action: DropAction::Move,
                sources,
                ..
            }
            | JobSpec::Gather { sources, .. } => sources.iter().cloned().collect(),
            JobSpec::GoOn {
                action: DropAction::Move,
                items,
                ..
            } => items.iter().map(|item| item.source.clone()).collect(),
            _ => return,
        };
        let shown: Vec<PathBuf> = self
            .panes()
            .filter_map(|pane| self.real_folder(pane))
            .chain(self.sidebar.tree_open.iter().cloned())
            .collect();
        let moved: Vec<(PathBuf, PathBuf)> = moved
            .iter()
            .filter(|(from, _)| shown.iter().any(|folder| folder.starts_with(from)))
            .cloned()
            .collect();
        if !moved.is_empty() {
            self.follow_moves(&moved);
        }
        let inside: Vec<(PaneId, PathBuf)> = self
            .panes()
            .filter_map(|pane| {
                let place = match self.lasting(pane.location()) {
                    Location::Path(path) | Location::Archive { file: path, .. } => path,
                    _ => return None,
                };
                is_under(&place, &removed).then_some((pane.id, place))
            })
            .collect();
        for (pane, place) in inside {
            self.look_up(Lookup::Nearest { pane, place });
        }
        self.refresh_tree(removed.iter());
    }

    pub(super) fn leave_for(&mut self, id: PaneId, above: Location) {
        let elsewhere = self
            .find_pane(id)
            .is_some_and(super::pane::Pane::searches_elsewhere);
        if !(elsewhere && self.search_follows(id, above.clone())) {
            self.navigate(id, above);
        }
    }

    pub(super) fn leave_trashed(&mut self, changes: &[Change]) {
        let trashed: Vec<&PathBuf> = changes
            .iter()
            .filter_map(|change| match change {
                Change::Trashed(item) => Some(&item.original),
                _ => None,
            })
            .collect();
        for path in &trashed {
            let Some(parent) = path.parent() else {
                continue;
            };
            let inside: Vec<PaneId> = self
                .panes()
                .filter(|pane| {
                    self.place_of(pane.location())
                        .is_some_and(|place| place.starts_with(path))
                })
                .map(|pane| pane.id)
                .collect();
            for id in inside {
                self.leave_for(id, Location::Path(parent.to_path_buf()));
            }
        }
        self.refresh_tree(trashed.into_iter());
    }
}
