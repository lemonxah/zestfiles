use super::kit::Element;
use crate::app::message::Message;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key};
use iced::{Event, Length, Rectangle, Size, Vector};

pub struct Choice<'a> {
    list: Element<'a>,
    label: Option<String>,
}

impl<'a> Choice<'a> {
    pub fn new(list: impl Into<Element<'a>>, label: Option<String>) -> Self {
        Self {
            list: list.into(),
            label,
        }
    }
}

impl Widget<Message, iced::Theme, iced::Renderer> for Choice<'_> {
    fn tag(&self) -> tree::Tag {
        self.list.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.list.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.list.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.list.as_widget().diff(tree);
    }

    fn size(&self) -> Size<Length> {
        self.list.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.list.as_widget_mut().layout(tree, renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(label) = &self.label {
            operation.text(None, layout.bounds(), label);
        }
        self.list
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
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
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key: Key::Named(Named::Escape),
            ..
        }) = event
            && !shell.is_event_captured()
        {
            self.list.as_widget_mut().update(
                tree,
                &Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
                layout,
                mouse::Cursor::Unavailable,
                renderer,
                clipboard,
                shell,
                viewport,
            );
            if shell.is_event_captured() {
                shell.publish(Message::ListClosed);
            }
            return;
        }
        self.list.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.list
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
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
        self.list.as_widget().draw(
            tree,
            renderer,
            theme,
            style,
            layout,
            cursor,
            &viewport.expand(1.0),
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        self.list
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}
