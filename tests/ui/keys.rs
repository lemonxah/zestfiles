use crate::support::{Screen, plain, sample, write};
use iced::Rectangle;
use iced::keyboard::key::{Named, NativeCode, Physical};
use iced::keyboard::{self, Key, Location, Modifiers};
use iced::mouse::Button;
use iced_test::selector::Candidate;
use std::fs;
use zestfiles::app::dialog::{ChooseFor, Dialog, DialogMessage};
use zestfiles::app::effect::JobSpec;
use zestfiles::app::ids;
use zestfiles::app::message::{DropAction, Message};
use zestfiles_core::archive::Format;
use zestfiles_core::keymap::Command;

fn stop(screen: &mut Screen) -> Option<Rectangle> {
    let stops = screen.find_all(|candidate| match candidate {
        Candidate::Focusable {
            state,
            visible_bounds,
            ..
        } if state.is_focused() => Some(visible_bounds),
        _ => None,
    });
    assert!(stops.len() < 2, "{} controls have the focus", stops.len());
    stops
        .into_iter()
        .next()
        .map(|bounds| bounds.expect("the focused control is in sight"))
}

fn stop_text(screen: &mut Screen) -> Option<String> {
    let bounds = stop(screen)?;
    let words: Vec<String> = screen
        .texts()
        .into_iter()
        .filter(|(_, place)| bounds.expand(1.0).contains(place.center()))
        .map(|(text, _)| text)
        .collect();
    Some(words.join(" "))
}

fn round(screen: &mut Screen, key: &str) -> Vec<String> {
    let mut seen = Vec::new();
    let mut places = Vec::new();
    for _ in 0..200 {
        screen.key(key);
        let bounds = stop(screen).expect("a control with the focus");
        let text = stop_text(screen).unwrap();
        if places.first() == Some(&(bounds, text.clone())) {
            return seen;
        }
        places.push((bounds, text.clone()));
        seen.push(text);
    }
    panic!("{key} does not come round: {seen:?}");
}

fn reach(screen: &mut Screen, text: &str) {
    for _ in 0..200 {
        screen.key("tab");
        if stop_text(screen).as_deref() == Some(text) {
            return;
        }
    }
    panic!("tab does not reach {text}");
}

fn reach_id(screen: &mut Screen, id: iced::widget::Id) {
    for _ in 0..200 {
        screen.key("tab");
        let place = screen.bounds(id.clone());
        if stop(screen).is_some_and(|stop| place.contains(stop.center())) {
            return;
        }
    }
    panic!("tab does not reach {id:?}");
}

fn held(screen: &mut Screen, name: Named) {
    screen.interact(iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key: Key::Named(name),
        modified_key: Key::Named(name),
        physical_key: Physical::Unidentified(NativeCode::Unidentified),
        location: Location::Standard,
        modifiers: Modifiers::empty(),
        text: None,
        repeat: true,
    }));
}

fn copy_to_music(names: &[&str]) -> Screen {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        for name in ["alpha.txt", "beta.txt"] {
            write(home.join("Music").join(name), "old");
        }
    });
    let sources = names.iter().map(|name| screen.path(name)).collect();
    let folder = screen.path("Music");
    screen.app.start_job(JobSpec::Transfer {
        action: DropAction::Copy,
        sources,
        folder,
    });
    screen.send(Message::Nothing);
    screen
}

