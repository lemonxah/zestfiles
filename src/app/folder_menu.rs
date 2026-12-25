use super::App;
use super::menu::MenuEntry;
use super::message::Message;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;

impl App {
    fn entry_here(&self, command: Command, label: &str) -> MenuEntry {
        let mut entry = self.entry_as(command, label);
        if let MenuEntry::Item {
            message, shortcut, ..
        } = &mut entry
        {
            *message = Message::Here(command);
            if !self.pane().selection.is_empty() {
                shortcut.clear();
            }
        }
        entry
    }

    pub(super) fn open_folder_menu(&self) -> Vec<MenuEntry> {
        let pane = self.pane();
        if pane.location() == &Location::Trash {
            return vec![self.entry_for(Command::EmptyTrash).when(!pane.is_empty())];
        }
        let writable = pane.accepts_files();
        let in_folder = pane.folder().is_some();
        vec![
            self.entry_for(Command::NewFolder).when(writable),
            self.new_file_menu(writable),
            self.entry_for(Command::Paste).when(writable),
            self.entry_here(Command::AddBookmark, "Add bookmark")
                .when(in_folder),
            self.entry_here(Command::OpenTerminal, "Open terminal here")
                .when(in_folder),
            self.entry_here(Command::Properties, "Properties")
                .when(in_folder),
        ]
    }

    pub(super) fn command_here(&mut self, command: Command) {
        let id = self.pane().id;
        let selection = std::mem::take(&mut self.pane_mut().selection);
        self.command(command);
        if let Some(pane) = self.find_pane_mut(id) {
            pane.selection = selection;
        }
    }
}
