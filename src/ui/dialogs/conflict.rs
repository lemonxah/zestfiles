use super::frame::{frame, is_narrow, labelled, problem_maybe, title_letters, unit};
use super::pieces::entry_picture;
use super::shorten::{brief, shortened};
use crate::app::App;
use crate::app::dialog::{DialogMessage, conflict_name};
use crate::app::ids;
use crate::app::message::{JobId, Message};
use crate::ui::kit::{self, Element, GAP, Look, nothing};
use iced::widget::{column, container, row};
use iced::{Alignment, Length};
use std::cmp::Ordering;
use std::path::Path;
use std::time::SystemTime;
use zestfiles_core::Entry;
use zestfiles_core::entry::display_name;
use zestfiles_core::format;
use zestfiles_core::ops::{Conflict, OnFailure, Resolution};

const WIDTH: f32 = 580.0;

fn kind(entry: &Entry) -> &'static str {
    if entry.is_dir() { "folder" } else { "file" }
}

fn folder_name(app: &App, path: &Path) -> String {
    path.parent().map_or_else(String::new, |folder| {
        let title = zestfiles_core::nav::Location::Path(folder.to_path_buf()).title(&app.env.home);
        brief(&title, 28)
    })
}

fn size_line(app: &App, entry: &Entry, other: &Entry) -> String {
    if entry.is_dir() {
        return if entry.is_symlink() {
            "Link to a folder".into()
        } else {
            "Folder".into()
        };
    }
    let size = format::size(entry.size, app.config.view.units);
    let size = if entry.is_symlink() {
        format!("Link, {size}")
    } else {
        size
    };
    if other.is_dir() {
        return size;
    }
    match entry.size.cmp(&other.size) {
        Ordering::Greater => format!("{size}, larger"),
        Ordering::Equal => format!("{size}, same size"),
        Ordering::Less => size,
    }
}

fn date_line(app: &App, entry: &Entry, other: &Entry) -> String {
    let Some(modified) = entry.modified else {
        return "Unknown date".into();
    };
    let date = format::date(modified, &app.config.view.date_style, SystemTime::now());
    match other.modified.map(|other| modified.cmp(&other)) {
        Some(Ordering::Greater) => format!("{date}, newer"),
        Some(Ordering::Equal) => format!("{date}, same date"),
        _ => date,
    }
}

fn card<'a>(app: &App, title: String, entry: &Entry, other: &Entry, narrow: bool) -> Element<'a> {
    let style = app.style;
    let picture = entry_picture(app, entry, (style.size * 3.4).round());
    let lines = column![
        kit::small(style, title).wrapping(iced::widget::text::Wrapping::WordOrGlyph),
        kit::wrapped(style, size_line(app, entry, other)),
        kit::wrapped(style, date_line(app, entry, other)),
    ]
    .width(Length::Fill)
    .spacing(4);
    let content: Element<'a> = if narrow {
        column![picture, lines].spacing(GAP).into()
    } else {
        row![picture, lines]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
    };
    container(content)
        .padding(12)
        .width(Length::Fill)
        .style(move |_| kit::rounded(style.surface, style.radius))
        .into()
}

fn resolve(resolution: Resolution) -> Option<Message> {
    Some(Message::Dialog(DialogMessage::Resolve(resolution)))
}

