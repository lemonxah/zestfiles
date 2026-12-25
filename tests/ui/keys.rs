use crate::support::{Screen, plain, sample, write};
use iced::Rectangle;
use iced::keyboard::key::{Code, Named, NativeCode, Physical};
use iced::keyboard::{self, Key, Location, Modifiers};
use iced::mouse::Button;
use iced_test::selector::Candidate;
use std::fs;
use std::path::{Path, PathBuf};
use zestfiles::app::ToastKind;
use zestfiles::app::dialog::{ChooseFor, Dialog, DialogMessage};
use zestfiles::app::effect::{Effect, JobSpec};
use zestfiles::app::ids;
use zestfiles::app::menu::MenuEntry;
use zestfiles::app::message::{DropAction, Loaded, Message, SidebarMessage};
use zestfiles::ui::focus::Part;
use zestfiles::ui::statusbar;
use zestfiles_core::archive::Format;
use zestfiles_core::config::{Section, ViewMode};
use zestfiles_core::devices::{Device, DeviceKind};
use zestfiles_core::keymap::Command;

pub fn stop(screen: &mut Screen) -> Option<Rectangle> {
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

pub fn stop_text(screen: &mut Screen) -> Option<String> {
    let bounds = stop(screen)?;
    let around = bounds.expand(1.0);
    let words: Vec<String> = screen
        .texts()
        .into_iter()
        .filter(|(_, place)| {
            around.contains(place.center())
                && place.x >= around.x
                && place.x + place.width <= around.x + around.width
        })
        .map(|(text, _)| text)
        .collect();
    Some(words.join(" "))
}

pub fn round(screen: &mut Screen, key: &str) -> Vec<String> {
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

pub fn reach(screen: &mut Screen, text: &str) {
    for _ in 0..200 {
        screen.key("tab");
        if stop_text(screen).as_deref() == Some(text) {
            return;
        }
    }
    panic!("tab does not reach {text}");
}

pub fn reach_id(screen: &mut Screen, id: iced::widget::Id) {
    for _ in 0..200 {
        screen.key("tab");
        let place = screen.bounds(id.clone());
        if stop(screen).is_some_and(|stop| place.contains(stop.center())) {
            return;
        }
    }
    panic!("tab does not reach {id:?}");
}

pub fn held(screen: &mut Screen, name: Named) {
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

fn press_on_layout(screen: &mut Screen, code: Code, symbols: [&str; 2], modifiers: Modifiers) {
    let [key, modified] = symbols.map(|symbol| Key::Character(symbol.into()));
    screen.interact(iced::Event::Keyboard(keyboard::Event::KeyPressed {
        key,
        modified_key: modified,
        physical_key: Physical::Code(code),
        location: Location::Standard,
        modifiers,
        text: (modifiers - Modifiers::SHIFT)
            .is_empty()
            .then(|| symbols[1].into()),
        repeat: false,
    }));
}

#[test]
fn shortcuts_work_on_other_layouts() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("река.txt"), "x");
    });
    press_on_layout(&mut screen, Code::KeyH, ["р", "р"], Modifiers::CTRL);
    assert!(screen.app.config.view.show_hidden);
    press_on_layout(&mut screen, Code::KeyH, ["р", "р"], Modifiers::empty());
    assert_eq!(screen.selected(), ["река.txt"]);
    let both = Modifiers::CTRL | Modifiers::SHIFT;
    press_on_layout(&mut screen, Code::KeyT, ["е", "Е"], Modifiers::CTRL);
    assert_eq!(screen.app.tabs.len(), 2);
    screen.command(Command::CloseTab);
    press_on_layout(&mut screen, Code::KeyT, ["е", "Е"], both);
    assert_eq!(screen.app.tabs.len(), 2);

    press_on_layout(&mut screen, Code::Digit3, ["\"", "3"], both);
    assert_eq!(screen.app.pane().mode, ViewMode::Details);
    press_on_layout(&mut screen, Code::Digit1, ["&", "1"], both);
    assert_eq!(screen.app.pane().mode, ViewMode::Icons);
    let zoom = screen.app.pane().zoom;
    press_on_layout(&mut screen, Code::Digit6, ["-", "-"], Modifiers::CTRL);
    assert!(screen.app.pane().zoom < zoom);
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

pub fn drive(name: &str, mount: Option<PathBuf>, ejectable: bool) -> Device {
    Device {
        node: PathBuf::from("/dev").join(name),
        parent: None,
        uuid: String::new(),
        label: name.into(),
        file_system: "ext4".into(),
        size: 1_000_000,
        mount,
        kind: DeviceKind::Removable,
        ejectable,
        locked: false,
        system: false,
    }
}

