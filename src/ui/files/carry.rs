use crate::app::message::{Message, PaneId, PaneMessage};
use crate::ui::files::columns::Slot;
use crate::ui::files::item::MARGIN;
use crate::ui::kit::{Element, SMALL, fade};
use crate::ui::style::Style;
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{self, LineHeight, Renderer as _, Shaping, Wrapping};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, mouse, overlay, renderer};
use iced::alignment::{Horizontal, Vertical};
use iced::border::{Border, Radius};
use iced::keyboard::{self, Key, key::Named};
use iced::{Event, Length, Pixels, Point, Rectangle, Size, Theme, Vector};
use zestfiles_core::config::Column;

const FAR: f32 = 6.0;
const LINE: f32 = 3.0;

pub struct Carry<'a> {
    pub style: Style,
    pub pane: PaneId,
    pub slots: Vec<Slot>,
    pub titles: Vec<&'static str>,
    pub cells: Element<'a>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    column: Column,
    start: f32,
    now: f32,
    moved: bool,
}

#[derive(Default)]
struct State {
    held: Option<Held>,
}

fn edges(slots: &[Slot]) -> Vec<f32> {
    let mut edges = vec![0.0];
    let mut x = 0.0;
    for slot in slots {
        x += slot.width;
        edges.push(x);
    }
    edges
}

fn under(slots: &[Slot], x: f32) -> Option<usize> {
    let edges = edges(slots);
    (0..slots.len()).find(|index| (edges[*index]..edges[index + 1]).contains(&x))
}

fn gap(slots: &[Slot], from: usize, x: f32) -> Option<usize> {
    let edges = edges(slots);
    let gap = edges
        .windows(2)
        .filter(|pair| pair[0].midpoint(pair[1]) < x)
        .count();
    (gap != from && gap != from + 1).then_some(gap)
}

impl Carry<'_> {
    fn position(&self, column: Column) -> Option<usize> {
        self.slots.iter().position(|slot| slot.column == column)
    }

    fn placed(&self, held: Held) -> Option<(usize, usize)> {
        let from = self.position(held.column)?;
        Some((from, gap(&self.slots, from, held.now)?))
    }
}

impl Widget<Message, Theme, iced::Renderer> for Carry<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.cells)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.cells));
    }

    fn size(&self) -> Size<Length> {
        self.cells.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.cells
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
        self.cells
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
        let state = tree.state.downcast_mut::<State>();
        let mut inner = cursor;
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                state.held = cursor
                    .position_over(bounds)
                    .map(|point| point.x - bounds.x)
                    .and_then(|x| {
                        let slot = self.slots.get(under(&self.slots, x)?)?;
                        Some(Held {
                            column: slot.column,
                            start: x,
                            now: x,
                            moved: false,
                        })
                    });
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if let (Some(held), Some(point)) = (&mut state.held, cursor.land().position()) {
                    held.now = point.x - bounds.x;
                    held.moved |= (held.now - held.start).abs() >= FAR;
                    if held.moved {
                        shell.capture_event();
                        shell.request_redraw();
                        return;
                    }
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(held) = state.held.take().filter(|held| held.moved) {
                    inner = mouse::Cursor::Unavailable;
                    if let Some((_, gap)) = self.placed(held) {
                        shell.publish(Message::Pane(
                            self.pane,
                            PaneMessage::PlaceColumn {
                                column: held.column,
                                after: gap.checked_sub(1).map(|before| self.slots[before].column),
                            },
                        ));
                    }
                    shell.request_redraw();
                }
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(Named::Escape),
                ..
            }) if state.held.is_some_and(|held| held.moved) => {
                state.held = None;
                shell.publish(Message::ListClosed);
                shell.capture_event();
                shell.request_redraw();
                return;
            }
            Event::Mouse(mouse::Event::CursorLeft) if state.held.take().is_some() => {
                shell.request_redraw();
            }
            _ => {}
        }
        self.cells.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            inner,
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
        let held = tree.state.downcast_ref::<State>().held;
        if held.is_some_and(|held| held.moved) {
            return mouse::Interaction::Grabbing;
        }
        self.cells.as_widget().mouse_interaction(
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
        self.cells.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let held = tree.state.downcast_ref::<State>().held;
        let Some(held) = held.filter(|held| held.moved) else {
            return;
        };
        let Some(from) = self.position(held.column) else {
            return;
        };
        let bounds = layout.bounds();
        let edges = edges(&self.slots);
        let look = self.style;
        let width = self.slots[from].width;
        let shift = (edges[from] + held.now - held.start)
            .min(bounds.width - width)
            .max(0.0);
        let label = Rectangle::new(
            Point::new(bounds.x + shift, bounds.y + 2.0),
            Size::new(width, bounds.height - 4.0),
        );
        renderer.with_layer(bounds, |renderer| {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: label,
                    border: Border {
                        color: look.border,
                        width: 1.0,
                        radius: Radius::from(look.radius),
                    },
                    ..renderer::Quad::default()
                },
                fade(look.raised, 0.9),
            );
            renderer.fill_text(
                text::Text {
                    content: self.titles[from].to_string(),
                    bounds: Size::new((label.width - 2.0 * MARGIN).max(0.0), label.height),
                    size: Pixels(look.size * SMALL),
                    line_height: LineHeight::default(),
                    font: look.font,
                    align_x: Horizontal::Left.into(),
                    align_y: Vertical::Center,
                    shaping: Shaping::default(),
                    wrapping: Wrapping::None,
                },
                Point::new(label.x + MARGIN, label.center_y()),
                look.text,
                label,
            );
            if let Some((_, gap)) = self.placed(held) {
                let x = (edges[gap] - LINE / 2.0).clamp(0.0, (bounds.width - LINE).max(0.0));
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle::new(
                            Point::new((bounds.x + x).round(), bounds.y),
                            Size::new(LINE, bounds.height),
                        ),
                        ..renderer::Quad::default()
                    },
                    look.accent,
                );
            }
        });
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        self.cells.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a> From<Carry<'a>> for Element<'a> {
    fn from(carry: Carry<'a>) -> Self {
        Self::new(carry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots() -> Vec<Slot> {
        [
            (Column::Name, 200.0),
            (Column::Size, 100.0),
            (Column::Modified, 100.0),
        ]
        .into_iter()
        .map(|(column, width)| Slot { column, width })
        .collect()
    }

    #[test]
    fn a_column_goes_to_the_nearest_gap() {
        let slots = slots();
        let places = [50.0, 99.0, 150.0, 249.0, 251.0, 349.0, 351.0, 900.0, -40.0];
        let gaps = |from: usize| -> Vec<Option<usize>> {
            places.iter().map(|x| gap(&slots, from, *x)).collect()
        };
        assert_eq!(
            gaps(0),
            [
                None,
                None,
                None,
                None,
                Some(2),
                Some(2),
                Some(3),
                Some(3),
                None
            ]
        );
        assert_eq!(
            gaps(2),
            [
                Some(0),
                Some(0),
                Some(1),
                Some(1),
                None,
                None,
                None,
                None,
                Some(0)
            ]
        );
    }

    #[test]
    fn the_column_under_the_pointer_is_found() {
        let slots = slots();
        let found: Vec<Option<usize>> = [-1.0, 0.0, 199.0, 200.0, 399.0, 400.0]
            .into_iter()
            .map(|x| under(&slots, x))
            .collect();
        assert_eq!(found, [None, Some(0), Some(0), Some(1), Some(2), None]);
    }
}
