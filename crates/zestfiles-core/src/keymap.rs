use crate::actions::Action;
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

            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|command| command.name() == name)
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
    SaveSearch "save-search" "Save this search" [],
    Filter "filter" "Filter" ["Ctrl+I", "/"],
    NewTab "new-tab" "New tab" ["Ctrl+T"],
    CloseTab "close-tab" "Close tab" ["Ctrl+W"],
    ReopenTab "reopen-tab" "Reopen closed tab" ["Ctrl+Shift+T"],
    NextTab "next-tab" "Next tab" ["Ctrl+Tab", "Ctrl+PageDown"],
    PreviousTab "previous-tab" "Previous tab" ["Ctrl+Shift+Tab", "Ctrl+PageUp"],
    TabOne "tab-one" "Go to tab 1" ["Alt+1"],
    TabTwo "tab-two" "Go to tab 2" ["Alt+2"],
    TabThree "tab-three" "Go to tab 3" ["Alt+3"],
    TabFour "tab-four" "Go to tab 4" ["Alt+4"],
    TabFive "tab-five" "Go to tab 5" ["Alt+5"],
    TabSix "tab-six" "Go to tab 6" ["Alt+6"],
    TabSeven "tab-seven" "Go to tab 7" ["Alt+7"],
    TabEight "tab-eight" "Go to tab 8" ["Alt+8"],
    TabNine "tab-nine" "Go to tab 9" ["Alt+9"],
    MoveTabLeft "move-tab-left" "Move tab left" ["Ctrl+Shift+PageUp"],
    MoveTabRight "move-tab-right" "Move tab right" ["Ctrl+Shift+PageDown"],
    MoveTabToWindow "move-tab-to-window" "Move tab to new window" [],
    NewWindow "new-window" "New window" ["Ctrl+N"],
    CloseWindow "close-window" "Close window" ["Ctrl+Q"],
    CompareSides "compare-sides" "Compare both sides" [],
    CopyMissingLeft "copy-missing-left" "Copy missing files to the left" [],
    CopyMissingRight "copy-missing-right" "Copy missing files to the right" [],
    SplitView "split-view" "Split view" ["F3"],
    OtherPane "other-pane" "Switch pane" ["F6"],
    MoveSplitLeft "move-split-left" "Move the split left" ["Ctrl+Alt+Left"],
    MoveSplitRight "move-split-right" "Move the split right" ["Ctrl+Alt+Right"],
    NarrowSidebar "narrow-sidebar" "Make the sidebar narrower" ["Alt+Shift+Left"],
    WidenSidebar "widen-sidebar" "Make the sidebar wider" ["Alt+Shift+Right"],
    WidenPreview "widen-preview" "Make the preview wider" ["Ctrl+Alt+Shift+Left"],
    NarrowPreview "narrow-preview" "Make the preview narrower" ["Ctrl+Alt+Shift+Right"],
    NextArea "next-area" "Next area of the window" ["F8"],
    PreviousArea "previous-area" "Previous area of the window" ["Shift+F8"],
    Cut "cut" "Cut" ["Ctrl+X"],
    Copy "copy" "Copy" ["Ctrl+C"],
    Paste "paste" "Paste" ["Ctrl+V"],
    PasteLink "paste-link" "Paste as link" ["Ctrl+Shift+V"],
    PasteInto "paste-into" "Paste into folder" [],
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
    RemoveRecent "remove-recent" "Remove from recent" [],
    ClearRecent "clear-recent" "Clear recent files" [],
    Undo "undo" "Undo" ["Ctrl+Z"],
    Redo "redo" "Redo" ["Ctrl+Shift+Z", "Ctrl+Y"],
    SelectAll "select-all" "Select all" ["Ctrl+A"],
    SelectNone "select-none" "Select none" ["Ctrl+Shift+A"],
    InvertSelection "invert-selection" "Invert selection" ["Ctrl+Shift+I"],
    SelectPattern "select-pattern" "Select by pattern" ["Ctrl+S"],
    SelectOlderCopies "select-older-copies" "Select older copies" [],
    SelectNewerCopies "select-newer-copies" "Select newer copies" [],
    ExtractHere "extract-here" "Extract here" ["Ctrl+E"],
    ExtractToFolder "extract-to-folder" "Extract to own folder" [],
    ExtractTo "extract-to" "Extract to" [],
    ExtractAndTrash "extract-and-trash" "Extract here and trash the archive" [],
    Compress "compress" "Compress" ["Ctrl+Shift+E"],
    Properties "properties" "Properties" ["Alt+Enter"],
    IconView "icon-view" "Icon view" ["Ctrl+1"],
    CompactView "compact-view" "Compact view" ["Ctrl+2"],
    DetailsView "details-view" "Details view" ["Ctrl+3"],
    DiskUsage "disk-usage" "Disk usage" ["Ctrl+4"],
    LargestFiles "largest-files" "Largest files" [],
    OlderVersions "older-versions" "Older versions" [],
    FindDuplicates "find-duplicates" "Find duplicate files" [],
    ZoomIn "zoom-in" "Zoom in" ["Ctrl+=", "Ctrl++"],
    ZoomOut "zoom-out" "Zoom out" ["Ctrl+-"],
    ZoomReset "zoom-reset" "Reset zoom" ["Ctrl+0"],
    Administrator "administrator" "Act as administrator" [],
    ToggleHidden "toggle-hidden" "Show hidden files" ["Ctrl+H", "Alt+."],
    ToggleSidebar "toggle-sidebar" "Show sidebar" ["F9"],
    ToggleTree "toggle-tree" "Show folder tree" ["F7"],
    TogglePreview "toggle-preview" "Show preview" ["F11"],
    QuickLook "quick-look" "Large preview" ["Shift+Space"],
    ToggleStatusBar "toggle-status-bar" "Show status bar" [],
    ToggleThumbnails "toggle-thumbnails" "Show thumbnails" [],
    SetWallpaper "set-wallpaper" "Set as wallpaper" [],
    ChangeIcon "change-icon" "Change icon" [],
    AddBookmark "add-bookmark" "Add bookmark" ["Ctrl+B"],
    Mount "mount" "Mount or unmount drive" ["Ctrl+M"],
    ConnectServer "connect-server" "Connect to server" ["Ctrl+K"],
    Preferences "preferences" "Preferences" ["Ctrl+,"],
    Shortcuts "shortcuts" "Keyboard shortcuts" ["F1"],
    About "about" "About Zestfiles" [],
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