fn with_sections(sections: &[Section]) -> Screen {
    let mut config = plain();
    config.interface.sections = sections.to_vec();
    let mut screen = Screen::with(config, sample);
    let music = screen.path("Music");
    screen.send(Message::Loaded(Loaded::Devices(vec![
        (drive("loose", None, false), None),
        (drive("stick", Some(music), true), None),
    ])));
    screen
}

pub fn focused_in(screen: &mut Screen, part: Part) -> bool {
    let area = screen.bounds(part.id());
    stop(screen).is_some_and(|stop| area.contains(stop.center()))
}

pub fn enter(screen: &mut Screen, part: Part) {
    for _ in 0..Part::ALL.len() {
        screen.key("f8");
        if focused_in(screen, part) && innermost(screen, part) {
            return;
        }
    }
    panic!("F8 does not reach {part:?}");
}

fn innermost(screen: &mut Screen, part: Part) -> bool {
    part != Part::Toolbar || !focused_in(screen, Part::Path)
}

pub fn walk(screen: &mut Screen, key: &str, text: &str) {
    for _ in 0..60 {
        if stop_text(screen).is_some_and(|shown| shown.contains(text)) {
            return;
        }
        screen.key(key);
    }
    panic!("{key} does not reach {text}");
}

pub fn labels(screen: &Screen) -> Vec<String> {
    let Some(menu) = &screen.app.menu else {
        return Vec::new();
    };
    menu.entries
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect()
}

pub fn shown_folder(screen: &Screen) -> PathBuf {
    screen.app.pane().folder().unwrap().to_path_buf()
}

#[test]
fn f8_goes_round_the_areas_of_the_window() {
    let mut screen = Screen::new();
    screen.command(Command::NewTab);
    screen.command(Command::Filter);
    screen.write("a");
    screen.app.toast(ToastKind::Info, "Hello");
    screen.send(Message::Nothing);
    screen.command(Command::PreviousArea);
    let mut order = vec![
        Part::Sidebar,
        Part::Toolbar,
        Part::Path,
        Part::Tabs,
        Part::Search,
        Part::Status,
        Part::Notices,
    ];
    screen.key("escape");
    assert_eq!(stop(&mut screen), None);
    for part in &order {
        screen.key("f8");
        assert!(focused_in(&mut screen, *part), "{part:?}");
        assert!(innermost(&mut screen, *part), "{part:?}");
    }
    screen.key("f8");
    assert_eq!(stop(&mut screen), None);
    order.reverse();
    for part in &order {
        screen.key("shift+f8");
        assert!(focused_in(&mut screen, *part), "{part:?}");
    }
    screen.key("shift+f8");
    assert_eq!(stop(&mut screen), None);
}

