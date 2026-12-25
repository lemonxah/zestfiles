use crate::ui::weight;
use iced::{Color, Font};
use zestfiles_core::config::Config;
use zestfiles_core::theme::{Rgba, Theme};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub background: Color,
    pub sidebar: Color,
    pub toolbar: Color,
    pub surface: Color,
    pub raised: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub accent_text: Color,
    pub selection: Color,
    pub selection_text: Color,
    pub hover: Color,
    pub border: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub shadow: Color,
    pub radius: f32,
    pub font: Font,
    pub strong: Font,
    pub size: f32,
}

pub fn colour(rgba: Rgba) -> Color {
    let [red, green, blue, alpha] = rgba.0;
    Color::from_rgba8(red, green, blue, f32::from(alpha) / 255.0)
}

fn font(name: &str) -> Font {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex, PoisonError};
    static NAMES: LazyLock<Mutex<HashMap<String, &'static str>>> = LazyLock::new(Mutex::default);
    if name.is_empty() || name == "auto" {
        return Font::DEFAULT;
    }
    let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
    let name = names
        .entry(name.to_string())
        .or_insert_with(|| Box::leak(name.to_string().into_boxed_str()));
    Font::with_name(name)
}

impl Style {
    pub fn new(theme: &Theme, config: &Config) -> Self {
        let appearance = &config.appearance;
        let (font, strong) = weight::pair(font(&appearance.font));
        let see_through = |mut colour: Color| {
            colour.a *= appearance.opacity;
            colour
        };
        Self {
            background: see_through(colour(theme.background)),
            sidebar: see_through(colour(theme.sidebar)),
            toolbar: see_through(colour(theme.toolbar)),
            surface: colour(theme.surface),
            raised: colour(theme.surface_raised),
            text: colour(theme.text),
            muted: colour(theme.text_muted),
            accent: colour(theme.accent),
            accent_text: colour(theme.accent_text),
            selection: colour(theme.selection),
            selection_text: colour(theme.selection_text),
            hover: colour(theme.hover),
            border: colour(theme.border),
            success: colour(theme.success),
            warning: colour(theme.warning),
            danger: colour(theme.danger),
            shadow: colour(theme.shadow),
            radius: appearance.radius.unwrap_or(theme.radius),
            font,
            strong,
            size: appearance.font_size,
        }
    }

    pub fn theme(&self) -> iced::Theme {
        iced::Theme::custom(
            "zestfiles",
            iced::theme::Palette {
                background: self.background,
                text: self.text,
                primary: self.accent,
                success: self.success,
                warning: self.warning,
                danger: self.danger,
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_grounds_of_the_window_are_see_through() {
        let mut config = Config::default();
        config.appearance.opacity = 0.5;
        let style = Style::new(&Theme::dark(), &config);
        for ground in [style.background, style.sidebar, style.toolbar] {
            assert_eq!(ground.a, 0.5);
        }
        for colour in [style.surface, style.raised, style.text, style.accent] {
            assert_eq!(colour.a, 1.0);
        }
    }
}
