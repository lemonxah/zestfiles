use super::frame::{frame, is_narrow, list_height, title_letters, unit};
use super::pieces::{choice_button, list};
use super::shorten::{brief, shortened};
use crate::app::App;
use crate::app::dialog::{DialogMessage, list_row};
use crate::app::message::Message;
use crate::app::versions::{Versions, VersionsMessage};
use crate::ui::files::names::short_path;
use crate::ui::kit::{self, Element, GAP, Look, SMALL, nothing};
use iced::alignment::Horizontal;
use iced::widget::{Column, container, row};
use iced::{Alignment, Length};
use std::time::SystemTime;
use zestfiles_core::entry::display_name;
use zestfiles_core::format::{self, count};
use zestfiles_core::versions::Version;

const WIDTH: f32 = 520.0;
const ROWS: usize = 8;
const DATE: Length = Length::FillPortion(2);
const PLACE: Length = Length::FillPortion(3);
const SIZE: f32 = 6.0;

fn say(message: VersionsMessage) -> Message {
    Message::Dialog(DialogMessage::Versions(message))
}

fn second<'a>(app: &App, cell: Element<'a>) -> Element<'a> {
    if is_narrow(app, WIDTH) {
        nothing()
    } else {
        container(cell).width(DATE).into()
    }
}

fn version<'a>(app: &App, state: &Versions, at: usize, version: &Version) -> Element<'a> {
    let style = app.style;
    let view = &app.config.view;
    let selected = state.selected == at;
    let (text, muted) = if selected {
        (style.selection_text, style.selection_text)
    } else {
        (style.text, style.muted)
    };
    let date = |time| format::date(time, &view.date_style, SystemTime::now());
    let cell = |content: String, colour, width: Length| {
        shortened(style, &content, style.size, colour, width)
    };
    let place = |cell| second(app, cell);
    let folder = brief(&short_path(&version.snapshot, &app.env.home), 80);
    let content = if state.folder {
        row![
            cell(date(version.made), text, DATE),
            cell(folder, muted, PLACE),
        ]
    } else {
        row![
            cell(date(version.modified), text, DATE),
            place(cell(date(version.made), muted, Length::Fill)),
            container(kit::label(style, format::size(version.size, view.units)).color(muted))
                .width(style.size * SIZE)
                .align_x(Horizontal::Right),
        ]
    };
    choice_button(
        style,
        content.spacing(GAP).align_y(Alignment::Center),
        selected,
        list_row(style.size),
        Some(say(VersionsMessage::Select(at))),
    )
    .pointer_only()
    .into()
}

fn notes(state: &Versions) -> (String, String) {
    let found = match &state.found {
        None => return ("Looking for snapshots".into(), String::new()),
        Some(Err(problem)) => return (problem.clone(), String::new()),
        Some(Ok(found)) => found,
    };
    let snapshots = count(found.snapshots, "snapshot", "snapshots");
    let empty = if !found.supported {
        "Older versions are found only on btrfs drives".into()
    } else if found.snapshots == 0 {
        "There are no snapshots of this folder".into()
    } else {
        format!("{snapshots} without another version")
    };
    let closed = if found.closed > 0 {
        let folders = count(found.closed, "folder", "folders");
        format!(". {folders} cannot be read with your rights")
    } else {
        String::new()
    };
    let below = match found.versions.len() {
        0 => closed.trim_start_matches(". ").to_string(),
        versions => {
            let versions = count(versions, "version", "versions");
            format!("{versions} in {snapshots}{closed}")
        }
    };
    (empty, below)
}

pub fn view<'a>(app: &'a App, state: &'a Versions) -> Element<'a> {
    let style = app.style;
    let head = |text: &'static str, width: Length| {
        container(kit::small(style, text)).width(width).clip(true)
    };
    let place = |cell| second(app, cell);
    let titles = if state.folder {
        row![head("Taken", DATE), head("Snapshot", PLACE)]
    } else {
        row![
            head("Changed", DATE),
            place(head("Snapshot", Length::Fill).into()),
            head("Size", Length::Fixed(style.size * SIZE)).align_x(Horizontal::Right),
        ]
    };
    let (empty, below) = notes(state);
    let versions = state.list();
    let rows: Vec<Element<'a>> = if versions.is_empty() {
        vec![
            container(kit::wrapped(style, empty).color(style.muted))
                .padding(GAP)
                .into(),
        ]
    } else {
        versions
            .iter()
            .enumerate()
            .map(|(at, found)| version(app, state, at, found))
            .collect()
    };
    let height = list_height(app, style.size * 5.0 + 60.0, ROWS);
    let ready = state.chosen().is_some();
    let name = brief(&display_name(&state.path), title_letters(app) / 2);
    frame(format!("Older versions of “{name}”"), WIDTH * unit(style))
        .part(titles.spacing(GAP).padding([0.0, GAP + 4.0]))
        .close_part(list(
            style,
            Column::with_children(rows).width(Length::Fill),
            height,
        ))
        .part(
            container(
                kit::wrapped(style, below)
                    .size(style.size * SMALL)
                    .color(style.muted),
            )
            .height(style.size * SMALL * 1.3 * 3.0),
        )
        .button(
            app,
            "Show in folder",
            Look::Outlined,
            ready.then(|| say(VersionsMessage::Show)),
        )
        .button(
            app,
            "Open",
            Look::Outlined,
            ready.then(|| say(VersionsMessage::Open)),
        )
        .cancel(app)
        .submit(app, "Restore", state.can_restore())
        .view(app)
}
