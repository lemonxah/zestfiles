use crate::support::{Screen, plain, write};
use iced::{Color, Rectangle};
use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};
use zestfiles::app::message::Message;
use zestfiles::ui::document::{contrast, token_colour};
use zestfiles::ui::style::Style;
use zestfiles::ui::{kit, preview};
use zestfiles_core::config::Config;
use zestfiles_core::preview::Content;
use zestfiles_core::preview::highlight::Token;
use zestfiles_core::theme::Theme;

const GUIDE: &str = "# Guide\n\nSome **bold** and `code` with a [link](https://example.org).\n\n- one\n  1. two\n- [x] done\n- [ ] open\n\n> quoted\n\n```rust\nfn main() {\n\tlet x = \"a\";\n}\n```\n\n| Name | Amount |\n|---|---|\n| Tea | 4.50 |\n";
const CODE: &str = "// a comment\nfn main() {\n\tlet number = 42;\n}\n";

fn with_preview(files: impl FnOnce(&Path)) -> Screen {
    let mut config = plain();
    config.interface.preview = true;
    config.interface.preview_width = 420.0;
    let mut screen = Screen::with(config, files);
    screen.resize(1200.0, 900.0);
    screen
}

fn pick(screen: &mut Screen, name: &str) {
    screen.select(&[name]);
    screen.send(Message::Nothing);
}

fn shown(screen: &mut Screen) -> Vec<(String, Rectangle)> {
    let area = screen.bounds(preview::content_id());
    let mut texts: Vec<_> = screen
        .texts()
        .into_iter()
        .filter(|(text, bounds)| !text.is_empty() && area.contains(bounds.center()))
        .collect();
    texts.dedup();
    texts
}

fn words(screen: &mut Screen) -> Vec<String> {
    shown(screen).into_iter().map(|(text, _)| text).collect()
}

fn has_colour(screen: &mut Screen, area: Rectangle, colour: Color) -> bool {
    let seen: Vec<[f32; 3]> = screen
        .colours(area)
        .into_iter()
        .map(|seen| [seen.r, seen.g, seen.b])
        .collect();
    let mut counts: HashMap<[u32; 3], usize> = HashMap::new();
    for pixel in &seen {
        *counts.entry(pixel.map(f32::to_bits)).or_default() += 1;
    }
    let most = counts.into_iter().max_by_key(|(_, count)| *count);
    let behind = most.unwrap().0.map(f32::from_bits);
    let away = |from: [f32; 3]| [0, 1, 2].map(|part| from[part] - behind[part]);
    let wanted = away([colour.r, colour.g, colour.b]);
    let length: f32 = wanted.iter().map(|part| part * part).sum();
    seen.into_iter().map(away).any(|pixel| {
        let along: f32 = pixel.iter().zip(wanted).map(|(a, b)| a * b).sum();
        let share = along / length;
        let same = |(a, b): (&f32, f32)| (a - b * share).abs() <= 0.025;
        share >= 0.4 && pixel.iter().zip(wanted).all(same)
    })
}

#[test]
fn code_is_shown_in_colours() {
    let mut screen = with_preview(|home| {
        write(home.join("main.rs"), CODE);
        write(home.join("main.txt"), CODE);
    });
    pick(&mut screen, "main.rs");
    let text = CODE.replace('\t', "    ");
    assert_eq!(words(&mut screen), [text.as_str()]);
    let area = screen.bounds(preview::content_id());
    let keyword = token_colour(screen.app.style, Token::Keyword);
    let constant = token_colour(screen.app.style, Token::Constant);
    assert!(has_colour(&mut screen, area, keyword));
    assert!(has_colour(&mut screen, area, constant));
    let before = shown(&mut screen);
    pick(&mut screen, "main.txt");
    assert!(!has_colour(&mut screen, area, keyword));
    assert_eq!(shown(&mut screen), before);
}

