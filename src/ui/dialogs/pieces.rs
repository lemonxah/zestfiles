use crate::app::message::Message;
use crate::app::{App, Thumb, ids};
use crate::ui::area::area;
use crate::ui::keyed::{Press, press};
use crate::ui::kit::{self, Element, GAP};
use crate::ui::style::Style;
use iced::widget::{Id, TextInput, container, image, opaque, stack};
use iced::{Border, ContentFit, Length};
use std::path::Path;
use zestfiles_core::Entry;

pub fn names(icons: &[String]) -> Vec<&str> {
    icons.iter().map(String::as_str).collect()
}

pub fn folder_picture<'a>(app: &App, path: &Path, size: f32) -> Element<'a> {
    let icons = zestfiles_core::icons::for_folder(path);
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
