use crate::support::{Screen, plain, write};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use zestfiles::app::compare::CompareMessage;
use zestfiles::app::effect::Effect;
use zestfiles::app::ids;
use zestfiles::app::message::Message;
use zestfiles_core::chooser::Mode;
use zestfiles_core::compare::Progress;
use zestfiles_core::config::Config;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;

fn at(path: impl AsRef<Path>, contents: &str, days: u64) {
    write(path.as_ref(), contents.as_bytes());
    let time = SystemTime::now() - Duration::from_secs(days * 86400);
    let file = fs::File::options().write(true).open(path.as_ref()).unwrap();
    file.set_modified(time).unwrap();
}

fn tree(home: &Path) {
    at(home.join("left/same.txt"), "same", 3);
    at(home.join("right/same.txt"), "same", 9);
    at(home.join("left/new.txt"), "new", 3);
    at(home.join("left/deep/letter.txt"), "a longer letter", 1);
    at(home.join("right/deep/letter.txt"), "a letter", 5);
    at(home.join("left/deep/extra.txt"), "extra", 1);
    at(home.join("right/photos/one.jpg"), "photo", 1);
    at(home.join("left/equal/a.txt"), "text", 1);
    at(home.join("right/equal/a.txt"), "text", 1);
    at(home.join("other/b.txt"), "text", 1);
}

fn wide() -> Config {
    let mut config = plain();
    config.interface.sidebar = false;
    config
}

fn started() -> Screen {
    let mut screen = Screen::with(wide(), tree);
    screen.resize(1300.0, 700.0);
    screen.select(&["left", "right"]);
    screen.command(Command::CompareSides);
    screen
}

fn folders(screen: &Screen) -> Vec<PathBuf> {
    let home = screen.home();
    let panes = &screen.app.tab().panes;
    panes
        .iter()
        .map(|pane| pane.folder().unwrap())
        .map(|folder| folder.strip_prefix(&home).unwrap().to_path_buf())
        .collect()
}

fn side(screen: &Screen, at: usize) -> Vec<String> {
    let pane = &screen.app.tab().panes[at];
    let mut names: Vec<String> = pane.top().map(|entry| entry.name.clone()).collect();
    names.sort();
    names
}

fn runs(screen: &Screen) -> usize {
    let compares = |effect: &&Effect| matches!(effect, Effect::Compare(_));
    screen.performed.iter().filter(compares).count()
}

fn read(screen: &Screen, path: &str) -> String {
    fs::read_to_string(screen.path(path)).unwrap()
}

#[test]
fn two_selected_folders_are_compared_side_by_side() {
    let mut screen = started();
    assert_eq!(folders(&screen), [Path::new("left"), Path::new("right")]);
    assert!(screen.shows("2 only left, 1 only right, 1 newer left"));
    let marked = |screen: &mut Screen, path: &str| {
        let path = screen.path(path);
        screen.is_shown(&ids::mark("compared", &path))
    };
    for path in ["left/new.txt", "left/deep", "right/deep", "right/photos"] {
        assert!(marked(&mut screen, path), "{path}");
    }
    for path in ["left/same.txt", "right/same.txt", "left/equal"] {
        assert!(!marked(&mut screen, path), "{path}");
    }
    screen.command(Command::CompareSides);
    assert!(screen.app.tab().comparison.is_none());
    assert!(!marked(&mut screen, "left/new.txt"));
    assert_eq!(screen.app.tab().panes.len(), 2);
}

#[test]
fn the_other_side_follows_into_folders_both_have() {
    let mut screen = started();
    let first = screen.app.tab().panes[0].id;
    let go = |screen: &mut Screen, path: &str| {
        let path = Location::Path(screen.path(path));
        screen.app.navigate(first, path);
        screen.send(Message::Nothing);
    };
    go(&mut screen, "left/deep");
    let deep = [Path::new("left/deep"), Path::new("right/deep")];
    assert_eq!(folders(&screen), deep);
    assert!(screen.shows("1 only left, 1 newer left"));
    screen.app.step_history(first, false);
    screen.send(Message::Nothing);
    assert_eq!(folders(&screen), [Path::new("left"), Path::new("right")]);
    assert_eq!(runs(&screen), 1);
    go(&mut screen, "other");
    assert!(screen.app.tab().comparison.is_none());
    assert_eq!(folders(&screen), [Path::new("other"), Path::new("right")]);
}

