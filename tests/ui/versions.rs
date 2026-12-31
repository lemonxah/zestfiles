use crate::support::{Screen, plain, write};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use zestfiles::app::dialog::{Dialog, DialogMessage};
use zestfiles::app::effect::Effect;
use zestfiles::app::ids;
use zestfiles::app::message::{Failure, Message};
use zestfiles::app::versions::{Versions, VersionsMessage};
use zestfiles_core::Control;
use zestfiles_core::chooser::Mode;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::versions::{Found, Version};

fn tree(home: &Path) {
    write(home.join("letter.txt"), b"the third text");
    write(home.join("other.txt"), b"other");
    write(home.join("deep/inner.txt"), b"now");
    for (number, text) in [("1", "one"), ("2", "second")] {
        let snapshot = home.join(format!(".snapshots/{number}/snapshot"));
        write(snapshot.join("letter.txt"), text.as_bytes());
        write(snapshot.join("deep/inner.txt"), text.as_bytes());
    }
}

fn found(screen: &Screen, name: &str) -> Found {
    let version = |number: u64| {
        let snapshot = screen.path(&format!(".snapshots/{number}/snapshot"));
        let path = snapshot.join(name);
        let time = |days: u64| SystemTime::now() - Duration::from_secs(days * 86400);
        Version {
            size: fs::metadata(&path).unwrap().len(),
            path,
            snapshot,
            made: time(30 - number),
            modified: time(40 - number),
        }
    };
    Found {
        versions: vec![version(2), version(1)],
        snapshots: 5,
        closed: 0,
        supported: true,
    }
}

fn opened(name: &str) -> Screen {
    let mut screen = Screen::with(plain(), tree);
    screen.hold_back(|effect| matches!(effect, Effect::Versions(..)));
    screen.select(&[name]);
    screen.command(Command::OlderVersions);
    screen
}

fn answer(screen: &mut Screen, name: &str, found: Result<Found, Failure>) {
    let message = VersionsMessage::Found(screen.path(name), found);
    screen.send(Message::Dialog(DialogMessage::Versions(message)));
}

fn started(name: &str) -> Screen {
    let mut screen = opened(name);
    let versions = found(&screen, name);
    answer(&mut screen, name, Ok(versions));
    screen
}

fn state(screen: &Screen) -> Option<&Versions> {
    match screen.app.dialogs.last() {
        Some(Dialog::Versions(versions)) => Some(versions),
        _ => None,
    }
}

fn control(screen: &Screen) -> Control {
    let held = screen.held.iter().find_map(|effect| match effect {
        Effect::Versions(_, control) => Some(control.clone()),
        _ => None,
    });
    held.unwrap()
}

fn text(path: PathBuf) -> String {
    fs::read_to_string(path).unwrap()
}

#[test]
fn an_older_version_is_restored_after_a_question_and_the_restore_can_be_undone() {
    let mut screen = started("letter.txt");
    assert!(screen.shows("Older versions of “letter.txt”"));
    assert!(screen.shows("2 versions in 5 snapshots"));
    assert!(screen.shows("6 B") && screen.shows("3 B"));
    screen.key("down");
    screen.key("down");
    assert_eq!(state(&screen).unwrap().selected, 1);
    screen.key("enter");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Conflict { .. })
    ));
    screen.click("Replace");
    assert_eq!(text(screen.path("letter.txt")), "one");
    screen.key("ctrl+z");
    assert_eq!(text(screen.path("letter.txt")), "the third text");
}

#[test]
fn a_version_can_be_kept_beside_the_present_file() {
    let mut screen = started("letter.txt");
    screen.click("Restore");
    screen.click("Keep both");
    assert_eq!(text(screen.path("letter.txt")), "the third text");
    assert_eq!(text(screen.path("letter (2).txt")), "second");
}

#[test]
fn a_version_is_opened_and_shown_in_its_folder() {
    let mut screen = started("letter.txt");
    screen.click("Open");
    let old = screen.path(".snapshots/2/snapshot/letter.txt");
    assert!(screen.did(|effect| {
        matches!(effect, Effect::Open(files, ..) if files.iter().any(|(path, _)| *path == old))
    }));
    assert!(state(&screen).is_some());
    screen.click("Show in folder");
    assert!(screen.app.dialogs.is_empty());
    let folder = Location::Path(screen.path(".snapshots/2/snapshot"));
    assert_eq!(*screen.app.pane().location(), folder);
    assert_eq!(screen.selected(), ["letter.txt"]);
}

