use crate::support::{Screen, plain, write};
use iced::Point;
use iced::mouse::Button;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use zestfiles::app::App;
use zestfiles::app::Start;
use zestfiles::app::effect::Effect;
use zestfiles::app::ids;
use zestfiles::app::message::{Message, TabMessage};
use zestfiles::app::pane::Status;
use zestfiles::app::space::{SpaceMessage, SpotKind, Work};
use zestfiles::app::windows::WindowMessage;
use zestfiles::ui::focus::Part;
use zestfiles::ui::space::chart::Rings;
use zestfiles_core::chooser::Mode;
use zestfiles_core::config::{Config, ToolbarItem, ViewMode};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::session::Session;
use zestfiles_core::space::{Progress, What};
use zestfiles_core::view::SortKey;

const KIB: usize = 1024;

fn fill(path: impl AsRef<Path>, kib: usize) {
    let bytes: Vec<u8> = (0..kib * KIB)
        .map(|at| (at as u32).wrapping_mul(2_654_435_761).to_be_bytes()[1])
        .collect();
    write(path, bytes);
}

fn tree(home: &Path) {
    fill(home.join("films/old/long.mkv"), 900);
    fill(home.join("films/short.mkv"), 300);
    fill(home.join("music/song.flac"), 500);
    fill(home.join("picture.png"), 200);
    write(home.join("a note.txt"), "short\n");
    fs::create_dir(home.join("empty")).unwrap();
}

fn screen_with(config: Config) -> Screen {
    Screen::with(config, tree)
}

fn started() -> Screen {
    let mut screen = screen_with(plain());
    screen.key("ctrl+4");
    screen
}

fn scans(screen: &Screen) -> usize {
    screen
        .performed
        .iter()
        .filter(
            |effect| matches!(effect, Effect::Space(work) if matches!(**work, Work::Scan { .. })),
        )
        .count()
}

fn slice_point(screen: &mut Screen, find: impl Fn(&Path, SpotKind) -> bool) -> Point {
    let id = screen.app.pane().id;
    let area = screen.bounds(ids::map(id));
    let pane = screen.app.pane();
    let map = pane.map.as_ref().expect("disk usage is shown");
    let (scan, shown) = map.shown(pane.mapped_folder().unwrap()).expect("a count");
    let rings = Rings::within(area.size());
    let slice = rings
        .slices(scan, shown)
        .into_iter()
        .find(|slice| {
            let spot = zestfiles::app::space::Spot::of(scan, slice.what, slice.bytes);
            find(&spot.path, spot.kind)
        })
        .expect("a part of the chart");
    let middle = rings.middle(&slice);
    Point::new(area.x + middle.x, area.y + middle.y)
}

fn part(screen: &mut Screen, name: &str) -> Point {
    let path = screen.path(name);
    slice_point(screen, |at, kind| at == path && kind != SpotKind::Rest)
}

fn centre(screen: &mut Screen) -> Point {
    let id = screen.app.pane().id;
    screen.bounds(ids::map(id)).center()
}

fn follow(screen: &mut Screen, act: impl FnOnce(&mut App)) {
    act(&mut screen.app);
    screen.pump();
    screen.settle();
}

fn visit(screen: &mut Screen, location: Location) {
    let id = screen.app.pane().id;
    follow(screen, |app| app.navigate(id, location));
}

fn here(screen: &Screen) -> Location {
    screen.app.pane().location().clone()
}

fn folder(screen: &Screen, name: &str) -> Location {
    Location::Path(screen.path(name))
}

