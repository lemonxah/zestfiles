use crate::app::message::{DropZone, PaneId};
use iced::widget::Id;
use std::fmt::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use zestfiles_core::config::Column;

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

pub fn grip(pane: PaneId, column: Column) -> Id {
    Id::from(format!("grip:{pane}:{column:?}"))
}

pub fn mark(name: &str, path: &Path) -> Id {
    Id::from(hex(&format!("mark:{name}:"), path))
}

pub fn dialog() -> Id {
    Id::new("dialog")
}

pub fn dialog_secret() -> Id {
    Id::new("dialog-secret")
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
    })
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