pub fn view<'a>(
    app: &'a App,
    job: JobId,
    conflict: &'a Conflict,
    name: &'a str,
    for_all: bool,
) -> Element<'a> {
    let style = app.style;
    let (source, target) = (&conflict.source, &conflict.target);
    let merge = app.can_merge(job, conflict);
    let again = app.may_ask_again(job, conflict);
    let naming = conflict_name(conflict, name);
    let renamed = !matches!(naming, Ok(None));
    let narrow = is_narrow(app, 460.0);

    let cards = row![
        card(
            app,
            format!(
                "New {}, from {}",
                kind(source),
                folder_name(app, &source.path)
            ),
            source,
            target,
            narrow
        ),
        card(
            app,
            format!(
                "Existing {}, in {}",
                kind(target),
                folder_name(app, &target.path)
            ),
            target,
            source,
            narrow
        ),
    ]
    .spacing(GAP);

    let input = kit::input(
        style,
        ids::dialog_part("name"),
        &conflict.suggested_name,
        name,
        |text| Message::Dialog(DialogMessage::Text(text)),
    );
    let all = if again {
        kit::check(style, "Do this for all", for_all && !renamed, |all| {
            Message::Dialog(DialogMessage::ForAll(all))
        })
    } else {
        nothing()
    };
    let keep = match &naming {
        Ok(None) => resolve(Resolution::KeepBoth),
        Ok(Some(_)) => Some(Message::Dialog(DialogMessage::Submit)),
        Err(_) => None,
    };
    let keep_label = if renamed { "Rename" } else { "Keep both" };
    let keep_look = if merge && !renamed {
        Look::Outlined
    } else {
        Look::Primary
    };
    let merge_look = if renamed {
        Look::Outlined
    } else {
        Look::Primary
    };
    let leaves = !source.is_dir() && !target.is_dir();
    let loss = match (merge, target.is_dir(), conflict.kept) {
        (true, _, true) => {
            "Merge adds to the existing folder. Replace moves it to the trash, and Undo brings it back."
        }
        (true, _, false) => {
            "Merge adds to the existing folder. Replace removes it first, and Undo does not bring it back."
        }
        (false, true, true) => {
            "Replace moves the existing folder and everything in it to the trash. Undo brings it back."
        }
        (false, true, false) => {
            "Replace removes the existing folder and everything in it. Undo does not bring it back."
        }
        (false, false, true) => {
            "Replace moves the existing item to the trash. Undo brings it back."
        }
        (false, false, false) => "Undo does not bring back what is replaced.",
    };
    let note = if conflict.own {
        format!("The existing item was put there by this task. {loss}")
    } else {
        loss.into()
    };

    let dialog = frame(
        format!(
            "“{}” already exists",
            brief(&target.name, title_letters(app))
        ),
        WIDTH * unit(style),
    )
    .part(cards)
    .part(labelled(
        style,
        if merge {
            "Name to keep both or rename"
        } else {
            "Name for the new item"
        },
        input,
    ))
    .close_part_maybe(problem_maybe(
        style,
        naming.as_ref().err().map(String::as_str),
    ))
    .part(kit::small(style, note).wrapping(iced::widget::text::Wrapping::WordOrGlyph))
    .part_maybe(again.then_some(all))
    .cancel(app)
    .button(app, "Skip", Look::Outlined, resolve(Resolution::Skip));
    if merge {
        dialog
            .button(app, keep_label, keep_look, keep)
            .button(
                app,
                "Replace",
                Look::Outlined,
                resolve(Resolution::Overwrite),
            )
            .button(
                app,
                "Merge newer",
                Look::Outlined,
                resolve(Resolution::OverwriteOlder),
            )
            .button(app, "Merge", merge_look, resolve(Resolution::Merge))
            .view(app)
    } else {
        dialog
            .button_maybe(
                app,
                again && leaves,
                "Replace older",
                Look::Outlined,
                for_all
                    .then(|| resolve(Resolution::OverwriteOlder))
                    .flatten(),
            )
            .button(
                app,
                "Replace",
                Look::Outlined,
                resolve(Resolution::Overwrite),
            )
            .button(app, keep_label, keep_look, keep)
            .view(app)
    }
}

fn reason(path: &Path, text: &str) -> String {
    let rest = text
        .strip_prefix(&format!("{}: ", path.display()))
        .unwrap_or(text);
    let mut letters = rest.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

pub fn failure<'a>(app: &'a App, job: JobId, path: &'a Path, text: &'a str) -> Element<'a> {
    let style = app.style;
    let recover = |choice| Some(Message::Dialog(DialogMessage::Recover(choice)));
    let title = app
        .jobs
        .iter()
        .find(|known| known.id == job)
        .map_or_else(String::new, |known| known.title.clone());
    let place = path
        .parent()
        .map(|folder| folder.to_string_lossy().into_owned())
        .unwrap_or_default();
    frame(
        format!(
            "“{}” failed",
            brief(&display_name(path), title_letters(app))
        ),
        460.0 * unit(style),
    )
    .mark("error", style.danger)
    .part(kit::wrapped(
        style,
        super::shorten::plain(&reason(path, text)),
    ))
    .part(shortened(
        style,
        &format!("Folder: {place}"),
        style.size * kit::SMALL,
        style.muted,
        Length::Fill,
    ))
    .close_part(shortened(
        style,
        &format!("Task: {title}"),
        style.size * kit::SMALL,
        style.muted,
        Length::Fill,
    ))
    .button(app, "Stop", Look::Outlined, recover(OnFailure::Cancel))
    .button(app, "Retry", Look::Outlined, recover(OnFailure::Retry))
    .button(app, "Skip all", Look::Outlined, recover(OnFailure::SkipAll))
    .button(app, "Skip", Look::Primary, recover(OnFailure::Skip))
    .view(app)
}
