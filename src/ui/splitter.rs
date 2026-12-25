use crate::app::message::Message;
use crate::ui::kit::Element;
use crate::ui::style::Style;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, renderer};
use iced::{Color, Event, Length, Rectangle, Size};

pub const THICKNESS: f32 = 5.0;

struct Splitter<'a> {
    style: Style,
    moved: Box<dyn Fn(f32) -> Message + 'a>,
    done: Option<Message>,
}

#[derive(Default)]
struct State {
    held: bool,
}

pub fn splitter<'a>(
    style: Style,
    moved: impl Fn(f32) -> Message + 'a,
    done: Option<Message>,
) -> Element<'a> {
    iced::Element::new(Splitter {
        style,
        moved: Box::new(moved),
        done,
    })
}

impl<Theme, Renderer> Widget<Message, Theme, Renderer> for Splitter<'_>
where
    Renderer: renderer::Renderer,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(THICKNESS), Length::Fill)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, THICKNESS, Length::Fill)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_mut::<State>();
        let Event::Mouse(event) = event else {
            return;
        };
        match event {
            mouse::Event::ButtonPressed(mouse::Button::Left) if cursor.is_over(layout.bounds()) => {
                state.held = true;
                shell.capture_event();
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) | mouse::Event::CursorLeft
                if state.held =>
            {
                state.held = false;
                if let Some(done) = self.done.clone() {
                    shell.publish(done);
                }
                shell.capture_event();
            }
            mouse::Event::CursorMoved { .. } => {
                if state.held {
                    if let Some(position) = cursor.land().position() {
                        shell.publish((self.moved)(position.x));
                    }
                    shell.capture_event();
                }
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if tree.state.downcast_ref::<State>().held || cursor.is_over(layout.bounds()) {
            mouse::Interaction::ResizingHorizontally
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let active = tree.state.downcast_ref::<State>().held || cursor.is_over(bounds);
        let width = if active { 3.0 } else { 1.0 };
        let colour: Color = if active {
            self.style.accent
        } else {
            self.style.border
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: Rectangle {
                    x: bounds.x + ((bounds.width - width) / 2.0).floor(),
                    width,
                    ..bounds
                },
                ..renderer::Quad::default()
            },
            colour,
        );
    }
}