#[test]
fn the_largest_items_come_first_with_their_size_on_disk() {
    let mut screen = screen_with(plain());
    assert_ne!(screen.names()[1], "music");
    screen.key("ctrl+4");
    assert_eq!(
        screen.names()[..4],
        ["films", "music", "picture.png", "a note.txt"]
    );
    let pane = screen.app.pane();
    let taken = |name: &str| pane.share(&screen.path(name)).unwrap().bytes;
    assert!(taken("films") >= 1200 * KIB as u64);
    assert!(taken("films") < 1300 * KIB as u64);
    assert_eq!(taken("empty"), 0);
    let text = zestfiles_core::format::size(taken("films"), screen.app.config.view.units);
    assert!(screen.shows(&text));
    assert!(screen.shows("Largest files"));
}

#[test]
fn closing_brings_the_old_view_back_and_saves_nothing() {
    let mut config = plain();
    config.view.mode = ViewMode::Icons;
    let mut screen = screen_with(config);
    let names = screen.names();
    let sort = screen.app.pane().sort;
    screen.key("ctrl+4");
    assert_eq!(screen.app.pane().mode, ViewMode::Details);
    screen.click("Name");
    assert_ne!(screen.app.pane().sort, sort);
    screen.key("ctrl+4");
    assert!(screen.app.pane().map.is_none());
    assert_eq!(screen.app.pane().mode, ViewMode::Icons);
    assert_eq!(screen.app.pane().sort, sort);
    assert_eq!(screen.names(), names);
    assert!(screen.app.session.folders.is_empty());
    assert!(!screen.shows("Largest files"));
}

#[test]
fn choosing_another_view_closes_it() {
    let mut screen = started();
    screen.key("ctrl+1");
    assert!(screen.app.pane().map.is_none());
    assert_eq!(screen.app.pane().mode, ViewMode::Icons);
}

#[test]
fn a_click_on_a_folder_opens_it_and_the_centre_goes_up_without_counting_again() {
    let mut screen = started();
    assert_eq!(scans(&screen), 1);
    let films = part(&mut screen, "films");
    screen.click_at(films, Button::Left);
    assert_eq!(here(&screen), folder(&screen, "films"));
    assert_eq!(screen.names(), ["old", "short.mkv"]);
    let middle = centre(&mut screen);
    screen.click_at(middle, Button::Left);
    assert_eq!(here(&screen), Location::Path(screen.home()));
    assert_eq!(screen.selected(), ["films"]);
    let inner = part(&mut screen, "films/old");
    screen.click_at(inner, Button::Left);
    assert_eq!(here(&screen), folder(&screen, "films/old"));
    assert_eq!(scans(&screen), 1);
    screen.key("alt+left");
    assert!(screen.app.pane().map.is_some());
    assert_eq!(scans(&screen), 1);
}

#[test]
fn a_click_on_a_file_selects_it() {
    let mut screen = started();
    let picture = part(&mut screen, "picture.png");
    screen.click_at(picture, Button::Left);
    assert_eq!(screen.selected(), ["picture.png"]);
    assert_eq!(here(&screen), Location::Path(screen.home()));
    let long = part(&mut screen, "films/old/long.mkv");
    screen.click_at(long, Button::Left);
    assert_eq!(here(&screen), folder(&screen, "films/old"));
    assert_eq!(screen.selected(), ["long.mkv"]);
}

#[test]
fn a_press_that_ends_elsewhere_does_nothing() {
    let mut screen = started();
    let films = part(&mut screen, "films");
    screen.move_to(films);
    screen.press(Button::Left);
    let middle = centre(&mut screen);
    screen.move_to(middle);
    screen.release(Button::Left);
    assert_eq!(here(&screen), Location::Path(screen.home()));
}

#[test]
fn the_pointer_names_the_part_below_it() {
    let mut screen = started();
    assert!(screen.shows_part("5 files"));
    let song = part(&mut screen, "music/song.flac");
    screen.move_to(song);
    assert!(screen.shows("music/song.flac"));
    assert!(screen.shows_part("26%"));
    let films = part(&mut screen, "films");
    screen.move_to(films);
    assert!(screen.shows_part("63%, 2 files"));
    let away = screen.empty_point();
    screen.move_to(away);
    assert!(screen.app.pane().map.as_ref().unwrap().hovered.is_none());
    screen.select(&["music"]);
    screen.pump();
    assert!(screen.shows_part("26%, 1 file"));
}

