use crate::app::message::{Message, PaneMessage};
use crate::app::pane::{Pane, Status, ZOOM_STEPS};
use crate::app::{App, pane_message, status_height};
use crate::ui::compare;
use crate::ui::files::folder_size;
use crate::ui::keyed::press;
use crate::ui::kit::{self, Element, Look, SMALL, filled, nothing};
use crate::ui::shorten;
use crate::ui::space::taken;
use iced::widget::{Id, container, row, tooltip};
use iced::{Alignment, Length, Padding};
use zestfiles_core::entry::Kind;
use zestfiles_core::format::{count, size};
use zestfiles_core::keymap::Command;

const FULL: f32 = 0.95;

pub fn zoom_id() -> Id {
    Id::new("status:zoom")
}

pub fn hidden_id() -> Id {
    Id::new("status:hidden")
}

pub fn filter_id() -> Id {
    Id::new("status:filter")
}

pub fn administrator_id() -> Id {
    Id::new("status:administrator")
}

pub fn locked_id() -> Id {
    Id::new("status:locked")
}

pub fn space_id() -> Id {
    Id::new("status:space")
}

pub fn view(app: &App) -> Element<'_> {
    let style = app.style;
    let pane = app.pane();
    let room = app.window.width / style.size;
    let (name, tail) = summary(app, pane);
    let text = if name.is_empty() {
        shorten::line(style, tail)
    } else {
        shorten::name(style, name).tail(tail)
    };
    container(
        row![
            text.size(style.size * SMALL)
                .colour(if pane.selection.is_empty() {
                    style.muted
                } else {
                    style.text
                })
                .width(Length::Fill),
            marks(app, pane),
            zoom(app, pane, room),
            free(app, pane, room),
        ]
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(status_height(style.size))
    .padding([0, 12])
    .align_y(Alignment::Center)
    .clip(true)
    .style(move |_| filled(style.toolbar))
    .into()
}

pub fn numbers(folders: usize, files: usize) -> String {
    match (folders, files) {
        (0, 0) => "No items".into(),
        (0, files) => count(files, "file", "files"),
        (folders, 0) => count(folders, "folder", "folders"),
        (folders, files) => format!(
            "{}, {}",
            count(folders, "folder", "folders"),
            count(files, "file", "files")
        ),
    }
}

pub fn hidden(app: &App, pane: &Pane) -> usize {
    if pane.shows_hidden(&app.config) {
        0
    } else {
        pane.roots().iter().filter(|entry| entry.hidden).count()
    }
}

fn is_filtered(pane: &Pane) -> bool {
    pane.filter
        .as_ref()
        .is_some_and(|pattern| !pattern.is_empty())
}

fn summary(app: &App, pane: &Pane) -> (String, String) {
    match pane.status {
        Status::Loading if pane.entries.is_empty() => return (String::new(), "Loading".into()),
        Status::Failed(_) => return (String::new(), String::new()),
        _ => {}
    }
    let units = app.config.view.units;
    match pane.selected().as_slice() {
        [] => {}
        [entry] => {
            let tail = match entry.kind {
                Kind::Directory => folder_size(app, pane, entry).map(|text| format!(", {text}")),
                Kind::File if pane.shows_map() => Some(format!(", {}", taken(app, pane, entry))),
                Kind::File => Some(format!(", {}", size(entry.size, units))),
                _ => None,
            };
            let mut tail = tail.unwrap_or_default();
            let mark = pane
                .compared
                .as_ref()
                .and_then(|compared| compared.mark(&entry.path));
            if let Some(mark) = mark {
                tail = format!("{tail}, {}", compare::words(mark));
            }
            return (entry.name.clone(), tail);
        }
        many => {
            let folders = many.iter().filter(|entry| entry.is_dir()).count();
            let files = many.len() - folders;
            if pane.shows_map() {
                let bytes = many.iter().filter_map(|entry| pane.taken(entry)).sum();
                let text = format!(
                    "{} selected, {}",
                    numbers(folders, files),
                    size(bytes, units)
                );
                return (String::new(), text);
            }
            let bytes = many.iter().map(|entry| entry.size).sum();
            let files = match files {
                0 => String::new(),
                files => format!("{} ({})", count(files, "file", "files"), size(bytes, units)),
            };
            let folders = match folders {
                0 => String::new(),
                folders => count(folders, "folder", "folders"),
            };
            let both = if files.is_empty() || folders.is_empty() {
                ""
            } else {
                " and "
            };
            return (String::new(), format!("{folders}{both}{files} selected"));
        }
    }
    if let Some(search) = pane.search.as_ref().filter(|search| search.running) {
        return (
            String::new(),
            format!("Searching, {}", count(pane.found(search), "found", "found")),
        );
    }
    let folders = pane.top().filter(|entry| entry.is_dir()).count();
    let shown = pane.top().count();
    let hidden = hidden(app, pane);
    let filtered = pane.roots().len().saturating_sub(shown + hidden);
    let mut text = numbers(folders, shown - folders);
    if filtered > 0 {
        text.push_str(", ");
        text.push_str(&count(filtered, "filtered out", "filtered out"));
    }
    if hidden > 0 {
        text.push_str(", ");
        text.push_str(&count(hidden, "hidden", "hidden"));
    }
    (String::new(), text)
}

