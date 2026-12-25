use super::focus::Reveal;
use super::keyed::{State as Focus, draw_ring, is_pointer_press, is_press};
use super::kit::{self, Element};
use super::style::Style;
use crate::app::message::Message;
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{Alignment, LineHeight, Shaping, Wrapping};
use iced::advanced::widget::operation::focusable::Focusable;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Overlay, Renderer, Shell, Text, Widget, mouse, overlay, renderer};
use iced::alignment::Vertical;
use iced::border::{self, Border};
use iced::keyboard::key::Named;
use iced::keyboard::{self, Key, Modifiers};
use iced::{
    Color, Event, Length, Padding, Pixels, Point, Rectangle, Shadow, Size, Theme, Vector, touch,
};

const INSET: f32 = 10.0;
const AROUND: f32 = 12.0;
const PAGE: usize = 8;

type Pick<'a> = Box<dyn Fn(usize) -> Option<Message> + 'a>;

pub struct Choice<'a> {
    closed: Element<'a>,
    style: Style,
    label: Option<String>,
    options: Vec<String>,
    selected: Option<usize>,
    pick: Pick<'a>,
}

impl<'a> Choice<'a> {
    pub fn new(
        style: Style,
        closed: impl Into<Element<'a>>,
        label: Option<String>,
        options: Vec<String>,
        selected: Option<usize>,
        pick: impl Fn(usize) -> Option<Message> + 'a,
    ) -> Self {
        Self {
            closed: closed.into(),
            style,
            label,
            options,
            selected,
            pick: Box::new(pick),
        }
    }

    fn step(&self, key: &Key, from: Option<usize>) -> Option<usize> {
        let last = self.options.len().checked_sub(1)?;
        Some(match (key, from) {
            (Key::Named(Named::Home), _) => 0,
            (Key::Named(Named::End), _) => last,
            (Key::Named(Named::ArrowDown | Named::PageDown), None) => 0,
            (Key::Named(Named::ArrowUp | Named::PageUp), None) => last,
            (Key::Named(Named::ArrowDown), Some(at)) => at.saturating_add(1).min(last),
            (Key::Named(Named::ArrowUp), Some(at)) => at.saturating_sub(1),
            (Key::Named(Named::PageDown), Some(at)) => at.saturating_add(PAGE).min(last),
            (Key::Named(Named::PageUp), Some(at)) => at.saturating_sub(PAGE),
            _ => return None,
        })
    }

    fn starting(&self, letter: &str, from: Option<usize>) -> Option<usize> {
        let letter = letter.to_lowercase();
        let count = self.options.len();
        let start = from.map_or(0, |at| at + 1);
        (0..count)
            .map(|step| (start + step) % count)
            .find(|index| self.options[*index].to_lowercase().starts_with(&letter))
    }

    fn publish(&self, index: Option<usize>, shell: &mut Shell<'_, Message>) {
        if index != self.selected
            && let Some(message) = index.and_then(|index| (self.pick)(index))
        {
            shell.publish(message);
        }
    }

    fn key(
        &self,
        state: &mut State,
        key: &Key,
        modifiers: Modifiers,
        repeat: bool,
        shell: &mut Shell<'_, Message>,
    ) {
        if !state.open {
            if !state.focus.focused {
                return;
            }
            let down = modifiers.alt() && *key == Key::Named(Named::ArrowDown);
            if is_press(key, modifiers) || down {
                if !repeat {
                    state.show(self.selected);
                    shell.request_redraw();
                }
                shell.capture_event();
            } else if modifiers.is_empty()
                && let Some(index) = self.step(key, self.selected)
            {
                self.publish(Some(index), shell);
                shell.capture_event();
            }
            return;
        }
        if *key == Key::Named(Named::Tab) {
            state.open = false;
            shell.request_redraw();
            return;
        }
        shell.capture_event();
        if *key == Key::Named(Named::Escape) {
            state.open = false;
            shell.publish(Message::ListClosed);
        } else if is_press(key, modifiers) {
            if repeat {
                return;
            }
            state.open = false;
            self.publish(state.marked, shell);
        } else {
            let letter = match key {
                Key::Character(letter) if (modifiers - Modifiers::SHIFT).is_empty() => {
                    Some(letter.as_str())
                }
                _ => None,
            };
            let index = letter.map_or_else(
                || self.step(key, state.marked),
                |letter| self.starting(letter, state.marked),
            );
            if index.is_some() {
                state.marked = index;
                state.reveal = true;
            }
        }
        shell.request_redraw();
    }
}

