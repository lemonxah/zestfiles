use crate::app::menu::{Menu, MenuMessage};
use crate::app::message::{Message, PaneMessage, SidebarItem, SidebarMessage};
use crate::app::toolbar::{Tool, commands};
use crate::app::{App, TOOLBAR_HEIGHT, ids, pane_message};
use crate::ui::anchor::anchor;
use crate::ui::hold::hold;
use crate::ui::keyed::{Press, Reply, is_press, keyed, press};
use crate::ui::kit::{
    Element, Look, button_style, fade, filled, hint, nothing, symbol, symbol_button,
};
use crate::ui::style::Style;
use crate::ui::{fit, pathbar};
use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::mouse::Button;
use iced::widget::{button, container, responsive, row, text, tooltip};
use iced::{Alignment, Background, Length, Point, Rectangle};
use zestfiles_core::config::ToolbarItem;
use zestfiles_core::keymap::Command;

const EDGE: f32 = 8.0;
const SPACE: f32 = 2.0;
const HINT_WIDTH: f32 = 360.0;

const FIRST_TO_GO: [ToolbarItem; 14] = [
    ToolbarItem::Terminal,
    ToolbarItem::Hidden,
    ToolbarItem::Reload,
    ToolbarItem::Home,
    ToolbarItem::NewFolder,
    ToolbarItem::Undo,
    ToolbarItem::Preview,
    ToolbarItem::DiskUsage,
    ToolbarItem::SplitView,
    ToolbarItem::ViewMode,
    ToolbarItem::Search,
    ToolbarItem::Forward,
    ToolbarItem::Up,
    ToolbarItem::Back,
];

pub fn symbol_size(style: Style) -> f32 {
    (style.size * 1.25).round()
}

fn square(style: Style) -> f32 {
    symbol_size(style) + 12.0
}

pub fn view(app: &App) -> Element<'_> {
    let style = app.style;
    let mut items = app.toolbar_items();
    if app.pane().location_edit.is_some() && !items.contains(&ToolbarItem::Location) {
        items.push(ToolbarItem::Location);
    }
    if items.is_empty() {
        return nothing();
    }
    container(responsive(move |size| bar(app, &items, size.width)))
        .padding([0.0, EDGE - SPACE])
        .width(Length::Fill)
        .height(TOOLBAR_HEIGHT)
        .style(move |_| filled(style.toolbar))
        .into()
}

struct Plan {
    labels: bool,
    hidden: Vec<ToolbarItem>,
}

fn item_width(app: &App, item: ToolbarItem, labels: bool) -> f32 {
    let style = app.style;
    let one = |label: &str| {
        if labels {
            square(style) + fit::width(style, label) + 8.0
        } else {
            square(style)
        }
    };
    SPACE * 2.0
        + match item {
            ToolbarItem::Location => style.size * 14.0,
            ToolbarItem::Menu => one("Menu"),
            _ => commands(item)
                .iter()
                .map(|command| one(app.tool(*command).label))
                .sum(),
        }
}

fn plan(app: &App, items: &[ToolbarItem], width: f32) -> Plan {
    let total = |labels: bool, hidden: &[ToolbarItem]| -> f32 {
        let more = if hidden.is_empty() {
            0.0
        } else {
            square(app.style) + SPACE * 2.0
        };
        items
            .iter()
            .filter(|item| !hidden.contains(item))
            .map(|item| item_width(app, *item, labels))
            .sum::<f32>()
            + more
    };
    if app.config.interface.toolbar_labels && total(true, &[]) <= width {
        return Plan {
            labels: true,
            hidden: Vec::new(),
        };
    }
    let mut hidden = Vec::new();
    for item in FIRST_TO_GO {
        if total(false, &hidden) <= width {
            break;
        }
        if items.contains(&item) {
            hidden.push(item);
        }
    }
    Plan {
        labels: false,
        hidden,
    }
}

fn bar<'a>(app: &'a App, items: &[ToolbarItem], width: f32) -> Element<'a> {
    let plan = plan(app, items, width);
    let missing: Vec<ToolbarItem> = items
        .iter()
        .filter(|item| plan.hidden.contains(item))
        .copied()
        .collect();
    let mut more = Some(if missing.is_empty() {
        nothing()
    } else {
        spaced(more_button(app, missing))
    });
    let mut children: Vec<Element<'a>> = Vec::with_capacity(items.len() + 1);
    for item in items {
        if *item == ToolbarItem::Menu {
            children.extend(more.take());
        }
        children.push(match item {
            hidden if plan.hidden.contains(hidden) => nothing(),
            ToolbarItem::Location => {
                container(responsive(move |size| pathbar::view(app, size.width)))
                    .padding([0.0, SPACE])
                    .width(Length::Fill)
                    .height(pathbar::height(app.style))
                    .into()
            }
            ToolbarItem::Menu => spaced(menu_button(app, plan.labels)),
            _ => spaced(row(commands(*item)
                .iter()
                .map(|command| tool_button(app, app.tool(*command), plan.labels)))),
        });
    }
    children.extend(more);
    row(children)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn spaced<'a>(content: impl Into<Element<'a>>) -> Element<'a> {
    container(content).padding([0.0, SPACE]).into()
}