#[test]
fn the_status_bar_is_used_by_key() {
    let mut screen = Screen::new();
    screen.command(Command::ToggleHidden);
    let zoom = screen.app.pane().zoom;
    enter(&mut screen, Part::Status);
    let slider = screen.bounds(statusbar::zoom_id());
    let at = |screen: &mut Screen| stop(screen).unwrap().center();
    for _ in 0..3 {
        if slider.contains(at(&mut screen)) {
            break;
        }
        screen.key("tab");
    }
    assert!(slider.contains(at(&mut screen)));
    screen.key("right");
    let larger = screen.app.pane().zoom;
    assert!(larger > zoom);
    screen.key("left");
    assert_eq!(screen.app.pane().zoom, zoom);
    screen.key("tab");
    let space = screen.bounds(statusbar::space_id());
    assert!(space.contains(at(&mut screen)));
    screen.key("tab");
    let hidden = screen.bounds(statusbar::hidden_id());
    assert!(hidden.contains(at(&mut screen)));
    screen.key("enter");
    assert!(!screen.app.config.view.show_hidden);
    screen.settle();
    assert!(!screen.is_shown(&statusbar::hidden_id()));

    screen.key("escape");
    screen.command(Command::ToggleStatusBar);
    for _ in 0..Part::ALL.len() {
        screen.key("f8");
        assert!(!stop(&mut screen).is_some_and(|stop| slider.contains(stop.center())));
    }
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn pictures_of_the_ring_in_the_status_bar() {
    let mut screen = Screen::new();
    screen.command(Command::ToggleHidden);
    enter(&mut screen, Part::Status);
    screen.picture("target/pictures/status-ring-mark.png");
    screen.key("tab");
    screen.picture("target/pictures/status-ring-zoom.png");
}

#[test]
fn the_panels_change_their_width_by_key() {
    let mut screen = Screen::new();
    screen.resize(1400.0, 800.0);
    let widths = |screen: &Screen| {
        let interface = &screen.app.config.interface;
        (interface.sidebar_width, interface.preview_width)
    };
    let (sidebar, preview) = widths(&screen);
    screen.key("ctrl+alt+shift+left");
    assert_eq!(widths(&screen), (sidebar, preview));
    screen.command(Command::TogglePreview);
    screen.key("alt+shift+right");
    assert_eq!(widths(&screen), (sidebar + 20.0, preview));
    screen.key("ctrl+alt+shift+left");
    assert_eq!(widths(&screen), (sidebar + 20.0, preview + 20.0));
    screen.key("f8");
    screen.key("alt+shift+left");
    screen.key("ctrl+alt+shift+right");
    assert_eq!(widths(&screen), (sidebar, preview));
    let saved = screen
        .performed
        .iter()
        .rev()
        .find_map(|effect| match effect {
            Effect::SaveConfig(edited) => Some(edited.config.interface.preview_width),
            _ => None,
        });
    assert_eq!(saved, Some(preview));
    for _ in 0..40 {
        screen.key("alt+shift+left");
        screen.key("ctrl+alt+shift+right");
    }
    assert_eq!(widths(&screen), (120.0, 180.0));
    screen.command(Command::ToggleSidebar);
    screen.key("alt+shift+right");
    assert_eq!(widths(&screen), (120.0, 180.0));
}

#[test]
fn a_hidden_area_is_left_out() {
    let mut screen = Screen::new();
    screen.key("f9");
    screen.key("f8");
    assert!(focused_in(&mut screen, Part::Toolbar));
    screen.key("shift+f8");
    assert_eq!(stop(&mut screen), None);
}

#[test]
fn the_sidebar_is_walked_and_opened_by_key() {
    let mut screen = Screen::new();
    screen.key("f8");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Home"));
    screen.key("up");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Places"));
    screen.key("up");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Places"));
    walk(&mut screen, "down", "File system");
    screen.key("enter");
    assert_eq!(shown_folder(&screen), Path::new("/"));
    assert_eq!(stop(&mut screen), None);
}

#[test]
fn a_sidebar_place_opens_in_a_tab_by_key() {
    let mut screen = Screen::new();
    screen.key("f8");
    walk(&mut screen, "down", "File system");
    screen.key("ctrl+enter");
    assert_eq!(screen.app.tabs.len(), 2);
    assert_eq!(shown_folder(&screen), Path::new("/"));
}

#[test]
fn keys_for_files_do_nothing_in_the_sidebar() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("f8");
    for key in [
        "delete",
        "shift+delete",
        "f2",
        "ctrl+x",
        "ctrl+c",
        "alt+enter",
    ] {
        screen.key(key);
        assert!(screen.app.dialogs.is_empty(), "{key}");
        assert!(screen.app.clipboard.is_none(), "{key}");
        assert!(screen.app.pane().rename.is_none(), "{key}");
    }
    screen.write("b");
    assert!(screen.path("alpha.txt").exists());
    assert_eq!(screen.selected(), ["alpha.txt"]);
    screen.key("escape");
    assert_eq!(stop(&mut screen), None);
    assert_eq!(screen.selected(), ["alpha.txt"]);
    screen.key("right");
    assert_ne!(screen.selected(), ["alpha.txt"]);
}

#[test]
fn a_click_on_the_files_takes_the_focus_from_the_sidebar() {
    let mut screen = Screen::new();
    screen.key("f8");
    assert!(stop(&mut screen).is_some());
    screen.click_file("beta.txt");
    assert_eq!(stop(&mut screen), None);
    assert_eq!(screen.selected(), ["beta.txt"]);
}

#[test]
fn the_menu_of_a_sidebar_row_opens_below_it() {
    let mut screen = Screen::with(plain(), sample);
    screen.resize(700.0, 260.0);
    screen.key("f8");
    screen.key("end");
    let row = stop(&mut screen).unwrap();
    let title = stop_text(&mut screen).unwrap();
    screen.key("menu");
    let menu = screen.app.menu.as_ref().expect("a menu");
    assert!(
        row.x < menu.position.x && menu.position.x < row.x + row.width,
        "{title}"
    );
    assert!(
        (menu.position.y - row.y - row.height).abs() < 2.0,
        "{title}"
    );
    screen.key("escape");
    assert!(screen.app.menu.is_none());
    assert_eq!(stop_text(&mut screen), Some(title));
}

