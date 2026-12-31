pub mod anchor;
pub mod area;
mod choice;
pub mod chooser;
pub mod clean;
pub mod compare;
pub mod dialogs;
pub mod document;
pub mod drag;
pub mod dropdown;
pub mod duplicates;
pub mod files;
pub mod fit;
pub mod focus;
pub mod fresh;
pub mod hold;
pub mod icons;
pub mod jobs;
pub mod keyed;
pub mod kit;
pub mod measure;
pub mod menu;
pub mod pathbar;
pub mod pointer;
pub mod preview;
pub mod quick_look;
pub mod searchbar;
pub mod searchnotes;
pub mod shorten;
pub mod sidebar;
mod small;
pub mod space;
pub mod spinner;
pub mod splitter;
pub mod statusbar;
pub mod strip;
pub mod style;
pub mod symbols;
pub mod tabs;
pub mod tags;
pub mod toasts;
pub mod toolbar;
mod weight;

use crate::app::App;
use crate::app::ids;
use crate::app::message::{DropZone, Message, SidebarMessage, TabMessage};
use crate::app::pane::Pane;
use focus::Part;
use iced::widget::{column, container, mouse_area, opaque, row, stack};
use iced::{Color, Length, Size};
use kit::{Element, filled, nothing};
use splitter::splitter;

pub fn view(app: &App) -> Element<'_> {
    let style = app.style;
    let interface = &app.config.interface;
    let panels = app.panels();
    let window = app.window.width;

    let (sidebar, sidebar_edge) = if panels.sidebar > 0.0 {
        (
            container(area::part(app, Part::Sidebar, sidebar::view(app)))
                .width(panels.sidebar)
                .height(Length::Fill)
                .clip(true)
                .style(move |_| filled(style.sidebar))
                .into(),
            splitter(
                style,
                |x| Message::Sidebar(SidebarMessage::Resized(x)),
                Some(Message::Sidebar(SidebarMessage::ResizeDone)),
            ),
        )
    } else {
        (nothing(), nothing())
    };
    let (preview, preview_edge) = if panels.preview > 0.0 {
        (
            container(preview::view(app))
                .width(panels.preview)
                .height(Length::Fill)
                .clip(true)
                .style(move |_| filled(style.sidebar))
                .into(),
            splitter(
                style,
                move |x| Message::Sidebar(SidebarMessage::PreviewResized(window - x)),
                Some(Message::Sidebar(SidebarMessage::ResizeDone)),
            ),
        )
    } else {
        (nothing(), nothing())
    };
    let status = if interface.status_bar && !chooser::is_short(app) {
        area::part(app, Part::Status, statusbar::view(app)).into()
    } else {
        nothing()
    };

    let main: Element<'_> = if app.leaving.small {
        area::part(app, Part::Jobs, small::view(app)).into()
    } else {
        column![
            area::part(app, Part::Toolbar, toolbar::view(app)),
            area::part(app, Part::Tabs, tabs::view(app)),
            row![sidebar, sidebar_edge, panes(app), preview_edge, preview].height(Length::Fill),
            area::part(app, Part::Jobs, jobs::view(app)),
            status,
            area::part(app, Part::Chooser, chooser::view(app)),
        ]
        .into()
    };

    stack![
        container(main)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| filled(style.background)),
        app.drag
            .as_ref()
            .map_or_else(nothing, |state| drag::view(app, state)),
        app.quick_look
            .as_ref()
            .map_or_else(nothing, |look| quick_look::view(app, look)),
        app.dialogs.last().map_or_else(nothing, |dialog| {
            opaque(
                stack![
                    mouse_area(
                        container(nothing())
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .style(|_| filled(Color::from_rgba(0.0, 0.0, 0.0, 0.45)))
                    ),
                    container(opaque(area::dialog(app, dialog)))
                        .id(ids::dialog_layer())
                        .center(Length::Fill)
                        .padding(dialogs::margin(app)),
                ]
                .width(Length::Fill)
                .height(Length::Fill),
            )
        }),
        app.menu
            .as_ref()
            .map_or_else(nothing, |open| menu::view(app, open)),
        area::part(app, Part::Notices, toasts::view(app)),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn panes(app: &App) -> Element<'_> {
    let style = app.style;
    let tab = app.tab();
    let panels = app.panels();
    let sidebar = panels.beside(panels.sidebar);
    let preview = panels.beside(panels.preview);
    let width = (app.window.width - sidebar - preview).max(1.0);
    let split = tab.panes.len() > 1;
    let ratio = if split { tab.ratio } else { 1.0 };
    let portion = |share: f32| Length::FillPortion((share * 1000.0).round().max(1.0) as u16);

    let room = |share: f32| Size::new(width * share, app.window.height);
    let first = pane(
        app,
        &tab.panes[0],
        split && tab.focused == 0,
        portion(ratio),
        room(ratio),
    );
    let (edge, second) = match tab.panes.get(1) {
        Some(other) => (
            splitter(
                style,
                move |x| Message::Tab(TabMessage::SplitResized((x - sidebar) / width)),
                None,
            ),
            pane(
                app,
                other,
                tab.focused == 1,
                portion(1.0 - ratio),
                room(1.0 - ratio),
            ),
        ),
        None => (nothing(), nothing()),
    };
    column![
        compare::bar(app, tab, width),
        row![first, edge, second]
            .width(Length::Fill)
            .height(Length::Fill)
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn pane<'a>(app: &'a App, pane: &'a Pane, marked: bool, width: Length, room: Size) -> Element<'a> {
    let style = app.style;
    let accent = if marked {
        style.accent
    } else {
        Color::TRANSPARENT
    };
    column![
        container(nothing())
            .width(Length::Fill)
            .height(if app.tab().panes.len() > 1 { 2.0 } else { 0.0 })
            .style(move |_| filled(accent)),
        area::search(app, pane, searchbar::view(app, pane)),
        container(duplicates::view(
            app,
            pane,
            space::view(app, pane, files::view(app, pane), room),
            room
        ))
        .id(ids::zone(&DropZone::Pane(pane.id)))
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true),
    ]
    .width(width)
    .height(Length::Fill)
    .into()
}
