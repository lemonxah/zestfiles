use crate::app::menu::{Menu, MenuMessage};
use crate::app::menus::item;
use crate::app::message::{DropZone, Message, OpenIn, PaneMessage, SidebarItem, SidebarMessage};
use crate::app::pane::{LocationEdit, Pane};
use crate::app::{App, ids, pane_message};
use crate::ui::anchor::anchor;
use crate::ui::area;
use crate::ui::dropdown::dropdown;
use crate::ui::fit;
use crate::ui::focus::{self, Part};
use crate::ui::keyed::{Reply, press};
use crate::ui::kit::{
    CONTROL_HEIGHT, Element, Look, button_style, fade, hint, input, label, muted, nothing, panel,
    rounded, scroll, strong, symbol, wrapped,
};
use crate::ui::style::Style;
use crate::ui::toolbar::opener;
use iced::border::{Border, Radius};
use iced::mouse::{Button, Interaction};
use iced::widget::{button, column, container, mouse_area, row, space, text, tooltip};
use iced::{Alignment, Background, Length, Padding, Point, Rectangle};
use std::path::Path;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::{Crumb, Location, crumbs};
use zestfiles_core::vcs::{Repository, Status};

const INSET: f32 = 2.0;
const PAD: f32 = 8.0;
const FREE: f32 = 32.0;
const LIST_ROWS: f32 = 8.0;
const LIST_PAD: f32 = 4.0;

pub fn height(style: Style) -> f32 {
    (fit::line_height(style) + 12.0).max(CONTROL_HEIGHT)
}

pub fn symbol_for(location: &Location, home: &Path) -> &'static str {
    match location {
        Location::Path(path) if path == home => "go-home",
        Location::Path(path) if path.parent().is_none() => "drive",
        Location::Path(_) => "folder",
        Location::Trash => "user-trash",
        Location::Recent => "clock",
        Location::Network => "network",
        Location::Search { .. } => "edit-find",
        Location::Tag(_) => "tag",
        Location::Largest(_) => "chart-pie",
        Location::Duplicates(_) => "duplicates",
        Location::Archive { inside, .. } if inside.as_os_str().is_empty() => "package-x-generic",
        Location::Archive { .. } => "folder",
    }
}

pub fn view(app: &App, width: f32) -> Element<'_> {
    let pane = app.pane();
    let tall = height(app.style);
    let content = match &pane.location_edit {
        Some(edit) => address(app, pane, edit),
        None => places(app, pane, width),
    };
    let bar = container(area::part(app, Part::Path, content))
        .id(ids::path_bar())
        .width(Length::Fill)
        .height(tall);
    let Some(edit) = &pane.location_edit else {
        return dropdown(bar, None).into();
    };
    let covered = app.menu.is_some() || !app.dialogs.is_empty();
    let list = (!covered && !edit.completions.is_empty())
        .then(|| completions(app, pane, edit, width.max(240.0)));
    let row = row_height(app.style);
    let reveal = edit
        .highlighted
        .map(|index| ((index as f32 - LIST_ROWS / 2.0 + 0.5) * row).max(0.0));
    dropdown(bar, list)
        .reveal(ids::completions(), reveal)
        .on_press_outside(pane_message(pane.id, PaneMessage::LocationClosed))
        .into()
}

fn address<'a>(app: &'a App, pane: &'a Pane, edit: &'a LocationEdit) -> Element<'a> {
    let style = app.style;
    let id = pane.id;
    let space = (height(style) - style.size * 1.3) / 2.0;
    input(
        style,
        ids::location(id),
        "Folder or address",
        &edit.text,
        move |text| pane_message(id, PaneMessage::LocationEdited(text)),
    )
    .padding([space, 10.0])
    .on_submit(pane_message(id, PaneMessage::LocationSubmitted))
    .into()
}

fn row_height(style: Style) -> f32 {
    fit::line_height(style) + 10.0
}

