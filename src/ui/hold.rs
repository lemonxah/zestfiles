use crate::app::message::Message;
use crate::ui::kit::Element;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::mouse::Button;
use iced::{Event, Length, Rectangle, Size, Theme, Vector, window};
use std::time::{Duration, Instant};

pub const PATIENCE: Duration = Duration::from_millis(500);

pub struct Hold<'a> {
    content: Element<'a>,
    held: Box<dyn Fn(Rectangle) -> Message + 'a>,
    enabled: bool,
}

pub fn hold<'a>(
    content: impl Into<Element<'a>>,
    held: impl Fn(Rectangle) -> Message + 'a,
) -> Hold<'a> {
    Hold {
        content: content.into(),
        held: Box::new(held),
        enabled: true,
    }
}

impl Hold<'_> {
    pub fn when(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

#[derive(Default)]
enum Press {
    #[default]
    None,
    Down(Option<Instant>),
    Held,
}

impl Widget<Message, Theme, iced::Renderer> for Hold<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Press>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Press::default())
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
        let bounds = layout.bounds();
        let over = self.enabled
            && cursor
                .position_over(bounds)
                .is_some_and(|point| viewport.contains(point));
        let release = Event::Mouse(mouse::Event::ButtonReleased(Button::Left));
        let press = tree.state.downcast_mut::<Press>();
        let mut forwarded = (event, cursor);
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(Button::Left)) if over => {
                *press = Press::Down(None);
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonPressed(Button::Right)) if over => {
                *press = Press::None;
                shell.publish((self.held)(bounds));
                shell.capture_event();
                return;
            }
            Event::Mouse(mouse::Event::ButtonReleased(Button::Left)) => {
                if matches!(std::mem::take(press), Press::Held) {
                    shell.capture_event();
                    return;
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if !over => {
                if matches!(press, Press::Down(_)) {
                    *press = Press::None;
                }
            }
            Event::Window(window::Event::RedrawRequested(now)) if self.enabled => {
                if let Press::Down(since) = press {
                    let since = *since.get_or_insert(*now);
                    if now.saturating_duration_since(since) >= PATIENCE {
                        *press = Press::Held;
                        shell.publish((self.held)(bounds));
                        forwarded = (&release, mouse::Cursor::Unavailable);
                    } else {
                        shell.request_redraw_at(since + PATIENCE);
                    }
                }
            }
            _ => {}
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            forwarded.0,
            layout,
            forwarded.1,
            renderer,
            clipboard,
            shell,
            viewport,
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

impl<'a> From<Hold<'a>> for Element<'a> {
    fn from(hold: Hold<'a>) -> Self {
        iced::Element::new(hold)
    }
}
