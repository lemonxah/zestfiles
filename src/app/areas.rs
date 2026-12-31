use super::dialog::DialogMessage;
use super::effect::Effect;
use super::folders::FolderMessage;
use super::message::{Message, PaneId, SidebarItem, SidebarMessage, TabMessage};
use super::tags::TagMessage;
use super::{App, ToastKind, keys};
use iced::keyboard::{Key, Modifiers};
use std::path::Path;
use zestfiles_core::devices::Device;
use zestfiles_core::keymap::Command;
use zestfiles_core::network::{Origin, Share};
use zestfiles_core::selection::{Layout, Motion};

const TABS: [Command; 9] = [
    Command::TabOne,
    Command::TabTwo,
    Command::TabThree,
    Command::TabFour,
    Command::TabFive,
    Command::TabSix,
    Command::TabSeven,
    Command::TabEight,
    Command::TabNine,
];

fn leaves_the_files_alone(command: Command) -> bool {
    matches!(
        command,
        Command::OpenTerminal
            | Command::Back
            | Command::Forward
            | Command::Up
            | Command::Home
            | Command::Reload
            | Command::EditLocation
            | Command::Search
            | Command::SaveSearch
            | Command::Filter
            | Command::NewTab
            | Command::CloseTab
            | Command::ReopenTab
            | Command::NextTab
            | Command::PreviousTab
            | Command::MoveTabLeft
            | Command::MoveTabRight
            | Command::MoveTabToWindow
            | Command::NewWindow
            | Command::CloseWindow
            | Command::SplitView
            | Command::CompareSides
            | Command::CopyMissingLeft
            | Command::CopyMissingRight
            | Command::OtherPane
            | Command::MoveSplitLeft
            | Command::MoveSplitRight
            | Command::NarrowSidebar
            | Command::WidenSidebar
            | Command::WidenPreview
            | Command::NarrowPreview
            | Command::NextArea
            | Command::PreviousArea
            | Command::Undo
            | Command::Redo
            | Command::IconView
            | Command::CompactView
            | Command::DetailsView
            | Command::DiskUsage
            | Command::LargestFiles
            | Command::FindDuplicates
            | Command::OlderVersions
            | Command::ZoomIn
            | Command::ZoomOut
            | Command::ZoomReset
            | Command::Administrator
            | Command::ToggleHidden
            | Command::ToggleSidebar
            | Command::ToggleTree
            | Command::TogglePreview
            | Command::ToggleStatusBar
            | Command::ToggleThumbnails
            | Command::ConnectServer
            | Command::Preferences
            | Command::Shortcuts
            | Command::About
    ) || TABS.contains(&command)
}

impl App {
    pub fn areas_take_keys(&self) -> bool {
        self.menu.is_none() && self.dialogs.is_empty() && self.quick_look.is_none()
    }

    pub fn bound(&self, key: &Key, modified: &Key, modifiers: Modifiers) -> Option<Command> {
        keys::shortcuts(key, modified, modifiers)
            .iter()
            .find_map(|shortcut| self.keymap.command(shortcut))
    }

    pub fn passes_an_area(&self, key: &Key, modified: &Key, modifiers: Modifiers) -> bool {
        self.bound(key, modified, modifiers).is_some_and(|command| {
            leaves_the_files_alone(command)
                || self.chooser.is_some() && command == Command::OpenInNewTab
        })
    }

    pub(super) fn step_area(&mut self, forward: bool) {
        let pane = self.pane_mut();
        pane.location_edit = None;
        let id = pane.id;
        self.commit_rename(id);
        self.effects.push(Effect::FocusArea(forward));
    }

    pub(super) fn leave_field(&mut self, id: PaneId) {
        self.focus_pane(id);
        if let Some(pane) = self.find_pane_mut(id) {
            let only = Layout {
                columns: 1,
                rows_per_page: 1,
            };
            pane.with_selection(|selection, order| {
                if selection.in_order(order).is_empty() {
                    selection.step(order, Motion::First, only, false);
                }
            });
        }
        self.scroll_to_cursor(id);
    }

    pub(super) fn go_to_tab(&mut self, command: Command) {
        if let Some(index) = TABS.iter().position(|known| *known == command) {
            self.tab_message(TabMessage::Select(index));
        }
    }

    pub(super) fn shift_tab(&mut self, by: isize) {
        if let Some(to) = self.active.checked_add_signed(by) {
            self.tab_message(TabMessage::Move {
                from: self.active,
                to,
            });
        }
    }

    pub fn rename_message(&self, item: &SidebarItem) -> Option<Message> {
        match item {
            SidebarItem::Bookmark(bookmark) => Some(Message::Sidebar(
                SidebarMessage::RenameBookmark(bookmark.uri.clone()),
            )),
            SidebarItem::Folder(folder) => self
                .can_rename_folder(folder)
                .then(|| Message::Folder(FolderMessage::Rename(folder.clone()))),
            SidebarItem::Tag(tag) => self
                .chooser
                .is_none()
                .then(|| Message::Dialog(DialogMessage::Tag(TagMessage::Edit(tag.clone())))),
            SidebarItem::Search(search) => Some(Message::Sidebar(SidebarMessage::RenameSearch(
                search.name.clone(),
            ))),
            _ => None,
        }
    }

    pub fn mount_message(&self, item: &SidebarItem) -> Option<SidebarMessage> {
        match item {
            SidebarItem::Device(device) if self.sidebar.busy.contains(&device.node) => None,
            SidebarItem::Device(device) if device.mount.is_none() => {
                Some(SidebarMessage::Mount(device.clone()))
            }
            SidebarItem::Device(device) => self.release(device),
            SidebarItem::Share(share) if share.mounted => self.disconnect(share),
            _ => None,
        }
    }

    fn release(&self, device: &Device) -> Option<SidebarMessage> {
        let target = Box::new(device.clone());
        if self.can_eject(device) {
            Some(SidebarMessage::Eject(target))
        } else {
            self.can_unmount(device)
                .then_some(SidebarMessage::Unmount(target))
        }
    }

    fn disconnect(&self, share: &Share) -> Option<SidebarMessage> {
        (share.origin != Origin::Fstab && !self.sidebar.busy.contains(&share.path))
            .then(|| SidebarMessage::Disconnect(share.clone()))
    }

    pub(super) fn release_shown_drive(&mut self) {
        let message = self
            .real_folder(self.pane())
            .and_then(|folder| self.drive_of(&folder))
            .and_then(|item| self.mount_message(&item));
        match message {
            Some(message) => self.sidebar_message(message),
            None => self.toast(
                ToastKind::Info,
                "The folder shown is not on a drive that can be unmounted",
            ),
        }
    }

    fn drive_of(&self, folder: &Path) -> Option<SidebarItem> {
        let devices = self.sidebar.devices.iter().filter_map(|(device, _)| {
            let mount = device.mount.as_deref()?;
            Some((mount, SidebarItem::Device(Box::new(device.clone()))))
        });
        let shares = self
            .sidebar
            .shares
            .iter()
            .filter(|share| share.mounted)
            .map(|share| (share.path.as_path(), SidebarItem::Share(share.clone())));
        devices
            .chain(shares)
            .filter(|(mount, _)| folder.starts_with(mount))
            .max_by_key(|(mount, _)| mount.components().count())
            .map(|(_, item)| item)
    }
}