fn below(bounds: Rectangle) -> Point {
    Point::new(bounds.x, bounds.y + bounds.height + 4.0)
}

fn named<'a>(style: Style, content: impl Into<Element<'a>>, title: &str) -> Element<'a> {
    hint(
        style,
        content,
        fit::shorten(style, title, HINT_WIDTH).0,
        tooltip::Position::Bottom,
    )
    .into()
}

fn face<'a>(
    style: Style,
    name: &str,
    label: &'static str,
    labelled: bool,
    on: bool,
    message: Option<Message>,
) -> Press<'a> {
    if !labelled {
        return symbol_button(style, name, symbol_size(style), on, message);
    }
    let colour = match (message.is_some(), on) {
        (false, _) => fade(style.text, 0.35),
        (true, true) => style.accent,
        (true, false) => style.text,
    };
    let content = row![
        symbol(name, symbol_size(style), colour),
        text(label)
            .size(style.size)
            .font(style.font)
            .color(colour)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    press(style, container(content).center_y(square(style)), message)
        .padding([0, 7])
        .style(move |_, status| {
            let mut look = button_style(style, Look::Flat, status);
            if on {
                look.background = Some(Background::Color(fade(style.accent, 0.16)));
            }
            if status == button::Status::Disabled {
                look.background = None;
            }
            look
        })
}

pub fn opener<'a>(
    style: Style,
    face: Press<'a>,
    open: impl Fn(Rectangle) -> Message + Clone + 'a,
) -> Element<'a> {
    let by_key = open.clone();
    keyed(style, anchor(face.pointer_only()).on_click(open))
        .on_key(move |stroke| {
            (is_press(stroke.modified, stroke.modifiers)
                || *stroke.key == Key::Named(Named::ArrowDown) && stroke.modifiers.is_empty())
            .then(|| Reply::Stay(by_key(stroke.bounds)))
        })
        .into()
}

fn tool_button(app: &App, tool: Tool, labelled: bool) -> Element<'_> {
    let style = app.style;
    let pane = app.pane().id;
    let steps = matches!(tool.command, Command::Back | Command::Forward);
    let places = steps && tool.message.is_some();
    let Tool {
        command,
        symbol,
        label,
        title,
        on,
        message,
        behind,
    } = tool;
    let visited = move |bounds| {
        let forward = command == Command::Forward;
        let point = below(bounds);
        pane_message(pane, PaneMessage::HistoryMenu { forward, point })
    };
    let mut face = face(style, symbol, label, labelled, on, message);
    if places {
        face = face.on_key(move |stroke| {
            (app.bound(stroke.key, stroke.modified, stroke.modifiers) == Some(Command::Menu))
                .then(|| Reply::Stay(visited(stroke.bounds)))
        });
    }
    let chooses = app.chooser.is_some();
    let content = anchor(face).on_press(move |pressed, _| {
        let target = behind.clone().filter(|_| pressed == Button::Middle)?;
        Some(if chooses {
            Message::Command(command)
        } else {
            Message::Sidebar(SidebarMessage::OpenBehind(SidebarItem::Place(target)))
        })
    });
    let content: Element<'_> = if steps {
        hold(content, visited).when(places).into()
    } else {
        content.into()
    };
    container(named(style, content, &title))
        .id(ids::tool(command))
        .into()
}

fn menu_button(app: &App, labelled: bool) -> Element<'_> {
    let style = app.style;
    let content = opener(
        style,
        face(
            style,
            "menu",
            "Menu",
            labelled,
            false,
            Some(Message::Nothing),
        ),
        |bounds| Message::Menu(MenuMessage::Open(Menu::new(below(bounds), app.main_menu()))),
    );
    container(named(style, content, "Menu"))
        .id(ids::main_menu())
        .into()
}

fn more_button(app: &App, items: Vec<ToolbarItem>) -> Element<'_> {
    let style = app.style;
    let on = items
        .iter()
        .flat_map(|item| commands(*item))
        .any(|command| *command == Command::Search && app.tool(*command).on);
    let content = opener(
        style,
        face(style, "more", "", false, on, Some(Message::Nothing)),
        move |bounds| {
            Message::Menu(MenuMessage::Open(Menu::new(
                below(bounds),
                app.tools_menu(&items),
            )))
        },
    );
    container(named(style, content, "More tools"))
        .id(ids::more_tools())
        .into()
}