#[test]
fn the_colours_can_be_read_in_every_theme() {
    for (name, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
        let style = Style::new(&theme, &Config::default());
        for token in [
            Token::Comment,
            Token::Keyword,
            Token::Text,
            Token::Constant,
            Token::Name,
            Token::Type,
            Token::Added,
            Token::Removed,
        ] {
            let contrast = contrast(token_colour(style, token), kit::solid(style.background));
            assert!(contrast >= 4.5, "{name} {token:?}: {contrast}");
        }
    }
}

#[test]
fn markdown_is_formatted_unless_the_setting_is_off() {
    let mut screen = with_preview(|home| write(home.join("guide.md"), GUIDE));
    pick(&mut screen, "guide.md");
    let texts = words(&mut screen);
    for text in [
        "Guide",
        "Some bold and code with a link.",
        "•",
        "one",
        "1.",
        "two",
        "done",
        "open",
        "quoted",
        "fn main() {\n    let x = \"a\";\n}",
        "Name",
        "4.50",
    ] {
        assert!(texts.iter().any(|shown| shown == text), "{text}: {texts:?}");
    }
    let places = shown(&mut screen);
    let at = |text: &str| places.iter().find(|(shown, _)| shown == text).unwrap().1;
    assert!(at("Guide").height > at("one").height * 1.3);
    assert!(at("two").x > at("one").x);
    assert_eq!(at("one").x, at("done").x);
    assert_eq!(at("Name").x, at("Tea").x);
    assert_eq!(at("Amount").x, at("4.50").x);
    screen
        .app
        .change_config(|config| config.view.format_markdown = false);
    screen.send(Message::Nothing);
    assert_eq!(words(&mut screen), [GUIDE.replace('\t', "    ").as_str()]);
}

#[test]
fn the_large_preview_formats_documents_too() {
    let mut screen = with_preview(|home| write(home.join("guide.md"), GUIDE));
    pick(&mut screen, "guide.md");
    screen.key("shift+space");
    assert!(screen.app.quick_look.is_some());
    assert!(screen.shows("Guide") && screen.shows("quoted"));
}

#[test]
fn a_long_document_is_quick_to_show() {
    let long = "- **a** b `c` d\n".repeat(5000);
    let code = "let a = \"b\"; // c\n".repeat(3500);
    let mut screen = with_preview(|home| {
        write(home.join("long.md"), &long);
        write(home.join("long.rs"), &code);
    });
    for name in ["long.md", "long.rs"] {
        pick(&mut screen, name);
        assert!(screen.shows("Only the beginning is shown") || name == "long.rs");
        let start = Instant::now();
        for _ in 0..10 {
            screen.send(Message::Nothing);
        }
        assert!(start.elapsed() < Duration::from_secs(5), "{name}");
    }
}

#[test]
fn broken_office_files_have_no_preview() {
    let mut screen = with_preview(|home| write(home.join("a.docx"), "no document"));
    pick(&mut screen, "a.docx");
    let (_, preview) = screen.app.preview.as_ref().unwrap();
    assert_eq!(preview.content, Content::None);
    assert!(!screen.is_shown(&preview::content_id()));
}

#[test]
#[ignore = "writes pictures to the folder in PICTURES"]
fn pictures_of_previews() {
    let Some(folder) = std::env::var_os("PICTURES").map(std::path::PathBuf::from) else {
        return;
    };
    let samples: Vec<_> = std::fs::read_dir(folder.join("samples"))
        .unwrap()
        .map(|item| item.unwrap().path())
        .collect();
    let mut screen = with_preview(|home| {
        for sample in &samples {
            std::fs::copy(sample, home.join(sample.file_name().unwrap())).unwrap();
        }
    });
    for theme in ["dark", "light"] {
        screen
            .app
            .change_config(|config| config.appearance.theme = theme.into());
        screen.send(Message::Nothing);
        for sample in &samples {
            let name = sample.file_name().unwrap().to_str().unwrap();
            pick(&mut screen, name);
            screen.picture(folder.join(format!("{theme}-{name}.png")));
            screen.key("shift+space");
            screen.picture(folder.join(format!("{theme}-{name}-large.png")));
            screen.key("escape");
        }
    }
}