#[test]
fn a_folder_of_one_side_does_not_move_the_other() {
    let mut screen = started();
    let second = screen.app.tab().panes[1].id;
    let photos = Location::Path(screen.path("right/photos"));
    screen.app.navigate(second, photos);
    screen.send(Message::Nothing);
    let shown = [Path::new("left"), Path::new("right/photos")];
    assert_eq!(folders(&screen), shown);
    assert!(screen.app.tab().comparison.is_some());
}

#[test]
fn only_differences_can_be_shown() {
    let mut screen = started();
    screen.click("Only differences");
    assert_eq!(side(&screen, 0), ["deep", "new.txt"]);
    assert_eq!(side(&screen, 1), ["deep", "photos"]);
    screen.click("Only differences");
    assert_eq!(side(&screen, 0), ["deep", "equal", "new.txt", "same.txt"]);
}

#[test]
fn missing_files_are_copied_and_the_copy_can_be_undone() {
    let mut screen = started();
    screen.click("Copy to right");
    assert_eq!(read(&screen, "right/new.txt"), "new");
    assert_eq!(read(&screen, "right/deep/extra.txt"), "extra");
    assert_eq!(read(&screen, "right/deep/letter.txt"), "a letter");
    assert!(!screen.path("left/photos").exists());
    assert!(screen.shows("1 only right, 1 newer left"));
    screen.key("ctrl+z");
    assert!(!screen.path("right/new.txt").exists());
    assert!(!screen.path("right/deep/extra.txt").exists());
    assert!(screen.shows("2 only left, 1 only right, 1 newer left"));
    screen.command(Command::CopyMissingLeft);
    assert_eq!(read(&screen, "left/photos/one.jpg"), "photo");
}

#[test]
fn older_files_are_replaced_when_that_is_wanted() {
    let mut screen = started();
    screen.click("Replace older files");
    screen.click("Copy to right");
    assert_eq!(read(&screen, "right/deep/letter.txt"), "a longer letter");
    assert!(screen.shows("1 only right"));
    screen.key("ctrl+z");
    assert_eq!(read(&screen, "right/deep/letter.txt"), "a letter");
}

#[test]
fn only_the_shown_folder_is_copied() {
    let mut screen = started();
    let first = screen.app.tab().panes[0].id;
    let deep = Location::Path(screen.path("left/deep"));
    screen.app.navigate(first, deep);
    screen.send(Message::Nothing);
    screen.click("Copy to right");
    assert!(screen.path("right/deep/extra.txt").exists());
    assert!(!screen.path("right/new.txt").exists());
}

#[test]
fn nothing_moves_when_the_numbers_and_the_choices_change() {
    let mut screen = started();
    let places = |screen: &mut Screen| {
        let texts = [
            "Only differences",
            "Replace older files",
            "Copy to left",
            "Copy to right",
        ];
        let mut places: Vec<_> = texts.iter().map(|text| screen.text_at(text)).collect();
        for at in 0..2 {
            let id = screen.app.tab().panes[at].id;
            places.push(screen.bounds(ids::files(id)));
        }
        places.push(screen.bounds(ids::comparison()));
        places
    };
    let before = places(&mut screen);
    screen.click("Only differences");
    screen.click("Replace older files");
    assert_eq!(places(&mut screen), before);
    screen.click("Copy to right");
    screen.click("Copy to left");
    assert!(screen.shows("No differences"));
    assert_eq!(places(&mut screen), before);
}

