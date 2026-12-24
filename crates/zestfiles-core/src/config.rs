use crate::Result;
use crate::actions::Action;
use crate::format::{DateStyle, Units};
use crate::network::Server;
use crate::view::{GroupKey, Sort, SortKey};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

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
}

impl Column {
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartIn {
    #[default]
    Home,
    LastSession,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Executables {
    #[default]
    Ask,
    Run,
    Open,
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
    pub executables: Executables,
    pub terminal: String,
    pub remember_folders: bool,
    pub middle_click_opens_tab: bool,
    pub open_extracted: bool,
    pub ask_on_drop: bool,
    pub notify_after_seconds: u64,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            start_in: StartIn::Home,
            single_click: false,
            confirm_trash: false,
            confirm_delete: true,
            executables: Executables::Ask,
            terminal: "auto".into(),
            remember_folders: true,
            middle_click_opens_tab: true,
            open_extracted: false,
            ask_on_drop: false,
            notify_after_seconds: 10,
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
    pub thumbnails: bool,
    pub remote_thumbnails: bool,
    pub thumbnail_limit_mb: u64,
    pub git_status: bool,
    pub folder_counts: bool,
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
            columns: [
                (Column::Name, 360.0),
                (Column::Size, 100.0),
                (Column::Type, 170.0),
                (Column::Modified, 170.0),
            ]
            .map(|(column, width)| ColumnWidth { column, width })
            .to_vec(),
            thumbnails: true,
            remote_thumbnails: false,
            thumbnail_limit_mb: 200,
            git_status: true,
            folder_counts: true,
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
}

pub fn file() -> PathBuf {
    crate::places::config_dir().join("zestfiles/config.toml")
}

pub fn parse(text: &str) -> (Config, Vec<String>) {
    let _ = text;
    todo!()
}

pub fn load(file: &Path) -> Result<(Config, Vec<String>)> {
    let _ = file;
    todo!()
}

pub fn save(file: &Path, config: &Config) -> Result<()> {
    let _ = (file, config);
    todo!()
}
