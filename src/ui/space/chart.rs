use super::{colour, grounds};
use crate::app::message::{Message, PaneId};
use crate::app::space::{Map, SpaceMessage, Spot};
use crate::ui::kit::{fade, mix};
use crate::ui::style::Style;
use iced::widget::canvas::{
    Action, Cache, Canvas, Event, Fill, Frame, Geometry, Path, Program, Stroke, fill, path::Builder,
};
use iced::{Color, Element, Length, Point, Rectangle, Theme, Vector, mouse};
use std::cell::RefCell;
use std::f32::consts::{FRAC_PI_2, TAU};
use zestfiles_core::space::{Scan, Slice, What, rings};

const HOLE: f32 = 0.34;
const LEAST_RING: f32 = 13.0;
const MOST_RINGS: f32 = 5.0;
const LEAST_ARC: f32 = 3.5;
const GAP: f32 = 1.5;
const WHOLE: f32 = 0.9999;
const STEP: f32 = 0.35;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rings {
    pub centre: Point,
    pub hole: f32,
    pub width: f32,
    pub count: usize,
}

impl Rings {
    pub fn within(area: iced::Size) -> Self {
        let radius = (area.width.min(area.height) / 2.0 - 2.0).max(1.0);
        let hole = radius * HOLE;
        let count = ((radius - hole) / LEAST_RING)
            .floor()
            .clamp(1.0, MOST_RINGS);
        Self {
            centre: Point::new(area.width / 2.0, area.height / 2.0),
            hole,
            width: (radius - hole) / count,
            count: count as usize,
        }
    }

    pub fn inner(&self, ring: usize) -> f32 {
        self.hole + self.width * ring as f32
    }

    pub fn slices(&self, scan: &Scan, shown: u32) -> Vec<Slice> {
        let least: Vec<f32> = (0..self.count)
            .map(|ring| LEAST_ARC / (TAU * (self.inner(ring) + self.width / 2.0)))
            .collect();
        rings(scan, shown, &least)
    }

    pub fn middle(&self, slice: &Slice) -> Point {
        let radius = self.inner(slice.ring) + self.width / 2.0;
        self.at(radius, angle(slice.start + slice.sweep / 2.0))
    }

    fn at(&self, radius: f32, angle: f32) -> Point {
        self.centre + Vector::new(angle.cos(), angle.sin()) * radius
    }

    fn target(&self, slices: &[Slice], point: Point) -> Option<Target> {
        let away = point - self.centre;
        let distance = away.x.hypot(away.y);
        if distance < self.hole - GAP {
            return Some(Target::Centre);
        }
        let ring = ((distance - self.hole).max(0.0) / self.width) as usize;
        let turn = ((away.y.atan2(away.x) + FRAC_PI_2) / TAU).rem_euclid(1.0);
        slices
            .iter()
            .find(|slice| slice.ring == ring && slice.holds(turn))
            .map(|slice| Target::Slice(slice.what, slice.bytes))
    }

    fn sweep(&self, path: &mut Builder, radius: f32, from: f32, to: f32) {
        let steps = ((to - from).abs() / STEP).ceil().max(1.0);
        let step = (to - from) / steps;
        for at in 0..steps as usize {
            let start = from + step * at as f32;
            let control = self.at(radius / (step / 2.0).cos(), start + step / 2.0);
            path.quadratic_curve_to(control, self.at(radius, start + step));
        }
    }

    fn shape(&self, slice: &Slice) -> Path {
        let inner = self.inner(slice.ring);
        let outer = inner + self.width - GAP;
        if slice.sweep >= WHOLE {
            return Path::new(|path| {
                path.circle(self.centre, inner);
                path.circle(self.centre, outer);
            });
        }
        let (start, end) = (angle(slice.start), angle(slice.start + slice.sweep));
        let edge = |radius: f32| (GAP / 2.0 / radius).min((end - start) / 4.0);
        Path::new(|path| {
            path.move_to(self.at(outer, start + edge(outer)));
            self.sweep(path, outer, start + edge(outer), end - edge(outer));
            path.line_to(self.at(inner, end - edge(inner)));
            self.sweep(path, inner, end - edge(inner), start + edge(inner));
            path.close();
        })
    }
}

fn angle(turn: f32) -> f32 {
    turn * TAU - FRAC_PI_2
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Centre,
    Slice(What, u64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Shown {
    revision: u64,
    folder: u32,
}

#[derive(Clone, Debug, PartialEq)]
struct Look {
    shown: Shown,
    style: Style,
    dark: bool,
    over: Option<Target>,
    selected: Vec<What>,
    size: iced::Size,
}

#[derive(Default)]
pub struct State {
    cache: Cache,
    drawn: RefCell<Option<Look>>,
    seen: Shown,
    over: Option<Target>,
    pressed: Option<Target>,
}

pub struct Chart<'a> {
    pub pane: PaneId,
    pub style: Style,
    pub dark: bool,
    pub map: &'a Map,
    pub scan: &'a Scan,
    pub folder: u32,
    pub selected: Vec<What>,
    pub above: bool,
}

pub fn chart<'a>(chart: Chart<'a>) -> Element<'a, Message> {
    Canvas::new(chart)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