#[test]
fn a_long_comparison_shows_how_far_it_is_and_stops_with_the_split_view() {
    let mut screen = Screen::with(wide(), tree);
    screen.resize(1300.0, 700.0);
    screen.hold_back(|effect| matches!(effect, Effect::Compare(_)));
    screen.select(&["left", "right"]);
    screen.command(Command::CompareSides);
    let tab = screen.app.tab().id;
    let work = screen.held.iter().find_map(|effect| match effect {
        Effect::Compare(work) => Some((work.number, work.control.clone())),
        _ => None,
    });
    let (number, control) = work.unwrap();
    let tell = |screen: &mut Screen, items, read, all| {
        let progress = Progress { items, read, all };
        let message = CompareMessage::Counted(number, progress);
        screen.send(Message::Compare(tab, message));
    };
    let place = screen.text_at("Copy to right");
    tell(&mut screen, 1234, 0, 0);
    assert!(screen.shows("Comparing 1,234 items"));
    tell(&mut screen, 1234, 5 << 20, 20 << 20);
    assert!(screen.shows("Comparing the contents, 5 MiB of 20 MiB"));
    assert_eq!(screen.text_at("Copy to right"), place);
    screen.command(Command::SplitView);
    assert!(control.is_cancelled());
    screen.let_go();
    assert!(screen.app.tab().comparison.is_none());
}

#[test]
fn changes_from_outside_are_seen_after_a_reload() {
    let mut screen = started();
    at(screen.path("right/new.txt"), "new", 3);
    screen.key("f5");
    assert!(screen.shows("1 only left, 1 only right, 1 newer left"));
}

#[test]
fn a_change_of_another_program_in_a_shown_folder_is_seen_at_once() {
    let mut screen = started();
    fs::remove_file(screen.path("left/new.txt")).unwrap();
    screen.wait("the comparison", |app| {
        let counts = app.tab().compared_counts();
        counts.is_some_and(|counts| counts.only == [1, 1])
    });
    assert!(screen.shows("1 only left, 1 only right, 1 newer left"));
}

#[test]
fn a_comparison_that_makes_no_sense_tells_why() {
    let mut screen = Screen::with(wide(), tree);
    screen.resize(1300.0, 700.0);
    screen.command(Command::CompareSides);
    assert!(screen.app.tab().comparison.is_none());
    assert_eq!(
        screen.toasts(),
        ["Split the view or select two folders first"]
    );
    screen.command(Command::SplitView);
    screen.command(Command::CompareSides);
    assert!(screen.shows("Both sides show the same folder"));
}

#[test]
fn a_file_dialog_does_not_offer_a_comparison() {
    let mut screen = crate::chooser::choosing(crate::chooser::mode(Mode::Open));
    screen.command(Command::CompareSides);
    assert!(screen.app.tab().comparison.is_none());
    assert_eq!(screen.app.tab().panes.len(), 1);
}

#[test]
fn the_bar_fits_into_a_narrow_window() {
    for width in [1300.0, 900.0, 640.0, 420.0] {
        let mut screen = started();
        screen.resize(width, 600.0);
        for text in [
            "Copy to left",
            "Copy to right",
            "Only differences",
            "Replace older files",
        ] {
            let bounds = screen.text_at(text);
            assert!(
                bounds.x >= 0.0 && bounds.x + bounds.width <= width,
                "{text} at {width}"
            );
        }
        assert!(screen.bounds(ids::comparison()).width > 150.0, "{width}");
    }
}

#[test]
#[ignore = "writes pictures to the folder in PICTURES"]
fn pictures_of_comparisons() {
    let Some(folder) = std::env::var_os("PICTURES").map(PathBuf::from) else {
        return;
    };
    let mut screen = started();
    screen.picture(folder.join("compare.png"));
    screen.command(Command::DetailsView);
    screen.click("Only differences");
    screen.picture(folder.join("compare-details.png"));
    screen.resize(700.0, 600.0);
    screen.picture(folder.join("compare-narrow.png"));
}
