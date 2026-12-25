use crate::app::message::{Message, TabMessage};
use crate::ui::kit::{Element, fade};
use crate::ui::style::Style;
use iced::advanced::layout::{self, Layout};
use iced::advanced::widget::operation::scrollable::{AbsoluteOffset, RelativeOffset};
use iced::advanced::widget::operation::{Operation, Scrollable};
use iced::advanced::widget::{Tree, tree};
use iced::advanced::{Clipboard, Renderer as _, Shell, Widget, mouse, overlay, renderer};
use iced::border::{Border, Radius};
use iced::mouse::Button;
use iced::{Color, Event, Length, Point, Rectangle, Size, Theme, Vector};

pub const GAP: f32 = 4.0;
const DRAG_DISTANCE: f32 = 6.0;
const WHEEL_STEP: f32 = 60.0;

pub struct Strip<'a> {
    style: Style,
    children: Vec<Element<'a>>,
    active: usize,
    over: Option<usize>,
    width: f32,
}

pub fn strip<'a>(
    style: Style,
    tabs: impl IntoIterator<Item = Element<'a>>,
    add: Element<'a>,
    width: f32,
    active: usize,
    over: Option<usize>,
) -> Element<'a> {
    let mut children = vec![add];
    children.extend(tabs);
    iced::Element::new(Strip {
        style,
        children,
        active,
        over,
        width,
    })
}

#[derive(Default)]
struct State {
    offset: f32,
    rest: f32,
    limit: f32,
    shown: Option<(usize, usize, f32)>,
    held: Option<Held>,
    hovered: Option<usize>,
}

struct Held {
    tab: usize,
    start: f32,
    dragged: bool,
}

impl Scrollable for State {
    fn snap_to(&mut self, offset: RelativeOffset<Option<f32>>) {
        if let Some(x) = offset.x {
            self.offset = x.clamp(0.0, 1.0) * self.limit;
        }
    }

    fn scroll_to(&mut self, offset: AbsoluteOffset<Option<f32>>) {
        if let Some(x) = offset.x {
            self.offset = x.clamp(0.0, self.limit);
        }
    }

    fn scroll_by(&mut self, offset: AbsoluteOffset, _bounds: Rectangle, _content: Rectangle) {
        self.offset = (self.offset + offset.x).clamp(0.0, self.limit);
    }
}

impl Strip<'_> {
    fn count(&self) -> usize {
        self.children.len() - 1
    }

    fn window(layout: Layout<'_>) -> Rectangle {
        let bounds = layout.bounds();
        let end = layout
            .children()
            .next()
            .map_or(bounds.x + bounds.width, |add| add.bounds().x);
        Rectangle {
            width: (end - bounds.x).max(0.0),
            ..bounds
        }
    }

    fn tab_at(&self, state: &State, window: Rectangle, x: f32) -> usize {
        let along = (x - window.x + state.offset) / self.width;
        (along.max(0.0) as usize).min(self.count().saturating_sub(1))
    }

    fn inside(&self, state: &State, window: Rectangle, cursor: mouse::Cursor) -> Option<usize> {
        let point = cursor.position_over(window)?;
        Some(self.tab_at(state, window, point.x))
    }
}

fn within(cursor: mouse::Cursor, window: Rectangle) -> mouse::Cursor {
    if cursor.is_over(window) {
        cursor
    } else {
        mouse::Cursor::Unavailable
    }
}

