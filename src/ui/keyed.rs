use crate::app::keys;
use crate::app::message::Message;
use crate::ui::kit::{self, Element, Look};
use crate::ui::style::Style;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::operation::focusable::Focusable;
use iced::advanced::widget::{Id, Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer, Shell, Widget, mouse, overlay, renderer};
use iced::border::{Border, Radius};
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key, Modifiers};
use iced::widget::{Button, button};
use iced::{Color, Event, Length, Padding, Rectangle, Size, Theme, Vector, touch};
use std::ops::RangeInclusive;

const GAP: f32 = 3.0;
const THICK: f32 = 2.0;

pub struct Stroke<'a> {
    pub key: &'a Key,
    pub modified: &'a Key,
    pub modifiers: Modifiers,
    pub bounds: Rectangle,
}

pub enum Reply {
    Stay(Message),
    Leave(Message),
}

type Pressed<'a> = Box<dyn Fn() -> Message + 'a>;
type Answer<'a> = Box<dyn Fn(&Stroke<'_>) -> Option<Reply> + 'a>;

pub struct Keyed<'a> {
    content: Element<'a>,
    style: Style,
    id: Option<Id>,
    pressed: Option<Pressed<'a>>,
    answer: Option<Answer<'a>>,
    ring: Padding,
    enabled: bool,
    leaves: bool,
    sealed: bool,
}

pub fn keyed<'a>(style: Style, content: impl Into<Element<'a>>) -> Keyed<'a> {
    Keyed {
        content: content.into(),
        style,
        id: None,
        pressed: None,
        answer: None,
        ring: Padding::new(GAP),
        enabled: true,
        leaves: false,
        sealed: false,
    }
}

impl<'a> Keyed<'a> {
    pub fn id(mut self, id: impl Into<Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn on_press(mut self, message: impl Fn() -> Message + 'a) -> Self {
        self.pressed = Some(Box::new(message));
        self
    }

    pub fn on_key(mut self, answer: impl Fn(&Stroke<'_>) -> Option<Reply> + 'a) -> Self {
        self.answer = Some(Box::new(answer));
        self
    }

    pub fn ring_inside(self) -> Self {
        self.ring(Padding::ZERO)
    }

    pub fn ring(mut self, around: Padding) -> Self {
        self.ring = around;
        self
    }

    pub fn leaves(mut self) -> Self {
        self.leaves = true;
        self
    }

    pub fn sealed(mut self) -> Self {
        self.sealed = true;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    fn strike(&self, stroke: &Stroke<'_>, repeat: bool) -> Option<Option<Reply>> {
        if let Some(reply) = self.answer.as_ref().and_then(|answer| answer(stroke)) {
            return Some((!repeat || keys::motion(stroke.key).is_some()).then_some(reply));
        }
        is_press(stroke.modified, stroke.modifiers).then(|| {
            let message = self.pressed.as_ref().filter(|_| self.enabled && !repeat)?();
            Some(if self.leaves {
                Reply::Leave(message)
            } else {
                Reply::Stay(message)
            })
        })
    }
}

pub fn is_press(key: &Key, modifiers: Modifiers) -> bool {
    modifiers.is_empty()
        && match key {
            Key::Named(name) => matches!(name, Named::Enter | Named::Space),
            Key::Character(text) => text == " ",
            Key::Unidentified => false,
        }
}

pub fn slide(key: &Key, limits: &RangeInclusive<f32>, value: f32, step: f32) -> Option<f32> {
    let (least, most) = (*limits.start(), *limits.end());
    let page = ((most - least) / step / 10.0).round().max(1.0);
    let by = match key {
        Key::Named(Named::ArrowRight | Named::ArrowUp) => 1.0,
        Key::Named(Named::ArrowLeft | Named::ArrowDown) => -1.0,
        Key::Named(Named::PageUp) => page,
        Key::Named(Named::PageDown) => -page,
        Key::Named(Named::Home) => return Some(least),
        Key::Named(Named::End) => return Some(most),
        _ => return None,
    };
    let steps = ((value - least) / step).round() + by;
    Some((least + steps * step).clamp(least, most))
}

pub fn draw_ring(
    renderer: &mut iced::Renderer,
    style: Style,
    bounds: Rectangle,
    around: Padding,
    viewport: &Rectangle,
) {
    let ring = Rectangle {
        x: bounds.x - around.left,
        y: bounds.y - around.top,
        width: bounds.width + around.x(),
        height: bounds.height + around.y(),
    };
    let Some(clip) = ring.intersection(viewport) else {
        return;
    };
    renderer.with_layer(clip, |renderer| {
        renderer.fill_quad(
            renderer::Quad {
                bounds: ring,
                border: Border {
                    color: style.accent,
                    width: THICK,
                    radius: Radius::from(style.radius + around.top.max(0.0)),
                },
                ..renderer::Quad::default()
            },
            Color::TRANSPARENT,
        );
    });
}

#[derive(Default)]
pub struct State {
    pub focused: bool,
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn focus(&mut self) {
        self.focused = true;
    }

    fn unfocus(&mut self) {
        self.focused = false;
    }
}

pub fn is_pointer_press(event: &Event) -> bool {
    matches!(
        event,
        Event::Mouse(mouse::Event::ButtonPressed(_))
            | Event::Touch(touch::Event::FingerPressed { .. })
    )
}

impl Widget<Message, Theme, iced::Renderer> for Keyed<'_> {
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
        let state = tree.state.downcast_mut::<State>();
        if self.enabled || state.focused {
            operation.focusable(self.id.as_ref(), layout.bounds(), state);
        }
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
        if state.focused && is_pointer_press(event) {
            state.focused = false;
            shell.request_redraw();
        }
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modified_key,
            modifiers,
            repeat,
            ..
        }) = event
        {
            if !state.focused {
                if !self.sealed {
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
                }
                return;
            }
            if shell.is_event_captured() {
                return;
            }
            let stroke = Stroke {
                key,
                modified: modified_key,
                modifiers: *modifiers,
                bounds: layout.bounds(),
            };
            let Some(reply) = self.strike(&stroke, *repeat) else {
                return;
            };
            shell.capture_event();
            match reply {
                Some(Reply::Stay(message)) => shell.publish(message),
                Some(Reply::Leave(message)) => {
                    state.focused = false;
                    shell.publish(message);
                }
                None => {}
            }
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
        if tree.state.downcast_ref::<State>().focused {
            draw_ring(renderer, self.style, layout.bounds(), self.ring, viewport);
        }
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

impl<'a> From<Keyed<'a>> for Element<'a> {
    fn from(keyed: Keyed<'a>) -> Self {
        iced::Element::new(keyed)
    }
}

pub struct Press<'a> {
    button: Button<'a, Message>,
    message: Option<Message>,
    style: Style,
    id: Option<Id>,
    answer: Option<Answer<'a>>,
    inside: bool,
    leaves: bool,
    pointer_only: bool,
}

