use super::App;
use super::menu::MenuEntry;
use super::message::{
    DragMessage, DropAction, Message, OpenIn, PaneMessage, SidebarItem, SidebarMessage, TabMessage,
};
use super::views::ViewsMessage;
use super::windows::WindowMessage;
use std::path::{Path, PathBuf};
use zestfiles_core::Entry;
use zestfiles_core::config::{Column, Section, ViewMode};
use zestfiles_core::entry::display_name;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::places;
use zestfiles_core::view::{GroupKey, SortKey};

pub const SORTS: [(SortKey, &str); 17] = [
    (SortKey::Name, "Name"),
    (SortKey::Size, "Size"),
    (SortKey::Modified, "Modified"),
    (SortKey::Created, "Created"),
    (SortKey::Accessed, "Accessed"),
    (SortKey::Type, "Type"),
    (SortKey::Extension, "Extension"),
    (SortKey::Owner, "Owner"),
    (SortKey::Group, "Group"),
    (SortKey::Permissions, "Permissions"),
    (SortKey::Dimensions, "Dimensions"),
    (SortKey::Duration, "Duration"),
    (SortKey::Taken, "Date taken"),
    (SortKey::Artist, "Artist"),
    (SortKey::Title, "Title"),
    (SortKey::Album, "Album"),
    (SortKey::Deleted, "Deleted"),
];

pub const GROUPS: [(GroupKey, &str); 5] = [
    (GroupKey::None, "None"),
    (GroupKey::Name, "Name"),
    (GroupKey::Type, "Type"),
    (GroupKey::Modified, "Modified"),
    (GroupKey::Size, "Size"),
];

pub const COLUMNS: [(Column, &str); 20] = [
    (Column::Name, "Name"),
    (Column::Size, "Size"),
    (Column::Type, "Type"),
    (Column::Modified, "Modified"),
    (Column::Created, "Created"),
    (Column::Accessed, "Accessed"),
    (Column::Extension, "Extension"),
    (Column::Owner, "Owner"),
    (Column::Group, "Group"),
    (Column::Permissions, "Permissions"),
    (Column::LinkTarget, "Link target"),
    (Column::Location, "Location"),
    (Column::GitStatus, "Git status"),
    (Column::Dimensions, "Dimensions"),
    (Column::Duration, "Duration"),
    (Column::Taken, "Date taken"),
    (Column::Artist, "Artist"),
    (Column::Title, "Title"),
    (Column::Album, "Album"),
    (Column::Deleted, "Deleted"),
];

pub fn sorts(trash: bool) -> impl Iterator<Item = &'static (SortKey, &'static str)> {
    SORTS
        .iter()
        .filter(move |(key, _)| trash || *key != SortKey::Deleted)
}

pub fn columns(trash: bool) -> impl Iterator<Item = &'static (Column, &'static str)> {
    COLUMNS
        .iter()
        .filter(move |(column, _)| trash || *column != Column::Deleted)
}

pub fn column_title(column: Column, trash: bool) -> &'static str {
    match column {
        Column::Location if trash => "Original folder",
        column => COLUMNS
            .iter()
            .find(|(known, _)| *known == column)
            .map_or("", |(_, title)| title),
    }
}

pub fn item(label: impl Into<String>, icon: &'static str, message: Message) -> MenuEntry {
    MenuEntry::Item {
        label: label.into(),
        icon,
        app_icon: None,
        shortcut: String::new(),
        checked: None,
        enabled: true,
        danger: false,
        message,
    }
}

pub(super) fn check(label: impl Into<String>, checked: bool, message: Message) -> MenuEntry {
    MenuEntry::Item {
        label: label.into(),
        icon: "",
        app_icon: None,
        shortcut: String::new(),
        checked: Some(checked),
        enabled: true,
        danger: false,
        message,
    }
}

impl MenuEntry {
    pub(super) fn when(mut self, condition: bool) -> Self {
        if let Self::Item { enabled, .. } = &mut self {
            *enabled &= condition;
        }
        self
    }

