use crate::app::message::{DropZone, PaneId};
use iced::widget::Id;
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

pub fn dialog() -> Id {
    Id::new("dialog")
}

pub fn dialog_secret() -> Id {
    Id::new("dialog-secret")
}

pub fn zone(zone: &DropZone) -> Id {
    use std::fmt::Write;
    use std::os::unix::ffi::OsStrExt;
    Id::from(match zone {
        DropZone::Pane(pane) => format!("zone:pane:{pane}"),
        DropZone::Folder(path) => path.as_os_str().as_bytes().iter().fold(
            String::from("zone:folder:"),
            |mut text, byte| {
                let _ = write!(text, "{byte:02x}");
                text
            },
        ),
        DropZone::Trash => "zone:trash".into(),
        DropZone::Tab(index) => format!("zone:tab:{index}"),
        DropZone::Bookmarks => "zone:bookmarks".into(),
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
