use crate::app::message::{Generation, Message};
use crate::ui::kit::Element;
use crate::ui::symbols;
use iced::advanced::layout::{self, Layout};
use iced::advanced::svg::Svg;
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Shell, Widget, mouse, overlay, renderer, svg};
use iced::{Color, Event, Length, Radians, Rectangle, Size, Theme, Vector, window};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_millis(400);
const TURN: Duration = Duration::from_millis(1100);

pub struct Watch<'a> {
    pub content: Element<'a>,
    pub known: Rectangle,
    pub placed: Box<dyn Fn(Rectangle) -> Message + 'a>,
    pub waiting: Option<(Generation, Message)>,
}

#[derive(Default)]
struct Wait {
    since: Option<(Generation, Instant)>,
    told: bool,
}

impl Widget<Message, Theme, iced::Renderer> for Watch<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Wait>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Wait::default())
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
        if layout.bounds() != self.known {
            shell.publish((self.placed)(layout.bounds()));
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
        let wait = tree.state.downcast_mut::<Wait>();
        let Some((generation, message)) = &self.waiting else {
            wait.since = None;
            return;
        };
        let Event::Window(window::Event::RedrawRequested(now)) = event else {
            return;
        };
        let since = match wait.since {
            Some((known, since)) if known == *generation => since,
            _ => {
                wait.since = Some((*generation, *now));
                wait.told = false;
                *now
            }
        };
        if wait.told {
            return;
        }
        if now.saturating_duration_since(since) >= PATIENCE {
            wait.told = true;
            shell.publish(message.clone());
        } else {
            shell.request_redraw_at(since + PATIENCE);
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

impl<'a> From<Watch<'a>> for Element<'a> {
    fn from(watch: Watch<'a>) -> Self {
        Self::new(watch)
    }
}

pub struct Spinner {
    pub size: f32,
    pub colour: Color,
}

#[derive(Default)]
struct Turning {
    since: Option<Instant>,
    angle: f32,
}

impl Widget<Message, Theme, iced::Renderer> for Spinner {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<Turning>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(Turning::default())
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
            let turning = tree.state.downcast_mut::<Turning>();
            let since = *turning.since.get_or_insert(*now);
            let turns = now.saturating_duration_since(since).as_secs_f32() / TURN.as_secs_f32();
            turning.angle = turns.fract() * std::f32::consts::TAU;
            shell.request_redraw();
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
        if let Some(handle) = symbols::find("loading") {
            let angle = tree.state.downcast_ref::<Turning>().angle;
            svg::Renderer::draw_svg(
                renderer,
                Svg::new(handle).color(self.colour).rotation(Radians(angle)),
                layout.bounds(),
                *viewport,
            );
        }
    }
}

impl From<Spinner> for Element<'_> {
    fn from(spinner: Spinner) -> Self {
        Self::new(spinner)
    }
}