struct State {
    focus: Focus,
    open: bool,
    marked: Option<usize>,
    reveal: bool,
    list: Tree,
}

impl State {
    fn show(&mut self, selected: Option<usize>) {
        self.open = true;
        self.marked = selected;
        self.reveal = true;
    }
}

impl Focusable for State {
    fn is_focused(&self) -> bool {
        self.focus.is_focused()
    }

    fn focus(&mut self) {
        self.focus.focus();
    }

    fn unfocus(&mut self) {
        self.focus.unfocus();
        self.open = false;
    }
}

impl Widget<Message, Theme, iced::Renderer> for Choice<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            focus: Focus::default(),
            open: false,
            marked: None,
            reveal: false,
            list: Tree::empty(),
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.closed)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.closed));
    }

    fn size(&self) -> Size<Length> {
        self.closed.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.closed
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        if let Some(label) = &self.label {
            operation.text(None, layout.bounds(), label);
        }
        let state = tree.state.downcast_mut::<State>();
        operation.focusable(None, layout.bounds(), state);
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
        if let Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modified_key,
            modifiers,
            repeat,
            ..
        }) = event
        {
            if !shell.is_event_captured() {
                let key = if is_press(modified_key, *modifiers) {
                    modified_key
                } else {
                    key
                };
                self.key(state, key, *modifiers, *repeat, shell);
            }
            return;
        }
        if is_pointer_press(event) {
            if state.focus.focused {
                state.focus.focused = false;
                shell.request_redraw();
            }
            let main = matches!(
                event,
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) | Event::Touch(_)
            );
            if main && state.open {
                state.open = false;
                shell.capture_event();
                shell.request_redraw();
            } else if main && cursor.is_over(layout.bounds()) {
                state.show(self.selected);
                shell.capture_event();
                shell.request_redraw();
            }
            return;
        }
        self.closed.as_widget_mut().update(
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
        self.closed.as_widget().mouse_interaction(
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
        self.closed.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            &viewport.expand(1.0),
        );
        let state = tree.state.downcast_ref::<State>();
        if state.open {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: layout.bounds(),
                    border: Border {
                        color: self.style.accent,
                        ..kit::border(self.style)
                    },
                    ..renderer::Quad::default()
                },
                Color::TRANSPARENT,
            );
        }
        if state.focus.focused {
            draw_ring(
                renderer,
                self.style,
                layout.bounds(),
                Padding::new(3.0),
                viewport,
            );
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        _renderer: &iced::Renderer,
        _viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        let state = tree.state.downcast_mut::<State>();
        if !state.open {
            return None;
        }
        let marked = state.marked;
        let rows = Rows {
            options: &self.options,
            marked: &mut state.marked,
            open: &mut state.open,
            pick: &self.pick,
            selected: self.selected,
            style: self.style,
        };
        let list: Element<'b> = kit::scroll(self.style, iced::Element::new(rows)).into();
        state.list.diff(&list);
        Some(overlay::Element::new(Box::new(List {
            list,
            tree: &mut state.list,
            style: self.style,
            anchor: layout.bounds() + translation,
            marked,
            reveal: &mut state.reveal,
        })))
    }
}

struct List<'b> {
    list: Element<'b>,
    tree: &'b mut Tree,
    style: Style,
    anchor: Rectangle,
    marked: Option<usize>,
    reveal: &'b mut bool,
}

