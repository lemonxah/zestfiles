use super::App;
use super::menu::MenuEntry;
use super::menus::item;
use super::message::{Message, OpenIn, PaneMessage};
use super::pane_message;
use std::path::Path;
use zestfiles_core::config::{ToolbarItem, ViewMode};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;

#[derive(Clone, Debug)]
pub struct Tool {
    pub command: Command,
    pub symbol: &'static str,
    pub label: &'static str,
    pub title: String,
    pub on: bool,
    pub message: Option<Message>,
    pub behind: Option<Location>,
}

pub const MODES: [(ViewMode, Command); 3] = [
    (ViewMode::Icons, Command::IconView),
    (ViewMode::Compact, Command::CompactView),
    (ViewMode::Details, Command::DetailsView),
];

pub fn commands(item: ToolbarItem) -> &'static [Command] {
    match item {
        ToolbarItem::Back => &[Command::Back],
        ToolbarItem::Forward => &[Command::Forward],
        ToolbarItem::Up => &[Command::Up],
        ToolbarItem::Home => &[Command::Home],
        ToolbarItem::Reload => &[Command::Reload],
        ToolbarItem::Search => &[Command::Search],
        ToolbarItem::NewFolder => &[Command::NewFolder],
        ToolbarItem::ViewMode => &[
            Command::IconView,
            Command::CompactView,
            Command::DetailsView,
        ],
        ToolbarItem::DiskUsage => &[Command::DiskUsage],
        ToolbarItem::SplitView => &[Command::SplitView],
        ToolbarItem::Preview => &[Command::TogglePreview],
        ToolbarItem::Hidden => &[Command::ToggleHidden],
        ToolbarItem::Undo => &[Command::Undo],
        ToolbarItem::Terminal => &[Command::OpenTerminal],
        ToolbarItem::Location | ToolbarItem::Menu => &[],
    }
}

fn appearance(command: Command) -> (&'static str, &'static str) {
    match command {
        Command::Back => ("go-previous", "Back"),
        Command::Forward => ("go-next", "Forward"),
        Command::Up => ("go-up", "Up"),
        Command::Home => ("go-home", "Home"),
        Command::Reload => ("view-refresh", "Reload"),
        Command::Search => ("edit-find", "Search"),
        Command::NewFolder => ("folder-new", "New folder"),
        Command::IconView => ("view-grid", "Icons"),
        Command::CompactView => ("view-compact", "Compact"),
        Command::DetailsView => ("view-list", "Details"),
        Command::DiskUsage => ("chart-pie", "Disk usage"),
        Command::SplitView => ("view-split-left-right", "Split"),
        Command::TogglePreview => ("view-preview", "Preview"),
        Command::ToggleHidden => ("eye", "Hidden"),
        Command::Undo => ("edit-undo", "Undo"),
        Command::OpenTerminal => ("utilities-terminal", "Terminal"),
        other => ("", other.title()),
    }
}

impl App {
    pub fn shows_tabs(&self) -> bool {
        self.chooser.is_none() && (self.tabs.len() > 1 || self.config.interface.always_show_tabs)
    }

    pub fn top_height(&self) -> f32 {
        let toolbar = if self.toolbar_items().is_empty() {
            0.0
        } else {
            super::TOOLBAR_HEIGHT
        };
        let tabs = if self.shows_tabs() {
            super::tabs_height(self.style.size)
        } else {
            0.0
        };
        toolbar + tabs
    }

    pub fn tool(&self, command: Command) -> Tool {
        let pane = self.pane();
        let interface = &self.config.interface;
        let (symbol, label) = appearance(command);
        let enabled = match command {
            Command::Back => !pane.history.past().is_empty(),
            Command::Forward => !pane.history.future().is_empty(),
            Command::Up => pane.location().parent().is_some(),
            Command::NewFolder => pane.accepts_files(),
            Command::Undo => self.journal.undo_label().is_some(),
            Command::DiskUsage => self.offers_map(),
            _ => true,
        };
        let on = match command {
            Command::Search => pane.search.is_some(),
            Command::DiskUsage => pane.map.is_some(),
            Command::SplitView => self.tab().panes.len() > 1,
            Command::TogglePreview => interface.preview,
            Command::ToggleHidden => self.config.view.show_hidden,
            _ => MODES
                .iter()
                .any(|(mode, shown)| *shown == command && *mode == pane.mode && pane.map.is_none()),
        };
        let name = match (command, self.journal.undo_label()) {
            (Command::Undo, Some(label)) => format!("Undo {label}"),
            _ => command.title().into(),
        };
        let shortcut = self.shortcut_text(command);
        let message = match command {
            Command::Search if on => pane_message(pane.id, PaneMessage::SearchClosed),
            _ => Message::Command(command),
        };
        Tool {
            command,
            symbol,
            label,
            title: if shortcut.is_empty() {
                name
            } else {
                format!("{name} ({shortcut})")
            },
            on,
            message: enabled.then_some(message),
            behind: self.leads_to(command),
        }
    }

    fn leads_to(&self, command: Command) -> Option<Location> {
        let pane = self.pane();
        match command {
            Command::Back => pane.history.past().last().cloned(),
            Command::Forward => pane.history.future().last().cloned(),
            Command::Up => self.above(pane.location()),
            Command::Home => Some(Location::Path(self.env.home.clone())),
            _ => None,
        }
    }

    pub fn tools_menu(&self, items: &[ToolbarItem]) -> Vec<MenuEntry> {
        items
            .iter()
            .flat_map(|item| commands(*item))
            .map(|command| {
                let tool = self.tool(*command);
                let toggles = matches!(
                    command,
                    Command::SplitView
                        | Command::DiskUsage
                        | Command::TogglePreview
                        | Command::ToggleHidden
                        | Command::IconView
                        | Command::CompactView
                        | Command::DetailsView
                );
                let mut entry = self.entry_for(*command);
                if let MenuEntry::Item {
                    enabled, checked, ..
                } = &mut entry
                {
                    *enabled = tool.message.is_some();
                    *checked = toggles.then_some(tool.on);
                }
                entry
            })
            .collect()
    }

    pub fn folder_menu(&self, folder: &Path) -> Vec<MenuEntry> {
        let open = |open, label: &str, icon| {
            item(
                label,
                icon,
                Message::Go(open, Location::Path(folder.to_path_buf())),
            )
        };
        let mut entries = vec![
            open(OpenIn::Here, "Open", "document-open"),
            open(OpenIn::NewTab, "Open in new tab", "tab-new"),
            open(OpenIn::NewWindow, "Open in new window", "window-new"),
            open(
                OpenIn::OtherPane,
                "Open in other pane",
                "view-split-left-right",
            ),
            MenuEntry::Separator,
            item(
                "Copy path",
                "edit-copy",
                Message::CopyText(folder.to_string_lossy().into_owned()),
            ),
            item(
                "Edit location",
                "document-edit",
                Message::Command(Command::EditLocation),
            ),
        ];
        entries.extend(self.folder_file_entries(folder));
        entries
    }
}