#[test]
fn a_bookmark_is_renamed_by_key() {
    let mut screen = with_sections(&[Section::Bookmarks]);
    let folder = screen.path("Music");
    screen.send(Message::Sidebar(SidebarMessage::AddBookmark(folder)));
    screen.key("f8");
    walk(&mut screen, "down", "Music");
    screen.key("menu");
    assert!(labels(&screen).contains(&"Remove bookmark".to_string()));
    screen.key("escape");
    screen.key("f2");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::BookmarkName { .. })
    ));
}

#[test]
fn drives_are_mounted_and_ejected_by_key() {
    let mut screen = with_sections(&[Section::Devices]);
    screen.key("f8");
    walk(&mut screen, "down", "loose");
    screen.key("ctrl+m");
    assert!(
        screen.did(|effect| matches!(effect, Effect::Mount(device, _) if device.label == "loose"))
    );
    walk(&mut screen, "down", "stick");
    screen.key("ctrl+m");
    assert!(
        screen.did(|effect| matches!(effect, Effect::Eject(device) if device.label == "stick"))
    );
    let count = screen.performed.len();
    screen.key("ctrl+m");
    assert!(
        !screen.performed[count..]
            .iter()
            .any(|effect| matches!(effect, Effect::Eject(_))),
        "a drive that is being ejected is ejected again"
    );
}

#[test]
fn the_drive_of_the_shown_folder_is_ejected_by_key() {
    let mut screen = with_sections(&[Section::Devices]);
    screen.key("ctrl+m");
    assert_eq!(screen.toasts().len(), 1);
    assert!(!screen.did(|effect| matches!(effect, Effect::Eject(_) | Effect::Unmount(_))));
    screen.go(screen.path("Music"));
    screen.key("ctrl+m");
    assert!(
        screen.did(|effect| matches!(effect, Effect::Eject(device) if device.label == "stick"))
    );
}

#[test]
fn tree_folders_open_and_close_with_right_and_left() {
    let mut config = plain();
    config.interface.tree = true;
    let mut screen = Screen::with(config, |home| {
        sample(home);
        write(home.join("Music/Jazz/one.txt"), "");
    });
    screen.key("f8");
    let home = screen.home();
    if !screen.app.sidebar.tree_open.contains(&home) {
        screen.key("right");
    }
    assert!(screen.app.sidebar.tree_open.contains(&home));
    walk(&mut screen, "down", "Music");
    let music = screen.path("Music");
    screen.key("right");
    assert!(screen.app.sidebar.tree_open.contains(&music));
    screen.key("down");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Jazz"));
    screen.key("up");
    screen.key("left");
    assert!(!screen.app.sidebar.tree_open.contains(&music));
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Music"));
}

#[test]
fn a_section_folds_with_left_and_right() {
    let mut screen = Screen::new();
    screen.key("f8");
    screen.key("up");
    screen.key("left");
    assert!(screen.app.sidebar.collapsed.contains(&Section::Places));
    screen.key("left");
    assert!(screen.app.sidebar.collapsed.contains(&Section::Places));
    screen.key("right");
    assert!(!screen.app.sidebar.collapsed.contains(&Section::Places));
}

#[test]
fn the_toolbar_is_used_by_key() {
    let mut screen = Screen::new();
    screen.go(screen.path("Documents"));
    enter(&mut screen, Part::Toolbar);
    let back = screen.bounds(ids::tool(Command::Back));
    assert!(back.contains(stop(&mut screen).unwrap().center()));
    screen.key("space");
    assert_eq!(shown_folder(&screen), screen.home());
    screen.key("right");
    screen.key("enter");
    assert_eq!(shown_folder(&screen), screen.path("Documents"));
    screen.key("end");
    let menu = screen.bounds(ids::main_menu());
    assert!(menu.contains(stop(&mut screen).unwrap().center()));
    screen.key("enter");
    let at = screen.app.menu.as_ref().expect("the main menu").position;
    assert!(at.y > menu.y + menu.height && at.x < menu.x + menu.width);
    screen.key("down");
    screen.key("escape");
    assert!(screen.app.menu.is_none());
    assert!(menu.contains(stop(&mut screen).unwrap().center()));
}

#[test]
fn undo_works_from_a_toolbar_button() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.command(Command::Duplicate);
    let copies = screen.names().len();
    enter(&mut screen, Part::Toolbar);
    screen.key("ctrl+z");
    assert_eq!(screen.names().len(), copies - 1);
}

