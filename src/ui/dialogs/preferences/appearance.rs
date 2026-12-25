use super::page::{Named, Page, named, text};
use crate::app::ids;
use crate::ui::dialogs::sheet::shorten;
use crate::ui::keyed::press;
use crate::ui::kit::{self, Element, GAP, Look, nothing};
use crate::ui::style::colour;
use iced::border::{Border, Radius};
use iced::widget::{column, container, row, space};
use iced::{Alignment, Background, Color, Length};
use zestfiles_core::config::{FONT_SIZE, OPACITY, SCALE};
use zestfiles_core::theme::Theme;

const WALLPAPER: &str = "zesthue";

pub fn view<'a>(page: Page<'a>) -> Element<'a> {
    let style = page.style();
    let appearance = &page.config().appearance;
    let radius = appearance.radius;
    column![
        page.group("Theme", vec![themes(page)]),
        page.group(
            "Icons and text",
            vec![
                page.pick(
                    text(
                        "appearance.icon-theme",
                        "Icon theme",
                        "Automatic uses the icon theme of the desktop"
                    ),
                    automatic(&page.state.icon_themes, &appearance.icon_theme),
                    automatic_name(&appearance.icon_theme),
                    |config, name| config.appearance.icon_theme = name,
                ),
                page.pick(
                    text("appearance.font", "Font", ""),
                    automatic(&page.state.fonts, &appearance.font),
                    automatic_name(&appearance.font),
                    |config, name| config.appearance.font = name,
                ),
                page.step(
                    text("appearance.font-size", "Font size", ""),
                    FONT_SIZE,
                    1.0,
                    appearance.font_size,
                    format!("{}", appearance.font_size),
                    |config, size| config.appearance.font_size = size,
                ),
                page.step(
                    text(
                        "appearance.scale",
                        "Scale",
                        "Size of everything in the window"
                    ),
                    SCALE,
                    0.05,
                    appearance.scale,
                    format!("{:.0} %", appearance.scale * 100.0),
                    |config, scale| config.appearance.scale = scale,
                ),
            ],
        ),
        page.group(
            "Window",
            vec![
                page.slide(
                    text("appearance.radius", "Corner radius", ""),
                    0.0..=32.0,
                    1.0,
                    style.radius,
                    format!("{} px", style.radius),
                    |config, radius| config.appearance.radius = Some(radius),
                ),
                if radius.is_some() {
                    container(
                        container(kit::text_button(
                            style,
                            "Use the radius of the theme",
                            Look::Outlined,
                            Some(page.change(|config| config.appearance.radius = None)),
                        ))
                        .id(ids::setting("appearance.radius:reset")),
                    )
                    .align_right(Length::Fill)
                    .into()
                } else {
                    nothing()
                },
                page.slide(
                    text("appearance.opacity", "Background opacity", ""),
                    OPACITY,
                    0.01,
                    appearance.opacity,
                    format!("{:.0} %", appearance.opacity * 100.0),
                    |config, opacity| {
                        config.appearance.opacity = (opacity * 100.0).round() / 100.0;
                    },
                ),
                page.toggle(
                    text(
                        "appearance.compact-rows",
                        "Compact rows",
                        "Less space between rows in lists"
                    ),
                    appearance.compact_rows,
                    |config, on| config.appearance.compact_rows = on,
                ),
            ],
        ),
    ]
    .into()
}

fn automatic_name(name: &str) -> String {
    if name.is_empty() { "auto" } else { name }.to_string()
}

fn automatic(known: &[String], current: &str) -> Vec<Named<String>> {
    let current = automatic_name(current);
    let mut options = vec![named("auto".to_string(), "Automatic")];
    options.extend(known.iter().map(|name| named(name.clone(), name)));
    if options.iter().all(|option| option.value != current) {
        options.push(named(current.clone(), &current));
    }
    options
}