impl Chart<'_> {
    fn shown(&self) -> Shown {
        Shown {
            revision: self.map.revision,
            folder: self.folder,
        }
    }

    fn target(&self, bounds: Rectangle, cursor: mouse::Cursor) -> Option<Target> {
        let point = cursor.position_in(bounds)?;
        let rings = Rings::within(bounds.size());
        rings
            .target(&rings.slices(self.scan, self.folder), point)
            .filter(|target| self.above || *target != Target::Centre)
    }

    fn spot(&self, target: Option<Target>) -> Option<Spot> {
        match target {
            Some(Target::Slice(what, bytes)) => Some(Spot::of(self.scan, what, bytes)),
            _ => None,
        }
    }

    fn tell(&self, message: SpaceMessage) -> Action<Message> {
        Action::publish(Message::Space(self.pane, message))
    }

    fn paint(&self, slice: &Slice) -> Color {
        let hue = self
            .scan
            .name(slice.branch)
            .and_then(|name| self.map.hue(name));
        match slice.what {
            What::Rest { .. } => grounds(self.style).rest,
            what => colour(
                self.style,
                self.dark,
                hue,
                matches!(what, What::File { .. }),
                slice.ring,
            ),
        }
    }

    fn picture(&self, frame: &mut Frame, over: Option<Target>) {
        let rings = Rings::within(frame.size());
        let slices = rings.slices(self.scan, self.folder);
        let disc = Path::circle(rings.centre, rings.hole - GAP * 2.0);
        if over == Some(Target::Centre) {
            frame.fill(&disc, self.style.hover);
        }
        if slices.is_empty() {
            let track = Path::circle(rings.centre, rings.hole + rings.width / 2.0);
            let stroke = Stroke::default()
                .with_width(rings.width - GAP)
                .with_color(fade(self.style.text, 0.08));
            frame.stroke(&track, stroke);
        }
        let mut marked = Vec::new();
        for slice in &slices {
            let shape = rings.shape(slice);
            let hovered = over == Some(Target::Slice(slice.what, slice.bytes));
            let colour = self.paint(slice);
            let colour = if hovered {
                mix(colour, self.style.text, 0.25)
            } else {
                colour
            };
            let fill = Fill {
                rule: fill::Rule::EvenOdd,
                ..Fill::from(colour)
            };
            frame.fill(&shape, fill);
            if self.selected.contains(&slice.what) {
                marked.push(shape);
            }
        }
        for shape in marked {
            let stroke = Stroke::default()
                .with_width(2.0)
                .with_color(self.style.text);
            frame.stroke(&shape, stroke);
        }
    }
}

impl Program<Message> for Chart<'_> {
    type State = State;

    fn update(
        &self,
        state: &mut State,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<Action<Message>> {
        let Event::Mouse(event) = event else {
            return None;
        };
        let target = self.target(bounds, cursor);
        match event {
            mouse::Event::ButtonPressed(button) => {
                cursor.position_in(bounds)?;
                let point = cursor.position()?;
                state.pressed = target.filter(|_| *button == mouse::Button::Left);
                match button {
                    mouse::Button::Right => {
                        let menu = SpaceMessage::Menu(self.spot(target), point);
                        Some(self.tell(menu).and_capture())
                    }
                    mouse::Button::Middle => {
                        let spot = self.spot(target)?;
                        Some(self.tell(SpaceMessage::Behind(spot)).and_capture())
                    }
                    mouse::Button::Left => Some(Action::capture()),
                    _ => None,
                }
            }
            mouse::Event::ButtonReleased(mouse::Button::Left) => {
                let pressed = state.pressed.take()?;
                match target.filter(|target| *target == pressed)? {
                    Target::Centre => Some(self.tell(SpaceMessage::Up).and_capture()),
                    target => {
                        let spot = self.spot(Some(target))?;
                        Some(self.tell(SpaceMessage::Picked(spot)).and_capture())
                    }
                }
            }
            mouse::Event::CursorMoved { .. }
            | mouse::Event::CursorEntered
            | mouse::Event::CursorLeft => {
                let shown = self.shown();
                if state.seen == shown && state.over == target {
                    return None;
                }
                (state.seen, state.over) = (shown, target);
                Some(self.tell(SpaceMessage::Hovered(self.spot(target))))
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        state: &State,
        renderer: &iced::Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let look = Look {
            shown: self.shown(),
            style: self.style,
            dark: self.dark,
            over: state.over.filter(|_| state.seen == self.shown()),
            selected: self.selected.clone(),
            size: bounds.size(),
        };
        let mut drawn = state.drawn.borrow_mut();
        if drawn.as_ref() != Some(&look) {
            state.cache.clear();
        }
        let picture = state.cache.draw(renderer, bounds.size(), |frame| {
            self.picture(frame, look.over);
        });
        *drawn = Some(look);
        vec![picture]
    }

    fn mouse_interaction(
        &self,
        _state: &State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if self.target(bounds, cursor).is_some() {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }
}
