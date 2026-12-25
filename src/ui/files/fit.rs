use crate::ui::style::Style;
use iced::advanced::layout::{self, Layout};
use iced::advanced::text::{self, LineHeight, Paragraph, Shaping, Wrapping};
use iced::advanced::widget::text::{Style as Appearance, draw};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Widget, mouse, renderer};
use iced::alignment::{Horizontal, Vertical};
use iced::{Color, Element, Font, Length, Pixels, Point, Rectangle, Size};
use std::borrow::Cow;

const ELLIPSIS: char = '…';
const JOINER: char = '\u{200d}';
const BREAK: char = '\u{200b}';
const TOLERANCE: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    Start,
    Middle,
    End,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    room: f32,
    size: f32,
    font: Font,
    lines: usize,
    cut: Cut,
    align: Horizontal,
}

pub struct Fit<'a> {
    text: Cow<'a, str>,
    size: f32,
    font: Font,
    colour: Color,
    lines: usize,
    cut: Cut,
    align: Horizontal,
    width: Length,
}

pub fn fit<'a>(style: Style, text: impl Into<Cow<'a, str>>) -> Fit<'a> {
    Fit {
        text: text.into(),
        size: style.size,
        font: style.font,
        colour: style.text,
        lines: 1,
        cut: Cut::End,
        align: Horizontal::Left,
        width: Length::Shrink,
    }
}

impl Fit<'_> {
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

    pub fn lines(mut self, lines: usize) -> Self {
        self.lines = lines;
        self
    }

    pub fn cut(mut self, cut: Cut) -> Self {
        self.cut = cut;
        self
    }

    pub fn align(mut self, align: Horizontal) -> Self {
        self.align = align;
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }
}

struct State<P> {
    paragraph: P,
    source: String,
    shown: String,
    shape: Option<Shape>,
}

impl<P: Default> Default for State<P> {
    fn default() -> Self {
        Self {
            paragraph: P::default(),
            source: String::new(),
            shown: String::new(),
            shape: None,
        }
    }
}

fn joins(letter: char) -> bool {
    matches!(
        letter,
        '\u{300}'..='\u{36f}'
            | '\u{483}'..='\u{489}'
            | '\u{591}'..='\u{5bd}'
            | '\u{610}'..='\u{61a}'
            | '\u{64b}'..='\u{65f}'
            | '\u{93a}'..='\u{94f}'
            | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}'
            | '\u{20d0}'..='\u{20ff}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{fe20}'..='\u{fe2f}'
            | '\u{1f3fb}'..='\u{1f3ff}'
            | '\u{e0020}'..='\u{e007f}'
            | JOINER
    )
}

fn cuts(text: &str) -> Vec<usize> {
    let mut found = Vec::with_capacity(text.len() + 1);
    let mut before = None;
    for (at, letter) in text.char_indices() {
        if !joins(letter) && before != Some(JOINER) {
            found.push(at);
        }
        before = Some(letter);
    }
    found.push(text.len());
    found
}

fn ending(text: &str, cuts: &[usize], roughly: usize) -> usize {
    let count = cuts.len() - 1;
    let after = |at: usize| cuts.len() - 1 - cuts.partition_point(|cut| *cut < at);
    let kept = match text.rfind('.') {
        Some(dot) if dot > 0 && after(dot) <= 8 => {
            let extension = after(dot);
            (extension + 3).min((roughly / 2).max(extension))
        }
        _ => 5.min(roughly / 2),
    };
    kept.min(count / 2)
}

fn layout_text<P: Paragraph<Font = Font>>(text: &str, shape: Shape) -> P {
    P::with_text(text::Text {
        content: text,
        bounds: Size::new(shape.room, f32::INFINITY),
        size: Pixels(shape.size),
        line_height: LineHeight::default(),
        font: shape.font,
        align_x: shape.align.into(),
        align_y: Vertical::Top,
        shaping: Shaping::default(),
        wrapping: if shape.lines > 1 {
            Wrapping::WordOrGlyph
        } else {
            Wrapping::None
        },
    })
}

fn line_height(size: f32) -> f32 {
    LineHeight::default().to_absolute(Pixels(size)).0
}

fn fits<P: Paragraph>(paragraph: &P, shape: Shape) -> bool {
    paragraph.min_width() <= shape.room + TOLERANCE
        && paragraph.min_height() <= line_height(shape.size) * shape.lines as f32 + TOLERANCE
}

fn breakable(text: &str) -> String {
    let mut parts = String::with_capacity(text.len() + 16);
    for (at, letter) in text.char_indices() {
        if letter == '.' && at > 0 {
            parts.push(BREAK);
        }
        parts.push(letter);
        if letter == '_' {
            parts.push(BREAK);
        }
    }
    parts
}

