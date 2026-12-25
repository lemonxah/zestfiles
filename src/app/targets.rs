use super::App;
use super::folders::FolderMessage;
use super::menu::MenuEntry;
use super::menus::item;
use super::message::{DropAction, Message};
use crate::ui::files::names::short_path;
use std::path::{Path, PathBuf};
use zestfiles_core::devices::DeviceKind;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;

const BOOKMARKS_SHOWN: usize = 12;

struct Target {
    label: String,
    icon: &'static str,
    folder: PathBuf,
}

impl App {
    pub(super) fn remember_target(&mut self, folder: &Path) {
        self.session.remember_target(folder.to_path_buf());
        self.session_stale = true;
    }

    fn targets(&self, paths: &[PathBuf]) -> [Vec<Target>; 3] {
        let home = &self.env.home;
        let last = self.session.targets.iter().map(|folder| Target {
            label: Location::Path(folder.clone()).title(home),
            icon: "folder",
            folder: folder.clone(),
        });
        let bookmarks = self
            .sidebar
            .bookmarks
            .iter()
            .filter_map(|bookmark| {
                Some(Target {
                    label: bookmark.title(),
                    icon: "bookmark",
                    folder: bookmark.path()?,
                })
            })
            .filter(|target| !self.sidebar.missing.contains(&target.folder))
            .take(BOOKMARKS_SHOWN);
        let shown = |(device, _): &&_| self.shows_device(device);
        let drives = self
            .sidebar
            .devices
            .iter()
            .filter(shown)
            .filter_map(|(device, _)| {
                let removable = device.ejectable || device.kind != DeviceKind::Internal;
                Some(Target {
                    label: device.label.clone(),
                    icon: "drive-removable",
                    folder: device
                        .mount
                        .clone()
                        .filter(|_| removable && !device.system)?,
                })
            });
        let mut seen: Vec<PathBuf> = Vec::new();
        let mut fitting = |target: &Target| {
            let folder = &target.folder;
            let inside = paths.iter().any(|path| folder.starts_with(path));
            let same = paths.iter().all(|path| path.parent() == Some(folder));
            let fits = !inside && !same && !seen.contains(folder);
            if fits {
                seen.push(folder.clone());
            }
            fits
        };
        let mut groups: [Vec<Target>; 3] = [
            last.filter(&mut fitting).collect(),
            bookmarks.filter(&mut fitting).collect(),
            drives.filter(&mut fitting).collect(),
        ];
        let labels: Vec<String> = groups
            .iter()
            .flatten()
            .map(|target| target.label.clone())
            .collect();
        for target in groups.iter_mut().flatten() {
            if labels
                .iter()
                .filter(|label| **label == target.label)
                .count()
                > 1
            {
                target.label = short_path(&target.folder, home);
            }
        }
        groups
    }

    pub(super) fn send_menu(&self, action: DropAction, paths: &[PathBuf]) -> MenuEntry {
        let split = self.tab().other().is_some_and(|pane| pane.accepts_files());
        let (label, icon, choose, other) = match action {
            DropAction::Move => (
                "Move to",
                "go-jump",
                Command::MoveTo,
                Command::MoveToOtherPane,
            ),
            _ => (
                "Copy to",
                "edit-copy",
                Command::CopyTo,
                Command::CopyToOtherPane,
            ),
        };
        let mut entries = Vec::new();
        for group in self.targets(paths) {
            entries.extend(group.into_iter().map(|target| {
                let message = FolderMessage::Send {
                    action,
                    paths: paths.to_vec(),
                    folder: target.folder,
                };
                item(target.label, target.icon, Message::Folder(message))
            }));
            if !matches!(entries.last(), None | Some(MenuEntry::Separator)) {
                entries.push(MenuEntry::Separator);
            }
        }
        entries.push(self.entry_for(other).when(split));
        entries.push(self.entry_as(choose, &format!("{label}…")));
        MenuEntry::Submenu {
            label: label.into(),
            icon,
            entries,
        }
    }

    pub(super) fn send_menus(&self) -> [MenuEntry; 2] {
        let paths = self.pane().selected_paths();
        [DropAction::Copy, DropAction::Move].map(|action| self.send_menu(action, &paths))
    }
}