fn completions<'a>(
    app: &'a App,
    pane: &'a Pane,
    edit: &'a LocationEdit,
    width: f32,
) -> Element<'a> {
    let style = app.style;
    let id = pane.id;
    let tall = row_height(style);
    let limit = (width - style.size - 48.0).max(style.size);
    let rows = edit.completions.iter().enumerate().map(|(index, path)| {
        let chosen = edit.highlighted == Some(index);
        let name = path
            .trim_end_matches('/')
            .rsplit('/')
            .next()
            .unwrap_or_default();
        let (look, colour, tint) = if chosen {
            (Look::Selected, style.selection_text, style.selection_text)
        } else {
            (Look::Flat, style.text, style.muted)
        };
        press(
            style,
            container(
                row![
                    symbol("folder", style.size, tint),
                    label(style, fit::shorten(style, name, limit).0).color(colour),
                ]
                .spacing(PAD)
                .align_y(Alignment::Center),
            )
            .center_y(Length::Fill),
            Some(pane_message(
                id,
                PaneMessage::CompletionPicked(path.clone()),
            )),
        )
        .padding([0.0, PAD])
        .width(Length::Fill)
        .height(tall)
        .look(look)
        .pointer_only()
        .into()
    });
    container(
        container(
            scroll(style, column(rows))
                .spacing(0)
                .id(ids::completions()),
        )
        .max_height(tall * LIST_ROWS),
    )
    .padding(LIST_PAD)
    .width(Length::Fill)
    .style(move |_| panel(style))
    .into()
}

fn places<'a>(app: &'a App, pane: &'a Pane, width: f32) -> Element<'a> {
    let style = app.style;
    let id = pane.id;
    let location = pane.location();
    let least = style.size * 12.0;
    let (branch, taken) = match &pane.repository {
        Some(repository) if !repository.branch.is_empty() && width > least * 1.5 => {
            branch(style, repository, (width - least).min(style.size * 14.0))
        }
        _ => (nothing(), 0.0),
    };
    let room = (width - taken - FREE - INSET * 2.0).max(style.size * 2.0);
    let trail = match location {
        Location::Path(path) => trail(app, crumbs(path, &app.env.home), room),
        Location::Archive { .. } => {
            let place = app.place_of(location).unwrap_or_default();
            trail(app, crumbs(&place, &app.env.home), room)
        }
        special => {
            let bold = Style {
                font: strong(style),
                ..style
            };
            let title = special.title(&app.env.home);
            row![
                space().width(PAD),
                symbol(symbol_for(special, &app.env.home), style.size, style.muted),
                space().width(6),
                label(bold, fit::shorten(bold, &title, room - style.size * 2.0).0),
            ]
            .align_y(Alignment::Center)
            .into()
        }
    };
    let content = container(
        row![trail, space().width(Length::Fill), branch]
            .align_y(Alignment::Center)
            .height(Length::Fill),
    )
    .padding(INSET)
    .width(Length::Fill)
    .height(Length::Fill)
    .clip(true)
    .style(move |_| rounded(style.surface, style.radius));
    anchor(mouse_area(content).interaction(Interaction::Text))
        .on_press(move |button, point| match button {
            Button::Left => Some(pane_message(id, PaneMessage::LocationEdit)),
            Button::Right => Some(open_menu(
                point,
                match pane.folder() {
                    Some(folder) => app.folder_menu(folder),
                    None => vec![item(
                        "Edit location",
                        "document-edit",
                        Message::Command(Command::EditLocation),
                    )],
                },
            )),
            _ => None,
        })
        .into()
}

fn open_menu(point: Point, entries: Vec<crate::app::menu::MenuEntry>) -> Message {
    Message::Menu(MenuMessage::Open(Menu::new(point, entries)))
}

fn below(bounds: Rectangle) -> Point {
    Point::new(bounds.x, bounds.y + bounds.height + INSET + 4.0)
}

struct Step {
    crumb: Crumb,
    text: String,
    width: f32,
    current: bool,
    symbol: Option<&'static str>,
}

