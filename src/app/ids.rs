use crate::app::message::{DropZone, PaneId};
use iced::widget::Id;
use std::fmt::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use zestfiles_core::config::Column;
use zestfiles_core::keymap::Command;

pub fn files(pane: PaneId) -> Id {
    Id::from(format!("files:{pane}"))
}

pub fn location(pane: PaneId) -> Id {
    Id::from(format!("location:{pane}"))
}

pub fn search(pane: PaneId) -> Id {
    Id::from(format!("search:{pane}"))
}

pub fn filter(pane: PaneId) -> Id {
    Id::from(format!("filter:{pane}"))
}

pub fn rename(pane: PaneId) -> Id {
    Id::from(format!("rename:{pane}"))
}

pub fn band(pane: PaneId) -> Id {
    Id::from(format!("band:{pane}"))
}

pub fn landing(pane: PaneId) -> Id {
    Id::from(format!("landing:{pane}"))
}

pub fn sort_arrow(pane: PaneId) -> Id {
    Id::from(format!("sort-arrow:{pane}"))
}

pub fn column(pane: PaneId, column: Column) -> Id {
    Id::from(format!("column:{pane}:{column:?}"))
}

pub fn column_button(pane: PaneId, column: Column) -> Id {
    Id::from(format!("column-button:{pane}:{column:?}"))
}

pub fn grip(pane: PaneId, column: Column) -> Id {
    Id::from(format!("grip:{pane}:{column:?}"))
}

pub fn mark(name: &str, path: &Path) -> Id {
    Id::from(hex(&format!("mark:{name}:"), path))
}

pub fn quick_look() -> Id {
    Id::new("quick-look")
}

pub fn quick_look_picture() -> Id {
    Id::new("quick-look:picture")
}

pub fn quick_look_content() -> Id {
    Id::new("quick-look:content")
}

pub fn quick_look_details() -> Id {
    Id::new("quick-look:details")
}

pub fn quick_look_place() -> Id {
    Id::new("quick-look:place")
}

pub fn folder_icon(name: &str) -> Id {
    Id::from(format!("folder-icon:{name}"))
}

pub fn dialog() -> Id {
    Id::new("dialog")
}

pub fn dialog_secret() -> Id {
    Id::new("dialog-secret")
}

pub fn dialog_repeat() -> Id {
    Id::new("dialog-repeat")
}

pub fn dialog_show() -> Id {
    Id::new("dialog-show")
}

pub fn dialog_show_repeat() -> Id {
    Id::new("dialog-show-repeat")
}

pub fn dialog_layer() -> Id {
    Id::new("dialog-layer")
}

pub fn dialog_frame() -> Id {
    Id::new("dialog-frame")
}

pub fn dialog_body() -> Id {
    Id::new("dialog-body")
}

pub fn dialog_list() -> Id {
    Id::new("dialog-list")
}

pub fn dialog_part(name: &'static str) -> Id {
    Id::from(format!("dialog:{name}"))
}

pub fn chooser(name: &str) -> Id {
    Id::from(format!("chooser:{name}"))
}

pub fn nothing() -> Id {
    Id::new("nothing")
}

pub fn setting(name: &str) -> Id {
    Id::from(format!("setting:{name}"))
}

pub fn zone(zone: &DropZone) -> Id {
    Id::from(match zone {
        DropZone::Pane(pane) => format!("zone:pane:{pane}"),
        DropZone::Folder(path) => hex("zone:folder:", path),
        DropZone::Trash => "zone:trash".into(),
        DropZone::Tab(index) => format!("zone:tab:{index}"),
        DropZone::Bookmarks => "zone:bookmarks".into(),
        DropZone::BookmarkRow(index) => format!("zone:bookmark:{index}"),
        DropZone::BookmarkGap(index) => format!("zone:gap:{index}"),
    })
}

pub fn tool(command: Command) -> Id {
    Id::from(format!("tool:{}", command.name()))
}

pub fn main_menu() -> Id {
    Id::new("tool:main-menu")
}

pub fn more_tools() -> Id {
    Id::new("tool:more")
}

pub fn path_bar() -> Id {
    Id::new("path-bar")
}

pub fn hidden_folders() -> Id {
    Id::new("hidden-folders")
}

pub fn branch() -> Id {
    Id::new("branch")
}

pub fn completions() -> Id {
    Id::new("completions")
}

pub fn new_tab() -> Id {
    Id::new("new-tab")
}

pub fn close_tab(index: usize) -> Id {
    Id::from(format!("close-tab:{index}"))
}

pub fn map(pane: PaneId) -> Id {
    Id::from(format!("map:{pane}"))
}

pub fn duplicates(pane: PaneId) -> Id {
    Id::from(format!("duplicates:{pane}"))
}

pub fn comparison() -> Id {
    Id::new("comparison")
}

pub fn close_search(pane: PaneId) -> Id {
    Id::from(format!("close-search:{pane}"))
}

pub fn close_filter(pane: PaneId) -> Id {
    Id::from(format!("close-filter:{pane}"))
}

pub fn least_size(pane: PaneId) -> Id {
    Id::from(format!("least-size:{pane}"))
}

pub fn most_size(pane: PaneId) -> Id {
    Id::from(format!("most-size:{pane}"))
}

pub fn kind(pane: PaneId) -> Id {
    Id::from(format!("kind:{pane}"))
}

pub fn changed(pane: PaneId) -> Id {
    Id::from(format!("changed:{pane}"))
}

fn hex(start: &str, path: &Path) -> String {
    path.as_os_str()
        .as_bytes()
        .iter()
        .fold(String::from(start), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

pub fn full_name() -> Id {
    Id::new("full-name")
}

pub fn inside(folder: &std::path::Path) -> Id {
    Id::from(format!("inside:{folder:?}"))
}

pub fn arrow(pane: PaneId, folder: &std::path::Path) -> Id {
    Id::from(format!("arrow:{pane}:{folder:?}"))
}

pub fn scope(pane: PaneId) -> Id {
    Id::from(format!("scope:{pane}"))
}

pub fn save_search(pane: PaneId) -> Id {
    Id::from(format!("save-search:{pane}"))
}

pub fn file_name(pane: PaneId) -> Id {
    Id::from(format!("file-name:{pane}"))
}

pub fn endings(pane: PaneId) -> Id {
    Id::from(format!("endings:{pane}"))
}

pub fn first_date(pane: PaneId) -> Id {
    Id::from(format!("first-date:{pane}"))
}

pub fn last_date(pane: PaneId) -> Id {
    Id::from(format!("last-date:{pane}"))
}