fn marks<'a>(app: &App, pane: &Pane) -> Element<'a> {
    let style = app.style;
    let symbol = (style.size * 0.95).min(status_height(style.size) - 13.0);
    let mark = |shown: bool, id: Id, name: &str, hint: &'static str, message: Option<Message>| {
        if !shown {
            return nothing();
        }
        let content: Element<'a> = match message {
            Some(_) => kit::symbol_button(style, name, symbol, true, message)
                .ring_inside()
                .into(),
            None => container(kit::symbol(name, symbol, style.muted))
                .padding(6)
                .into(),
        };
        container(kit::hint(style, content, hint, tooltip::Position::Top))
            .id(id)
            .padding(Padding::ZERO.left(4))
            .into()
    };
    let everywhere = app.config.view.show_hidden;
    row![
        mark(
            is_filtered(pane),
            filter_id(),
            "view-filter",
            "Only names that match the filter are shown. Click to clear it",
            Some(pane_message(pane.id, PaneMessage::FilterClosed)),
        ),
        mark(
            pane.shows_hidden(&app.config),
            hidden_id(),
            "eye",
            if everywhere {
                "Hidden files are shown. Click to hide them"
            } else if pane.shows_map() {
                "Disk usage includes hidden files"
            } else {
                "The search includes hidden files"
            },
            everywhere.then_some(Message::Command(Command::ToggleHidden)),
        ),
        mark(
            pane.administrator,
            administrator_id(),
            "shield",
            "Changes in this folder are made as administrator. Click to stop this",
            Some(Message::Command(Command::Administrator)),
        ),
        mark(
            app.place_of(pane.location()).is_some()
                && !pane.can_change()
                && pane.status == Status::Ready,
            locked_id(),
            "lock",
            if app.may_administer(pane) {
                "This folder is read-only. Click to change it as administrator"
            } else if pane.folder().is_some() {
                "This folder is read-only"
            } else {
                "Archives are read-only"
            },
            app.may_administer(pane)
                .then_some(Message::Command(Command::Administrator)),
        ),
    ]
    .align_y(Alignment::Center)
    .into()
}

fn zoom<'a>(app: &App, pane: &Pane, room: f32) -> Element<'a> {
    if room < 40.0 {
        return nothing();
    }
    let style = app.style;
    let id = pane.id;
    let step = ZOOM_STEPS
        .iter()
        .enumerate()
        .min_by_key(|(_, step)| step.abs_diff(pane.zoom))
        .map_or(0, |(index, _)| index);
    let last = ZOOM_STEPS.len() - 1;
    container(kit::hint(
        style,
        container(kit::range(
            style,
            0.0..=last as f32,
            step as f32,
            1.0,
            move |value| {
                let step = (value.round() as usize).min(last);
                pane_message(id, PaneMessage::SetZoom(ZOOM_STEPS[step]))
            },
        ))
        .id(zoom_id())
        .width(96),
        format!("Icon size: {}", pane.zoom),
        tooltip::Position::Top,
    ))
    .padding(Padding::ZERO.left(12))
    .into()
}

fn free<'a>(app: &App, pane: &Pane, room: f32) -> Element<'a> {
    let Some(usage) = pane.usage.filter(|usage| usage.total > 0 && room >= 20.0) else {
        return nothing();
    };
    let style = app.style;
    let units = app.config.view.units;
    let colour = if usage.fraction() >= FULL {
        style.danger
    } else {
        style.muted
    };
    let used = format!(
        "{} of {} used",
        size(usage.used(), units),
        size(usage.total, units)
    );
    let content = row![
        kit::small(style, format!("{} free", size(usage.available, units))),
        if room >= 34.0 {
            container(kit::bar(style, usage.fraction(), colour, 4.0))
                .width(64)
                .padding(Padding::ZERO.left(8))
                .into()
        } else {
            nothing()
        },
    ]
    .align_y(Alignment::Center);
    let (content, hint): (Element<'a>, String) = if app.offers_map() {
        let what = if pane.map.is_some() {
            "Click to close disk usage"
        } else {
            "Click to see what takes up the space"
        };
        let button = press(style, content, Some(Message::Command(Command::DiskUsage)))
            .look(Look::Flat)
            .padding([2, 8])
            .ring_inside();
        (button.into(), format!("{used}. {what}"))
    } else {
        (container(content).padding([2, 8]).into(), used)
    };
    container(kit::hint(style, content, hint, tooltip::Position::Top))
        .id(space_id())
        .padding(Padding::ZERO.left(8))
        .into()
}