    pub(super) fn dangerous(mut self) -> Self {
        if let Self::Item { danger, .. } = &mut self {
            *danger = true;
        }
        self
    }
}

pub fn command_icon(command: Command) -> &'static str {
    match command {
        Command::Open => "document-open",
        Command::OpenInNewTab => "tab-new",
        Command::OpenInNewWindow | Command::NewWindow | Command::MoveTabToWindow => "window-new",
        Command::OpenTerminal => "utilities-terminal",
        Command::Back => "go-previous",
        Command::Forward => "go-next",
        Command::Up => "go-up",
        Command::Home => "go-home",
        Command::Reload => "view-refresh",
        Command::Search => "edit-find",
        Command::Cut => "edit-cut",
        Command::Copy | Command::CopyTo | Command::CopyToOtherPane | Command::Duplicate => {
            "edit-copy"
        }
        Command::Paste | Command::PasteInto => "edit-paste",
        Command::PasteLink | Command::CreateLink => "insert-link",
        Command::Rename => "document-edit",
        Command::NewFolder | Command::NewFolderWithSelection => "folder-new",
        Command::NewFile => "document-new",
        Command::Trash => "user-trash",
        Command::Delete | Command::EmptyTrash => "edit-delete",
        Command::RemoveRecent | Command::ClearRecent => "clock",
        Command::Restore | Command::Undo => "edit-undo",
        Command::Redo => "edit-redo",
        Command::SelectAll => "edit-select-all",
        Command::FindDuplicates => "duplicates",
        Command::OlderVersions => "clock",
        Command::ExtractHere
        | Command::ExtractToFolder
        | Command::ExtractTo
        | Command::ExtractAndTrash
        | Command::Compress => "package-x-generic",
        Command::Properties => "document-properties",
        Command::AddBookmark | Command::SaveSearch => "bookmark-new",
        Command::QuickLook => "view-fullscreen",
        Command::ChangeIcon => "preferences-appearance",
        Command::SetWallpaper => "preferences-desktop-wallpaper",
        Command::Preferences => "preferences-system",
        Command::ConnectServer => "network-server",
        Command::SplitView => "view-split-left-right",
        Command::CompareSides => "compare",
        Command::MoveTo | Command::MoveToOtherPane => "go-jump",
        _ => "",
    }
}

impl App {
    pub fn shortcut_text(&self, command: Command) -> String {
        let bound = self.keymap.shortcuts(command);
        command
            .default_keys()
            .iter()
            .filter_map(|key| zestfiles_core::keymap::Shortcut::parse(key))
            .find(|key| bound.contains(&key))
            .or_else(|| bound.first().map(|shortcut| (*shortcut).clone()))
            .map(|shortcut| shortcut.to_string())
            .unwrap_or_default()
    }

    pub fn entry_for(&self, command: Command) -> MenuEntry {
        self.entry_as(command, command.title())
    }

    pub(super) fn entry_as(&self, command: Command, label: &str) -> MenuEntry {
        MenuEntry::Item {
            label: label.into(),
            icon: command_icon(command),
            app_icon: None,
            shortcut: self.shortcut_text(command),
            checked: None,
            enabled: true,
            danger: matches!(command, Command::Delete | Command::EmptyTrash),
            message: Message::Command(command),
        }
    }

    pub fn context_menu(&self) -> Vec<MenuEntry> {
        let selected = self.pane().selected();
        if *self.pane().location() == Location::Trash {
            return self.trash_menu(&selected);
        }
        if let Some(entries) = self.archive_menu(&selected) {
            return entries;
        }
        if selected.is_empty() {
            self.background_menu()
        } else {
            self.permitted(self.selection_menu(&selected))
        }
    }

