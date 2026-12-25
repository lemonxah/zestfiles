use crate::app::message::Message;
use crate::ui::kit::{Element, nothing};
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, scroll_to};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Overlay, Shell, Widget, mouse, overlay, renderer};
use iced::widget::Id;
use iced::{Event, Length, Point, Rectangle, Size, Theme, Vector};

const GAP: f32 = 4.0;
const MARGIN: f32 = 8.0;
const LEAST_WIDTH: f32 = 240.0;

pub struct Dropdown<'a> {
    content: Element<'a>,
    list: Element<'a>,
    shown: bool,
    outside: Option<Message>,
    reveal: Option<(Id, f32)>,
}

pub fn dropdown<'a>(content: impl Into<Element<'a>>, list: Option<Element<'a>>) -> Dropdown<'a> {
    Dropdown {
        content: content.into(),
        shown: list.is_some(),
        list: list.unwrap_or_else(nothing),
        outside: None,
        reveal: None,
    }
}

impl Dropdown<'_> {
    pub fn on_press_outside(mut self, message: Message) -> Self {
        self.outside = Some(message);
        self
    }

    pub fn reveal(mut self, scroll: Id, offset: Option<f32>) -> Self {
        self.reveal = offset.map(|offset| (scroll, offset));
        self
    }
}

#[derive(Default)]
struct State {
    revealed: Option<f32>,
}

impl Widget<Message, Theme, iced::Renderer> for Dropdown<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content), Tree::new(&self.list)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&[&self.content, &self.list]);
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
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if matches!(event, Event::Mouse(mouse::Event::ButtonPressed(_)))
            && !cursor.is_over(layout.bounds())
            && let Some(message) = self.outside.take()
        {
            shell.publish(message);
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
        let Tree {
            state, children, ..
        } = tree;
        let state = state.downcast_mut::<State>();
        let (first, second) = children.split_at_mut(1);
        let inner = self.content.as_widget_mut().overlay(
            &mut first[0],
            layout,
            renderer,
            viewport,
            translation,
        );
        if !self.shown {
            state.revealed = None;
            return inner;
        }
        let list = overlay::Element::new(Box::new(List {
            list: &mut self.list,
            tree: &mut second[0],
            state,
            reveal: self.reveal.as_ref(),
            below: layout.bounds() + translation,
        }));
        Some(overlay::Group::with_children(inner.into_iter().chain([list]).collect()).overlay())
    }
}

impl<'a> From<Dropdown<'a>> for Element<'a> {
    fn from(dropdown: Dropdown<'a>) -> Self {
        iced::Element::new(dropdown)
    }
}

struct List<'a, 'b> {
    list: &'b mut Element<'a>,
    tree: &'b mut Tree,
    state: &'b mut State,
    reveal: Option<&'b (Id, f32)>,
    below: Rectangle,
}

impl List<'_, '_> {
    fn over(layout: Layout<'_>, cursor: mouse::Cursor) -> bool {
        layout
            .children()
            .next()
            .is_some_and(|list| cursor.is_over(list.bounds()))
    }
}

impl Overlay<Message, Theme, iced::Renderer> for List<'_, '_> {
    fn layout(&mut self, renderer: &iced::Renderer, bounds: Size) -> layout::Node {
        let top = self.below.y + self.below.height + GAP;
        let width = self
            .below
            .width
            .max(LEAST_WIDTH)
            .min(bounds.width - MARGIN * 2.0)
            .max(0.0);
        let left = self.below.x.min(bounds.width - MARGIN - width).max(0.0);
        let limits = layout::Limits::new(
            Size::ZERO,
            Size::new(width, (bounds.height - top - MARGIN).max(0.0)),
        );
        let list = self
            .list
            .as_widget_mut()
            .layout(self.tree, renderer, &limits)
            .move_to(Point::new(left, top));
        if let Some((scroll, offset)) = self.reveal
            && self.state.revealed != Some(*offset)
        {
            self.state.revealed = Some(*offset);
            let mut operation = scroll_to::<()>(
                scroll.clone(),
                AbsoluteOffset {
                    x: None,
                    y: Some(*offset),
                },
            );
            self.list.as_widget_mut().operate(
                self.tree,
                Layout::new(&list),
                renderer,
                &mut operation,
            );
        }
        layout::Node::with_children(bounds, vec![list])
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        for layout in layout.children() {
            self.list
                .as_widget_mut()
                .operate(self.tree, layout, renderer, operation);
        }
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        for layout in layout.children() {
            self.list.as_widget_mut().update(
                self.tree,
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                &layout.bounds(),
            );
        }
        if Self::over(layout, cursor)
            && matches!(
                event,
                Event::Mouse(mouse::Event::ButtonPressed(_) | mouse::Event::WheelScrolled { .. })
            )
        {
            shell.capture_event();
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if !Self::over(layout, cursor) {
            return mouse::Interaction::None;
        }
        layout
            .children()
            .map(|layout| {
                self.list.as_widget().mouse_interaction(
                    self.tree,
                    layout,
                    cursor,
                    &layout.bounds(),
                    renderer,
                )
            })
            .max()
            .unwrap_or_default()
            .max(mouse::Interaction::Idle)
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        for list in layout.children() {
            self.list.as_widget().draw(
                self.tree,
                renderer,
                theme,
                style,
                list,
                cursor,
                &layout.bounds(),
            );
        }
    }
}
