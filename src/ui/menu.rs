use crate::app::App;
use crate::app::menu::{
    Level, Menu, MenuEntry, MenuMessage, PADDING, SEPARATOR, SPACE, STRIP, Spot, icon_size,
    row_height, shortcut_size, spot,
};
use crate::app::message::Message;
use crate::ui::kit::{Element, fade, label, line, nothing, panel, rounded, solid, symbol, themed};
use crate::ui::pointer::area;
use crate::ui::shorten;
use crate::ui::tags;
use iced::mouse::ScrollDelta;
use iced::widget::{column, container, mouse_area, pin, row, space, stack};
use iced::{Alignment, Color, Length};

const PIXELS_PER_ROW: f32 = 30.0;

pub fn view<'a>(app: &'a App, menu: &'a Menu) -> Element<'a> {
    let levels = app.menu_levels();
    let mut layers = stack![space().width(Length::Fill).height(Length::Fill)]
        .width(Length::Fill)
        .height(Length::Fill);
    for (depth, shown) in levels.iter().enumerate() {
        layers = layers.push(
            pin(level(app, menu, depth, shown))
                .x(shown.bounds.x)
                .y(shown.bounds.y),
        );
    }
    area(
        mouse_area(layers).on_scroll(|delta| {
            Message::Menu(MenuMessage::Scroll(match delta {
                ScrollDelta::Lines { y, .. } => y,
                ScrollDelta::Pixels { y, .. } => y / PIXELS_PER_ROW,
            }))
        }),
        |pointer| Message::Menu(MenuMessage::Pointer(pointer)),
    )
    .covering(move |point| spot(&levels, point) == Spot::Outside)
    .into()
}

fn level<'a>(app: &'a App, menu: &'a Menu, depth: usize, shown: &Level) -> Element<'a> {
    let style = app.style;
    let entries = menu.level(&shown.path).unwrap_or_default();
    let mut rows = column![].width(Length::Fill);
    let strip = |name: &'static str, more: bool| -> Element<'a> {
        let colour = if more {
            style.text
        } else {
            fade(style.text, 0.25)
        };
        container(symbol(name, STRIP - 4.0, colour))
            .center_x(Length::Fill)
            .center_y(STRIP)
            .into()
    };
    let first = shown.rows.first().map_or(0, |(index, _)| *index);
    let last = shown.rows.last().map_or(0, |(index, _)| *index);
    rows = rows.push(if shown.above.is_some() {
        strip("chevron-up", first > 0)
    } else {
        nothing()
    });
    for (index, _) in &shown.rows {
        if let Some(entry) = entries.get(*index) {
            let marked = menu.open.get(depth) == Some(index);
            rows = rows.push(entry_row(app, entry, marked));
        }
    }
    rows = rows.push(if shown.below.is_some() {
        strip("chevron-down", last + 1 < entries.len())
    } else {
        nothing()
    });
    container(rows)
        .width(shown.bounds.width)
        .height(shown.bounds.height)
        .padding(PADDING)
        .style(move |_| panel(style))
        .into()
}

fn entry_row<'a>(app: &'a App, entry: &'a MenuEntry, marked: bool) -> Element<'a> {
    let style = app.style;
    let side = icon_size(style.size);
    let (title, enabled, danger) = match entry {
        MenuEntry::Separator => {
            return container(line(style))
                .center_y(SEPARATOR)
                .padding([0.0, SPACE])
                .into();
        }
        MenuEntry::Item {
            label,
            enabled,
            danger,
            ..
        } => (label, *enabled, *danger),
        MenuEntry::Submenu { label, entries, .. } => (label, !entries.is_empty(), false),
    };
    let marked = marked && enabled;
    let base = match (marked, danger) {
        (true, true) => solid(style.background),
        (true, false) => style.selection_text,
        (false, true) => style.danger,
        (false, false) => style.text,
    };
    let strength = if enabled { 1.0 } else { 0.4 };
    let colour = fade(base, strength);
    let quiet = if marked {
        fade(base, 0.8)
    } else {
        fade(style.muted, strength)
    };
    let back = match (marked, danger) {
        (true, true) => solid(style.danger),
        (true, false) => style.selection,
        (false, _) => Color::TRANSPARENT,
    };

    let picture = match entry {
        MenuEntry::Item {
            checked: Some(on),
            message: Message::ToggleTag(tag),
            ..
        } => {
            let colour = tags::colour(app, tag);
            if *on {
                tags::ticked(colour, side)
            } else {
                tags::small_dot(colour, side)
            }
        }
        MenuEntry::Item {
            checked: Some(true),
            ..
        } => symbol("check", side, colour),
        MenuEntry::Item {
            checked: Some(false),
            ..
        } => space().width(side).height(side).into(),
        MenuEntry::Item {
            app_icon: Some(name),
            icon,
            ..
        } => themed(app, &[name], icon, side),
        MenuEntry::Item { icon, .. } | MenuEntry::Submenu { icon, .. } => {
            symbol(icon, side, colour)
        }
        MenuEntry::Separator => nothing(),
    };
    let small = shortcut_size(style.size);
    let end: Element<'a> = match entry {
        MenuEntry::Item { shortcut, .. } if !shortcut.is_empty() => label(style, shortcut.as_str())
            .size(small)
            .color(quiet)
            .into(),
        MenuEntry::Submenu { .. } => symbol("chevron-right", side, quiet),
        _ => nothing(),
    };
    container(
        row![
            picture,
            shorten::name(style, title.as_str())
                .colour(colour)
                .width(Length::Fill),
            end,
        ]
        .spacing(SPACE)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .center_y(row_height(style.size))
    .padding([0.0, SPACE])
    .clip(true)
    .style(move |_| rounded(back, (style.radius - 2.0).max(0.0)))
    .into()
}
