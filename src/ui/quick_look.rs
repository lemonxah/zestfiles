use crate::app::message::Message;
use crate::app::quick_look::{self, QuickLook, QuickLookMessage, STEP, Sheet, Shown, View};
use crate::app::wheel::PIXELS_PER_STEP;
use crate::app::{App, Thumb, ids};
use crate::ui::fresh::fresh;
use crate::ui::kit::{self, Element, SMALL, filled, nothing};
use crate::ui::style::Style;
use crate::ui::{preview, shorten, spinner};
use iced::advanced::image::{Image, Renderer as _};
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, mouse, renderer};
use iced::mouse::ScrollDelta;
use iced::widget::image::Handle;
use iced::widget::{column, container, opaque, row, tooltip};
use iced::{Alignment, Event, Length, Point, Rectangle, Size, Vector};
use zestfiles_core::entry::Kind;
use zestfiles_core::{format, mime};

const WIDEST_LIST: f32 = 900.0;
const AROUND: f32 = 24.0;
const BESIDE: f32 = 12.0;

pub fn view<'a>(app: &'a App, look: &'a QuickLook) -> Element<'a> {
    let style = app.style;
    let late = look.is_late(app.now);
    let body: Element = if look.pictured {
        column![
            picture(app, look, late),
            details(app, quick_look::footer(app)),
        ]
        .into()
    } else {
        contents(app, look, late)
    };
    opaque(
        container(column![
            header(app, look),
            fresh(preview::key(&look.entry.path), body),
        ])
        .id(ids::quick_look())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| filled(kit::solid(style.background))),
    )
}