impl Widget<Message, Theme, iced::Renderer> for Strip<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.max();
        let count = self.count();
        let all = layout::Limits::new(Size::ZERO, size);
        let add = self.children[0]
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, &all);
        let room = (size.width - add.size().width).max(0.0);
        let content = self.width * count as f32;
        let window = content.min(room);

        let state = tree.state.downcast_mut::<State>();
        state.limit = (content - window).max(0.0);
        let shown = (self.active, count, window);
        if state.shown != Some(shown) {
            state.shown = Some(shown);
            state.rest = 0.0;
            let left = self.active as f32 * self.width;
            state.offset = state.offset.min(left).max(left + self.width - window);
        }
        state.offset = state.offset.clamp(0.0, state.limit).round();

        let one = layout::Limits::new(Size::ZERO, Size::new(self.width, size.height));
        let tall = add.size().height;
        let mut nodes =
            vec![add.move_to(Point::new(window, (size.height - GAP / 2.0 - tall) / 2.0))];
        for index in 0..count {
            let node = self.children[index + 1].as_widget_mut().layout(
                &mut tree.children[index + 1],
                renderer,
                &one,
            );
            nodes.push(node.move_to(Point::new(index as f32 * self.width - state.offset, 0.0)));
        }
        layout::Node::with_children(size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let window = Self::window(layout);
        let state = tree.state.downcast_mut::<State>();
        let content = Rectangle {
            x: window.x - state.offset,
            width: window.width + state.limit,
            ..window
        };
        let mut parts = self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children());
        if let Some(((add, tree), layout)) = parts.next() {
            operation.traverse(&mut |operation| {
                add.as_widget_mut()
                    .operate(tree, layout, renderer, operation);
            });
        }
        let mut rest: Vec<_> = parts.collect();
        operation.traverse(&mut |operation| {
            operation.scrollable(None, window, content, Vector::ZERO, state);
            operation.traverse(&mut |operation| {
                for ((tab, tree), layout) in &mut rest {
                    tab.as_widget_mut()
                        .operate(tree, *layout, renderer, operation);
                }
            });
        });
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
        let window = Self::window(layout);
        for (index, ((child, tree), layout)) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
            .enumerate()
        {
            let cursor = if index == 0 {
                cursor
            } else {
                within(cursor, window)
            };
            child.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }

        let state = tree.state.downcast_mut::<State>();
        let hovered = self.inside(state, window, cursor);
        if hovered != state.hovered {
            state.hovered = hovered;
            shell.request_redraw();
        }
        let Event::Mouse(event) = event else {
            return;
        };
        if matches!(
            event,
            mouse::Event::ButtonReleased(Button::Left) | mouse::Event::CursorLeft
        ) {
            state.held = None;
            return;
        }
        if shell.is_event_captured() {
            return;
        }
        match event {
            mouse::Event::ButtonPressed(button) => {
                let (Some(tab), Some(point)) = (hovered, cursor.position()) else {
                    return;
                };
                let message = match button {
                    Button::Left => {
                        state.held = Some(Held {
                            tab,
                            start: point.x,
                            dragged: false,
                        });
                        TabMessage::Select(tab)
                    }
                    Button::Middle => TabMessage::Close(tab),
                    Button::Right => TabMessage::Menu(tab, point),
                    _ => return,
                };
                shell.publish(Message::Tab(message));
                shell.capture_event();
            }
            mouse::Event::CursorMoved { .. } => {
                let Some(point) = cursor.land().position() else {
                    return;
                };
                let Some(from) = state.held.as_mut().and_then(|held| {
                    held.dragged |= (point.x - held.start).abs() > DRAG_DISTANCE;
                    held.dragged.then_some(held.tab)
                }) else {
                    return;
                };
                let to = self.tab_at(state, window, point.x);
                if to != from {
                    if let Some(held) = &mut state.held {
                        held.tab = to;
                    }
                    shell.publish(Message::Tab(TabMessage::Move { from, to }));
                }
                shell.capture_event();
            }
            mouse::Event::WheelScrolled { delta } if hovered.is_some() && state.limit > 0.0 => {
                let by = match delta {
                    mouse::ScrollDelta::Lines { x, y } => (x + y) * WHEEL_STEP,
                    mouse::ScrollDelta::Pixels { x, y } => x + y,
                };
                let wanted = (state.offset + state.rest - by).clamp(0.0, state.limit);
                let offset = wanted.round();
                state.rest = wanted - offset;
                if offset != state.offset {
                    state.offset = offset;
                    shell.invalidate_layout();
                    shell.request_redraw();
                }
                shell.capture_event();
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
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        let window = Self::window(layout);
        self.children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .enumerate()
            .map(|(index, ((child, tree), layout))| {
                let cursor = if index == 0 {
                    cursor
                } else {
                    within(cursor, window)
                };
                child
                    .as_widget()
                    .mouse_interaction(tree, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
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
        let state = tree.state.downcast_ref::<State>();
        let window = Self::window(layout);
        let mut parts = self
            .children
            .iter()
            .zip(&tree.children)
            .zip(layout.children());
        if let Some(((add, tree), layout)) = parts.next() {
            add.as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }
        let Some(clip) = window.intersection(viewport) else {
            return;
        };
        let cursor = within(cursor, window);
        renderer.with_layer(clip, |renderer| {
            for (index, ((tab, tree), layout)) in parts.enumerate() {
                let bounds = layout.bounds();
                if bounds.intersection(&clip).is_none() {
                    continue;
                }
                let over = self.over == Some(index);
                let hovered = state.hovered == Some(index) && !cursor.is_levitating();
                let colour = if over {
                    fade(self.style.accent, 0.2)
                } else if index == self.active {
                    self.style.raised
                } else if hovered {
                    self.style.hover
                } else {
                    Color::TRANSPARENT
                };
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x + GAP / 2.0,
                            y: bounds.y + GAP / 2.0,
                            width: bounds.width - GAP,
                            height: bounds.height - GAP * 1.5,
                        },
                        border: Border {
                            color: if over {
                                self.style.accent
                            } else {
                                Color::TRANSPARENT
                            },
                            width: if over { 1.0 } else { 0.0 },
                            radius: Radius::from(self.style.radius),
                        },
                        ..renderer::Quad::default()
                    },
                    colour,
                );
                tab.as_widget()
                    .draw(tree, renderer, theme, style, layout, cursor, &clip);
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
        overlay::from_children(
            &mut self.children,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
