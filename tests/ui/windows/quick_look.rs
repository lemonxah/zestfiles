use crate::support::{Screen, plain, sample, write};
use iced::Point;
use iced::keyboard::Modifiers;
use iced::mouse::{self, Button, ScrollDelta};
use iced::{Event, Rectangle, Size};
use iced_test::selector::Candidate;
use image::{Rgb, RgbImage};
use std::path::Path;
use std::time::Duration;
use zestfiles::app::effect::Effect;
use zestfiles::app::ids;
use zestfiles::app::message::Message;
use zestfiles::app::quick_look::{self, QuickLook, QuickLookMessage};
use zestfiles_core::keymap::Command;

pub fn paint(path: impl AsRef<Path>, width: u32, height: u32, colour: [u8; 3]) {
    RgbImage::from_pixel(width, height, Rgb(colour))
        .save(path)
        .unwrap();
}

fn gallery(home: &Path) {
    paint(home.join("a.png"), 2400, 1200, [200, 30, 30]);
    paint(home.join("b.png"), 40, 20, [30, 200, 30]);
    write(home.join("c.txt"), "first line\n\tsecond line\n");
    write(home.join("d.bin"), [0_u8, 159, 146, 150]);
}

pub fn look(screen: &Screen) -> &QuickLook {
    screen.app.quick_look.as_ref().expect("a large preview")
}

pub fn shown(screen: &Screen) -> String {
    look(screen).entry.name.clone()
}

fn place(screen: &Screen) -> Rectangle {
    let area = quick_look::area(&screen.app);
    let look = look(screen);
    look.sheet.unwrap().place(look.view, area)
}

fn scroll(screen: &mut Screen, x: f32, y: f32) {
    screen.interact(Event::Mouse(mouse::Event::WheelScrolled {
        delta: ScrollDelta::Pixels { x, y },
    }));
}

#[test]
fn a_picture_fills_the_window() {
    let mut screen = Screen::with(plain(), gallery);
    screen.click_file("a.png");
    screen.key("shift+space");
    let layer = screen.bounds(ids::quick_look());
    assert_eq!(layer, Rectangle::with_size(Size::new(1200.0, 800.0)));
    let area = screen.bounds(ids::quick_look_picture());
    assert_eq!(area.size(), quick_look::area(&screen.app));
    assert!(area.height > 700.0);
    let fitted = look(&screen).fitted.as_ref().unwrap();
    assert_eq!((fitted.width, fitted.height), (1200, 600));
    assert!(screen.shows_part("2400 × 1200"));
    assert!(screen.shows("50 %"));
    let red = |colours: Vec<iced::Color>| {
        colours
            .iter()
            .filter(|colour| colour.r > 0.7 && colour.g < 0.2)
            .count() as f32
            / colours.len() as f32
    };
    let covered = red(screen.colours(area));
    assert!((covered - 600.0 / area.height).abs() < 0.02, "{covered}");
    screen.resize(1700.0, 1000.0);
    assert_eq!(look(&screen).fitted.as_ref().unwrap().width, 1700);
    screen.key("escape");
    assert!(!screen.is_shown(&ids::quick_look()));
    assert_eq!(screen.selected(), ["a.png"]);
}

#[test]
fn the_same_keys_close_it() {
    let mut screen = Screen::with(plain(), gallery);
    screen.key("shift+space");
    assert!(screen.app.quick_look.is_none());
    assert_eq!(screen.toasts(), ["Select a file first"]);
    screen.click_file("b.png");
    for key in ["shift+space", "space", "escape"] {
        screen.key("shift+space");
        assert_eq!(shown(&screen), "b.png");
        screen.key(key);
        assert!(screen.app.quick_look.is_none(), "{key}");
    }
    assert!(!screen.app.config.interface.preview);
    screen.menu_on("b.png");
    screen.choose("Large preview");
    assert_eq!(shown(&screen), "b.png");
}

fn answer_late(screen: &mut Screen, ticket: u64) {
    let answers = [
        QuickLookMessage::Read(ticket, Err("an old answer".into())),
        QuickLookMessage::Drawn {
            ticket,
            whole: false,
            picture: Err("an old answer".into()),
        },
    ];
    for answer in answers {
        screen.send(Message::QuickLook(answer));
    }
}

