use super::quietly;
use image::{DynamicImage, RgbaImage};
use quick_xml::escape::escape;
use resvg::usvg::fontdb::{Database, FaceInfo, ID, Language, Source, Stretch, Style, Weight};
use resvg::{tiny_skia, usvg};
use std::fmt::Write as _;
use std::fs::File;
use std::io::Read;
use std::sync::Arc;
use ttf_parser::{Face, name_id};

const FAMILY: &str = "sample";
const LARGEST: u64 = 256 * 1024 * 1024;
const WIDE: f64 = 800.0;
const HIGH: f64 = 600.0;
const MARGIN: f64 = 40.0;
const ALPHABET: [&str; 4] = [
    "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
    "abcdefghijklmnopqrstuvwxyz",
    "0123456789",
    "!?&@#%()[]{}*+-=/",
];
const SENTENCE: &str = "The quick brown fox jumps over the lazy dog";

pub fn is_font(mime: &str) -> bool {
    matches!(
        mime,
        "font/ttf"
            | "font/otf"
            | "font/sfnt"
            | "font/collection"
            | "application/x-font-ttf"
            | "application/x-font-otf"
            | "application/x-font-truetype"
            | "application/x-font-opentype"
            | "application/font-sfnt"
            | "application/vnd.ms-opentype"
    )
}

