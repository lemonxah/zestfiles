mod edit;
mod merge;
mod read;
mod store;

use crate::actions::Action;
use crate::common::read_settings;
use crate::format::{DateStyle, Units};
use crate::network::Server;
use crate::tags::Tags;
use crate::view::{GroupKey, Sort, SortKey};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

pub(crate) use read::describe_syntax;
pub(crate) use store::write_atomic;

const ATTEMPTS: usize = 5;

pub const ICON_SIZE: RangeInclusive<u32> = 16..=256;
pub const FONT_SIZE: RangeInclusive<f32> = 8.0..=32.0;
pub const SCALE: RangeInclusive<f32> = 0.5..=3.0;
pub const OPACITY: RangeInclusive<f32> = 0.2..=1.0;
pub const RADIUS: RangeInclusive<f32> = 0.0..=64.0;
pub const SIDEBAR_WIDTH: RangeInclusive<f32> = 120.0..=480.0;
pub const PREVIEW_WIDTH: RangeInclusive<f32> = 180.0..=700.0;
pub const COLUMN_WIDTH: RangeInclusive<f32> = 40.0..=1200.0;
pub const TRASH_DAYS: RangeInclusive<u64> = 0..=3650;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ViewMode {
    #[default]
    Icons,
    Compact,
    Details,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Column {
    Name,
    Size,
    Modified,
    Created,
    Accessed,
    Type,
    Extension,
    Owner,
    Group,
    Permissions,
    LinkTarget,
    Location,
    GitStatus,
    Dimensions,
    Duration,
    Taken,
    Artist,
    Title,
    Album,
    Deleted,
}

impl Column {
    pub const ALL: &[Column] = &[
        Self::Name,
        Self::Size,
        Self::Modified,
        Self::Created,
        Self::Accessed,
        Self::Type,
        Self::Extension,
        Self::Owner,
        Self::Group,
        Self::Permissions,
        Self::LinkTarget,
        Self::Location,
        Self::GitStatus,
        Self::Dimensions,
        Self::Duration,
        Self::Taken,
        Self::Artist,
        Self::Title,
        Self::Album,
        Self::Deleted,
    ];

    pub fn default_width(self) -> f32 {
        match self {
            Self::Name => 360.0,
            Self::Location => 280.0,
            Self::LinkTarget => 240.0,
            Self::Artist | Self::Title | Self::Album => 200.0,
            Self::Type
            | Self::Modified
            | Self::Created
            | Self::Accessed
            | Self::Taken
            | Self::Deleted => 170.0,
            Self::Permissions | Self::Dimensions => 120.0,
            Self::Duration => 90.0,
            Self::Size | Self::Extension | Self::Owner | Self::Group | Self::GitStatus => 100.0,
        }
    }

    pub fn sort_key(self) -> Option<SortKey> {
        Some(match self {
            Self::Name => SortKey::Name,
            Self::Size => SortKey::Size,
            Self::Modified => SortKey::Modified,
            Self::Created => SortKey::Created,
            Self::Accessed => SortKey::Accessed,
            Self::Type => SortKey::Type,
            Self::Extension => SortKey::Extension,
            Self::Owner => SortKey::Owner,
            Self::Group => SortKey::Group,
            Self::Permissions => SortKey::Permissions,
            Self::Dimensions => SortKey::Dimensions,
            Self::Duration => SortKey::Duration,
            Self::Taken => SortKey::Taken,
            Self::Artist => SortKey::Artist,
            Self::Title => SortKey::Title,
            Self::Album => SortKey::Album,
            Self::Deleted => SortKey::Deleted,
            Self::LinkTarget | Self::Location | Self::GitStatus => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct ColumnWidth {
    pub column: Column,
    pub width: f32,
}

impl Default for ColumnWidth {
    fn default() -> Self {
        Self {
            column: Column::Name,
            width: 320.0,
        }
    }
}

impl From<Column> for ColumnWidth {
    fn from(column: Column) -> Self {
        Self {
            column,
            width: column.default_width(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartIn {
    #[default]
    Home,
    LastSession,
    Folder,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OpenFoldersIn {
    #[default]
    Window,
    Tab,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Executables {
    #[default]
    Ask,
    Run,
    Open,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Archives {
    #[default]
    Browse,
    Extract,
    Open,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OneAtATime {
    #[default]
    Auto,
    Always,
    Never,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FolderSizes {
    #[default]
    Items,
    Size,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OnConnect {
    Nothing,
    #[default]
    Show,
    Mount,
    Open,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeepAwake {
    #[default]
    Computer,
    Screen,
    No,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Section {
    Places,
    Bookmarks,
    Devices,
    Network,
    Tags,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ToolbarItem {
    Back,
    Forward,
    Up,
    Home,
    Reload,
    Location,
    Search,
    NewFolder,
    ViewMode,
    DiskUsage,
    SplitView,
    Preview,
    Hidden,
    Undo,
    Terminal,
    Menu,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Appearance {
    pub theme: String,
    pub icon_theme: String,
    pub font: String,
    pub font_size: f32,
    pub scale: f32,
    pub radius: Option<f32>,
    pub opacity: f32,
    pub compact_rows: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: "zesthue".into(),
            icon_theme: "auto".into(),
            font: "auto".into(),
            font_size: 14.0,
            scale: 1.0,
            radius: None,
            opacity: 1.0,
            compact_rows: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Behaviour {
    pub start_in: StartIn,
    pub single_click: bool,
    pub confirm_trash: bool,
    pub confirm_delete: bool,
    pub trash_replaced: bool,
    pub executables: Executables,
    pub archives: Archives,
    pub terminal: String,
    pub remember_folders: bool,
    pub middle_click_opens_tab: bool,
    pub open_extracted: bool,
    pub ask_on_drop: bool,
    pub one_at_a_time: OneAtATime,
    pub keep_awake: KeepAwake,
    pub notify_after_seconds: u64,
    pub trash_days: u64,
    pub on_connect: OnConnect,
    pub start_folder: String,
    pub open_folders_in: OpenFoldersIn,
    pub confirm_close_tabs: bool,
    pub wallpaper_command: String,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            start_in: StartIn::Home,
            single_click: false,
            confirm_trash: false,
            confirm_delete: true,
            trash_replaced: true,
            executables: Executables::Ask,
            archives: Archives::Browse,
            terminal: "auto".into(),
            remember_folders: true,
            middle_click_opens_tab: true,
            open_extracted: false,
            ask_on_drop: false,
            one_at_a_time: OneAtATime::Auto,
            keep_awake: KeepAwake::Computer,
            notify_after_seconds: 10,
            trash_days: 0,
            on_connect: OnConnect::Show,
            start_folder: String::new(),
            open_folders_in: OpenFoldersIn::Window,
            confirm_close_tabs: true,
            wallpaper_command: String::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct View {
    pub mode: ViewMode,
    pub show_hidden: bool,
    pub sort: Sort,
    pub group: GroupKey,
    pub icon_size: u32,
    pub compact_icon_size: u32,
    pub details_icon_size: u32,
    pub columns: Vec<ColumnWidth>,
    pub trash_columns: Vec<ColumnWidth>,
    pub thumbnails: bool,
    pub remote_thumbnails: bool,
    pub thumbnail_limit_mb: u64,
    pub folder_previews: bool,
    pub format_markdown: bool,
    pub git_status: bool,
    pub folder_sizes: FolderSizes,
    pub date_style: DateStyle,
    pub units: Units,
    pub show_extensions: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            mode: ViewMode::Icons,
            show_hidden: false,
            sort: Sort::default(),
            group: GroupKey::None,
            icon_size: 64,
            compact_icon_size: 24,
            details_icon_size: 24,
            columns: [Column::Name, Column::Size, Column::Type, Column::Modified]
                .map(ColumnWidth::from)
                .to_vec(),
            trash_columns: [
                Column::Name,
                Column::Location,
                Column::Deleted,
                Column::Size,
            ]
            .map(ColumnWidth::from)
            .to_vec(),
            thumbnails: true,
            remote_thumbnails: true,
            thumbnail_limit_mb: 200,
            folder_previews: true,
            format_markdown: true,
            git_status: true,
            folder_sizes: FolderSizes::Items,
            date_style: DateStyle::default(),
            units: Units::default(),
            show_extensions: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Interface {
    pub sidebar: bool,
    pub sidebar_width: f32,
    pub sidebar_icon_size: u32,
    pub sections: Vec<Section>,
    pub hidden_places: Vec<String>,
    pub hidden_devices: Vec<String>,
    pub toolbar: Vec<ToolbarItem>,
    pub toolbar_labels: bool,
    pub tree: bool,
    pub preview: bool,
    pub preview_width: f32,
    pub status_bar: bool,
    pub always_show_tabs: bool,
}

impl Default for Interface {
    fn default() -> Self {
        Self {
            sidebar: true,
            sidebar_width: 210.0,
            sidebar_icon_size: 20,
            sections: vec![
                Section::Places,
                Section::Bookmarks,
                Section::Devices,
                Section::Network,
                Section::Tags,
            ],
            hidden_places: Vec::new(),
            hidden_devices: Vec::new(),
            toolbar: vec![
                ToolbarItem::Back,
                ToolbarItem::Forward,
                ToolbarItem::Up,
                ToolbarItem::Location,
                ToolbarItem::Search,
                ToolbarItem::ViewMode,
                ToolbarItem::SplitView,
                ToolbarItem::Preview,
                ToolbarItem::Menu,
            ],
            toolbar_labels: false,
            tree: false,
            preview: false,
            preview_width: 280.0,
            status_bar: true,
            always_show_tabs: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Config {
    pub appearance: Appearance,
    pub behaviour: Behaviour,
    pub view: View,
    pub interface: Interface,
    pub keys: BTreeMap<String, Vec<String>>,
    pub servers: Vec<Server>,
    pub actions: Vec<Action>,
    pub tags: Tags,
}

impl Config {
    pub fn normalise(&mut self) {
        let standard = Self::default();
        let appearance = &mut self.appearance;
        limit(
            &mut appearance.font_size,
            FONT_SIZE,
            standard.appearance.font_size,
        );
        limit(&mut appearance.scale, SCALE, standard.appearance.scale);
        limit(
            &mut appearance.opacity,
            OPACITY,
            standard.appearance.opacity,
        );
        appearance.radius = appearance.radius.filter(|radius| !radius.is_nan());
        if let Some(radius) = &mut appearance.radius {
            limit(radius, RADIUS, 0.0);
        }

        let most = i64::MAX as u64;
        let behaviour = &mut self.behaviour;
        behaviour.notify_after_seconds = behaviour.notify_after_seconds.min(most);
        behaviour.trash_days = behaviour.trash_days.min(*TRASH_DAYS.end());

        let view = &mut self.view;
        for size in [
            &mut view.icon_size,
            &mut view.compact_icon_size,
            &mut view.details_icon_size,
            &mut self.interface.sidebar_icon_size,
        ] {
            *size = (*size).clamp(*ICON_SIZE.start(), *ICON_SIZE.end());
        }
        view.thumbnail_limit_mb = view.thumbnail_limit_mb.min(most);
        tidy_columns(&mut view.columns);
        tidy_columns(&mut view.trash_columns);

        let interface = &mut self.interface;
        limit(
            &mut interface.sidebar_width,
            SIDEBAR_WIDTH,
            standard.interface.sidebar_width,
        );
        limit(
            &mut interface.preview_width,
            PREVIEW_WIDTH,
            standard.interface.preview_width,
        );
        remove_repeats(&mut interface.sections);
        remove_repeats(&mut interface.toolbar);

        self.tags.normalise();

        for action in &mut self.actions {
            action.min = action.min.min(i64::MAX as usize);
            action.max = action.max.map(|max| max.min(i64::MAX as usize));
        }
    }
}

fn tidy_columns(list: &mut Vec<ColumnWidth>) {
    let mut columns: Vec<ColumnWidth> = Vec::new();
    for mut column in std::mem::take(list) {
        if columns.iter().all(|known| known.column != column.column) {
            let standard = column.column.default_width();
            limit(&mut column.width, COLUMN_WIDTH, standard);
            columns.push(column);
        }
    }
    if columns.iter().all(|known| known.column != Column::Name) {
        columns.insert(0, Column::Name.into());
    }
    *list = columns;
}

fn limit(value: &mut f32, range: RangeInclusive<f32>, standard: f32) {
    *value = if value.is_nan() {
        standard
    } else {
        value.clamp(*range.start(), *range.end())
    };
}

fn remove_repeats<T: Copy + PartialEq>(list: &mut Vec<T>) {
    let mut seen = Vec::new();
    list.retain(|item| {
        let new = !seen.contains(item);
        seen.push(*item);
        new
    });
}

pub fn file() -> PathBuf {
    crate::places::config_dir().join("zestfiles/config.toml")
}

fn try_parse(text: &str) -> std::result::Result<(Config, Vec<String>), String> {
    toml::from_str(text)
        .map(read::config)
        .map_err(|error| describe_syntax(text, error.span(), error.message()))
}

pub fn parse(text: &str) -> (Config, Vec<String>) {
    try_parse(text).unwrap_or_else(|problem| (Config::default(), vec![problem]))
}

pub fn load(file: &Path) -> Result<(Config, Vec<String>)> {
    let Some(bytes) = read_settings(file)? else {
        return Ok((Config::default(), Vec::new()));
    };
    match std::str::from_utf8(&bytes) {
        Ok(text) => try_parse(text),
        Err(error) => Err(describe_bytes(&bytes, &error)),
    }
    .map_err(|problem| Error::Invalid(format!("{}: {problem}", file.display())))
}

fn describe_bytes(bytes: &[u8], error: &std::str::Utf8Error) -> String {
    let valid = String::from_utf8_lossy(&bytes[..error.valid_up_to()]);
    let end = valid.len();
    describe_syntax(&valid, Some(end..end), "the text is not UTF-8")
}

pub fn save(file: &Path, config: &Config) -> Result<()> {
    write(file, None, config, &mut || {}).map(drop)
}

pub fn save_changes(file: &Path, base: &Config, config: &Config) -> Result<Config> {
    write(file, Some(base), config, &mut || {})
}

fn write(
    file: &Path,
    base: Option<&Config>,
    config: &Config,
    meanwhile: &mut dyn FnMut(),
) -> Result<Config> {
    static WRITING: Mutex<()> = Mutex::new(());
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    for _ in 0..ATTEMPTS {
        let old = read_settings(file)?;
        let (new, stored) =
            updated(old.as_deref(), base, config).map_err(|problem| refused(file, &problem))?;
        let unchanged = || {
            meanwhile();
            read_settings(file).is_ok_and(|now| now == old)
        };
        if old.as_deref() == Some(new.as_bytes())
            || store::write_if(file, new.as_bytes(), unchanged)?
        {
            return Ok(stored);
        }
    }
    Err(refused(file, "another program writes to it"))
}

fn refused(file: &Path, problem: &str) -> Error {
    Error::Invalid(format!("{} was not changed: {problem}", file.display()))
}

fn updated(
    old: Option<&[u8]>,
    base: Option<&Config>,
    config: &Config,
) -> std::result::Result<(String, Config), String> {
    let old = old.unwrap_or_default();
    let text = std::str::from_utf8(old).map_err(|error| describe_bytes(old, &error))?;
    edit::update(text, base, config).map_err(|error| error.to_string())
}

pub fn example() -> String {
    edit::example(&Config::default()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tags::{Colour, Tag};
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use tempfile::tempdir;
    use toml::{Table, Value};

    const COMMENTED: &str = r##"# zestfiles settings
# kept in my dotfiles

# looks
[appearance]
# the theme
theme = "light"   # bright
font-size = 13.0
my-own-key = [1, 2] # mine

[view]
mode = "details" # list
# font = "x"

[view.sort]
# newest first
key = "modified"
descending = true

# keys
[keys]
copy = "Ctrl+Insert"
rename = [
    "F2",
    "Ctrl+M", # mac habit
]

# first server
[[servers]]
name = "nas"
uri = "smb://nas/media"
colour = "blue"

# second server
[[servers]]
name = "web"
uri = "sftp://web"
# the end
"##;

    fn commented() -> Config {
        let (config, warnings) = parse(COMMENTED);
        assert_eq!(
            warnings,
            [
                "appearance.my-own-key: unknown key",
                "servers[1].colour: unknown key"
            ]
        );
        config
    }

    fn changed() -> Config {
        Config {
            appearance: Appearance {
                theme: "light \"x\"".into(),
                icon_theme: "Papirus".into(),
                font: "Inter".into(),
                font_size: 15.5,
                scale: 1.25,
                radius: Some(4.0),
                opacity: 0.9,
                compact_rows: true,
            },
            behaviour: Behaviour {
                start_in: StartIn::LastSession,
                single_click: true,
                confirm_trash: true,
                confirm_delete: false,
                trash_replaced: false,
                executables: Executables::Run,
                archives: Archives::Extract,
                terminal: "kitty --single-instance".into(),
                remember_folders: false,
                middle_click_opens_tab: false,
                open_extracted: true,
                ask_on_drop: true,
                one_at_a_time: OneAtATime::Never,
                keep_awake: KeepAwake::Screen,
                notify_after_seconds: 3,
                trash_days: 30,
                on_connect: OnConnect::Mount,
                start_folder: "~/Work in progress".into(),
                open_folders_in: OpenFoldersIn::Tab,
                confirm_close_tabs: false,
                wallpaper_command: "feh --bg-fill {file}".into(),
            },
            view: View {
                mode: ViewMode::Details,
                show_hidden: true,
                sort: Sort {
                    key: SortKey::Size,
                    descending: true,
                    folders_first: false,
                    natural: false,
                    case_sensitive: true,
                },
                group: GroupKey::Type,
                icon_size: 96,
                compact_icon_size: 32,
                details_icon_size: 16,
                columns: vec![
                    ColumnWidth {
                        column: Column::Modified,
                        width: 100.5,
                    },
                    ColumnWidth {
                        column: Column::Name,
                        width: 500.0,
                    },
                ],
                trash_columns: vec![Column::Deleted.into(), Column::Name.into()],
                thumbnails: false,
                remote_thumbnails: false,
                thumbnail_limit_mb: 50,
                folder_previews: false,
                format_markdown: false,
                git_status: false,
                folder_sizes: FolderSizes::Size,
                date_style: DateStyle::Custom("%d.%m.%Y".into()),
                units: Units::Decimal,
                show_extensions: false,
            },
            interface: Interface {
                sidebar: false,
                sidebar_width: 260.0,
                sidebar_icon_size: 24,
                sections: vec![Section::Tags, Section::Places],
                hidden_places: vec!["Music".into(), "a, \"b\"\n#c".into()],
                hidden_devices: vec!["12AB-34CD Backup".into(), "smb://nas/films".into()],
                toolbar: vec![ToolbarItem::Terminal, ToolbarItem::Back],
                toolbar_labels: true,
                tree: true,
                preview: true,
                preview_width: 333.0,
                status_bar: false,
                always_show_tabs: true,
            },
            keys: BTreeMap::from([
                ("copy".into(), vec!["Ctrl+Insert".into(), "F8".into()]),
                ("reload".into(), Vec::new()),
            ]),
            servers: vec![
                Server {
                    name: "nas".into(),
                    uri: "smb://nas/media".into(),
                },
                Server {
                    name: String::new(),
                    uri: "sftp://web".into(),
                },
            ],
            actions: vec![
                Action {
                    name: "Set wallpaper".into(),
                    command: "wall %f".into(),
                    icon: "image".into(),
                    patterns: vec!["*.png".into()],
                    mimes: vec!["image/*".into()],
                    files: false,
                    folders: false,
                    background: true,
                    min: 2,
                    max: Some(9),
                    submenu: "Pictures".into(),
                    shortcut: "Ctrl+Alt+W".into(),
                    terminal: true,
                },
                Action {
                    name: "Plain".into(),
                    command: "true".into(),
                    ..Action::default()
                },
            ],
            tags: Tags(vec![
                Tag {
                    name: "to do".into(),
                    colour: Colour::Accent,
                },
                Tag {
                    name: "größe".into(),
                    colour: Colour::parse("#3daee9").unwrap(),
                },
            ]),
        }
    }

    fn table(config: &Config) -> Table {
        Table::try_from(config).unwrap()
    }

    fn leaves(path: &str, value: &Value, found: &mut BTreeMap<String, Value>) {
        match value {
            Value::Table(table) => {
                for (key, value) in table {
                    leaves(&format!("{path}.{key}"), value, found);
                }
            }
            value => {
                found.insert(path.to_string(), value.clone());
            }
        }
    }

    fn update(text: &str, config: &Config) -> String {
        let new = edit::update(text, None, config).unwrap().0;
        let mut expected = config.clone();
        expected.normalise();
        assert_eq!(parse(&new).0, expected, "{new}");
        assert_eq!(edit::update(&new, None, config).unwrap().0, new);
        new
    }

    fn removed_lines<'a>(old: &'a str, new: &str) -> Vec<&'a str> {
        let new: Vec<&str> = new.lines().collect();
        old.lines()
            .filter(|line| !line.is_empty() && !new.contains(line))
            .collect()
    }

    #[test]
    fn every_field_is_read_back() {
        let text = toml::to_string(&changed()).unwrap();
        assert_eq!(parse(&text), (changed(), Vec::new()));

        let mut default = BTreeMap::new();
        let mut other = BTreeMap::new();
        for (key, value) in table(&Config::default()) {
            leaves(&key, &value, &mut default);
        }
        for (key, value) in table(&changed()) {
            leaves(&key, &value, &mut other);
        }
        for (path, value) in &default {
            if !path.starts_with("view.date-style") {
                assert_ne!(other.get(path), Some(value), "{path} is not changed here");
                assert!(other.contains_key(path), "{path}");
            }
        }
        let action = Table::try_from(Action::default()).unwrap();
        for (key, value) in Table::try_from(&changed().actions[0]).unwrap() {
            assert_ne!(action.get(&key), Some(&value), "actions.{key}");
        }
    }

    #[test]
    fn every_field_is_saved() {
        let text = update("", &changed());
        assert_eq!(parse(&text), (changed(), Vec::new()));
        let mut default = Config::default();
        update(&text, &default);
        let mut full = BTreeMap::new();
        for (key, value) in table(&changed()) {
            leaves(&key, &value, &mut full);
        }
        default.normalise();
        assert!(full.len() > 40);
        for group in ["appearance", "behaviour", "view", "interface"] {
            let Some(Value::Table(fields)) = table(&changed()).remove(group) else {
                panic!("{group}");
            };
            for (key, value) in fields {
                let mut single = table(&Config::default());
                single[group]
                    .as_table_mut()
                    .unwrap()
                    .insert(key.clone(), value);
                let single: Config = single.try_into().unwrap();
                let text = update("", &single);
                assert!(text.contains(&key), "{group}.{key}");
                assert!(parse(&text).1.is_empty());
            }
        }
    }

    #[test]
    fn the_old_setting_for_folder_counts_is_understood() {
        for (text, expected) in [
            ("folder-counts = false", FolderSizes::Off),
            ("folder-counts = true", FolderSizes::Items),
            (
                "folder-counts = false\nfolder-sizes = \"size\"",
                FolderSizes::Size,
            ),
        ] {
            let text = format!("[view]\n{text}\n");
            let (mut config, warnings) = parse(&text);
            assert_eq!(warnings, [""; 0], "{text}");
            assert_eq!(config.view.folder_sizes, expected, "{text}");
            config.view.folder_sizes = FolderSizes::Items;
            update(&text, &config);
        }
    }

    #[test]
    fn every_choice_is_read() {
        fn check<T: serde::de::DeserializeOwned + PartialEq + std::fmt::Debug>(
            key: &str,
            pick: impl Fn(&Config) -> T,
            names: &[&str],
        ) {
            let (group, key) = key.split_once('.').unwrap();
            for name in names {
                let (config, warnings) = parse(&format!("[{group}]\n{key} = \"{name}\""));
                assert_eq!(warnings, Vec::<String>::new(), "{name}");
                let expected: T = Value::String(name.to_string()).try_into().unwrap();
                assert_eq!(pick(&config), expected);
                assert_eq!(parse(&update("", &config)).0, config);
            }
            let (_, warnings) = parse(&format!("[{group}]\n{key} = \"nonsense\""));
            assert_eq!(warnings.len(), 1);
            for name in names {
                assert!(warnings[0].contains(name), "{} lacks {name}", warnings[0]);
            }
        }
        check(
            "view.mode",
            |c| c.view.mode,
            &["icons", "compact", "details"],
        );
        check(
            "view.group",
            |c| c.view.group,
            &["none", "name", "type", "modified", "size"],
        );
        check(
            "view.sort.key",
            |c| c.view.sort.key,
            &[
                "name",
                "size",
                "modified",
                "created",
                "accessed",
                "type",
                "extension",
                "owner",
                "group",
                "permissions",
                "dimensions",
                "duration",
                "taken",
                "artist",
                "title",
                "album",
                "deleted",
            ],
        );
        check(
            "view.folder-sizes",
            |c| c.view.folder_sizes,
            &["items", "size", "off"],
        );
        check(
            "view.units",
            |c| c.view.units,
            &["binary", "decimal", "bytes"],
        );
        check(
            "view.date-style",
            |c| c.view.date_style.clone(),
            &["relative", "iso", "long"],
        );
        check(
            "behaviour.start-in",
            |c| c.behaviour.start_in,
            &["home", "last-session", "folder"],
        );
        check(
            "behaviour.open-folders-in",
            |c| c.behaviour.open_folders_in,
            &["window", "tab"],
        );
        check(
            "behaviour.executables",
            |c| c.behaviour.executables,
            &["ask", "run", "open"],
        );
        check(
            "behaviour.archives",
            |c| c.behaviour.archives,
            &["browse", "extract", "open"],
        );
    }

    #[test]
    fn every_list_choice_is_read() {
        let columns: Vec<String> = Column::ALL
            .iter()
            .map(|column| Value::try_from(column).unwrap().to_string())
            .collect();
        assert_eq!(columns.len(), 20);
        let (config, warnings) = parse(&format!("[view]\ncolumns = [{}]", columns.join(", ")));
        assert_eq!(warnings, Vec::<String>::new());
        let read: Vec<Column> = config.view.columns.iter().map(|c| c.column).collect();
        assert_eq!(read, Column::ALL);
        update("", &config);

        let toolbar = [
            "back",
            "forward",
            "up",
            "home",
            "reload",
            "location",
            "search",
            "new-folder",
            "view-mode",
            "split-view",
            "preview",
            "hidden",
            "undo",
            "terminal",
            "menu",
        ];
        let sections = ["tags", "network", "devices", "bookmarks", "places"];
        let (config, warnings) = parse(&format!(
            "[interface]\ntoolbar = {toolbar:?}\nsections = {sections:?}"
        ));
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(config.interface.toolbar.len(), toolbar.len());
        assert_eq!(config.interface.sections.len(), sections.len());
        update("", &config);
    }

    #[test]
    fn columns_know_how_to_sort_and_how_wide_they_are() {
        for column in Column::ALL {
            assert!(COLUMN_WIDTH.contains(&column.default_width()));
            let sortable = !matches!(
                column,
                Column::LinkTarget | Column::Location | Column::GitStatus
            );
            assert_eq!(column.sort_key().is_some(), sortable);
        }
    }

    #[test]
    fn an_empty_text_gives_the_defaults() {
        assert_eq!(parse(""), (Config::default(), Vec::new()));
        assert_eq!(
            parse("# nothing\n[view]\n"),
            (Config::default(), Vec::new())
        );
        assert_eq!(parse("\u{feff}[view]\nicon-size = 48").0.view.icon_size, 48);
    }

    #[test]
    fn a_syntax_error_names_the_line() {
        for (text, line) in [
            ("[view]\nicon-size = \n", "line 2: "),
            ("[view]\nicon-size = 5\nicon-size = 6\n", "line 3: "),
            ("nonsense", "line 1: "),
            ("[view\r\nmode = 1", "line 1: "),
        ] {
            let (config, warnings) = parse(text);
            assert_eq!(config, Config::default());
            assert_eq!(warnings.len(), 1);
            assert!(warnings[0].starts_with(line), "{}", warnings[0]);
            assert!(!warnings[0].contains('\n'));
        }
    }

    #[test]
    fn a_wrong_value_only_costs_its_own_key() {
        let (config, warnings) = parse(
            r#"
            [appearance]
            theme = 5
            font-size = "big"
            scale = nan
            opacity = true
            radius = "round"
            compact-rows = "yes"
            font = "Inter"
            [behaviour]
            notify-after-seconds = 2.5
            executables = 1
            [view]
            icon-size = "large"
            date-style = "sometimes"
            columns = 7
            mode = "details"
            [interface]
            hidden-places = 3
            sections = "places"
            "#,
        );
        let mut expected = Config::default();
        expected.appearance.font = "Inter".into();
        expected.view.mode = ViewMode::Details;
        assert_eq!(config, expected);
        assert_eq!(
            warnings,
            [
                "appearance.theme: expected text in quotes",
                "appearance.font-size: expected a number",
                "appearance.scale: expected a number",
                "appearance.radius: expected a number",
                "appearance.opacity: expected a number",
                "appearance.compact-rows: expected true or false",
                "behaviour.executables: expected one of ask, run, open",
                "behaviour.notify-after-seconds: expected a whole number",
                "view.icon-size: expected a number",
                "view.columns: expected a list",
                "view.date-style: expected relative, iso, long or { custom = \"%Y-%m-%d\" }",
                "interface.sections: expected a list",
                "interface.hidden-places: expected a list of texts",
            ]
        );
    }

    #[test]
    fn unknown_keys_are_named() {
        let (config, warnings) = parse(
            "colour = 1\n[appearance]\nfont_size = 20\n[view.sort]\nkey = \"size\"\nby = 1\n[extra]\na = 1",
        );
        assert_eq!(config.view.sort.key, SortKey::Size);
        assert_eq!(config.appearance.font_size, 14.0);
        assert_eq!(
            warnings,
            [
                "appearance.font_size: unknown key, use font-size",
                "view.sort.by: unknown key",
                "colour: unknown key",
                "extra: unknown key",
            ]
        );
    }

    #[test]
    fn groups_must_be_groups() {
        let (config, warnings) =
            parse("view = 1\nkeys = 2\nservers = 3\nactions = [4]\n[[appearance]]");
        assert_eq!(config, Config::default());
        assert_eq!(
            warnings,
            [
                "appearance: expected a group of settings",
                "view: expected a group of settings",
                "keys: expected a group of settings",
                "servers: expected a list",
                "actions[1]: expected a group of settings",
            ]
        );
    }

    #[test]
    fn numbers_are_kept_in_their_ranges() {
        type Pick = fn(&Config) -> f64;
        let cases: [(&str, Pick, f64, f64); 12] = [
            (
                "appearance.font-size",
                |c| c.appearance.font_size.into(),
                8.0,
                32.0,
            ),
            ("appearance.scale", |c| c.appearance.scale.into(), 0.5, 3.0),
            (
                "appearance.opacity",
                |c| (f64::from(c.appearance.opacity) * 1000.0).round() / 1000.0,
                0.2,
                1.0,
            ),
            (
                "appearance.radius",
                |c| c.appearance.radius.unwrap().into(),
                0.0,
                64.0,
            ),
            ("view.icon-size", |c| c.view.icon_size.into(), 16.0, 256.0),
            (
                "view.compact-icon-size",
                |c| c.view.compact_icon_size.into(),
                16.0,
                256.0,
            ),
            (
                "view.details-icon-size",
                |c| c.view.details_icon_size.into(),
                16.0,
                256.0,
            ),
            (
                "interface.sidebar-icon-size",
                |c| c.interface.sidebar_icon_size.into(),
                16.0,
                256.0,
            ),
            (
                "interface.sidebar-width",
                |c| c.interface.sidebar_width.into(),
                120.0,
                480.0,
            ),
            (
                "interface.preview-width",
                |c| c.interface.preview_width.into(),
                180.0,
                700.0,
            ),
            (
                "view.columns.name",
                |c| c.view.columns[0].width.into(),
                40.0,
                1200.0,
            ),
            (
                "behaviour.notify-after-seconds",
                |c| c.behaviour.notify_after_seconds as f64,
                0.0,
                i64::MAX as f64,
            ),
        ];
        for (path, pick, least, most) in cases {
            let (group, key) = path.split_once('.').unwrap();
            let text = |value: &str| match key {
                "columns.name" => {
                    format!("[view]\ncolumns = [{{ column = \"name\", width = {value} }}]")
                }
                _ => format!("[{group}]\n{key} = {value}"),
            };
            for (value, expected, warned) in [
                ("-9000000000", least, true),
                ("9223372036854775807", most, most < 1e9),
            ] {
                let (config, warnings) = parse(&text(value));
                assert_eq!(pick(&config), expected, "{path} = {value}");
                assert_eq!(!warnings.is_empty(), warned, "{path}: {warnings:?}");
            }
            for edge in [least, most.min(1e6)] {
                let (config, warnings) = parse(&text(&edge.to_string()));
                assert_eq!(pick(&config), edge, "{path} = {edge}");
                assert_eq!(warnings, Vec::<String>::new());
            }
        }
        assert_eq!(
            parse("[view]\nicon-size = 9000").1,
            ["view.icon-size: must be between 16 and 256, 256 is used"]
        );
        assert_eq!(parse("[view]\nicon-size = 48.0").0.view.icon_size, 48);
        assert_eq!(
            parse("[appearance]\nfont-size = 15").0.appearance.font_size,
            15.0
        );
    }

    #[test]
    fn the_name_column_cannot_be_missing() {
        let (config, warnings) = parse("[view]\ncolumns = [{ column = \"size\", width = 90 }]");
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(
            config.view.columns,
            [
                Column::Name.into(),
                ColumnWidth {
                    column: Column::Size,
                    width: 90.0
                }
            ]
        );
        assert_eq!(
            parse("[view]\ncolumns = []").0.view.columns,
            [Column::Name.into()]
        );
        let mut config = Config::default();
        config.view.columns.clear();
        let text = update("", &config);
        assert_eq!(parse(&text).0.view.columns, [Column::Name.into()]);
    }

    #[test]
    fn wrong_list_items_are_skipped() {
        let (config, warnings) = parse(
            r#"
            [view]
            columns = ["size", { column = "nme" }, { width = 80 }, "size", { column = "type", width = "x", w = 1 }]
            [interface]
            toolbar = ["back", "fly", "back", 5]
            hidden-places = ["Music", 5]
            [keys]
            copy = ["Ctrl+C", 7]
            paste = 9
            "#,
        );
        let columns: Vec<Column> = config.view.columns.iter().map(|c| c.column).collect();
        assert_eq!(columns, [Column::Name, Column::Size, Column::Type]);
        assert_eq!(config.view.columns[2].width, 170.0);
        assert_eq!(config.interface.toolbar, [ToolbarItem::Back]);
        assert_eq!(config.interface.hidden_places, ["Music"]);
        assert_eq!(
            config.keys,
            BTreeMap::from([("copy".into(), vec!["Ctrl+C".into()])])
        );
        let start = |text: &str| {
            assert_eq!(
                warnings.iter().filter(|w| w.starts_with(text)).count(),
                1,
                "{text} in {warnings:#?}"
            );
        };
        start("view.columns[2].column: expected one of name, size");
        start("view.columns[3].column: missing");
        start("view.columns[4]: listed twice");
        start("view.columns[5].width: expected a number");
        start("view.columns[5].w: unknown key");
        start("interface.toolbar[2]: expected one of back");
        start("interface.toolbar[3]: listed twice");
        start("interface.toolbar[4]: expected one of back");
        start("interface.hidden-places[2]: expected text");
        start("keys.copy[2]: expected text");
        start("keys.paste: expected a list");
        assert_eq!(warnings.len(), 11);
    }

    #[test]
    fn single_texts_count_as_lists() {
        let (config, warnings) = parse(
            "[keys]\ncopy = \"F8\"\n[[actions]]\nname = \"a\"\ncommand = \"b\"\npatterns = \"*.c\"",
        );
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(config.keys["copy"], ["F8"]);
        assert_eq!(config.actions[0].patterns, ["*.c"]);
    }

    #[test]
    fn incomplete_servers_and_actions_are_kept_with_a_warning() {
        let (config, warnings) =
            parse("[[servers]]\nname = \"nas\"\n[[actions]]\nmin = -1\nmax = 3");
        assert_eq!(config.servers.len(), 1);
        assert_eq!((config.actions[0].min, config.actions[0].max), (0, Some(3)));
        assert_eq!(warnings.len(), 4);
        assert_eq!(warnings[0], "servers[1].uri: missing");
        assert!(warnings[1].starts_with("actions[1].min: must be between 0"));
        assert_eq!(warnings[2], "actions[1].name: missing");
        assert_eq!(warnings[3], "actions[1].command: missing");
    }

    #[test]
    fn bad_date_formats_are_refused() {
        let (config, warnings) = parse("[view]\ndate-style = { custom = \"%Q\" }");
        assert_eq!(config.view.date_style, DateStyle::default());
        assert_eq!(warnings, ["view.date-style: \"%Q\" is not a date format"]);
    }

    #[test]
    fn the_example_is_complete_and_equals_the_defaults() {
        let text = example();
        assert_eq!(parse(&text), (Config::default(), Vec::new()));
        assert!(!text.contains('#'));
        let table: Table = toml::from_str(&text).unwrap();
        for (group, value) in self::table(&Config::default()) {
            match value {
                Value::Table(fields) => {
                    for key in fields.keys() {
                        assert!(table[&group].get(key).is_some(), "{group}.{key}");
                    }
                }
                _ => assert!(!table.contains_key(&group)),
            }
        }
        let first: Vec<&str> = text.lines().take(3).collect();
        assert_eq!(
            first,
            [
                "[appearance]",
                "theme = \"zesthue\"",
                "icon-theme = \"auto\""
            ]
        );
        assert!(text.contains("    { column = \"name\", width = 360 },\n"));
        assert!(text.contains("font-size = 14\n"));
    }

    #[test]
    fn saving_unchanged_settings_keeps_the_text() {
        for text in [
            COMMENTED,
            "",
            "# only a comment",
            "\r\n[view]\r\nmode = \"icons\"\r\n",
        ] {
            assert_eq!(edit::update(text, None, &parse(text).0).unwrap().0, text);
        }
        let broken = "[view]\nicon-size = \"big\"\nmode = \"x\"\nfoo = 1\n[keys]\ncopy = 5\n";
        assert_eq!(
            edit::update(broken, None, &parse(broken).0).unwrap().0,
            broken
        );
    }

    #[test]
    fn saving_one_value_changes_one_line() {
        let mut config = commented();
        config.appearance.font_size = 16.0;
        let text = update(COMMENTED, &config);
        assert_eq!(
            text,
            COMMENTED.replace("font-size = 13.0", "font-size = 16.0")
        );

        let mut config = commented();
        config.appearance.theme = "dark".into();
        let text = update(COMMENTED, &config);
        assert_eq!(
            text,
            COMMENTED.replace(
                "theme = \"light\"   # bright",
                "theme = \"dark\"   # bright"
            )
        );

        let mut config = commented();
        config.view.sort.descending = false;
        let text = update(COMMENTED, &config);
        assert_eq!(
            text,
            COMMENTED.replace("descending = true", "descending = false")
        );
    }

    #[test]
    fn saving_adds_only_what_differs_from_the_defaults() {
        let mut config = commented();
        config.view.show_hidden = true;
        config.appearance.scale = 1.1;
        let text = update(COMMENTED, &config);
        assert_eq!(removed_lines(COMMENTED, &text), Vec::<&str>::new());
        let added = removed_lines(&text, COMMENTED);
        assert_eq!(added, ["scale = 1.1", "show-hidden = true"]);

        let mut config = Config::default();
        config.behaviour.single_click = true;
        assert_eq!(update("", &config), "[behaviour]\nsingle-click = true\n");
        assert_eq!(update("", &Config::default()), "");
        config.view.sort.descending = true;
        assert_eq!(
            update("[behaviour]\nsingle-click = true\n", &config),
            "[behaviour]\nsingle-click = true\n\n[view]\nsort = { descending = true }\n"
        );
    }

    #[test]
    fn a_value_set_back_to_its_default_stays_in_the_file() {
        let mut config = commented();
        config.appearance.theme = "zesthue".into();
        config.view.mode = ViewMode::Icons;
        let text = update(COMMENTED, &config);
        assert!(text.contains("theme = \"zesthue\"   # bright"));
        assert!(text.contains("mode = \"icons\" # list"));
    }

    #[test]
    fn a_removed_radius_leaves_the_file() {
        let text = "[appearance]\nradius = 4 # round\nscale = 2\n";
        let mut config = parse(text).0;
        config.appearance.radius = None;
        assert_eq!(update(text, &config), "[appearance]\nscale = 2\n");
    }

    #[test]
    fn keys_are_updated_one_by_one() {
        let mut config = commented();
        config.keys.remove("copy");
        config
            .keys
            .insert("rename".into(), vec!["Ctrl+M".into(), "F12".into()]);
        config.keys.insert("trash".into(), Vec::new());
        let text = update(COMMENTED, &config);
        assert!(!text.contains("Ctrl+Insert"));
        assert!(
            text.contains("rename = [\n    \"Ctrl+M\",\n    \"F12\", # mac habit\n]\n"),
            "{text}"
        );
        assert!(text.contains("trash = []"));
        assert!(text.contains("# keys\n[keys]"));
    }

    #[test]
    fn comments_inside_lists_survive() {
        let text =
            "[interface]\nhidden-places = [\n    \"a\", # one\n    \"b\", # two\n    \"c\",\n]\n";
        let mut config = parse(text).0;
        for places in [&["a", "c"][..], &["c", "b", "a"], &["x"], &["b"], &[]] {
            config.interface.hidden_places = places.iter().map(|p| p.to_string()).collect();
            let new = update(text, &config);
            assert!(new.contains("# one") && new.contains("# two"), "{new}");
        }
    }

    #[test]
    fn one_line_lists_stay_tidy() {
        let text = "[interface]\ntoolbar = [\"back\", \"up\", \"menu\"] # mine\n";
        let mut config = parse(text).0;
        config.interface.toolbar = vec![ToolbarItem::Menu, ToolbarItem::Home, ToolbarItem::Back];
        assert_eq!(
            update(text, &config),
            "[interface]\ntoolbar = [\"menu\", \"home\", \"back\"] # mine\n"
        );
    }

    #[test]
    fn servers_keep_their_comments_and_extra_keys() {
        let mut config = commented();
        config.servers[0].uri = "smb://nas/music".into();
        let text = update(COMMENTED, &config);
        assert_eq!(text, COMMENTED.replace("nas/media", "nas/music"));

        let mut config = commented();
        config.servers[1].name = "site".into();
        let text = update(COMMENTED, &config);
        assert_eq!(text, COMMENTED.replace("\"web\"", "\"site\""));

        let mut config = commented();
        config.servers.push(Server {
            name: "new".into(),
            uri: "ftp://new".into(),
        });
        let text = update(COMMENTED, &config);
        assert_eq!(removed_lines(COMMENTED, &text), Vec::<&str>::new());
        assert!(text.contains("\n[[servers]]\nname = \"new\"\nuri = \"ftp://new\"\n"));

        let mut config = commented();
        config.servers.swap(0, 1);
        let text = update(COMMENTED, &config);
        assert_eq!(removed_lines(COMMENTED, &text), Vec::<&str>::new());
        let place = |part: &str| text.find(part).unwrap();
        assert!(place("# second server") < place("name = \"web\""));
        assert!(place("name = \"web\"") < place("# first server"));
        assert!(place("# first server") < place("colour = \"blue\""));

        let mut config = commented();
        config.servers.remove(0);
        let text = update(COMMENTED, &config);
        assert!(!text.contains("nas"));
        assert!(text.contains("# second server\n[[servers]]\nname = \"web\""));

        config.servers.clear();
        let text = update(COMMENTED, &config);
        assert!(!text.contains("[[servers]]"));
        assert!(text.contains("# the end"));
    }

    #[test]
    fn a_header_comment_survives_the_first_group() {
        let text = "# my file\n# kept\n\n# the nas\n[[servers]]\nname = \"a\"\nuri = \"b\"\n";
        let mut config = parse(text).0;
        config.servers.clear();
        config.view.show_hidden = true;
        assert_eq!(
            update(text, &config),
            "# my file\n# kept\n\n[view]\nshow-hidden = true\n"
        );
    }

    #[test]
    fn new_groups_follow_the_comments_at_the_end() {
        let mut config = Config::default();
        config.view.show_hidden = true;
        assert_eq!(
            update("# my settings", &config),
            "# my settings\n\n[view]\nshow-hidden = true\n"
        );
        let text = "[appearance]\nscale = 2\n# font = \"x\"\n";
        config.appearance.scale = 2.0;
        config.servers.push(Server {
            name: "a".into(),
            uri: "b".into(),
        });
        assert_eq!(
            update(text, &config),
            format!(
                "{text}\n[view]\nshow-hidden = true\n\n[[servers]]\nname = \"a\"\nuri = \"b\"\n"
            )
        );
    }

    #[test]
    fn other_ways_to_write_the_same_settings_can_be_saved() {
        let mut inline = String::new();
        for (key, value) in table(&changed()) {
            inline.push_str(&format!("{key} = {value}\n"));
        }
        let dotted =
            "view.icon-size = 48 # dotted\nview.sort.key = \"size\"\nappearance.scale = 2\n";
        let nested = "[view.sort]\nkey = \"size\"\n[view.date-style]\ncustom = \"%Y\"\n";
        let tables = "[[view.columns]]\ncolumn = \"modified\"\nwidth = 77\nnote = 1\n\n[[view.columns]]\ncolumn = \"nme\"\n\n[[view.columns]]\ncolumn = \"name\"\n";
        let odd = "view = 5\nservers = []\nkeys = 1\n[behaviour]\nterminal = 1\n";
        let mixed = "servers = [\"x\", { name = \"nas\", uri = \"smb://nas/media\", note = 1 }]\n";
        let written = toml::to_string(&changed()).unwrap();
        let mut other = changed();
        other.view.columns.reverse();
        other.view.columns[0].width = 99.0;
        other.view.date_style = DateStyle::Iso;
        other.view.sort.key = SortKey::Owner;
        other.servers.reverse();
        other.actions.truncate(1);
        other.actions[0].max = None;
        other.keys.clear();
        for text in [
            inline.as_str(),
            dotted,
            nested,
            tables,
            odd,
            mixed,
            &written,
            COMMENTED,
            &COMMENTED.replace('\n', "\r\n"),
            &example(),
            "",
        ] {
            for config in [changed(), other.clone(), Config::default(), commented()] {
                let new = update(text, &config);
                let back = update(&new, &parse(text).0);
                assert_eq!(parse(&back).0, parse(text).0);
            }
        }
        let new = update(tables, &other);
        assert!(new.contains("note = 1") && new.contains("\"nme\""), "{new}");
        let new = update(mixed, &other);
        assert!(new.contains("note = 1") && new.contains("\"x\""), "{new}");
        assert!(update(dotted, &other).contains("view.icon-size = 96 # dotted"));
    }

    #[test]
    fn long_chains_of_edits_always_read_back() {
        let mut state = 7_u64;
        let mut pick = |limit: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % limit
        };
        let windows = COMMENTED.replace('\n', "\r\n");
        for start in [COMMENTED, &example(), &windows, ""] {
            let mut text = start.to_string();
            let mut config = parse(start).0;
            for step in 0..400 {
                let name = format!("n{}", pick(6));
                match pick(14) {
                    0 | 1 => config.servers.insert(
                        pick(config.servers.len() + 1),
                        Server {
                            name,
                            uri: format!("sftp://{step}"),
                        },
                    ),
                    2 if !config.servers.is_empty() => {
                        config.servers.remove(pick(config.servers.len()));
                    }
                    3 if !config.servers.is_empty() => {
                        let (a, b) = (pick(config.servers.len()), pick(config.servers.len()));
                        config.servers.swap(a, b);
                        config.servers[a].uri.push('x');
                    }
                    4 => config.actions.push(Action {
                        name,
                        command: format!("run {step}"),
                        max: (pick(2) == 0).then_some(step),
                        patterns: vec!["#".into(); pick(3)],
                        ..Action::default()
                    }),
                    5 if !config.actions.is_empty() => {
                        config.actions.remove(pick(config.actions.len()));
                    }
                    6 | 7 => {
                        let column = Column::ALL[pick(Column::ALL.len())];
                        config.view.columns.retain(|known| known.column != column);
                        let place = pick(config.view.columns.len() + 1);
                        config.view.columns.insert(
                            place,
                            ColumnWidth {
                                column,
                                width: 40.0 + pick(900) as f32 / 4.0,
                            },
                        );
                    }
                    8 if config.view.columns.len() > 1 => {
                        config.view.columns.pop();
                    }
                    9 => {
                        let places = &mut config.interface.hidden_places;
                        places.retain(|place| *place != name);
                        places.insert(pick(places.len() + 1), name);
                    }
                    10 => {
                        config.interface.hidden_places.pop();
                    }
                    11 => {
                        config.keys.insert(name, vec!["F1".into(); pick(3)]);
                    }
                    12 => {
                        config.keys.remove(&name);
                        config.appearance.radius = (pick(2) == 0).then_some(pick(9) as f32);
                    }
                    _ => {
                        config.view.sort.descending ^= true;
                        config.view.date_style = match pick(3) {
                            0 => DateStyle::Iso,
                            1 => DateStyle::Custom(format!("%Y {step}")),
                            _ => DateStyle::Relative,
                        };
                    }
                }
                config.normalise();
                text = update(&text, &config);
                assert_eq!(
                    text.contains("# zestfiles settings"),
                    start.contains("# zestfiles settings"),
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn resizing_a_column_changes_only_its_width() {
        let text = "[view]\ncolumns = [\n    { column = \"name\", width = 300 }, # wide\n    { column = \"size\", width = 80 },\n]\n";
        let mut config = parse(text).0;
        config.view.columns[1].width = 95.5;
        assert_eq!(
            update(text, &config),
            text.replace("width = 80", "width = 95.5")
        );
        config.view.columns.push(Column::Type.into());
        config.view.columns.remove(0);
        let new = update(text, &config);
        assert!(new.contains("# wide"));
    }

    #[test]
    fn numbers_are_written_short() {
        let mut config = Config::default();
        config.appearance.opacity = 0.9;
        config.appearance.scale = 1.1;
        config.appearance.font_size = 15.0;
        assert_eq!(
            update("", &config),
            "[appearance]\nfont-size = 15\nscale = 1.1\nopacity = 0.9\n"
        );
    }

    #[test]
    fn impossible_numbers_are_corrected_before_saving() {
        let mut config = Config::default();
        config.appearance.font_size = f32::NAN;
        config.appearance.scale = f32::INFINITY;
        config.appearance.radius = Some(f32::NAN);
        config.view.thumbnail_limit_mb = u64::MAX;
        config.behaviour.notify_after_seconds = u64::MAX;
        config.view.columns[0].width = -4.0;
        config.view.columns.push(Column::Name.into());
        config.interface.sections.push(Section::Tags);
        config.actions.push(Action {
            name: "a".into(),
            command: "b".into(),
            min: usize::MAX,
            max: Some(usize::MAX),
            ..Action::default()
        });
        let text = update("", &config);
        let (read, warnings) = parse(&text);
        assert_eq!(warnings, Vec::<String>::new());
        assert_eq!(read.appearance.font_size, 14.0);
        assert_eq!(read.appearance.scale, 3.0);
        assert_eq!(read.appearance.radius, None);
        assert_eq!(read.view.columns.len(), 4);
        assert_eq!(read.view.columns[0].width, 40.0);
        assert_eq!(read.interface.sections.len(), 5);
    }

    #[test]
    fn a_missing_file_gives_the_defaults() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("none/config.toml");
        assert_eq!(load(&file).unwrap(), (Config::default(), Vec::new()));
        symlink("gone.toml", folder.path().join("link.toml")).unwrap();
        assert_eq!(
            load(&folder.path().join("link.toml")).unwrap().0,
            Config::default()
        );
    }

    #[test]
    fn an_unreadable_file_is_an_error() {
        let folder = tempdir().unwrap();
        assert!(load(folder.path()).is_err());
        assert!(save(folder.path(), &changed()).is_err());
        if rustix::process::geteuid().is_root() {
            return;
        }
        let file = folder.path().join("config.toml");
        fs::write(&file, "").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        assert!(
            load(&file)
                .unwrap_err()
                .to_string()
                .ends_with("permission denied")
        );
        assert!(save(&file, &changed()).is_err());
    }

    const EDITED: &str = r##"# mine
[appearance]
theme = "light" # by hand
font-size = 14

[view]
icon-size = 48 # by hand

[interface]
hidden-places = ["Music", "Videos"]

[keys]
copy = ["F9"]

[[servers]]
name = "nas"
uri = "smb://nas/films"

[[servers]]
name = "by hand"
uri = "sftp://web"
"##;

    fn before_the_edit() -> Config {
        let server = |name: &str, uri: &str| Server {
            name: name.into(),
            uri: uri.into(),
        };
        let mut config = Config::default();
        config.interface.hidden_places = vec!["Music".into()];
        config.servers = vec![
            server("nas", "smb://nas/films"),
            server("old", "ftp://old/"),
        ];
        config
    }

    #[test]
    fn saving_keeps_what_the_user_wrote_in_the_meantime() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("config.toml");
        fs::write(&file, EDITED).unwrap();
        let base = before_the_edit();
        let mut wanted = base.clone();
        wanted.view.show_hidden = true;
        wanted.appearance.font_size = 18.0;
        wanted.interface.hidden_places.push("Public".into());
        wanted.keys.insert("paste".into(), vec!["F10".into()]);
        wanted.servers[0].uri = "smb://nas/music".into();
        wanted.servers.push(Server {
            name: "new".into(),
            uri: "nfs://new/".into(),
        });
        let stored = save_changes(&file, &base, &wanted).unwrap();
        assert_eq!(load(&file).unwrap(), (stored.clone(), Vec::new()));

        assert_eq!(stored.appearance.theme, "light");
        assert_eq!(stored.appearance.font_size, 18.0);
        assert_eq!(stored.view.icon_size, 48);
        assert!(stored.view.show_hidden);
        assert_eq!(
            stored.interface.hidden_places,
            ["Music", "Public", "Videos"]
        );
        assert_eq!(stored.keys["copy"], ["F9"]);
        assert_eq!(stored.keys["paste"], ["F10"]);
        let servers: Vec<(&str, &str)> = stored
            .servers
            .iter()
            .map(|server| (server.name.as_str(), server.uri.as_str()))
            .collect();
        assert_eq!(
            servers,
            [
                ("nas", "smb://nas/music"),
                ("new", "nfs://new/"),
                ("by hand", "sftp://web"),
            ]
        );
        let text = fs::read_to_string(&file).unwrap();
        for kept in [
            "# mine\n",
            "theme = \"light\" # by hand\n",
            "icon-size = 48 # by hand\n",
        ] {
            assert!(text.contains(kept), "{text}");
        }
    }

    #[test]
    fn saving_removes_only_what_the_window_removed() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("config.toml");
        fs::write(&file, EDITED).unwrap();
        let mut base = before_the_edit();
        base.keys.insert("copy".into(), vec!["F8".into()]);
        base.appearance.radius = Some(3.0);
        let mut wanted = base.clone();
        wanted.appearance.radius = None;
        wanted.keys.clear();
        wanted.servers.remove(0);
        wanted.interface.hidden_places.clear();
        let stored = save_changes(&file, &base, &wanted).unwrap();
        assert_eq!(stored.appearance.radius, None);
        assert!(stored.keys.is_empty());
        assert_eq!(stored.interface.hidden_places, ["Videos"]);
        assert_eq!(stored.servers.len(), 1);
        assert_eq!(stored.servers[0].name, "by hand");
        assert_eq!(load(&file).unwrap().0, stored);

        fs::write(&file, EDITED).unwrap();
        let same = save_changes(&file, &base, &base).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), EDITED);
        assert_eq!(same, load(&file).unwrap().0);
    }

    #[test]
    fn a_list_changed_on_both_sides_keeps_both_changes() {
        let tag = |name: &str, colour: &str| Tag {
            name: name.into(),
            colour: Colour::parse(colour).unwrap(),
        };
        let tags = |list: &[(&str, &str)]| {
            let list = list.iter().map(|(name, colour)| tag(name, colour));
            Config {
                tags: Tags(list.collect()),
                ..Config::default()
            }
        };
        let folder = tempdir().unwrap();
        let file = folder.path().join("config.toml");
        let base = tags(&[("a", "red"), ("b", "red"), ("c", "red"), ("d", "red")]);
        save(
            &file,
            &tags(&[("d", "blue"), ("a", "blue"), ("b", "red"), ("e", "red")]),
        )
        .unwrap();
        let wanted = tags(&[("a", "green"), ("b", "green"), ("c", "red"), ("d", "red")]);
        let stored = save_changes(&file, &base, &wanted).unwrap();
        let expected = tags(&[("a", "green"), ("b", "green"), ("d", "blue"), ("e", "red")]);
        assert_eq!(stored.tags, expected.tags);
        assert_eq!(load(&file).unwrap().0.tags, expected.tags);
    }

    #[test]
    fn windows_that_save_together_keep_all_changes() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("config.toml");
        fs::write(&file, COMMENTED).unwrap();
        let base = commented();
        std::thread::scope(|scope| {
            for index in 0..12 {
                let (file, base) = (&file, &base);
                scope.spawn(move || {
                    let mut wanted = base.clone();
                    wanted
                        .keys
                        .insert(format!("command-{index}"), vec![format!("F{}", index + 1)]);
                    save_changes(file, base, &wanted).unwrap();
                });
            }
        });
        let keys = toml::from_str::<Table>(&fs::read_to_string(&file).unwrap()).unwrap();
        let keys = keys["keys"].as_table().unwrap();
        assert!((0..12).all(|index| keys.contains_key(&format!("command-{index}"))));
    }

    #[test]
    fn a_file_that_changes_during_the_write_is_kept() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("config.toml");
        fs::write(&file, "old").unwrap();
        let written = store::write_if(&file, b"new", || {
            fs::write(&file, "by hand").unwrap();
            false
        });
        assert!(!written.unwrap());
        assert_eq!(fs::read_to_string(&file).unwrap(), "by hand");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        assert!(store::write_if(&file, b"new", || true).unwrap());
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
        let failed = store::write_if(&file, b"newer", || {
            fs::remove_file(&file).unwrap();
            fs::create_dir(&file).unwrap();
            true
        });
        assert!(matches!(failed, Err(Error::Io { .. })));
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn only_a_small_plain_file_is_read() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("config.toml");
        let refused = |reason: &str| {
            let problem = load(&file).unwrap_err().to_string();
            assert!(problem.ends_with(reason), "{problem}");
            let problem = save(&file, &changed()).unwrap_err().to_string();
            assert!(problem.ends_with(reason), "{problem}");
        };
        symlink("/dev/zero", &file).unwrap();
        refused("config.toml: not a file");
        fs::remove_file(&file).unwrap();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &file,
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
            0,
        )
        .unwrap();
        refused("config.toml: not a file");
        fs::remove_file(&file).unwrap();
        fs::File::create(&file).unwrap().set_len(5 << 20).unwrap();
        refused("config.toml is larger than 4 MiB");
        assert_eq!(fs::metadata(&file).unwrap().len(), 5 << 20);
    }

    #[test]
    fn saving_creates_folders_and_loads_back() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("a b/deep/config.toml");
        save(&file, &changed()).unwrap();
        assert_eq!(load(&file).unwrap(), (changed(), Vec::new()));
        save(&file, &Config::default()).unwrap();
        assert_eq!(load(&file).unwrap(), (Config::default(), Vec::new()));
        let names: Vec<_> = fs::read_dir(file.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["config.toml"]);
        let empty = folder.path().join("empty.toml");
        save(&empty, &Config::default()).unwrap();
        assert_eq!(fs::read(&empty).unwrap(), b"");
    }

    #[test]
    fn saving_follows_links_and_keeps_permissions() {
        let folder = tempdir().unwrap();
        let dotfiles = folder.path().join("dotfiles");
        let config = folder.path().join("config");
        fs::create_dir(&dotfiles).unwrap();
        fs::create_dir(&config).unwrap();
        let target = dotfiles.join("zestfiles.toml");
        fs::write(&target, COMMENTED).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
        symlink("../dotfiles/zestfiles.toml", config.join("inner.toml")).unwrap();
        let link = config.join("config.toml");
        symlink("inner.toml", &link).unwrap();

        save(&link, &changed()).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(
            fs::symlink_metadata(config.join("inner.toml"))
                .unwrap()
                .is_symlink()
        );
        let text = fs::read_to_string(&target).unwrap();
        assert!(text.starts_with("# zestfiles settings\n"));
        assert_eq!(parse(&text).0, changed());
        assert_eq!(
            fs::metadata(&target).unwrap().permissions().mode() & 0o777,
            0o640
        );

        let dangling = config.join("new.toml");
        symlink("../dotfiles/made/new.toml", &dangling).unwrap();
        save(&dangling, &changed()).unwrap();
        assert!(fs::symlink_metadata(&dangling).unwrap().is_symlink());
        assert_eq!(load(&dangling).unwrap().0, changed());
        assert!(dotfiles.join("made/new.toml").is_file());
    }

    #[test]
    fn link_loops_are_errors() {
        let folder = tempdir().unwrap();
        let link = folder.path().join("config.toml");
        symlink("config.toml", &link).unwrap();
        assert!(load(&link).is_err());
        assert!(save(&link, &changed()).is_err());
        assert!(write_atomic(&link, b"x").is_err());
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    }

    #[test]
    fn an_edit_during_the_write_is_kept() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("config.toml");
        fs::write(&file, "[view]\nzoom = 3\n").unwrap();
        let base = load(&file).unwrap().0;
        let mut wanted = base.clone();
        wanted.view.show_hidden = true;
        let mut edits = 1;
        let edit = |edits: &mut u32| {
            if *edits > 0 {
                *edits -= 1;
                let text = fs::read_to_string(&file).unwrap();
                fs::write(&file, format!("{text}# mine = {edits}\n")).unwrap();
            }
        };
        write(&file, Some(&base), &wanted, &mut || edit(&mut edits)).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("# mine = 0\n"), "{text}");
        assert!(load(&file).unwrap().0.view.show_hidden);

        let mut edits = u32::MAX;
        let base = load(&file).unwrap().0;
        let mut wanted = base.clone();
        wanted.view.show_hidden = false;
        let refused = write(&file, Some(&base), &wanted, &mut || edit(&mut edits));
        let problem = refused.unwrap_err().to_string();
        assert!(problem.ends_with("another program writes to it"));
        assert!(load(&file).unwrap().0.view.show_hidden);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_broken_file_is_never_overwritten() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("config.toml");
        for bytes in [&b"[view]\nmode = \n"[..], b"[view]\nmode = \"\xff\"\n"] {
            fs::write(&file, bytes).unwrap();
            let problem = load(&file).unwrap_err().to_string();
            assert!(problem.contains("config.toml: line 2: "), "{problem}");
            let error = save(&file, &changed()).unwrap_err().to_string();
            assert!(error.contains("was not changed: line 2: "), "{error}");
            assert_eq!(fs::read(&file).unwrap(), bytes);
        }
    }

    #[test]
    fn a_write_protected_file_is_kept() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        let folder = tempdir().unwrap();
        let file = folder.path().join("config.toml");
        fs::write(&file, COMMENTED).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
        assert!(save(&file, &changed()).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), COMMENTED);
        save(&file, &commented()).unwrap();

        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o555)).unwrap();
        let result = save(&file, &changed());
        fs::set_permissions(folder.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), COMMENTED);
    }

    #[test]
    fn saving_at_the_same_time_leaves_one_whole_file() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("config.toml");
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| save(&file, &changed()).unwrap());
            }
        });
        assert_eq!(load(&file).unwrap(), (changed(), Vec::new()));
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }
}
