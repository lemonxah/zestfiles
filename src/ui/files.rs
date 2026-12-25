mod carry;
mod columns;
mod empty;
mod fit;
mod full;
mod header;
mod icon;
mod inside;
mod item;
mod marks;
pub mod names;
mod place;
mod watch;

use crate::app::layout::{GROUP_HEADER, Geometry, PADDING, Row};
use crate::app::message::{DropZone, Message, PaneMessage};
use crate::app::pane::Pane;
use crate::app::{App, ids};
use crate::ui::kit::{self, Element, SMALL, fade, nothing, strong};
use crate::ui::pointer::area;
pub use columns::folder_size;
use fit::fit;
pub use full::DELAY;
use iced::border::{Border, Radius};
use iced::widget::{column, container, keyed_column, pin, row, stack};
use iced::{Alignment, Color, Length, Padding, Point, Rectangle, Size};
use item::{GAP, List, MARGIN};
pub use place::{is_arrow, is_grip};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::time::SystemTime;
use watch::Watch;
use zestfiles_core::config::{Column, ViewMode};
use zestfiles_core::format;

pub fn view<'a>(app: &'a App, pane: &'a Pane) -> Element<'a> {
    let id = pane.id;
    let geometry = pane.geometry(&app.config);
    let slots = if geometry.mode == ViewMode::Details {
        columns::slots(&app.config, pane, geometry.cell.width)
    } else {
        Vec::new()
    };
    let header = if geometry.mode == ViewMode::Details {
        header::view(app, pane, &slots)
    } else {
        nothing()
    };
    let rename = rename(app, pane, &geometry, &slots);
    let list = kit::scroll(
        app.style,
        stack![rows(app, pane, &geometry, slots), rename]
            .width(Length::Fill)
            .height(geometry.height),
    )
    .id(ids::files(id))
    .width(Length::Fill)
    .height(Length::Fill)
    .on_scroll(move |viewport| {
        Message::Pane(
            id,
            PaneMessage::Scrolled {
                offset: viewport.absolute_offset().y,
                viewport: viewport.bounds().size(),
            },
        )
    });
    let layers = stack![
        list,
        empty::view(app, pane),
        band(app, pane),
        landing(app, pane)
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .clip(true);
    column![
        header,
        Watch {
            content: area(layers, move |pointer| {
                Message::Pane(id, PaneMessage::Pointer(pointer))
            })
            .into(),
            known: pane.area(),
            placed: Box::new(move |area| Message::Pane(id, PaneMessage::Placed(area))),
            waiting: (pane.is_waiting() && !pane.slow).then(|| {
                (
                    pane.generation,
                    Message::Pane(id, PaneMessage::Slow(pane.generation)),
                )
            }),
        },
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn cut<'a>(app: &'a App, pane: &'a Pane, visible: &[usize]) -> HashSet<&'a OsStr> {
    let Some(files) = app.clipboard.as_ref().filter(|files| files.cut) else {
        return HashSet::new();
    };
    let here: HashSet<&OsStr> = visible
        .iter()
        .filter_map(|index| pane.entry(*index))
        .map(|entry| entry.path.as_os_str())
        .collect();
    files
        .paths
        .iter()
        .map(|path| path.as_os_str())
        .filter(|path| here.contains(path))
        .collect()
}

fn rows<'a>(
    app: &'a App,
    pane: &'a Pane,
    geometry: &Geometry,
    slots: Vec<columns::Slot>,
) -> Element<'a> {
    let rows = geometry.rows(pane.offset, pane.viewport.height);
    let top = rows.first().map_or(0.0, Row::y);
    let visible = geometry.visible(pane.offset, pane.viewport.height);
    let list = List {
        app,
        pane,
        geometry,
        slots,
        cut: cut(app, pane, &visible),
        now: SystemTime::now(),
        active: app.pane().id == pane.id,
    };
    let children = rows.into_iter().map(|part| match part {
        Row::Header { group, .. } => ((true, group), group_header(app, pane, group)),
        Row::Items { range, .. } => (
            (false, range.start),
            row(range.map(|index| list.item(index)))
                .height(geometry.cell.height)
                .into(),
        ),
    });
    container(keyed_column(children).width(Length::Fill))
        .padding(Padding::default().top(top).left(geometry.left))
        .width(Length::Fill)
        .height(geometry.height)
        .into()
}

fn group_header<'a>(app: &'a App, pane: &'a Pane, group: usize) -> Element<'a> {
    let style = app.style;
    let Some(group) = pane.arrangement.groups.get(group) else {
        return nothing();
    };
    let items = group
        .range
        .clone()
        .filter(|index| pane.depth(*index) == 0)
        .count();
    container(
        row![
            fit(style, group.label.as_str()).font(strong(style)),
            fit(style, format::count(items, "item", "items"))
                .size(style.size * SMALL)
                .colour(style.muted),
        ]
        .spacing(GAP)
        .align_y(Alignment::Center),
    )
    .padding(Padding::default().left(MARGIN).right(PADDING).bottom(4))
    .align_y(Alignment::End)
    .width(Length::Fill)
    .height(GROUP_HEADER)
    .into()
}

fn rename<'a>(
    app: &'a App,
    pane: &'a Pane,
    geometry: &Geometry,
    slots: &[columns::Slot],
) -> Element<'a> {
    let Some((rename, index, cell)) = pane.rename.as_ref().and_then(|rename| {
        let index = pane.index_of(&rename.path)?;
        Some((rename, index, geometry.rect(index)?))
    }) else {
        return nothing();
    };
    let style = app.style;
    let id = pane.id;
    let icon = pane.zoom as f32;
    let line = style.size * 1.3;
    let wide = style.size * 16.0;
    let inner = geometry.cell.width * geometry.columns as f32;
    let (place, vertical) = if geometry.mode == ViewMode::Icons {
        let width = wide.max(cell.width - item::INSET * 2.0).min(inner);
        let x = (cell.center_x() - width / 2.0).clamp(geometry.left, geometry.left + inner - width);
        let y = cell.y + item::INSET + 6.0 + icon + 2.0;
        (Rectangle::new(Point::new(x, y), Size::new(width, 0.0)), 4.0)
    } else {
        let (start, room) = match slots.iter().position(|slot| slot.column == Column::Name) {
            Some(at) => (
                slots[..at].iter().map(|slot| slot.width).sum(),
                slots[at].width,
            ),
            None => (item::INSET, cell.width - item::INSET * 2.0),
        };
        let before = MARGIN + place::lead(app, pane, index, room) + icon + GAP - 8.0;
        let needed = crate::ui::fit::width(style, &rename.text) + style.size * 2.0;
        let most = wide
            .min(needed.max(style.size * 6.0))
            .min(cell.width - start - before - 4.0);
        let width = (room - before - 4.0).max(most);
        let vertical = ((cell.height - 2.0 - line) / 2.0).clamp(0.0, 4.0);
        let height = line + vertical * 2.0;
        (
            Rectangle::new(
                Point::new(
                    cell.x + start + before,
                    cell.y + (cell.height - height) / 2.0,
                ),
                Size::new(width, height),
            ),
            vertical,
        )
    };
    pin(
        kit::input(style, ids::rename(id), "", &rename.text, move |text| {
            Message::Pane(id, PaneMessage::RenameEdited(text))
        })
        .on_submit(Message::Pane(id, PaneMessage::RenameSubmitted))
        .padding([vertical, 7.0])
        .width(place.width),
    )
    .position(place.position())
    .into()
}

