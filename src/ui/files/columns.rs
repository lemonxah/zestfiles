use crate::app::App;
use crate::app::columns::USUAL_SIZE;
use crate::app::pane::Pane;
use crate::ui::files::names::{plain, short_path};
use crate::ui::space;
use iced::alignment::Horizontal;
use std::path::Path;
use std::time::SystemTime;
use zestfiles_core::config::{Column, ColumnWidth, Config, FolderSizes};
use zestfiles_core::preview::media::clock;
use zestfiles_core::{Entry, Kind, format, mime, properties, vcs};

const ROOMY: f32 = 14.0;
const SIZES: f32 = 14.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    pub column: Column,
    pub width: f32,
}

pub fn least_name(config: &Config, icon: f32) -> f32 {
    icon + config.appearance.font_size * 10.0
}

pub fn slots(config: &Config, pane: &Pane, room: f32) -> Vec<Slot> {
    let mut chosen: Vec<ColumnWidth> = pane.columns(config).to_vec();
    if pane.shows_map() {
        let width = (config.appearance.font_size * SIZES)
            .min(room * 0.5)
            .round();
        return vec![
            Slot {
                column: Column::Name,
                width: (room - width).max(1.0),
            },
            Slot {
                column: Column::Size,
                width,
            },
        ];
    }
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
    let least = least_name(config, pane.zoom as f32);
    while others(&chosen) + least > room
        && let Some(last) = chosen
            .iter()
            .rposition(|entry| entry.column != Column::Name)
    {
        chosen.remove(last);
    }
    let larger = (config.appearance.font_size / USUAL_SIZE).max(1.0);
    let is_usual = |entry: &ColumnWidth| {
        entry.column != Column::Name && entry.width == entry.column.default_width()
    };
    let usual: f32 = chosen
        .iter()
        .filter(|entry| is_usual(entry))
        .map(|entry| entry.width)
        .sum();
    let spare = room - others(&chosen) - pane.zoom as f32 - config.appearance.font_size * ROOMY;
    let grown = (1.0 + spare / usual.max(1.0)).clamp(1.0, larger);
    for entry in &mut chosen {
        if is_usual(entry) {
            entry.width = (entry.width * grown).round();
        }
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
    let statuses = &pane.repository.as_ref()?.statuses;
    if let Some(status) = statuses.get(&entry.path) {
        return Some(*status);
    }
    entry
        .path
        .ancestors()
        .skip(1)
        .take_while(|folder| pane.is_open(folder))
        .find_map(|folder| statuses.get(folder))
        .copied()
        .filter(|status| matches!(status, vcs::Status::Untracked | vcs::Status::Ignored))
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
            _ if pane.shows_map() => space::taken(app, pane, entry),
            Kind::Directory => folder_size(app, pane, entry).unwrap_or_default(),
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
        Column::Deleted => date(pane.trashed.get(&entry.path).and_then(|item| item.deleted)),
        column => pane
            .known
            .media(&entry.path)
            .and_then(|media| match column {
                Column::Dimensions => media
                    .size
                    .map(|(width, height)| format!("{width} × {height}")),
                Column::Duration => media.duration.map(clock),
                Column::Taken => Some(date(media.taken)),
                Column::Artist => media.artist.clone(),
                Column::Title => media.title.clone(),
                Column::Album => media.album.clone(),
                _ => None,
            })
            .unwrap_or_default(),
    }
}

pub fn folder_size(app: &App, pane: &Pane, folder: &Entry) -> Option<String> {
    if pane.shows_map() {
        return Some(space::taken(app, pane, folder)).filter(|text| !text.is_empty());
    }
    let view = &app.config.view;
    match view.folder_sizes {
        FolderSizes::Off => None,
        FolderSizes::Items => pane
            .counts
            .get(&folder.path)
            .map(|count| format::count(*count, "item", "items")),
        FolderSizes::Size if pane.known.is_measuring(&folder.path) => Some("…".into()),
        FolderSizes::Size => pane
            .known
            .size(&folder.path)
            .map(|size| format::size(size, view.units)),
    }
}

pub fn align(column: Column) -> Horizontal {
    match column {
        Column::Size | Column::Dimensions | Column::Duration => Horizontal::Right,
        _ => Horizontal::Left,
    }
}
