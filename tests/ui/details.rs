use crate::keys::{enter, labels};
use crate::support::{Screen, plain, sample, write};
use iced::keyboard::Modifiers;
use iced::mouse::Button;
use iced::{Event, Point, Rectangle, Size, Vector, window};
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};
use zestfiles::app::cleaning::AGAIN;
use zestfiles::app::dialog::{Confirm, Dialog};
use zestfiles::app::effect::Effect;
use zestfiles::app::effect::reads::Wanted;
use zestfiles::app::ids;
use zestfiles::app::known::REST;
use zestfiles::app::message::{DropZone, Message, PaneMessage};
use zestfiles::ui::files::DELAY;
use zestfiles::ui::focus::Part;
use zestfiles_core::config::{
    self, COLUMN_WIDTH, Column, ColumnWidth, Config, FolderSizes, ViewMode,
};
use zestfiles_core::format::{self, DateStyle, Units};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::session::Session;
use zestfiles_core::view::SortKey;

fn details() -> Config {
    let mut config = plain();
    config.view.mode = ViewMode::Details;
    config
}

pub fn with_columns(columns: &[Column]) -> Config {
    let mut config = details();
    config.view.columns = columns.iter().copied().map(ColumnWidth::from).collect();
    config
}

fn measured() -> Config {
    let mut config = with_columns(&[Column::Name, Column::Size]);
    config.view.folder_sizes = FolderSizes::Size;
    config.view.sort.key = SortKey::Size;
    config.view.sort.descending = true;
    config
}

fn weighty(home: &Path) {
    write(home.join("large/deep/a.bin"), [0; 5000]);
    write(home.join("middle/b.bin"), [0; 2500]);
    write(home.join("small/c.bin"), [0; 10]);
    write(home.join("file.txt"), "x");
}

pub fn picture(path: &Path, width: u32, height: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbImage::from_pixel(width, height, image::Rgb([200, 40, 40]))
        .save(path)
        .unwrap();
}

fn asked_sizes(screen: &Screen) -> usize {
    screen
        .performed
        .iter()
        .map(|effect| match effect {
            Effect::Read(Wanted::Sizes { folders, .. }) => folders.len(),
            _ => 0,
        })
        .sum()
}

pub fn asked_media(screen: &Screen) -> Vec<String> {
    screen
        .performed
        .iter()
        .flat_map(|effect| match effect {
            Effect::Read(Wanted::Media { entries, .. }) => entries.as_slice(),
            _ => &[],
        })
        .map(|entry| entry.name.clone())
        .collect()
}

pub fn on_row(screen: &mut Screen, name: &str) -> Vec<String> {
    let y = screen.file_point(name).y;
    let list = screen.zone(&DropZone::Pane(screen.app.pane().id));
    let mut texts: Vec<(String, f32)> = screen
        .texts()
        .into_iter()
        .filter(|(text, bounds)| {
            !text.is_empty()
                && bounds.x >= list.x
                && (bounds.y..bounds.y + bounds.height).contains(&y)
        })
        .map(|(text, bounds)| (text, bounds.x))
        .collect();
    texts.sort_by(|one, other| one.1.total_cmp(&other.1));
    texts.into_iter().map(|(text, _)| text).collect()
}

fn row_end(screen: &mut Screen, name: &str) -> Point {
    let point = screen.file_point(name);
    let end = screen.empty_point();
    Point::new(end.x, point.y)
}

#[test]
fn a_drag_from_the_empty_part_of_a_row_draws_a_frame() {
    let mut screen = Screen::with(details(), sample);
    let start = row_end(&mut screen, "Music");
    screen.move_to(start);
    screen.press(Button::Left);
    assert_eq!(screen.selected(), ["Music"]);
    screen.move_to(start + Vector::new(-3.0, 0.0));
    assert!(screen.app.pane().band.is_none());
    screen.move_to(start + Vector::new(-12.0, 0.0));
    assert!(screen.app.drag.is_none());
    assert!(screen.app.pane().band.is_some());
    assert_eq!(screen.selected(), ["Music"]);
    let end = screen.file_point("alpha.txt");
    screen.move_to(end);
    assert_eq!(screen.selected(), ["Music", "Pictures", "alpha.txt"]);
    screen.release(Button::Left);
    assert_eq!(screen.selected(), ["Music", "Pictures", "alpha.txt"]);
    assert!(screen.app.pane().band.is_none());
}

#[test]
fn a_frame_from_a_row_keeps_the_selection_with_control() {
    let mut screen = Screen::with(details(), sample);
    screen.click_file("Documents");
    screen.hold(Modifiers::CTRL);
    let start = row_end(&mut screen, "beta.txt");
    screen.move_to(start);
    screen.press(Button::Left);
    let end = row_end(&mut screen, "gamma.md");
    screen.move_to(end - Vector::new(30.0, 0.0));
    assert_eq!(screen.selected(), ["Documents", "beta.txt", "gamma.md"]);
    screen.release(Button::Left);
    assert_eq!(screen.selected(), ["Documents", "beta.txt", "gamma.md"]);
}

#[test]
fn a_click_on_the_empty_part_of_a_row_selects_and_opens_the_menu_of_the_row() {
    let mut screen = Screen::with(details(), sample);
    let point = row_end(&mut screen, "beta.txt");
    screen.click_at(point, Button::Left);
    assert_eq!(screen.selected(), ["beta.txt"]);
    let point = row_end(&mut screen, "gamma.md");
    screen.click_at(point, Button::Right);
    assert_eq!(screen.selected(), ["gamma.md"]);
    assert!(screen.app.menu.as_ref().unwrap().find("Rename…").is_some());
}

