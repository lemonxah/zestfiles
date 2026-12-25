use crate::support::{Screen, plain, sample, write};
use iced::mouse::Button;
use iced::{Point, Vector};
use std::path::{Path, PathBuf};
use zestfiles::app::dialog::DialogMessage;
use zestfiles::app::effect::Effect;
use zestfiles::app::menu::{Menu, MenuEntry, MenuMessage};
use zestfiles::app::message::Message;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;

fn label_point(screen: &mut Screen, label: &str) -> Point {
    let path = screen
        .app
        .menu
        .as_ref()
        .expect("an open menu")
        .find(label)
        .unwrap_or_else(|| panic!("the menu has no “{label}”"));
    for depth in 1..path.len() {
        screen.send(Message::Menu(MenuMessage::Hover(path[..depth].to_vec())));
    }
    let levels = screen.app.menu_levels();
    let level = &levels[path.len() - 1];
    level
        .rows
        .iter()
        .find(|(index, _)| path.last() == Some(index))
        .expect("a visible row")
        .1
        .center()
}

fn pick(screen: &mut Screen, label: &str) {
    let point = label_point(screen, label);
    screen.click_at(point, Button::Left);
}

fn entry(screen: &Screen, label: &str) -> Option<MenuEntry> {
    let menu = screen.app.menu.as_ref().expect("an open menu");
    menu.find(label).and_then(|path| menu.get(&path)).cloned()
}

fn enabled(screen: &Screen, label: &str) -> Option<bool> {
    entry(screen, label).map(|entry| match entry {
        MenuEntry::Item { enabled, .. } => enabled,
        MenuEntry::Submenu { entries, .. } => !entries.is_empty(),
        MenuEntry::Separator => false,
    })
}

fn terminals(screen: &Screen) -> Vec<PathBuf> {
    screen
        .performed
        .iter()
        .filter_map(|effect| match effect {
            Effect::Terminal(folder, _) => Some(folder.clone()),
            _ => None,
        })
        .collect()
}

fn select_and_open_menu(screen: &mut Screen, names: &[&str]) {
    screen.select(names);
    let entries = screen.app.context_menu();
    screen.app.menu = Some(Menu::new(Point::new(120.0, 80.0), entries));
}

#[test]
fn a_terminal_opens_in_the_folder_under_the_pointer() {
    let mut screen = Screen::new();
    select_and_open_menu(&mut screen, &["Documents"]);
    pick(&mut screen, "Open terminal here");
    assert_eq!(terminals(&screen), [screen.path("Documents")]);
    assert!(screen.app.menu.is_none());
}

#[test]
fn a_terminal_opens_in_the_shown_folder_from_empty_space() {
    let mut screen = Screen::new();
    let folder = screen.path("Documents");
    screen.go(&folder);
    select_and_open_menu(&mut screen, &[]);
    pick(&mut screen, "Open terminal here");
    assert_eq!(terminals(&screen), [folder]);
}

#[test]
fn a_terminal_opens_beside_a_file() {
    let mut screen = Screen::new();
    select_and_open_menu(&mut screen, &["alpha.txt"]);
    pick(&mut screen, "Open terminal here");
    assert_eq!(terminals(&screen), [screen.home()]);
}

#[test]
fn several_files_have_no_terminal_entry() {
    let mut screen = Screen::new();
    select_and_open_menu(&mut screen, &["Documents", "Music"]);
    assert_eq!(enabled(&screen, "Open terminal here"), None);
}

#[test]
fn only_archives_can_be_extracted() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("bundle.zip"), "PK\u{5}\u{6}");
        write(home.join("source.tar.gz"), "x");
    });
    select_and_open_menu(&mut screen, &["bundle.zip"]);
    assert_eq!(enabled(&screen, "Extract here"), Some(true));
    assert_eq!(enabled(&screen, "Extract to “bundle/”"), Some(true));
    assert_eq!(enabled(&screen, "Extract to…"), Some(true));
    select_and_open_menu(&mut screen, &["bundle.zip", "source.tar.gz"]);
    assert_eq!(enabled(&screen, "Extract here"), Some(true));
    assert_eq!(
        enabled(&screen, "Extract each to its own folder"),
        Some(true)
    );
    for other in ["alpha.txt", "gamma.md"] {
        select_and_open_menu(&mut screen, &["bundle.zip", other]);
        assert_eq!(enabled(&screen, "Extract here"), None, "{other}");
    }
    select_and_open_menu(&mut screen, &["alpha.txt"]);
    assert_eq!(enabled(&screen, "Extract here"), None);
    select_and_open_menu(&mut screen, &["Documents"]);
    assert_eq!(enabled(&screen, "Extract here"), None);
}