    fn trash_menu(&self, selected: &[&Entry]) -> Vec<MenuEntry> {
        if selected.is_empty() {
            return vec![
                self.entry_for(Command::EmptyTrash)
                    .when(!self.pane().is_empty()),
                MenuEntry::Separator,
                self.entry_for(Command::SelectAll)
                    .when(!self.pane().is_empty()),
                self.sort_menu(),
                self.view_menu(),
            ];
        }
        let mut entries = vec![self.entry_as(Command::Restore, "Restore")];
        if selected.len() == 1 {
            entries.push(self.entry_for(Command::QuickLook));
        }
        entries.extend([
            MenuEntry::Separator,
            self.entry_for(Command::Copy),
            MenuEntry::Separator,
            self.entry_for(Command::Delete),
            MenuEntry::Separator,
            self.entry_for(Command::Properties),
        ]);
        entries
    }

    fn background_menu(&self) -> Vec<MenuEntry> {
        let pane = self.pane();
        let writable = pane.accepts_files();
        let in_folder = pane.folder().is_some();
        let mut entries = vec![
            self.entry_as(Command::NewFolder, "New folder")
                .when(writable),
            self.new_file_menu(writable),
            MenuEntry::Separator,
            self.entry_as(Command::OpenTerminal, "Open terminal here")
                .when(in_folder),
        ];
        entries.extend(pane.folder().map(|folder| self.open_folder_with(folder)));
        entries.extend([
            MenuEntry::Separator,
            self.entry_for(Command::Paste).when(writable),
            self.entry_for(Command::PasteLink).when(writable),
        ]);
        entries.extend(self.administrator_offer());
        entries.extend([
            MenuEntry::Separator,
            self.entry_for(Command::SelectAll).when(!pane.is_empty()),
            self.sort_menu(),
            self.group_menu(),
            self.view_menu(),
            MenuEntry::Separator,
        ]);
        entries.extend(self.action_entries(&[]));
        if *pane.location() == Location::Recent {
            entries.push(self.entry_for(Command::ClearRecent).when(!pane.is_empty()));
        }
        entries.push(MenuEntry::Separator);
        if pane.is_asking() {
            entries.push(self.entry_for(Command::SaveSearch));
        }
        entries.extend([self.entry_for(Command::AddBookmark).when(in_folder)]);
        if pane.snapshots && self.chooser.is_none() {
            entries.push(self.entry_for(Command::OlderVersions));
        }
        entries.extend([self.entry_for(Command::Properties).when(in_folder)]);
        entries
    }