#[test]
fn an_answer_for_a_file_that_was_shown_before_is_ignored() {
    let mut screen = Screen::with(plain(), gallery);
    let whole = |screen: &Screen, name: &str| {
        assert_eq!(shown(screen), name);
        assert!(look(screen).preview.as_ref().unwrap().is_ok(), "{name}");
        assert!(look(screen).fitted.is_some(), "{name}");
    };
    screen.click_file("a.png");
    screen.key("shift+space");
    let first = look(&screen).ticket;
    screen.key("right");
    let second = look(&screen).ticket;
    answer_late(&mut screen, first);
    whole(&screen, "b.png");
    screen.key("escape");
    screen.click_file("a.png");
    screen.key("shift+space");
    for old in [first, second] {
        answer_late(&mut screen, old);
        whole(&screen, "a.png");
    }
}

#[test]
fn arrows_show_the_next_and_previous_file() {
    let mut screen = Screen::with(plain(), gallery);
    screen.click_file("a.png");
    screen.key("shift+space");
    assert!(screen.shows("1 of 4"));
    screen.key("left");
    assert_eq!(shown(&screen), "a.png");
    screen.key("right");
    assert_eq!(shown(&screen), "b.png");
    assert_eq!(screen.selected(), ["b.png"]);
    let small = place(&screen);
    assert_eq!(small.size(), Size::new(40.0, 20.0));
    screen.key("down");
    assert_eq!(shown(&screen), "c.txt");
    assert!(screen.shows_part("first line"));
    assert!(screen.shows("3 of 4"));
    screen.key("right");
    assert!(screen.shows("No preview for this type of file"));
    screen.key("right");
    assert_eq!(shown(&screen), "d.bin");
    screen.key("up");
    screen.key("up");
    assert_eq!(shown(&screen), "b.png");
    screen.key("escape");
    assert_eq!(screen.selected(), ["b.png"]);
}

#[test]
fn several_selected_files_are_shown_in_turn() {
    let mut screen = Screen::with(plain(), gallery);
    screen.select(&["a.png", "d.bin"]);
    screen.command(Command::QuickLook);
    let first = shown(&screen);
    let (there, back) = if first == "a.png" {
        ("right", "left")
    } else {
        ("left", "right")
    };
    screen.key(there);
    assert_ne!(shown(&screen), first);
    assert!(screen.shows_part(" of 2"));
    screen.key(there);
    screen.key(back);
    assert_eq!(shown(&screen), first);
    assert_eq!(screen.selected(), ["a.png", "d.bin"]);
}

#[test]
fn enter_opens_the_shown_file() {
    let mut screen = Screen::with(plain(), |home| {
        gallery(home);
        sample(home);
    });
    screen.click_file("a.png");
    screen.key("shift+space");
    screen.key("right");
    screen.key("enter");
    assert!(screen.app.quick_look.is_none());
    let opened = screen.path("alpha.txt");
    assert!(
        screen.did(
            |effect| matches!(effect, Effect::Open(files, ..) if files.iter().any(|(path, _)| *path == opened))
        )
    );
    screen.click_file("Documents");
    screen.key("shift+space");
    assert!(screen.shows("letter.txt"));
    screen.key("enter");
    assert_eq!(screen.names(), ["letter.txt", "notes.md"]);
}

#[test]
fn a_picture_can_be_zoomed_and_moved() {
    let mut screen = Screen::with(plain(), gallery);
    screen.click_file("a.png");
    screen.key("shift+space");
    let area = screen.bounds(ids::quick_look_picture());
    assert!(look(&screen).whole.is_none());
    screen.move_to(area.center());
    screen.wheel(1.0);
    assert!(place(&screen).width > 1400.0);
    let whole = look(&screen).whole.as_ref().unwrap();
    assert_eq!((whole.width, whole.height), (2400, 1200));
    let before = place(&screen);
    scroll(&mut screen, 30.0, 0.0);
    assert!((place(&screen).x - before.x - 30.0).abs() < 0.01);
    screen.press(Button::Left);
    screen.move_to(area.center() + iced::Vector::new(-50.0, 0.0));
    screen.release(Button::Left);
    screen.move_to(area.center());
    assert!((place(&screen).x - before.x + 20.0).abs() < 0.01);
    screen.hold(Modifiers::CTRL);
    let width = place(&screen).width;
    scroll(&mut screen, 0.0, 60.0);
    assert!((place(&screen).width - width * quick_look::STEP).abs() < 1.0);
    screen.hold(Modifiers::empty());
    screen.key("0");
    assert_eq!(place(&screen).width, 1200.0);
    screen.key("1");
    assert_eq!(place(&screen).width, 2400.0);
    assert!(screen.shows("100 %"));
    screen.key("ctrl+minus");
    screen.key("ctrl+plus");
    assert!((place(&screen).width - 2400.0).abs() < 1.0);
    screen.click("100 %");
    assert_eq!(place(&screen).width, 1200.0);
    assert_eq!(shown(&screen), "a.png");
}

