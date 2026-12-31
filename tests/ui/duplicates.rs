use crate::support::{Screen, plain, write};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};
use zestfiles::app::duplicates::{DuplicatesMessage, Work};
use zestfiles::app::effect::Effect;
use zestfiles::app::ids;
use zestfiles::app::message::Message;
use zestfiles::app::pane::Status;
use zestfiles_core::chooser::Mode;
use zestfiles_core::config::Config;
use zestfiles_core::duplicates::Progress;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;

fn at(path: impl AsRef<Path>, contents: impl AsRef<[u8]>, days: u64) {
    write(path.as_ref(), contents.as_ref());
    let time = SystemTime::now() - Duration::from_secs(days * 86400);
    let file = fs::File::options().write(true).open(path.as_ref()).unwrap();
    file.set_modified(time).unwrap();
}

fn tree(home: &Path) {
    let film = vec![5; 100 * 1024];
    at(home.join("film.mkv"), &film, 3);
    at(home.join("old/film.mkv"), &film, 9);
    at(home.join("old/same film.mkv"), &film, 6);
    at(home.join("letter.txt"), "a letter", 1);
    at(home.join("old/letter.txt"), "a letter", 2);
    at(home.join("other.txt"), "another.", 2);
    at(home.join(".cache/letter.txt"), "a letter", 5);
}

fn screen_with(config: Config) -> Screen {
    let mut screen = Screen::with(config, tree);
    screen.command(Command::FindDuplicates);
    screen
}

fn started() -> Screen {
    screen_with(plain())
}

fn here(screen: &Screen) -> Location {
    screen.app.pane().location().clone()
}

fn groups(screen: &Screen) -> Vec<(String, Vec<String>)> {
    let pane = screen.app.pane();
    let home = screen.home();
    pane.arrangement
        .groups
        .iter()
        .map(|group| {
            let names = group.range.clone().map(|index| {
                let path = &pane.entry(index).unwrap().path;
                let path = path.strip_prefix(&home).unwrap();
                path.to_string_lossy().into_owned()
            });
            (group.label.clone(), names.collect())
        })
        .collect()
}

fn chosen(screen: &Screen) -> Vec<String> {
    let home = screen.home();
    let paths = screen.app.pane().every_selected();
    paths
        .iter()
        .map(|path| path.strip_prefix(&home).unwrap().display().to_string())
        .collect()
}

fn searches(screen: &Screen) -> usize {
    let is_search = |effect: &&Effect| matches!(effect, Effect::Duplicates(work) if matches!(**work, Work::Find { .. }));
    screen.performed.iter().filter(is_search).count()
}

#[test]
fn files_with_copies_are_listed_in_groups() {
    let mut screen = started();
    assert_eq!(here(&screen), Location::Duplicates(screen.home()));
    assert_eq!(
        groups(&screen),
        [
            (
                "100 KiB each, 200 KiB to free".to_string(),
                vec![
                    "film.mkv".to_string(),
                    "old/film.mkv".into(),
                    "old/same film.mkv".into()
                ]
            ),
            (
                "8 B each, 8 B to free".to_string(),
                vec!["letter.txt".to_string(), "old/letter.txt".into()]
            )
        ]
    );
    assert!(screen.shows("2 files with copies, 200 KiB to free"));
    assert!(screen.shows("3 items"));
    screen.command(Command::FindDuplicates);
    assert_eq!(here(&screen), Location::Path(screen.home()));
    assert_eq!(searches(&screen), 1);
    screen.key("alt+left");
    assert_eq!(groups(&screen).len(), 2);
    assert_eq!(searches(&screen), 1);
}

#[test]
fn all_but_one_copy_of_each_file_can_be_selected_and_deleted() {
    let mut screen = started();
    screen.click("Select older copies");
    assert_eq!(
        chosen(&screen),
        ["old/film.mkv", "old/same film.mkv", "old/letter.txt"]
    );
    screen.click("Select newer copies");
    assert_eq!(
        chosen(&screen),
        ["film.mkv", "old/same film.mkv", "letter.txt"]
    );
    screen.command(Command::SelectOlderCopies);
    screen.key("delete");
    assert!(groups(&screen).is_empty());
    assert!(screen.shows("No duplicate files"));
    assert!(screen.path("film.mkv").exists() && !screen.path("old/film.mkv").exists());
    screen.key("ctrl+z");
    assert_eq!(groups(&screen).len(), 2);
    assert_eq!(searches(&screen), 1);
}

#[test]
fn a_warning_appears_when_no_copy_would_be_left() {
    let mut screen = started();
    let id = screen.app.pane().id;
    assert!(!screen.is_shown(&zestfiles::ui::statusbar::hidden_id()));
    let files = ids::files(id);
    let before = (
        screen.text_at("Select older copies"),
        screen.bounds(files.clone()),
    );
    screen.key("ctrl+a");
    assert!(screen.shows("Every copy of 2 files is selected"));
    let after = (screen.text_at("Select older copies"), screen.bounds(files));
    assert_eq!(before, after);
    screen.command(Command::SelectOlderCopies);
    assert!(!screen.shows_part("Every copy"));
}

#[test]
fn hidden_files_are_compared_when_they_are_shown() {
    let mut screen = started();
    screen.key("ctrl+h");
    assert_eq!(searches(&screen), 2);
    assert_eq!(
        groups(&screen)[1].1,
        [".cache/letter.txt", "letter.txt", "old/letter.txt"]
    );
    screen.key("ctrl+h");
    assert_eq!(groups(&screen)[1].1, ["letter.txt", "old/letter.txt"]);
}

