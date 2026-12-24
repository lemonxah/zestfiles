use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

macro_rules! commands {
    ($($variant:ident $name:literal $title:literal [$($key:literal),*]),* $(,)?) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum Command {
            $($variant),*
        }

        impl Command {
            pub const ALL: &[Command] = &[$(Command::$variant),*];

            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$variant => $name),*
                }
            }

            pub fn title(self) -> &'static str {
                match self {
                    $(Self::$variant => $title),*
                }
            }

            pub fn default_keys(self) -> &'static [&'static str] {
                match self {
                    $(Self::$variant => &[$($key),*]),*
                }
            }
        }
    };
}

commands! {
    Open "open" "Open" ["Enter"],
    OpenInNewTab "open-in-new-tab" "Open in new tab" ["Ctrl+Enter"],
    OpenInNewWindow "open-in-new-window" "Open in new window" ["Shift+Enter"],
    OpenInOtherPane "open-in-other-pane" "Open in other pane" [],
    OpenWith "open-with" "Open with" [],
    OpenTerminal "open-terminal" "Open terminal here" ["F4"],
    Back "back" "Back" ["Alt+Left", "Backspace"],
    Forward "forward" "Forward" ["Alt+Right"],
    Up "up" "Parent folder" ["Alt+Up"],
    Home "home" "Home" ["Alt+Home"],
    Reload "reload" "Reload" ["F5", "Ctrl+R"],
    EditLocation "edit-location" "Edit location" ["Ctrl+L", "Alt+D"],
    Search "search" "Search" ["Ctrl+F"],
    Filter "filter" "Filter" ["Ctrl+I", "/"],
    NewTab "new-tab" "New tab" ["Ctrl+T"],
    CloseTab "close-tab" "Close tab" ["Ctrl+W"],
    ReopenTab "reopen-tab" "Reopen closed tab" ["Ctrl+Shift+T"],
    NextTab "next-tab" "Next tab" ["Ctrl+Tab", "Ctrl+PageDown"],
    PreviousTab "previous-tab" "Previous tab" ["Ctrl+Shift+Tab", "Ctrl+PageUp"],
    NewWindow "new-window" "New window" ["Ctrl+N"],
    CloseWindow "close-window" "Close window" ["Ctrl+Q"],
    SplitView "split-view" "Split view" ["F3"],
    OtherPane "other-pane" "Switch pane" ["F6"],
    Cut "cut" "Cut" ["Ctrl+X"],
    Copy "copy" "Copy" ["Ctrl+C"],
    Paste "paste" "Paste" ["Ctrl+V"],
    PasteLink "paste-link" "Paste as link" ["Ctrl+Shift+V"],
    CopyPath "copy-path" "Copy path" ["Ctrl+Shift+C"],
    CopyName "copy-name" "Copy name" [],
    CopyToOtherPane "copy-to-other-pane" "Copy to other pane" ["Shift+F5"],
    MoveToOtherPane "move-to-other-pane" "Move to other pane" ["Shift+F6"],
    CopyTo "copy-to" "Copy to" [],
    MoveTo "move-to" "Move to" [],
    Duplicate "duplicate" "Duplicate" ["Ctrl+D"],
    CreateLink "create-link" "Create link" [],
    Rename "rename" "Rename" ["F2"],
    NewFolder "new-folder" "New folder" ["Ctrl+Shift+N", "F10"],
    NewFolderWithSelection "new-folder-with-selection" "New folder with selection" [],
    NewFile "new-file" "New file" ["Ctrl+Alt+N"],
    Trash "trash" "Move to trash" ["Delete"],
    Delete "delete" "Delete permanently" ["Shift+Delete"],
    Restore "restore" "Restore from trash" [],
    EmptyTrash "empty-trash" "Empty trash" [],
    Undo "undo" "Undo" ["Ctrl+Z"],
    Redo "redo" "Redo" ["Ctrl+Shift+Z", "Ctrl+Y"],
    SelectAll "select-all" "Select all" ["Ctrl+A"],
    SelectNone "select-none" "Select none" ["Ctrl+Shift+A"],
    InvertSelection "invert-selection" "Invert selection" ["Ctrl+Shift+I"],
    SelectPattern "select-pattern" "Select by pattern" ["Ctrl+S"],
    ExtractHere "extract-here" "Extract here" ["Ctrl+E"],
    ExtractToFolder "extract-to-folder" "Extract to own folder" [],
    ExtractTo "extract-to" "Extract to" [],
    Compress "compress" "Compress" ["Ctrl+Shift+E"],
    Properties "properties" "Properties" ["Alt+Enter"],
    IconView "icon-view" "Icon view" ["Ctrl+1"],
    CompactView "compact-view" "Compact view" ["Ctrl+2"],
    DetailsView "details-view" "Details view" ["Ctrl+3"],
    ZoomIn "zoom-in" "Zoom in" ["Ctrl+=", "Ctrl++"],
    ZoomOut "zoom-out" "Zoom out" ["Ctrl+-"],
    ZoomReset "zoom-reset" "Reset zoom" ["Ctrl+0"],
    ToggleHidden "toggle-hidden" "Show hidden files" ["Ctrl+H", "Alt+."],
    ToggleSidebar "toggle-sidebar" "Show sidebar" ["F9"],
    ToggleTree "toggle-tree" "Show folder tree" ["F7"],
    TogglePreview "toggle-preview" "Show preview" ["F11"],
    ToggleStatusBar "toggle-status-bar" "Show status bar" [],
    ToggleThumbnails "toggle-thumbnails" "Show thumbnails" [],
    AddBookmark "add-bookmark" "Add bookmark" ["Ctrl+B"],
    ConnectServer "connect-server" "Connect to server" ["Ctrl+K"],
    Preferences "preferences" "Preferences" ["Ctrl+,"],
    Shortcuts "shortcuts" "Keyboard shortcuts" ["F1"],
    Menu "menu" "Context menu" ["Menu", "Shift+F10"],
    Cancel "cancel" "Cancel" ["Escape"],
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
    pub key: String,
}

impl Shortcut {
    pub fn parse(text: &str) -> Option<Self> {
        let _ = text;
        todo!()
    }
}

impl std::fmt::Display for Shortcut {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let _ = formatter;
        todo!()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keymap {
    bindings: BTreeMap<Shortcut, Command>,
}

impl Keymap {
    pub fn with_overrides(overrides: &BTreeMap<String, Vec<String>>) -> (Self, Vec<String>) {
        let _ = overrides;
        todo!()
    }

    pub fn command(&self, shortcut: &Shortcut) -> Option<Command> {
        self.bindings.get(shortcut).copied()
    }

    pub fn shortcuts(&self, command: Command) -> Vec<&Shortcut> {
        self.bindings
            .iter()
            .filter(|(_, bound)| **bound == command)
            .map(|(shortcut, _)| shortcut)
            .collect()
    }
}