#[test]
fn text_can_be_scrolled_with_the_keyboard() {
    let mut screen = Screen::with(plain(), |home| {
        let lines: Vec<String> = (0..400).map(|line| format!("line {line}")).collect();
        write(home.join("long.txt"), lines.join("\n"));
        write(home.join("other.txt"), lines.join("\n"));
    });
    screen.click_file("long.txt");
    screen.key("shift+space");
    let top = |screen: &mut Screen| {
        let offsets = screen.find_all(|candidate| match candidate {
            Candidate::Scrollable {
                id: Some(id),
                translation,
                ..
            } if *id == ids::quick_look_content() => Some(translation.y),
            _ => None,
        });
        offsets[0]
    };
    let start = top(&mut screen);
    screen.key("pagedown");
    let page = top(&mut screen);
    assert!(page > start + 500.0, "{page}");
    screen.key("end");
    assert!(top(&mut screen) > page + 500.0);
    screen.key("home");
    assert_eq!(top(&mut screen), start);
    screen.key("end");
    screen.key("right");
    assert_eq!(shown(&screen), "other.txt");
    assert_eq!(top(&mut screen), start);
}

#[test]
fn it_follows_changes_of_the_file() {
    let mut screen = Screen::with(plain(), gallery);
    screen.click_file("c.txt");
    screen.key("shift+space");
    write(screen.path("c.txt"), "something longer than before\n");
    screen.command(Command::Reload);
    assert!(screen.shows_part("something longer"));
    std::fs::remove_file(screen.path("c.txt")).unwrap();
    screen.command(Command::Reload);
    assert!(screen.app.quick_look.is_none());
}

#[test]
fn broken_pictures_say_so() {
    let mut screen = Screen::with(plain(), |home| {
        write(home.join("broken.png"), b"\x89PNG\r\n\x1a\nrubbish");
    });
    screen.click_file("broken.png");
    screen.key("shift+space");
    assert!(screen.shows("The image could not be read."));
}

#[test]
fn nothing_below_reacts_while_it_is_open() {
    let mut screen = Screen::with(plain(), gallery);
    let other = screen.file_point("c.txt");
    screen.click_file("a.png");
    screen.key("shift+space");
    screen.click_at(other, Button::Left);
    screen.click_at(other, Button::Right);
    screen.key("delete");
    screen.write("c");
    assert_eq!(screen.selected(), ["a.png"]);
    assert!(screen.app.menu.is_none());
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.path("a.png").exists());
    screen.key("ctrl+w");
    screen.key("ctrl+t");
    assert_eq!(screen.app.tabs.len(), 1);
    assert_eq!(shown(&screen), "a.png");
}

#[test]
fn slow_files_show_that_they_are_loading() {
    let mut screen = Screen::with(plain(), gallery);
    screen.click_file("a.png");
    screen.app.command(Command::QuickLook);
    assert!(screen.app.tick_every().is_some());
    assert!(!screen.shows("Loading"));
    screen.app.now += Duration::from_secs(1);
    assert!(screen.shows("Loading"));
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn pictures() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pictures");
    for theme in ["dark", "light"] {
        let mut config = plain();
        config.appearance.theme = theme.into();
        let mut screen = Screen::with(config, |home| {
            gallery(home);
            sample(home);
            RgbImage::from_fn(1500, 1000, |x, y| Rgb([(x / 6) as u8, (y / 4) as u8, 140]))
                .save(home.join("a.png"))
                .unwrap();
        });
        screen.system_icons();
        for name in ["a.png", "c.txt", "d.bin", "Documents"] {
            screen.click_file(name);
            screen.key("shift+space");
            screen.move_to(Point::new(1.0, 1.0));
            screen.picture(folder.join(format!("large-{theme}-{name}.png")));
            screen.key("escape");
        }
    }
}