fn named_key(name: &str) -> Option<String> {
    let name = name.to_lowercase();
    Some(
        match name.as_str() {
            "enter" | "return" => "Enter",
            "escape" | "esc" => "Escape",
            "delete" | "del" => "Delete",
            "insert" | "ins" => "Insert",
            "pageup" | "pgup" => "PageUp",
            "pagedown" | "pgdown" | "pgdn" => "PageDown",
            "home" => "Home",
            "end" => "End",
            "tab" => "Tab",
            "space" => "Space",
            "backspace" => "Backspace",
            "left" | "arrowleft" => "Left",
            "right" | "arrowright" => "Right",
            "up" | "arrowup" => "Up",
            "down" | "arrowdown" => "Down",
            "menu" | "contextmenu" => "Menu",
            "plus" => "+",
            "minus" => "-",
            _ => {
                let number = name.strip_prefix('f')?;
                return (1..=24)
                    .find(|key: &u8| key.to_string() == number)
                    .map(|key| format!("F{key}"));
            }
        }
        .to_string(),
    )
}

pub fn normalise_key(name: &str) -> Option<String> {
    if name == " " {
        return Some("Space".into());
    }
    let mut letters = name.chars();
    match (letters.next(), letters.next()) {
        (Some(key), None) if key.is_control() || key.is_whitespace() => None,
        (Some(key), None) => {
            let mut upper = key.to_uppercase();
            Some(match (upper.next(), upper.next()) {
                (Some(upper), None) => upper.to_string(),
                _ => key.to_string(),
            })
        }
        _ => named_key(name),
    }
}