fn shorten<P: Paragraph<Font = Font>>(text: &str, shape: Shape) -> (String, P) {
    let whole: P = layout_text(text, shape);
    let line = line_height(shape.size);
    if whole.min_height() <= line + TOLERANCE && fits(&whole, shape) {
        return (text.to_string(), whole);
    }
    if shape.lines == 1 {
        return shorten_line(text, whole.min_width(), shape);
    }
    let text = breakable(text);
    let whole: P = layout_text(&text, shape);
    if fits(&whole, shape) {
        return (text.replace(BREAK, ""), whole);
    }
    let last = line * (shape.lines as f32 - 1.5);
    let end = [0.0, shape.room * 2.0]
        .into_iter()
        .filter_map(|x| whole.hit_test(Point::new(x, last)))
        .map(text::Hit::cursor)
        .max()
        .filter(|end| text.is_char_boundary(*end))
        .unwrap_or(0);
    let (above, below) = text.split_at(end);
    let below = below.replace(BREAK, "");
    let single = Shape {
        lines: 1,
        room: shape.room - 1.0,
        ..shape
    };
    let spaced = below.starts_with(char::is_whitespace);
    let below = below.trim_start();
    let width = layout_text::<P>(below, single).min_width();
    let (below, _) = shorten_line::<P>(below, width, single);
    let paragraph = layout_text(&format!("{}\n{below}", above.trim_end()), shape);
    let above = above.replace(BREAK, "");
    let gap = if spaced && !above.ends_with(char::is_whitespace) {
        " "
    } else {
        ""
    };
    let shown = format!("{above}{gap}{below}");
    (shown, paragraph)
}

fn shorten_line<P: Paragraph<Font = Font>>(text: &str, width: f32, shape: Shape) -> (String, P) {
    let cuts = cuts(text);
    let count = cuts.len() - 1;
    let used = (width / shape.room.max(1.0)).max(1.0);
    let roughly = (count as f32 / used) as usize;
    let ways: &[Cut] = match shape.cut {
        Cut::Middle => &[Cut::Middle, Cut::End],
        Cut::Start => &[Cut::Start],
        Cut::End => &[Cut::End],
    };
    for way in ways {
        let tail = match way {
            Cut::Middle => ending(text, &cuts, roughly),
            _ => 0,
        };
        let make = |kept: usize| match way {
            Cut::Start => format!("{ELLIPSIS}{}", text[cuts[count - kept]..].trim_start()),
            _ => format!(
                "{}{ELLIPSIS}{}",
                text[..cuts[kept]].trim_end(),
                text[cuts[count - tail]..].trim_start()
            ),
        };
        if let Some(found) = search(count - tail, roughly.saturating_sub(tail + 1), |kept| {
            let text = make(kept);
            let paragraph: P = layout_text(&text, shape);
            fits(&paragraph, shape).then_some((text, paragraph))
        }) {
            return found;
        }
    }
    let least = ELLIPSIS.to_string();
    let paragraph = layout_text(&least, shape);
    (least, paragraph)
}

fn search<T>(count: usize, guess: usize, make: impl Fn(usize) -> Option<T>) -> Option<T> {
    let (mut fitting, mut failing) = (0, count);
    let mut best = None;
    let mut step = 1;
    let mut probe = guess;
    while failing - fitting > 1 {
        probe = probe.clamp(fitting + 1, failing - 1);
        match make(probe) {
            Some(found) => {
                best = Some(found);
                fitting = probe;
                probe += step;
            }
            None => {
                failing = probe;
                probe = probe.saturating_sub(step);
            }
        }
        step *= 2;
        if step > 8 {
            probe = fitting.midpoint(failing);
        }
    }
    best
}

pub fn shortened(tree: &Tree) -> Option<&str> {
    type Shown = State<<iced::Renderer as text::Renderer>::Paragraph>;
    if tree.tag != tree::Tag::of::<Shown>() {
        return None;
    }
    let state = tree.state.downcast_ref::<Shown>();
    (state.shown != state.source && state.shape.is_some()).then_some(state.source.as_str())
}

impl<Message, Theme, Renderer> Widget<Message, Theme, Renderer> for Fit<'_>
where
    Renderer: text::Renderer<Font = Font>,
    Renderer::Paragraph: 'static,
{
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State<Renderer::Paragraph>>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::<Renderer::Paragraph>::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, Length::Shrink)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        _renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State<Renderer::Paragraph>>();
        let limits = limits.width(self.width).height(Length::Shrink);
        let shape = Shape {
            room: limits.max().width,
            size: self.size,
            font: self.font,
            lines: self.lines,
            cut: self.cut,
            align: self.align,
        };
        if state.shape != Some(shape) || state.source != self.text {
            (state.shown, state.paragraph) = shorten(&self.text, shape);
            state.source.clear();
            state.source.push_str(&self.text);
            state.shape = Some(shape);
        }
        layout::Node::new(limits.resolve(self.width, Length::Shrink, state.paragraph.min_bounds()))
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_ref::<State<Renderer::Paragraph>>();
        let bounds = layout.bounds();
        let taken = state.paragraph.min_bounds();
        let spare = bounds.width - taken.width;
        let left = match self.align {
            Horizontal::Left => 0.0,
            Horizontal::Center => spare / 2.0,
            Horizontal::Right => spare,
        };
        operation.text(
            None,
            Rectangle::new(
                Point::new(bounds.x + left, bounds.y),
                Size::new(taken.width, bounds.height),
            ),
            &state.shown,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<State<Renderer::Paragraph>>();
        draw(
            renderer,
            style,
            layout.bounds(),
            &state.paragraph,
            Appearance {
                color: Some(self.colour),
            },
            viewport,
        );
    }
}

impl<'a, Message, Theme, Renderer> From<Fit<'a>> for Element<'a, Message, Theme, Renderer>
where
    Message: 'a,
    Theme: 'a,
    Renderer: text::Renderer<Font = Font> + 'a,
    Renderer::Paragraph: 'static,
{
    fn from(fit: Fit<'a>) -> Self {
        Self::new(fit)
    }
}
