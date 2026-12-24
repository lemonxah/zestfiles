use crate::ui::style::Style;
use iced::advanced::text::{Alignment, LineHeight, Paragraph, Shaping, Text, Wrapping};
use iced::{Font, Pixels, Size, alignment};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

type Known = HashMap<(String, Font, u32), f32>;

const KEPT: usize = 4096;

static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);

fn shape(content: &str, font: Font, size: f32) -> f32 {
    <<iced::Renderer as iced::advanced::text::Renderer>::Paragraph>::with_text(Text {
        content,
        bounds: Size::INFINITE,
        size: Pixels(size),
        line_height: LineHeight::default(),
        font,
        align_x: Alignment::Default,
        align_y: alignment::Vertical::Top,
        shaping: Shaping::default(),
        wrapping: Wrapping::None,
    })
    .min_width()
}

pub fn width(style: Style, content: &str, size: f32) -> f32 {
    let key = (content.to_owned(), style.font, size.to_bits());
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(width) = known.get(&key) {
        return *width;
    }
    if known.len() >= KEPT {
        known.clear();
    }
    let width = shape(content, style.font, size);
    known.insert(key, width);
    width
}

pub fn shorten(style: Style, content: &str, size: f32, room: f32) -> String {
    if width(style, content, size) <= room {
        return content.to_owned();
    }
    let letters: Vec<char> = content.chars().take(2000).collect();
    let cut = |keep: usize| -> String {
        let front = keep.div_ceil(2);
        let back = keep - front;
        letters[..front]
            .iter()
            .chain(std::iter::once(&'…'))
            .chain(&letters[letters.len() - back..])
            .collect()
    };
    let (mut low, mut high) = (0, letters.len().saturating_sub(1));
    while low < high {
        let middle = (low + high).div_ceil(2);
        if shape(&cut(middle), style.font, size) <= room {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    cut(low)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zestfiles_core::config::Config;
    use zestfiles_core::theme::Theme;

    fn style() -> Style {
        Style::new(&Theme::default(), &Config::default())
    }

    #[test]
    fn longer_text_is_wider_and_size_counts() {
        let style = style();
        assert!(width(style, "wide text", 14.0) > width(style, "text", 14.0));
        assert!(width(style, "text", 20.0) > width(style, "text", 14.0));
        assert_eq!(width(style, "", 14.0), 0.0);
    }

    #[test]
    fn text_is_cut_in_the_middle_to_fit() {
        let style = style();
        let long = "a very long name of an archive.tar.gz";
        let room = width(style, long, 14.0) / 2.0;
        let short = shorten(style, long, 14.0, room);
        assert!(short.contains('…'), "{short}");
        assert!(short.starts_with('a') && short.ends_with("gz"), "{short}");
        assert!(width(style, &short, 14.0) <= room);
        assert_eq!(shorten(style, "short", 14.0, 400.0), "short");
        assert_eq!(shorten(style, long, 14.0, 0.0), "…");
    }
}
