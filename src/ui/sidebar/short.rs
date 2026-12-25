use crate::app::message::Message;
use crate::ui::kit::Element;
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::paragraph::Plain;
use iced::advanced::text::{self, Paragraph as _, Renderer as _};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Widget, mouse, renderer};
use iced::{Color, Font, Length, Pixels, Rectangle, Size, Theme, alignment};

type Paragraph = <iced::Renderer as text::Renderer>::Paragraph;

const LONGEST: usize = 400;

struct Short {
    content: String,
    size: f32,
    font: Font,
    colour: Option<Color>,
}

#[derive(Default)]
struct State {
    shown: Plain<Paragraph>,
    source: String,
    width: f32,
}

pub fn short<'a>(content: &str, size: f32, font: Font, colour: Option<Color>) -> Element<'a> {
    iced::Element::new(Short {
        content: content
            .chars()
            .take(LONGEST)
            .map(|letter| if letter.is_control() { ' ' } else { letter })
            .collect(),
        size,
        font,
        colour,
    })
}

impl Short {
    fn text<'a>(&self, content: &'a str) -> text::Text<&'a str, Font> {
        text::Text {
            content,
            bounds: Size::INFINITE,
            size: Pixels(self.size),
            line_height: text::LineHeight::default(),
            font: self.font,
            align_x: text::Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: text::Shaping::default(),
            wrapping: text::Wrapping::None,
        }
    }

    fn fit(&self, width: f32) -> String {
        let fits = |text: &str| Paragraph::with_text(self.text(text)).min_width() <= width;
        if fits(&self.content) {
            return self.content.clone();
        }
        let ends: Vec<usize> = self.content.char_indices().map(|(at, _)| at).collect();
        let cut = |count: usize| format!("{}…", self.content[..ends[count]].trim_end());
        let (mut low, mut high) = (0, ends.len());
        while low + 1 < high {
            let middle = usize::midpoint(low, high);
            if fits(&cut(middle)) {
                low = middle;
            } else {
                high = middle;
            }
        }
        cut(low)
    }
}

impl Widget<Message, Theme, iced::Renderer> for Short {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        let width = limits.max().width;
        let known = state.source == self.content
            && state.width == width
            && state.shown.raw().size() == Pixels(self.size)
            && state.shown.raw().font() == self.font;
        if !known {
            let shown = self.fit(width);
            state.shown = Plain::new(self.text(&shown).with_content(shown.clone()));
            state.source.clone_from(&self.content);
            state.width = width;
        }
        let height = f32::from(text::LineHeight::default().to_absolute(Pixels(self.size)));
        layout::Node::new(limits.resolve(
            Length::Fill,
            Length::Shrink,
            Size::new(state.shown.min_width(), height),
        ))
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_ref::<State>();
        let bounds = Rectangle {
            width: state.shown.min_width(),
            ..layout.bounds()
        };
        operation.text(None, bounds, state.shown.content());
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &Theme,
        defaults: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State>();
        renderer.fill_paragraph(
            state.shown.raw(),
            layout.position(),
            self.colour.unwrap_or(defaults.text_color),
            *viewport,
        );
    }
}