#[test]
fn right_and_middle_clicks_work_on_the_chart() {
    let mut screen = started();
    let films = part(&mut screen, "films");
    screen.click_at(films, Button::Right);
    assert_eq!(screen.selected(), ["films"]);
    assert!(screen.app.menu.as_ref().unwrap().find("Rename…").is_some());
    screen.key("escape");
    let old = part(&mut screen, "films/old");
    screen.click_at(old, Button::Right);
    let menu = screen.app.menu.as_ref().unwrap();
    assert!(menu.find("Open in new tab").is_some());
    screen.choose("Disk usage");
    assert_eq!(here(&screen), folder(&screen, "films/old"));
    screen.key("alt+left");
    let long = part(&mut screen, "films/old/long.mkv");
    screen.click_at(long, Button::Right);
    screen.choose("Show in folder");
    assert_eq!(screen.selected(), ["long.mkv"]);
    screen.key("alt+left");
    let middle = centre(&mut screen);
    screen.click_at(middle, Button::Right);
    assert!(screen.selected().is_empty());
    assert!(
        screen
            .app
            .menu
            .as_ref()
            .unwrap()
            .find("New folder")
            .is_some()
    );
    screen.key("escape");
    let music = part(&mut screen, "music");
    screen.click_at(music, Button::Middle);
    assert_eq!(screen.app.tabs.len(), 2);
}

#[test]
fn the_largest_files_of_all_folders_are_listed() {
    let mut screen = started();
    screen.click("Largest files");
    assert_eq!(here(&screen), Location::Largest(screen.home()));
    assert_eq!(
        screen.names(),
        [
            "long.mkv",
            "song.flac",
            "short.mkv",
            "picture.png",
            "a note.txt"
        ]
    );
    assert_eq!(scans(&screen), 1);
    assert!(screen.shows_part("films/old"));
    let music = part(&mut screen, "music");
    screen.click_at(music, Button::Left);
    assert_eq!(here(&screen), Location::Largest(screen.path("music")));
    assert_eq!(screen.names(), ["song.flac"]);
    let middle = centre(&mut screen);
    screen.click_at(middle, Button::Left);
    assert_eq!(here(&screen), Location::Largest(screen.home()));
    screen.click("Folders");
    assert_eq!(here(&screen), Location::Path(screen.home()));
    assert_eq!(scans(&screen), 1);
}

#[test]
fn the_largest_files_can_be_asked_for_at_once_and_typed_as_an_address() {
    let mut screen = screen_with(plain());
    screen.command(Command::LargestFiles);
    assert_eq!(here(&screen), Location::Largest(screen.home()));
    assert_eq!(screen.names()[0], "long.mkv");
    screen.key("ctrl+4");
    assert_eq!(here(&screen), Location::Path(screen.home()));
    assert!(screen.app.pane().map.is_none());
    let id = screen.app.pane().id;
    let text = format!("largest:{}", screen.path("films").display());
    follow(&mut screen, |app| app.go_input(id, &text));
    assert_eq!(screen.names(), ["long.mkv", "short.mkv"]);
    screen.key("alt+up");
    assert_eq!(here(&screen), folder(&screen, "films"));
    assert!(screen.app.pane().map.is_some());
}

