use crate::app::message::Message;
use crate::ui::kit::Element;
use crate::ui::symbols;
use iced::advanced::layout::{self, Layout};
use iced::advanced::svg::{Handle, Renderer as _, Svg};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, renderer};
use iced::time::{Duration, Instant};
use iced::{Color, Event, Length, Radians, Rectangle, Size, Theme, window};

const FRAME: Duration = Duration::from_millis(40);
const TURN: f32 = 1.2;

struct Spinner {
    handle: Option<Handle>,
    size: f32,
    colour: Color,
}

struct State {
    started: Instant,
    now: Instant,
}

pub fn spinner<'a>(size: f32, colour: Color) -> Element<'a> {
    iced::Element::new(Spinner {
        handle: symbols::find("loading"),
        size,
        colour,
    })
}

impl Widget<Message, Theme, iced::Renderer> for Spinner {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        let now = Instant::now();
        tree::State::new(State { started: now, now })
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.size), Length::Fixed(self.size))
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::atomic(limits, self.size, self.size)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        _layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            tree.state.downcast_mut::<State>().now = *now;
            shell.request_redraw_at(*now + FRAME);
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let turned = state
            .now
            .saturating_duration_since(state.started)
            .as_secs_f32()
            / TURN;
        if let Some(handle) = &self.handle {
            renderer.draw_svg(
                Svg::new(handle.clone())
                    .color(self.colour)
                    .rotation(Radians(turned.fract() * std::f32::consts::TAU)),
                layout.bounds(),
                *viewport,
            );
        }
    }
}