fn header<'a>(app: &'a App, look: &'a QuickLook) -> Element<'a> {
    let style = app.style;
    let entry = &look.entry;
    let small = style.size * SMALL;
    let mut facts = vec![mime::description(&entry.mime)];
    if entry.kind == Kind::File {
        facts.push(format::size(entry.size, app.config.view.units));
    }
    if let Some((width, height)) = app.quick_look_pixels() {
        facts.push(format!("{width} × {height}"));
    }
    let button = |symbol: &str, title: &'static str, message: Option<QuickLookMessage>| {
        kit::hint(
            style,
            kit::symbol_button(
                style,
                symbol,
                style.size * 1.2,
                false,
                message.map(Message::QuickLook),
            ),
            title,
            tooltip::Position::Bottom,
        )
    };
    let place = app.quick_look_place();
    let step = |by: isize, possible: bool| possible.then_some(QuickLookMessage::Step(by));
    let steps: Element = match place {
        Some((at, total)) if total > 1 => row![
            button("go-previous", "Previous (Left)", step(-1, at > 0)),
            container(
                shorten::line(style, format!("{} of {total}", at + 1))
                    .size(small)
                    .colour(style.muted)
            )
            .id(ids::quick_look_place()),
            button("go-next", "Next (Right)", step(1, at + 1 < total)),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .into(),
        _ => nothing(),
    };
    let zoom: Element = match look.sheet.filter(|_| look.pictured) {
        Some(sheet) => {
            let area = quick_look::area(app);
            let middle = Point::new(area.width / 2.0, area.height / 2.0);
            let percent = (sheet.level(look.view, area) * 100.0).round();
            row![
                button(
                    "zoom-out",
                    "Zoom out (-)",
                    look.view
                        .level
                        .map(|_| QuickLookMessage::Zoom(1.0 / STEP, middle)),
                ),
                kit::hint(
                    style,
                    kit::push(
                        style,
                        kit::label(style, format!("{percent} %")).size(small),
                        kit::Look::Flat,
                        Some(Message::QuickLook(QuickLookMessage::ToggleSize(middle))),
                    ),
                    "Fit or full size (0 and 1)",
                    tooltip::Position::Bottom,
                ),
                button(
                    "zoom-in",
                    "Zoom in (+)",
                    Some(QuickLookMessage::Zoom(STEP, middle)),
                ),
            ]
            .align_y(Alignment::Center)
            .into()
        }
        None => nothing(),
    };
    container(
        row![
            column![
                shorten::name(style, entry.name.as_str()).font(kit::strong(style)),
                shorten::line(style, facts.join(" · "))
                    .size(small)
                    .colour(style.muted),
            ]
            .width(Length::Fill),
            steps,
            zoom,
            button("folder-open", "Open (Enter)", Some(QuickLookMessage::Open)),
            button(
                "window-close",
                "Close (Escape)",
                Some(QuickLookMessage::Close)
            ),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding([0, 12])
    .center_y(quick_look::header(app))
    .clip(true)
    .style(move |_| filled(style.sidebar))
    .into()
}

fn details(app: &App, height: f32) -> Element<'_> {
    let style = app.style;
    container(
        shorten::line(style, app.quick_look_facts().join("  ·  "))
            .size(style.size * SMALL)
            .colour(style.muted),
    )
    .id(ids::quick_look_details())
    .padding([0, 12])
    .width(Length::Fill)
    .center_y(height)
    .clip(true)
    .style(move |_| filled(style.sidebar))
    .into()
}

fn picture<'a>(app: &'a App, look: &'a QuickLook, late: bool) -> Element<'a> {
    let style = app.style;
    let area = quick_look::area(app);
    let small = match app.thumbs.get(&look.entry.path) {
        Some(Thumb::Ready(_, handle)) => Some(handle.clone()),
        _ => None,
    };
    let body: Element = match (look.sheet, look.picture(area)) {
        (Some(sheet), Some(shown)) => canvas(app, look, sheet, shown),
        _ if late => waiting(style),
        _ => small.map_or_else(nothing, |handle| {
            container(iced::widget::image(handle))
                .center(Length::Fill)
                .into()
        }),
    };
    container(body)
        .id(ids::quick_look_picture())
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn waiting<'a>(style: Style) -> Element<'a> {
    container(
        column![
            spinner::spinner(style.size * 1.6, style.muted),
            shorten::line(style, "Loading").colour(style.muted),
        ]
        .spacing(8)
        .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .into()
}

fn contents<'a>(app: &'a App, look: &'a QuickLook, late: bool) -> Element<'a> {
    let style = app.style;
    let content = match &look.preview {
        None if late => return waiting(style),
        None => return nothing(),
        Some(Ok(read)) => preview::contents(app, Some(read), false),
        Some(Err(_)) => None,
    };
    let large = Style {
        size: style.size / SMALL,
        ..style
    };
    match content {
        Some(preview::Body::Note(text)) => plain(app, look, vec![text.to_string()]),
        Some(content) => {
            let width = if matches!(
                content,
                preview::Body::List { .. } | preview::Body::Document(_)
            ) {
                WIDEST_LIST
            } else {
                f32::INFINITY
            };
            container(
                container(preview::body(large, content, ids::quick_look_content()))
                    .max_width(width),
            )
            .center_x(Length::Fill)
            .height(Length::Fill)
            .into()
        }
        None => {
            let mut lines: Vec<String> = app
                .quick_look_details()
                .into_iter()
                .map(|(label, value)| format!("{label}: {value}"))
                .collect();
            if let Some(Err(problem)) = &look.preview {
                lines.push(problem.clone());
            } else if let Some(problem) = look.problem.as_ref().filter(|_| lines.is_empty()) {
                lines.push(problem.clone());
            }
            if lines.is_empty() {
                lines.push("No preview for this type of file".into());
            }
            plain(app, look, lines)
        }
    }
}

fn plain<'a>(app: &'a App, look: &'a QuickLook, lines: Vec<String>) -> Element<'a> {
    let style = app.style;
    let entry = &look.entry;
    let (names, symbol) = if entry.is_dir() {
        (app.folder_names(&entry.path), "folder")
    } else {
        (mime::icon_names(&entry.mime), "file")
    };
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let area = quick_look::area(app);
    let width = (area.width - 2.0 * (AROUND + BESIDE)).max(1.0);
    let text: f32 = lines
        .iter()
        .map(|line| shorten::height(style, line, width) + 4.0)
        .sum();
    let room = area.height - 2.0 * AROUND - text - 16.0;
    let size = (style.size * 9.0).min(room).round();
    let icon = if size < style.size * 2.0 {
        nothing()
    } else {
        kit::themed(app, &names, symbol, size)
    };
    let lines = column(lines.into_iter().map(|line| {
        if shorten::is_sentence(&line) {
            kit::wrapped(style, shorten::tidy(line.into()))
                .align_x(Alignment::Center)
                .into()
        } else {
            shorten::name(style, line).lines(4).into()
        }
    }))
    .spacing(4)
    .align_x(Alignment::Center);
    container(
        column![
            icon,
            container(kit::scroll(style, container(lines).padding([0.0, BESIDE])))
                .id(ids::quick_look_details()),
        ]
        .spacing(16)
        .align_x(Alignment::Center),
    )
    .padding(AROUND)
    .center(Length::Fill)
    .into()
}

fn canvas<'a>(app: &App, look: &QuickLook, sheet: Sheet, shown: &Shown) -> Element<'a> {
    let under = look
        .fitted
        .as_ref()
        .filter(|fitted| shown.opaque && fitted.handle != shown.handle)
        .map(|fitted| fitted.handle.clone());
    Element::new(Canvas {
        handle: shown.handle.clone(),
        under,
        sheet,
        view: look.view,
        zooms: app.modifiers.control(),
    })
}

struct Canvas {
    handle: Handle,
    under: Option<Handle>,
    sheet: Sheet,
    view: View,
    zooms: bool,
}

#[derive(Default)]
struct Hand {
    held: Option<Point>,
    click: Option<mouse::Click>,
}

impl Canvas {
    fn place(&self, bounds: Rectangle) -> Rectangle {
        self.sheet.place(self.view, bounds.size()) + (bounds.position() - Point::ORIGIN)
    }

    fn is_larger(&self, bounds: Rectangle) -> bool {
        let place = self.place(bounds);
        place.width > bounds.width + 0.5 || place.height > bounds.height + 0.5
    }
}

impl Widget<Message, iced::Theme, iced::Renderer> for Canvas {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Hand>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Hand::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        _: &mut Tree,
        _: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::Node::new(limits.max())
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &iced::Renderer,
        _: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _: &Rectangle,
    ) {
        let hand = tree.state.downcast_mut::<Hand>();
        let bounds = layout.bounds();
        let Event::Mouse(event) = event else {
            return;
        };
        let mut tell = |message| {
            shell.publish(Message::QuickLook(message));
            shell.capture_event();
        };
        match event {
            mouse::Event::WheelScrolled { delta } => {
                let Some(at) = cursor.position_in(bounds) else {
                    return;
                };
                match *delta {
                    ScrollDelta::Lines { y, .. } => {
                        tell(QuickLookMessage::Zoom(STEP.powf(y), at));
                    }
                    ScrollDelta::Pixels { y, .. } if self.zooms => {
                        tell(QuickLookMessage::Zoom(STEP.powf(y / PIXELS_PER_STEP), at));
                    }
                    ScrollDelta::Pixels { x, y } => {
                        tell(QuickLookMessage::Shift(Vector::new(x, y)));
                    }
                }
            }
            mouse::Event::ButtonPressed(mouse::Button::Left) => {
                let (Some(at), Some(position)) = (cursor.position_in(bounds), cursor.position())
                else {
                    return;
                };
                let click = mouse::Click::new(position, mouse::Button::Left, hand.click);
                hand.click = Some(click);
                if click.kind() == mouse::click::Kind::Double {
                    hand.held = None;
                    tell(QuickLookMessage::ToggleSize(at));
                } else {
                    hand.held = Some(position);
                    shell.capture_event();
                }
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) | mouse::Event::CursorLeft => {
                hand.held = None;
            }
            mouse::Event::CursorMoved { position } => {
                if let Some(held) = &mut hand.held {
                    let by = *position - *held;
                    *held = *position;
                    tell(QuickLookMessage::Shift(by));
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _: &Rectangle,
        _: &iced::Renderer,
    ) -> mouse::Interaction {
        let bounds = layout.bounds();
        if !cursor.is_over(bounds) || !self.is_larger(bounds) {
            return mouse::Interaction::default();
        }
        if tree.state.downcast_ref::<Hand>().held.is_some() {
            mouse::Interaction::Grabbing
        } else {
            mouse::Interaction::Grab
        }
    }

    fn draw(
        &self,
        _: &Tree,
        renderer: &mut iced::Renderer,
        _: &iced::Theme,
        _: &renderer::Style,
        layout: Layout<'_>,
        _: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let place = self.place(bounds);
        for handle in self.under.iter().chain([&self.handle]) {
            renderer.draw_image(Image::new(handle.clone()), place, clip);
        }
    }
}