fn band<'a>(app: &App, pane: &Pane) -> Element<'a> {
    let Some(band) = &pane.band else {
        return nothing();
    };
    let accent = app.style.accent;
    let view = Rectangle::new(
        Point::new(-2.0, -2.0),
        pane.viewport.expand(Size::new(4.0, 4.0)),
    );
    let area = band.area();
    let shown = Rectangle {
        y: area.y - pane.offset.round(),
        ..area
    }
    .intersection(&view);
    let Some(shown) = shown else {
        return nothing();
    };
    pin(container(nothing())
        .id(ids::band(pane.id))
        .width(shown.width)
        .height(shown.height)
        .style(move |_| outlined(accent, 0.15, 2.0)))
    .position(shown.position())
    .into()
}

fn landing<'a>(app: &App, pane: &Pane) -> Element<'a> {
    let lands = app.drag.as_ref().is_some_and(|drag| {
        drag.action.is_some()
            && drag
                .over
                .as_ref()
                .is_some_and(|over| over.zone == DropZone::Pane(pane.id) && over.item.is_none())
    });
    if !lands {
        return nothing();
    }
    let accent = app.style.accent;
    let radius = app.style.radius;
    container(
        container(nothing())
            .id(ids::landing(pane.id))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| outlined(accent, 0.06, radius)),
    )
    .padding(4)
    .into()
}

fn outlined(colour: Color, strength: f32, radius: f32) -> container::Style {
    container::Style {
        border: Border {
            color: colour,
            width: 1.0,
            radius: Radius::from(radius),
        },
        ..kit::filled(fade(colour, strength))
    }
}
