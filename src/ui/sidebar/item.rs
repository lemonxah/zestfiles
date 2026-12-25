use super::short::short;
use super::spinner::spinner;
use super::{PADDING, ids};
use crate::app::App;
use crate::app::message::{DropZone, Message, OpenIn, SidebarItem, SidebarMessage};
use crate::ui::focus;
use crate::ui::icons::Icon;
use crate::ui::keyed::{Reply, Stroke, press};
use crate::ui::kit::{self, Element, Look, nothing};
use crate::ui::style::Style;
use iced::border::Border;
use iced::keyboard::Key;
use iced::keyboard::key::Named;
use iced::widget::{
    button, column, container, image, mouse_area, row, space, svg, tooltip::Position,
};
use iced::{Alignment, Background, Color, ContentFit, Length, Padding, Point};
use std::path::{Path, PathBuf};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;

const FADED: f32 = 0.45;
const GAP: f32 = 4.0;

pub struct Row<'a> {
    app: &'a App,
    name: String,
    item: Option<SidebarItem>,
    press: Message,
    icons: Vec<String>,
    symbol: &'static str,
    mark: Option<Element<'a>>,
    hint: String,
    zone: Option<DropZone>,
    current: bool,
    faded: bool,
    followed: bool,
    branch: Option<(PathBuf, bool)>,
    lead: Element<'a>,
    below: Element<'a>,
    end: Element<'a>,
}

pub fn is_over(app: &App, zone: &DropZone) -> bool {
    app.drag.as_ref().is_some_and(|drag| {
        drag.action.is_some() && drag.over.as_ref().is_some_and(|over| over.zone == *zone)
    })
}

pub fn path_text(path: &Path) -> String {
    path.display()
        .to_string()
        .replace(|letter: char| letter.is_control(), " ")
}

pub fn marks(app: &App, item: &SidebarItem) -> bool {
    app.is_current_place(item) && !app.sidebar.marked.replace(true)
}

impl<'a> Row<'a> {
    pub fn new(app: &'a App, name: impl Into<String>, item: SidebarItem) -> Self {
        let current = marks(app, &item);
        Self::marked(app, name, item, current)
    }

    pub fn marked(app: &'a App, name: impl Into<String>, item: SidebarItem, current: bool) -> Self {
        let press = Message::Sidebar(SidebarMessage::Open(OpenIn::Here, item.clone()));
        Self {
            current,
            item: Some(item),
            ..Self::plain(app, name, press)
        }
    }

    pub fn plain(app: &'a App, name: impl Into<String>, press: Message) -> Self {
        Self {
            app,
            name: name.into(),
            item: None,
            press,
            icons: Vec::new(),
            symbol: "folder",
            mark: None,
            hint: String::new(),
            zone: None,
            current: false,
            faded: false,
            followed: false,
            branch: None,
            lead: nothing(),
            below: nothing(),
            end: nothing(),
        }
    }

    pub fn place(app: &'a App, name: impl Into<String>, location: Location) -> Self {
        Self::new(app, name, SidebarItem::Place(location))
    }

    pub fn icon(mut self, names: Vec<String>, symbol: &'static str) -> Self {
        self.icons = names;
        self.symbol = symbol;
        self
    }

    pub fn mark(mut self, mark: Element<'a>) -> Self {
        self.mark = Some(mark);
        self
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = hint.into();
        self
    }

    pub fn zone(mut self, zone: DropZone) -> Self {
        self.zone = Some(zone);
        self
    }

    pub fn folder(self, path: &Path) -> Self {
        self.hint(path_text(path))
            .zone(DropZone::Folder(path.to_path_buf()))
    }

    pub fn faded(mut self, faded: bool) -> Self {
        self.faded = faded;
        self
    }

    pub fn followed(mut self, followed: bool) -> Self {
        self.followed = followed;
        self
    }

    pub fn branch(mut self, folder: &Path, open: bool) -> Self {
        self.branch = Some((folder.to_path_buf(), open));
        self
    }

    pub fn lead(mut self, lead: Element<'a>) -> Self {
        self.lead = lead;
        self
    }

    pub fn below(mut self, below: Element<'a>) -> Self {
        self.below = below;
        self
    }

    pub fn end(mut self, end: Element<'a>) -> Self {
        self.end = end;
        self
    }