#[test]
fn files_are_dragged_by_the_name_the_icon_and_a_selected_row() {
    for font in [11.0, 14.0, 24.0] {
        let mut config = details();
        config.appearance.font_size = font;
        let mut screen = Screen::with(config, sample);
        let text = screen.text_at("alpha.txt");
        let icon = Point::new(text.x - 14.0, text.center_y());
        let first = Point::new(text.x + 1.0, text.center_y());
        let last = Point::new(text.x + text.width - 2.0, text.center_y());
        for start in [icon, first, last] {
            screen.move_to(start);
            screen.press(Button::Left);
            screen.move_to(start + Vector::new(0.0, 12.0));
            let drag = screen.app.drag.as_ref().expect("files are dragged");
            assert_eq!(drag.paths, [screen.path("alpha.txt")]);
            assert!(screen.app.pane().band.is_none());
            screen.key("escape");
            screen.release(Button::Left);
            screen.app.drag = None;
            screen.app.pane_mut().selection.clear();
        }
        let after = Point::new(text.x + text.width + 12.0, text.center_y());
        screen.move_to(after);
        screen.press(Button::Left);
        screen.move_to(after + Vector::new(12.0, 0.0));
        assert!(screen.app.drag.is_none());
        assert!(screen.app.pane().band.is_some());
        screen.release(Button::Left);
        assert_eq!(screen.selected(), ["alpha.txt"]);
        let after = after + Vector::new(60.0, 0.0);
        screen.move_to(after);
        screen.press(Button::Left);
        screen.move_to(after + Vector::new(12.0, 0.0));
        assert!(screen.app.drag.is_some());
        assert!(screen.app.pane().band.is_none());
        screen.release(Button::Left);
    }
}

#[test]
fn a_row_in_the_compact_view_is_dragged_from_any_part() {
    let mut config = plain();
    config.view.mode = ViewMode::Compact;
    let mut screen = Screen::with(config, |home| write(home.join("a.txt"), "a"));
    let point = screen.file_point("a.txt") + Vector::new(80.0, 0.0);
    screen.move_to(point);
    screen.press(Button::Left);
    screen.move_to(point + Vector::new(12.0, 0.0));
    assert!(screen.app.drag.is_some());
}

#[test]
fn sizes_of_folders_are_shown_and_sorted_when_the_pointer_rests() {
    let mut screen = Screen::with(measured(), weighty);
    for size in ["4.88 KiB", "2.44 KiB", "10 B"] {
        assert!(screen.shows(size), "{size} in {:?}", screen.texts());
    }
    let point = screen.file_point("small");
    screen.move_to(point);
    write(screen.path("small/more/d.bin"), [0; 9000]);
    screen.key("f5");
    screen.wait("the new size", |app| {
        app.pane().known.size(&app.env.home.join("small")) == Some(9010)
    });
    assert_eq!(screen.names(), ["large", "middle", "small", "file.txt"]);
    screen.later(REST / 2);
    assert_eq!(screen.names(), ["large", "middle", "small", "file.txt"]);
    assert!(screen.app.tick_every().is_some());
    screen.later(REST + Duration::from_millis(100));
    assert_eq!(screen.names(), ["small", "large", "middle", "file.txt"]);
    assert!(screen.shows(&format::size(9010, Units::Binary)));
}

#[test]
fn rows_stay_in_place_while_a_menu_or_a_frame_is_open() {
    let mut screen = Screen::with(measured(), weighty);
    write(screen.path("small/d.bin"), [0; 9000]);
    screen.key("f5");
    screen.menu_on("large");
    screen.later(REST * 2);
    assert_eq!(screen.names()[0], "large");
    screen.key("escape");
    screen.later(REST * 2);
    assert_eq!(screen.names()[0], "small");
}

#[test]
fn folders_are_measured_only_when_their_size_is_used() {
    let mut config = measured();
    config.view.sort.key = SortKey::Name;
    config.view.mode = ViewMode::Icons;
    let mut screen = Screen::with(config, weighty);
    assert_eq!(asked_sizes(&screen), 0);
    screen.key("ctrl+3");
    assert_eq!(asked_sizes(&screen), 3);
    screen.select(&["large"]);
    assert!(screen.shows("large, 4.88 KiB"));
    screen
        .app
        .change_config(|config| config.view.folder_sizes = FolderSizes::Items);
    screen.send(Message::Nothing);
    assert!(!screen.shows("4.88 KiB"));
    assert_eq!(on_row(&mut screen, "large"), ["large", "1 item"]);
    screen
        .app
        .change_config(|config| config.view.folder_sizes = FolderSizes::Off);
    screen.send(Message::Nothing);
    assert_eq!(on_row(&mut screen, "large"), ["large"]);
}

