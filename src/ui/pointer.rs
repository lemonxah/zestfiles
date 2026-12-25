use crate::app::wheel::{PIXELS_PER_STEP, Steps};
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Size, Vector};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Press(mouse::Button),
    DoubleClick,
    Release(mouse::Button),
    Move,
    Leave,
    Lost,
    Wheel(i32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pointer {
    pub kind: Kind,
    pub point: Point,
    pub window: Point,
    pub bounds: Size,
}

pub struct Area<'a, Message, Theme, Renderer> {
    content: Element<'a, Message, Theme, Renderer>,
    message: Box<dyn Fn(Pointer) -> Message + 'a>,
    beside: Option<Box<dyn Fn(Point) -> bool + 'a>>,
}

pub fn area<'a, Message, Theme, Renderer>(
    content: impl Into<Element<'a, Message, Theme, Renderer>>,
    message: impl Fn(Pointer) -> Message + 'a,
) -> Area<'a, Message, Theme, Renderer> {
    Area {
        content: content.into(),
        message: Box::new(message),
        beside: None,
    }
}

impl<'a, Message, Theme, Renderer> Area<'a, Message, Theme, Renderer> {
    pub fn covering(self, beside: impl Fn(Point) -> bool + 'a) -> Self {
        Self {
            beside: Some(Box::new(beside)),
            ..self
        }
    }
}

