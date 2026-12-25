use crate::app::App;
use crate::app::layout::Geometry;
use crate::app::pane::Pane;
use crate::ui::files::columns::{self, Slot};
use crate::ui::files::item::{GAP, MARGIN};
use crate::ui::files::names::shown;
use crate::ui::fit;
use crate::ui::style::Style;
use iced::Point;
use zestfiles_core::Entry;
use zestfiles_core::config::{Column, ViewMode};

const REACH: f32 = 4.0;

pub fn arrow_size(style: Style) -> f32 {
    (style.size * 1.35).round()
}

pub fn indent(app: &App, pane: &Pane, index: usize, room: f32) -> f32 {
    (pane.depth(index) as f32 * arrow_size(app.style)).min((room / 2.0).round())
}

pub fn lead(app: &App, pane: &Pane, index: usize, room: f32) -> f32 {
    if pane.expands() {
        indent(app, pane, index, room) + arrow_size(app.style)
    } else {
        0.0
    }
}

struct Name<'a> {
    entry: &'a Entry,
    start: f32,
    slot: Slot,
}

fn name<'a>(
    app: &App,
    pane: &'a Pane,
    geometry: &Geometry,
    index: Option<usize>,
) -> Option<Name<'a>> {
    let index = index?;
    let (rect, entry) = geometry.rect(index).zip(pane.entry(index))?;
    let slots = columns::slots(&app.config, pane, geometry.cell.width);
    let at = slots.iter().position(|slot| slot.column == Column::Name)?;
    Some(Name {
        entry,
        start: rect.x + slots[..at].iter().map(|slot| slot.width).sum::<f32>(),
        slot: slots[at],
    })
}

pub fn is_grip(
    app: &App,
    pane: &Pane,
    geometry: &Geometry,
    index: Option<usize>,
    content: Point,
) -> bool {
    if geometry.mode != ViewMode::Details {
        return true;
    }
    let Some((name, index)) = name(app, pane, geometry, index).zip(index) else {
        return false;
    };
    let start = name.start + MARGIN + lead(app, pane, index, name.slot.width);
    let text = fit::width(app.style, &shown(app, name.entry));
    let end = (start + pane.zoom as f32 + GAP + text).min(name.start + name.slot.width - MARGIN);
    (start..=end).contains(&content.x)
}

pub fn is_arrow(
    app: &App,
    pane: &Pane,
    geometry: &Geometry,
    index: Option<usize>,
    content: Point,
) -> bool {
    if !pane.expands() {
        return false;
    }
    let Some((name, index)) = name(app, pane, geometry, index).zip(index) else {
        return false;
    };
    let start = name.start + MARGIN + indent(app, pane, index, name.slot.width);
    name.entry.is_dir() && (start - REACH..start + arrow_size(app.style)).contains(&content.x)
}
