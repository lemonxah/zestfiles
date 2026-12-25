use crate::app::message::Message;
use crate::app::pane::Pane;
use crate::app::{App, ids};
use crate::ui::files::fit::{Fit, shortened};
use crate::ui::kit::{SMALL, panel};
use crate::ui::style::Style;
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{self, LineHeight, Paragraph, Renderer as _, Shaping, Wrapping};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer};
use iced::alignment::{Horizontal, Vertical};
use iced::widget::container;
use iced::{Event, Length, Padding, Pixels, Point, Rectangle, Size, Theme, Vector, window};
use std::time::{Duration, Instant};

pub const DELAY: Duration = Duration::from_millis(500);
const WIDTH: f32 = 480.0;
const GAP: f32 = 4.0;
const MARGIN: f32 = 4.0;
const PADDING: Padding = Padding {
    top: 4.0,
    right: 8.0,
    bottom: 4.0,
    left: 8.0,
};

type Text = <iced::Renderer as text::Renderer>::Paragraph;

pub struct Full<'a> {
    content: Fit<'a>,
    style: Style,
    quiet: bool,
    centred: bool,
}

pub fn full<'a>(app: &App, pane: &Pane, content: Fit<'a>) -> Full<'a> {
    Full {
        content,
        style: app.style,
        quiet: app.drag.is_some()
            || app.menu.is_some()
            || !app.dialogs.is_empty()
            || pane.band.is_some(),
        centred: false,
    }
}

impl Full<'_> {
    pub fn centred(mut self) -> Self {
        self.centred = true;
        self
    }

    fn widget(&self) -> &dyn Widget<Message, Theme, iced::Renderer> {
        &self.content
    }

    fn widget_mut(&mut self) -> &mut dyn Widget<Message, Theme, iced::Renderer> {
        &mut self.content
    }
}

#[derive(Default)]
struct State {
    stage: Stage,
    paragraph: Option<Text>,
}

#[derive(Clone, Debug, Default, PartialEq)]
enum Stage {
    #[default]
    Idle,
    Waiting {
        since: Instant,
        at: Point,
    },
    Open(String),
}

impl Widget<Message, Theme, iced::Renderer> for Full<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree {
            tag: self.widget().tag(),
            state: self.widget().state(),
            children: Vec::new(),
        }]
    }

    fn diff(&self, tree: &mut Tree) {
        if tree.children.len() != 1 {
            tree.children = self.children();
        }
    }

    fn size(&self) -> Size<Length> {
        self.widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let text = shortened(&tree.children[0]);
        let state = &mut tree.state.downcast_mut::<State>().stage;
        let over = layout
            .bounds()
            .intersection(viewport)
            .and_then(|bounds| cursor.position_over(bounds))
            .filter(|_| !self.quiet);
        let next = match (&*state, text, over) {
            (_, None, _) | (_, _, None) => Stage::Idle,
            (Stage::Open(shown), Some(text), _) if shown != text => Stage::Idle,
            (current, Some(text), Some(at)) => match event {
                Event::Mouse(mouse::Event::CursorMoved { .. }) => match current {
                    Stage::Open(_) => return,
                    Stage::Waiting { at: before, .. } if *before == at => return,
                    _ => Stage::Waiting {
                        since: Instant::now(),
                        at,
                    },
                },
                Event::Window(window::Event::RedrawRequested(now)) => match current {
                    Stage::Waiting { since, .. } if *now >= *since + DELAY => {
                        Stage::Open(text.to_string())
                    }
                    Stage::Waiting { since, .. } => {
                        shell.request_redraw_at(*since + DELAY);
                        return;
                    }
                    _ => return,
                },
                Event::Mouse(_) | Event::Keyboard(iced::keyboard::Event::KeyPressed { .. }) => {
                    Stage::Idle
                }
                _ => return,
            },
        };
        if *state == next {
            return;
        }
        if let Stage::Waiting { since, .. } = &next {
            shell.request_redraw_at(*since + DELAY);
        }
        if matches!(*state, Stage::Open(_)) || matches!(next, Stage::Open(_)) {
            shell.invalidate_layout();
            shell.request_redraw();
        }
        *state = next;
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
        self.widget().draw(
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
        _renderer: &iced::Renderer,
        _viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, iced::Renderer>> {
        let state = tree.state.downcast_mut::<State>();
        let Stage::Open(shown) = &state.stage else {
            return None;
        };
        if self.quiet {
            return None;
        }
        Some(overlay::Element::new(Box::new(Note {
            text: shown,
            paragraph: &mut state.paragraph,
            style: self.style,
            target: layout.bounds() + translation,
            centred: self.centred,
        })))
    }
}

impl<'a> From<Full<'a>> for crate::ui::kit::Element<'a> {
    fn from(full: Full<'a>) -> Self {
        Self::new(full)
    }
}

struct Note<'a> {
    text: &'a str,
    paragraph: &'a mut Option<Text>,
    style: Style,
    target: Rectangle,
    centred: bool,
}

impl Note<'_> {
    fn lay_out(&self, room: f32) -> Text {
        Text::with_text(text::Text {
            content: self.text,
            bounds: Size::new(room, f32::INFINITY),
            size: Pixels(self.style.size * SMALL),
            line_height: LineHeight::default(),
            font: self.style.font,
            align_x: Horizontal::Left.into(),
            align_y: Vertical::Top,
            shaping: Shaping::default(),
            wrapping: Wrapping::WordOrGlyph,
        })
    }
}

fn place(target: Rectangle, centred: bool, size: Size, window: Size) -> Point {
    let x = if centred {
        target.center_x() - size.width / 2.0
    } else {
        target.x - PADDING.left
    };
    let below = target.y + target.height + GAP;
    let y = if below + size.height > window.height - MARGIN {
        target.y - GAP - size.height
    } else {
        below
    };
    Point::new(
        x.min(window.width - size.width - MARGIN).max(MARGIN),
        y.max(0.0),
    )
}

impl overlay::Overlay<Message, Theme, iced::Renderer> for Note<'_> {
    fn layout(&mut self, _renderer: &iced::Renderer, bounds: Size) -> layout::Node {
        let room = WIDTH.min(bounds.width - 2.0 * MARGIN) - PADDING.x();
        let paragraph = self.lay_out(room.max(1.0));
        let size = paragraph.min_bounds();
        *self.paragraph = Some(paragraph);
        let size = Size::new(size.width.ceil() + PADDING.x(), size.height + PADDING.y());
        layout::Node::new(size).move_to(place(self.target, self.centred, size, bounds))
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        _renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        operation.text(Some(&ids::full_name()), layout.bounds(), self.text);
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
    ) {
        let bounds = layout.bounds();
        container::draw_background(renderer, &panel(self.style), bounds);
        if let Some(paragraph) = &self.paragraph {
            renderer.fill_paragraph(
                paragraph,
                bounds.position() + Vector::new(PADDING.left, PADDING.top),
                self.style.text,
                bounds,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_note_stays_inside_the_window_and_off_the_name() {
        let window = Size::new(420.0, 300.0);
        let note = Size::new(160.0, 40.0);
        for centred in [true, false] {
            for x in 0..=38 {
                for y in 0..=28 {
                    let name = Rectangle::new(
                        Point::new(x as f32 * 10.0, y as f32 * 10.0),
                        Size::new(80.0, 18.0),
                    );
                    let at = Rectangle::new(place(name, centred, note, window), note);
                    assert!(at.is_within(&Rectangle::with_size(window)), "{at:?}");
                    assert!(at.intersection(&name).is_none(), "{at:?} covers {name:?}");
                }
            }
        }
    }
}
