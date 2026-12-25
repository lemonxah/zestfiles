use super::frame::{Frame, frame, title_letters, unit};
use super::shorten::{brief, shortened};
use crate::app::App;
use crate::app::dialog::{Confirm, DialogMessage, OpenHow, RunChoice};
use crate::app::message::{Message, OpenIn};
use crate::app::windows::WindowMessage;
use crate::ui::kit::{self, Element, Look};
use iced::Length;
use iced::widget::Column;
use std::path::{Path, PathBuf};
use zestfiles_core::config::StartIn;
use zestfiles_core::entry::display_name;
use zestfiles_core::format::count;

const JOBS_SHOWN: usize = 5;

pub fn width(app: &App) -> f32 {
    420.0 * unit(app.style)
}

pub fn items(app: &App, paths: &[PathBuf]) -> String {
    match paths {
        [one] => format!("“{}”", brief(&display_name(one), title_letters(app))),
        many => count(many.len(), "item", "items"),
    }
}

fn as_count(days: u64) -> usize {
    usize::try_from(days).unwrap_or(usize::MAX)
}

fn question<'a>(app: &App, title: String, text: String) -> Frame<'a> {
    frame(title, width(app)).part(kit::wrapped(app.style, text))
}

fn deletion<'a>(app: &App, paths: &[PathBuf], submit: Option<Message>) -> Frame<'a> {
    question(
        app,
        format!("Delete {} for good?", items(app, paths)),
        if paths.len() == 1 {
            "It cannot be restored.".into()
        } else {
            "They cannot be restored.".into()
        },
    )
    .mark("warning", app.style.danger)
    .cancel(app)
    .button(app, "Delete", Look::Danger, submit)
}

fn titles<'a>(app: &'a App) -> Option<Element<'a>> {
    let style = app.style;
    let running = app.tasks().count();
    let mut titles: Vec<Element<'a>> = app
        .tasks()
        .take(JOBS_SHOWN)
        .map(|job| shortened(style, &job.title, style.size, style.muted, Length::Fill))
        .collect();
    if running > JOBS_SHOWN {
        titles.push(kit::muted(style, format!("{} more", running - JOBS_SHOWN)).into());
    }
    (running > 0).then(|| Column::with_children(titles).spacing(4).into())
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
        Confirm::Delete(paths) => deletion(app, paths, submit),
        Confirm::Erase(items) => {
            let paths: Vec<PathBuf> = items.iter().map(|item| item.file.clone()).collect();
            deletion(app, &paths, submit)
        }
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
        Confirm::ClearRecent => question(
            app,
            "Clear the list of recent files?".into(),
            "The files stay. Other programs use the same list.".into(),
        )
        .cancel(app)
        .submit(app, "Clear list", true),
        Confirm::Open(opening) => question(
            app,
            format!("Open {}?", items(app, &opening.paths)),
            match opening.how {
                OpenHow::Default => "Programs and tabs are opened for all of them.",
                OpenHow::In(OpenIn::NewTab) => "Each one is opened in its own tab.",
                OpenHow::In(OpenIn::NewWindow) => "Each one is opened in its own window.",
                OpenHow::In(_) => "They are opened one after the other.",
                OpenHow::With(_) => "The program is started more than once.",
            }
            .into(),
        )
        .cancel(app)
        .submit(app, "Open all", true),
        Confirm::OldTrash { items, days } => question(
            app,
            "Remove old items from the trash?".into(),
            format!(
                "{} deleted {} ago or earlier. {} removed for good now. From then on, items are \
                 removed without a question when they have been in the trash for {}.",
                if *items == 1 {
                    "1 item was".into()
                } else {
                    format!("{items} items were")
                },
                count(as_count(*days), "day", "days"),
                if *items == 1 { "It is" } else { "They are" },
                count(as_count(*days), "day", "days"),
            ),
        )
        .mark("warning", style.danger)
        .cancel(app)
        .button(app, "Turn off", Look::Outlined, Some(Message::KeepOldTrash))
        .button(app, "Remove", Look::Danger, submit),
        Confirm::Overwrite(path) => question(
            app,
            format!("Replace {}?", items(app, std::slice::from_ref(path))),
            "A file with this name exists. Saving replaces its contents.".into(),
        )
        .mark("warning", style.danger)
        .cancel(app)
        .button(app, "Replace", Look::Danger, submit),
        Confirm::CloseTabs { ask_again } => question(
            app,
            format!("Close {}?", count(app.tabs.len(), "tab", "tabs")),
            if app.config.behaviour.start_in == StartIn::LastSession {
                "They open again with the next window.".into()
            } else {
                "The window has more than one tab.".into()
            },
        )
        .part(kit::check(style, "Ask every time", *ask_again, |on| {
            Message::Window(WindowMessage::AskAgain(on))
        }))
        .cancel(app)
        .button(
            app,
            "Close this tab",
            Look::Outlined,
            Some(Message::Window(WindowMessage::CloseTabInstead)),
        )
        .submit(app, "Close window", true),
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
        Confirm::Finishing => question(
            app,
            match app.tasks().count() {
                0 => "Waiting for an answer".into(),
                many => format!("Waiting for {}", count(many, "task", "tasks")),
            },
            match app.tasks().count() {
                0 | 1 => "The window closes when it is finished.".into(),
                _ => "The window closes when they are finished.".into(),
            },
        )
        .part_maybe(titles(app))
        .button(
            app,
            "Keep open",
            Look::Outlined,
            Some(Message::Dialog(DialogMessage::Close)),
        )
        .button(app, "Stop and close", Look::Danger, Some(Message::CloseNow)),
        Confirm::Close { .. } => {
            let running = app.tasks().count();
            let chooses = app.chooser.is_some();
            question(
                app,
                "Close the window?".into(),
                match running {
                    0 => "All tasks are finished.".into(),
                    1 => "1 task is still running.".into(),
                    many => format!("{many} tasks are still running."),
                },
            )
            .part_maybe(titles(app))
            .part_maybe((running > 0 && !app.leaving.small && !chooses).then(|| {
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
                match running {
                    0 => "Close",
                    _ if chooses => "Close when finished",
                    _ => "Keep running",
                },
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
