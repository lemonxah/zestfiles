use iced::widget::svg::Handle;
use std::collections::HashMap;
use std::sync::LazyLock;

const SYMBOLS: &[(&str, &[u8])] = &[
    (
        "application-x-executable",
        include_bytes!("../../assets/symbols/app-window.svg"),
    ),
    ("audio", include_bytes!("../../assets/symbols/music.svg")),
    (
        "bookmark",
        include_bytes!("../../assets/symbols/bookmark.svg"),
    ),
    (
        "bookmark-new",
        include_bytes!("../../assets/symbols/bookmark-plus.svg"),
    ),
    (
        "calendar",
        include_bytes!("../../assets/symbols/calendar.svg"),
    ),
    ("camera", include_bytes!("../../assets/symbols/camera.svg")),
    ("check", include_bytes!("../../assets/symbols/check.svg")),
    (
        "chevron-down",
        include_bytes!("../../assets/symbols/chevron-down.svg"),
    ),
    (
        "chevron-left",
        include_bytes!("../../assets/symbols/chevron-left.svg"),
    ),
    (
        "chevron-right",
        include_bytes!("../../assets/symbols/chevron-right.svg"),
    ),
    (
        "chevron-up",
        include_bytes!("../../assets/symbols/chevron-up.svg"),
    ),
    (
        "chart-pie",
        include_bytes!("../../assets/symbols/chart-pie.svg"),
    ),
    ("clock", include_bytes!("../../assets/symbols/clock.svg")),
    ("code", include_bytes!("../../assets/symbols/file-code.svg")),
    (
        "computer",
        include_bytes!("../../assets/symbols/monitor.svg"),
    ),
    (
        "desktop",
        include_bytes!("../../assets/symbols/monitor.svg"),
    ),
    (
        "document-edit",
        include_bytes!("../../assets/symbols/pencil.svg"),
    ),
    (
        "document-new",
        include_bytes!("../../assets/symbols/file-plus.svg"),
    ),
    (
        "document-open",
        include_bytes!("../../assets/symbols/file-symlink.svg"),
    ),
    (
        "document-properties",
        include_bytes!("../../assets/symbols/info.svg"),
    ),
    (
        "document-save",
        include_bytes!("../../assets/symbols/save.svg"),
    ),
    (
        "documents",
        include_bytes!("../../assets/symbols/file-text.svg"),
    ),
    ("dot", include_bytes!("../../assets/symbols/dot.svg")),
    (
        "downloads",
        include_bytes!("../../assets/symbols/download.svg"),
    ),
    (
        "drive",
        include_bytes!("../../assets/symbols/hard-drive.svg"),
    ),
    (
        "drive-card",
        include_bytes!("../../assets/symbols/memory-stick.svg"),
    ),
    (
        "drive-optical",
        include_bytes!("../../assets/symbols/disc.svg"),
    ),
    (
        "drive-removable",
        include_bytes!("../../assets/symbols/usb.svg"),
    ),
    ("edit-copy", include_bytes!("../../assets/symbols/copy.svg")),
    (
        "edit-cut",
        include_bytes!("../../assets/symbols/scissors.svg"),
    ),
    (
        "edit-delete",
        include_bytes!("../../assets/symbols/trash.svg"),
    ),
    (
        "edit-find",
        include_bytes!("../../assets/symbols/search.svg"),
    ),
    (
        "edit-paste",
        include_bytes!("../../assets/symbols/clipboard-paste.svg"),
    ),
    (
        "edit-redo",
        include_bytes!("../../assets/symbols/redo-2.svg"),
    ),
    (
        "edit-select-all",
        include_bytes!("../../assets/symbols/square-dashed-mouse-pointer.svg"),
    ),
    (
        "edit-undo",
        include_bytes!("../../assets/symbols/undo-2.svg"),
    ),
    (
        "error",
        include_bytes!("../../assets/symbols/circle-alert.svg"),
    ),
    ("eye", include_bytes!("../../assets/symbols/eye.svg")),
    (
        "eye-off",
        include_bytes!("../../assets/symbols/eye-off.svg"),
    ),
    ("file", include_bytes!("../../assets/symbols/file.svg")),
    ("folder", include_bytes!("../../assets/symbols/folder.svg")),
    (
        "folder-new",
        include_bytes!("../../assets/symbols/folder-plus.svg"),
    ),
    (
        "folder-open",
        include_bytes!("../../assets/symbols/folder-open.svg"),
    ),
    (
        "folder-remote",
        include_bytes!("../../assets/symbols/folder-input.svg"),
    ),
    (
        "folder-tree",
        include_bytes!("../../assets/symbols/folder-tree.svg"),
    ),
    (
        "git-branch",
        include_bytes!("../../assets/symbols/git-branch.svg"),
    ),
    (
        "go-down",
        include_bytes!("../../assets/symbols/arrow-down.svg"),
    ),
    ("go-home", include_bytes!("../../assets/symbols/house.svg")),
    (
        "go-jump",
        include_bytes!("../../assets/symbols/corner-down-right.svg"),
    ),
    (
        "go-next",
        include_bytes!("../../assets/symbols/arrow-right.svg"),
    ),
    (
        "go-previous",
        include_bytes!("../../assets/symbols/arrow-left.svg"),
    ),
    ("go-up", include_bytes!("../../assets/symbols/arrow-up.svg")),
    ("hash", include_bytes!("../../assets/symbols/hash.svg")),
    ("image", include_bytes!("../../assets/symbols/image.svg")),
    (
        "information",
        include_bytes!("../../assets/symbols/info.svg"),
    ),
    (
        "insert-link",
        include_bytes!("../../assets/symbols/link.svg"),
    ),
    (
        "link-broken",
        include_bytes!("../../assets/symbols/unlink.svg"),
    ),
    (
        "loading",
        include_bytes!("../../assets/symbols/loader-circle.svg"),
    ),
    ("lock", include_bytes!("../../assets/symbols/lock.svg")),
    (
        "media-eject",
        include_bytes!("../../assets/symbols/eject.svg"),
    ),
    (
        "media-pause",
        include_bytes!("../../assets/symbols/pause.svg"),
    ),
    (
        "media-play",
        include_bytes!("../../assets/symbols/play.svg"),
    ),
    ("menu", include_bytes!("../../assets/symbols/menu.svg")),
    ("minus", include_bytes!("../../assets/symbols/minus.svg")),
    ("more", include_bytes!("../../assets/symbols/ellipsis.svg")),
    ("music", include_bytes!("../../assets/symbols/music.svg")),
    (
        "network",
        include_bytes!("../../assets/symbols/network.svg"),
    ),
    (
        "network-connect",
        include_bytes!("../../assets/symbols/plug.svg"),
    ),
    (
        "network-server",
        include_bytes!("../../assets/symbols/server.svg"),
    ),
    (
        "network-share",
        include_bytes!("../../assets/symbols/folder-symlink.svg"),
    ),
    (
        "package-x-generic",
        include_bytes!("../../assets/symbols/file-archive.svg"),
    ),
    (
        "phone",
        include_bytes!("../../assets/symbols/smartphone.svg"),
    ),
    ("pictures", include_bytes!("../../assets/symbols/image.svg")),
    ("plus", include_bytes!("../../assets/symbols/plus.svg")),
    (
        "preferences-actions",
        include_bytes!("../../assets/symbols/wrench.svg"),
    ),
    (
        "preferences-appearance",
        include_bytes!("../../assets/symbols/palette.svg"),
    ),
    (
        "preferences-behaviour",
        include_bytes!("../../assets/symbols/sliders-horizontal.svg"),
    ),
    (
        "preferences-desktop-wallpaper",
        include_bytes!("../../assets/symbols/wallpaper.svg"),
    ),
    (
        "preferences-keyboard",
        include_bytes!("../../assets/symbols/keyboard.svg"),
    ),
    (
        "preferences-system",
        include_bytes!("../../assets/symbols/settings.svg"),
    ),
    (
        "preferences-toolbar",
        include_bytes!("../../assets/symbols/panel-top.svg"),
    ),
    ("public", include_bytes!("../../assets/symbols/users.svg")),
    ("shield", include_bytes!("../../assets/symbols/shield.svg")),
    ("star", include_bytes!("../../assets/symbols/star.svg")),
    (
        "success",
        include_bytes!("../../assets/symbols/circle-check.svg"),
    ),
    (
        "system-run",
        include_bytes!("../../assets/symbols/play.svg"),
    ),
    (
        "tab-new",
        include_bytes!("../../assets/symbols/square-plus.svg"),
    ),
    ("tag", include_bytes!("../../assets/symbols/tag.svg")),
    (
        "compare",
        include_bytes!("../../assets/symbols/columns-2.svg"),
    ),
    (
        "duplicates",
        include_bytes!("../../assets/symbols/file-stack.svg"),
    ),
    (
        "templates",
        include_bytes!("../../assets/symbols/file-stack.svg"),
    ),
    (
        "text-x-generic",
        include_bytes!("../../assets/symbols/file-text.svg"),
    ),
    (
        "unlock",
        include_bytes!("../../assets/symbols/lock-open.svg"),
    ),
    ("user", include_bytes!("../../assets/symbols/user.svg")),
    (
        "user-trash",
        include_bytes!("../../assets/symbols/trash-2.svg"),
    ),
    (
        "user-trash-empty",
        include_bytes!("../../assets/symbols/trash-empty.svg"),
    ),
    ("users", include_bytes!("../../assets/symbols/users.svg")),
    (
        "utilities-terminal",
        include_bytes!("../../assets/symbols/terminal.svg"),
    ),
    ("video", include_bytes!("../../assets/symbols/film.svg")),
    ("videos", include_bytes!("../../assets/symbols/film.svg")),
    (
        "view-compact",
        include_bytes!("../../assets/symbols/columns-3.svg"),
    ),
    (
        "view-filter",
        include_bytes!("../../assets/symbols/funnel.svg"),
    ),
    (
        "view-grid",
        include_bytes!("../../assets/symbols/layout-grid.svg"),
    ),
    ("view-list", include_bytes!("../../assets/symbols/list.svg")),
    (
        "view-fullscreen",
        include_bytes!("../../assets/symbols/maximize.svg"),
    ),
    (
        "view-preview",
        include_bytes!("../../assets/symbols/panel-right.svg"),
    ),
    (
        "view-refresh",
        include_bytes!("../../assets/symbols/rotate-cw.svg"),
    ),
    (
        "view-sidebar",
        include_bytes!("../../assets/symbols/panel-left.svg"),
    ),
    (
        "view-sort-ascending",
        include_bytes!("../../assets/symbols/arrow-up-narrow-wide.svg"),
    ),
    (
        "view-sort-descending",
        include_bytes!("../../assets/symbols/arrow-down-wide-narrow.svg"),
    ),
    (
        "view-split-left-right",
        include_bytes!("../../assets/symbols/columns-2.svg"),
    ),
    (
        "warning",
        include_bytes!("../../assets/symbols/triangle-alert.svg"),
    ),
    ("window-close", include_bytes!("../../assets/symbols/x.svg")),
    (
        "window-new",
        include_bytes!("../../assets/symbols/app-window.svg"),
    ),
    (
        "zoom-in",
        include_bytes!("../../assets/symbols/zoom-in.svg"),
    ),
    (
        "zoom-out",
        include_bytes!("../../assets/symbols/zoom-out.svg"),
    ),
];

static HANDLES: LazyLock<HashMap<&str, Handle>> = LazyLock::new(|| {
    SYMBOLS
        .iter()
        .map(|(name, contents)| (*name, Handle::from_memory(*contents)))
        .collect()
});

pub fn find(name: &str) -> Option<Handle> {
    HANDLES.get(name).cloned()
}

pub fn names() -> impl Iterator<Item = &'static str> {
    SYMBOLS.iter().map(|(name, _)| *name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::menus::command_icon;
    use zestfiles_core::keymap::Command;

    #[test]
    fn every_command_icon_has_a_symbol() {
        for command in Command::ALL {
            let icon = command_icon(*command);
            assert!(icon.is_empty() || find(icon).is_some(), "{icon} is missing");
        }
    }

    #[test]
    fn names_are_unique() {
        let mut all: Vec<_> = names().collect();
        let count = all.len();
        all.dedup();
        assert_eq!(all.len(), count);
    }

    #[test]
    fn an_unknown_name_has_no_symbol() {
        assert!(find("no-such-symbol").is_none());
    }
}
