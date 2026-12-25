use crate::app::bookmarks::Place;
use crate::app::message::{Message, SidebarMessage};
use crate::ui::kit::{Element, fade};
use crate::ui::style::Style;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::Renderer as _;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::border::Radius;
use iced::keyboard::{self, key::Named};
use iced::mouse::Button;
use iced::{Background, Border, Event, Length, Point, Rectangle, Size, Theme, Vector, window};

const STEADY: f32 = 6.0;
const LINE: f32 = 2.0;
const OUTSIDE: f32 = 12.0;

pub struct Sort<'a> {
    rows: Element<'a>,
    uris: Vec<String>,
    gap: Option<usize>,
    style: Style,
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Grip {
    #[default]
    Free,
    Held {
        uri: String,
        start: Point,
    },
    Moved {
        uri: String,
        gap: Option<usize>,
    },
    Dropped,
}

pub fn sort<'a>(
    style: Style,
    rows: impl Into<Element<'a>>,
    uris: Vec<String>,
    gap: Option<usize>,
) -> Element<'a> {
    iced::Element::new(Sort {
        rows: rows.into(),
        uris,
        gap,
        style,
    })
}

fn gap_at(layout: Layout<'_>, point: Point) -> Option<usize> {
    let bounds = layout.bounds().expand(OUTSIDE);
    bounds.contains(point).then(|| {
        layout
            .children()
            .filter(|row| row.bounds().center_y() < point.y)
            .count()
    })
}

impl Sort<'_> {
    fn is_moving(&self, grip: &Grip, gap: usize) -> bool {
        let Grip::Moved { uri, .. } = grip else {
            return true;
        };
        let from = self.uris.iter().position(|known| known == uri);
        from.is_some_and(|from| gap != from && gap != from + 1)
    }

    fn handle(
        &self,
        grip: &mut Grip,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        shell: &mut Shell<'_, Message>,
    ) {
        let next = match (&*grip, event) {
            (Grip::Free | Grip::Held { .. }, Event::Mouse(mouse::Event::ButtonPressed(button))) => {
                let held = cursor.position().filter(|_| *button == Button::Left);
                let row = held.and_then(|start| {
                    let mut rows = layout.children();
                    let index = rows.position(|row| row.bounds().contains(start))?;
                    Some((self.uris.get(index)?.clone(), start))
                });
                row.map_or(Grip::Free, |(uri, start)| Grip::Held { uri, start })
            }
            (Grip::Held { uri, start }, Event::Mouse(mouse::Event::CursorMoved { .. })) => {
                match cursor.position() {
                    Some(point) if point.distance(*start) > STEADY => Grip::Moved {
                        uri: uri.clone(),
                        gap: gap_at(layout, point),
                    },
                    _ => return,
                }
            }
            (Grip::Moved { uri, .. }, Event::Mouse(mouse::Event::CursorMoved { .. })) => {
                Grip::Moved {
                    uri: uri.clone(),
                    gap: cursor.position().and_then(|point| gap_at(layout, point)),
                }
            }
            (
                Grip::Moved { uri, gap },
                Event::Mouse(mouse::Event::ButtonReleased(Button::Left)),
            ) => {
                if let Some(gap) = gap.filter(|gap| self.is_moving(grip, *gap)) {
                    let place = Place {
                        before: self.uris.get(gap).cloned(),
                    };
                    let message = SidebarMessage::PlaceBookmark(uri.clone(), place);
                    shell.publish(Message::Sidebar(message));
                }
                Grip::Free
            }
            (
                _,
                Event::Mouse(mouse::Event::ButtonReleased(Button::Left) | mouse::Event::CursorLeft),
            ) => Grip::Free,
            (
                Grip::Moved { .. },
                Event::Keyboard(keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(Named::Escape),
                    ..
                }),
            ) => {
                shell.publish(Message::ListClosed);
                shell.capture_event();
                Grip::Dropped
            }
            (Grip::Moved { .. }, Event::Mouse(mouse::Event::ButtonPressed(_))) => {
                shell.capture_event();
                Grip::Dropped
            }
            (Grip::Moved { .. }, Event::Window(window::Event::Unfocused)) => Grip::Dropped,
            _ => return,
        };
        if *grip != next {
            *grip = next;
            shell.request_redraw();
        }
    }
}

impl Widget<Message, Theme, iced::Renderer> for Sort<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Grip>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Grip::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.rows)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.rows));
    }

    fn size(&self) -> Size<Length> {
        self.rows.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let rows = self.rows.as_widget_mut();
        rows.layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let rows = self.rows.as_widget_mut();
        rows.operate(&mut tree.children[0], layout, renderer, operation);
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
        let grip = tree.state.downcast_mut::<Grip>();
        let before = matches!(grip, Grip::Moved { .. } | Grip::Dropped);
        self.handle(grip, event, layout, cursor, shell);
        let after = matches!(grip, Grip::Moved { .. } | Grip::Dropped);
        let cursor = if before || after {
            mouse::Cursor::Unavailable
        } else {
            cursor
        };
        self.rows.as_widget_mut().update(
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
        if matches!(tree.state.downcast_ref::<Grip>(), Grip::Moved { .. }) {
            return mouse::Interaction::Grabbing;
        }
        let rows = self.rows.as_widget();
        rows.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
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
        self.rows.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let grip = tree.state.downcast_ref::<Grip>();
        let (moved, gap) = match grip {
            Grip::Moved { uri, gap } => (Some(uri), gap.filter(|gap| self.is_moving(grip, *gap))),
            _ => (None, self.gap),
        };
        let rows: Vec<Rectangle> = layout.children().map(|row| row.bounds()).collect();
        let Some(clip) = layout.bounds().expand(LINE).intersection(viewport) else {
            return;
        };
        let quad = |bounds, radius: f32| renderer::Quad {
            bounds,
            border: Border {
                radius: Radius::from(radius),
                ..Border::default()
            },
            ..renderer::Quad::default()
        };
        let from = moved.and_then(|uri| self.uris.iter().position(|known| known == uri));
        let source = from.and_then(|from| rows.get(from)).copied();
        let line = gap.and_then(|gap| {
            let y = match gap.checked_sub(1) {
                Some(above) => rows.get(above).map(|row| row.y + row.height),
                None => rows.first().map(|row| row.y),
            }?;
            let bounds = layout.bounds();
            Some(Rectangle {
                y: y - LINE / 2.0,
                height: LINE,
                ..bounds
            })
        });
        if source.is_none() && line.is_none() {
            return;
        }
        let colours = self.style;
        renderer.with_layer(clip, |renderer| {
            if let Some(source) = source {
                let veil = Background::Color(fade(colours.sidebar, 0.6));
                renderer.fill_quad(quad(source, colours.radius), veil);
            }
            if let Some(line) = line {
                renderer.fill_quad(quad(line, LINE / 2.0), Background::Color(colours.accent));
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
        self.rows.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
