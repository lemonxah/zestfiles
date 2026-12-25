use crate::ui::style::Style;
use iced::advanced::text::{
    Alignment, LineHeight, Paragraph, Renderer, Shaping, Text, Wrapping, paragraph,
};
use iced::alignment::Vertical;
use iced::{Font, Pixels, Point, Size};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

const KNOWN_LIMIT: usize = 2000;
const MARK: &str = "…";

type Shape = paragraph::Plain<<iced::Renderer as Renderer>::Paragraph>;

#[derive(PartialEq, Eq, Hash)]
struct Key {
    text: String,
    font: Font,
    size: u32,
    limit: u32,
}

thread_local! {
    static KNOWN: RefCell<HashMap<Key, (String, f32)>> = RefCell::default();
}

pub fn single_line(text: &str) -> Cow<'_, str> {
    if text.contains(char::is_control) {
        Cow::Owned(text.replace(char::is_control, " "))
    } else {
        Cow::Borrowed(text)
    }
}

pub fn line_height(style: Style) -> f32 {
    (style.size * 1.3).ceil()
}

pub fn width(style: Style, text: &str) -> f32 {
    shorten(style, text, f32::INFINITY).1
}

pub fn shorten(style: Style, text: &str, limit: f32) -> (String, f32) {
    let key = Key {
        text: text.to_owned(),
        font: style.font,
        size: style.size.to_bits(),
        limit: limit.to_bits(),
    };
    KNOWN.with_borrow_mut(|known| {
        if let Some(found) = known.get(&key) {
            return found.clone();
        }
        if known.len() >= KNOWN_LIMIT {
            known.clear();
        }
        let found = measure(style, &single_line(text), limit);
        known.insert(key, found.clone());
        found
    })
}

fn shape(style: Style, text: &str) -> Shape {
    Shape::new(Text {
        content: text.to_owned(),
        bounds: Size::INFINITE,
        size: Pixels(style.size),
        line_height: LineHeight::default(),
        font: style.font,
        align_x: Alignment::Default,
        align_y: Vertical::Top,
        shaping: Shaping::default(),
        wrapping: Wrapping::None,
    })
}

fn measure(style: Style, text: &str, limit: f32) -> (String, f32) {
    let whole = shape(style, text);
    let full = whole.min_width().ceil();
    if full <= limit {
        return (text.to_owned(), full);
    }
    let room = limit - shape(style, MARK).min_width();
    let cut = whole
        .raw()
        .hit_test(Point::new(room.max(0.0), style.size * 0.65))
        .map_or(0, |hit| hit.cursor());
    let mut kept = text.get(..cut).unwrap_or_default().trim_end().to_owned();
    loop {
        let short = format!("{kept}{MARK}");
        let width = shape(style, &short).min_width().ceil();
        if width <= limit || kept.is_empty() {
            return (short, width);
        }
        kept.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zestfiles_core::config::Config;
    use zestfiles_core::theme::Theme;

    fn style() -> Style {
        Style::new(&Theme::dark(), &Config::default())
    }

    #[test]
    fn text_with_room_stays_whole() {
        assert_eq!(shorten(style(), "Documents", 500.0).0, "Documents");
        assert!(width(style(), "Documents") > width(style(), "Doc"));
    }

    #[test]
    fn long_text_ends_with_a_mark_and_fits() {
        for text in [
            "a rather long name of a folder",
            "ééééééééééééééé",
            "🦀🦀🦀🦀🦀🦀🦀🦀🦀",
        ] {
            let (short, width) = shorten(style(), text, 60.0);
            assert!(short.ends_with(MARK), "{short}");
            assert!(short.chars().count() > 1, "{short}");
            assert!(width <= 60.0, "{short} is {width} wide");
        }
    }

    #[test]
    fn hardly_any_room_leaves_only_the_mark() {
        assert_eq!(shorten(style(), "Documents", 2.0).0, MARK);
    }

    #[test]
    fn line_breaks_do_not_make_more_lines() {
        assert_eq!(
            shorten(style(), "one\ntwo\tthree", 500.0).0,
            "one two three"
        );
    }
}
