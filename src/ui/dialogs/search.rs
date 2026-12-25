use super::frame::{frame, labelled, problem_maybe, unit};
use super::shorten::shortened;
use crate::app::App;
use crate::app::dialog::DialogMessage;
use crate::app::finder::SaveSearch;
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::kit::{self, Element};
use crate::ui::searchnotes::describe;
use iced::Length;

fn typed(text: String) -> Message {
    Message::Dialog(DialogMessage::Text(text))
}

fn width(app: &App) -> f32 {
    400.0 * unit(app.style)
}

pub fn save<'a>(app: &'a App, save: &'a SaveSearch) -> Element<'a> {
    let style = app.style;
    let name = save.search.name.as_str();
    let known = app.knows_search(name);
    let about: Element<'a> = if known {
        kit::wrapped(
            style,
            "A search with this name is saved already. It will be replaced.",
        )
        .size(style.size * kit::SMALL)
        .color(style.muted)
        .into()
    } else {
        shortened(
            style,
            &describe(app, &save.search),
            style.size * kit::SMALL,
            style.muted,
            Length::Fill,
        )
    };
    frame("Save this search", width(app))
        .part(labelled(
            style,
            "Name",
            kit::input(style, ids::dialog(), "Name", name, typed),
        ))
        .close_part(about)
        .cancel(app)
        .submit(
            app,
            if known { "Replace" } else { "Save" },
            !name.trim().is_empty(),
        )
        .view(app)
}

pub fn rename<'a>(app: &'a App, from: &str, name: &'a str) -> Element<'a> {
    let style = app.style;
    let taken = name.trim() != from && app.knows_search(name);
    frame("Rename search", width(app))
        .part(labelled(
            style,
            "Name",
            kit::input(style, ids::dialog(), "Name", name, typed),
        ))
        .close_part_maybe(problem_maybe(
            style,
            taken.then_some("A search with this name is saved already"),
        ))
        .cancel(app)
        .submit(app, "Rename", !name.trim().is_empty() && !taken)
        .view(app)
}
