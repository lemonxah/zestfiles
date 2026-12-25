mod devices;
mod frame;
pub mod ids;
mod item;
mod network;
mod places;
mod searches;

mod short;
mod sort;
mod spinner;
pub mod tags;

use crate::app::App;
use crate::app::hidden::HiddenMessage;
use crate::app::menus::section_title;
use crate::app::message::{DropZone, Message, SidebarMessage};
use crate::ui::keyed::{Reply, press};
use crate::ui::kit::{self, Element, nothing};
use iced::border::Border;
use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::widget::{column, container, mouse_area, row};
use iced::{Alignment, Color, Length, Padding, Point};
use std::path::Path;
use zestfiles_core::config::Section;
use zestfiles_core::keymap::Command;

pub const PADDING: f32 = 8.0;
pub const ROOMY: f32 = 180.0;

pub fn view(app: &App) -> Element<'_> {
    let interface = &app.config.interface;
    let missing = interface.tree && !interface.sections.contains(&Section::Places);
    let untagged = app.chooser.is_some() && app.config.tags.is_empty();
    let follow = places::followed(app);
    let in_the_tree = follow.is_some()
        && follow.as_deref() == app.pane().folder()
        && !app.sidebar.collapsed.contains(&Section::Places);
    app.sidebar.marked.set(in_the_tree);
    let sections = missing
        .then_some(Section::Places)
        .into_iter()
        .chain(interface.sections.iter().copied())
        .filter(|section| *section != Section::Tags || !untagged)
        .map(|section| view_section(app, section, follow.as_deref()))
        .collect::<Vec<_>>();
    let sections = kit::scroll(
        app.style,
        column(sections)
            .spacing(12)
            .padding(PADDING)
            .width(Length::Fill),
    )
    .id(ids::scroll())
    .width(Length::Fill)
    .height(Length::Fill);
    let menu = HiddenMessage::Menu(Point::ORIGIN);
    frame::frame(
        mouse_area(sections).on_right_press(Message::Sidebar(SidebarMessage::Hidden(menu))),
        follow,
    )
}

fn view_section<'a>(app: &'a App, section: Section, follow: Option<&Path>) -> Element<'a> {
    let style = app.style;
    let open = !app.sidebar.collapsed.contains(&section);
    let rows = if open {
        match section {
            Section::Places => places::places(app, follow),
            Section::Bookmarks if app.sidebar.bookmarks.is_empty() => {
                let found: Vec<_> = searches::searches(app).collect();
                if found.is_empty() {
                    places::bookmarks(app)
                } else {
                    found
                }
            }
            Section::Bookmarks => {
                let mut rows = places::bookmarks(app);
                rows.extend(searches::searches(app));
                rows
            }
            Section::Devices => devices::devices(app),
            Section::Network => network::network(app),
            Section::Tags => tags::tags(app),
        }
    } else {
        Vec::new()
    };
    let action = match section {
        Section::Network => network::search(app),
        _ => nothing(),
    };
    let content = column![
        row![title(app, section, open), action]
            .padding(Padding::default().right(PADDING))
            .align_y(Alignment::Center),
        column(rows).width(Length::Fill),
    ]
    .width(Length::Fill);

    let zone = DropZone::Bookmarks;
    let bookmarks = section == Section::Bookmarks;
    let over = bookmarks && item::is_over(app, &zone);
    let content = container(content).style(move |_| container::Style {
        border: Border {
            color: if over {
                style.accent
            } else {
                Color::TRANSPARENT
            },
            width: if over { 1.0 } else { 0.0 },
            radius: style.radius.into(),
        },
        ..kit::filled(if over {
            kit::fade(style.accent, 0.12)
        } else {
            Color::TRANSPARENT
        })
    });
    if bookmarks {
        content.id(crate::app::ids::zone(&zone)).into()
    } else {
        content.into()
    }
}

fn title(app: &App, section: Section, open: bool) -> Element<'_> {
    let style = app.style;
    let chevron = if open {
        "chevron-down"
    } else {
        "chevron-right"
    };
    let content = row![
        kit::small(style, section_title(section)).font(kit::strong(style)),
        kit::symbol(
            chevron,
            style.size * kit::SMALL,
            kit::fade(style.muted, 0.7)
        ),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    let toggle = Message::Sidebar(SidebarMessage::ToggleSection(section));
    container(
        press(style, content, Some(toggle.clone()))
            .width(Length::Fill)
            .padding([4.0, PADDING])
            .look(kit::Look::Flat)
            .ring_inside()
            .on_key(move |stroke| {
                let folds = match stroke.key {
                    Key::Named(Named::ArrowRight) => !open,
                    Key::Named(Named::ArrowLeft) => open,
                    _ => false,
                };
                if folds && stroke.modifiers.is_empty() {
                    return Some(Reply::Stay(toggle.clone()));
                }
                let bound = app.bound(stroke.key, stroke.modified, stroke.modifiers);
                (bound == Some(Command::Menu)).then(|| {
                    let below = Point::new(
                        stroke.bounds.x + PADDING * 2.0,
                        stroke.bounds.y + stroke.bounds.height,
                    );
                    let menu = HiddenMessage::Menu(below);
                    Reply::Stay(Message::Sidebar(SidebarMessage::Hidden(menu)))
                })
            }),
    )
    .id(ids::title(section))
    .width(Length::Fill)
    .into()
}

fn note<'a>(app: &App, text: &str) -> Element<'a> {
    let style = app.style;
    container(
        kit::wrapped(style, text.to_owned())
            .size(style.size * kit::SMALL)
            .color(kit::fade(style.muted, 0.8)),
    )
    .padding([4.0, PADDING])
    .width(Length::Fill)
    .into()
}