pub fn press<'a>(
    style: Style,
    content: impl Into<Element<'a>>,
    message: Option<Message>,
) -> Press<'a> {
    Press {
        button: button(content).on_press_maybe(message.clone()),
        message,
        style,
        id: None,
        answer: None,
        inside: false,
        leaves: false,
        pointer_only: false,
    }
}

impl<'a> Press<'a> {
    pub fn look(self, look: Look) -> Self {
        let style = self.style;
        let press = self.style(move |_, status| kit::button_style(style, look, status));
        if look == Look::Danger {
            press.risky()
        } else {
            press
        }
    }

    pub fn style(mut self, style: impl Fn(&Theme, button::Status) -> button::Style + 'a) -> Self {
        self.button = self.button.style(style);
        self
    }

    pub fn padding(mut self, padding: impl Into<Padding>) -> Self {
        self.button = self.button.padding(padding);
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.button = self.button.width(width);
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.button = self.button.height(height);
        self
    }

    pub fn risky(mut self) -> Self {
        self.id = Some(super::focus::risky());
        self
    }

    pub fn id(mut self, id: impl Into<Id>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn by_key(mut self, message: Message) -> Self {
        self.message = Some(message);
        self
    }

    pub fn on_key(mut self, answer: impl Fn(&Stroke<'_>) -> Option<Reply> + 'a) -> Self {
        self.answer = Some(Box::new(answer));
        self
    }

    pub fn leaves(mut self) -> Self {
        self.leaves = true;
        self
    }

    pub fn pointer_only(mut self) -> Self {
        self.pointer_only = true;
        self
    }

    pub fn ring_inside(mut self) -> Self {
        self.inside = true;
        self
    }
}

impl<'a> From<Press<'a>> for Element<'a> {
    fn from(press: Press<'a>) -> Self {
        if press.pointer_only {
            return press.button.into();
        }
        let mut keyed = keyed(press.style, press.button).enabled(press.message.is_some());
        keyed.id = press.id;
        keyed.answer = press.answer;
        keyed.leaves = press.leaves;
        if press.inside {
            keyed = keyed.ring_inside();
        }
        if let Some(message) = press.message {
            keyed = keyed.on_press(move || message.clone());
        }
        keyed.into()
    }
}