impl Shortcut {
    pub fn new(ctrl: bool, alt: bool, shift: bool, logo: bool, key: &str) -> Option<Self> {
        Some(Self {
            ctrl,
            alt,
            shift,
            logo,
            key: normalise_key(key)?,
        })
    }

    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let (modifiers, key) = match text.strip_suffix('+') {
            Some("") => (None, "+"),
            Some(rest) => (Some(rest.trim_end().strip_suffix('+')?), "+"),
            None => match text.rsplit_once('+') {
                Some((modifiers, key)) => (Some(modifiers), key.trim()),
                None => (None, text),
            },
        };
        let mut shortcut = Self::new(false, false, false, false, key)?;
        for modifier in modifiers.into_iter().flat_map(|text| text.split('+')) {
            match modifier.trim().to_lowercase().as_str() {
                "ctrl" | "control" => shortcut.ctrl = true,
                "alt" => shortcut.alt = true,
                "shift" => shortcut.shift = true,
                "super" | "meta" | "logo" | "win" | "mod4" => shortcut.logo = true,
                _ => return None,
            }
        }
        Some(shortcut)
    }

    fn without_layout_shift(&self) -> Option<Self> {
        let mut letters = self.key.chars();
        let symbol = letters.next().is_some_and(|key| !key.is_alphabetic());
        (self.shift && symbol && letters.next().is_none()).then(|| Self {
            shift: false,
            ..self.clone()
        })
    }
}

impl std::fmt::Display for Shortcut {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (held, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
            (self.logo, "Super+"),
        ] {
            if held {
                formatter.write_str(name)?;
            }
        }
        formatter.write_str(&self.key)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keymap {
    bindings: BTreeMap<Shortcut, Command>,
}

impl Keymap {
    pub fn with_overrides(overrides: &BTreeMap<String, Vec<String>>) -> (Self, Vec<String>) {
        let mut bindings: BTreeMap<Shortcut, Command> = Command::ALL
            .iter()
            .flat_map(|command| {
                command
                    .default_keys()
                    .iter()
                    .map(move |key| (key, *command))
            })
            .filter_map(|(key, command)| Some((Shortcut::parse(key)?, command)))
            .collect();
        let mut warnings = Vec::new();
        let mut changes = Vec::new();
        for (name, keys) in overrides {
            match Command::from_name(name) {
                Some(command) => changes.push((command, keys)),
                None => warnings.push(format!("keys.{name}: unknown command")),
            }
        }
        bindings.retain(|_, bound| changes.iter().all(|(command, _)| command != bound));
        for (command, keys) in changes {
            let name = command.name();
            for key in keys {
                let Some(shortcut) = Shortcut::parse(key) else {
                    warnings.push(format!("keys.{name}: \"{key}\" is not a shortcut"));
                    continue;
                };
                let text = shortcut.to_string();
                if let Some(other) = bindings.insert(shortcut, command)
                    && other != command
                {
                    warnings.push(format!(
                        "keys.{name}: {text} was taken from {}",
                        other.name()
                    ));
                }
            }
        }
        (Self { bindings }, warnings)
    }

    pub fn command(&self, shortcut: &Shortcut) -> Option<Command> {
        let key = normalise_key(&shortcut.key)?;
        let shortcut = Shortcut {
            key,
            ..shortcut.clone()
        };
        self.bindings
            .get(&shortcut)
            .or_else(|| self.bindings.get(&shortcut.without_layout_shift()?))
            .copied()
    }

    pub fn unusable(&self, actions: &[Action]) -> Vec<String> {
        let mut taken: BTreeMap<Shortcut, &str> = BTreeMap::new();
        let mut warnings = Vec::new();
        for action in actions {
            let (name, text) = (action.name.as_str(), action.shortcut.trim());
            if text.is_empty() {
                continue;
            }
            let Some(shortcut) = Shortcut::parse(text) else {
                warnings.push(format!("actions.{name}: \"{text}\" is not a shortcut"));
                continue;
            };
            let owner = match self.command(&shortcut) {
                Some(command) => Some(command.name()),
                None => taken.get(&shortcut).copied(),
            };
            match owner {
                Some(owner) => {
                    warnings.push(format!("actions.{name}: {shortcut} is used by {owner}"));
                }
                None => {
                    taken.insert(shortcut, name);
                }
            }
        }
        warnings
    }