#[test]
fn deleted_and_new_files_change_the_sizes() {
    let mut screen = started();
    let before = screen
        .app
        .pane()
        .share(&screen.path("films"))
        .unwrap()
        .bytes;
    screen.select(&["music"]);
    screen.key("delete");
    screen.wait("the folder to go", |app| {
        app.pane().map.as_ref().is_some_and(|map| {
            let (scan, id) = map.shown(app.pane().folder().unwrap()).unwrap();
            scan.folder(id).total.files == 4
        })
    });
    assert_eq!(scans(&screen), 1);
    fill(screen.path("films/more.mkv"), 700);
    let films = screen.path("films");
    follow(&mut screen, |app| {
        app.reload_showing(std::slice::from_ref(&films), &[]);
    });
    let after = screen.app.pane().share(&films).unwrap().bytes;
    assert!(after >= before + 700 * KIB as u64);
    assert_eq!(scans(&screen), 1);
}

#[test]
fn changes_of_other_programs_are_followed() {
    let mut screen = started();
    fill(screen.path("another.iso"), 2500);
    screen.wait("the new file to be counted", |app| {
        let pane = app.pane();
        pane.entry(0)
            .and_then(|entry| Some((entry, pane.taken(entry)?)))
            .is_some_and(|(entry, bytes)| entry.name == "another.iso" && bytes >= 2500 * KIB as u64)
    });
    screen.click("Largest files");
    assert_eq!(screen.names()[..2], ["another.iso", "long.mkv"]);
    fs::remove_file(screen.path("films/old/long.mkv")).unwrap();
    screen.wait("the file to leave the list", |app| {
        let pane = app.pane();
        let listed = (0..pane.len()).filter_map(|at| pane.entry(at));
        listed.into_iter().all(|entry| entry.name != "long.mkv")
    });
    screen.click("Folders");
    screen.wait("the folder to get smaller", |app| {
        let pane = app.pane();
        let films = app.env.home.join("films");
        pane.share(&films)
            .is_some_and(|share| share.bytes < 400 * KIB as u64)
    });
    assert_eq!(scans(&screen), 1);
}

#[test]
fn reloading_counts_the_shown_folder_again() {
    let mut screen = started();
    screen.go(screen.path("films"));
    fill(screen.path("films/old/new.mkv"), 1500);
    screen.key("f5");
    assert_eq!(scans(&screen), 2);
    let pane = screen.app.pane();
    let map = pane.map.as_ref().unwrap();
    let (scan, id) = map.shown(&screen.home()).unwrap();
    assert!(scan.folder(id).total.bytes > 3300 * KIB as u64);
    let id = pane.id;
    follow(&mut screen, |app| app.go_up(id));
    assert_eq!(scans(&screen), 2);
    assert_eq!(screen.names()[0], "films");
}

#[test]
fn it_ends_where_nothing_can_be_counted_and_counts_other_folders_anew() {
    let mut screen = started();
    let outside = screen.folder.path().join("elsewhere");
    fill(outside.join("file"), 100);
    screen.go(&outside);
    assert_eq!(scans(&screen), 2);
    assert!(screen.app.pane().shows_map());
    assert_eq!(screen.names(), ["file"]);
    visit(&mut screen, Location::Trash);
    assert!(screen.app.pane().map.is_none());
    assert_eq!(screen.app.pane().sort.key, SortKey::Deleted);
    assert_eq!(screen.app.pane().mode, screen.app.config.view.mode);
    assert!(!screen.shows("Largest files"));
    screen.key("ctrl+4");
    assert_eq!(
        screen.toasts(),
        ["Open a folder to see what takes up space in it"]
    );
}