#[test]
fn extract_here_unpacks_next_to_the_archive() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        pack(&home.join("bundle.zip"), &["one.txt", "two.txt"]);
    });
    select_and_open_menu(&mut screen, &["bundle.zip"]);
    pick(&mut screen, "Extract here");
    screen.wait("the extraction", |app| app.jobs.is_empty());
    assert_eq!(
        std::fs::read_to_string(find(&screen.home(), "one.txt")).unwrap(),
        "one.txt"
    );
    assert!(screen.path("bundle.zip").is_file());
}

fn find(folder: &Path, name: &str) -> PathBuf {
    let direct = folder.join(name);
    if direct.exists() {
        direct
    } else {
        folder.join("bundle").join(name)
    }
}

fn pack(file: &Path, names: &[&str]) {
    let mut bytes = Vec::new();
    let mut index = Vec::new();
    for name in names {
        let data = name.as_bytes();
        let offset = bytes.len() as u32;
        let mut common = Vec::new();
        common.extend(20u16.to_le_bytes());
        common.extend([0; 8]);
        common.extend(checksum(data).to_le_bytes());
        common.extend((data.len() as u32).to_le_bytes());
        common.extend((data.len() as u32).to_le_bytes());
        common.extend((name.len() as u16).to_le_bytes());
        common.extend(0u16.to_le_bytes());
        bytes.extend(b"PK\x03\x04");
        bytes.extend(&common);
        bytes.extend(name.as_bytes());
        bytes.extend(data);
        index.extend(b"PK\x01\x02");
        index.extend(20u16.to_le_bytes());
        index.extend(&common);
        index.extend([0; 10]);
        index.extend(offset.to_le_bytes());
        index.extend(name.as_bytes());
    }
    let start = bytes.len() as u32;
    let count = (names.len() as u16).to_le_bytes();
    bytes.extend(&index);
    bytes.extend(b"PK\x05\x06");
    bytes.extend([0; 4]);
    bytes.extend(count);
    bytes.extend(count);
    bytes.extend((index.len() as u32).to_le_bytes());
    bytes.extend(start.to_le_bytes());
    bytes.extend(0u16.to_le_bytes());
    write(file, bytes);
}

fn checksum(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            (sum >> 1) ^ (0xedb8_8320 & (sum & 1).wrapping_neg())
        })
    })
}

#[test]
fn a_menu_shows_its_labels_and_shortcuts() {
    let mut screen = Screen::new();
    select_and_open_menu(&mut screen, &["alpha.txt"]);
    for text in ["Open terminal here", "Cut", "Copy", "Properties", "F2"] {
        assert!(screen.shows(text), "{text}");
    }
    assert!(!screen.shows("Extract here"));
}

#[test]
fn a_submenu_opens_when_the_pointer_is_over_it() {
    let mut screen = Screen::new();
    select_and_open_menu(&mut screen, &["alpha.txt"]);
    assert!(!screen.shows("Copy to…"));
    let point = label_point(&mut screen, "Copy to");
    screen.move_to(point);
    assert!(screen.shows("Copy to…"));
    let inner = label_point(&mut screen, "Copy to…");
    screen.move_to(inner);
    assert!(screen.shows("Copy to…"));
    let other = label_point(&mut screen, "Cut");
    screen.move_to(other);
    assert!(!screen.shows("Copy to…"));
}

#[test]
fn an_entry_that_cannot_work_is_not_chosen() {
    let mut screen = Screen::new();
    select_and_open_menu(&mut screen, &["alpha.txt"]);
    assert_eq!(enabled(&screen, "Copy to other pane"), Some(false));
    pick(&mut screen, "Copy to other pane");
    assert!(screen.app.menu.is_some());
}

#[test]
fn a_click_outside_only_closes_the_menu() {
    for button in [Button::Left, Button::Right, Button::Middle] {
        let mut screen = Screen::new();
        select_and_open_menu(&mut screen, &["alpha.txt"]);
        let bounds = screen.app.menu_levels()[0].bounds;
        screen.click_at(
            bounds.position() + Vector::new(bounds.width + 60.0, 30.0),
            button,
        );
        assert!(screen.app.menu.is_none());
        assert_eq!(screen.selected(), ["alpha.txt"]);
        assert_eq!(screen.app.tabs.len(), 1);
    }
}

