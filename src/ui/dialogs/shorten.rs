use crate::app::message::Message;
use crate::ui::kit::Element;
use crate::ui::shorten::ends;
use crate::ui::style::Style;
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{self, Paragraph as _, Renderer as _, paragraph::Plain};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Widget, mouse, renderer};
use iced::{Color, Font, Length, Pixels, Rectangle, Size, alignment};

type Paragraph = <iced::Renderer as text::Renderer>::Paragraph;

pub fn plain(name: &str) -> String {
    name.chars()
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .collect()
}

fn cut(letters: &[char], kept: usize) -> String {
    let tail = kept / 3;
    let (first, last) = ends(letters, kept - tail, tail);
    format!("{first}…{last}")
}

pub fn brief(name: &str, limit: usize) -> String {
    let letters: Vec<char> = plain(name).chars().collect();
    if letters.len() <= limit {
        letters.into_iter().collect()
    } else {
        cut(&letters, limit.saturating_sub(1))
    }
}

struct Shortened {
    content: String,
    size: f32,
    font: Font,
    colour: Color,
    width: Length,
}

#[derive(Default)]
struct State {
    content: String,
    size: f32,
    font: Font,
    available: f32,
    shown: String,
    paragraph: Plain<Paragraph>,
}

fn written(content: &str, size: f32, font: Font) -> text::Text<&str> {
    text::Text {
        content,
        bounds: Size::INFINITE,
        size: Pixels(size),
        line_height: text::LineHeight::default(),
        font,
        align_x: text::Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: text::Shaping::default(),
        wrapping: text::Wrapping::None,
    }
}

fn fit(content: &str, size: f32, font: Font, available: f32) -> String {
    let fits =
        |text: &str| Paragraph::with_text(written(text, size, font)).min_width() <= available + 0.5;
    if fits(content) {
        return content.to_string();
    }
    let letters: Vec<char> = content.chars().collect();
    let (mut low, mut high) = (0, letters.len().saturating_sub(1));
    while low < high {
        let middle = (low + high).div_ceil(2);
        if fits(&cut(&letters, middle)) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    cut(&letters, low)
}

impl<Theme> Widget<Message, Theme, iced::Renderer> for Shortened {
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
        let limits = limits.width(self.width);
        let available = limits.max().width;
        if state.content != self.content
            || state.size != self.size
            || state.font != self.font
            || state.available != available
        {
            state.shown = fit(&self.content, self.size, self.font, available);
            state.content.clone_from(&self.content);
            state.size = self.size;
            state.font = self.font;
            state.available = available;
        }
        let _ = state
            .paragraph
            .update(written(&state.shown, self.size, self.font));
        layout::Node::new(limits.resolve(self.width, Length::Shrink, state.paragraph.min_bounds()))
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_ref::<State>();
        operation.text(None, layout.bounds(), &state.shown);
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
        let state = tree.state.downcast_ref::<State>();
        renderer.fill_paragraph(
            state.paragraph.raw(),
            layout.bounds().position(),
            self.colour,
            *viewport,
        );
    }
}

pub fn shortened<'a>(
    style: Style,
    content: &str,
    size: f32,
    colour: Color,
    width: Length,
) -> Element<'a> {
    iced::Element::new(Shortened {
        content: plain(content),
        size,
        font: style.font,
        colour,
        width,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_names_keep_their_start_and_end() {
        assert_eq!(brief("letter.txt", 20), "letter.txt");
        assert_eq!(brief("a very long letter.txt", 13), "a very l….txt");
        assert_eq!(brief("a\nb\tc", 20), "a b c");
        assert_eq!(brief("ééééé", 3), "éé…");
        assert_eq!(brief("abc", 0), "…");
    }

    #[test]
    fn letters_that_belong_together_are_not_cut_apart() {
        let name = "e\u{301}".repeat(30);
        for limit in 3..40 {
            for text in [
                brief(&name, limit),
                super::super::sheet::shorten(&name, limit),
            ] {
                let (start, end) = text.split_once('…').unwrap();
                assert!(!end.starts_with('\u{301}'), "{limit}: {text:?}");
                assert!(!start.ends_with('e'), "{limit}: {text:?}");
            }
        }
    }

    #[test]
    fn fitted_text_is_never_wider_than_its_place() {
        let name = "Quarterly report with a very long name 2026.pdf";
        let width =
            |text: &str| Paragraph::with_text(written(text, 14.0, Font::DEFAULT)).min_width();
        assert_eq!(fit(name, 14.0, Font::DEFAULT, 5000.0), name);
        for available in [60.0, 120.0, 200.0] {
            let shown = fit(name, 14.0, Font::DEFAULT, available);
            assert!(shown.contains('…'), "{shown}");
            assert!(width(&shown) <= available + 0.5, "{shown}");
            assert!(shown.starts_with('Q'), "{shown}");
        }
        assert!(
            fit(name, 14.0, Font::DEFAULT, 200.0).len()
                > fit(name, 14.0, Font::DEFAULT, 100.0).len()
        );
    }
}