#[test]
fn an_older_folder_is_opened_in_the_window() {
    let mut screen = started("deep");
    assert!(screen.shows_part(".snapshots/2/snapshot"));
    screen.click("Open");
    let folder = Location::Path(screen.path(".snapshots/2/snapshot/deep"));
    assert_eq!(*screen.app.pane().location(), folder);
    assert!(screen.app.dialogs.is_empty());
}

#[test]
fn the_dialog_does_not_move_while_the_versions_arrive() {
    let mut screen = opened("letter.txt");
    assert!(screen.shows("Looking for snapshots"));
    let places = |screen: &mut Screen| {
        let mut places = Vec::new();
        for text in ["Changed", "Open", "Cancel", "Restore"] {
            places.push(screen.text_at(text));
        }
        places.push(screen.bounds(ids::dialog_list()));
        places
    };
    let before = places(&mut screen);
    screen.key("enter");
    assert!(state(&screen).is_some());
    let versions = found(&screen, "letter.txt");
    answer(&mut screen, "letter.txt", Ok(versions));
    assert_eq!(places(&mut screen), before);
    let none = Found {
        snapshots: 3,
        closed: 2,
        supported: true,
        ..Found::default()
    };
    answer(&mut screen, "letter.txt", Ok(none));
    assert!(screen.shows("3 snapshots without another version"));
    assert!(screen.shows("2 folders cannot be read with your rights"));
    assert_eq!(places(&mut screen), before);
}

#[test]
fn closing_the_dialog_stops_the_search() {
    let mut screen = opened("letter.txt");
    let control = control(&screen);
    assert!(!control.is_cancelled());
    screen.key("escape");
    assert!(control.is_cancelled());
    assert!(screen.app.dialogs.is_empty());
}

#[test]
fn the_search_gives_an_answer_on_every_file_system() {
    let mut screen = Screen::with(plain(), tree);
    screen.select(&["letter.txt"]);
    screen.command(Command::OlderVersions);
    let versions = state(&screen).unwrap();
    assert!(matches!(versions.found, Some(Ok(_))), "{versions:?}");
}

#[test]
fn it_tells_why_there_are_no_versions() {
    let mut screen = opened("letter.txt");
    answer(&mut screen, "letter.txt", Ok(Found::default()));
    assert!(screen.shows("Older versions are found only on btrfs drives"));
    let none = Found {
        supported: true,
        ..Found::default()
    };
    answer(&mut screen, "letter.txt", Ok(none));
    assert!(screen.shows("There are no snapshots of this folder"));
    assert!(state(&screen).unwrap().chosen().is_none());
}

#[test]
fn the_menu_offers_it_where_snapshots_are_possible() {
    let mut screen = Screen::with(plain(), tree);
    let label = Command::OlderVersions.title();
    for possible in [true, false] {
        screen.app.pane_mut().snapshots = possible;
        screen.menu_on("letter.txt");
        let menu = screen.app.menu.as_ref().unwrap();
        assert_eq!(menu.find(label).is_some(), possible);
        screen.key("escape");
        screen.menu_on_background();
        let menu = screen.app.menu.as_ref().unwrap();
        assert_eq!(menu.find(label).is_some(), possible);
        screen.key("escape");
    }
}

#[test]
fn one_item_is_needed_and_a_file_dialog_does_not_offer_it() {
    let mut screen = Screen::with(plain(), tree);
    screen.select(&["letter.txt", "other.txt"]);
    screen.command(Command::OlderVersions);
    assert_eq!(screen.toasts(), ["Select one file or folder first"]);
    let mut screen = crate::chooser::choosing(crate::chooser::mode(Mode::Open));
    screen.command(Command::OlderVersions);
    assert!(screen.app.dialogs.is_empty());
}

#[test]
#[ignore = "writes pictures to the folder in PICTURES"]
fn pictures_of_versions() {
    let Some(folder) = std::env::var_os("PICTURES").map(PathBuf::from) else {
        return;
    };
    let mut screen = started("letter.txt");
    screen.picture(folder.join("versions.png"));
    let mut screen = started("deep");
    screen.picture(folder.join("versions-folder.png"));
    let mut screen = opened("letter.txt");
    screen.resize(420.0, 500.0);
    answer(&mut screen, "letter.txt", Ok(Found::default()));
    screen.picture(folder.join("versions-none.png"));
}
