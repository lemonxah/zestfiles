use super::ids;
use crate::app::hidden::HiddenMessage;
use crate::app::message::{Message, SidebarMessage};
use crate::ui::kit::Element;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, scroll_to};
use iced::advanced::widget::operation::{Operation, Scrollable};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::widget::Id;
use iced::{Event, Length, Point, Rectangle, Size, Theme, Vector};
use std::path::PathBuf;

struct Frame<'a> {
    content: Element<'a>,
    follow: Option<PathBuf>,
}

#[derive(Default)]
struct State {
    followed: Option<PathBuf>,
}

#[derive(Default)]
struct Find {
    view: Option<(Rectangle, Vector)>,
    row: Option<Rectangle>,
}

pub fn frame<'a>(content: impl Into<Element<'a>>, follow: Option<PathBuf>) -> Element<'a> {
    iced::Element::new(Frame {
        content: content.into(),
        follow,
    })
}

impl Operation for Find {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation)) {
        operate(self);
    }

    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&ids::followed()) {
            self.row = Some(bounds);
        }
    }

    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        self.view = Some((bounds, translation));
    }
}

impl Find {
    fn offset(&self) -> Option<f32> {
        let (view, translation) = self.view?;
        let row = self.row?;
        let top = row.y - view.y;
        let shown = top >= translation.y && top + row.height <= translation.y + view.height;
        Some(if shown {
            translation.y
        } else {
            (top - (view.height - row.height) / 2.0).max(0.0)
        })
    }
}

impl Widget<Message, Theme, iced::Renderer> for Frame<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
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
        let state = tree.state.downcast_mut::<State>();
        let content = &mut tree.children[0];
        if state.followed != self.follow {
            let mut find = Find::default();
            self.content
                .as_widget_mut()
                .operate(content, layout, renderer, &mut find);
            if let Some(y) = find.offset() {
                let offset = AbsoluteOffset {
                    x: None,
                    y: Some(y),
                };
                self.content.as_widget_mut().operate(
                    content,
                    layout,
                    renderer,
                    &mut scroll_to(ids::scroll(), offset),
                );
                shell.request_redraw();
            }
            state.followed.clone_from(&self.follow);
        }

        let mut messages = Vec::new();
        let mut inner = Shell::new(&mut messages);
        self.content.as_widget_mut().update(
            content, event, layout, cursor, renderer, clipboard, &mut inner, viewport,
        );
        if inner.is_empty() {
            shell.merge(inner, |message| message);
            return;
        }
        let typed = matches!(event, Event::Keyboard(_));
        let mut find = Find::default();
        if typed {
            self.content
                .as_widget_mut()
                .operate(content, layout, renderer, &mut find);
        }
        let shown = |inside: Point| {
            let (view, translation) = find.view.unwrap_or((layout.bounds(), Vector::ZERO));
            let point = inside - translation;
            Point::new(
                point.x,
                point.y.clamp(view.y, view.y + view.height.max(0.0)),
            )
        };
        shell.merge(inner, |message| match (message, cursor.position()) {
            (Message::Sidebar(SidebarMessage::Menu(item, inside)), _) if typed => {
                Message::Sidebar(SidebarMessage::Menu(item, shown(inside)))
            }
            (Message::Sidebar(SidebarMessage::Menu(item, _)), Some(point)) => {
                Message::Sidebar(SidebarMessage::Menu(item, point))
            }
            (Message::Sidebar(SidebarMessage::Hidden(HiddenMessage::Menu(_))), Some(point)) => {
                Message::Sidebar(SidebarMessage::Hidden(HiddenMessage::Menu(point)))
            }
            (message, _) => message,
        });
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