fn themes<'a>(page: Page<'a>) -> Element<'a> {
    let style = page.style();
    let chosen = match page.config().appearance.theme.as_str() {
        "" | "auto" => WALLPAPER,
        name => name,
    };
    let mut known: Vec<(&'a str, Option<&'a Theme>)> = page
        .state
        .themes
        .iter()
        .map(|(name, theme)| (name.as_str(), theme.as_ref()))
        .collect();
    for name in [chosen, WALLPAPER] {
        if known.iter().all(|(known, _)| *known != name) {
            known.insert(0, (name, None));
        }
    }
    known.sort_by_key(|(name, _)| *name != WALLPAPER);
    let tiles = known.into_iter().map(|(name, theme)| {
        let on = name == chosen;
        let theme = if on { Some(&page.app.theme) } else { theme };
        tile(page, name, theme, on)
    });
    column![
        container(
            row(tiles)
                .spacing(GAP)
                .wrap()
                .vertical_spacing(GAP)
        )
        .id(ids::setting("appearance.theme")),
        kit::small(
            style,
            "zesthue follows the colours of the wallpaper. Other themes are files in the themes folder next to the configuration file."
        )
        .wrapping(iced::widget::text::Wrapping::Word),
    ]
    .spacing(GAP)
    .into()
}

fn tile<'a>(page: Page<'a>, name: &'a str, theme: Option<&Theme>, on: bool) -> Element<'a> {
    let style = page.style();
    let width = style.size * 8.0;
    let sample = match theme {
        Some(theme) => sample(theme, style.size),
        None => container(if name == WALLPAPER {
            kit::symbol("image", style.size * 1.4, style.muted)
        } else {
            kit::symbol("warning", style.size * 1.4, style.warning)
        })
        .center(Length::Fill)
        .style(move |_| kit::rounded(style.surface, style.radius.min(6.0)))
        .into(),
    };
    let choose = name.to_string();
    container(
        press(
            style,
            column![
                container(sample)
                    .width(Length::Fill)
                    .height(style.size * 4.0),
                container(kit::label(style, shorten(name, 14)).size(style.size * 0.93))
                    .center_x(Length::Fill)
                    .clip(true),
            ]
            .spacing(6),
            Some(page.change(|config| config.appearance.theme = choose)),
        )
        .width(width)
        .padding(6)
        .style(move |_, status| {
            let mut look = kit::button_style(style, Look::Flat, status);
            look.border = Border {
                color: if on { style.accent } else { style.border },
                width: if on { 2.0 } else { 1.0 },
                radius: Radius::from(style.radius),
            };
            look
        }),
    )
    .id(ids::setting(&format!("appearance.theme:{name}")))
    .into()
}

fn bar<'a>(shade: Color, width: impl Into<Length>, height: f32) -> Element<'a> {
    container(space())
        .width(width)
        .height(height)
        .style(move |_| kit::rounded(shade, height / 2.0))
        .into()
}

fn sample<'a>(theme: &Theme, size: f32) -> Element<'a> {
    let radius = theme.radius.min(6.0);
    let [back, side, text, muted, accent, edge] = [
        theme.background,
        theme.sidebar,
        theme.text,
        theme.text_muted,
        theme.accent,
        theme.border,
    ]
    .map(colour);
    let thick = (size * 0.3).round();
    container(row![
        container(
            column![
                bar(accent, Length::Fill, thick),
                bar(muted, Length::Fill, thick),
                bar(muted, Length::Fill, thick),
            ]
            .spacing(thick),
        )
        .padding(6)
        .width(Length::FillPortion(2))
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(side)),
            border: Border {
                radius: Radius::default().left(radius),
                ..Border::default()
            },
            ..container::Style::default()
        }),
        container(
            column![
                bar(text, Length::FillPortion(3), thick),
                bar(muted, size * 2.0, thick),
                bar(accent, size * 1.4, size * 0.8),
            ]
            .spacing(thick)
            .align_x(Alignment::Start),
        )
        .padding(6)
        .width(Length::FillPortion(3)),
    ])
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(1)
    .style(move |_| container::Style {
        background: Some(Background::Color(back)),
        border: Border {
            color: edge,
            width: 1.0,
            radius: Radius::from(radius),
        },
        ..container::Style::default()
    })
    .into()
}
