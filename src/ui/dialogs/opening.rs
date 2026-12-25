use super::confirm::width;
use super::frame::{frame, labelled, title_letters};
use super::shorten::brief;
use crate::app::App;
use crate::app::dialog::{DialogMessage, LauncherQuestion, RunChoice};
use crate::app::message::Message;
use crate::ui::files::names;
use crate::ui::kit::{self, Element, Look};
use iced::Font;
use iced::widget::text::Wrapping;
use std::path::Path;
use zestfiles_core::apps::launcher::Launcher;
use zestfiles_core::entry::display_name;

fn whole<'a>(app: &App, text: &str) -> Element<'a> {
    kit::wrapped(app.style, names::plain(text).into_owned())
        .font(Font::MONOSPACE)
        .wrapping(Wrapping::WordOrGlyph)
        .into()
}

pub fn launcher<'a>(app: &'a App, question: &'a LauncherQuestion) -> Element<'a> {
    let style = app.style;
    let name = brief(&display_name(&question.path), title_letters(app));
    let choice = |choice| Some(Message::Dialog(DialogMessage::Execute(choice)));
    match &question.launcher {
        Launcher::Program(program) => {
            let folder = program.folder.as_ref().map(|folder| {
                labelled(
                    style,
                    "In the folder",
                    whole(app, &folder.to_string_lossy()),
                )
            });
            let terminal = program
                .app
                .terminal
                .then(|| kit::wrapped(style, "It runs in a terminal.").into());
            frame(format!("Run or open “{name}”?"), width(app))
                .part(kit::wrapped(
                    style,
                    "This file starts a program. Run it only if you trust its source.",
                ))
                .part(labelled(style, "Name", whole(app, &program.app.name)))
                .part(labelled(
                    style,
                    "Command",
                    whole(app, &program.command_text()),
                ))
                .part_maybe(folder)
                .part_maybe(terminal)
                .cancel(app)
                .button(app, "Open as text", Look::Outlined, choice(RunChoice::Open))
                .button(app, "Run", Look::Primary, choice(RunChoice::Run))
                .view(app)
        }
        Launcher::Address(address) => frame(format!("Open the address in “{name}”?"), width(app))
            .part(kit::wrapped(
                style,
                "This file is a link to a web page. Open it only if you trust the address.",
            ))
            .part(labelled(style, "Address", whole(app, address)))
            .cancel(app)
            .button(app, "Open as text", Look::Outlined, choice(RunChoice::Open))
            .button(app, "Open address", Look::Primary, choice(RunChoice::Run))
            .view(app),
    }
}

pub fn broken_link<'a>(
    app: &'a App,
    path: &'a Path,
    target: &'a Path,
    removable: bool,
) -> Element<'a> {
    let style = app.style;
    let name = brief(&display_name(path), title_letters(app));
    let target = target.to_string_lossy();
    let target = if target.is_empty() {
        "Unknown".into()
    } else {
        target
    };
    frame(format!("“{name}” is a broken link"), width(app))
        .part(kit::wrapped(
            style,
            "The place it points to is missing or cannot be read.",
        ))
        .part(labelled(style, "Points to", whole(app, &target)))
        .cancel(app)
        .submit(app, "Move link to trash", removable)
        .view(app)
}
