use crate::app::App;
use crate::app::dialog::DialogMessage;
use crate::app::message::Message;
use crate::ui::kit::{self, Element, GAP, Look};
use iced::widget::{column, container, row, space, tooltip};
use iced::{Alignment, Size};

pub const MARGIN: f32 = 48.0;
pub const EDGE: f32 = 16.0;

pub fn room(app: &App, width: f32, height: f32) -> Size {
    Size::new(
        (app.style.size * width).min(app.window.width - MARGIN),
        (app.style.size * height).min(app.window.height - MARGIN),
    )
}

pub fn sheet<'a>(app: &'a App, title: &'a str, body: Element<'a>, size: Size) -> Element<'a> {
    let style = app.style;
    let head = row![
        kit::clipped(kit::label(style, title).font(kit::strong(style))),
        kit::hint(
            style,
            kit::symbol_button(
                style,
                "window-close",
                style.size * 1.1,
                false,
                Some(Message::Dialog(DialogMessage::Close)),
            ),
            "Close",
            tooltip::Position::Left,
        ),
    ]
    .align_y(Alignment::Center);
    container(column![
        container(head).padding(iced::Padding {
            top: 6.0,
            right: GAP,
            bottom: 6.0,
            left: EDGE,
        }),
        kit::line(style),
        body,
    ])
    .width(size.width)
    .height(size.height)
    .clip(true)
    .style(move |_| kit::panel(style))
    .into()
}

pub fn one_line(text: &str) -> String {
    text.chars()
        .map(|letter| {
            if letter.is_control() || matches!(letter, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                letter
            }
        })
        .collect()
}

pub fn shorten(text: &str, most: usize) -> String {
    let text = one_line(text);
    let length = text.chars().count();
    if length <= most {
        return text;
    }
    let kept = most.saturating_sub(1);
    let end = kept / 2;
    let start: String = text.chars().take(kept - end).collect();
    let end: String = text.chars().skip(length - end).collect();
    format!("{}…{}", start.trim_end(), end.trim_start())
}

pub fn small_button<'a>(
    app: &App,
    symbol: &str,
    text: &'a str,
    message: Option<Message>,
) -> Element<'a> {
    let style = app.style;
    let colour = if message.is_some() {
        style.text
    } else {
        kit::fade(style.text, 0.4)
    };
    kit::push(
        style,
        row![
            kit::symbol(symbol, style.size, colour),
            kit::label(style, text).color(colour),
        ]
        .spacing(GAP)
        .align_y(Alignment::Center),
        Look::Outlined,
        message,
    )
    .into()
}

pub fn tool<'a>(app: &App, symbol: &str, text: &'a str, message: Option<Message>) -> Element<'a> {
    let style = app.style;
    kit::hint(
        style,
        kit::symbol_button(style, symbol, style.size, false, message),
        text,
        tooltip::Position::Top,
    )
    .into()
}

pub fn absent<'a>() -> Element<'a> {
    space().into()
}

pub fn slots<'a>(shown: usize, count: usize, content: Element<'a>) -> Element<'a> {
    let mut content = Some(content);
    column((0..count).map(|slot| {
        if slot == shown {
            content.take().unwrap_or_else(absent)
        } else {
            absent()
        }
    }))
    .height(iced::Length::Fill)
    .into()
}