#[test]
fn a_folder_of_the_path_is_opened_by_key() {
    let mut screen = Screen::with(plain(), |home| {
        write(home.join("one/two/file.txt"), "");
    });
    screen.go(screen.path("one/two"));
    enter(&mut screen, Part::Path);
    assert_eq!(stop_text(&mut screen).as_deref(), Some("two"));
    screen.key("menu");
    assert!(labels(&screen).contains(&"Open in new tab".to_string()));
    screen.key("escape");
    screen.key("left");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("one"));
    screen.key("enter");
    assert_eq!(shown_folder(&screen), screen.path("one"));
    assert_eq!(stop(&mut screen), None);
}

#[test]
fn tabs_are_picked_and_closed_by_key() {
    let mut screen = Screen::new();
    screen.go(screen.path("Documents"));
    screen.command(Command::NewTab);
    screen.go(screen.path("Music"));
    enter(&mut screen, Part::Tabs);
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Music"));
    screen.key("left");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Documents"));
    screen.key("menu");
    assert!(labels(&screen).contains(&"Close other tabs".to_string()));
    screen.key("escape");
    screen.key("enter");
    assert_eq!(screen.app.active, 0);
    assert_eq!(stop(&mut screen), None);
    enter(&mut screen, Part::Tabs);
    screen.key("right");
    screen.key("ctrl+w");
    assert_eq!(screen.app.tabs.len(), 1);
    assert_eq!(shown_folder(&screen), screen.path("Documents"));
}

fn in_view(mode: ViewMode) -> Screen {
    let mut config = plain();
    config.view.mode = mode;
    let mut screen = Screen::with(config, |home| {
        for name in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"] {
            write(home.join(name), name);
        }
    });
    assert_eq!(screen.app.pane().mode, mode);
    screen.move_to(iced::Point::new(2.0, 2.0));
    screen
}

fn cursor_name(screen: &Screen) -> Option<String> {
    let path = screen.app.pane().selection.cursor()?;
    Some(path.file_name()?.to_string_lossy().into_owned())
}

fn has_edge(screen: &mut Screen, name: &str) -> bool {
    let accent = screen.app.style.accent;
    let pane = screen.app.pane();
    let index = pane.index_of(&screen.path(name)).unwrap();
    let cell = pane.geometry(&screen.app.config).rect(index).unwrap();
    let left = Rectangle {
        x: (pane.origin.x + cell.x).round(),
        y: (pane.origin.y + cell.center_y() - pane.offset).round(),
        width: 5.0,
        height: 1.0,
    };
    screen.colours(left).into_iter().any(|seen| {
        (seen.r - accent.r).abs() + (seen.g - accent.g).abs() + (seen.b - accent.b).abs() < 0.1
    })
}

#[test]
fn the_cursor_moves_with_ctrl_and_the_selection_stays() {
    for (mode, next) in [
        (ViewMode::Icons, "ctrl+right"),
        (ViewMode::Compact, "ctrl+right"),
        (ViewMode::Details, "ctrl+down"),
    ] {
        let mut screen = in_view(mode);
        screen.select(&["a.txt"]);
        for _ in 0..2 {
            screen.key(next);
        }
        assert_eq!(screen.selected(), ["a.txt"], "{mode:?}");
        assert_eq!(cursor_name(&screen).as_deref(), Some("c.txt"), "{mode:?}");
        screen.key("ctrl+space");
        assert_eq!(screen.selected(), ["a.txt", "c.txt"], "{mode:?}");
        screen.key("ctrl+end");
        assert_eq!(screen.selected(), ["a.txt", "c.txt"], "{mode:?}");
        assert_eq!(cursor_name(&screen).as_deref(), Some("e.txt"), "{mode:?}");
        screen.key("ctrl+space");
        screen.key("ctrl+space");
        assert_eq!(screen.selected(), ["a.txt", "c.txt"], "{mode:?}");
        screen.key("ctrl+home");
        screen.key("ctrl+space");
        assert_eq!(screen.selected(), ["c.txt"], "{mode:?}");
        screen.key(next.trim_start_matches("ctrl+"));
        assert_eq!(screen.selected(), ["b.txt"], "{mode:?}");
    }
}

