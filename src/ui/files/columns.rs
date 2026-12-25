use crate::app::App;
use crate::app::pane::Pane;
use crate::ui::files::names::{plain, short_path};
use iced::alignment::Horizontal;
use std::path::Path;
use std::time::SystemTime;
use zestfiles_core::config::{Column, ColumnWidth, Config};
use zestfiles_core::{Entry, Kind, format, mime, properties, vcs};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub column: Column,
    pub width: f32,
}

pub fn least_name(config: &Config, icon: f32) -> f32 {
    icon + config.appearance.font_size * 10.0
}

pub fn slots(config: &Config, icon: f32, room: f32) -> Vec<Slot> {
    let mut chosen: Vec<ColumnWidth> = config.view.columns.clone();
    if chosen.iter().all(|entry| entry.column != Column::Name) {
        chosen.insert(0, Column::Name.into());
    }
    let others = |chosen: &[ColumnWidth]| -> f32 {
        chosen
            .iter()
            .filter(|entry| entry.column != Column::Name)
            .map(|entry| entry.width)
            .sum()
    };
    let least = least_name(config, icon);
    while others(&chosen) + least > room
        && let Some(last) = chosen
            .iter()
            .rposition(|entry| entry.column != Column::Name)
    {
        chosen.remove(last);
    }
    let name = (room - others(&chosen)).max(1.0);
    chosen
        .into_iter()
        .map(|entry| Slot {
            column: entry.column,
            width: if entry.column == Column::Name {
                name
            } else {
                entry.width
            },
        })
        .collect()
}

pub fn git_status(app: &App, pane: &Pane, entry: &Entry) -> Option<vcs::Status> {
    if !app.config.view.git_status {
        return None;
    }
    pane.repository.as_ref()?.statuses.get(&entry.path).copied()
}

pub fn git_text(status: vcs::Status) -> &'static str {
    match status {
        vcs::Status::Ignored => "Ignored",
        vcs::Status::Untracked => "Untracked",
        vcs::Status::Added => "Added",
        vcs::Status::Modified => "Modified",
        vcs::Status::Deleted => "Deleted",
        vcs::Status::Conflicted => "Conflict",
    }
}

pub fn value(app: &App, pane: &Pane, entry: &Entry, column: Column, now: SystemTime) -> String {
    let view = &app.config.view;
    let date = |time: Option<SystemTime>| {
        time.map(|time| format::date(time, &view.date_style, now))
            .unwrap_or_default()
    };
    let path = |path: Option<&Path>| {
        path.map(|path| short_path(path, &app.env.home))
            .unwrap_or_default()
    };
    match column {
        Column::Name => entry.name.clone(),
        Column::Size => match entry.kind {
            Kind::Directory => pane
                .counts
                .get(&entry.path)
                .filter(|_| view.folder_counts)
                .map(|count| format::count(*count, "item", "items"))
                .unwrap_or_default(),
            Kind::File => format::size(entry.size, view.units),
            _ => String::new(),
        },
        Column::Modified => date(entry.modified),
        Column::Created => date(entry.created),
        Column::Accessed => date(entry.accessed),
        Column::Type => match entry.kind {
            Kind::BrokenLink => "Broken link".into(),
            _ => mime::description(&entry.mime),
        },
        Column::Extension if entry.is_dir() => String::new(),
        Column::Extension => plain(entry.extension().unwrap_or_default()).into_owned(),
        Column::Owner => properties::user_name(entry.uid),
        Column::Group => properties::group_name(entry.gid),
        Column::Permissions => format::permissions(entry.mode),
        Column::LinkTarget => path(entry.link_target.as_deref()),
        Column::Location => match pane.trashed.get(&entry.path) {
            Some(item) => path(item.original.parent()),
            None => path(entry.path.parent()),
        },
        Column::GitStatus => git_status(app, pane, entry)
            .map(|status| git_text(status).to_string())
            .unwrap_or_default(),
    }
}

pub fn align(column: Column) -> Horizontal {
    match column {
        Column::Size => Horizontal::Right,
        _ => Horizontal::Left,
    }
}