#[test]
fn escape_and_arrows_work_in_a_menu() {
    let mut screen = Screen::new();
    select_and_open_menu(&mut screen, &["Documents"]);
    screen.key("down");
    screen.key("enter");
    assert_eq!(
        screen.app.pane().folder(),
        Some(screen.path("Documents").as_path())
    );
    select_and_open_menu(&mut screen, &[]);
    screen.key("escape");
    assert!(screen.app.menu.is_none());
}

#[test]
fn a_menu_fits_a_small_window_and_scrolls() {
    let mut screen = Screen::new();
    screen.resize(420.0, 300.0);
    select_and_open_menu(&mut screen, &["alpha.txt"]);
    let level = screen.app.menu_levels().remove(0);
    assert!(level.bounds.y >= 0.0 && level.bounds.y + level.bounds.height <= 300.0);
    assert!(!screen.shows("Properties"));
    screen.move_to(level.bounds.center());
    screen.wheel(-50.0);
    assert!(screen.shows("Properties"));
    pick(&mut screen, "Properties");
    assert!(!screen.app.dialogs.is_empty());
}

#[test]
fn new_folder_is_made_from_the_background_menu() {
    let mut screen = Screen::new();
    select_and_open_menu(&mut screen, &[]);
    pick(&mut screen, "New folder");
    screen.send(Message::Dialog(DialogMessage::Text("Plans".into())));
    screen.key("enter");
    assert!(screen.path("Plans").is_dir());
}

#[test]
fn trash_menu_entries_follow_the_selection() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.command(Command::Trash);
    let id = screen.app.pane().id;
    screen.app.navigate(id, Location::Trash);
    screen.command(Command::SelectNone);
    assert_eq!(screen.names(), ["alpha.txt"]);
    select_and_open_menu(&mut screen, &[]);
    assert_eq!(enabled(&screen, "Empty trash"), Some(true));
    select_and_open_menu(&mut screen, &["alpha.txt"]);
    pick(&mut screen, "Restore");
    assert!(screen.path("alpha.txt").is_file());
}

#[test]
fn own_actions_appear_for_the_files_they_accept() {
    let mut config = plain();
    config.actions = vec![zestfiles_core::actions::Action {
        name: "Mark text".into(),
        command: "true %f".into(),
        patterns: vec!["*.txt".into()],
        ..Default::default()
    }];
    let mut screen = Screen::with(config, sample);
    select_and_open_menu(&mut screen, &["alpha.txt"]);
    assert_eq!(enabled(&screen, "Mark text"), Some(true));
    select_and_open_menu(&mut screen, &["Documents"]);
    assert_eq!(enabled(&screen, "Mark text"), None);
}

#[test]
fn an_open_menu_runs_the_action_that_it_shows() {
    let action = |name: &str| zestfiles_core::actions::Action {
        name: name.into(),
        command: format!("echo {name} %f"),
        ..Default::default()
    };
    let mut config = plain();
    config.actions = vec![action("Print"), action("Resize")];
    let mut screen = Screen::with(config.clone(), sample);
    select_and_open_menu(&mut screen, &["alpha.txt"]);
    config.actions = vec![action("Remove"), action("Print")];
    screen.app.configure(config, false);
    pick(&mut screen, "Print");
    let run: Vec<&str> = screen
        .performed
        .iter()
        .filter_map(|effect| match effect {
            Effect::RunAction { action, .. } => Some(action.name.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(run, ["Print"]);
}

#[test]
fn labels_are_whole_at_every_font_size() {
    for size in [11.0, 14.0, 16.0, 20.0, 24.0] {
        let mut config = plain();
        config.appearance.font_size = size;
        let mut screen = Screen::with(config, sample);
        screen.resize(1600.0, 1400.0);
        let folders = ["Documents", "Music", "a longer name of a folder"]
            .map(|name| zestfiles::app::menus::item(name, "folder", Message::Nothing));
        let menus = [folders.to_vec(), screen.app.context_menu(), {
            screen.select(&["alpha.txt"]);
            screen.app.context_menu()
        }];
        for entries in menus {
            let labels: Vec<String> = entries
                .iter()
                .filter_map(|entry| match entry {
                    MenuEntry::Item { label, .. } | MenuEntry::Submenu { label, .. } => {
                        Some(label.clone())
                    }
                    MenuEntry::Separator => None,
                })
                .collect();
            screen.app.menu = Some(Menu::new(Point::new(30.0, 30.0), entries));
            for label in labels {
                assert!(screen.shows(&label), "{label} at {size}");
            }
        }
    }
}
