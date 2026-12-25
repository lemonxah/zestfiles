use crate::app::App;
use crate::app::dialog::DialogMessage;
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::kit::{self, Element, GAP, Look, nothing};
use crate::ui::style::Style;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::alignment::Horizontal;
use iced::widget::{Row, column, container, row, text};
use iced::{Alignment, Color, Event, Length, Padding, Point, Rectangle, Size, Vector};
use zestfiles_core::ops::Resolution;

pub const EDGE: f32 = 20.0;
const RING: f32 = 4.0;
const AROUND: f32 = 24.0;
const AROUND_SMALL: f32 = 8.0;
const SMALL_WINDOW: f32 = 400.0;
const LOW: f32 = 18.0;

pub struct Frame<'a> {
    title: String,
    mark: Option<(&'static str, Color)>,
    width: f32,
    parts: Vec<Element<'a>>,
    buttons: Vec<Element<'a>>,
}

pub fn margin(app: &App) -> f32 {
    if app.window.height < SMALL_WINDOW {
        AROUND_SMALL
    } else {
        AROUND
    }
}

fn is_low(app: &App) -> bool {
    app.window.height < app.style.size * LOW
}

pub fn title_letters(app: &App) -> usize {
    let room = (app.window.width - margin(app) * 2.0).min(440.0 * unit(app.style)) - EDGE * 2.0;
    ((room / (app.style.size * 0.66)) as usize).clamp(16, 60)
}

pub fn unit(style: Style) -> f32 {
    style.size / 14.0
}

pub fn frame<'a>(title: impl Into<String>, width: f32) -> Frame<'a> {
    Frame {
        title: title.into(),
        mark: None,
        width,
        parts: Vec::new(),
        buttons: Vec::new(),
    }
}

impl<'a> Frame<'a> {
    pub fn mark(mut self, symbol: &'static str, colour: Color) -> Self {
        self.mark = Some((symbol, colour));
        self
    }

    pub fn part(self, content: impl Into<Element<'a>>) -> Self {
        self.spaced(content, 12.0)
    }

    pub fn close_part(self, content: impl Into<Element<'a>>) -> Self {
        self.spaced(content, 4.0)
    }

    fn spaced(mut self, content: impl Into<Element<'a>>, space: f32) -> Self {
        let space = if self.parts.is_empty() { 0.0 } else { space };
        self.parts.push(
            container(content)
                .width(Length::Fill)
                .padding(Padding::ZERO.top(space))
                .into(),
        );
        self
    }

    pub fn part_maybe(mut self, content: Option<Element<'a>>) -> Self {
        match content {
            Some(content) => self.part(content),
            None => {
                self.parts.push(nothing());
                self
            }
        }
    }

    pub fn close_part_maybe(mut self, content: Option<Element<'a>>) -> Self {
        match content {
            Some(content) => self.close_part(content),
            None => {
                self.parts.push(nothing());
                self
            }
        }
    }

    pub fn button(
        mut self,
        app: &App,
        label: impl text::IntoFragment<'a>,
        look: Look,
        message: Option<Message>,
    ) -> Self {
        let replaces = replaces(message.as_ref());
        let button = kit::text_button(app.style, label, look, message);
        let button = if replaces { button.risky() } else { button };
        self.buttons
            .push(container(button).padding(Padding::ZERO.left(GAP)).into());
        self
    }

    pub fn button_maybe(
        self,
        app: &App,
        shown: bool,
        label: &'static str,
        look: Look,
        message: Option<Message>,
    ) -> Self {
        if shown {
            return self.button(app, label, look, message);
        }
        let mut frame = self;
        frame.buttons.push(nothing());
        frame
    }

    pub fn cancel(self, app: &App) -> Self {
        self.button(
            app,
            "Cancel",
            Look::Outlined,
            Some(Message::Dialog(DialogMessage::Close)),
        )
    }

    pub fn submit(self, app: &App, label: impl text::IntoFragment<'a>, ready: bool) -> Self {
        self.button(
            app,
            label,
            Look::Primary,
            ready.then_some(Message::Dialog(DialogMessage::Submit)),
        )
    }

