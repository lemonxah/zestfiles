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
}