#[derive(Default)]
struct State {
    last: Option<Point>,
    inside: bool,
    held: bool,
    control: bool,
    passing: bool,
    wheel: Steps,
    click: Option<mouse::Click>,
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer>
    for Area<'_, Message, Theme, Renderer>
where
    Renderer: renderer::Renderer,
{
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
        renderer: &Renderer,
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
        renderer: &Renderer,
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
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        tree.state.downcast_mut::<State>().passing = false;
        if let Event::Keyboard(iced::keyboard::Event::ModifiersChanged(modifiers)) = event {
            let state = tree.state.downcast_mut::<State>();
            if state.control != modifiers.control() {
                state.control = modifiers.control();
                state.wheel = Steps::default();
            }
        }
        if let Event::Mouse(mouse::Event::WheelScrolled { delta }) = event
            && tree.state.downcast_ref::<State>().control
            && let Some(position) = cursor.position_over(layout.bounds())
        {
            let amount = match delta {
                mouse::ScrollDelta::Lines { y, .. } => *y,
                mouse::ScrollDelta::Pixels { y, .. } => y / PIXELS_PER_STEP,
            };
            let steps = tree.state.downcast_mut::<State>().wheel.take(amount);
            let bounds = layout.bounds();
            if steps != 0 {
                shell.publish((self.message)(Pointer {
                    kind: Kind::Wheel(steps),
                    point: Point::new(position.x - bounds.x, position.y - bounds.y),
                    window: position,
                    bounds: bounds.size(),
                }));
            }
            shell.capture_event();
            return;
        }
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
        let state = tree.state.downcast_mut::<State>();
        let bounds = layout.bounds();
        let make = |kind, position: Point| Pointer {
            kind,
            point: Point::new(position.x - bounds.x, position.y - bounds.y),
            window: position,
            bounds: bounds.size(),
        };
        let Event::Mouse(event) = event else {
            return;
        };
        if let mouse::Event::ButtonReleased(button) = event {
            if *button == mouse::Button::Left && !state.held {
                return;
            }
            if *button == mouse::Button::Left {
                state.held = false;
            }
            if let Some(position) = cursor.land().position() {
                shell.publish((self.message)(make(Kind::Release(*button), position)));
                if state.inside && !state.held && !cursor.is_over(bounds) {
                    state.inside = false;
                    shell.publish((self.message)(make(Kind::Leave, position)));
                }
            }
            return;
        }
        if shell.is_event_captured() {
            return;
        }
        let inside = cursor.is_over(bounds);
        match event {
            mouse::Event::ButtonPressed(button) if inside => {
                let Some(position) = cursor.position() else {
                    return;
                };
                state.inside = true;
                shell.publish((self.message)(make(Kind::Press(*button), position)));
                state.passing = *button == mouse::Button::Right
                    && self.beside.as_ref().is_some_and(|beside| beside(position));
                if state.passing {
                    return;
                }
                if *button == mouse::Button::Left {
                    state.held = true;
                    let click = mouse::Click::new(position, *button, state.click);
                    if click.kind() == mouse::click::Kind::Double {
                        shell.publish((self.message)(make(Kind::DoubleClick, position)));
                    }
                    state.click = Some(click);
                }
                shell.capture_event();
            }
            mouse::Event::CursorMoved { .. } => {
                let Some(position) = cursor.land().position() else {
                    return;
                };
                if state.last == Some(position) {
                    return;
                }
                state.last = Some(position);
                if inside || state.held {
                    state.inside |= inside;
                    shell.publish((self.message)(make(Kind::Move, position)));
                } else if state.inside {
                    state.inside = false;
                    shell.publish((self.message)(make(Kind::Leave, position)));
                }
            }
            mouse::Event::CursorLeft => {
                let held = std::mem::take(&mut state.held);
                if std::mem::take(&mut state.inside) || held {
                    let position = state.last.unwrap_or_default();
                    let kind = if held { Kind::Lost } else { Kind::Leave };
                    shell.publish((self.message)(make(kind, position)));
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let found = self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        );
        let covers = self.beside.is_some()
            && !tree.state.downcast_ref::<State>().passing
            && cursor.is_over(layout.bounds());
        if covers && found == mouse::Interaction::None {
            mouse::Interaction::Idle
        } else {
            found
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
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
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message, Theme, Renderer> From<Area<'a, Message, Theme, Renderer>>
    for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: renderer::Renderer + 'a,
{
    fn from(area: Area<'a, Message, Theme, Renderer>) -> Self {
        Element::new(area)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::{Space, container};
    use iced_test::Simulator;

    fn run(events: impl IntoIterator<Item = (Point, Event)>) -> Vec<Pointer> {
        let content = container(
            container(area::<_, iced::Theme, iced::Renderer>(
                Space::new().width(100).height(50),
                |pointer| pointer,
            ))
            .padding(20),
        );
        let mut simulator = Simulator::with_size(
            iced::Settings::default(),
            Size::new(300.0, 200.0),
            Element::from(content),
        );
        for (point, event) in events {
            simulator.point_at(point);
            let _ = simulator.simulate([event]);
        }
        simulator.into_messages().collect()
    }

    fn moved(x: f32, y: f32) -> (Point, Event) {
        let position = Point::new(x, y);
        (
            position,
            Event::Mouse(mouse::Event::CursorMoved { position }),
        )
    }

    fn pressed(x: f32, y: f32, button: mouse::Button) -> (Point, Event) {
        (
            Point::new(x, y),
            Event::Mouse(mouse::Event::ButtonPressed(button)),
        )
    }

    fn released(x: f32, y: f32) -> (Point, Event) {
        (
            Point::new(x, y),
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
        )
    }

    fn kinds(messages: &[Pointer]) -> Vec<Kind> {
        messages.iter().map(|pointer| pointer.kind).collect()
    }

    #[test]
    fn reports_points_relative_to_the_area_and_the_window() {
        let messages = run([pressed(30.0, 25.0, mouse::Button::Right)]);
        assert_eq!(kinds(&messages), [Kind::Press(mouse::Button::Right)]);
        assert_eq!(messages[0].point, Point::new(10.0, 5.0));
        assert_eq!(messages[0].window, Point::new(30.0, 25.0));
        assert_eq!(messages[0].bounds, Size::new(100.0, 50.0));
    }

    #[test]
    fn a_held_button_keeps_reporting_outside_the_area() {
        let messages = run([
            pressed(30.0, 25.0, mouse::Button::Left),
            moved(200.0, 150.0),
            released(200.0, 150.0),
            moved(210.0, 150.0),
        ]);
        assert_eq!(
            kinds(&messages),
            [
                Kind::Press(mouse::Button::Left),
                Kind::Move,
                Kind::Release(mouse::Button::Left),
                Kind::Leave,
            ]
        );
    }

    #[test]
    fn two_quick_presses_are_a_double_click() {
        let messages = run([
            pressed(30.0, 25.0, mouse::Button::Left),
            released(30.0, 25.0),
            pressed(30.0, 25.0, mouse::Button::Left),
        ]);
        assert_eq!(kinds(&messages).last(), Some(&Kind::DoubleClick));
    }

    #[test]
    fn presses_outside_are_ignored() {
        assert!(run([pressed(250.0, 150.0, mouse::Button::Left)]).is_empty());
        assert!(run([released(30.0, 25.0)]).is_empty());
    }
}
