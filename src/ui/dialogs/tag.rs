use super::confirm::items;
use super::frame::{frame, labelled, problem_maybe, title_letters, unit};
use super::shorten::brief;
use crate::app::dialog::DialogMessage;
use crate::app::message::Message;
use crate::app::tags::{TagDialog, TagForm, TagMessage, colour_id, swatch_id};
use crate::app::{App, ids};
use crate::ui::keyed::press;
use crate::ui::kit::{self, Element, GAP, Look};
use crate::ui::style::Style;
use crate::ui::tags::{paint, small_dot};
use iced::border::{Border, Radius};
use iced::widget::text::Wrapping;
use iced::widget::{Row, button, column, container, row, tooltip};
use iced::{Alignment, Background, Color};
use zestfiles_core::tags::{Colour, label};

const FOUND: &str = "Files in the home folder and in the open folders are changed.";

fn width(app: &App) -> f32 {
    400.0 * unit(app.style)
}

fn say(message: TagMessage) -> Message {
    Message::Dialog(DialogMessage::Tag(message))
}

pub fn view<'a>(app: &'a App, dialog: &'a TagDialog) -> Element<'a> {
    match dialog {
        TagDialog::Edit(form) => edit(app, form),
        TagDialog::Remove { name, from_files } => remove(app, name, *from_files),
    }
}

fn edited(form: &TagForm, change: impl FnOnce(&mut TagForm)) -> Message {
    let mut form = form.clone();
    change(&mut form);
    say(TagMessage::Edited(Box::new(form)))
}

fn edit<'a>(app: &'a App, form: &'a TagForm) -> Element<'a> {
    let style = app.style;
    let known = &app.config.tags;
    let title = match (&form.old, form.paths.as_slice()) {
        (Some(old), _) => format!("Edit the tag “{}”", brief(&label(old), title_letters(app))),
        (None, []) => "New tag".into(),
        (None, paths) => format!("New tag for {}", items(app, paths)),
    };
    let swatches = Colour::NAMED
        .into_iter()
        .map(|colour| swatch(style, form, colour));
    let shown = form
        .colour()
        .map_or(Color::TRANSPARENT, |colour| paint(style, colour));
    let colour = column![
        Row::with_children(swatches)
            .spacing(4)
            .wrap()
            .vertical_spacing(4),
        row![
            small_dot(shown, style.size * 1.8),
            kit::input(
                style,
                colour_id(),
                "blue or #3daee9",
                &form.colour,
                |text| { edited(form, |form| form.colour = text) }
            ),
        ]
        .spacing(GAP)
        .align_y(Alignment::Center),
    ]
    .spacing(6);
    let on_files = form.renames().then(|| {
        with_note(
            style,
            kit::check(style, "Rename it on the files", form.on_files, |on| {
                edited(form, |form| form.on_files = on)
            }),
            if form.on_files {
                FOUND
            } else {
                "Files that have the tag keep the old name."
            },
        )
    });
    frame(title, width(app))
        .part(labelled(
            style,
            "Name",
            kit::input(style, ids::dialog(), "Name", &form.name, |text| {
                edited(form, |form| form.name = text)
            }),
        ))
        .close_part_maybe(problem_maybe(style, form.name_problem(known).as_deref()))
        .part(labelled(style, "Colour", colour))
        .close_part_maybe(problem_maybe(style, form.colour_problem().as_deref()))
        .part_maybe(on_files)
        .cancel(app)
        .submit(
            app,
            if form.old.is_some() { "Save" } else { "Create" },
            form.ready(known),
        )
        .view(app)
}

fn with_note<'a>(style: Style, check: Element<'a>, note: &'a str) -> Element<'a> {
    column![check, kit::small(style, note).wrapping(Wrapping::Word)]
        .spacing(4)
        .into()
}

fn swatch<'a>(style: Style, form: &TagForm, colour: Colour) -> Element<'a> {
    let chosen = form.colour() == Some(colour);
    let side = (style.size * 1.5).round();
    let content = small_dot(paint(style, colour), side);
    let message = edited(form, |form| form.colour = colour.to_string());
    let button = press(style, content, Some(message))
        .padding(3)
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: hovered.then_some(Background::Color(style.hover)),
                border: Border {
                    color: if chosen {
                        style.text
                    } else {
                        Color::TRANSPARENT
                    },
                    width: if chosen { 2.0 } else { 0.0 },
                    radius: Radius::from(style.radius.min(side / 2.0)),
                },
                ..button::Style::default()
            }
        });
    let name = colour.name().unwrap_or_default();
    container(kit::hint(style, button, name, tooltip::Position::Top))
        .id(swatch_id(colour))
        .into()
}

fn remove<'a>(app: &'a App, name: &'a str, from_files: bool) -> Element<'a> {
    let style = app.style;
    let text = if from_files {
        "It is taken off the list and off the files in the home folder and in the open folders. Files in other places keep it."
    } else {
        "It is taken off the list. Files that have it keep it, unless “Remove it from the files” is chosen."
    };
    frame(
        format!(
            "Remove the tag “{}”?",
            brief(&label(name), title_letters(app))
        ),
        width(app),
    )
    .part(kit::wrapped(style, text))
    .part(kit::check(
        style,
        "Remove it from the files",
        from_files,
        |on| say(TagMessage::FromFiles(on)),
    ))
    .cancel(app)
    .button(
        app,
        "Remove",
        Look::Danger,
        Some(Message::Dialog(DialogMessage::Submit)),
    )
    .view(app)
}