#[test]
fn the_cursor_is_seen_on_plain_and_selected_items() {
    for mode in [ViewMode::Icons, ViewMode::Compact, ViewMode::Details] {
        let mut screen = in_view(mode);
        screen.select(&["a.txt", "b.txt"]);
        screen.key("ctrl+end");
        assert!(has_edge(&mut screen, "e.txt"), "{mode:?}");
        assert!(!has_edge(&mut screen, "a.txt"), "{mode:?}");
        screen.key("ctrl+home");
        assert!(has_edge(&mut screen, "a.txt"), "{mode:?}");
        assert!(!has_edge(&mut screen, "b.txt"), "{mode:?}");
        screen.select(&["a.txt"]);
        assert!(!has_edge(&mut screen, "a.txt"), "{mode:?}");
    }
}

#[test]
fn the_view_follows_the_cursor() {
    let mut config = plain();
    config.view.mode = ViewMode::Details;
    let mut screen = Screen::with(config, |home| {
        for index in 0..200 {
            write(home.join(format!("{index:03}.txt")), "");
        }
    });
    screen.select(&["000.txt"]);
    screen.key("ctrl+end");
    assert!(screen.app.pane().offset > 1000.0);
    assert_eq!(screen.selected(), ["000.txt"]);
    assert!(screen.shows("199.txt"));
}

#[test]
fn down_and_enter_go_from_the_filter_to_the_files() {
    for key in ["down", "enter"] {
        let mut screen = Screen::new();
        screen.key("ctrl+i");
        screen.write("a.txt");
        let id = ids::filter(screen.app.pane().id);
        assert!(screen.has_focus(&id), "{key}");
        assert_eq!(screen.names(), ["alpha.txt", "beta.txt"], "{key}");
        assert!(screen.selected().is_empty(), "{key}");
        screen.key(key);
        assert_eq!(stop(&mut screen), None, "{key}");
        assert_eq!(screen.selected(), ["alpha.txt"], "{key}");
        assert_eq!(screen.names(), ["alpha.txt", "beta.txt"], "{key}");
        assert!(!screen.did(|effect| matches!(effect, Effect::Open { .. })));
        screen.key("ctrl+a");
        assert_eq!(screen.selected(), ["alpha.txt", "beta.txt"], "{key}");
        screen.key("ctrl+i");
        assert!(screen.has_focus(&id), "{key}");
        assert_eq!(screen.app.pane().filter.as_deref(), Some("a.txt"), "{key}");
        screen.key("ctrl+a");
        screen.write("alp");
        assert_eq!(screen.app.pane().filter.as_deref(), Some("alp"), "{key}");
        screen.key("down");
        screen.key("escape");
        assert_eq!(screen.app.pane().filter, None, "{key}");
    }
}

#[test]
fn ctrl_a_in_the_filter_leaves_the_files_alone() {
    let mut screen = Screen::new();
    screen.key("ctrl+i");
    screen.key("ctrl+a");
    assert!(screen.selected().is_empty());
    screen.write("a.txt");
    screen.key("ctrl+a");
    assert!(screen.selected().is_empty());
}

#[test]
fn the_selection_stays_when_the_filter_is_left() {
    let mut screen = Screen::new();
    screen.select(&["beta.txt"]);
    screen.key("ctrl+i");
    screen.write("a.txt");
    screen.key("down");
    assert_eq!(screen.selected(), ["beta.txt"]);
}

#[test]
fn down_goes_from_the_search_to_its_results() {
    let mut screen = Screen::new();
    screen.key("ctrl+f");
    screen.write("alpha");
    screen.wait("a result", |app| !app.pane().is_empty());
    screen.key("down");
    assert_eq!(stop(&mut screen), None);
    assert_eq!(screen.selected(), ["alpha.txt"]);
    assert!(screen.app.pane().search.is_some());
}

#[test]
fn the_buttons_of_the_filter_are_reached_with_tab() {
    let mut screen = Screen::new();
    screen.key("ctrl+i");
    screen.key("tab");
    let close = screen.bounds(ids::close_filter(screen.app.pane().id));
    assert!(close.contains(stop(&mut screen).unwrap().center()));
    screen.key("enter");
    assert_eq!(screen.app.pane().filter, None);
}

pub fn renamed(screen: &Screen) -> Option<String> {
    let rename = screen.app.pane().rename.as_ref()?;
    Some(rename.path.file_name()?.to_string_lossy().into_owned())
}