    pub fn shortcuts(&self, command: Command) -> Vec<&Shortcut> {
        self.bindings
            .iter()
            .filter(|(_, bound)| **bound == command)
            .map(|(shortcut, _)| shortcut)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn parsed(text: &str) -> Shortcut {
        Shortcut::parse(text).unwrap_or_else(|| panic!("{text} does not parse"))
    }

    fn overrides(entries: &[(&str, &[&str])]) -> BTreeMap<String, Vec<String>> {
        entries
            .iter()
            .map(|(name, keys)| {
                (
                    name.to_string(),
                    keys.iter().map(|key| key.to_string()).collect(),
                )
            })
            .collect()
    }

    fn bound(keymap: &Keymap, text: &str) -> Option<Command> {
        keymap.command(&parsed(text))
    }

    #[test]
    fn shortcuts_of_actions_that_cannot_work_are_told() {
        let actions = [
            ("one", "Ctrl+T"),
            ("two", "Ctrl+Alt+J"),
            ("three", "alt+ctrl+j"),
            ("four", "Strg+R"),
            ("five", " "),
            ("six", "F12"),
        ]
        .map(|(name, shortcut)| Action {
            name: name.into(),
            shortcut: shortcut.into(),
            ..Action::default()
        });
        let (keymap, _) = Keymap::with_overrides(&BTreeMap::new());
        assert_eq!(
            keymap.unusable(&actions),
            [
                "actions.one: Ctrl+T is used by new-tab",
                "actions.three: Ctrl+Alt+J is used by two",
                "actions.four: \"Strg+R\" is not a shortcut",
            ]
        );
    }

    #[test]
    fn modifiers_and_letters_are_read_in_any_case() {
        let expected = Shortcut {
            ctrl: true,
            alt: false,
            shift: true,
            logo: false,
            key: "N".into(),
        };
        for text in [
            "Ctrl+Shift+N",
            "ctrl+shift+n",
            "SHIFT+CONTROL+n",
            " Ctrl + Shift + N ",
        ] {
            assert_eq!(parsed(text), expected, "{text}");
        }
    }

    #[test]
    fn modifier_aliases_are_known() {
        for text in ["Super+E", "Meta+E", "Logo+E", "Win+E", "Mod4+E", "mod4+e"] {
            assert_eq!(parsed(text).to_string(), "Super+E", "{text}");
        }
        assert_eq!(parsed("Control+E").to_string(), "Ctrl+E");
        assert_eq!(parsed("alt+e").to_string(), "Alt+E");
    }

    #[test]
    fn symbols_can_be_keys() {
        for (text, key) in [
            ("Ctrl++", "+"),
            ("Ctrl + +", "+"),
            ("Ctrl+Plus", "+"),
            ("Ctrl+=", "="),
            ("Ctrl+-", "-"),
            ("Ctrl+Minus", "-"),
            ("Ctrl+,", ","),
            ("Ctrl+.", "."),
            ("Ctrl+/", "/"),
            ("Ctrl+0", "0"),
        ] {
            let shortcut = parsed(text);
            assert_eq!(
                (shortcut.ctrl, shortcut.key.as_str()),
                (true, key),
                "{text}"
            );
        }
        assert_eq!(
            parsed("+"),
            Shortcut {
                key: "+".into(),
                ..Default::default()
            }
        );
        assert_eq!(
            parsed("/"),
            Shortcut {
                key: "/".into(),
                ..Default::default()
            }
        );
    }

    #[test]
    fn named_keys_are_normalised() {
        for (names, expected) in [
            (&["Enter", "Return", "enter", "RETURN"][..], "Enter"),
            (&["Escape", "Esc"], "Escape"),
            (&["Delete", "Del"], "Delete"),
            (&["PageUp", "PgUp", "pageup"], "PageUp"),
            (&["PageDown", "PgDown", "PgDn"], "PageDown"),
            (&["Home"], "Home"),
            (&["End"], "End"),
            (&["Insert", "Ins"], "Insert"),
            (&["Tab"], "Tab"),
            (&["Space", " space "], "Space"),
            (&["Backspace", "BackSpace"], "Backspace"),
            (&["Left", "ArrowLeft"], "Left"),
            (&["Right", "ArrowRight"], "Right"),
            (&["Up", "ArrowUp"], "Up"),
            (&["Down", "ArrowDown", "arrowdown"], "Down"),
            (&["Menu", "ContextMenu"], "Menu"),
            (&["F1", "f1"], "F1"),
            (&["F24", "f24"], "F24"),
        ] {
            for name in names {
                assert_eq!(parsed(name).key, expected, "{name}");
            }
        }
        for number in 1..=24 {
            assert_eq!(parsed(&format!("f{number}")).key, format!("F{number}"));
        }
        assert_eq!(normalise_key(" ").as_deref(), Some("Space"));
    }

    #[test]
    fn letters_outside_ascii_keep_one_character() {
        assert_eq!(parsed("Ctrl+é").key, "É");
        assert_eq!(parsed("Ctrl+ß").key, "ß");
        assert_eq!(parsed("Ctrl+ж").key, "Ж");
    }

    #[test]
    fn nonsense_is_refused() {
        for text in [
            "",
            " ",
            "Ctrl",
            "Ctrl+",
            "Ctrl+Shift",
            "Ctrl+Shift+",
            "+A",
            "++",
            "Foo+A",
            "Ctrl++A",
            "Ctrl+AB",
            "F0",
            "F25",
            "F01",
            "F",
            "f+",
            "Ctrl A",
            "\n",
            "Ctrl+\u{7}",
            "A+Ctrl",
        ] {
            let result = Shortcut::parse(text);
            if text == "F" {
                assert_eq!(result.unwrap().key, "F");
            } else {
                assert_eq!(result, None, "{text:?}");
            }
        }
    }

    #[test]
    fn printing_uses_one_order_and_parses_back() {
        assert_eq!(
            parsed("super+shift+alt+ctrl+pgup").to_string(),
            "Ctrl+Alt+Shift+Super+PageUp"
        );
        let keys = [
            "A",
            "É",
            "ß",
            "1",
            "+",
            "-",
            "=",
            "/",
            ",",
            "Enter",
            "Escape",
            "Delete",
            "PageUp",
            "PageDown",
            "Home",
            "End",
            "Insert",
            "Tab",
            "Space",
            "Backspace",
            "Left",
            "Right",
            "Up",
            "Down",
            "Menu",
            "F1",
            "F12",
            "F24",
        ];
        for bits in 0..16_u8 {
            for key in keys {
                let held = |bit: u8| bits & bit != 0;
                let shortcut = Shortcut::new(held(1), held(2), held(4), held(8), key).unwrap();
                assert_eq!(shortcut.key, key);
                assert_eq!(parsed(&shortcut.to_string()), shortcut);
            }
        }
    }

    #[test]
    fn default_shortcuts_parse_and_belong_to_one_command() {
        let mut seen = BTreeMap::new();
        for command in Command::ALL {
            for key in command.default_keys() {
                let shortcut = parsed(key);
                assert_eq!(shortcut.to_string(), *key, "{}", command.name());
                assert_eq!(seen.insert(shortcut, command), None, "{key}");
            }
        }
        let (keymap, warnings) = Keymap::with_overrides(&BTreeMap::new());
        assert!(warnings.is_empty());
        assert_eq!(keymap.bindings.len(), seen.len());
        for (shortcut, command) in seen {
            assert_eq!(keymap.command(&shortcut), Some(*command));
            assert!(keymap.shortcuts(*command).contains(&&shortcut));
        }
    }

    #[test]
    fn command_names_are_unique_and_match_serde() {
        let mut names = BTreeSet::new();
        for command in Command::ALL {
            let name = command.name();
            assert!(names.insert(name), "{name}");
            assert!(!command.title().is_empty());
            assert!(
                name.split('-').all(|part| !part.is_empty()
                    && part.chars().all(|letter| letter.is_ascii_lowercase())),
                "{name}"
            );
            let value = toml::Value::try_from(command).unwrap();
            assert_eq!(value.as_str(), Some(name));
            assert_eq!(value.try_into::<Command>().unwrap(), *command);
            assert_eq!(Command::from_name(name), Some(*command));
        }
        assert_eq!(Command::from_name("Open"), None);
        assert_eq!(Command::from_name(""), None);
    }

    #[test]
    fn all_lists_every_command_once() {
        for (index, command) in Command::ALL.iter().enumerate() {
            assert_eq!(*command as usize, index);
        }
        assert_eq!(Command::Open as usize, 0);
        assert_eq!(Command::Cancel as usize + 1, Command::ALL.len());
    }

    #[test]
    fn overrides_replace_the_default_keys() {
        let (keymap, warnings) = Keymap::with_overrides(&overrides(&[
            ("back", &["Ctrl+J", "ctrl+j", "Alt+J"]),
            ("reload", &[]),
        ]));
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(bound(&keymap, "Ctrl+J"), Some(Command::Back));
        assert_eq!(bound(&keymap, "Alt+J"), Some(Command::Back));
        assert_eq!(bound(&keymap, "Alt+Left"), None);
        assert_eq!(bound(&keymap, "Backspace"), None);
        assert_eq!(bound(&keymap, "F5"), None);
        assert_eq!(bound(&keymap, "Ctrl+R"), None);
        assert!(keymap.shortcuts(Command::Reload).is_empty());
        assert_eq!(keymap.shortcuts(Command::Back).len(), 2);
        assert_eq!(bound(&keymap, "Ctrl+C"), Some(Command::Copy));
    }

    #[test]
    fn taking_a_key_warns_and_leaves_the_other_keys() {
        let (keymap, warnings) =
            Keymap::with_overrides(&overrides(&[("properties", &["ctrl+r", "Alt+Enter"])]));
        assert_eq!(warnings, ["keys.properties: Ctrl+R was taken from reload"]);
        assert_eq!(bound(&keymap, "Ctrl+R"), Some(Command::Properties));
        assert_eq!(bound(&keymap, "F5"), Some(Command::Reload));
        assert_eq!(bound(&keymap, "Alt+Enter"), Some(Command::Properties));
    }

    #[test]
    fn swapping_two_commands_does_not_warn() {
        let (keymap, warnings) =
            Keymap::with_overrides(&overrides(&[("copy", &["Ctrl+X"]), ("cut", &["Ctrl+C"])]));
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(bound(&keymap, "Ctrl+X"), Some(Command::Copy));
        assert_eq!(bound(&keymap, "Ctrl+C"), Some(Command::Cut));
    }

    #[test]
    fn mistakes_in_overrides_are_reported() {
        let (keymap, warnings) = Keymap::with_overrides(&overrides(&[
            ("copy", &["Ctrl+Nope", "Ctrl+Insert"]),
            ("fly", &["Ctrl+C"]),
        ]));
        assert_eq!(
            warnings,
            [
                "keys.fly: unknown command",
                "keys.copy: \"Ctrl+Nope\" is not a shortcut"
            ]
        );
        assert_eq!(bound(&keymap, "Ctrl+Insert"), Some(Command::Copy));
        assert_eq!(bound(&keymap, "Ctrl+C"), None);
    }

    #[test]
    fn lookups_accept_raw_key_names() {
        let (keymap, _) = Keymap::with_overrides(&BTreeMap::new());
        let raw = |ctrl, alt, shift, key: &str| {
            keymap.command(&Shortcut {
                ctrl,
                alt,
                shift,
                logo: false,
                key: key.into(),
            })
        };
        assert_eq!(raw(true, false, false, "c"), Some(Command::Copy));
        assert_eq!(raw(false, true, false, "ArrowLeft"), Some(Command::Back));
        assert_eq!(raw(false, false, true, "ContextMenu"), None);
        assert_eq!(raw(false, false, false, "ContextMenu"), Some(Command::Menu));
        assert_eq!(raw(false, false, false, "NoSuchKey"), None);
        assert_eq!(raw(false, false, false, ""), None);
    }

    #[test]
    fn shift_needed_by_the_layout_is_ignored_for_symbols() {
        let (keymap, _) = Keymap::with_overrides(&BTreeMap::new());
        assert_eq!(bound(&keymap, "Ctrl+Shift++"), Some(Command::ZoomIn));
        assert_eq!(bound(&keymap, "Ctrl+Shift+="), Some(Command::ZoomIn));
        assert_eq!(bound(&keymap, "Shift+/"), Some(Command::Filter));
        assert_eq!(bound(&keymap, "Ctrl+Shift+X"), None);
        assert_eq!(bound(&keymap, "Shift+F5"), Some(Command::CopyToOtherPane));
        assert_eq!(bound(&keymap, "Shift+F1"), None);
        let (keymap, _) = Keymap::with_overrides(&overrides(&[("copy-name", &["Ctrl+Shift+="])]));
        assert_eq!(bound(&keymap, "Ctrl+Shift+="), Some(Command::CopyName));
        assert_eq!(bound(&keymap, "Ctrl+="), Some(Command::ZoomIn));
    }
}
