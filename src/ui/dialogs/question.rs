use super::confirm::items;
use super::frame::{Frame, frame, labelled, problem_maybe, title_letters, unit};
use super::shorten::{brief, plain, shortened};
use crate::app::App;
use crate::app::dialog::DialogMessage;
use crate::app::effect::JobSpec;
use crate::app::ids;
use crate::app::message::{DropAction, Message};
use crate::app::questions::Asking;
use crate::ui::files::names::short_path;
use crate::ui::kit::{self, Element, Look};
use iced::Length;
use iced::widget::{Column, row};
use std::path::{Path, PathBuf};
use zestfiles_core::archive::Format;
use zestfiles_core::entry::display_name;
use zestfiles_core::format;
use zestfiles_core::nav::Location;
use zestfiles_core::ops::{Question, Reply};

const SHOWN: usize = 5;

fn reply(reply: Reply) -> Option<Message> {
    Some(Message::Dialog(DialogMessage::Reply(reply)))
}

fn folder_name(app: &App, folder: &Path) -> String {
    let title = Location::Path(folder.to_path_buf()).title(&app.env.home);
    brief(&title, title_letters(app))
}

fn file_system(name: Option<&'static str>) -> &'static str {
    name.unwrap_or("the target file system")
}

fn listed<'a>(
    app: &App,
    lines: impl Iterator<Item = (String, String)>,
    total: usize,
) -> Element<'a> {
    let style = app.style;
    let mut rows: Vec<Element<'a>> = lines
        .take(SHOWN)
        .map(|(name, size)| {
            row![
                shortened(style, &name, style.size, style.text, Length::Fill),
                kit::muted(style, size),
            ]
            .spacing(12)
            .into()
        })
        .collect();
    if total > SHOWN {
        rows.push(kit::muted(style, format!("{} more", total - SHOWN)).into());
    }
    Column::with_children(rows).spacing(4).into()
}

fn all<'a>(app: &App, asking: &Asking) -> Element<'a> {
    kit::check(app.style, "Do this for all", asking.for_all, |all| {
        Message::Dialog(DialogMessage::ForAll(all))
    })
}

pub fn view<'a>(app: &'a App, asking: &'a Asking) -> Element<'a> {
    match &asking.question {
        Question::Room {
            folder,
            needed,
            free,
        } => room(app, asking, folder, *needed, *free),
        Question::TooLarge {
            folder,
            files,
            limit,
            file_system,
        } => too_large(app, folder, files, *limit, *file_system),
        Question::Name {
            name,
            reason,
            suggested,
            file_system,
            can_stay,
            ..
        } => {
            let shown = brief(name, title_letters(app));
            new_name(
                app,
                asking,
                frame(
                    format!(
                        "“{shown}” is not allowed on {}",
                        self::file_system(*file_system)
                    ),
                    460.0 * unit(app.style),
                )
                .part(kit::wrapped(
                    app.style,
                    format!("The name cannot be used because {reason}."),
                )),
                suggested,
                *can_stay,
            )
        }
        Question::NoTrash {
            paths,
            total,
            again,
        } => no_trash(app, asking, paths, *total, *again),
        Question::Partial {
            path,
            items,
            total,
            bytes,
            ..
        } => partial(app, path, (*items, *total), *bytes),
    }
}

fn room<'a>(app: &'a App, asking: &Asking, folder: &Path, needed: u64, free: u64) -> Element<'a> {
    let units = app.config.view.units;
    let size = |bytes| format::size(bytes, units);
    let job = app.jobs.iter().find(|job| job.id == asking.job);
    let anyway = match job.map(|job| &job.spec) {
        Some(
            JobSpec::Transfer {
                action: DropAction::Move,
                ..
            }
            | JobSpec::GoOn {
                action: DropAction::Move,
                ..
            },
        ) => "Move anyway",
        Some(JobSpec::Extract { .. } | JobSpec::Unpack { .. }) => "Extract anyway",
        Some(JobSpec::Download { .. }) => "Save anyway",
        Some(JobSpec::Compress { .. }) => "Compress anyway",
        _ => "Copy anyway",
    };
    let may_shrink = matches!(
        job.map(|job| &job.spec),
        Some(JobSpec::Compress { compression, .. }) if compression.format != Format::Tar
    );
    let name = if folder == app.env.archives.folder() {
        brief(&short_path(folder, &app.env.home), title_letters(app))
    } else {
        folder_name(app, folder)
    };
    let (title, text) = if may_shrink {
        (
            format!("“{name}” may not have enough space"),
            format!(
                "The files have {} and {} are free. The archive can be smaller than the files.",
                size(needed),
                size(free)
            ),
        )
    } else {
        (
            format!("Not enough space in “{name}”"),
            format!(
                "{} are needed and {} are free, {} are missing.",
                size(needed),
                size(free),
                size(needed.saturating_sub(free))
            ),
        )
    };
    frame(title, 440.0 * unit(app.style))
        .mark("warning", app.style.warning)
        .part(kit::wrapped(app.style, text))
        .cancel(app)
        .button(app, anyway, Look::Outlined, reply(Reply::Proceed))
        .view(app)
}

