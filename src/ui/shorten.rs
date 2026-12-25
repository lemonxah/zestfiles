use crate::app::message::Message;
use crate::ui::kit::Element;
use crate::ui::style::Style;
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{Alignment, LineHeight, Paragraph, Shaping, Text, Wrapping, paragraph};
use iced::advanced::widget::{Operation, Tree, Widget, text, tree};
use iced::advanced::{mouse, renderer};
use iced::{Color, Font, Length, Pixels, Rectangle, Size, alignment};
use std::borrow::Cow;

type Plain = paragraph::Plain<<iced::Renderer as iced::advanced::text::Renderer>::Paragraph>;

const LONGEST: usize = 2000;
const SENTENCE: usize = 200;

pub struct Shorten<'a> {
    text: Cow<'a, str>,
    tail: Cow<'a, str>,
    middle: bool,
    lines: usize,
    size: f32,
    font: Font,
    colour: Color,
    width: Length,
}

pub fn line<'a>(style: Style, content: impl Into<Cow<'a, str>>) -> Shorten<'a> {
    Shorten {
        text: tidy(content.into()),
        tail: Cow::Borrowed(""),
        middle: false,
        lines: 1,
        size: style.size,
        font: style.font,
        colour: style.text,
        width: Length::Shrink,
    }
}

pub fn name<'a>(style: Style, content: impl Into<Cow<'a, str>>) -> Shorten<'a> {
    Shorten {
        middle: true,
        ..line(style, content)
    }
}

impl<'a> Shorten<'a> {
    pub fn tail(mut self, tail: impl Into<Cow<'a, str>>) -> Self {
        self.tail = tidy(tail.into());
        self
    }

    pub fn lines(mut self, lines: usize) -> Self {
        self.lines = lines.max(1);
        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn font(mut self, font: Font) -> Self {
        self.font = font;
        self
    }

    pub fn colour(mut self, colour: Color) -> Self {
        self.colour = colour;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    fn shape<'b>(&self, content: &'b str, width: f32) -> Text<&'b str, Font> {
        let single = self.lines == 1;
        Text {
            content,
            bounds: Size::new(if single { f32::INFINITY } else { width }, f32::INFINITY),
            size: Pixels(self.size),
            line_height: LineHeight::default(),
            font: self.font,
            align_x: Alignment::Default,
            align_y: alignment::Vertical::Top,
            shaping: Shaping::default(),
            wrapping: if single {
                Wrapping::None
            } else {
                Wrapping::WordOrGlyph
            },
        }
    }

    fn fits(&self, size: Size, width: f32) -> bool {
        let line = f32::from(LineHeight::default().to_absolute(Pixels(self.size)));
        size.width <= width + 0.5 && size.height <= line * (self.lines as f32 + 0.5)
    }

    fn shorten(&self, width: f32) -> String {
        let letters: Vec<char> = self.text.chars().take(LONGEST).collect();
        let (mut low, mut high) = (0, letters.len());
        while low < high {
            let middle = (low + high).div_ceil(2);
            let content = cut(&letters, middle, self.middle, &self.tail);
            let shaped = <<iced::Renderer as iced::advanced::text::Renderer>::Paragraph>::with_text(
                self.shape(&content, width),
            );
            if self.fits(shaped.min_bounds(), width) {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        cut(&letters, low, self.middle, &self.tail)
    }
}

pub fn is_sentence(content: &str) -> bool {
    content.chars().nth(SENTENCE).is_none()
}

pub fn height(style: Style, content: &str, width: f32) -> f32 {
    let content = tidy(content.into());
    <<iced::Renderer as iced::advanced::text::Renderer>::Paragraph>::with_text(
        line(style, "").lines(2).shape(&content, width),
    )
    .min_height()
}

pub fn tidy(content: Cow<'_, str>) -> Cow<'_, str> {
    if content.contains(char::is_control) {
        Cow::Owned(content.replace(char::is_control, " "))
    } else {
        content
    }
}

fn joins(letter: char) -> bool {
    matches!(
        letter,
        '\u{200d}'
            | '\u{0300}'..='\u{036f}'
            | '\u{20d0}'..='\u{20ff}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{1f3fb}'..='\u{1f3ff}'
    )
}

fn cut(letters: &[char], keep: usize, middle: bool, tail: &str) -> String {
    let after = if middle { keep * 2 / 5 } else { 0 };
    let (first, last) = ends(letters, keep - after, after);
    format!("{}…{}{tail}", first.trim_end(), last.trim_start())
}

pub fn ends(letters: &[char], before: usize, after: usize) -> (String, String) {
    let mut start = before;
    while start > 0 && start < letters.len() && joins(letters[start]) {
        start -= 1;
    }
    let mut end = letters.len() - after;
    while end < letters.len() && joins(letters[end]) {
        end += 1;
    }
    let first: String = letters[..start].iter().collect();
    let last: String = letters[end..].iter().collect();
    (first, last)
}

#[derive(Default)]
struct State {
    full: Plain,
    short: Plain,
    shortened: Option<(String, f32, String)>,
}

impl State {
    fn shown(&self) -> &Plain {
        if self.shortened.is_some() {
            &self.short
        } else {
            &self.full
        }
    }
}

impl Widget<Message, iced::Theme, iced::Renderer> for Shorten<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        layout::sized(limits, self.width, Length::Shrink, |limits| {
            let width = limits.max().width;
            let content = format!("{}{}", self.text, self.tail);
            let changed = state.full.update(self.shape(&content, width));
            if self.fits(state.full.min_bounds(), width) {
                state.shortened = None;
                return state.full.min_bounds();
            }
            let known = state
                .shortened
                .take()
                .filter(|(known, at, _)| !changed && *known == content && *at == width);
            let short = match known {
                Some((_, _, short)) => short,
                None => self.shorten(width),
            };
            state.short.update(self.shape(&short, width));
            state.shortened = Some((content, width, short));
            let size = state.short.min_bounds();
            Size::new(size.width.min(width), size.height)
        })
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        _theme: &iced::Theme,
        defaults: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        text::draw(
            renderer,
            defaults,
            layout.bounds(),
            tree.state.downcast_ref::<State>().shown().raw(),
            text::Style {
                color: Some(self.colour),
            },
            viewport,
        );
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_ref::<State>();
        operation.text(None, layout.bounds(), state.shown().content());
    }
}

impl<'a> From<Shorten<'a>> for Element<'a> {
    fn from(shorten: Shorten<'a>) -> Self {
        Self::new(shorten)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn letters(text: &str) -> Vec<char> {
        text.chars().collect()
    }

    #[test]
    fn names_keep_their_start_and_their_ending() {
        let name = letters("holiday in the mountains.jpeg");
        assert_eq!(cut(&name, 15, true, ""), "holiday i…s.jpeg");
        assert_eq!(cut(&name, 10, false, ", 4 KiB"), "holiday in…, 4 KiB");
        assert_eq!(cut(&name, 0, true, ""), "…");
    }

    #[test]
    fn joined_letters_are_not_torn_apart() {
        let name = letters("ab👍🏽cdefgh");
        assert_eq!(cut(&name, 3, false, ""), "ab…");
        assert_eq!(cut(&letters("abcdefe\u{301}"), 3, true, ""), "ab…");
    }

    #[test]
    fn control_characters_do_not_break_the_line() {
        assert_eq!(tidy("a\nb\tc\u{1b}".into()), "a b c ");
        assert!(matches!(tidy("plain".into()), Cow::Borrowed("plain")));
    }
}