    fn selection_menu(&self, selected: &[&Entry]) -> Vec<MenuEntry> {
        let pane = self.pane();
        let one = selected.len() == 1;
        let folders = selected.iter().all(|entry| entry.is_dir());
        let files = selected.iter().all(|entry| !entry.is_dir());
        let mut entries = vec![self.entry_for(Command::Open)];
        if folders {
            entries.push(self.entry_for(Command::OpenInNewTab));
            entries.push(self.entry_for(Command::OpenInNewWindow));
            entries.push(self.entry_for(Command::OpenInOtherPane));
        }
        if files || folders {
            entries.push(self.open_with_menu(selected));
        }
        if one {
            entries.push(self.entry_for(Command::QuickLook));
        }
        if self.can_compare_selected() {
            entries.push(self.entry_as(Command::CompareSides, "Compare the two folders"));
        }
        if one
            && folders
            && let Some(entry) = selected.first()
        {
            entries.extend(self.map_entry_of(&entry.path));
            entries.extend(self.duplicates_entry_of(&entry.path));
        }
        if one && (folders || pane.folder().is_some()) {
            entries.push(self.entry_as(Command::OpenTerminal, "Open terminal here"));
        }
        if one && let Some(entry) = selected.first() {
            if pane.search.is_some() || pane.folder().is_none() {
                entries.push(item(
                    "Show in folder",
                    "folder-open",
                    Message::ShowContaining(entry.path.clone()),
                ));
            }
            if let Some(target) = &entry.link_target {
                let target = entry.path.parent().unwrap_or(Path::new("/")).join(target);
                entries.push(item(
                    "Show link target",
                    "go-jump",
                    Message::ShowContaining(target),
                ));
            }
        }
        entries.push(MenuEntry::Separator);
        let archives = match self.archives_among(&selected[..1]).as_slice() {
            [] => Vec::new(),
            _ => self.archives_among(selected),
        };
        if !archives.is_empty() && archives.len() == selected.len() {
            if one {
                entries.push(item(
                    "Browse",
                    "folder-open",
                    Message::Go(
                        OpenIn::Here,
                        super::archives::browse(self.first_part(archives[0].clone())),
                    ),
                ));
            }
            entries.push(self.entry_for(Command::ExtractHere));
            let label = if one {
                format!(
                    "Extract to “{}/”",
                    zestfiles_core::archive::stem(&archives[0])
                )
            } else {
                "Extract each to its own folder".into()
            };
            entries.push(self.entry_as(Command::ExtractToFolder, &label));
            entries.push(self.entry_as(Command::ExtractTo, "Extract to…"));
            if !pane.administrator {
                let label = if one {
                    "Extract here and trash the archive"
                } else {
                    "Extract here and trash the archives"
                };
                entries.push(self.entry_as(Command::ExtractAndTrash, label));
            }
        }
        if one && zestfiles_core::devices::is_image(selected[0]) {
            entries.push(item(
                "Mount",
                "drive",
                Message::MountImage(selected[0].path.clone()),
            ));
        }
        entries.push(self.entry_as(Command::Compress, "Compress…"));
        entries.push(MenuEntry::Separator);
        entries.extend([self.entry_for(Command::Cut), self.entry_for(Command::Copy)]);
        if one && folders {
            entries.push(self.entry_for(Command::PasteInto));
        }
        entries.extend(self.send_menus());
        entries.push(MenuEntry::Submenu {
            label: "Copy as text".into(),
            icon: "",
            entries: vec![
                self.entry_for(Command::CopyPath),
                self.entry_for(Command::CopyName),
            ],
        });
        entries.push(MenuEntry::Separator);
        let rename = if one { "Rename…" } else { "Rename all…" };
        entries.extend([
            self.entry_as(Command::Rename, rename),
            self.entry_for(Command::Duplicate),
            self.entry_for(Command::CreateLink),
            self.entry_for(Command::NewFolderWithSelection),
            MenuEntry::Separator,
        ]);
        entries.extend(self.action_entries(selected));
        entries.push(MenuEntry::Separator);
        if one && selected[0].mime.starts_with("image/") {
            entries.push(self.entry_for(Command::SetWallpaper));
        }
        entries.push(self.tag_menu(selected));
        if folders {
            entries.push(self.entry_as(Command::ChangeIcon, "Change icon…"));
            entries.push(self.entry_for(Command::AddBookmark));
        }
        entries.push(MenuEntry::Separator);
        if *pane.location() == Location::Recent {
            entries.push(self.entry_for(Command::RemoveRecent));
        }
        if !pane.administrator {
            entries.push(self.entry_for(Command::Trash));
        }
        entries.extend([self.entry_for(Command::Delete), MenuEntry::Separator]);
        entries.extend(self.administrator_offer());
        if one && pane.snapshots {
            entries.push(self.entry_for(Command::OlderVersions));
        }
        entries.push(self.entry_for(Command::Properties));
        entries
    }

    pub(super) fn open_with_menu(&self, selected: &[&Entry]) -> MenuEntry {
        let paths: Vec<PathBuf> = selected.iter().map(|entry| entry.path.clone()).collect();
        let mime = selected
            .first()
            .map(|entry| entry.mime.clone())
            .unwrap_or_default();
        self.open_with_entries(&mime, paths)
    }

    pub(super) fn open_with_entries(&self, mime: &str, paths: Vec<PathBuf>) -> MenuEntry {
        let mut entries: Vec<MenuEntry> = self
            .apps
            .for_mime(mime)
            .into_iter()
            .filter(|app| super::opening::offered(mime, app))
            .take(12)
            .map(|app| MenuEntry::Item {
                label: app.name.clone(),
                icon: "application-x-executable",
                app_icon: app.icon.clone(),
                shortcut: String::new(),
                checked: None,
                enabled: true,
                danger: false,
                message: Message::OpenWith {
                    app: app.id.clone(),
                    paths: paths.clone(),
                },
            })
            .collect();
        entries.push(MenuEntry::Separator);
        entries.push(self.entry_as(Command::OpenWith, "Other application…"));
        MenuEntry::Submenu {
            label: "Open with".into(),
            icon: "document-open",
            entries,
        }
    }