fn too_large<'a>(
    app: &'a App,
    folder: &Path,
    files: &[(PathBuf, u64)],
    limit: u64,
    kind: Option<&'static str>,
) -> Element<'a> {
    let units = app.config.view.units;
    let kind = file_system(kind);
    let title = match files {
        [(path, _)] => format!(
            "“{}” is too large for {kind}",
            brief(&display_name(path), title_letters(app))
        ),
        many => format!("{} files are too large for {kind}", many.len()),
    };
    frame(title, 460.0 * unit(app.style))
        .mark("warning", app.style.warning)
        .part(kit::wrapped(
            app.style,
            format!(
                "A file in “{}” can have {} at most.",
                folder_name(app, folder),
                format::size(limit, units)
            ),
        ))
        .part(listed(
            app,
            files
                .iter()
                .map(|(path, size)| (display_name(path), format::size(*size, units))),
            files.len(),
        ))
        .cancel(app)
        .button(
            app,
            if files.len() == 1 {
                "Skip this file"
            } else {
                "Skip these files"
            },
            Look::Primary,
            reply(Reply::Skip),
        )
        .view(app)
}

fn new_name<'a>(
    app: &'a App,
    asking: &'a Asking,
    frame: Frame<'a>,
    suggested: &str,
    can_stay: bool,
) -> Element<'a> {
    let style = app.style;
    let naming = asking.new_name();
    let input = kit::input(
        style,
        ids::dialog_part("name"),
        suggested,
        &asking.name,
        |text| Message::Dialog(DialogMessage::Text(text)),
    );
    frame
        .part(labelled(style, "New name", input))
        .close_part_maybe(problem_maybe(
            style,
            naming.as_ref().err().map(String::as_str),
        ))
        .part(all(app, asking))
        .close_part_maybe(asking.for_all.then(|| {
            kit::small(style, "This applies to all names that are not allowed.")
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                .into()
        }))
        .cancel(app)
        .button(app, "Skip", Look::Outlined, reply(Reply::Skip))
        .button_maybe(
            app,
            can_stay,
            "Keep the name",
            Look::Outlined,
            reply(Reply::Proceed),
        )
        .button(
            app,
            "Rename",
            Look::Primary,
            naming
                .is_ok()
                .then_some(Message::Dialog(DialogMessage::Submit)),
        )
        .view(app)
}

fn no_trash<'a>(
    app: &'a App,
    asking: &Asking,
    paths: &[PathBuf],
    total: usize,
    again: bool,
) -> Element<'a> {
    let style = app.style;
    let many = paths.len() > 1;
    let others = total > paths.len();
    let frame = frame(
        format!("{} cannot be moved to the trash", plain(&items(app, paths))),
        460.0 * unit(style),
    )
    .mark("warning", style.danger)
    .part(kit::wrapped(
        style,
        if many {
            "Their drive has no usable trash folder. When they are deleted permanently they cannot be restored."
        } else {
            "Its drive has no usable trash folder. When it is deleted permanently it cannot be restored."
        },
    ))
    .part_maybe(many.then(|| {
        listed(
            app,
            paths
                .iter()
                .map(|path| (display_name(path), String::new())),
            paths.len(),
        )
    }))
    .part_maybe(again.then(|| all(app, asking)))
    .cancel(app)
    .button_maybe(
        app,
        others,
        if many { "Skip these" } else { "Skip" },
        Look::Outlined,
        reply(Reply::Skip),
    );
    frame
        .button(
            app,
            "Delete permanently",
            Look::Danger,
            reply(Reply::Delete),
        )
        .view(app)
}

fn partial<'a>(app: &'a App, path: &Path, (done, total): (u64, u64), bytes: u64) -> Element<'a> {
    let name = brief(&display_name(path), title_letters(app));
    frame(
        format!("Keep the unfinished copy of “{name}”?"),
        460.0 * unit(app.style),
    )
    .part(kit::wrapped(
        app.style,
        format!(
            "{done} of {total} items were copied, {}.",
            format::size(bytes, app.config.view.units)
        ),
    ))
    .part(kit::wrapped(
        app.style,
        "If it is kept, copying the folder to the same place again and choosing Merge copies only what is missing.",
    ))
    .button(app, "Remove", Look::Outlined, reply(Reply::Delete))
    .button(app, "Keep", Look::Primary, reply(Reply::Keep))
    .view(app)
}