#[test]
fn folders_without_access_are_named_and_others_say_why_they_fail() {
    let mut screen = Screen::with(plain(), |home| {
        tree(home);
        fill(home.join("closed/file"), 100);
        fs::set_permissions(home.join("closed"), fs::Permissions::from_mode(0o000)).unwrap();
    });
    screen.key("ctrl+4");
    assert!(screen.shows("No access"));
    assert!(screen.shows("1 folder without access"));
    visit(&mut screen, Location::Largest("/proc".into()));
    assert!(matches!(screen.app.pane().status, Status::Failed(_)));
    assert!(screen.shows_part("take up no space on a disk"));
    assert_eq!(scans(&screen), 2);
    let closed = screen.path("closed");
    fs::set_permissions(closed, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn a_search_hides_the_chart_until_it_ends() {
    let mut screen = started();
    screen.key("ctrl+f");
    screen.write("mkv");
    screen.settle();
    assert!(!screen.app.pane().shows_map());
    let mut names = screen.names();
    names.sort();
    assert_eq!(names, ["long.mkv", "short.mkv"]);
    screen.key("escape");
    screen.key("escape");
    screen.settle();
    assert!(screen.app.pane().shows_map());
    assert_eq!(screen.names()[0], "films");
    assert_eq!(scans(&screen), 1);
}

#[test]
fn the_menus_the_toolbar_and_the_free_space_lead_to_it() {
    let mut screen = screen_with(plain());
    screen.select(&["films"]);
    screen.menu_on("films");
    screen.choose("Disk usage");
    assert_eq!(here(&screen), folder(&screen, "films"));
    assert!(screen.app.pane().shows_map());
    screen.command(Command::DiskUsage);
    screen.menu_on_background();
    screen.choose("Disk usage");
    assert!(screen.app.pane().shows_map());
    screen.menu_on("old");
    screen.choose("Disk usage");
    assert_eq!(here(&screen), folder(&screen, "films/old"));
    screen.click_id(zestfiles::ui::statusbar::space_id());
    assert!(screen.app.pane().map.is_none());
    screen.click_id(zestfiles::ui::statusbar::space_id());
    assert!(screen.app.pane().shows_map());
}

#[test]
fn sizes_of_a_selection_are_the_sizes_on_disk() {
    let mut screen = started();
    screen.select(&["films", "music"]);
    screen.pump();
    let pane = screen.app.pane();
    let bytes = ["films", "music"]
        .iter()
        .map(|name| pane.share(&screen.path(name)).unwrap().bytes)
        .sum();
    let text = zestfiles_core::format::size(bytes, screen.app.config.view.units);
    assert!(screen.shows(&format!("2 folders selected, {text}")));
}

#[test]
fn colours_stay_with_their_folder_when_the_order_changes() {
    let mut screen = started();
    let hue = |screen: &Screen, name: &str| {
        let map = screen.app.pane().map.as_ref().unwrap();
        map.hue_of(&screen.path(name))
    };
    assert_eq!(hue(&screen, "films"), Some(0));
    assert_eq!(hue(&screen, "music/song.flac"), Some(1));
    fill(screen.path("music/longer.flac"), 2000);
    screen.key("f5");
    assert_eq!(screen.names()[..2], ["music", "films"]);
    assert_eq!(hue(&screen, "films"), Some(0));
    assert_eq!(hue(&screen, "music"), Some(1));
}

#[test]
fn small_items_are_one_part_of_the_chart() {
    let mut screen = Screen::with(plain(), |home| {
        fill(home.join("large"), 2000);
        for at in 0..60 {
            write(home.join(format!("small {at}")), "text\n");
        }
    });
    screen.key("ctrl+4");
    let rest = slice_point(&mut screen, |_, kind| kind == SpotKind::Rest);
    screen.move_to(rest);
    assert!(screen.shows_part("60 smaller items in "));
    screen.click_at(rest, Button::Left);
    assert_eq!(here(&screen), Location::Path(screen.home()));
}

#[test]
fn it_fits_into_small_windows_and_split_views() {
    let mut screen = started();
    for (width, height) in [(1200.0, 800.0), (640.0, 700.0), (360.0, 480.0)] {
        screen.resize(width, height);
        screen.settle();
        let id = screen.app.pane().id;
        let chart = screen.bounds(ids::map(id));
        let list = screen.bounds(ids::files(id));
        assert!(chart.width > 100.0 && chart.height > 40.0, "{chart:?}");
        assert!(list.width > 150.0 && list.height > 60.0, "{list:?}");
        assert!(chart.intersection(&list).is_none());
        assert!(chart.y < list.y + list.height);
        assert_eq!(list.x > chart.x + chart.width, width > 1000.0);
    }
    screen.resize(1400.0, 800.0);
    screen.key("f3");
    screen.key("ctrl+4");
    assert_eq!(screen.app.tab().panes.len(), 2);
    assert!(screen.app.tab().panes.iter().all(|pane| pane.shows_map()));
    let first = screen.app.tab().panes[0].id;
    let films = {
        let area = screen.bounds(ids::map(first));
        let pane = &screen.app.tab().panes[0];
        let map = pane.map.as_ref().unwrap();
        let (scan, shown) = map.shown(pane.folder().unwrap()).unwrap();
        let rings = Rings::within(area.size());
        let slices = rings.slices(scan, shown);
        let films = scan.what(&screen.path("films")).unwrap();
        assert!(matches!(films, What::Folder(_)));
        let slice = slices.iter().find(|slice| slice.what == films).unwrap();
        let middle = rings.middle(slice);
        Point::new(area.x + middle.x, area.y + middle.y)
    };
    screen.click_at(films, Button::Left);
    assert_eq!(screen.app.pane().id, first);
    assert_eq!(here(&screen), folder(&screen, "films"));
}

#[test]
fn hidden_files_are_shown_and_counted() {
    let mut screen = Screen::with(plain(), |home| {
        tree(home);
        fill(home.join(".cache/data"), 3000);
    });
    assert!(!screen.names().contains(&".cache".to_string()));
    screen.key("ctrl+4");
    assert_eq!(screen.names()[0], ".cache");
    screen.key("ctrl+4");
    assert!(!screen.names().contains(&".cache".to_string()));
}

#[test]
fn the_list_starts_at_the_top_and_returns_to_the_selection() {
    let mut screen = Screen::with(plain(), |home| {
        for at in 0..200 {
            write(home.join(format!("file {at:03}")), "text\n");
        }
        fill(home.join("the last one"), 500);
    });
    screen.key("end");
    assert!(screen.app.pane().offset > 0.0);
    screen.key("ctrl+4");
    assert_eq!(screen.app.pane().offset, 0.0);
    assert_eq!(screen.names()[0], "the last one");
    assert_eq!(screen.selected(), ["the last one"]);
    screen.key("ctrl+4");
    assert!(screen.app.pane().offset > 0.0);
    let point = screen.file_point("the last one");
    let id = screen.app.pane().id;
    assert!(screen.bounds(ids::files(id)).contains(point));
}

#[test]
fn a_long_count_shows_how_far_it_is_and_stops_when_it_is_closed() {
    let mut screen = screen_with(plain());
    screen.hold_back(|effect| matches!(effect, Effect::Space(_)));
    screen.key("ctrl+4");
    let id = screen.app.pane().id;
    let control = match &screen.held[..] {
        [Effect::Space(work)] => match &**work {
            Work::Scan {
                control, number, ..
            } => (control.clone(), *number),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let (control, number) = control;
    let progress = Progress {
        files: 1234,
        bytes: 5 * 1024 * 1024,
    };
    screen.send(Message::Space(id, SpaceMessage::Counted(number, progress)));
    assert!(screen.shows("1,234 files"));
    assert!(screen.shows("Counting the files"));
    assert!(screen.shows("…"));
    screen.go(screen.path("films"));
    assert!(!control.is_cancelled());
    assert_eq!(screen.held.len(), 1);
    screen.key("ctrl+4");
    assert!(control.is_cancelled());
    screen.let_go();
    assert!(screen.app.pane().map.is_none());
}

#[test]
fn a_file_dialog_does_not_offer_it() {
    let mut screen = crate::chooser::choosing(crate::chooser::mode(Mode::Open));
    screen.key("ctrl+4");
    assert!(screen.app.pane().map.is_none());
    screen.command(Command::LargestFiles);
    assert!(screen.app.pane().map.is_none());
    screen.menu_on_background();
    let menu = screen.app.menu.as_ref().unwrap();
    assert!(menu.find("Largest files").is_none());
}

#[test]
fn the_keyboard_reaches_the_buttons_above_the_chart() {
    let mut screen = started();
    crate::keys::enter(&mut screen, Part::Space);
    screen.key("right");
    screen.key("enter");
    assert_eq!(here(&screen), Location::Largest(screen.home()));
    crate::keys::enter(&mut screen, Part::Space);
    screen.key("end");
    screen.key("enter");
    assert!(screen.app.pane().map.is_none());
}

#[test]
fn a_moved_tab_keeps_it() {
    let mut screen = started();
    screen.command(Command::NewTab);
    screen.send(Message::Tab(TabMessage::Select(0)));
    screen.send(Message::Window(WindowMessage::MoveTab(0)));
    let tab = crate::windows::moved(&screen);
    let arrived = Screen::start(
        plain(),
        Session::default(),
        |_| {},
        |_| Start {
            fresh: true,
            tab: Some(Box::new(tab)),
            ..Start::default()
        },
    );
    assert!(arrived.app.pane().shows_map());
    assert_eq!(scans(&arrived), 1);
}

#[test]
fn going_back_to_the_largest_files_shows_them_again() {
    let mut screen = started();
    screen.click("Largest files");
    screen.key("ctrl+4");
    assert!(screen.app.pane().map.is_none());
    screen.key("alt+left");
    assert_eq!(here(&screen), Location::Largest(screen.home()));
    assert!(screen.app.pane().shows_map());
    assert_eq!(screen.names()[0], "long.mkv");
    assert_eq!(scans(&screen), 2);
}

#[test]
fn a_button_can_be_put_into_the_toolbar() {
    let mut config = plain();
    config.interface.toolbar = vec![ToolbarItem::DiskUsage, ToolbarItem::Location];
    let mut screen = screen_with(config);
    let bar = screen.bounds(Part::Toolbar.id());
    let point = Point::new(bar.x + 20.0, bar.center_y());
    screen.click_at(point, Button::Left);
    assert!(screen.app.pane().shows_map());
    screen.click_at(point, Button::Left);
    assert!(screen.app.pane().map.is_none());
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn pictures() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pictures");
    for theme in ["dark", "light"] {
        let mut config = plain();
        config.appearance.theme = theme.into();
        let mut screen = Screen::with(config, |home| {
            tree(home);
            for (at, name) in ["games", "projects", "backup", "virtual machines", "mail"]
                .iter()
                .enumerate()
            {
                for (deep, inner) in ["one", "two", "three/deep/er", "four"].iter().enumerate() {
                    fill(
                        home.join(name).join(inner).join("data.bin"),
                        90 * (at + 1) / (deep + 1),
                    );
                    fill(
                        home.join(name).join(inner).join("more.bin"),
                        40 * (deep + 1),
                    );
                }
            }
            for at in 0..40 {
                fill(home.join(format!("notes/{at}.txt")), 4);
            }
            for at in 0..6 {
                fill(home.join(format!("disc {at}.iso")), 60 + at * 25);
            }
        });
        screen.system_icons();
        screen.resize(1200.0, 760.0);
        screen.key("ctrl+4");
        screen.picture(folder.join(format!("space-{theme}.png")));
        let games = part(&mut screen, "games/three");
        screen.move_to(games);
        screen.select(&["virtual machines"]);
        screen.picture(folder.join(format!("space-hover-{theme}.png")));
        screen.click("Largest files");
        screen.select(&["long.mkv"]);
        screen.picture(folder.join(format!("space-largest-{theme}.png")));
        screen.resize(620.0, 760.0);
        screen.settle();
        screen.picture(folder.join(format!("space-narrow-{theme}.png")));
    }
}