    pub(super) fn new_file_menu(&self, writable: bool) -> MenuEntry {
        let templates = if self.env.outside.is_remote(&self.env.templates) {
            self.sidebar.templates.clone()
        } else {
            places::templates(&self.env.templates)
        };
        if templates.is_empty() || !writable {
            return self.entry_as(Command::NewFile, "New file").when(writable);
        }
        let mut entries = vec![
            self.entry_as(Command::NewFile, "Empty file"),
            MenuEntry::Separator,
        ];
        entries.extend(templates.into_iter().map(|template| {
            item(
                display_name(&template),
                "document-new",
                Message::NewFromTemplate(template),
            )
        }));
        MenuEntry::Submenu {
            label: "New file".into(),
            icon: "document-new",
            entries,
        }
    }

    fn action_entries(&self, selected: &[&Entry]) -> Vec<MenuEntry> {
        let mut entries: Vec<MenuEntry> = Vec::new();
        for action in &self.config.actions {
            if !action.applies(selected) {
                continue;
            }
            let entry = MenuEntry::Item {
                label: action.name.clone(),
                icon: "system-run",
                app_icon: (!action.icon.is_empty()).then(|| action.icon.clone()),
                shortcut: action.shortcut.clone(),
                checked: None,
                enabled: true,
                danger: false,
                message: Message::RunAction(Box::new(action.clone())),
            };
            if action.submenu.is_empty() {
                entries.push(entry);
                continue;
            }
            let existing = entries.iter_mut().find_map(|known| match known {
                MenuEntry::Submenu { label, entries, .. } if *label == action.submenu => {
                    Some(entries)
                }
                _ => None,
            });
            match existing {
                Some(inner) => inner.push(entry),
                None => entries.push(MenuEntry::Submenu {
                    label: action.submenu.clone(),
                    icon: "system-run",
                    entries: vec![entry],
                }),
            }
        }
        entries
    }

    pub fn sort_menu(&self) -> MenuEntry {
        let pane = self.pane();
        let id = pane.id;
        let set = |key, descending| Message::Pane(id, PaneMessage::SetSort { key, descending });
        let mut entries: Vec<MenuEntry> = sorts(pane.is_trash())
            .map(|(key, label)| {
                check(
                    *label,
                    pane.sort.key == *key,
                    set(*key, pane.sort.descending),
                )
            })
            .collect();
        entries.extend([
            MenuEntry::Separator,
            check(
                "Ascending",
                !pane.sort.descending,
                set(pane.sort.key, false),
            ),
            check("Descending", pane.sort.descending, set(pane.sort.key, true)),
            MenuEntry::Separator,
            check(
                "Folders first",
                pane.sort.folders_first,
                Message::Pane(id, PaneMessage::FoldersFirst(!pane.sort.folders_first)),
            ),
        ]);
        MenuEntry::Submenu {
            label: "Sort by".into(),
            icon: "view-sort-ascending",
            entries,
        }
    }

    pub fn group_menu(&self) -> MenuEntry {
        let pane = self.pane();
        MenuEntry::Submenu {
            label: "Group by".into(),
            icon: "",
            entries: GROUPS
                .iter()
                .map(|(key, label)| {
                    check(
                        *label,
                        pane.group == *key,
                        Message::Pane(pane.id, PaneMessage::GroupBy(*key)),
                    )
                })
                .collect(),
        }
    }