fn trail(app: &App, crumbs: Vec<Crumb>, room: f32) -> Element<'_> {
    let style = app.style;
    let bold = Style {
        font: strong(style),
        ..style
    };
    let mark = style.size;
    let more = height(style) - INSET * 2.0;
    let count = crumbs.len();
    let mut steps: Vec<Step> = crumbs
        .into_iter()
        .enumerate()
        .map(|(index, crumb)| {
            let current = index + 1 == count;
            let symbol = (index == 0).then(|| {
                if crumb.path == app.env.home {
                    "go-home"
                } else {
                    "drive"
                }
            });
            let extra = PAD * 2.0 + symbol.map_or(0.0, |_| style.size + 6.0);
            let limit = if current {
                room
            } else {
                (room * 0.4).min(style.size * 14.0)
            };
            let face = if current { bold } else { style };
            let (text, width) = fit::shorten(face, &crumb.label, (limit - extra).max(style.size));
            Step {
                crumb,
                text,
                width: width + extra,
                current,
                symbol,
            }
        })
        .collect();
    let mut taken = -mark;
    let mut first = count;
    for (index, step) in steps.iter().enumerate().rev() {
        let hidden = if index == 0 { 0.0 } else { more + mark };
        if index + 1 < count && taken + mark + step.width + hidden > room {
            break;
        }
        taken += mark + step.width;
        first = index;
    }
    let shown = steps.split_off(first);
    let hidden: Vec<Crumb> = steps.into_iter().map(|step| step.crumb).collect();
    let limit = if hidden.is_empty() {
        room
    } else {
        room - more - mark
    };
    let mut children: Vec<Element<'_>> = Vec::with_capacity(shown.len() * 2 + 2);
    if !hidden.is_empty() {
        children.push(hidden_button(app, hidden, more));
        children.push(separator(style));
    }
    for (index, mut step) in shown.into_iter().enumerate() {
        if index > 0 {
            children.push(separator(style));
        }
        if step.current && step.width > limit {
            (step.text, _) =
                fit::shorten(bold, &step.crumb.label, (limit - PAD * 2.0).max(style.size));
        }
        children.push(crumb(app, step));
    }
    row(children).align_y(Alignment::Center).into()
}

fn separator<'a>(style: Style) -> Element<'a> {
    symbol("chevron-right", style.size, fade(style.muted, 0.7))
}

fn inner_radius(style: Style) -> Radius {
    Radius::from((style.radius - INSET).max(0.0))
}

fn hidden_button(app: &App, hidden: Vec<Crumb>, size: f32) -> Element<'_> {
    let style = app.style;
    let face = press(
        style,
        container(symbol("more", style.size, style.muted)).center(Length::Fill),
        Some(Message::Nothing),
    )
    .padding(0)
    .width(size)
    .height(size)
    .style(move |_, status| {
        let mut look = button_style(style, Look::Flat, status);
        look.border.radius = inner_radius(style);
        look
    });
    let button = opener(style, face, move |bounds| {
        open_menu(
            below(bounds),
            hidden
                .iter()
                .map(|crumb| {
                    item(
                        fit::single_line(&crumb.label),
                        symbol_for(&Location::Path(crumb.path.clone()), &app.env.home),
                        Message::Go(OpenIn::Here, Location::Path(crumb.path.clone())),
                    )
                })
                .collect(),
        )
    });
    container(hint(
        style,
        button,
        "Parent folders",
        tooltip::Position::Bottom,
    ))
    .id(ids::hidden_folders())
    .into()
}

