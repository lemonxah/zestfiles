use super::item::{
    Row, action, action_width, boxed, icon_size, marks, path_text, secondary, small_size,
};
use super::{PADDING, ROOMY, note};
use crate::app::App;
use crate::app::message::{SidebarItem, SidebarMessage};
use crate::ui::kit::{self, Element, nothing};
use iced::widget::{column, container, row};
use iced::{Alignment, Length};
use zestfiles_core::devices::{Device, DeviceKind, Usage};
use zestfiles_core::format;

const FULL: f32 = 0.9;
const LETTER: f32 = 0.6;
const BAR: f32 = 32.0;

pub fn devices(app: &App) -> Vec<Element<'_>> {
    if app.sidebar.devices.is_empty() {
        return vec![note(app, "No devices")];
    }
    let rows: Vec<Element<'_>> = app
        .sidebar
        .devices
        .iter()
        .filter(|(device, _)| app.shows_device(device))
        .map(|(device, usage)| view_device(app, device, usage.as_ref()))
        .collect();
    if rows.is_empty() {
        return vec![note(app, "All devices are hidden")];
    }
    rows
}

fn icon(kind: DeviceKind) -> (Vec<String>, &'static str) {
    let (names, symbol): (&[&str], _) = match kind {
        DeviceKind::Internal => (&["drive-harddisk"], "drive"),
        DeviceKind::Removable => (
            &["drive-removable-media", "media-removable"],
            "drive-removable",
        ),
        DeviceKind::Optical => (&["drive-optical", "media-optical"], "drive-optical"),
        DeviceKind::Encrypted => (&["drive-harddisk-encrypted", "drive-harddisk"], "drive"),
        DeviceKind::Phone => (&["phone", "smartphone"], "phone"),
    };
    (names.iter().map(|name| name.to_string()).collect(), symbol)
}

fn view_device<'a>(app: &'a App, device: &'a Device, usage: Option<&Usage>) -> Element<'a> {
    let item = SidebarItem::Device(Box::new(device.clone()));
    let current = marks(app, &item);
    let units = app.config.view.units;
    let mounted = device.mount.is_some();
    let running = app.sidebar.busy.contains(&device.node);
    let crowded = device.locked && app.panels().sidebar < ROOMY;
    let target = || Box::new(device.clone());
    let leave = if crowded || mounted && !app.can_unmount(device) {
        None
    } else if device.ejectable {
        Some(SidebarMessage::Eject(target()))
    } else {
        mounted.then(|| SidebarMessage::Unmount(target()))
    };
    let below = match usage {
        Some(usage) if mounted && usage.total > 0 => {
            let end = if running || leave.is_some() {
                action_width(app)
            } else {
                0.0
            };
            let taken = PADDING * 5.0 + icon_size(app) + end;
            let room = app.panels().sidebar - taken;
            view_usage(app, usage, current, room)
        }
        _ => nothing(),
    };

    let lock = if device.locked {
        boxed(
            app,
            kit::symbol("lock", small_size(app), secondary(app, current)),
        )
    } else {
        nothing()
    };
    let mut hint = vec![device.label.clone(), path_text(&device.node)];
    if let Some(mount) = &device.mount {
        hint[1] = path_text(mount);
    }
    if let Some(usage) = usage.filter(|usage| usage.total > 0) {
        hint.push(format!(
            "{} free of {}",
            format::size(usage.available, units),
            format::size(usage.total, units)
        ));
    } else if device.size > 0 {
        hint.push(format::size(device.size, units));
    }

    let (names, symbol) = icon(device.kind);
    let mut view = Row::marked(app, &device.label, item, current).icon(names, symbol);
    if let Some(mount) = &device.mount {
        view = view.folder(mount);
    }
    view.hint(hint.join("\n"))
        .below(below)
        .end(
            row![lock, action(app, &device.node, running, leave)]
                .align_y(Alignment::Center)
                .into(),
        )
        .view()
}

fn view_usage<'a>(app: &App, usage: &Usage, current: bool, room: f32) -> Element<'a> {
    let style = app.style;
    let fraction = usage.fraction();
    let colour = if fraction >= FULL {
        style.danger
    } else {
        style.accent
    };
    let free = format!(
        "{} free",
        format::size(usage.available, app.config.view.units)
    );
    let wide = free.chars().count() as f32 * small_size(app) * LETTER;
    let bar = container(kit::bar(style, fraction, colour, 4.0)).width(Length::Fill);
    let free = kit::small(style, free).color(secondary(app, current));
    if room >= wide + BAR {
        row![bar, free]
            .spacing(PADDING)
            .align_y(Alignment::Center)
            .into()
    } else if room >= wide {
        column![container(bar).padding([2, 0]), free].into()
    } else {
        container(bar).padding([2, 0]).into()
    }
}