    pub fn view_menu(&self) -> MenuEntry {
        let pane = self.pane();
        let mode = |mode, label: &str| {
            check(
                label,
                pane.mode == mode && pane.map.is_none(),
                Message::Pane(pane.id, PaneMessage::SetMode(mode)),
            )
        };
        let toggle =
            |command: Command, on: bool| check(command.title(), on, Message::Command(command));
        let config = &self.config;
        MenuEntry::Submenu {
            label: "View".into(),
            icon: "view-grid",
            entries: vec![
                mode(ViewMode::Icons, "Icons"),
                mode(ViewMode::Compact, "Compact"),
                mode(ViewMode::Details, "Details"),
                self.map_entry(),
                self.duplicates_entry(),
                MenuEntry::Separator,
                self.entry_for(Command::SplitView),
                toggle(Command::CompareSides, self.tab().comparison.is_some())
                    .when(self.chooser.is_none() && self.tab().panes.len() > 1),
                MenuEntry::Separator,
                self.entry_for(Command::ZoomIn),
                self.entry_for(Command::ZoomOut),
                self.entry_for(Command::ZoomReset),
                MenuEntry::Separator,
                toggle(Command::ToggleHidden, config.view.show_hidden),
                toggle(Command::ToggleThumbnails, config.view.thumbnails),
                toggle(Command::ToggleSidebar, config.interface.sidebar),
                toggle(Command::ToggleTree, config.interface.tree),
                toggle(Command::TogglePreview, config.interface.preview),
                toggle(Command::ToggleStatusBar, config.interface.status_bar),
                MenuEntry::Separator,
                item("Use as default view", "", Message::SetViewDefault).when(pane.map.is_none()),
                item(
                    "Use this view for all folders",
                    "",
                    Message::Views(ViewsMessage::UseForAll),
                )
                .when(pane.map.is_none()),
                item(
                    "Forget the views of all folders",
                    "",
                    Message::Views(ViewsMessage::ForgetAll),
                )
                .when(!self.session.folders.is_empty()),
            ],
        }
    }

    pub fn main_menu(&self) -> Vec<MenuEntry> {
        let undo = self
            .journal
            .undo_label()
            .map(|label| format!("Undo {label}"));
        let redo = self
            .journal
            .redo_label()
            .map(|label| format!("Redo {label}"));
        let mut entries = vec![
            self.entry_for(Command::NewTab),
            self.entry_for(Command::NewWindow),
            self.entry_for(Command::ReopenTab)
                .when(!self.closed.is_empty()),
            MenuEntry::Separator,
        ];
        entries.extend(self.open_folder_menu());
        entries.extend([
            MenuEntry::Separator,
            self.entry_as(Command::Undo, undo.as_deref().unwrap_or("Undo"))
                .when(undo.is_some()),
            self.entry_as(Command::Redo, redo.as_deref().unwrap_or("Redo"))
                .when(redo.is_some()),
            MenuEntry::Separator,
            MenuEntry::Submenu {
                label: "Select".into(),
                icon: "edit-select-all",
                entries: vec![
                    self.entry_for(Command::SelectAll),
                    self.entry_for(Command::SelectNone),
                    self.entry_for(Command::InvertSelection),
                    self.entry_as(Command::SelectPattern, "By pattern…"),
                    self.entry_for(Command::SelectOlderCopies)
                        .when(self.pane().is_duplicates()),
                    self.entry_for(Command::SelectNewerCopies)
                        .when(self.pane().is_duplicates()),
                ],
            },
            self.sort_menu(),
            self.group_menu(),
            self.view_menu(),
            MenuEntry::Separator,
            self.entry_as(Command::ConnectServer, "Connect to server…"),
            MenuEntry::Separator,
            self.entry_as(Command::Shortcuts, "Keyboard shortcuts"),
            self.entry_as(Command::Preferences, "Preferences"),
            self.entry_for(Command::About),
        ]);
        entries
    }