    pub fn view(self, app: &App) -> Element<'a> {
        let style = app.style;
        let size = style.size * 1.5;
        let mark = match self.mark {
            Some((symbol, colour)) => container(kit::symbol(symbol, size, colour))
                .padding(Padding::ZERO.right(GAP))
                .into(),
            None => nothing(),
        };
        let title = row![
            mark,
            kit::heading(style, self.title)
                .wrapping(text::Wrapping::WordOrGlyph)
                .width(Length::Fill)
        ]
        .align_y(Alignment::Center);
        let buttons = Row::with_children(self.buttons)
            .wrap()
            .vertical_spacing(GAP)
            .align_x(Horizontal::Right);
        let title = |below: f32| {
            container(title).width(Length::Fill).padding(Padding {
                top: 16.0,
                right: EDGE,
                bottom: below,
                left: EDGE,
            })
        };
        let (fixed, scrolled): (Element<'a>, Element<'a>) = if is_low(app) {
            (nothing(), title(12.0).into())
        } else {
            (title(12.0 - RING).into(), nothing())
        };
        let sheet = Sheet {
            width: self.width,
            parts: [
                fixed,
                kit::scroll(
                    style,
                    column![
                        scrolled,
                        container(column(self.parts).width(Length::Fill)).padding([RING, EDGE])
                    ],
                )
                .id(ids::dialog_body())
                .width(Length::Fill)
                .into(),
                container(buttons)
                    .align_right(Length::Fill)
                    .padding(Padding {
                        top: 16.0 - RING,
                        right: EDGE,
                        bottom: 16.0,
                        left: EDGE - GAP,
                    })
                    .into(),
            ],
        };
        container(iced::Element::new(sheet))
            .id(ids::dialog_frame())
            .style(move |_| kit::panel(style))
            .into()
    }
}

fn replaces(message: Option<&Message>) -> bool {
    matches!(
        message,
        Some(Message::Dialog(DialogMessage::Resolve(
            Resolution::Overwrite | Resolution::OverwriteOlder
        )))
    )
}

pub fn labelled<'a>(
    style: Style,
    label: impl text::IntoFragment<'a>,
    content: impl Into<Element<'a>>,
) -> Element<'a> {
    column![kit::small(style, label), content.into()]
        .spacing(4)
        .into()
}

pub fn problem<'a>(style: Style, content: impl text::IntoFragment<'a>) -> Element<'a> {
    kit::wrapped(style, content).color(style.danger).into()
}

pub fn problem_maybe<'a>(style: Style, content: Option<&str>) -> Option<Element<'a>> {
    content.map(|content| problem(style, super::shorten::plain(content)))
}

pub fn list_height(app: &App, others: f32, rows: usize) -> f32 {
    let row = crate::app::dialog::list_row(app.style.size);
    let line = app.style.size * 1.3;
    let around = margin(app) * 2.0 + 28.0 + line * 1.2 + 32.0 + line + 12.0;
    let room = app.window.height - around - others;
    room.clamp(row * 3.0, row * rows as f32).round()
}

pub fn is_narrow(app: &App, width: f32) -> bool {
    app.window.width < width * unit(app.style) + margin(app) * 2.0
}

struct Sheet<'a> {
    width: f32,
    parts: [Element<'a>; 3],
}

impl Widget<Message, iced::Theme, iced::Renderer> for Sheet<'_> {
    fn children(&self) -> Vec<Tree> {
        self.parts.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.parts);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.width), Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let most = limits.max();
        let width = self.width.min(most.width);
        let mut left = most.height;
        let mut nodes = [const { None }; 3];
        for index in [0, 2, 1] {
            let limits = layout::Limits::new(Size::ZERO, Size::new(width, left));
            let node = self.parts[index].as_widget_mut().layout(
                &mut tree.children[index],
                renderer,
                &limits,
            );
            left = (left - node.size().height).max(0.0);
            nodes[index] = Some(node);
        }
        let mut y = 0.0;
        let nodes = nodes
            .into_iter()
            .flatten()
            .map(|node| {
                let height = node.size().height;
                let node = node.move_to(Point::new(0.0, y));
                y += height;
                node
            })
            .collect();
        layout::Node::with_children(Size::new(width, y), nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            for ((part, tree), layout) in self
                .parts
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                part.as_widget_mut()
                    .operate(tree, layout, renderer, operation);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        for ((part, tree), layout) in self
            .parts
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            part.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.parts
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((part, tree), layout)| {
                part.as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        for ((part, tree), layout) in self.parts.iter().zip(&tree.children).zip(layout.children()) {
            part.as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        overlay::from_children(
            &mut self.parts,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