impl Overlay<Message, Theme, iced::Renderer> for List<'_> {
    fn layout(&mut self, renderer: &iced::Renderer, bounds: Size) -> layout::Node {
        let Rectangle {
            x,
            y,
            width,
            height,
        } = self.anchor;
        let below = bounds.height - (y + height);
        let downwards = below > y;
        let limits = layout::Limits::new(
            Size::ZERO,
            Size::new(bounds.width - x, if downwards { below } else { y }),
        )
        .width(width);
        let node = self
            .list
            .as_widget_mut()
            .layout(self.tree, renderer, &limits);
        let tall = node.size().height;
        let node = node.move_to(Point::new(x, if downwards { y + height } else { y - tall }));
        if std::mem::take(self.reveal)
            && let Some(index) = self.marked
        {
            let row = row_height(self.style);
            let area = Rectangle::new(
                node.bounds().position() + Vector::new(0.0, index as f32 * row),
                Size::new(1.0, row),
            );
            self.list.as_widget_mut().operate(
                self.tree,
                Layout::new(&node),
                renderer,
                &mut Reveal(area) as &mut dyn Operation,
            );
        }
        node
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
        let bounds = layout.bounds();
        self.list.as_widget_mut().update(
            self.tree, event, layout, cursor, renderer, clipboard, shell, &bounds,
        );
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.list.as_widget().mouse_interaction(
            self.tree,
            layout,
            cursor,
            &layout.bounds(),
            renderer,
        )
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        let bounds = layout.bounds();
        renderer.fill_quad(
            renderer::Quad {
                bounds,
                border: kit::border(self.style),
                shadow: Shadow {
                    color: self.style.shadow,
                    offset: Vector::new(0.0, 4.0),
                    blur_radius: 16.0,
                },
                ..renderer::Quad::default()
            },
            self.style.raised,
        );
        self.list
            .as_widget()
            .draw(self.tree, renderer, theme, style, layout, cursor, &bounds);
    }
}

fn row_height(style: Style) -> f32 {
    f32::from(LineHeight::default().to_absolute(Pixels(style.size))) + AROUND
}

struct Rows<'b> {
    options: &'b [String],
    marked: &'b mut Option<usize>,
    open: &'b mut bool,
    pick: &'b dyn Fn(usize) -> Option<Message>,
    selected: Option<usize>,
    style: Style,
}

impl Rows<'_> {
    fn at(&self, layout: Layout<'_>, cursor: mouse::Cursor) -> Option<usize> {
        let point = cursor.position_in(layout.bounds())?;
        let index = (point.y / row_height(self.style)) as usize;
        (index < self.options.len()).then_some(index)
    }
}

impl Widget<Message, Theme, iced::Renderer> for Rows<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        _tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let height = row_height(self.style) * self.options.len() as f32;
        layout::Node::new(limits.resolve(Length::Fill, Length::Shrink, Size::new(0.0, height)))
    }

    fn update(
        &mut self,
        _tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        _viewport: &Rectangle,
    ) {
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let at = self.at(layout, cursor);
                if at.is_some() && at != *self.marked {
                    *self.marked = at;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
            | Event::Touch(touch::Event::FingerPressed { .. }) => {
                let Some(index) = self.at(layout, cursor) else {
                    return;
                };
                *self.open = false;
                if Some(index) != self.selected
                    && let Some(message) = (self.pick)(index)
                {
                    shell.publish(message);
                }
                shell.capture_event();
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::default()
        }
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let row = row_height(self.style);
        let first = ((viewport.y - bounds.y) / row).max(0.0) as usize;
        let shown = (viewport.height / row).ceil() as usize + 1;
        for (index, option) in self.options.iter().enumerate().skip(first).take(shown) {
            let marked = *self.marked == Some(index);
            let place = Rectangle {
                y: bounds.y + row * index as f32,
                height: row,
                ..bounds
            };
            if marked {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: place.x + 1.0,
                            width: place.width - 2.0,
                            ..place
                        },
                        border: border::rounded(self.style.radius),
                        ..renderer::Quad::default()
                    },
                    self.style.selection,
                );
            }
            iced::advanced::text::Renderer::fill_text(
                renderer,
                Text {
                    content: option.clone(),
                    bounds: Size::new(f32::INFINITY, row),
                    size: Pixels(self.style.size),
                    line_height: LineHeight::default(),
                    font: self.style.font,
                    align_x: Alignment::Default,
                    align_y: Vertical::Center,
                    shaping: Shaping::default(),
                    wrapping: Wrapping::default(),
                },
                Point::new(place.x + INSET, place.center_y()),
                if marked {
                    self.style.selection_text
                } else {
                    self.style.text
                },
                *viewport,
            );
        }
    }
}