fn read(screen: &Screen, name: &str) -> String {
    fs::read_to_string(screen.path(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn has_ring(screen: &mut Screen, area: Rectangle) -> bool {
    let accent = screen.app.style.accent;
    let accented = |colour: iced::Color| {
        (colour.r - accent.r).abs() + (colour.g - accent.g).abs() + (colour.b - accent.b).abs()
            < 0.1
    };
    (1..=4).any(|line| {
        let above = Rectangle {
            x: (area.x + 8.0).round(),
            y: area.y.round() - line as f32,
            width: (area.width - 16.0).round(),
            height: 1.0,
        };
        screen.colours(above).into_iter().all(accented)
    })
}

#[test]
fn tab_goes_round_every_control_of_a_conflict() {
    let mut screen = copy_to_music(&["alpha.txt", "beta.txt"]);
    let forward = round(&mut screen, "tab");
    assert_eq!(
        forward,
        [
            "alpha (2).txt",
            "Do this for all",
            "Cancel",
            "Skip",
            "Replace",
            "Keep both"
        ]
    );
    let mut backward = round(&mut screen, "shift+tab");
    backward.rotate_left(1);
    backward.reverse();
    backward.rotate_left(5);
    let mut sorted = (forward, backward);
    sorted.0.sort();
    sorted.1.sort();
    assert_eq!(sorted.0, sorted.1);
}

#[test]
fn buttons_and_check_boxes_are_pressed_with_space_and_enter() {
    for key in ["space", "enter"] {
        let mut screen = copy_to_music(&["alpha.txt", "beta.txt"]);
        reach(&mut screen, "Do this for all");
        screen.key(key);
        assert_eq!(screen.app.dialogs.len(), 1);
        assert!(screen.shows("Replace older"));
        reach(&mut screen, "Replace older");
        reach(&mut screen, "Replace");
        screen.key(key);
        assert!(screen.app.dialogs.is_empty());
        assert_eq!(read(&screen, "Music/alpha.txt"), "alpha\n");
        assert_eq!(read(&screen, "Music/beta.txt"), "beta beta\n");
    }
}

#[test]
fn the_next_question_starts_without_the_focus_of_the_last_one() {
    let mut screen = copy_to_music(&["alpha.txt", "beta.txt"]);
    reach(&mut screen, "Replace");
    screen.key("enter");
    assert_eq!(read(&screen, "Music/alpha.txt"), "alpha\n");
    assert!(screen.shows("“beta.txt” already exists"));
    assert_eq!(stop(&mut screen), None);
    held(&mut screen, Named::Enter);
    assert_eq!(screen.app.dialogs.len(), 1);
    assert_eq!(read(&screen, "Music/beta.txt"), "old");
}

#[test]
fn arrow_keys_walk_the_buttons_of_a_dialog() {
    let mut screen = copy_to_music(&["alpha.txt", "beta.txt"]);
    reach(&mut screen, "Cancel");
    for (key, wanted) in [
        ("right", "Skip"),
        ("right", "Replace"),
        ("right", "Keep both"),
        ("right", "Keep both"),
        ("left", "Replace"),
        ("up", "Do this for all"),
        ("down", "Cancel"),
        ("end", "Keep both"),
    ] {
        screen.key(key);
        assert_eq!(stop_text(&mut screen).as_deref(), Some(wanted), "{key}");
    }
    assert_eq!(screen.app.dialogs.len(), 1);
}

#[test]
fn a_held_key_presses_a_button_once() {
    let mut screen = copy_to_music(&["alpha.txt", "beta.txt"]);
    reach(&mut screen, "Replace");
    held(&mut screen, Named::Enter);
    held(&mut screen, Named::Space);
    assert_eq!(read(&screen, "Music/alpha.txt"), "old");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Replace"));
}

#[test]
fn a_dangerous_button_never_has_the_first_focus() {
    for (key, wanted) in [("tab", "Cancel"), ("shift+tab", "Cancel")] {
        let mut screen = Screen::new();
        screen.select(&["alpha.txt"]);
        screen.key("shift+delete");
        assert_eq!(stop(&mut screen), None);
        screen.key(key);
        assert_eq!(stop_text(&mut screen).as_deref(), Some(wanted), "{key}");
        screen.key("enter");
        assert!(screen.app.dialogs.is_empty());
        assert!(screen.path("alpha.txt").exists());
    }
    let mut screen = copy_to_music(&["alpha.txt", "beta.txt"]);
    screen.click("Do this for all");
    screen.click_id(ids::dialog_part("name"));
    screen.key("ctrl+a");
    screen.write("a/b");
    screen.click("alpha.txt");
    assert_eq!(stop(&mut screen), None);
    screen.key("shift+tab");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Skip"));
}

#[test]
fn a_dangerous_button_is_reached_and_pressed() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("shift+delete");
    screen.key("tab");
    screen.key("tab");
    assert_ne!(stop_text(&mut screen).as_deref(), Some("Cancel"));
    screen.key("space");
    assert!(!screen.path("alpha.txt").exists());
}

#[test]
fn the_ring_shows_after_the_keyboard_and_not_after_a_click() {
    for theme in ["dark", "light"] {
        let mut config = plain();
        config.appearance.theme = theme.into();
        let mut screen = Screen::with(config, |home| {
            sample(home);
            write(home.join("Music/alpha.txt"), "old");
            write(home.join("Music/beta.txt"), "old");
        });
        let sources = vec![screen.path("alpha.txt"), screen.path("beta.txt")];
        let folder = screen.path("Music");
        screen.app.start_job(JobSpec::Transfer {
            action: DropAction::Copy,
            sources,
            folder,
        });
        screen.send(Message::Nothing);
        for name in ["Do this for all", "Skip", "Keep both"] {
            reach(&mut screen, name);
            let area = stop(&mut screen).unwrap();
            assert!(has_ring(&mut screen, area), "{theme} {name}");
            screen.move_to(area.center());
            screen.press(Button::Left);
            assert_eq!(stop(&mut screen), None);
            assert!(!has_ring(&mut screen, area), "{theme} {name}");
            screen.move_to(iced::Point::new(1.0, 1.0));
            screen.release(Button::Left);
            assert_eq!(screen.app.dialogs.len(), 1);
        }
    }
}

#[test]
fn enter_still_answers_a_dialog_without_a_focused_button() {
    let mut screen = copy_to_music(&["alpha.txt", "beta.txt"]);
    screen.click("Do this for all");
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.path("Music/alpha (2).txt").exists());
    assert!(screen.path("Music/beta (2).txt").exists());
}

#[test]
fn a_failure_is_answered_by_key() {
    let mut screen = Screen::new();
    let sources = vec![screen.path("gone.txt")];
    let folder = screen.path("Music");
    screen.app.start_job(JobSpec::Transfer {
        action: DropAction::Copy,
        sources,
        folder,
    });
    screen.send(Message::Nothing);
    assert_eq!(
        round(&mut screen, "tab"),
        ["Stop", "Retry", "Skip all", "Skip"]
    );
    write(screen.path("gone.txt"), "back");
    reach(&mut screen, "Retry");
    screen.key("space");
    assert_eq!(read(&screen, "Music/gone.txt"), "back");
}

fn compress() -> Screen {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.command(Command::Compress);
    screen
}

fn format(screen: &Screen) -> Format {
    match screen.app.dialogs.last() {
        Some(Dialog::Compress(compress)) => compress.format,
        other => panic!("not the compress dialog: {other:?}"),
    }
}

#[test]
fn a_pick_list_changes_with_the_arrow_keys() {
    let mut screen = compress();
    let formats = Format::creatable();
    let start = formats
        .iter()
        .position(|known| *known == format(&screen))
        .unwrap();
    assert_eq!(start, 0);
    reach(&mut screen, ".zip");
    screen.key("up");
    assert_eq!(format(&screen), formats[0]);
    screen.key("down");
    assert_eq!(format(&screen), formats[1]);
    screen.key("end");
    assert_eq!(format(&screen), *formats.last().unwrap());
    screen.key("down");
    assert_eq!(format(&screen), *formats.last().unwrap());
    screen.key("home");
    assert_eq!(format(&screen), formats[0]);
}

#[test]
fn an_open_pick_list_follows_the_keys() {
    let mut screen = compress();
    let formats = Format::creatable();
    reach(&mut screen, ".zip");
    screen.key("space");
    screen.key("down");
    screen.key("down");
    assert_eq!(format(&screen), formats[0]);
    screen.key("escape");
    assert_eq!(format(&screen), formats[0]);
    assert_eq!(screen.app.dialogs.len(), 1);
    screen.key("enter");
    screen.key("down");
    screen.key("down");
    screen.key("enter");
    assert_eq!(format(&screen), formats[2]);
    assert_eq!(screen.app.dialogs.len(), 1);
    screen.key("space");
    screen.key("down");
    screen.key("tab");
    assert_eq!(format(&screen), formats[2]);
    assert!(stop(&mut screen).is_some());
    screen.key("escape");
    assert!(screen.app.dialogs.is_empty());
}

#[test]
fn a_slider_moves_with_the_arrow_keys() {
    let mut screen = compress();
    let level = |screen: &Screen| match screen.app.dialogs.last() {
        Some(Dialog::Compress(compress)) => compress.level,
        other => panic!("not the compress dialog: {other:?}"),
    };
    let before = level(&screen);
    reach(&mut screen, ".zip");
    screen.key("tab");
    screen.key("right");
    assert_eq!(level(&screen), before + 1);
    screen.key("down");
    screen.key("left");
    assert_eq!(level(&screen), before - 1);
    screen.key("end");
    assert_eq!(level(&screen), 9);
    screen.key("right");
    assert_eq!(level(&screen), 9);
    screen.key("home");
    assert_eq!(level(&screen), 1);
}

#[test]
fn enter_in_a_field_still_confirms() {
    let mut screen = compress();
    assert!(screen.has_focus(&ids::dialog()));
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.path("alpha.zip").exists());
}