#[test]
fn measuring_stops_when_the_folder_is_left() {
    let mut screen = Screen::with(measured(), weighty);
    let controls: Vec<_> = screen
        .performed
        .iter()
        .filter_map(|effect| match effect {
            Effect::Read(Wanted::Sizes { control, .. }) => Some(control.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(controls.len(), 1);
    assert!(!controls[0].is_cancelled());
    screen.open_file("large");
    assert_eq!(screen.names(), ["deep"]);
    assert!(controls[0].is_cancelled());
}

#[test]
fn a_file_operation_measures_the_changed_folder_again() {
    let mut screen = Screen::with(measured(), weighty);
    screen.select(&["file.txt"]);
    screen.key("ctrl+c");
    screen.open_file("small");
    screen.key("ctrl+v");
    screen.key("alt+up");
    assert_eq!(
        screen.app.pane().known.size(&screen.path("small")),
        Some(11)
    );
}

#[test]
fn a_link_to_a_folder_is_not_measured() {
    let mut screen = Screen::with(measured(), |home| {
        weighty(home);
        std::os::unix::fs::symlink(home.join("large"), home.join("link")).unwrap();
    });
    assert_eq!(on_row(&mut screen, "link"), ["link"]);
    assert_eq!(asked_sizes(&screen), 3);
}

#[test]
fn details_of_pictures_are_read_for_visible_rows_only() {
    let mut config = with_columns(&[Column::Name, Column::Dimensions]);
    config.view.thumbnails = false;
    let mut screen = Screen::with(config, |home| {
        picture(&home.join("a.png"), 40, 30);
        for index in 0..200 {
            write(home.join(format!("f{index:03}.txt")), "x");
        }
        picture(&home.join("z.png"), 20, 10);
    });
    assert_eq!(on_row(&mut screen, "a.png"), ["a.png", "40 × 30"]);
    assert_eq!(asked_media(&screen), ["a.png"]);
    screen.key("end");
    assert_eq!(on_row(&mut screen, "z.png"), ["z.png", "20 × 10"]);
    screen.key("home");
    assert_eq!(asked_media(&screen), ["a.png", "z.png"]);
}

#[test]
fn nothing_is_read_without_a_column_for_it() {
    let mut screen = Screen::with(with_columns(&[Column::Name]), |home| {
        picture(&home.join("a.png"), 40, 30);
    });
    assert!(asked_media(&screen).is_empty());
    let header = screen.bounds(ids::column(screen.app.pane().id, Column::Name));
    screen.click_at(header.center(), Button::Right);
    screen.choose("Dimensions");
    assert_eq!(on_row(&mut screen, "a.png"), ["a.png", "40 × 30"]);
}

#[test]
fn sorting_by_a_detail_reads_every_file_and_waits_for_a_rest() {
    let mut config = with_columns(&[Column::Name, Column::Dimensions]);
    config.view.thumbnails = false;
    let mut screen = Screen::with(config, |home| {
        for index in 0..60 {
            picture(&home.join(format!("p{index:02}.png")), index + 1, 1);
        }
        write(home.join("note.txt"), "x");
    });
    let header = screen.bounds(ids::column(screen.app.pane().id, Column::Dimensions));
    screen.click_at(header.center(), Button::Left);
    screen.later(REST * 2);
    let names = screen.names();
    assert_eq!(names[..2], ["p59.png", "p58.png"]);
    assert_eq!(names[59..], ["p00.png", "note.txt"]);
}

#[test]
fn a_changed_picture_is_read_again() {
    let mut screen = Screen::with(with_columns(&[Column::Name, Column::Dimensions]), |home| {
        picture(&home.join("a.png"), 40, 30);
    });
    fs::remove_file(screen.path("a.png")).unwrap();
    picture(&screen.path("a.png"), 77, 55);
    screen.key("f5");
    assert_eq!(on_row(&mut screen, "a.png"), ["a.png", "77 × 55"]);
}

fn thrown_away(home: &Path) {
    let trash = home.parent().unwrap().join("trash");
    let today = format::date(
        SystemTime::now(),
        &DateStyle::Custom("%Y-%m-%dT%H:%M:%S".into()),
        SystemTime::now(),
    );
    for (name, date) in [
        ("ancient.txt", "2001-02-03T04:05:06"),
        ("old.txt", "2011-02-03T04:05:06"),
        ("fresh.txt", today.as_str()),
        ("undated.txt", "yesterday"),
    ] {
        write(trash.join("files").join(name), name);
        write(
            trash.join("info").join(format!("{name}.trashinfo")),
            format!("[Trash Info]\nPath=/work/{name}\nDeletionDate={date}\n"),
        );
    }
}

pub fn cleaned(days: u64, accepted: u64) -> Screen {
    let mut config = details();
    config.behaviour.trash_days = days;
    let session = Session {
        trash_days_accepted: accepted,
        ..Session::default()
    };
    Screen::start(config, session, thrown_away, |_| Default::default())
}

pub fn in_trash(screen: &Screen) -> Vec<String> {
    let mut names: Vec<String> = screen
        .app
        .env
        .trash
        .list()
        .unwrap()
        .into_iter()
        .map(|entry| entry.entry.name)
        .collect();
    names.sort();
    names
}

pub fn asks(screen: &Screen) -> Option<(usize, u64)> {
    screen.app.dialogs.iter().find_map(|dialog| match dialog {
        Dialog::Confirm(Confirm::OldTrash { items, days }) => Some((*items, *days)),
        _ => None,
    })
}

const ALL_TRASH: [&str; 4] = ["ancient.txt", "fresh.txt", "old.txt", "undated.txt"];

#[test]
fn the_trash_has_its_own_columns_with_the_newest_deletion_first() {
    let mut screen = Screen::with(details(), thrown_away);
    let id = screen.app.pane().id;
    screen.app.navigate(id, Location::Trash);
    screen.command(Command::Reload);
    assert_eq!(
        screen.names(),
        ["fresh.txt", "old.txt", "ancient.txt", "undated.txt"]
    );
    for title in ["Name", "Original folder", "Deleted", "Size"] {
        assert!(screen.shows(title), "{title}");
    }
    assert!(!screen.shows("Modified"));
    assert_eq!(on_row(&mut screen, "old.txt")[1], "/work");
    let header = screen.bounds(ids::column(id, Column::Deleted));
    screen.click_at(header.center(), Button::Left);
    assert_eq!(
        screen.names(),
        ["ancient.txt", "old.txt", "fresh.txt", "undated.txt"]
    );
    screen.click_at(header.center(), Button::Right);
    screen.choose("Size");
    assert_eq!(on_row(&mut screen, "undated.txt"), ["undated.txt", "/work"]);
    let home = screen.home();
    screen.app.navigate(id, Location::Path(home));
    screen.command(Command::Reload);
    assert!(screen.app.config.view.columns != screen.app.config.view.trash_columns);
    assert!(!screen.shows("Original folder"));
}

#[test]
fn old_items_stay_in_the_trash_by_default() {
    let mut screen = cleaned(0, 0);
    screen.later(AGAIN * 2);
    screen.send(Message::Focused(true));
    assert_eq!(asks(&screen), None);
    assert_eq!(in_trash(&screen), ALL_TRASH);
}

#[test]
fn removing_old_items_asks_first_and_not_again() {
    let mut screen = cleaned(30, 0);
    assert_eq!(asks(&screen), Some((2, 30)));
    assert!(screen.shows("Remove old items from the trash?"));
    assert_eq!(in_trash(&screen), ALL_TRASH);
    screen.click("Remove");
    assert_eq!(asks(&screen), None);
    assert_eq!(in_trash(&screen), ["fresh.txt", "undated.txt"]);
    assert!(
        screen
            .toasts()
            .iter()
            .any(|text| text == "2 old items removed from the trash")
    );
    let stored = zestfiles_core::session::load(&screen.app.env.session_file);
    assert_eq!(stored.trash_days_accepted, 30);
}

#[test]
fn an_accepted_age_is_used_without_a_question() {
    let screen = cleaned(30, 30);
    assert_eq!(asks(&screen), None);
    assert_eq!(in_trash(&screen), ["fresh.txt", "undated.txt"]);
    let screen = cleaned(60, 30);
    assert_eq!(asks(&screen), None);
    assert_eq!(in_trash(&screen), ["fresh.txt", "undated.txt"]);
    let screen = cleaned(7, 30);
    assert_eq!(asks(&screen), Some((2, 7)));
    assert_eq!(in_trash(&screen), ALL_TRASH);
}

#[test]
fn the_question_can_be_cancelled_or_turn_the_option_off() {
    let mut screen = cleaned(30, 0);
    screen.key("escape");
    assert_eq!(asks(&screen), None);
    assert_eq!(screen.app.config.behaviour.trash_days, 30);
    assert_eq!(in_trash(&screen), ALL_TRASH);
    screen.send(Message::Focused(true));
    assert_eq!(asks(&screen), None);
    screen.app.now += AGAIN;
    screen.app.handle(Message::Focused(true));
    screen.send(Message::Nothing);
    assert_eq!(asks(&screen), Some((2, 30)));
    screen.click("Turn off");
    assert_eq!(asks(&screen), None);
    assert_eq!(screen.app.config.behaviour.trash_days, 0);
    assert_eq!(in_trash(&screen), ALL_TRASH);
}

#[test]
fn choosing_an_age_asks_and_turning_it_off_forgets_the_answer() {
    let mut screen = cleaned(0, 0);
    screen
        .app
        .change_config(|config| config.behaviour.trash_days = 3650);
    screen.send(Message::Nothing);
    assert_eq!(asks(&screen), Some((2, 3650)));
    screen
        .app
        .change_config(|config| config.behaviour.trash_days = 90);
    screen.send(Message::Nothing);
    assert_eq!(asks(&screen), Some((2, 90)));
    screen
        .app
        .change_config(|config| config.behaviour.trash_days = 0);
    screen.send(Message::Nothing);
    assert_eq!(asks(&screen), None);
    let mut screen = cleaned(60, 60);
    screen
        .app
        .change_config(|config| config.behaviour.trash_days = 0);
    screen.send(Message::Nothing);
    assert_eq!(screen.app.session.trash_days_accepted, 0);
}

#[test]
fn a_window_in_the_background_does_not_ask() {
    let mut screen = cleaned(0, 0);
    screen.send(Message::Focused(false));
    screen
        .app
        .change_config(|config| config.behaviour.trash_days = 30);
    screen.send(Message::Nothing);
    assert_eq!(asks(&screen), None);
    screen.send(Message::Focused(true));
    assert_eq!(asks(&screen), Some((2, 30)));
}

const LONG: &str =
    "a report with a name that is far too long for the narrow column it is shown in.txt";

fn rest(screen: &mut Screen, by: Duration) {
    screen.interact(Event::Window(window::Event::RedrawRequested(
        Instant::now() + by,
    )));
}

fn long_and_short(home: &Path) {
    write(home.join(LONG), "x");
    write(home.join("short.txt"), "x");
}

fn shown_in(mode: ViewMode) -> Screen {
    let mut config = plain();
    config.view.mode = mode;
    let mut screen = Screen::with(config, long_and_short);
    screen.resize(560.0, 400.0);
    assert!(!screen.shows(LONG), "{mode:?}");
    screen
}

fn name_point(screen: &mut Screen, start: &str) -> Point {
    let bounds = screen
        .texts()
        .into_iter()
        .find(|(text, _)| text.starts_with(start))
        .map(|(_, bounds)| bounds)
        .unwrap();
    Point::new(bounds.x + 10.0, bounds.center_y())
}

#[test]
fn a_shortened_name_is_shown_in_full_when_the_pointer_rests_on_it() {
    for mode in [ViewMode::Icons, ViewMode::Compact, ViewMode::Details] {
        let mut screen = shown_in(mode);
        let point = name_point(&mut screen, "a report");
        screen.move_to(point);
        rest(&mut screen, DELAY / 2);
        assert!(!screen.shows(LONG), "{mode:?}");
        rest(&mut screen, DELAY * 2);
        assert!(screen.shows(LONG), "{mode:?}");
        let note = screen.bounds(ids::full_name());
        let text = screen.app.style.text;
        let painted = screen
            .colours(note)
            .iter()
            .filter(|colour| (colour.r - text.r).abs() < 0.1)
            .count();
        assert!(painted > 100, "{mode:?}: {painted}");
        assert!(note.is_within(&Rectangle::with_size(Size::new(560.0, 400.0))));
        assert!(!note.contains(point), "{mode:?}");
        screen.move_to(point + Vector::new(4.0, 0.0));
        assert!(screen.shows(LONG), "{mode:?}");
        screen.move_to(Point::new(point.x, 395.0));
        assert!(!screen.shows(LONG), "{mode:?}");
    }
}

#[test]
fn a_name_that_fits_has_no_note() {
    let mut screen = shown_in(ViewMode::Details);
    let point = name_point(&mut screen, "short.txt");
    screen.move_to(point);
    rest(&mut screen, DELAY * 2);
    assert!(!screen.is_shown(&ids::full_name()));
}

#[test]
fn the_full_name_goes_away_with_a_press_a_key_and_while_dragging() {
    let mut screen = shown_in(ViewMode::Details);
    let point = name_point(&mut screen, "a report");
    let open = |screen: &mut Screen| {
        screen.move_to(point + Vector::new(0.0, 1.0));
        screen.move_to(point);
        rest(screen, DELAY * 2);
        assert!(screen.is_shown(&ids::full_name()));
    };
    open(&mut screen);
    screen.press(Button::Left);
    assert!(!screen.is_shown(&ids::full_name()));
    screen.move_to(point + Vector::new(3.0, 30.0));
    screen.move_to(point + Vector::new(30.0, 0.0));
    assert!(screen.app.drag.is_some());
    rest(&mut screen, DELAY * 2);
    assert!(!screen.is_shown(&ids::full_name()));
    screen.release(Button::Left);
    open(&mut screen);
    screen.key("down");
    assert!(!screen.is_shown(&ids::full_name()));
    open(&mut screen);
    screen.click_at(point, Button::Right);
    screen.move_to(point + Vector::new(-2.0, 0.0));
    rest(&mut screen, DELAY * 2);
    assert!(screen.app.menu.is_some());
    assert!(!screen.is_shown(&ids::full_name()));
}

#[test]
fn hidden_extensions_stay_hidden_in_the_full_name() {
    let mut config = details();
    config.view.show_extensions = false;
    let mut screen = Screen::with(config, long_and_short);
    screen.resize(560.0, 400.0);
    let point = name_point(&mut screen, "a report");
    screen.move_to(point);
    rest(&mut screen, DELAY * 2);
    assert!(screen.shows(LONG.trim_end_matches(".txt")));
}

#[test]
fn a_shortened_value_of_a_column_is_shown_in_full() {
    let mut config = with_columns(&[Column::Name, Column::LinkTarget]);
    config.view.columns[1].width = 90.0;
    let mut screen = Screen::with(config, |home| {
        long_and_short(home);
        std::os::unix::fs::symlink(LONG, home.join("link")).unwrap();
    });
    assert!(screen.shows(LONG));
    let point = name_point(&mut screen, "…");
    screen.move_to(point);
    rest(&mut screen, DELAY * 2);
    let note = screen.bounds(ids::full_name());
    assert!(note.y > point.y);
}

fn head(screen: &mut Screen, column: Column) -> Point {
    let id = screen.app.pane().id;
    screen.bounds(ids::column(id, column)).center()
}

fn chosen(columns: &[ColumnWidth]) -> Vec<Column> {
    columns.iter().map(|entry| entry.column).collect()
}

fn carry(screen: &mut Screen, column: Column, to: Point) {
    let from = head(screen, column);
    screen.move_to(from);
    screen.press(Button::Left);
    screen.move_to(from + Vector::new(8.0, 0.0));
    screen.move_to(to);
}

#[test]
fn a_column_is_moved_by_dragging_its_header() {
    let mut screen = Screen::with(
        with_columns(&[Column::Name, Column::Size, Column::Modified, Column::Type]),
        sample,
    );
    let order = screen.names();
    let to = head(&mut screen, Column::Size) - Vector::new(10.0, 0.0);
    carry(&mut screen, Column::Type, to);
    assert_eq!(
        chosen(&screen.app.config.view.columns),
        [Column::Name, Column::Size, Column::Modified, Column::Type]
    );
    screen.release(Button::Left);
    let expected = [Column::Name, Column::Type, Column::Size, Column::Modified];
    assert_eq!(chosen(&screen.app.config.view.columns), expected);
    assert_eq!(screen.names(), order);
    assert_eq!(screen.app.pane().sort.key, SortKey::Name);
    let shown: Vec<f32> = expected
        .iter()
        .map(|column| head(&mut screen, *column).x)
        .collect();
    assert!(shown.is_sorted(), "{shown:?}");
    let to = head(&mut screen, Column::Modified) + Vector::new(400.0, 0.0);
    carry(&mut screen, Column::Name, to);
    screen.release(Button::Left);
    assert_eq!(
        chosen(&screen.app.config.view.columns),
        [Column::Type, Column::Size, Column::Modified, Column::Name]
    );
    screen.wait("the saved settings", |app| {
        std::fs::read_to_string(&app.env.config_file)
            .is_ok_and(|text| text.find("\"modified\"") < text.rfind("\"name\""))
    });
}

#[test]
fn the_name_stays_and_widths_have_limits() {
    let mut screen = Screen::with(with_columns(&[Column::Name, Column::Size]), sample);
    let id = screen.app.pane().id;
    for column in [Column::Name, Column::Size] {
        screen.send(Message::Pane(id, PaneMessage::ToggleColumn(column)));
        let columns = chosen(&screen.app.config.view.columns);
        assert!(columns.contains(&Column::Name), "{column:?}");
    }
    assert_eq!(chosen(&screen.app.config.view.columns), [Column::Name]);
    for (wish, allowed) in [(1.0e9, *COLUMN_WIDTH.end()), (-5.0, *COLUMN_WIDTH.start())] {
        let message = PaneMessage::ResizeColumn(Column::Name, wish);
        screen.send(Message::Pane(id, message));
        let width = screen.app.config.view.columns[0].width;
        assert!((width - allowed).abs() < 0.01, "{width}");
    }
}

#[test]
fn a_click_on_a_header_still_sorts() {
    let mut screen = Screen::with(with_columns(&[Column::Name, Column::Size]), sample);
    let point = head(&mut screen, Column::Size);
    screen.move_to(point);
    screen.press(Button::Left);
    screen.move_to(point + Vector::new(3.0, 1.0));
    screen.release(Button::Left);
    assert_eq!(screen.app.pane().sort.key, SortKey::Size);
    assert_eq!(
        chosen(&screen.app.config.view.columns),
        [Column::Name, Column::Size]
    );
}

#[test]
fn a_column_stays_when_it_is_dropped_at_its_place_or_cancelled() {
    let mut screen = Screen::with(
        with_columns(&[Column::Name, Column::Size, Column::Modified]),
        sample,
    );
    let columns = screen.app.config.view.columns.clone();
    let from = head(&mut screen, Column::Size);
    carry(&mut screen, Column::Size, from + Vector::new(20.0, 0.0));
    screen.release(Button::Left);
    assert_eq!(screen.app.pane().sort.key, SortKey::Name);
    let to = head(&mut screen, Column::Modified) + Vector::new(30.0, 0.0);
    carry(&mut screen, Column::Size, to);
    screen.key("escape");
    screen.release(Button::Left);
    assert_eq!(screen.app.config.view.columns, columns);
    assert_eq!(screen.app.pane().sort.key, SortKey::Name);
    screen.click_at(to, Button::Left);
    assert_eq!(screen.app.pane().sort.key, SortKey::Modified);
}

#[test]
fn columns_of_the_trash_are_moved_on_their_own() {
    let mut screen = Screen::with(details(), thrown_away);
    let columns = screen.app.config.view.columns.clone();
    let id = screen.app.pane().id;
    screen.app.navigate(id, Location::Trash);
    screen.command(Command::Reload);
    let to = head(&mut screen, Column::Location) - Vector::new(10.0, 0.0);
    carry(&mut screen, Column::Deleted, to);
    screen.release(Button::Left);
    assert_eq!(
        chosen(&screen.app.config.view.trash_columns),
        [
            Column::Name,
            Column::Deleted,
            Column::Location,
            Column::Size
        ]
    );
    assert_eq!(screen.app.config.view.columns, columns);
}

fn album(home: &Path) {
    write(home.join("Album/note.txt"), "x");
    for index in 0..6 {
        picture(&home.join(format!("Album/p{index}.png")), 60, 60);
    }
    picture(&home.join("One/only.png"), 90, 30);
    write(home.join("Plain/note.txt"), "x");
    std::os::unix::fs::symlink(home.join("Album"), home.join("Link")).unwrap();
}

pub fn asked_inside(screen: &Screen) -> Vec<String> {
    screen
        .performed
        .iter()
        .flat_map(|effect| match effect {
            Effect::Read(Wanted::Inside { folders, .. }) => folders.as_slice(),
            _ => &[],
        })
        .map(|entry| entry.name.clone())
        .collect()
}

fn previews(screen: &Screen, name: &str) -> usize {
    let pane = screen.app.pane();
    let folder = pane.find(&screen.path(name)).unwrap();
    screen.app.previews_inside(pane, folder).len()
}

fn red(colours: &[iced::Color]) -> usize {
    colours
        .iter()
        .filter(|colour| colour.r > 0.7 && colour.g < 0.25 && colour.b < 0.25)
        .count()
}

#[test]
fn folders_show_up_to_four_of_their_pictures_in_the_icon_view() {
    let mut screen = Screen::with(plain(), album);
    assert_eq!(previews(&screen, "Album"), 4);
    assert_eq!(previews(&screen, "One"), 1);
    for name in ["Plain", "Link"] {
        assert_eq!(previews(&screen, name), 0, "{name}");
        let id = ids::inside(&screen.path(name));
        assert!(!screen.is_shown(&id), "{name}");
    }
    for name in ["Album", "One"] {
        let area = screen.bounds(ids::inside(&screen.path(name)));
        let size = screen.app.pane().zoom as f32;
        assert!(area.width <= size && area.height <= size, "{area:?}");
        assert!(red(&screen.colours(area)) > 200, "{name}");
    }
    assert_eq!(asked_inside(&screen), ["Album", "One", "Plain"]);
    let area = screen.bounds(ids::inside(&screen.path("Album")));
    screen
        .app
        .change_config(|config| config.view.folder_previews = false);
    screen.send(Message::Nothing);
    assert_eq!(red(&screen.colours(area)), 0);
    assert_eq!(previews(&screen, "Album"), 0);
}

#[test]
fn pictures_inside_folders_are_only_read_when_they_can_be_seen() {
    let mut config = details();
    let mut screen = Screen::with(config.clone(), album);
    assert!(asked_inside(&screen).is_empty());
    screen.key("ctrl+1");
    assert_eq!(asked_inside(&screen).len(), 3);
    config.view.mode = ViewMode::Icons;
    config.view.thumbnails = false;
    let screen = Screen::with(config.clone(), album);
    assert!(asked_inside(&screen).is_empty());
    config.view.thumbnails = true;
    config.view.icon_size = 32;
    let screen = Screen::with(config, album);
    assert!(asked_inside(&screen).is_empty());
}

#[test]
fn the_pictures_on_a_folder_follow_its_contents() {
    let mut screen = Screen::with(plain(), album);
    screen.open_file("One");
    screen.select(&["only.png"]);
    screen.key("delete");
    screen.key("alt+up");
    assert_eq!(previews(&screen, "One"), 0);
    picture(&screen.path("Plain/new.png"), 50, 50);
    screen.key("f5");
    assert_eq!(previews(&screen, "Plain"), 1);
    picture(&screen.path("Plain/other.png"), 50, 50);
    let later = SystemTime::now() + Duration::from_secs(5);
    let plain = fs::File::open(screen.path("Plain")).unwrap();
    plain.set_modified(later).unwrap();
    screen.open_file("Album");
    screen.key("alt+up");
    assert_eq!(previews(&screen, "Plain"), 2);
}

#[test]
fn two_panes_that_know_a_folder_from_different_times_come_to_rest() {
    let mut screen = Screen::with(plain(), album);
    screen.key("f3");
    screen.go(screen.home());
    picture(&screen.path("Plain/new.png"), 50, 50);
    screen.go(screen.path("Album"));
    screen.go(screen.home());
    let known = |at: usize| {
        let entries = &screen.app.tab().panes[at].entries;
        let entry = entries.iter().find(|entry| entry.name == "Plain");
        entry.unwrap().modified
    };
    assert_ne!(known(0), known(1));
    assert_eq!(previews(&screen, "Plain"), 1);
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn details_pictures() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pictures");
    fs::create_dir_all(&folder).unwrap();
    for theme in ["dark", "light"] {
        for size in [11.0, 14.0, 24.0] {
            let mut config = plain();
            config.appearance.theme = theme.into();
            config.appearance.font_size = size;
            let mut screen = Screen::with(config.clone(), |home| {
                album(home);
                long_and_short(home);
                for index in 0..3 {
                    picture(&home.join(format!("Three/p{index}.png")), 60, 90);
                }
            });
            screen.system_icons();
            let point = name_point(&mut screen, "a report");
            screen.move_to(point);
            rest(&mut screen, DELAY * 2);
            screen.picture(folder.join(format!("details-icons-{theme}-{size}.png")));
            config.view.mode = ViewMode::Details;
            config.view.folder_sizes = FolderSizes::Size;
            config.view.columns = [
                Column::Name,
                Column::Size,
                Column::Dimensions,
                Column::Modified,
            ]
            .into_iter()
            .map(ColumnWidth::from)
            .collect();
            let mut screen = Screen::with(config.clone(), |home| {
                album(home);
                long_and_short(home);
                picture(&home.join("large.png"), 1920, 1080);
            });
            screen.system_icons();
            screen.resize(900.0, 600.0);
            let to = head(&mut screen, Column::Name) - Vector::new(20.0, 0.0);
            carry(&mut screen, Column::Size, to);
            screen.picture(folder.join(format!("details-carry-{theme}-{size}.png")));
            config.behaviour.trash_days = 30;
            let mut screen = Screen::with(config, thrown_away);
            screen.system_icons();
            let id = screen.app.pane().id;
            screen.app.navigate(id, Location::Trash);
            screen.command(Command::Reload);
            screen.picture(folder.join(format!("details-trash-{theme}-{size}.png")));
        }
    }
}

fn ring_on(screen: &mut Screen) -> Option<Column> {
    let id = screen.app.pane().id;
    [Column::Name, Column::Size, Column::Type, Column::Modified]
        .into_iter()
        .find(|column| screen.has_focus(&ids::column_button(id, *column)))
}

fn heads(screen: &Screen) -> Vec<Column> {
    chosen(&screen.app.config.view.columns)
}

fn width_of(screen: &mut Screen, column: Column) -> f32 {
    let id = screen.app.pane().id;
    screen.bounds(ids::column(id, column)).width
}

#[test]
fn the_headers_sort_and_move_by_key() {
    let mut screen = Screen::with(
        with_columns(&[Column::Name, Column::Size, Column::Type, Column::Modified]),
        sample,
    );
    enter(&mut screen, Part::Columns);
    assert_eq!(ring_on(&mut screen), Some(Column::Name));
    screen.key("right");
    assert_eq!(ring_on(&mut screen), Some(Column::Size));
    screen.key("enter");
    let sort = screen.app.pane().sort;
    assert_eq!((sort.key, sort.descending), (SortKey::Size, true));
    screen.key("space");
    assert!(!screen.app.pane().sort.descending);

    screen.key("shift+right");
    assert_eq!(
        heads(&screen),
        [Column::Name, Column::Type, Column::Size, Column::Modified]
    );
    assert_eq!(ring_on(&mut screen), Some(Column::Size));
    screen.key("shift+right");
    screen.key("shift+right");
    assert_eq!(heads(&screen)[3], Column::Size);
    for _ in 0..5 {
        screen.key("shift+left");
    }
    assert_eq!(
        heads(&screen),
        [Column::Size, Column::Name, Column::Type, Column::Modified]
    );
    assert_eq!(ring_on(&mut screen), Some(Column::Size));
    let (saved, _) = config::load(&screen.app.env.config_file).unwrap();
    assert_eq!(chosen(&saved.view.columns), heads(&screen));

    screen.key("delete");
    assert!(screen.app.dialogs.is_empty());
    screen.key("escape");
    assert_eq!(ring_on(&mut screen), None);
    screen.key("right");
    assert_eq!(heads(&screen)[0], Column::Size);
}

#[test]
fn the_width_of_a_column_changes_by_key() {
    let mut screen = Screen::with(
        with_columns(&[Column::Name, Column::Size, Column::Type]),
        sample,
    );
    enter(&mut screen, Part::Columns);
    let name = width_of(&mut screen, Column::Name);
    screen.key("ctrl+right");
    assert_eq!(width_of(&mut screen, Column::Name), name);
    screen.key("right");
    let size = width_of(&mut screen, Column::Size);
    screen.key("ctrl+right");
    screen.key("ctrl+right");
    assert_eq!(width_of(&mut screen, Column::Size), size + 20.0);
    screen.key("ctrl+left");
    assert_eq!(width_of(&mut screen, Column::Size), size + 10.0);
    let (saved, _) = config::load(&screen.app.env.config_file).unwrap();
    assert_eq!(saved.view.columns[1].width, size + 10.0);
    for _ in 0..200 {
        screen.key("ctrl+right");
    }
    assert!(width_of(&mut screen, Column::Name) >= 100.0);
    assert_eq!(heads(&screen).len(), 3);
    for _ in 0..200 {
        screen.key("ctrl+left");
    }
    assert!(width_of(&mut screen, Column::Size) >= *COLUMN_WIDTH.start());
}

#[test]
fn the_menu_key_shows_the_columns_to_choose() {
    let mut screen = Screen::with(with_columns(&[Column::Name, Column::Size]), sample);
    enter(&mut screen, Part::Columns);
    screen.key("menu");
    assert!(labels(&screen).contains(&"Type".to_string()));
    screen.choose("Type");
    assert_eq!(heads(&screen), [Column::Name, Column::Size, Column::Type]);
}

#[test]
fn a_header_of_the_pane_without_the_keys_can_be_clicked_and_dragged() {
    let mut screen = Screen::with(
        with_columns(&[Column::Name, Column::Size, Column::Type]),
        sample,
    );
    screen.resize(1600.0, 800.0);
    screen.command(Command::SplitView);
    let [left, right] = [0, 1].map(|at| screen.app.tab().panes[at].id);
    let other = if screen.app.pane().id == left {
        right
    } else {
        left
    };
    let size = screen.bounds(ids::column(other, Column::Size)).center();
    screen.click_at(size, Button::Left);
    let pane = screen.app.tab().panes.iter().find(|pane| pane.id == other);
    assert_eq!(pane.unwrap().sort.key, SortKey::Size);
    let other = if screen.app.pane().id == left {
        right
    } else {
        left
    };
    let from = screen.bounds(ids::column(other, Column::Type)).center();
    let to = screen.bounds(ids::column(other, Column::Size)).center() - Vector::new(10.0, 0.0);
    screen.move_to(from);
    screen.press(Button::Left);
    screen.move_to(from - Vector::new(8.0, 0.0));
    screen.move_to(to);
    screen.release(Button::Left);
    assert_eq!(heads(&screen), [Column::Name, Column::Type, Column::Size]);
}

#[test]
fn the_split_moves_by_key() {
    let mut screen = Screen::with(plain(), sample);
    screen.key("ctrl+alt+right");
    assert_eq!(screen.app.tab().ratio, 0.5);
    screen.key("f3");
    screen.key("ctrl+alt+right");
    assert!((screen.app.tab().ratio - 0.55).abs() < 0.001);
    for _ in 0..20 {
        screen.key("ctrl+alt+left");
    }
    assert!((screen.app.tab().ratio - 0.15).abs() < 0.001);
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn picture_of_the_ring_on_a_header() {
    let mut screen = Screen::with(
        with_columns(&[Column::Name, Column::Size, Column::Type, Column::Modified]),
        sample,
    );
    enter(&mut screen, Part::Columns);
    screen.key("right");
    screen.picture("target/pictures/header-ring.png");
}
