use crate::app::message::{DropZone, PaneId};
use iced::widget::Id;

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
