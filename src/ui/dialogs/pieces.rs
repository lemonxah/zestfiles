use crate::app::dialog::DialogMessage;
use crate::app::message::Message;
use crate::app::{App, Thumb, ids};
use crate::ui::area::area;
use crate::ui::keyed::{Press, press};
use crate::ui::kit::{self, Element, GAP};
use crate::ui::style::Style;
use iced::widget::{Id, TextInput, container, image, opaque, row, stack, tooltip};
use iced::{Alignment, Border, ContentFit, Length};
use std::path::Path;
use zestfiles_core::Entry;

pub fn names(icons: &[String]) -> Vec<&str> {
    icons.iter().map(String::as_str).collect()
}

pub fn folder_picture<'a>(app: &App, path: &Path, size: f32) -> Element<'a> {
    let icons = app.folder_names(path);
    kit::themed(app, &names(&icons), "folder", size)
}

fn fallback(mime: &str) -> &'static str {
    match mime.split('/').next() {
        Some("image") => "image",
        Some("audio") => "audio",
        Some("video") => "video",
        _ => "text-x-generic",
    }
}

pub fn entry_picture<'a>(app: &App, entry: &Entry, size: f32) -> Element<'a> {
    if entry.is_dir() {
        return folder_picture(app, &entry.path, size);
    }
    if let Some(Thumb::Ready(_, handle)) = app.thumbs.get(&entry.path) {
        return image(handle.clone())
            .width(size)
            .height(size)
            .content_fit(ContentFit::Contain)
            .into();
    }
    let icons = zestfiles_core::mime::icon_names(&entry.mime);
    kit::themed(app, &names(&icons), fallback(&entry.mime), size)
}

pub fn choice_button<'a>(
    style: Style,
    content: impl Into<Element<'a>>,
    selected: bool,
    height: f32,
    message: Option<Message>,
) -> Press<'a> {
    let look = if selected {
        kit::Look::Selected
    } else {
        kit::Look::Flat
    };
    press(style, container(content).center_y(Length::Fill), message)
        .width(Length::Fill)
        .height(height)
        .padding([0.0, GAP])
        .look(look)
        .ring_inside()
}

pub fn list<'a>(style: Style, content: impl Into<Element<'a>>, height: f32) -> Element<'a> {
    container(
        kit::scroll(style, content)
            .id(ids::dialog_list())
            .spacing(0)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .height(height)
    .padding(4)
    .style(move |_| container::Style {
        border: Border {
            color: style.border,
            width: 1.0,
            radius: style.radius.into(),
        },
        ..kit::rounded(style.surface, style.radius)
    })
    .into()
}

pub struct Secret<'a> {
    pub id: Id,
    pub button: Id,
    pub hint: &'a str,
    pub text: &'a str,
    pub shown: bool,
    pub busy: bool,
}

pub fn secret<'a>(
    style: Style,
    secret: Secret<'a>,
    change: impl Fn(String) -> Message + 'a,
) -> Element<'a> {
    let Secret {
        id,
        button,
        hint,
        text,
        shown,
        busy,
    } = secret;
    let show = |field| Message::Dialog(DialogMessage::ShowPassword { on: !shown, field });
    let (symbol, help) = if shown {
        ("eye-off", "Hide the password")
    } else {
        ("eye", "Show the password")
    };
    let input = kit::input(style, id.clone(), hint, text, change).secure(!shown);
    let toggle = kit::symbol_button(style, symbol, style.size, shown, Some(show(Some(id))))
        .by_key(show(None))
        .id(button);
    row![
        unless(busy, input),
        kit::hint(style, toggle, help, tooltip::Position::Top),
    ]
    .spacing(GAP)
    .align_y(Alignment::Center)
    .into()
}

pub fn unless(busy: bool, input: TextInput<'_, Message>) -> TextInput<'_, Message> {
    if busy {
        input.on_input_maybe(None::<fn(String) -> Message>)
    } else {
        input
    }
}

pub fn veil<'a>(style: Style, busy: bool, content: impl Into<Element<'a>>) -> Element<'a> {
    let cover: Element<'a> = if busy {
        opaque(
            container(kit::nothing())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| kit::filled(kit::fade(style.raised, 0.5))),
        )
    } else {
        kit::nothing()
    };
    stack![area(Id::new("veil"), content).awake(!busy), cover].into()
}