#[test]
fn the_filter_and_the_sort_order_keep_groups_together() {
    let mut screen = started();
    screen.key("/");
    screen.write("same");
    assert_eq!(groups(&screen).len(), 1);
    assert_eq!(groups(&screen)[0].1.len(), 3);
    screen.key("escape");
    screen.click("Name");
    let names: Vec<String> = groups(&screen)
        .into_iter()
        .flat_map(|group| group.1)
        .collect();
    assert_eq!(
        names,
        [
            "film.mkv",
            "old/film.mkv",
            "old/same film.mkv",
            "letter.txt",
            "old/letter.txt"
        ]
    );
}

#[test]
fn renamed_files_stay_in_the_list() {
    let mut screen = started();
    screen.select(&["same film.mkv"]);
    screen.key("f2");
    screen.key("ctrl+a");
    screen.write("renamed.mkv");
    screen.key("enter");
    assert!(screen.path("old/renamed.mkv").exists());
    assert_eq!(
        groups(&screen)[0].1,
        ["film.mkv", "old/film.mkv", "old/renamed.mkv"]
    );
    screen.key("ctrl+z");
    assert_eq!(
        groups(&screen)[0].1,
        ["film.mkv", "old/film.mkv", "old/same film.mkv"]
    );
}

#[test]
fn a_new_copy_appears_when_the_search_runs_again() {
    let mut screen = started();
    write(screen.path("new.txt"), "a letter");
    screen.key("f5");
    assert_eq!(searches(&screen), 2);
    assert_eq!(groups(&screen)[1].1.len(), 3);
}

#[test]
fn a_long_search_shows_how_far_it_is_and_stops_when_the_list_is_left() {
    let mut screen = Screen::with(plain(), tree);
    screen.hold_back(|effect| matches!(effect, Effect::Duplicates(_)));
    screen.command(Command::FindDuplicates);
    let id = screen.app.pane().id;
    let [Effect::Duplicates(work)] = &screen.held[..] else {
        panic!("{:?}", screen.held);
    };
    let Work::Find {
        number, control, ..
    } = &**work
    else {
        panic!("{work:?}");
    };
    let (number, control) = (*number, control.clone());
    let tell = |screen: &mut Screen, files, read, all| {
        let progress = Progress { files, read, all };
        let message = DuplicatesMessage::Counted(number, progress);
        screen.send(Message::Duplicates(id, message));
    };
    let place = screen.bounds(ids::duplicates(id));
    tell(&mut screen, 1234, 0, 0);
    assert!(screen.shows("Looking at 1,234 files"));
    tell(&mut screen, 1234, 5 << 20, 20 << 20);
    assert!(screen.shows("Comparing the contents, 5 MiB of 20 MiB"));
    assert_eq!(screen.bounds(ids::duplicates(id)), place);
    screen.key("alt+up");
    assert!(control.is_cancelled());
    assert!(screen.app.pane().duplicates.is_none());
    screen.let_go();
    assert_eq!(here(&screen), Location::Path(screen.home()));
}

#[test]
fn an_address_opens_the_list_and_a_wrong_folder_tells_why() {
    let mut screen = Screen::with(plain(), tree);
    let id = screen.app.pane().id;
    let text = format!("duplicates:{}", screen.path("old").display());
    screen.app.go_input(id, &text);
    screen.send(Message::Nothing);
    assert_eq!(groups(&screen).len(), 1);
    screen.app.go_input(id, "duplicates:/proc");
    screen.send(Message::Nothing);
    assert!(matches!(&screen.app.pane().status, Status::Failed(text) if text.contains("/proc")));
}

#[test]
fn a_file_dialog_does_not_offer_it() {
    let mut screen = crate::chooser::choosing(crate::chooser::mode(Mode::Open));
    screen.command(Command::FindDuplicates);
    assert!(!screen.app.pane().is_duplicates());
    screen.menu_on_background();
    let menu = screen.app.menu.as_ref().unwrap();
    assert!(menu.find("Find duplicate files").is_none());
}

#[test]
fn the_bar_fits_into_a_narrow_window() {
    for width in [1000.0, 640.0, 420.0] {
        let mut config = plain();
        config.interface.sidebar = false;
        let mut screen = screen_with(config);
        screen.resize(width, 600.0);
        for text in ["Select older copies", "Select newer copies"] {
            let bounds = screen.text_at(text);
            assert!(
                bounds.x >= 0.0 && bounds.x + bounds.width <= width,
                "{text}"
            );
        }
        assert!(screen.bounds(ids::duplicates(screen.app.pane().id)).width > 150.0);
    }
}

#[test]
#[ignore = "writes pictures to the folder in PICTURES"]
fn pictures_of_duplicates() {
    let Some(folder) = std::env::var_os("PICTURES").map(std::path::PathBuf::from) else {
        return;
    };
    let mut screen = started();
    screen.resize(1200.0, 800.0);
    screen.command(Command::SelectOlderCopies);
    screen.picture(folder.join("duplicates.png"));
    screen.key("ctrl+a");
    screen.resize(620.0, 600.0);
    screen.picture(folder.join("duplicates-narrow.png"));
}
