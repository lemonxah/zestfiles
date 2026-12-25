use super::frame::{Frame, frame, title_letters, unit};
use super::shorten::{brief, shortened};
use crate::app::App;
use crate::app::dialog::{Confirm, DialogMessage, RunChoice};
use crate::app::message::Message;
use crate::ui::kit::{self, Element, Look};
use iced::Length;
use iced::widget::Column;
use std::path::{Path, PathBuf};
use zestfiles_core::entry::display_name;
use zestfiles_core::format::count;

const JOBS_SHOWN: usize = 5;

fn width(app: &App) -> f32 {
    420.0 * unit(app.style)
}

pub fn items(app: &App, paths: &[PathBuf]) -> String {
    match paths {
        [one] => format!("“{}”", brief(&display_name(one), title_letters(app))),
        many => count(many.len(), "item", "items"),
    }
}

fn question<'a>(app: &App, title: String, text: String) -> Frame<'a> {
    frame(title, width(app)).part(kit::wrapped(app.style, text))
}

pub fn view<'a>(app: &'a App, confirm: &'a Confirm) -> Element<'a> {
    let style = app.style;
    let submit = Some(Message::Dialog(DialogMessage::Submit));
    match confirm {
        Confirm::Trash(paths) => question(
            app,
            format!("Move {} to the trash?", items(app, paths)),
            if paths.len() == 1 {
                "It can be restored from the trash.".into()
            } else {
                "They can be restored from the trash.".into()
            },
        )
        .cancel(app)
        .submit(app, "Move to trash", true),
        Confirm::Delete(paths) => question(
            app,
            format!("Delete {} for good?", items(app, paths)),
            if paths.len() == 1 {
                "It cannot be restored.".into()
            } else {
                "They cannot be restored.".into()
            },
        )
        .mark("warning", style.danger)
        .cancel(app)
        .button(app, "Delete", Look::Danger, submit),
        Confirm::EmptyTrash => question(
            app,
            "Empty the trash?".into(),
            match app.sidebar.trash_items {
                Some(0) => "The trash is empty.".into(),
                Some(1) => "1 item is deleted for good.".into(),
                Some(many) => format!("{} are deleted for good.", count(many, "item", "items")),
                None => "All items in it are deleted for good.".into(),
            },
        )
        .mark("warning", style.danger)
        .cancel(app)
        .button(app, "Empty trash", Look::Danger, submit),
        Confirm::Leftovers(paths) => {
            let mut names: Vec<Element<'a>> = paths
                .iter()
                .take(JOBS_SHOWN)
                .map(|path| {
                    let name = display_name(path);
                    shortened(style, &name, style.size, style.muted, Length::Fill)
                })
                .collect();
            if paths.len() > JOBS_SHOWN {
                let more = format!("{} more", paths.len() - JOBS_SHOWN);
                names.push(kit::muted(style, more).into());
            }
            question(
                app,
                format!("Remove {}?", count(paths.len(), "leftover", "leftovers")),
                "A task that was stopped from outside left unfinished copies or replaced versions here. They are deleted for good.".into(),
            )
            .mark("warning", style.danger)
            .part(Column::with_children(names).spacing(4))
            .cancel(app)
            .button(app, "Remove", Look::Danger, submit)
        }
        Confirm::Close { .. } => {
            let running = app.jobs.len();
            let mut titles: Vec<Element<'a>> = app
                .jobs
                .iter()
                .take(JOBS_SHOWN)
                .map(|job| shortened(style, &job.title, style.size, style.muted, Length::Fill))
                .collect();
            if running > JOBS_SHOWN {
                titles.push(kit::muted(style, format!("{} more", running - JOBS_SHOWN)).into());
            }
            question(
                app,
                "Close the window?".into(),
                match running {
                    0 => "All tasks are finished.".into(),
                    1 => "1 task is still running.".into(),
                    many => format!("{many} tasks are still running."),
                },
            )
            .part_maybe((running > 0).then(|| Column::with_children(titles).spacing(4).into()))
            .part_maybe((running > 0 && !app.leaving.small).then(|| {
                kit::small(
                    style,
                    "When they keep running, a small window shows the progress.",
                )
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
                .into()
            }))
            .cancel(app)
            .button_maybe(
                app,
                running > 0,
                "Stop and close",
                Look::Danger,
                Some(Message::CloseNow),
            )
            .button_maybe(
                app,
                running == 0 || !app.leaving.small,
                if running > 0 { "Keep running" } else { "Close" },
                Look::Primary,
                submit,
            )
        }
    }
    .view(app)
}

pub fn executable<'a>(app: &'a App, path: &'a Path) -> Element<'a> {
    let execute = |choice| Some(Message::Dialog(DialogMessage::Execute(choice)));
    frame(
        format!(
            "Run or open “{}”?",
            brief(&display_name(path), title_letters(app))
        ),
        width(app),
    )
    .part(kit::wrapped(
        app.style,
        "This file is a program. Run it only if you trust its source.",
    ))
    .cancel(app)
    .button(app, "Open", Look::Outlined, execute(RunChoice::Open))
    .button(
        app,
        "Run in terminal",
        Look::Outlined,
        execute(RunChoice::RunInTerminal),
    )
    .button(app, "Run", Look::Primary, execute(RunChoice::Run))
    .view(app)
}