#[test]
fn tab_renames_the_next_file_and_the_order_stays() {
    for mode in [ViewMode::Icons, ViewMode::Compact, ViewMode::Details] {
        let mut screen = in_view(mode);
        let id = ids::rename(screen.app.pane().id);
        screen.select(&["b.txt"]);
        screen.key("f2");
        screen.write("y");
        screen.key("tab");
        assert_eq!(renamed(&screen).as_deref(), Some("c.txt"), "{mode:?}");
        assert!(screen.has_focus(&id), "{mode:?}");
        assert!(screen.path("y.txt").exists());
        let still = ["a.txt", "y.txt", "c.txt", "d.txt", "e.txt"];
        assert_eq!(screen.names(), still, "{mode:?}");
        screen.command(Command::Reload);
        assert_eq!(screen.names(), still, "{mode:?}");
        screen.write("x");
        screen.key("tab");
        screen.key("tab");
        assert_eq!(renamed(&screen).as_deref(), Some("e.txt"), "{mode:?}");
        assert!(screen.path("d.txt").exists());
        screen.write("0");
        screen.key("enter");
        assert_eq!(renamed(&screen), None);
        let sorted = ["0.txt", "a.txt", "d.txt", "x.txt", "y.txt"];
        assert_eq!(screen.names(), sorted, "{mode:?}");
        assert_eq!(screen.selected(), ["0.txt"], "{mode:?}");
    }
}

#[test]
fn shift_tab_renames_the_file_before() {
    let mut screen = in_view(ViewMode::Details);
    screen.select(&["b.txt"]);
    screen.key("f2");
    screen.write("z");
    screen.key("shift+tab");
    assert_eq!(renamed(&screen).as_deref(), Some("a.txt"));
    screen.key("tab");
    assert_eq!(renamed(&screen).as_deref(), Some("z.txt"));
    assert_eq!(screen.app.pane().rename.as_ref().unwrap().text, "z.txt");
    screen.write("q");
    screen.key("shift+tab");
    screen.key("shift+tab");
    assert_eq!(renamed(&screen), None);
    assert_eq!(screen.selected(), ["a.txt"]);
    assert_eq!(
        screen.names(),
        ["a.txt", "c.txt", "d.txt", "e.txt", "q.txt"]
    );
    for _ in 0..2 {
        screen.key("ctrl+z");
    }
    assert!(screen.path("b.txt").exists());
}

#[test]
fn a_taken_name_keeps_the_field_open() {
    let mut screen = in_view(ViewMode::Details);
    screen.select(&["b.txt"]);
    screen.key("f2");
    for text in ["c", "a/b"] {
        screen.key("ctrl+a");
        screen.write(&format!("{text}.txt"));
        screen.key("tab");
        assert_eq!(renamed(&screen).as_deref(), Some("b.txt"), "{text}");
    }
    assert_eq!(screen.toasts().len(), 2);
    assert!(screen.toasts()[0].contains("c.txt"));
    screen.key("escape");
    assert_eq!(renamed(&screen), None);
    assert_eq!(read(&screen, "b.txt"), "b.txt");
    assert_eq!(read(&screen, "c.txt"), "c.txt");
}

#[test]
fn escape_after_tab_sorts_the_files_again() {
    let mut screen = in_view(ViewMode::Details);
    screen.select(&["a.txt"]);
    screen.key("f2");
    screen.write("z");
    screen.key("tab");
    assert_eq!(screen.names()[0], "z.txt");
    screen.key("escape");
    assert_eq!(
        screen.names(),
        ["b.txt", "c.txt", "d.txt", "e.txt", "z.txt"]
    );
    assert_eq!(screen.selected(), ["b.txt"]);
}

#[test]
fn files_that_no_longer_match_the_filter_stay_until_renaming_ends() {
    let mut screen = Screen::with(plain(), |home| {
        for name in ["old 1.txt", "old 2.txt", "old 3.txt", "x.txt"] {
            write(home.join(name), name);
        }
    });
    screen.key("ctrl+i");
    screen.write("old");
    screen.key("down");
    for name in ["one", "two"] {
        if renamed(&screen).is_none() {
            screen.key("f2");
        }
        screen.write(name);
        screen.key("tab");
    }
    assert_eq!(renamed(&screen).as_deref(), Some("old 3.txt"));
    assert_eq!(screen.names(), ["one.txt", "two.txt", "old 3.txt"]);
    screen.key("escape");
    assert_eq!(screen.names(), ["old 3.txt"]);
}