fn crumb(app: &App, step: Step) -> Element<'_> {
    let style = app.style;
    let Step {
        crumb: Crumb { label: name, path },
        text: shown,
        current,
        symbol: mark,
        ..
    } = step;
    let zone = DropZone::Folder(path.clone());
    let over = app
        .drag
        .as_ref()
        .and_then(|drag| drag.over.as_ref())
        .is_some_and(|target| target.zone == zone);
    let whole = shown == fit::single_line(&name);
    let face = text(shown)
        .size(style.size)
        .font(if current { strong(style) } else { style.font })
        .wrapping(text::Wrapping::None);
    let content = match mark {
        Some(mark) => container(
            row![symbol(mark, style.size, style.muted), face]
                .spacing(6)
                .align_y(Alignment::Center),
        ),
        None => container(face),
    };
    let target = path.clone();
    let go = move |open| Message::Go(open, Location::Path(target.clone()));
    let folder = path.clone();
    let mut button = press(
        style,
        content.center_y(Length::Fill),
        Some(go(OpenIn::Here)),
    )
    .padding([0.0, PAD])
    .height(height(style) - INSET * 2.0)
    .leaves()
    .ring_inside()
    .on_key(move |stroke| {
        Some(
            match app.bound(stroke.key, stroke.modified, stroke.modifiers)? {
                Command::Open => Reply::Leave(go(OpenIn::Here)),
                Command::OpenInNewTab => Reply::Leave(go(OpenIn::NewTab)),
                Command::OpenInNewWindow => Reply::Leave(go(OpenIn::NewWindow)),
                Command::OpenInOtherPane => Reply::Leave(go(OpenIn::OtherPane)),
                Command::Rename => {
                    Reply::Stay(app.rename_message(&SidebarItem::Folder(folder.clone()))?)
                }
                Command::Menu => {
                    Reply::Stay(open_menu(below(stroke.bounds), app.folder_menu(&folder)))
                }
                _ => return None,
            },
        )
    })
    .style(move |_, status| {
        let mut look = button_style(style, Look::Flat, status);
        if !current && !over && status == button::Status::Active {
            look.text_color = style.muted;
        }
        look.border.radius = inner_radius(style);
        if over {
            look.background = Some(Background::Color(fade(style.accent, 0.2)));
            look.border = Border {
                color: style.accent,
                width: 1.0,
                radius: inner_radius(style),
            };
        }
        look
    });
    if current {
        button = button.id(focus::here());
    }
    let button = anchor(button).on_press(move |pressed, point| match pressed {
        Button::Middle => Some(Message::Sidebar(SidebarMessage::OpenBehind(
            SidebarItem::Folder(path.clone()),
        ))),
        Button::Right => Some(open_menu(point, app.folder_menu(&path))),
        _ => None,
    });
    let content: Element<'_> = if whole {
        button.into()
    } else {
        tooltip(
            button,
            container(wrapped(style, fit::single_line(&name).into_owned()))
                .padding([4, 8])
                .max_width(360)
                .style(move |_| panel(style)),
            tooltip::Position::Bottom,
        )
        .gap(4)
        .delay(std::time::Duration::from_millis(500))
        .into()
    };
    container(content).id(ids::zone(&zone)).into()
}

fn branch<'a>(style: Style, repository: &Repository, limit: f32) -> (Element<'a>, f32) {
    const DOT: f32 = 6.0;
    let changed = repository
        .statuses
        .values()
        .any(|status| *status != Status::Ignored);
    let extra = PAD * 2.0 + style.size + 4.0 + if changed { DOT + 6.0 } else { 0.0 };
    let (name, width) = fit::shorten(style, &repository.branch, limit - extra);
    let mut about = format!("On branch {}", fit::single_line(&repository.branch));
    if changed {
        about.push_str(", with changes");
    }
    for (count, side) in [(repository.ahead, "ahead"), (repository.behind, "behind")] {
        if count > 0 {
            about.push_str(&format!(", {count} {side}"));
        }
    }
    let dot = if changed {
        container(
            container(nothing())
                .width(DOT)
                .height(DOT)
                .style(move |_| rounded(style.warning, DOT / 2.0)),
        )
        .padding(Padding {
            left: 6.0,
            ..Padding::ZERO
        })
        .into()
    } else {
        nothing()
    };
    let content = container(
        row![
            symbol("git-branch", style.size, style.muted),
            space().width(4),
            muted(style, name),
            dot,
        ]
        .align_y(Alignment::Center),
    )
    .id(ids::branch())
    .padding([0.0, PAD]);
    (
        hint(style, content, about, tooltip::Position::Bottom).into(),
        width + extra,
    )
}