    fn picture(&mut self, opacity: f32) -> Element<'a> {
        if let Some(mark) = self.mark.take() {
            return mark;
        }
        let style = self.app.style;
        let size = icon_size(self.app);
        let names: Vec<&str> = self.icons.iter().map(String::as_str).collect();
        match self.app.icons.find(&names, size.ceil() as u32) {
            Some(Icon::Svg(handle)) => svg(handle).width(size).height(size).opacity(opacity).into(),
            Some(Icon::Image(handle)) => image(handle)
                .width(size)
                .height(size)
                .content_fit(ContentFit::Contain)
                .opacity(opacity)
                .into(),
            None => {
                let colour = if self.current {
                    style.selection_text
                } else {
                    style.muted
                };
                kit::symbol(self.symbol, size, kit::fade(colour, opacity))
            }
        }
    }

    pub fn view(mut self) -> Element<'a> {
        let style = self.app.style;
        let current = self.current;
        let over = self
            .zone
            .as_ref()
            .is_some_and(|zone| is_over(self.app, zone));
        let opacity = if self.faded { FADED } else { 1.0 };
        let colour = if current {
            style.selection_text
        } else {
            style.text
        };
        let picture = self.picture(opacity);
        let name = short(
            &self.name,
            style.size,
            style.font,
            Some(kit::fade(colour, opacity)),
        );
        let content = row![
            self.lead,
            row![
                picture,
                column![name, self.below].width(Length::Fill).spacing(2),
            ]
            .spacing(PADDING)
            .width(Length::Fill)
            .align_y(Alignment::Center),
            self.end,
        ]
        .align_y(Alignment::Center);

        let app = self.app;
        let (item, branch) = (self.item.clone(), self.branch);
        let mut press = press(style, content, Some(self.press))
            .width(Length::Fill)
            .padding([4.0, PADDING])
            .leaves()
            .ring_inside()
            .on_key(move |stroke| by_key(app, item.as_ref(), branch.as_ref(), stroke))
            .style(move |_, status| {
                let look = if current { Look::Selected } else { Look::Flat };
                let plain = kit::button_style(style, look, status);
                if over {
                    button::Style {
                        background: Some(Background::Color(kit::fade(style.accent, 0.2))),
                        border: Border {
                            color: style.accent,
                            width: 1.0,
                            radius: style.radius.into(),
                        },
                        ..plain
                    }
                } else {
                    plain
                }
            });
        if current {
            press = press.id(focus::here());
        }
        let press = match self.item {
            Some(item) => mouse_area(press)
                .on_middle_press(Message::Sidebar(SidebarMessage::OpenBehind(item.clone())))
                .on_right_press(Message::Sidebar(SidebarMessage::Menu(item, Point::ORIGIN))),
            None => mouse_area(press),
        };
        let press: Element<'a> = if self.hint.is_empty() {
            press.into()
        } else {
            kit::hint(style, press, self.hint, Position::Right).into()
        };
        let mut inner = container(press);
        if self.followed {
            inner = inner.id(ids::followed());
        }
        let mut outer = container(inner);
        if let Some(zone) = &self.zone {
            outer = outer.id(crate::app::ids::zone(zone));
        }
        outer.width(Length::Fill).into()
    }
}

fn by_key(
    app: &App,
    item: Option<&SidebarItem>,
    branch: Option<&(PathBuf, bool)>,
    stroke: &Stroke<'_>,
) -> Option<Reply> {
    let arrow = match stroke.key {
        Key::Named(Named::ArrowRight) => Some(true),
        Key::Named(Named::ArrowLeft) => Some(false),
        _ => None,
    };
    if let (Some(opens), Some((folder, open)), true) = (arrow, branch, stroke.modifiers.is_empty())
    {
        return (opens != *open)
            .then(|| Reply::Stay(Message::Sidebar(SidebarMessage::TreeToggle(folder.clone()))));
    }
    let item = item?;
    let open = |way| {
        Some(Reply::Leave(Message::Sidebar(SidebarMessage::Open(
            way,
            item.clone(),
        ))))
    };
    match app.bound(stroke.key, stroke.modified, stroke.modifiers)? {
        Command::Open => open(OpenIn::Here),
        Command::OpenInNewTab => open(OpenIn::NewTab),
        Command::OpenInNewWindow => open(OpenIn::NewWindow),
        Command::OpenInOtherPane => open(OpenIn::OtherPane),
        Command::Mount => Some(Reply::Stay(
            app.mount_message(item)
                .map_or(Message::Nothing, Message::Sidebar),
        )),
        Command::Rename => app.rename_message(item).map(Reply::Stay),
        Command::Menu => {
            let row = stroke.bounds;
            let below = Point::new(row.x + PADDING * 2.0, row.y + row.height);
            Some(Reply::Stay(Message::Sidebar(SidebarMessage::Menu(
                item.clone(),
                below,
            ))))
        }
        _ => None,
    }
}

pub fn icon_size(app: &App) -> f32 {
    app.config.interface.sidebar_icon_size as f32
}

pub fn small_size(app: &App) -> f32 {
    app.style.size * kit::SMALL
}

pub fn secondary(app: &App, current: bool) -> Color {
    if current {
        kit::fade(app.style.selection_text, 0.8)
    } else {
        app.style.muted
    }
}

pub fn line_height(app: &App) -> f32 {
    icon_size(app).max(app.style.size * 1.3)
}

pub fn tool_width(app: &App) -> f32 {
    small_size(app) + 12.0
}

pub fn action_width(app: &App) -> f32 {
    tool_width(app) + GAP
}

pub fn boxed<'a>(app: &App, content: Element<'a>) -> Element<'a> {
    container(content)
        .center_x(tool_width(app))
        .center_y(line_height(app))
        .into()
}

pub fn busy<'a>(app: &App) -> Element<'a> {
    boxed(app, spinner(small_size(app), app.style.accent))
}

pub fn tool<'a>(app: &App, symbol: &str, message: SidebarMessage) -> Element<'a> {
    let style = app.style;
    let content = kit::symbol(symbol, small_size(app), style.text);
    press(style, boxed(app, content), Some(Message::Sidebar(message)))
        .padding(0)
        .style(move |_, status| tool_style(style, status))
        .pointer_only()
        .into()
}

pub fn tool_style(style: Style, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let plain = kit::button_style(style, Look::Flat, status);
    if hovered {
        button::Style {
            background: Some(Background::Color(kit::fade(style.text, 0.14))),
            ..plain
        }
    } else {
        plain
    }
}

pub fn action<'a>(
    app: &App,
    target: &Path,
    running: bool,
    message: Option<SidebarMessage>,
) -> Element<'a> {
    let content = match message {
        _ if running => busy(app),
        Some(message) => tool(app, "media-eject", message),
        None => return nothing(),
    };
    container(content)
        .id(ids::action(target))
        .padding(Padding::default().left(GAP))
        .into()
}

pub fn blank<'a>(width: f32) -> Element<'a> {
    space().width(width).height(1).into()
}
