use crate::app::App;
use crate::app::layout::Geometry;
use crate::app::pane::Pane;
use crate::ui::files::columns;
use crate::ui::files::item::{GAP, MARGIN};
use crate::ui::files::names::shown;
use crate::ui::fit;
use iced::Point;
use zestfiles_core::config::{Column, ViewMode};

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
    let Some((rect, entry)) = index.and_then(|index| geometry.rect(index).zip(pane.entry(index)))
    else {
        return false;
    };
    let icon = pane.zoom as f32;
    let slots = columns::slots(&app.config, icon, geometry.cell.width);
    let Some(at) = slots.iter().position(|slot| slot.column == Column::Name) else {
        return false;
    };
    let slot = rect.x + slots[..at].iter().map(|slot| slot.width).sum::<f32>();
    let start = slot + MARGIN;
    let text = fit::width(app.style, &shown(app, entry));
    let end = (start + icon + GAP + text).min(slot + slots[at].width - MARGIN);
    (start..=end).contains(&content.x)
}