#[test]
fn files_found_by_a_search_are_renamed_in_turn() {
    let mut screen = Screen::with(plain(), |home| {
        for name in ["old 1.txt", "old 2.txt", "three/old 3.txt"] {
            write(home.join(name), name);
        }
    });
    screen.key("ctrl+f");
    screen.write("old");
    screen.wait("the results", |app| app.pane().len() == 3);
    screen.key("down");
    let order = screen.names();
    let asked = |screen: &Screen| {
        let count = |wanted: fn(&Effect) -> bool| {
            let effects = screen.performed.iter();
            effects.filter(|effect| wanted(effect)).count()
        };
        [
            count(|effect| matches!(effect, Effect::Search { .. })),
            count(|effect| matches!(effect, Effect::Recheck(_))),
        ]
    };
    let [searches, checks] = asked(&screen);
    screen.key("f2");
    screen.write("new old");
    screen.key("tab");
    assert_eq!(renamed(&screen).as_ref(), Some(&order[1]));
    assert_eq!(screen.names()[1..], order[1..]);
    screen.write("new old again");
    screen.key("tab");
    assert_eq!(renamed(&screen).as_ref(), Some(&order[2]));
    assert_eq!(asked(&screen), [searches, checks]);
    let before = screen.performed.len();
    screen.key("escape");
    assert_eq!(asked(&screen)[0], searches);
    let first = screen.performed[before..]
        .iter()
        .find_map(|effect| match effect {
            Effect::Recheck(look) => Some(look.fresh.clone()),
            _ => None,
        });
    let first = first.expect("a look at the renamed files");
    for name in ["new old.txt", "new old again.txt"] {
        assert!(first.iter().any(|path| path.ends_with(name)), "{first:?}");
    }
    screen.wait("the results", |app| {
        app.pane()
            .search
            .as_ref()
            .is_some_and(|search| !search.checking)
    });
    let mut names = screen.names();
    names.sort();
    assert_eq!(names, ["new old again.txt", "new old.txt", "old 3.txt"]);
}

#[test]
fn arrows_do_not_leave_a_file_that_is_renamed() {
    let mut screen = in_view(ViewMode::Details);
    screen.select(&["b.txt"]);
    screen.key("f2");
    screen.key("down");
    screen.write("w");
    screen.key("enter");
    assert!(screen.path("w.txt").exists());
    assert_eq!(screen.selected(), ["w.txt"]);
}

#[test]
fn tabs_are_reached_by_number() {
    let mut screen = Screen::new();
    for folder in ["Documents", "Music", "Pictures"] {
        screen.command(Command::NewTab);
        screen.go(screen.path(folder));
    }
    for (key, folder) in [
        ("alt+2", "Documents"),
        ("alt+4", "Pictures"),
        ("alt+3", "Music"),
    ] {
        screen.key(key);
        assert_eq!(shown_folder(&screen), screen.path(folder), "{key}");
    }
    screen.key("alt+9");
    assert_eq!(shown_folder(&screen), screen.path("Music"));
    screen.key("alt+1");
    assert_eq!(shown_folder(&screen), screen.home());
}

#[test]
fn a_tab_is_moved_by_key() {
    let mut screen = Screen::new();
    for folder in ["Documents", "Music"] {
        screen.command(Command::NewTab);
        screen.go(screen.path(folder));
    }
    let titles = |screen: &Screen| -> Vec<String> {
        screen
            .app
            .tabs
            .iter()
            .map(|tab| tab.pane().location().title(&screen.app.env.home))
            .collect()
    };
    let before = titles(&screen);
    screen.key("ctrl+shift+pagedown");
    assert_eq!(titles(&screen), before);
    screen.key("ctrl+shift+pageup");
    assert_eq!(titles(&screen), [&*before[0], &*before[2], &*before[1]]);
    assert_eq!(shown_folder(&screen), screen.path("Music"));
    screen.key("ctrl+shift+pageup");
    screen.key("ctrl+shift+pageup");
    assert_eq!(titles(&screen), [&*before[2], &*before[0], &*before[1]]);
    screen.key("ctrl+shift+pagedown");
    assert_eq!(titles(&screen), [&*before[0], &*before[2], &*before[1]]);
}

#[test]
fn f1_lists_the_keys_that_cannot_be_changed() {
    let mut screen = Screen::new();
    screen.key("f1");
    screen.click_id(ids::setting("filter"));
    screen.write("current item");
    assert!(screen.shows("Select or unselect the current item"));
    assert!(screen.shows("Ctrl+Space"));
    assert!(!screen.shows("New tab"));
    assert!(!screen.shows("No command matches"));
    screen.key("ctrl+a");
    screen.write("area of the window");
    assert!(screen.shows("Next area of the window"));
    assert!(screen.shows("F8"));
}

#[test]
fn a_change_of_the_pane_goes_to_its_files() {
    let mut screen = Screen::new();
    screen.command(Command::SplitView);
    screen.key("f8");
    assert!(stop(&mut screen).is_some());
    screen.key("f6");
    assert_eq!(stop(&mut screen), None);
}
