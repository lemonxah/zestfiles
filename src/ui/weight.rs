use iced::advanced::graphics::text::{cosmic_text, font_system, to_attributes};
use iced::font::{Font, Weight};
use std::sync::PoisonError;

const NORMAL: [Weight; 9] = [
    Weight::Normal,
    Weight::Medium,
    Weight::Light,
    Weight::Semibold,
    Weight::ExtraLight,
    Weight::Bold,
    Weight::Thin,
    Weight::ExtraBold,
    Weight::Black,
];

const STRONG: [Weight; 5] = [
    Weight::Semibold,
    Weight::Bold,
    Weight::ExtraBold,
    Weight::Black,
    Weight::Medium,
];

fn value(weight: Weight) -> u16 {
    match weight {
        Weight::Thin => 100,
        Weight::ExtraLight => 200,
        Weight::Light => 300,
        Weight::Normal => 400,
        Weight::Medium => 500,
        Weight::Semibold => 600,
        Weight::Bold => 700,
        Weight::ExtraBold => 800,
        Weight::Black => 900,
    }
}

fn first(order: &[Weight], known: &[u16]) -> Option<Weight> {
    order
        .iter()
        .copied()
        .find(|weight| known.contains(&value(*weight)))
}

fn choose(known: &[u16]) -> (Weight, Weight) {
    let normal = first(&NORMAL, known).unwrap_or(Weight::Normal);
    let strong = first(&STRONG, known)
        .filter(|strong| value(*strong) > value(normal))
        .unwrap_or(normal);
    (normal, strong)
}

fn known(font: Font) -> Vec<u16> {
    let mut system = font_system()
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    let fonts = system.raw().db();
    let attributes = to_attributes(font);
    let family = fonts.family_name(&attributes.family);
    fonts
        .faces()
        .filter(|face| face.style == cosmic_text::Style::Normal)
        .filter(|face| face.stretch == cosmic_text::Stretch::Normal)
        .filter(|face| face.families.iter().any(|(name, _)| name == family))
        .map(|face| face.weight.0)
        .collect()
}

pub fn pair(font: Font) -> (Font, Font) {
    let (normal, strong) = choose(&known(font));
    (
        Font {
            weight: normal,
            ..font
        },
        Font {
            weight: strong,
            ..font
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_weights_of_the_font_are_used() {
        let cases = [
            (&[400, 600, 700][..], Weight::Normal, Weight::Semibold),
            (&[400, 700], Weight::Normal, Weight::Bold),
            (&[400], Weight::Normal, Weight::Normal),
            (&[500], Weight::Medium, Weight::Medium),
            (&[300, 500], Weight::Medium, Weight::Medium),
            (&[300, 900], Weight::Light, Weight::Black),
            (&[700], Weight::Bold, Weight::Bold),
            (&[450], Weight::Normal, Weight::Normal),
            (&[], Weight::Normal, Weight::Normal),
        ];
        for (known, normal, strong) in cases {
            assert_eq!(choose(known), (normal, strong), "{known:?}");
        }
    }

    #[test]
    fn an_unknown_font_keeps_its_name() {
        let font = Font::with_name("No font has this name");
        assert_eq!(pair(font), (font, font));
    }

    #[test]
    fn chosen_weights_exist_in_the_font() {
        let known = known(Font::DEFAULT);
        let (normal, strong) = pair(Font::DEFAULT);
        if !known.is_empty() {
            assert!(known.contains(&value(normal.weight)));
            assert!(known.contains(&value(strong.weight)));
        }
    }
}