#[test]
fn every_dialog_with_choices_is_passed_by_tab() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("f2");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::BulkRename(_))
    ));
    let stops = round(&mut screen, "tab");
    assert!(stops.iter().any(|stop| stop == "Cancel"), "{stops:?}");
    assert!(stops.len() > 5, "{stops:?}");
    screen.key("escape");

    screen.command(Command::ConnectServer);
    let stops = round(&mut screen, "tab");
    assert!(
        stops.iter().any(|stop| stop == "Remember this server"),
        "{stops:?}"
    );
    assert!(stops.iter().any(|stop| stop == "Cancel"), "{stops:?}");
    screen.key("escape");

    screen.select(&["alpha.txt"]);
    screen.key("alt+enter");
    let stops = round(&mut screen, "tab");
    for title in ["General", "Permissions", "Checksums"] {
        assert!(stops.iter().any(|stop| stop == title), "{stops:?}");
    }
    reach(&mut screen, "Permissions");
    screen.key("space");
    assert!(round(&mut screen, "tab").len() > 12);
    let bit = ids::setting("mode:0002");
    let before = match screen.app.dialogs.last() {
        Some(Dialog::Properties(properties)) => properties.has(0o2),
        other => panic!("{other:?}"),
    };
    reach_id(&mut screen, bit);
    screen.key("space");
    match screen.app.dialogs.last() {
        Some(Dialog::Properties(properties)) => {
            assert_eq!(properties.has(0o2), before.map(|on| !on));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn preferences_are_set_by_key() {
    let mut screen = Screen::new();
    screen.key("ctrl+,");
    reach_id(&mut screen, ids::setting("open:Appearance"));
    screen.key("down");
    screen.key("enter");
    let title = |screen: &Screen| match screen.app.dialogs.last() {
        Some(Dialog::Preferences(preferences)) => preferences.page.title(),
        other => panic!("{other:?}"),
    };
    assert_eq!(title(&screen), "View");
    screen.key("tab");
    let below = stop(&mut screen).unwrap();
    assert!(below.x > screen.bounds(ids::setting("pages")).x + 100.0);
    screen.key("shift+tab");
    screen.key("home");
    screen.key("space");
    assert_eq!(title(&screen), "Appearance");
    let before = screen.app.config.appearance.compact_rows;
    reach_id(&mut screen, ids::setting("appearance.compact-rows"));
    screen.key("space");
    assert_eq!(screen.app.config.appearance.compact_rows, !before);
    screen.key("enter");
    assert_eq!(screen.app.config.appearance.compact_rows, before);
}

#[test]
fn a_shortcut_is_recorded_by_key() {
    let mut screen = Screen::new();
    screen.key("f1");
    screen.click_id(ids::setting("filter"));
    screen.write("new tab");
    reach_id(&mut screen, ids::setting("keys.new-tab:keys"));
    screen.key("enter");
    held(&mut screen, Named::Enter);
    assert!(screen.shows("Press the new shortcut"));
    screen.key("ctrl+space");
    assert_eq!(
        screen.app.config.keys.get("new-tab").map(Vec::as_slice),
        Some(["Ctrl+Space".to_string()].as_slice())
    );
}

#[test]
fn the_folder_chooser_is_walked_by_key() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("Music/Jazz/one.txt"), "");
        write(home.join("Music/Rock/two.txt"), "");
    });
    screen
        .app
        .choose_folder(ChooseFor::Extract(vec![screen.path("a.zip")]));
    screen.send(Message::Nothing);
    let folder = |screen: &Screen| match screen.app.dialogs.last() {
        Some(Dialog::Choose(choose)) => choose.folder.clone(),
        other => panic!("{other:?}"),
    };
    let stops = round(&mut screen, "tab").len();
    assert!(stops < 9, "the lists are one stop each, not {stops}");
    reach(&mut screen, "Documents");
    screen.key("down");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Music"));
    screen.key("enter");
    assert_eq!(folder(&screen), screen.path("Music"));
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Jazz"));
    screen.key("down");
    screen.key("down");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Rock"));
    screen.key("up");
    screen.key("space");
    assert_eq!(folder(&screen), screen.path("Music/Jazz"));
    screen.send(Message::Dialog(DialogMessage::Close));
    assert!(screen.app.dialogs.is_empty());
}
