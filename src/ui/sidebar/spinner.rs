use crate::app::message::Message;
use crate::ui::kit::{Element, fade};
use iced::widget::canvas::{Action, Canvas, Event, Geometry, LineCap, Path, Program, Stroke};
use iced::widget::canvas::{Frame, path::Arc};
use iced::{Color, Radians, Rectangle, Theme, mouse, window};
use std::f32::consts::{PI, TAU};
use std::time::{Duration, Instant};

const FRAME: Duration = Duration::from_millis(40);
const TURN: Duration = Duration::from_millis(1200);

struct Spinner {
    colour: Color,
}

#[derive(Default)]
struct State {
    since: Option<Instant>,
    angle: f32,
}

pub fn spinner<'a>(size: f32, colour: Color) -> Element<'a> {
    Canvas::new(Spinner { colour })
        .width(size)
        .height(size)
        .into()
}

impl Program<Message> for Spinner {
    type State = State;

    fn update(
        &self,
        state: &mut State,
        event: &Event,
        _bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return None;
        };
        let since = state.since.get_or_insert(*now);
        let turns = now.duration_since(*since).as_secs_f32() / TURN.as_secs_f32();
        state.angle = turns.fract() * TAU;
        Some(Action::request_redraw_at(*now + FRAME))
    }

    fn draw(
        &self,
        state: &State,
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let width = (bounds.width / 7.0).max(1.5);
        let radius = (bounds.width - width) / 2.0;
        let line = |colour| {
            Stroke::default()
                .with_width(width)
                .with_line_cap(LineCap::Round)
                .with_color(colour)
        };
        let centre = frame.center();
        frame.stroke(&Path::circle(centre, radius), line(fade(self.colour, 0.25)));
        let arc = Path::new(|path| {
            path.arc(Arc {
                center: centre,
                radius,
                start_angle: Radians(state.angle),
                end_angle: Radians(state.angle + PI * 0.6),
            });
        });
        frame.stroke(&arc, line(self.colour));
        vec![frame.into_geometry()]
    }
}
