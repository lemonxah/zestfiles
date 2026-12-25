use crate::app::message::{DropZone, Message, TabMessage};
use crate::app::{App, Tab, ids, tabs_height};
use crate::ui::focus;
use crate::ui::keyed::{Reply, keyed};
use crate::ui::kit::{Element, filled, hint, label, nothing, symbol, symbol_button};
use crate::ui::pathbar::symbol_for;
use crate::ui::strip::{self, strip};
use crate::ui::{fit, toolbar};
use iced::widget::{container, responsive, row, tooltip};
use iced::{Alignment, Length, Padding, Point, Rectangle};
use zestfiles_core::keymap::Command;

const EDGE: f32 = 6.0;
const SPACE: f32 = 6.0;
const INNER: f32 = 10.0;

pub fn view(app: &App) -> Element<'_> {
    if !app.shows_tabs() {
        return nothing();
    }
    let style = app.style;
    container(responsive(move |size| tabs(app, size.width)))
        .padding(Padding {
            left: EDGE,
            right: EDGE,
            ..Padding::ZERO
        })
        .width(Length::Fill)
        .height(tabs_height(style.size))
        .style(move |_| filled(style.toolbar))
        .into()
}

fn close_size(app: &App) -> f32 {
    (app.style.size * 0.85).round().min(16.0)
}

fn tabs(app: &App, room: f32) -> Element<'_> {
    let style = app.style;
    let add = toolbar::symbol_size(style).min(20.0);
    let left = (room - add - 12.0).max(1.0);
    let most = (style.size * 16.0).min(left);
    let least = (style.size * 9.0).min(most);
    let width = (left / app.tabs.len() as f32).clamp(least, most).floor();
    let over = app
        .drag
        .as_ref()
        .and_then(|drag| drag.over.as_ref())
        .and_then(|target| match target.zone {
            DropZone::Tab(index) => Some(index),
            _ => None,
        });
    let shortcut = app.shortcut_text(Command::NewTab);
    let button = container(hint(
        style,
        symbol_button(
            style,
            "plus",
            add,
            false,
            Some(Message::Tab(TabMessage::New)),
        ),
        if shortcut.is_empty() {
            "New tab".to_string()
        } else {
            format!("New tab ({shortcut})")
        },
        tooltip::Position::Bottom,
    ))
    .id(ids::new_tab());
    strip(
        style,
        app.tabs
            .iter()
            .enumerate()
            .map(|(index, content)| tab(app, index, content, width)),
        button.into(),
        width,
        app.active,
        over,
    )
}

fn tab<'a>(app: &'a App, index: usize, tab: &'a Tab, width: f32) -> Element<'a> {
    let style = app.style;
    let location = tab.pane().location();
    let active = index == app.active;
    let close = close_size(app);
    let taken = strip::GAP + INNER + style.size + SPACE * 2.0 + close + 12.0 + 2.0;
    let title = location.title(&app.env.home);
    let (title, _) = fit::shorten(style, &title, (width - taken).max(style.size));
    let colour = if active { style.text } else { style.muted };
    let about = fit::shorten(style, &location.to_text(), 480.0).0;
    let content = row![
        symbol(symbol_for(location, &app.env.home), style.size, colour),
        container(label(style, title).color(colour))
            .width(Length::Fill)
            .clip(true),
        container(
            symbol_button(
                style,
                "window-close",
                close,
                false,
                Some(Message::Tab(TabMessage::Close(index))),
            )
            .pointer_only()
        )
        .id(ids::close_tab(index)),
    ]
    .spacing(SPACE)
    .align_y(Alignment::Center);
    let to = |message| Message::Tab(message);
    let mut face = keyed(
        style,
        container(content)
            .padding(Padding {
                left: strip::GAP / 2.0 + INNER,
                right: strip::GAP / 2.0 + 2.0,
                bottom: strip::GAP / 2.0,
                top: 0.0,
            })
            .center_y(Length::Fill)
            .width(Length::Fill),
    )
    .ring(Padding {
        top: -strip::GAP / 2.0,
        bottom: -strip::GAP,
        left: -strip::GAP / 2.0,
        right: -strip::GAP / 2.0,
    })
    .on_press(move || to(TabMessage::Select(index)))
    .leaves()
    .on_key(move |stroke| {
        Some(
            match app.bound(stroke.key, stroke.modified, stroke.modifiers)? {
                Command::CloseTab => Reply::Stay(to(TabMessage::Close(index))),
                Command::Menu => {
                    let Rectangle { x, y, height, .. } = stroke.bounds;
                    let point = Point::new(x.max(0.0) + EDGE, y + height);
                    Reply::Stay(to(TabMessage::Menu(index, point)))
                }
                _ => return None,
            },
        )
    });
    if active {
        face = face.id(focus::here());
    }
    container(hint(style, face, about, tooltip::Position::Bottom))
        .id(ids::zone(&DropZone::Tab(index)))
        .width(width)
        .height(Length::Fill)
        .into()
}