    pub fn column_menu(&self) -> Vec<MenuEntry> {
        let pane = self.pane();
        let id = pane.id;
        let trash = pane.is_trash();
        let known = pane.columns(&self.config);
        let mut entries: Vec<MenuEntry> = columns(trash)
            .map(|(column, _)| {
                check(
                    column_title(*column, trash),
                    known.iter().any(|entry| entry.column == *column),
                    Message::Pane(id, PaneMessage::ToggleColumn(*column)),
                )
                .when(*column != Column::Name)
            })
            .collect();
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::Submenu {
            label: "Order".into(),
            icon: "",
            entries: known
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.column != Column::Name)
                .flat_map(|(at, entry)| {
                    let label = column_title(entry.column, trash);
                    let step = |by, side: &str| {
                        item(
                            format!("{label} {side}"),
                            "",
                            Message::Pane(
                                id,
                                PaneMessage::MoveColumn {
                                    column: entry.column,
                                    by,
                                },
                            ),
                        )
                    };
                    [
                        step(-1, "to the left").when(at > 0),
                        step(1, "to the right").when(at + 1 < known.len()),
                    ]
                })
                .collect(),
        });
        entries
    }

    pub fn tab_menu(&self, index: usize) -> Vec<MenuEntry> {
        let several = self.tabs.len() > 1;
        vec![
            item("New tab", "tab-new", Message::Tab(TabMessage::New)),
            item(
                "Duplicate tab",
                "edit-copy",
                Message::Tab(TabMessage::Duplicate(index)),
            ),
            self.entry_for(Command::ReopenTab)
                .when(!self.closed.is_empty()),
            MenuEntry::Separator,
            item(
                "Move left",
                "go-previous",
                Message::Tab(TabMessage::Move {
                    from: index,
                    to: index.saturating_sub(1),
                }),
            )
            .when(index > 0),
            item(
                "Move right",
                "go-next",
                Message::Tab(TabMessage::Move {
                    from: index,
                    to: index + 1,
                }),
            )
            .when(index + 1 < self.tabs.len()),
            item(
                "Move to new window",
                "window-new",
                Message::Window(WindowMessage::MoveTab(index)),
            )
            .when(several),
            MenuEntry::Separator,
            item(
                "Close other tabs",
                "",
                Message::Tab(TabMessage::CloseOthers(index)),
            )
            .when(several),
            item(
                "Close tab",
                "window-close",
                Message::Tab(TabMessage::Close(index)),
            ),
        ]
    }

    pub fn sidebar_menu(&self, target: &SidebarItem) -> Vec<MenuEntry> {
        let open = |open, label: &str, icon| {
            item(
                label,
                icon,
                Message::Sidebar(SidebarMessage::Open(open, target.clone())),
            )
        };
        let mut entries = vec![
            open(OpenIn::Here, "Open", "document-open"),
            open(OpenIn::NewTab, "Open in new tab", "tab-new"),
            open(OpenIn::NewWindow, "Open in new window", "window-new"),
        ];
        if let Some(path) = super::folders::place_of(target) {
            entries.extend(self.map_entry_of(&path));
            entries.extend(self.duplicates_entry_of(&path));
        }
        entries.push(MenuEntry::Separator);
        let sidebar = |label: &str, icon, message| item(label, icon, Message::Sidebar(message));
        entries.extend(self.sidebar_file_entries(target));
        entries.push(MenuEntry::Separator);
        match target {
            SidebarItem::Place(location) => {
                if *location == Location::Recent {
                    entries.push(self.entry_for(Command::ClearRecent));
                }
                if *location == Location::Trash {
                    entries.push(
                        self.entry_for(Command::EmptyTrash)
                            .when(!self.sidebar.trash_empty),
                    );
                }
            }
            SidebarItem::Bookmark(bookmark) => {
                let uri = bookmark.uri.clone();
                entries.extend([
                    sidebar(
                        "Rename…",
                        "document-edit",
                        SidebarMessage::RenameBookmark(uri.clone()),
                    ),
                    sidebar(
                        "Move up",
                        "go-up",
                        SidebarMessage::MoveBookmark {
                            uri: uri.clone(),
                            by: -1,
                        },
                    ),
                    sidebar(
                        "Move down",
                        "go-down",
                        SidebarMessage::MoveBookmark {
                            uri: uri.clone(),
                            by: 1,
                        },
                    ),
                    MenuEntry::Separator,
                    sidebar(
                        "Remove bookmark",
                        "edit-delete",
                        SidebarMessage::RemoveBookmark(uri),
                    )
                    .dangerous(),
                ]);
                if bookmark.path().is_none() {
                    entries.extend(self.forget_entry(&bookmark.uri));
                }
            }
            SidebarItem::Device(device) => {
                let mounted = device.mount.is_some();
                entries.push(
                    sidebar("Mount", "", SidebarMessage::Mount(device.clone())).when(!mounted),
                );
                entries.push(
                    sidebar(
                        "Unmount",
                        "media-eject",
                        SidebarMessage::Unmount(device.clone()),
                    )
                    .when(self.can_unmount(device)),
                );
                if device.ejectable {
                    entries.push(
                        sidebar(
                            "Eject",
                            "media-eject",
                            SidebarMessage::Eject(device.clone()),
                        )
                        .when(self.can_eject(device)),
                    );
                }
            }
            SidebarItem::Share(share) => {
                entries.push(
                    sidebar(
                        "Disconnect",
                        "media-eject",
                        SidebarMessage::Disconnect(share.clone()),
                    )
                    .when(share.mounted),
                );
                entries.extend(self.forget_entry(&share.source));
            }
            SidebarItem::Host(host) => {
                let saved = self
                    .config
                    .servers
                    .iter()
                    .any(|server| server.uri == host.uri);
                if saved {
                    entries.push(
                        sidebar(
                            "Remove server",
                            "edit-delete",
                            SidebarMessage::RemoveServer(host.uri.clone()),
                        )
                        .dangerous(),
                    );
                }
                entries.push(item(
                    "Copy address",
                    "edit-copy",
                    Message::CopyText(host.uri.clone()),
                ));
                entries.extend(self.forget_entry(&host.uri));
            }
            SidebarItem::Tag(tag) => entries.extend(self.sidebar_tag_menu(tag)),
            SidebarItem::Search(search) => return self.search_menu(search, open),
            SidebarItem::Folder(folder) => {
                let uri = places::Bookmark::for_path(folder).uri;
                let known = self.sidebar.bookmarks.iter().any(|known| known.uri == uri);
                entries.push(
                    sidebar(
                        "Add bookmark",
                        "bookmark-new",
                        SidebarMessage::AddBookmark(folder.clone()),
                    )
                    .when(!known),
                );
            }
        }
        if let SidebarItem::Place(_)
        | SidebarItem::Device(_)
        | SidebarItem::Share(_)
        | SidebarItem::Host(_) = target
        {
            if !matches!(entries.last(), Some(MenuEntry::Separator)) {
                entries.push(MenuEntry::Separator);
            }
            entries.extend([self.hide_entry(target), self.show_hidden_entry()]);
        }
        entries
    }

    pub fn drop_menu(&self, paths: &[PathBuf], folder: &Path, copy_only: bool) -> Vec<MenuEntry> {
        let perform = |label: &str, icon, action| {
            item(
                label,
                icon,
                Message::Drag(DragMessage::Perform {
                    action,
                    paths: paths.to_vec(),
                    folder: folder.to_path_buf(),
                }),
            )
        };
        let mut entries = Vec::new();
        if !copy_only {
            entries.push(perform("Move here", "go-jump", DropAction::Move));
        }
        entries.extend([
            perform("Copy here", "edit-copy", DropAction::Copy),
            perform("Link here", "insert-link", DropAction::Link),
            MenuEntry::Separator,
            item("Cancel", "", Message::Nothing),
        ]);
        entries
    }
}

pub fn title_case(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

pub fn section_title(section: Section) -> &'static str {
    match section {
        Section::Places => "Places",
        Section::Bookmarks => "Bookmarks",
        Section::Devices => "Devices",
        Section::Network => "Network",
        Section::Tags => "Tags",
    }
}
