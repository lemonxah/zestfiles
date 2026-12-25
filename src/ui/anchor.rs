use crate::app::message::Message;
use crate::ui::kit::Element;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::mouse::Button;
use iced::{Event, Length, Point, Rectangle, Size, Theme, Vector};

type Placed<'a> = Box<dyn Fn(Rectangle) -> Message + 'a>;
type Pressed<'a> = Box<dyn Fn(Button, Point) -> Option<Message> + 'a>;

pub struct Anchor<'a> {
    content: Element<'a>,
    placed: Option<Placed<'a>>,
    pressed: Option<Pressed<'a>>,
    touched: Option<Message>,
}

pub fn anchor<'a>(content: impl Into<Element<'a>>) -> Anchor<'a> {
    Anchor {
        content: content.into(),
        placed: None,
        pressed: None,
        touched: None,
    }
}

impl<'a> Anchor<'a> {
    pub fn on_click(mut self, message: impl Fn(Rectangle) -> Message + 'a) -> Self {
        self.placed = Some(Box::new(message));
        self
    }

    pub fn on_press(mut self, message: impl Fn(Button, Point) -> Option<Message> + 'a) -> Self {
        self.pressed = Some(Box::new(message));
        self
    }

    pub fn on_touch(mut self, message: Option<Message>) -> Self {
        self.touched = message;
        self
    }
}

impl Widget<Message, Theme, iced::Renderer> for Anchor<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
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
        let bounds = layout.bounds();
        let mut messages = Vec::new();
        let mut inner = Shell::new(&mut messages);
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            &mut inner,
            viewport,
        );
        let placed = self.placed.as_ref();
        shell.merge(inner, |message| {
            placed.map_or(message, |placed| placed(bounds))
        });

        let Event::Mouse(mouse::Event::ButtonPressed(button)) = event else {
            return;
        };
        let Some(point) = cursor
            .position_over(bounds)
            .filter(|point| viewport.contains(*point))
        else {
            return;
        };
        if let Some(message) = self.touched.take() {
            shell.publish(message);
        }
        if shell.is_event_captured() {
            return;
        }
        if let Some(message) = self
            .pressed
            .as_ref()
            .and_then(|pressed| pressed(*button, point))
        {
            shell.publish(message);
            shell.capture_event();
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
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a> From<Anchor<'a>> for Element<'a> {
    fn from(anchor: Anchor<'a>) -> Self {
        iced::Element::new(anchor)
    }
}
