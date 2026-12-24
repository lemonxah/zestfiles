use super::item::{Row, icon_size};
use crate::app::App;
use crate::app::menus::title_case;
use crate::app::message::SidebarItem;
use crate::ui::kit::{self, Element, nothing};
use crate::ui::style::Style;
use iced::Color;
use iced::widget::container;
use zestfiles_core::tags::COLOURS;

pub fn tags(app: &App) -> Vec<Element<'_>> {
    COLOURS
        .iter()
        .map(|tag| {
            let size = icon_size(app);
            Row::new(app, title_case(tag), SidebarItem::Tag(tag.to_string()))
                .mark(
                    container(dot(colour(app.style, tag), (size * 0.6).round()))
                        .center_x(size)
                        .center_y(size)
                        .into(),
                )
                .view()
        })
        .collect()
}

pub fn dot<'a>(colour: Color, size: f32) -> Element<'a> {
    container(nothing())
        .width(size)
        .height(size)
        .style(move |_| kit::rounded(colour, size / 2.0))
        .into()
}

pub fn colour(style: Style, tag: &str) -> Color {
    let hue = match tag {
        "red" => 25.0,
        "orange" => 55.0,
        "yellow" => 95.0,
        "green" => 145.0,
        "blue" => 255.0,
        "purple" => 310.0,
        _ => return style.muted,
    };
    let signs = [style.danger, style.warning, style.success].map(lightness_and_chroma);
    let mean = |pick: fn((f32, f32)) -> f32| signs.map(pick).iter().sum::<f32>() / 3.0;
    let lightness = mean(|(lightness, _)| lightness).clamp(0.5, 0.82);
    let chroma = mean(|(_, chroma)| chroma).clamp(0.12, 0.2);
    from_oklch(lightness, chroma, hue)
}

fn lightness_and_chroma(colour: Color) -> (f32, f32) {
    let [red, green, blue, _] = colour.into_linear();
    let long = (0.412_221_46 * red + 0.536_332_55 * green + 0.051_445_995 * blue).cbrt();
    let medium = (0.211_903_5 * red + 0.680_699_5 * green + 0.107_396_96 * blue).cbrt();
    let short = (0.088_302_46 * red + 0.281_718_85 * green + 0.629_978_7 * blue).cbrt();
    let lightness = 0.210_454_26 * long + 0.793_617_8 * medium - 0.004_072_047 * short;
    let a = 1.977_998_5 * long - 2.428_592_2 * medium + 0.450_593_7 * short;
    let b = 0.025_904_037 * long + 0.782_771_77 * medium - 0.808_675_77 * short;
    (lightness, a.hypot(b))
}

fn from_oklch(lightness: f32, chroma: f32, hue: f32) -> Color {
    let (b, a) = hue.to_radians().sin_cos();
    let (a, b) = (a * chroma, b * chroma);
    let long = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let medium = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let short = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    let linear = [
        4.076_741_7 * long - 3.307_711_6 * medium + 0.230_969_94 * short,
        -1.268_438 * long + 2.609_757_4 * medium - 0.341_319_4 * short,
        -0.004_196_086_3 * long - 0.703_418_6 * medium + 1.707_614_7 * short,
    ]
    .map(|part| part.clamp(0.0, 1.0));
    Color::from_linear_rgba(linear[0], linear[1], linear[2], 1.0)
}