fn load(file: File) -> Option<Vec<u8>> {
    let length = file.metadata().ok()?.len();
    if length > LARGEST {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(LARGEST).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn has(face: &Face, text: &str) -> bool {
    text.chars().all(|letter| {
        letter == ' '
            || face
                .glyph_index(letter)
                .is_some_and(|glyph| face.glyph_hor_advance(glyph).is_some_and(|width| width > 0))
    })
}

fn own_letters(face: &Face, count: usize) -> String {
    let plain = |letter: char| letter > '\u{ff}' && !('\u{2000}'..='\u{206f}').contains(&letter);
    let kinds: [&dyn Fn(char) -> bool; 3] = [
        &|letter| plain(letter) && letter.is_alphabetic(),
        &plain,
        &|letter| !letter.is_ascii(),
    ];
    kinds
        .iter()
        .map(|kind| letters_of(face, count, *kind))
        .max_by_key(|letters| letters.chars().count() * 4 + usize::from(letters.chars().all(plain)))
        .unwrap_or_default()
}

fn letters_of(face: &Face, count: usize, kind: &dyn Fn(char) -> bool) -> String {
    let mut letters: Vec<char> = Vec::new();
    for table in face.tables().cmap.iter().flat_map(|cmap| cmap.subtables) {
        if !table.is_unicode() {
            continue;
        }
        table.codepoints(|code| {
            if letters.len() < count
                && let Some(letter) = char::from_u32(code)
                && !letter.is_whitespace()
                && !letter.is_control()
                && kind(letter)
                && !letters.contains(&letter)
                && has(face, letter.encode_utf8(&mut [0; 4]))
            {
                letters.push(letter);
            }
        });
        if letters.len() >= count {
            break;
        }
    }
    letters.into_iter().collect()
}

fn width(face: &Face, text: &str) -> f64 {
    let units: f64 = text
        .chars()
        .filter_map(|letter| face.glyph_hor_advance(face.glyph_index(letter)?))
        .map(f64::from)
        .sum();
    units / f64::from(face.units_per_em().max(1))
}

fn name(face: &Face, ids: &[u16]) -> Option<String> {
    ids.iter().find_map(|id| {
        let mut names = face
            .names()
            .into_iter()
            .filter(|name| name.name_id == *id && name.is_unicode())
            .filter_map(|name| Some((name.language_id, name.to_string()?)))
            .filter(|(_, name)| !name.trim().is_empty());
        let first = names.next()?;
        let english = std::iter::once(first.clone())
            .chain(names)
            .find(|(language, _)| *language == 0x409);
        Some(english.unwrap_or(first).1)
    })
}

fn lines(face: &Face) -> Vec<(String, f64)> {
    let mut lines: Vec<(String, f64)> = Vec::new();
    let title = name(face, &[name_id::TYPOGRAPHIC_FAMILY, name_id::FAMILY]);
    lines.extend(
        title
            .filter(|title| has(face, title))
            .map(|title| (title, 56.0)),
    );
    let known = ALPHABET.into_iter().filter(|line| has(face, line));
    lines.extend(known.map(|line| (line.to_string(), 40.0)));
    if has(face, SENTENCE) {
        lines.extend([18.0, 24.0, 32.0].map(|size| (SENTENCE.to_string(), size)));
    } else {
        let letters: Vec<char> = own_letters(face, 60).chars().collect();
        lines.extend(
            letters
                .chunks(12)
                .map(|letters| (letters.iter().collect(), 48.0)),
        );
    }
    lines
}

fn sample(face: &Face) -> Option<String> {
    let lines = lines(face);
    let mut body = String::new();
    let mut top = MARGIN;
    for (text, size) in &lines {
        let wide = width(face, text) * size;
        let size = size * ((WIDE - 2.0 * MARGIN) / wide.max(1.0)).min(1.0);
        top += size * 1.1;
        if top > HIGH - MARGIN * 0.5 {
            break;
        }
        let _ = write!(
            body,
            r#"<text x="{MARGIN}" y="{top}" font-size="{size}">{}</text>"#,
            escape(text.as_str())
        );
        top += size * 0.45;
    }
    (!body.is_empty()).then(|| page(WIDE, (top + MARGIN * 0.5).min(HIGH), &body))
}

fn letters(face: &Face) -> Option<String> {
    let text = ["Aa", "😀"]
        .into_iter()
        .find(|text| has(face, text))
        .map_or_else(|| own_letters(face, 2), str::to_string);
    if text.is_empty() {
        return None;
    }
    let size = (80.0 / width(face, &text).max(0.1)).min(66.0);
    let units = f64::from(face.units_per_em().max(1));
    let height = face.capital_height().filter(|height| *height > 0);
    let height = height.map_or(0.7, |height| f64::from(height) / units);
    let bottom = 50.0 + size * height / 2.0;
    let body = format!(
        r#"<text x="50" y="{bottom}" font-size="{size}" text-anchor="middle">{}</text>"#,
        escape(text.as_str())
    );
    Some(page(100.0, 100.0, &body))
}

fn page(width: f64, height: f64, body: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" fill="#1b1e23" xml:space="preserve"><rect width="{width}" height="{height}" fill="#ffffff"/>{body}</svg>"##
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Sample {
    Letters,
    Page,
}

pub(super) fn draw(file: File, wanted: Sample, pixels: u32) -> Option<DynamicImage> {
    let bytes = load(file)?;
    quietly(|| {
        let picture = {
            let face = Face::parse(&bytes, 0).ok()?;
            match wanted {
                Sample::Letters => letters(&face),
                Sample::Page => sample(&face).or_else(|| letters(&face)),
            }?
        };
        let mut fonts = Database::new();
        fonts.push_face_info(FaceInfo {
            id: ID::dummy(),
            source: Source::Binary(Arc::new(bytes)),
            index: 0,
            families: vec![(FAMILY.into(), Language::English_UnitedStates)],
            post_script_name: FAMILY.into(),
            style: Style::Normal,
            weight: Weight::NORMAL,
            stretch: Stretch::Normal,
            monospaced: false,
        });
        let options = usvg::Options {
            font_family: FAMILY.into(),
            fontdb: Arc::new(fonts),
            ..usvg::Options::default()
        };
        let tree = usvg::Tree::from_str(&picture, &options).ok()?;
        let size = tree.size();
        let scale = pixels as f32 / size.width().max(size.height());
        let (width, height) = (
            ((size.width() * scale).round() as u32).max(1),
            ((size.height() * scale).round() as u32).max(1),
        );
        let mut canvas = tiny_skia::Pixmap::new(width, height)?;
        canvas.fill(tiny_skia::Color::WHITE);
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut canvas.as_mut(),
        );
        let image = RgbaImage::from_raw(width, height, canvas.take())?;
        Some(DynamicImage::from(DynamicImage::from(image).into_rgb8()))
    })
}

pub(crate) fn details(file: File) -> Vec<(&'static str, String)> {
    let Some(bytes) = load(file) else {
        return Vec::new();
    };
    quietly(|| {
        let face = Face::parse(&bytes, 0).ok()?;
        let mut details: Vec<(&'static str, String)> = Vec::new();
        for (label, ids) in [
            (
                "Family",
                &[name_id::TYPOGRAPHIC_FAMILY, name_id::FAMILY][..],
            ),
            (
                "Style",
                &[name_id::TYPOGRAPHIC_SUBFAMILY, name_id::SUBFAMILY],
            ),
            ("Version", &[name_id::VERSION]),
            ("Designer", &[name_id::DESIGNER, name_id::MANUFACTURER]),
        ] {
            details.extend(name(&face, ids).map(|value| {
                let short = value.strip_prefix(label).map(str::trim_start);
                (label, short.map(str::to_string).unwrap_or(value))
            }));
        }
        if let Some(faces) = ttf_parser::fonts_in_collection(&bytes).filter(|faces| *faces > 1) {
            details.push(("Fonts", faces.to_string()));
        }
        details.push(("Glyphs", face.number_of_glyphs().to_string()));
        if face.is_variable() {
            details.push(("Variable", "Yes".into()));
        }
        Some(details)
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(code: u32, letter_width: u16) -> Vec<u8> {
        let mut tables: Vec<(&[u8; 4], Vec<u8>)> = Vec::new();
        let words = |words: &[u16]| -> Vec<u8> {
            words.iter().flat_map(|word| word.to_be_bytes()).collect()
        };
        let mut cmap = words(&[0, 1, 3, 10, 0, 12, 12, 0]);
        cmap.extend(28_u32.to_be_bytes());
        cmap.extend(0_u32.to_be_bytes());
        cmap.extend(1_u32.to_be_bytes());
        cmap.extend(code.to_be_bytes());
        cmap.extend((code + 1).to_be_bytes());
        cmap.extend(1_u32.to_be_bytes());
        tables.push((b"cmap", cmap));
        let square = words(&[1, 0, 0, 500, 700, 3, 0]);
        let mut glyph = square;
        glyph.extend([1, 1, 1, 1]);
        glyph.extend(words(&[0, 500, 0, (-500_i16) as u16]));
        glyph.extend(words(&[0, 0, 700, 0]));
        let length = glyph.len() as u16;
        glyph.extend(glyph.clone());
        tables.push((b"glyf", glyph));
        let mut head = words(&[1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 0, 1000]);
        head.extend([0; 16]);
        head.extend(words(&[0, 0, 500, 700, 0, 8, 2, 0, 0]));
        tables.push((b"head", head));
        tables.push((
            b"hhea",
            words(&[
                1,
                0,
                800,
                0,
                0,
                letter_width,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                3,
            ]),
        ));
        tables.push((
            b"hmtx",
            words(&[letter_width, 0, letter_width, 0, letter_width, 0]),
        ));
        tables.push((b"loca", words(&[0, 0, length / 2, length])));
        tables.push((
            b"maxp",
            words(&[1, 0, 3, 4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]),
        ));
        let title: Vec<u8> = words(&"Testfont".encode_utf16().collect::<Vec<_>>());
        let mut names = words(&[0, 1, 18, 3, 1, 0x409, 1, title.len() as u16, 0]);
        names.extend(title);
        tables.push((b"name", names));
        let mut font = words(&[1, 0, tables.len() as u16, 0, 0, 0]);
        let mut offset = 12 + 16 * tables.len();
        for (tag, data) in &tables {
            font.extend(*tag);
            font.extend([0; 4]);
            font.extend((offset as u32).to_be_bytes());
            font.extend((data.len() as u32).to_be_bytes());
            offset += data.len().next_multiple_of(4);
        }
        for (_, data) in &tables {
            font.extend(data);
            font.resize(font.len().next_multiple_of(4), 0);
        }
        font
    }

    fn file(bytes: &[u8]) -> File {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.ttf");
        std::fs::write(&path, bytes).unwrap();
        File::open(path).unwrap()
    }

    fn dark(image: &DynamicImage) -> usize {
        let image = image.to_rgb8();
        image.pixels().filter(|pixel| pixel.0[0] < 100).count()
    }

    #[test]
    fn a_font_is_drawn_with_letters_that_it_has() {
        for code in [u32::from('A'), 0x0905, 0x1F600, 0xE000] {
            let bytes = table(code, 600);
            let small = draw(file(&bytes), Sample::Letters, 64);
            if code == u32::from('A') {
                assert!(small.is_none());
                continue;
            }
            let small = small.unwrap();
            assert_eq!((small.width(), small.height()), (64, 64));
            assert!(dark(&small) > 100, "{code:x}");
            let page = draw(file(&bytes), Sample::Page, 400).unwrap();
            assert_eq!(page.width(), 400);
            assert!(page.height() < 300 && dark(&page) > 100);
        }
    }

    #[test]
    fn details_come_from_the_font() {
        let details = details(file(&table(0x0905, 600)));
        assert_eq!(
            details,
            [("Family", "Testfont".to_string()), ("Glyphs", "3".into())]
        );
    }

    #[test]
    fn broken_fonts_have_no_picture() {
        let whole = table(0x0905, 600);
        for bytes in [&b""[..], b"no font", &whole[..40], &whole[..200]] {
            assert!(draw(file(bytes), Sample::Page, 400).is_none());
        }
        assert!(details(file(b"no font")).is_empty());
        assert!(draw(file(&table(0x0905, 0)), Sample::Letters, 64).is_none());
    }
}
