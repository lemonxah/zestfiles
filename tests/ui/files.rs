use crate::support::{Screen, plain, sample, write};
use iced::keyboard::Modifiers;
use iced::mouse::Button;
use iced::{Color, Event, Point, Rectangle, Vector, window};
use iced_test::selector::Candidate;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use zestfiles::app::effect::Effect;
use zestfiles::app::message::{DropZone, Message, PaneMessage};
use zestfiles::app::{App, ids};
use zestfiles::ui::icons::Icons;
use zestfiles_core::config::{Column, ColumnWidth, Config, FolderSizes, ViewMode};
use zestfiles_core::icons::IconTheme;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::search::Query;
use zestfiles_core::vcs::{Repository, Status};
use zestfiles_core::view::{GroupKey, SortKey};
use zestfiles_core::{format, properties};

const MODES: [ViewMode; 3] = [ViewMode::Icons, ViewMode::Compact, ViewMode::Details];
const THEMES: [&str; 2] = ["dark", "light"];
const LONG: &str = "a-very-long-name-without-any-spaces-that-goes-on-and-on-until-the-end.json";
const WORDS: &str = "A long name with many words in it so that it needs more than two lines.docx";

fn config(mode: ViewMode) -> Config {
    let mut config = plain();
    config.view.mode = mode;
    config.interface.status_bar = false;
    config
}

fn with_columns(columns: &[Column]) -> Config {
    let mut config = config(ViewMode::Details);
    config.view.columns = columns.iter().copied().map(ColumnWidth::from).collect();
    config
}

fn open(mode: ViewMode) -> Screen {
    Screen::with(config(mode), sample)
}

fn many(count: usize) -> impl FnOnce(&Path) {
    move |home| {
        for index in 0..count {
            write(home.join(format!("file {index:04}.txt")), "");
        }
    }
}

fn odd(home: &Path) {
    sample(home);
    for name in [
        LONG,
        WORDS,
        "line\nbreak.txt",
        "quote \"double\" and 'single'.txt",
        "emoji 🎉👨‍👩‍👧 naïve 日本語のとても長いファイル名.txt",
        "tab\there and \u{202e}turned.txt",
    ] {
        write(home.join(name), "x");
    }
    write(home.join(OsStr::from_bytes(b"bad \xff bytes.txt")), "x");
}

fn pane_id(screen: &Screen) -> u64 {
    screen.app.pane().id
}

fn tell(screen: &mut Screen, message: PaneMessage) {
    let id = pane_id(screen);
    screen.send(Message::Pane(id, message));
}

fn list(screen: &mut Screen) -> Rectangle {
    let id = pane_id(screen);
    screen.bounds(ids::files(id))
}

fn zone(screen: &mut Screen) -> Rectangle {
    let id = pane_id(screen);
    screen.zone(&DropZone::Pane(id))
}

fn cell(screen: &mut Screen, name: &str) -> Rectangle {
    let list = list(screen);
    let pane = screen.app.pane();
    let index = (0..pane.len())
        .find(|index| pane.entry(*index).is_some_and(|entry| entry.name == name))
        .unwrap_or_else(|| panic!("{name} is not listed"));
    let rect = pane.geometry(&screen.app.config).rect(index).unwrap();
    Rectangle {
        x: list.x + rect.x,
        y: list.y + rect.y - pane.offset,
        ..rect
    }
}

fn texts_in(screen: &mut Screen, area: Rectangle) -> Vec<(String, Rectangle)> {
    let mut texts: Vec<_> = screen
        .texts()
        .into_iter()
        .filter(|(text, bounds)| !text.is_empty() && area.contains(bounds.center()))
        .collect();
    texts.sort_by(|(_, a), (_, b)| (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap());
    texts
}

fn words(screen: &mut Screen, area: Rectangle) -> Vec<String> {
    texts_in(screen, area)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

fn on_item(screen: &mut Screen, name: &str) -> Vec<String> {
    let area = cell(screen, name);
    words(screen, area)
}

fn shown(screen: &mut Screen) -> Vec<String> {
    let area = zone(screen);
    words(screen, area)
}

fn press_text(screen: &mut Screen, text: &str) {
    let area = zone(screen);
    let (_, bounds) = texts_in(screen, area)
        .into_iter()
        .find(|(known, _)| known == text)
        .unwrap_or_else(|| panic!("“{text}” is not in the file area"));
    screen.click_at(bounds.center(), Button::Left);
}

fn built(screen: &mut Screen) -> Vec<(String, Rectangle)> {
    let area = zone(screen);
    let top = list(screen).y;
    let offset = screen.app.pane().offset;
    screen
        .find_all(|candidate| match candidate {
            Candidate::Text {
                content, bounds, ..
            } => Some((content.to_string(), bounds)),
            _ => None,
        })
        .into_iter()
        .filter(|(_, bounds)| {
            bounds.y >= area.y && (area.x..area.x + area.width).contains(&bounds.center_x())
        })
        .map(|(text, bounds)| {
            let by = if bounds.y >= top { offset } else { 0.0 };
            (text, bounds - Vector::new(0.0, by))
        })
        .collect()
}

fn has_mark(screen: &mut Screen, mark: &str, name: &str) -> bool {
    let path = screen.path(name);
    screen.is_shown(&ids::mark(mark, &path))
}

fn mark(screen: &mut Screen, mark: &str, name: &str) -> Rectangle {
    let path = screen.path(name);
    screen.bounds(ids::mark(mark, &path))
}

fn drag_to(screen: &mut Screen, name: &str, point: Point) {
    let from = screen.file_point(name);
    screen.move_to(from);
    screen.press(Button::Left);
    screen.move_to(point);
    screen.move_to(point + Vector::new(1.0, 0.0));
}

fn later(screen: &mut Screen, by: Duration) {
    screen.interact(Event::Window(window::Event::RedrawRequested(
        Instant::now() + by,
    )));
}

struct Picture {
    pixels: image::RgbaImage,
}

type Rgb = [u8; 3];

fn picture(screen: &mut Screen) -> Picture {
    let path = screen.folder.path().join("picture.png");
    screen.picture(&path);
    Picture {
        pixels: image::open(path).unwrap().to_rgba8(),
    }
}

impl Picture {
    fn at(&self, point: Point) -> Rgb {
        let [red, green, blue, _] = self.pixels.get_pixel(point.x as u32, point.y as u32).0;
        [red, green, blue]
    }

    fn within(&self, area: Rectangle) -> impl Iterator<Item = (Point, Rgb)> + '_ {
        let right = (area.x + area.width).min(self.pixels.width() as f32) as u32;
        let bottom = (area.y + area.height).min(self.pixels.height() as f32) as u32;
        (area.y.max(0.0) as u32..bottom).flat_map(move |y| {
            (area.x.max(0.0) as u32..right).map(move |x| {
                let point = Point::new(x as f32, y as f32);
                (point, self.at(point))
            })
        })
    }

    fn ink(&self, area: Rectangle, back: Rgb) -> Option<Rectangle> {
        self.within(area)
            .filter(|(_, colour)| distance(*colour, back) > 24)
            .map(|(point, _)| Rectangle::new(point, iced::Size::new(1.0, 1.0)))
            .reduce(|a, b| a.union(&b))
    }

    fn contrast(&self, area: Rectangle, back: Rgb) -> f32 {
        self.within(area)
            .map(|(_, colour)| contrast(colour, back))
            .fold(1.0, f32::max)
    }
}

fn rgb(colour: Color) -> Rgb {
    let [red, green, blue, _] = colour.into_rgba8();
    [red, green, blue]
}

fn distance(a: Rgb, b: Rgb) -> u8 {
    a.iter()
        .zip(b)
        .map(|(a, b)| a.abs_diff(b))
        .max()
        .unwrap_or(0)
}

fn contrast(a: Rgb, b: Rgb) -> f32 {
    let light = |[red, green, blue]: Rgb| {
        let part = |value: u8| {
            let value = f32::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(red) + 0.7152 * part(green) + 0.0722 * part(blue)
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn edge(area: Rectangle) -> Point {
    Point::new(area.x + 5.0, area.center_y().round())
}

fn back_of(screen: &mut Screen, name: &str) -> Rgb {
    let area = cell(screen, name);
    picture(screen).at(edge(area))
}

fn icon_area(screen: &mut Screen, name: &str) -> Rectangle {
    let area = cell(screen, name);
    let size = screen.app.pane().zoom as f32;
    let (x, y) = match screen.app.pane().mode {
        ViewMode::Icons => (area.center_x() - size / 2.0, area.y + 9.0),
        ViewMode::Compact => (area.x + 11.0, area.center_y() - size / 2.0),
        ViewMode::Details => {
            let arrow = (screen.app.style.size * 1.35).round();
            (area.x + 9.0 + arrow, area.center_y() - size / 2.0)
        }
    };
    Rectangle::new(Point::new(x, y), iced::Size::new(size, size))
}

fn no_overlaps(screen: &mut Screen) {
    let area = zone(screen);
    let list = list(screen);
    let all = built(screen);
    for (text, bounds) in &all {
        assert!(
            bounds.x >= area.x - 0.5 && bounds.x + bounds.width <= area.x + area.width + 0.5,
            "“{text}” at {bounds:?} leaves {area:?}"
        );
    }
    let visible = texts_in(screen, area);
    for (at, (text, bounds)) in visible.iter().enumerate() {
        for (other, taken) in &visible[at + 1..] {
            let shared = bounds.intersection(taken);
            assert!(
                shared.is_none_or(|shared| shared.width < 1.0 || shared.height < 1.0),
                "“{text}” at {bounds:?} covers “{other}” at {taken:?}"
            );
        }
    }
    for name in screen.names() {
        let cell = cell(screen, &name).expand(0.5);
        for (text, bounds) in all
            .iter()
            .filter(|(_, bounds)| cell.contains(bounds.center()) && list.contains(bounds.center()))
        {
            assert!(
                bounds.is_within(&cell),
                "“{text}” at {bounds:?} leaves its place {cell:?}"
            );
        }
    }
}

fn runs_as_root(home: &Path) -> bool {
    File::options()
        .append(true)
        .open(home.join("locked.txt"))
        .is_ok()
}

#[test]
fn icons_have_the_name_centred_below() {
    let mut screen = open(ViewMode::Icons);
    for name in ["Documents", "alpha.txt"] {
        let area = cell(&mut screen, name);
        let icon = icon_area(&mut screen, name);
        let texts = texts_in(&mut screen, area);
        assert_eq!(texts.len(), 1);
        assert_eq!(texts[0].0, name);
        assert!((texts[0].1.center_x() - area.center_x()).abs() <= 1.0);
        assert!(texts[0].1.y >= icon.y + icon.height);
        let picture = picture(&mut screen);
        let back = rgb(screen.app.style.background);
        let ink = picture.ink(icon, back).expect("an icon");
        assert!((ink.center_x() - area.center_x()).abs() <= 1.5);
        assert!(ink.width > icon.width * 0.6 && ink.height > icon.height * 0.6);
        let around = Rectangle {
            height: icon.y - area.y,
            ..area
        };
        assert!(picture.ink(around, back).is_none());
    }
    let first = cell(&mut screen, "Documents");
    let second = cell(&mut screen, "Music");
    assert_eq!(first.y, second.y);
    assert!(second.x >= first.x + first.width);
}

#[test]
fn compact_has_the_name_beside_the_icon_in_columns() {
    let mut screen = open(ViewMode::Compact);
    let area = cell(&mut screen, "alpha.txt");
    let icon = icon_area(&mut screen, "alpha.txt");
    let texts = texts_in(&mut screen, area);
    assert_eq!(texts.len(), 1);
    assert_eq!(texts[0].0, "alpha.txt");
    assert!(texts[0].1.x >= icon.x + icon.width);
    assert!((texts[0].1.center_y() - area.center_y()).abs() <= 1.0);
    let back = rgb(screen.app.style.background);
    let ink = picture(&mut screen).ink(icon, back).expect("an icon");
    assert!((ink.center_y() - area.center_y()).abs() <= 1.5);
    let first = cell(&mut screen, "Documents");
    let second = cell(&mut screen, "Music");
    assert_eq!(first.y, second.y);
    assert!(second.x >= first.x + first.width);
}

#[test]
fn details_has_one_row_for_a_file_under_its_headers() {
    let mut screen = Screen::with(
        with_columns(&[Column::Name, Column::Size, Column::Type]),
        sample,
    );
    let id = pane_id(&screen);
    assert_eq!(
        on_item(&mut screen, "beta.txt"),
        ["beta.txt", "10 B", "Plain text document"]
    );
    assert_eq!(
        on_item(&mut screen, "Documents"),
        ["Documents", "2 items", "Folder"]
    );
    let area = cell(&mut screen, "beta.txt");
    let texts = texts_in(&mut screen, area);
    for ((text, bounds), column) in texts.iter().zip([Column::Name, Column::Size, Column::Type]) {
        let header = screen.bounds(ids::column(id, column));
        assert!(
            bounds.x >= header.x && bounds.x + bounds.width <= header.x + header.width,
            "{text} is not under its header"
        );
        assert!((bounds.center_y() - area.center_y()).abs() <= 1.0);
    }
    let end = |bounds: Rectangle| bounds.x + bounds.width;
    let other = cell(&mut screen, "Documents");
    let other = texts_in(&mut screen, other);
    assert!((end(texts[1].1) - end(other[1].1)).abs() <= 1.0);
    let above = cell(&mut screen, "alpha.txt");
    assert_eq!(above.x, area.x);
    assert_eq!(above.y + above.height, area.y);
    let list = list(&mut screen);
    let header = screen.bounds(ids::column(id, Column::Name));
    assert!(header.y + header.height <= list.y);
}

#[test]
fn every_column_shows_its_value() {
    let mut config = with_columns(Column::ALL);
    config.view.git_status = true;
    let mut screen = Screen::with(config, |home| {
        sample(home);
        symlink("alpha.txt", home.join("arrow.txt")).unwrap();
        fs::set_permissions(home.join("beta.txt"), fs::Permissions::from_mode(0o640)).unwrap();
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(981_173_106);
        let file = File::options()
            .append(true)
            .open(home.join("beta.txt"))
            .unwrap();
        file.set_modified(time).unwrap();
    });
    screen.resize(3800.0, 600.0);
    let beta = screen.path("beta.txt");
    let repository = Repository {
        root: screen.home(),
        branch: "main".into(),
        ahead: 0,
        behind: 0,
        statuses: HashMap::from([(beta.clone(), Status::Modified)]),
    };
    let generation = screen.app.pane().generation;
    tell(
        &mut screen,
        PaneMessage::Repository(generation, Some(Box::new(repository))),
    );
    let id = pane_id(&screen);
    let entry = screen
        .app
        .pane()
        .entries
        .iter()
        .find(|entry| entry.path == beta)
        .unwrap()
        .clone();
    let style = screen.app.config.view.date_style.clone();
    let date = |time: Option<SystemTime>| {
        time.map(|time| format::date(time, &style, SystemTime::now()))
            .unwrap_or_default()
    };
    let expected = [
        (Column::Name, "beta.txt".to_string()),
        (Column::Size, "10 B".into()),
        (Column::Modified, date(entry.modified)),
        (Column::Created, date(entry.created)),
        (Column::Accessed, date(entry.accessed)),
        (Column::Type, "Plain text document".into()),
        (Column::Extension, "txt".into()),
        (Column::Owner, properties::user_name(entry.uid)),
        (Column::Group, properties::group_name(entry.gid)),
        (Column::Permissions, "rw-r-----".into()),
        (Column::LinkTarget, String::new()),
        (Column::Location, "~".into()),
        (Column::GitStatus, "Modified".into()),
        (Column::Dimensions, String::new()),
        (Column::Duration, String::new()),
        (Column::Taken, String::new()),
        (Column::Artist, String::new()),
        (Column::Title, String::new()),
        (Column::Album, String::new()),
        (Column::Deleted, String::new()),
    ];
    assert_eq!(expected.len(), Column::ALL.len());
    assert!(date(entry.modified).contains("2001"));
    for (column, value) in expected {
        let header = screen.bounds(ids::column(id, column));
        let area = Rectangle {
            x: header.x,
            width: header.width,
            ..cell(&mut screen, "beta.txt")
        };
        assert_eq!(words(&mut screen, area).concat(), value, "{column:?}");
    }
    let header = screen.bounds(ids::column(id, Column::LinkTarget));
    let area = Rectangle {
        x: header.x,
        width: header.width,
        ..cell(&mut screen, "arrow.txt")
    };
    assert_eq!(words(&mut screen, area), ["alpha.txt"]);
}

#[test]
fn counts_of_folders_can_be_left_out() {
    let mut config = with_columns(&[Column::Name, Column::Size]);
    config.view.folder_sizes = FolderSizes::Off;
    let mut screen = Screen::with(config, sample);
    assert_eq!(on_item(&mut screen, "Documents"), ["Documents"]);
}

#[test]
fn columns_that_do_not_fit_are_left_out() {
    let mut screen = Screen::with(
        with_columns(&[Column::Name, Column::Size, Column::Modified, Column::Type]),
        sample,
    );
    let id = pane_id(&screen);
    assert!(screen.is_shown(&ids::column(id, Column::Type)));
    screen.resize(700.0, 400.0);
    assert!(!screen.is_shown(&ids::column(id, Column::Type)));
    assert!(screen.is_shown(&ids::column(id, Column::Size)));
    assert_eq!(on_item(&mut screen, "alpha.txt")[0], "alpha.txt");
    screen.resize(420.0, 300.0);
    assert!(!screen.is_shown(&ids::column(id, Column::Size)));
    assert_eq!(on_item(&mut screen, "alpha.txt"), ["alpha.txt"]);
    no_overlaps(&mut screen);
    screen.resize(1200.0, 800.0);
    assert!(screen.is_shown(&ids::column(id, Column::Type)));
}

#[test]
fn a_header_sorts_and_reverses() {
    let mut screen = Screen::with(
        with_columns(&[Column::Name, Column::Size, Column::Location]),
        sample,
    );
    let id = pane_id(&screen);
    let arrow = |screen: &mut Screen| {
        let area = screen.bounds(ids::sort_arrow(id));
        let picture = picture(screen);
        let back = rgb(screen.app.style.background);
        let middle = Rectangle {
            x: area.center_x() - 1.0,
            width: 2.0,
            ..area
        };
        let tip = picture.ink(middle, back).expect("the tip of the arrow");
        let whole = picture.ink(area, back).expect("an arrow");
        (area.center(), tip.center_y() < whole.center_y())
    };
    let name = screen.bounds(ids::column(id, Column::Name));
    let (place, up) = arrow(&mut screen);
    assert!(name.contains(place) && up);

    screen.click_id(ids::column(id, Column::Size));
    screen.move_to(Point::new(600.0, 500.0));
    assert_eq!(screen.app.pane().sort.key, SortKey::Size);
    assert!(screen.app.pane().sort.descending);
    let order = |screen: &Screen| screen.names().split_off(3);
    assert_eq!(order(&screen), ["beta.txt", "alpha.txt", "gamma.md"]);
    assert!(cell(&mut screen, "beta.txt").y < cell(&mut screen, "alpha.txt").y);
    let size = screen.bounds(ids::column(id, Column::Size));
    let (place, up) = arrow(&mut screen);
    assert!(size.contains(place) && !up);

    screen.click_id(ids::column(id, Column::Size));
    screen.move_to(Point::new(600.0, 500.0));
    assert!(!screen.app.pane().sort.descending);
    assert_eq!(order(&screen).last().unwrap(), "beta.txt");
    assert!(arrow(&mut screen).1);

    screen.click_id(ids::column(id, Column::Name));
    assert_eq!(order(&screen), ["alpha.txt", "beta.txt", "gamma.md"]);
    screen.click_id(ids::column(id, Column::Name));
    assert_eq!(order(&screen), ["gamma.md", "beta.txt", "alpha.txt"]);
    let before = screen.app.pane().sort;
    screen.click_id(ids::column(id, Column::Location));
    assert_eq!(screen.app.pane().sort, before);
}

#[test]
fn a_header_edge_resizes_its_column() {
    let mut screen = Screen::with(
        with_columns(&[Column::Name, Column::Size, Column::Type]),
        sample,
    );
    let id = pane_id(&screen);
    let width = |app: &App, column: Column| {
        app.config
            .view
            .columns
            .iter()
            .find(|entry| entry.column == column)
            .unwrap()
            .width
    };
    let before = width(&screen.app, Column::Size);
    let header = screen.bounds(ids::column(id, Column::Size));
    let other = width(&screen.app, Column::Type);
    let grip = screen.bounds(ids::grip(id, Column::Size)).center();
    screen.move_to(grip);
    screen.press(Button::Left);
    screen.move_to(grip - Vector::new(60.0, 0.0));
    assert_eq!(width(&screen.app, Column::Size), before + 60.0);
    assert!(!screen.did(|effect| matches!(effect, Effect::SaveConfig(_))));
    screen.release(Button::Left);
    assert!(screen.did(|effect| matches!(effect, Effect::SaveConfig(_))));
    screen.move_to(grip);
    assert_eq!(width(&screen.app, Column::Size), before + 60.0);
    assert_eq!(width(&screen.app, Column::Type), other);
    let now = screen.bounds(ids::column(id, Column::Size));
    assert_eq!(now.x, header.x - 60.0);
    assert_eq!(now.width, header.width + 60.0);
    assert_eq!(screen.app.pane().sort.key, SortKey::Name);
    let saved = fs::read_to_string(&screen.app.env.config_file).unwrap();
    assert!(saved.contains(&format!("{}", before + 60.0)));
}

#[test]
fn columns_of_the_usual_width_grow_with_the_text() {
    let edge = |screen: &mut Screen, column: Column| {
        let id = ids::column(screen.app.pane().id, column);
        screen.bounds(id)
    };
    let sized = |size: f32, width: Option<f32>| {
        let mut config = with_columns(&[Column::Name, Column::Size, Column::Modified]);
        config.appearance.font_size = size;
        if let Some(width) = width {
            config.view.columns[1].width = width;
        }
        Screen::with(config, |home| write(home.join("a.txt"), vec![0; 2000]))
    };
    for (size, width, expected) in [
        (11.0, None, 100.0),
        (14.0, None, 100.0),
        (24.0, None, 171.0),
        (24.0, Some(90.0), 90.0),
        (24.0, Some(130.0), 130.0),
    ] {
        let mut screen = sized(size, width);
        assert_eq!(edge(&mut screen, Column::Size).width, expected, "{size}");
        assert!(expected < 110.0 && size > 14.0 || screen.shows("1.95 KiB"));
    }
    let mut screen = sized(24.0, None);
    screen.resize(760.0, 600.0);
    let narrow = edge(&mut screen, Column::Size).width;
    assert!((100.0..171.0).contains(&narrow), "{narrow}");
    assert!(edge(&mut screen, Column::Name).width >= 240.0);

    screen.resize(1200.0, 800.0);
    let id = screen.app.pane().id;
    let to = |width| Message::Pane(id, PaneMessage::ResizeColumn(Column::Size, width));
    screen.send(to(100.0));
    assert_eq!(edge(&mut screen, Column::Size).width, 101.0);
}

#[test]
fn a_column_cannot_push_the_name_away_or_vanish() {
    let mut screen = Screen::with(with_columns(&[Column::Name, Column::Size]), sample);
    let id = pane_id(&screen);
    let grip = screen.bounds(ids::grip(id, Column::Size)).center();
    screen.move_to(grip);
    screen.press(Button::Left);
    screen.move_to(Point::new(1.0, grip.y));
    screen.release(Button::Left);
    let name = screen.bounds(ids::column(id, Column::Name));
    assert!(name.width >= 140.0, "{name:?}");
    assert_eq!(on_item(&mut screen, "alpha.txt")[0], "alpha.txt");
    let grip = screen.bounds(ids::grip(id, Column::Size)).center();
    screen.move_to(grip);
    screen.press(Button::Left);
    screen.move_to(Point::new(1190.0, grip.y));
    screen.release(Button::Left);
    let size = screen.bounds(ids::column(id, Column::Size));
    assert!(size.width >= 40.0);
    no_overlaps(&mut screen);
}

#[test]
fn columns_before_the_name_resize_from_their_right() {
    let mut screen = Screen::with(
        with_columns(&[Column::Size, Column::Name, Column::Type]),
        sample,
    );
    let id = pane_id(&screen);
    let before = screen.bounds(ids::column(id, Column::Size));
    let grip = screen.bounds(ids::grip(id, Column::Size)).center();
    assert!((grip.x - (before.x + before.width)).abs() <= 1.0);
    screen.move_to(grip);
    screen.press(Button::Left);
    screen.move_to(grip + Vector::new(40.0, 0.0));
    screen.release(Button::Left);
    let after = screen.bounds(ids::column(id, Column::Size));
    assert_eq!((after.x, after.width), (before.x, before.width + 40.0));
}

#[test]
fn the_header_menu_chooses_columns() {
    let mut screen = Screen::with(with_columns(&[Column::Name, Column::Size]), sample);
    let id = pane_id(&screen);
    let point = screen.bounds(ids::column(id, Column::Size)).center();
    screen.click_at(point, Button::Right);
    assert_eq!(screen.app.menu.as_ref().unwrap().position, point);
    screen.choose("Owner");
    assert!(screen.app.menu.is_none());
    let header = screen.bounds(ids::column(id, Column::Owner));
    assert_eq!(header.width, ColumnWidth::from(Column::Owner).width);
    screen.click_at(point, Button::Right);
    screen.choose("Link target");
    let header = screen.bounds(ids::column(id, Column::LinkTarget));
    assert_eq!(header.width, ColumnWidth::from(Column::LinkTarget).width);
    screen.click_at(point, Button::Right);
    screen.choose("Size");
    assert!(!screen.is_shown(&ids::column(id, Column::Size)));
    assert_eq!(screen.app.pane().sort.key, SortKey::Name);
}

#[test]
fn only_rows_near_the_view_are_built() {
    for mode in MODES {
        let mut screen = Screen::with(config(mode), many(3000));
        let before = built(&mut screen);
        assert!(before.len() > 20 && before.len() < 400, "{}", before.len());
        assert!(shown(&mut screen).contains(&"file 0000.txt".to_string()));
        let point = screen.empty_point();
        screen.move_to(point);
        screen.wheel(-40.0);
        let offset = screen.app.pane().offset;
        assert!(offset > 1000.0, "{offset}");
        let after = shown(&mut screen);
        assert!(!after.contains(&"file 0000.txt".to_string()));
        assert!(built(&mut screen).len() < 400);
        let area = list(&mut screen);
        let covered: Vec<f32> = texts_in(&mut screen, area)
            .iter()
            .map(|(_, bounds)| bounds.y)
            .collect();
        let height = screen.app.pane().geometry(&screen.app.config).cell.height;
        assert!(covered[0] < area.y + height);
        assert!(covered[covered.len() - 1] > area.y + area.height - height * 1.5);
        screen.key("end");
        assert!(shown(&mut screen).contains(&"file 2999.txt".to_string()));
        screen.key("home");
        assert_eq!(screen.app.pane().offset, 0.0);
        assert!(shown(&mut screen).contains(&"file 0000.txt".to_string()));
    }
}

#[test]
fn a_shorter_list_is_not_left_scrolled_away() {
    for mode in MODES {
        let mut screen = Screen::with(config(mode), many(400));
        screen.key("end");
        assert!(screen.app.pane().offset > 0.0);
        tell(&mut screen, PaneMessage::FilterChanged("0007".into()));
        assert_eq!(screen.app.pane().offset, 0.0);
        assert_eq!(on_item(&mut screen, "file 0007.txt")[0], "file 0007.txt");
        screen.click_file("file 0007.txt");
        assert_eq!(screen.selected(), ["file 0007.txt"]);
    }
}

#[test]
fn the_list_follows_the_size_of_the_window() {
    let mut screen = open(ViewMode::Icons);
    for (width, height) in [
        (1200.0, 800.0),
        (600.0, 500.0),
        (420.0, 300.0),
        (2000.0, 900.0),
    ] {
        screen.resize(width, height);
        let list = list(&mut screen);
        let pane = screen.app.pane();
        assert_eq!(pane.viewport, list.size());
        assert_eq!(pane.origin, list.position());
        let last = cell(&mut screen, "gamma.md");
        assert!(last.x + last.width <= list.x + list.width);
        no_overlaps(&mut screen);
    }
}

#[test]
fn clicks_select_and_open() {
    for mode in MODES {
        let mut screen = open(mode);
        screen.click_file("alpha.txt");
        assert_eq!(screen.selected(), ["alpha.txt"]);
        screen.hold(Modifiers::CTRL);
        screen.click_file("gamma.md");
        assert_eq!(screen.selected(), ["alpha.txt", "gamma.md"]);
        screen.click_file("alpha.txt");
        assert_eq!(screen.selected(), ["gamma.md"]);
        screen.hold(Modifiers::empty());
        screen.click_file("Music");
        screen.hold(Modifiers::SHIFT);
        screen.click_file("beta.txt");
        screen.hold(Modifiers::empty());
        assert_eq!(
            screen.selected(),
            ["Music", "Pictures", "alpha.txt", "beta.txt"]
        );
        let point = screen.empty_point();
        screen.click_at(point, Button::Left);
        assert!(screen.selected().is_empty());
        screen.open_file("Documents");
        assert_eq!(screen.names(), ["letter.txt", "notes.md"]);
        screen.open_file("letter.txt");
        let letter = screen.path("Documents/letter.txt");
        assert!(screen.did(|effect| matches!(
            effect,
            Effect::Open(files, ..) if files.iter().any(|(path, _)| *path == letter)
        )));
    }
}

#[test]
fn other_buttons_open_a_tab_or_the_menu() {
    let mut screen = open(ViewMode::Details);
    let point = screen.file_point("Documents");
    screen.click_at(point, Button::Middle);
    assert_eq!(screen.app.tabs.len(), 2);
    screen.menu_on("Music");
    assert_eq!(screen.selected(), ["Music"]);
    assert!(screen.app.menu.as_ref().unwrap().find("Cut").is_some());
    screen.key("escape");
    screen.menu_on_background();
    assert!(screen.selected().is_empty());
    assert!(screen.app.menu.is_some());
}

#[test]
fn the_menu_key_points_at_the_selected_file() {
    for mode in MODES {
        let mut screen = open(mode);
        screen.click_file("Pictures");
        screen.key("menu");
        let area = cell(&mut screen, "Pictures");
        let position = screen.app.menu.as_ref().unwrap().position;
        assert!(area.contains(position), "{position:?} is not in {area:?}");
    }
}

#[test]
fn a_selected_file_stands_out() {
    for theme in THEMES {
        for mode in MODES {
            let mut config = config(mode);
            config.appearance.theme = theme.into();
            let mut screen = Screen::with(config, sample);
            let style = screen.app.style;
            assert_eq!(back_of(&mut screen, "alpha.txt"), rgb(style.background));
            screen.select(&["alpha.txt"]);
            assert!(distance(back_of(&mut screen, "alpha.txt"), rgb(style.selection)) <= 2);
            assert_eq!(back_of(&mut screen, "beta.txt"), rgb(style.background));
            let picture = picture(&mut screen);
            for (name, back) in [
                ("alpha.txt", style.selection),
                ("beta.txt", style.background),
            ] {
                let area = cell(&mut screen, name);
                for (text, bounds) in texts_in(&mut screen, area) {
                    let contrast = picture.contrast(bounds, rgb(back));
                    assert!(contrast >= 4.0, "{theme}: “{text}” has contrast {contrast}");
                }
            }
        }
    }
}

#[test]
fn the_file_under_the_pointer_is_marked() {
    for mode in MODES {
        let mut screen = Screen::with(config(mode), many(300));
        let back = rgb(screen.app.style.background);
        let point = screen.file_point("file 0001.txt");
        screen.move_to(point);
        assert_ne!(back_of(&mut screen, "file 0001.txt"), back);
        assert_eq!(back_of(&mut screen, "file 0000.txt"), back);
        screen.wheel(-3.0);
        let hovered = screen.app.pane().hovered.expect("a file under the pointer");
        assert_ne!(hovered, 1);
        let name = screen.app.pane().entry(hovered).unwrap().name.clone();
        assert!(cell(&mut screen, &name).contains(point));
        assert_ne!(back_of(&mut screen, &name), back);
        screen.move_to(Point::new(2.0, 2.0));
        assert_eq!(screen.app.pane().hovered, None);
        assert_eq!(back_of(&mut screen, &name), back);
    }
}

#[test]
fn the_cursor_has_an_outline_when_nothing_is_selected() {
    for mode in MODES {
        let mut screen = open(mode);
        screen.click_file("alpha.txt");
        screen.move_to(Point::new(2.0, 2.0));
        let area = cell(&mut screen, "alpha.txt");
        let border = |screen: &mut Screen| {
            let accent = rgb(screen.app.style.accent);
            let left = Rectangle {
                y: area.center_y(),
                width: 5.0,
                height: 1.0,
                ..area
            };
            picture(screen)
                .within(left)
                .any(|(_, colour)| distance(colour, accent) <= 8)
        };
        assert!(!border(&mut screen));
        screen.key("ctrl+space");
        assert!(screen.selected().is_empty());
        assert!(border(&mut screen));
        assert_eq!(
            back_of(&mut screen, "alpha.txt"),
            rgb(screen.app.style.background)
        );
    }
}

#[test]
fn cut_files_fade_until_the_cut_is_undone() {
    for mode in MODES {
        let mut screen = open(mode);
        let strength = |screen: &mut Screen, name: &str| {
            let area = cell(screen, name);
            let back = rgb(screen.app.style.background);
            picture(screen).contrast(area, back)
        };
        let before = strength(&mut screen, "alpha.txt");
        screen.select(&["alpha.txt"]);
        screen.key("ctrl+x");
        screen.select(&[]);
        assert!(strength(&mut screen, "alpha.txt") < before * 0.6);
        assert!((strength(&mut screen, "beta.txt") - before).abs() < before * 0.1);
        screen.select(&["beta.txt"]);
        screen.key("ctrl+c");
        screen.select(&[]);
        assert!((strength(&mut screen, "alpha.txt") - before).abs() < before * 0.1);
    }
}

#[test]
fn hidden_files_are_fainter() {
    for mode in MODES {
        let mut screen = open(mode);
        screen.key("ctrl+h");
        let back = rgb(screen.app.style.background);
        let hidden = cell(&mut screen, ".hidden");
        let normal = cell(&mut screen, "alpha.txt");
        let picture = picture(&mut screen);
        let (hidden, normal) = (
            picture.contrast(hidden, back),
            picture.contrast(normal, back),
        );
        assert!(hidden < normal * 0.75, "{hidden} against {normal}");
        assert!(hidden > 4.5);
    }
}

#[test]
fn links_and_locks_have_marks() {
    for mode in MODES {
        let mut screen = Screen::with(config(mode), |home| {
            sample(home);
            symlink("alpha.txt", home.join("link.txt")).unwrap();
            symlink("/nowhere/at/all", home.join("broken.txt")).unwrap();
            write(home.join("locked.txt"), "x");
            fs::set_permissions(home.join("locked.txt"), fs::Permissions::from_mode(0o444))
                .unwrap();
        });
        for (name, marks) in [
            ("alpha.txt", vec![]),
            ("link.txt", vec!["link"]),
            ("broken.txt", vec!["broken"]),
        ] {
            for kind in ["link", "broken", "lock", "tags", "git"] {
                assert_eq!(
                    has_mark(&mut screen, kind, name),
                    marks.contains(&kind),
                    "{kind} on {name}"
                );
            }
        }
        for (kind, name) in [("link", "link.txt"), ("broken", "broken.txt")] {
            let area = cell(&mut screen, name);
            let bounds = mark(&mut screen, kind, name);
            assert!(area.contains(bounds.center()));
            assert!(bounds.width >= 10.0);
        }
        let bounds = mark(&mut screen, "broken", "broken.txt");
        assert!(
            picture(&mut screen)
                .within(bounds)
                .any(|(_, [red, green, _])| red > green.saturating_add(60))
        );
        if !runs_as_root(&screen.home()) {
            let area = cell(&mut screen, "locked.txt");
            let bounds = mark(&mut screen, "lock", "locked.txt");
            assert!(area.contains(bounds.center()));
            let message = PaneMessage::Granted {
                generation: screen.app.pane().generation,
                folder: screen.home(),
                paths: [screen.path("locked.txt")].into(),
            };
            tell(&mut screen, message);
            assert!(!has_mark(&mut screen, "lock", "locked.txt"));
        }
    }
}

#[test]
fn tags_are_coloured_dots() {
    for mode in MODES {
        let mut screen = open(mode);
        let generation = screen.app.pane().generation;
        let path = screen.path("beta.txt");
        tell(
            &mut screen,
            PaneMessage::Tags(
                generation,
                vec![(path, vec!["red".into(), "green".into(), "work".into()])],
            ),
        );
        assert!(!has_mark(&mut screen, "tags", "alpha.txt"));
        let bounds = mark(&mut screen, "tags", "beta.txt");
        assert!(cell(&mut screen, "beta.txt").contains(bounds.center()));
        let width = bounds.width / 3.0;
        let picture = picture(&mut screen);
        let dot = |at: f32| {
            picture.at(Point::new(
                bounds.x + width * at + width / 2.0,
                bounds.center_y(),
            ))
        };
        let [red, green, _] = dot(0.0);
        assert!(red > green);
        let [red, green, _] = dot(1.0);
        assert!(green > red);
        let grey = dot(2.0);
        assert!(distance(grey, rgb(screen.app.style.muted)) <= 4);
    }
}

#[test]
fn git_states_have_a_letter() {
    for mode in MODES {
        let mut config = config(mode);
        config.view.git_status = true;
        let mut screen = Screen::with(config, sample);
        let statuses = [
            ("Documents", Status::Untracked),
            ("Music", Status::Deleted),
            ("alpha.txt", Status::Modified),
            ("beta.txt", Status::Added),
            ("gamma.md", Status::Ignored),
        ];
        let repository = Repository {
            root: screen.home(),
            branch: "main".into(),
            ahead: 0,
            behind: 0,
            statuses: statuses
                .iter()
                .map(|(name, status)| (screen.path(name), *status))
                .collect(),
        };
        let generation = screen.app.pane().generation;
        tell(
            &mut screen,
            PaneMessage::Repository(generation, Some(Box::new(repository))),
        );
        for (name, letter) in [
            ("Documents", "?"),
            ("Music", "D"),
            ("alpha.txt", "M"),
            ("beta.txt", "A"),
        ] {
            let bounds = mark(&mut screen, "git", name);
            assert!(cell(&mut screen, name).contains(bounds.center()));
            assert_eq!(words(&mut screen, bounds), [letter], "{name}");
        }
        assert!(!has_mark(&mut screen, "git", "gamma.md"));
        assert!(!has_mark(&mut screen, "git", "Pictures"));
        let back = rgb(screen.app.style.background);
        let ignored = cell(&mut screen, "gamma.md");
        let normal = cell(&mut screen, "beta.txt");
        let picture = picture(&mut screen);
        assert!(picture.contrast(ignored, back) < picture.contrast(normal, back) * 0.75);
    }
}

#[test]
fn extensions_can_be_hidden() {
    for mode in MODES {
        let mut config = config(mode);
        config.view.show_extensions = false;
        config.view.show_hidden = true;
        let mut screen = Screen::with(config, |home| {
            sample(home);
            fs::create_dir(home.join("folder.d")).unwrap();
        });
        assert_eq!(on_item(&mut screen, "alpha.txt")[0], "alpha");
        assert_eq!(on_item(&mut screen, "folder.d")[0], "folder.d");
        assert_eq!(on_item(&mut screen, ".hidden")[0], ".hidden");
        screen.app.config.view.show_extensions = true;
        assert_eq!(on_item(&mut screen, "alpha.txt")[0], "alpha.txt");
    }
}

#[test]
fn groups_have_a_header_with_their_count() {
    for mode in MODES {
        let mut config = config(mode);
        config.view.group = GroupKey::Type;
        let mut screen = Screen::with(config, sample);
        let texts = shown(&mut screen);
        let after = |label: &str| {
            let at = texts.iter().position(|text| text == label).unwrap();
            texts[at + 1].clone()
        };
        assert_eq!(after("Folder"), "3 items");
        assert_eq!(after("Markdown document"), "1 item");
        assert_eq!(after("Plain text document"), "2 items");
        let area = zone(&mut screen);
        let header = texts_in(&mut screen, area)
            .into_iter()
            .find(|(text, _)| text == "Markdown document")
            .unwrap()
            .1;
        let above = cell(&mut screen, "Documents");
        let below = cell(&mut screen, "gamma.md");
        assert!(above.y + above.height <= header.y);
        assert!(header.y + header.height <= below.y);
        no_overlaps(&mut screen);
        screen.click_file("gamma.md");
        assert_eq!(screen.selected(), ["gamma.md"]);
    }
}

#[test]
fn renaming_happens_in_place_of_the_name() {
    for mode in MODES {
        let mut screen = open(mode);
        let id = pane_id(&screen);
        assert!(!screen.is_shown(&ids::rename(id)));
        screen.click_file("beta.txt");
        screen.key("f2");
        let area = cell(&mut screen, "beta.txt");
        let field = screen
            .find_all(|candidate| match candidate {
                Candidate::TextInput { id, bounds, .. } => id.cloned().map(|id| (id, bounds)),
                _ => None,
            })
            .into_iter()
            .find(|(known, _)| *known == ids::rename(id))
            .expect("a field")
            .1;
        assert!(area.contains(field.center()));
        assert_eq!(
            built(&mut screen)
                .iter()
                .filter(|(text, _)| text == "beta.txt")
                .count(),
            0
        );
        screen.write("delta");
        assert_eq!(screen.app.pane().rename.as_ref().unwrap().text, "delta.txt");
        screen.key("enter");
        assert!(screen.app.pane().rename.is_none());
        assert!(!screen.is_shown(&ids::rename(id)));
        assert!(screen.path("delta.txt").exists());
        assert_eq!(on_item(&mut screen, "delta.txt")[0], "delta.txt");
    }
}

#[test]
fn escape_stops_renaming() {
    let mut screen = open(ViewMode::Details);
    let id = pane_id(&screen);
    screen.click_file("beta.txt");
    screen.key("f2");
    screen.write("delta");
    screen.key("escape");
    assert!(!screen.is_shown(&ids::rename(id)));
    assert!(screen.path("beta.txt").exists());
    assert_eq!(on_item(&mut screen, "beta.txt")[0], "beta.txt");
}

#[test]
fn a_click_elsewhere_finishes_renaming() {
    let mut screen = open(ViewMode::Compact);
    screen.click_file("beta.txt");
    screen.key("f2");
    screen.write("delta");
    screen.click_file("alpha.txt");
    assert!(screen.path("delta.txt").exists());
    assert_eq!(screen.selected(), ["alpha.txt"]);
}

#[test]
fn a_click_in_the_field_keeps_renaming() {
    for mode in MODES {
        let mut screen = open(mode);
        let id = pane_id(&screen);
        screen.click_file("beta.txt");
        screen.key("f2");
        let area = zone(&mut screen);
        let (_, text) = texts_in(&mut screen, area)
            .into_iter()
            .find(|(text, _)| text == "beta.txt")
            .unwrap();
        screen.click_at(text.center(), Button::Left);
        assert!(screen.is_shown(&ids::rename(id)));
        assert!(screen.app.pane().band.is_none());
        assert_eq!(screen.selected(), ["beta.txt"]);
    }
}

#[test]
fn renaming_survives_scrolling() {
    for mode in MODES {
        let mut screen = Screen::with(config(mode), many(300));
        screen.click_file("file 0002.txt");
        screen.key("f2");
        screen.wheel(-60.0);
        assert!(screen.app.pane().offset > 500.0);
        screen.write("far");
        screen.key("enter");
        assert!(screen.path("far.txt").exists());
    }
}

#[test]
fn renaming_ends_when_the_file_is_gone() {
    let mut screen = open(ViewMode::Icons);
    screen.click_file("beta.txt");
    screen.key("f2");
    fs::remove_file(screen.path("beta.txt")).unwrap();
    screen.command(Command::Reload);
    assert!(screen.app.pane().rename.is_none());
    assert_eq!(screen.names().len(), 5);
}

#[test]
fn the_rubber_band_selects_what_it_touches() {
    for mode in MODES {
        let mut screen = open(mode);
        let id = pane_id(&screen);
        let list = list(&mut screen);
        let start = Point::new(list.x + 4.0, list.y + list.height - 30.0);
        screen.move_to(start);
        screen.press(Button::Left);
        let to = cell(&mut screen, "beta.txt");
        let to = Point::new(to.x + 40.0, to.y + 12.0);
        screen.move_to(to);
        let band = screen.bounds(ids::band(id));
        for name in screen.names() {
            let touched = cell(&mut screen, &name).shrink(4.0).intersects(&band);
            assert_eq!(screen.selected().contains(&name), touched, "{name}");
        }
        assert!(screen.selected().contains(&"beta.txt".to_string()));
        assert!(screen.selected().len() < 6);
        assert!((band.x - start.x).abs() <= 1.0 && (band.y - to.y).abs() <= 1.0);
        assert!((band.x + band.width - to.x).abs() <= 1.0);
        assert!((band.y + band.height - start.y).abs() <= 1.0);
        let accent = rgb(screen.app.style.accent);
        let corner = Point::new(band.center_x(), band.y.round());
        assert!((-1..=1).any(|by| {
            let point = corner + Vector::new(0.0, by as f32);
            distance(picture(&mut screen).at(point), accent) <= 24
        }));
        screen.release(Button::Left);
        assert!(!screen.is_shown(&ids::band(id)));
        assert!(screen.selected().contains(&"beta.txt".to_string()));
        screen.move_to(start);
        screen.press(Button::Left);
        screen.release(Button::Left);
        assert!(screen.selected().is_empty());
    }
}

#[test]
fn the_rubber_band_stays_inside_and_scrolls() {
    for mode in MODES {
        let mut screen = Screen::with(config(mode), many(600));
        let id = pane_id(&screen);
        let list = list(&mut screen);
        screen.move_to(Point::new(list.x + 3.0, list.y + 3.0));
        screen.press(Button::Left);
        for step in 0..8 {
            screen.move_to(Point::new(
                list.x + 90.0 + step as f32,
                list.y + list.height + 50.0,
            ));
        }
        for _ in 0..40 {
            screen.later(Duration::from_millis(16));
        }
        assert!(screen.app.pane().offset > 200.0);
        let band = screen.bounds(ids::band(id));
        assert!(band.y >= list.y - 2.5 && band.x >= list.x - 2.5, "{band:?}");
        assert!(band.y + band.height <= list.y + list.height + 2.5);
        assert!(screen.selected().contains(&"file 0000.txt".to_string()));
        assert!(screen.selected().len() > 5);
        screen.release(Button::Left);
        assert!(!screen.is_shown(&ids::band(id)));
    }
}

#[test]
fn the_rubber_band_adds_with_control() {
    let mut screen = open(ViewMode::Details);
    screen.select(&["Documents"]);
    let list = list(&mut screen);
    screen.hold(Modifiers::CTRL);
    screen.move_to(Point::new(list.x + 4.0, list.y + list.height - 30.0));
    screen.press(Button::Left);
    let to = cell(&mut screen, "gamma.md");
    screen.move_to(Point::new(to.x + 60.0, to.center_y()));
    screen.release(Button::Left);
    screen.hold(Modifiers::empty());
    assert_eq!(screen.selected(), ["Documents", "gamma.md"]);
}

#[test]
fn files_are_dropped_on_the_folder_that_is_marked() {
    for mode in MODES {
        let mut screen = open(mode);
        let id = pane_id(&screen);
        let back = rgb(screen.app.style.background);
        let to = cell(&mut screen, "Music");
        let near = Point::new(to.x + 50.0, to.y + 5.0);
        drag_to(&mut screen, "alpha.txt", near);
        screen.app.drag.as_mut().unwrap().point = Point::new(4.0, 4.0);
        let marked = back_of(&mut screen, "Music");
        assert_ne!(marked, back);
        assert_eq!(back_of(&mut screen, "Documents"), back);
        assert_eq!(back_of(&mut screen, "Pictures"), back);
        assert!(!screen.is_shown(&ids::landing(id)));
        screen.release(Button::Left);
        assert_eq!(
            fs::read_to_string(screen.path("Music/alpha.txt")).unwrap(),
            "alpha\n"
        );
        assert!(!screen.path("alpha.txt").exists());
    }
}

#[test]
fn files_are_dropped_on_the_folder_after_scrolling() {
    for mode in MODES {
        let mut screen = Screen::with(config(mode), |home| {
            for index in 0..300 {
                fs::create_dir(home.join(format!("folder {index:03}"))).unwrap();
            }
            write(home.join("zeta.txt"), "zeta");
        });
        screen.key("end");
        let to = cell(&mut screen, "folder 298");
        let point = Point::new(to.x + 50.0, to.center_y());
        drag_to(&mut screen, "zeta.txt", point);
        screen.release(Button::Left);
        assert!(screen.path("folder 298/zeta.txt").exists());
    }
}

#[test]
fn a_file_is_no_target_for_a_drop() {
    let mut screen = open(ViewMode::Details);
    let id = pane_id(&screen);
    let back = rgb(screen.app.style.background);
    let to = screen.file_point("beta.txt");
    drag_to(&mut screen, "alpha.txt", to);
    assert_eq!(back_of(&mut screen, "beta.txt"), back);
    assert!(!screen.is_shown(&ids::landing(id)));
    screen.release(Button::Left);
    assert!(screen.path("alpha.txt").exists());
}

#[test]
fn the_other_pane_is_outlined_as_a_target() {
    let mut screen = open(ViewMode::Details);
    let left = pane_id(&screen);
    screen.key("f3");
    screen.go(screen.path("Music"));
    let right = pane_id(&screen);
    assert_ne!(left, right);
    let to = screen.empty_point();
    let from = {
        let list = screen.bounds(ids::files(left));
        Point::new(list.x + 60.0, list.y + 10.0 + 32.0 * 3.0 + 16.0)
    };
    screen.move_to(from);
    screen.press(Button::Left);
    let picked = screen.selected();
    assert_eq!(picked, ["alpha.txt"]);
    screen.move_to(to);
    screen.move_to(to + Vector::new(1.0, 0.0));
    assert!(screen.is_shown(&ids::landing(right)));
    assert!(!screen.is_shown(&ids::landing(left)));
    screen.release(Button::Left);
    assert!(!screen.is_shown(&ids::landing(right)));
    assert!(screen.path("Music/alpha.txt").exists());
}

#[test]
fn the_selection_is_weaker_in_the_other_pane() {
    let mut screen = open(ViewMode::Details);
    screen.click_file("alpha.txt");
    screen.move_to(Point::new(2.0, 2.0));
    let area = cell(&mut screen, "alpha.txt");
    let strong = picture(&mut screen).at(edge(area));
    screen.key("f3");
    let weak = picture(&mut screen).at(edge(area));
    assert_ne!(strong, weak);
    assert_ne!(weak, rgb(screen.app.style.background));
}

fn unread(screen: &mut Screen, message: impl FnOnce(&mut App)) {
    message(&mut screen.app);
    screen.app.take_effects();
}

#[test]
fn loading_shows_only_after_a_while() {
    for mode in MODES {
        let mut screen = open(mode);
        let id = pane_id(&screen);
        let place = screen.path("Documents");
        unread(&mut screen, |app| app.navigate(id, Location::Path(place)));
        later(&mut screen, Duration::ZERO);
        assert!(!shown(&mut screen).contains(&"Loading".to_string()));
        assert!(!shown(&mut screen).contains(&"This folder is empty".to_string()));
        later(&mut screen, Duration::from_millis(200));
        assert!(!shown(&mut screen).contains(&"Loading".to_string()));
        later(&mut screen, Duration::from_secs(2));
        assert!(shown(&mut screen).contains(&"Loading".to_string()));
        screen.command(Command::Reload);
        assert!(!shown(&mut screen).contains(&"Loading".to_string()));
        assert_eq!(on_item(&mut screen, "letter.txt")[0], "letter.txt");
    }
}

#[test]
fn searching_shows_only_after_a_while() {
    let mut screen = open(ViewMode::Icons);
    let id = pane_id(&screen);
    let query = Query {
        text: "letter".into(),
        recursive: true,
        ..Query::default()
    };
    let message = Message::Pane(id, PaneMessage::SearchEdited(Box::new(query.clone())));
    unread(&mut screen, |app| app.handle(message));
    later(&mut screen, Duration::ZERO);
    assert_eq!(on_item(&mut screen, "alpha.txt"), ["alpha.txt"]);
    later(&mut screen, Duration::from_secs(2));
    assert_eq!(shown(&mut screen), ["Searching"]);
    tell(&mut screen, PaneMessage::SearchEdited(Box::new(query)));
    assert!(shown(&mut screen).contains(&"letter.txt".to_string()));
    assert!(!shown(&mut screen).contains(&"Searching".to_string()));
}

#[test]
fn search_results_name_their_folder_and_line() {
    for mode in MODES {
        let mut screen = Screen::with(config(mode), |home| {
            sample(home);
            write(home.join("Music/er/song.txt"), "la\n  dear\tla  \n");
            write(home.join("dear.txt"), "nothing\n");
        });
        let cell_before = screen.app.pane().geometry(&screen.app.config).cell;
        let mut query = Query {
            text: "ear".into(),
            recursive: true,
            contents: true,
            ..Query::default()
        };
        tell(
            &mut screen,
            PaneMessage::SearchEdited(Box::new(query.clone())),
        );
        let letter = on_item(&mut screen, "letter.txt");
        assert_eq!(letter[0], "letter.txt");
        assert!(letter.contains(&"Documents".to_string()), "{letter:?}");
        assert!(letter.contains(&"1: Dear reader".to_string()), "{letter:?}");
        let song = on_item(&mut screen, "song.txt");
        assert_eq!(song[0], "song.txt");
        assert!(song.contains(&"Music/er".to_string()), "{song:?}");
        assert!(song.iter().any(|text| text.starts_with("2: dear")));
        assert!(screen.app.pane().geometry(&screen.app.config).cell.height > cell_before.height);
        no_overlaps(&mut screen);
        query.contents = false;
        query.text = "dear".into();
        tell(&mut screen, PaneMessage::SearchEdited(Box::new(query)));
        assert_eq!(screen.names(), ["dear.txt"]);
        assert!(on_item(&mut screen, "dear.txt").contains(&"Home".to_string()));
        screen.click_file("dear.txt");
        assert_eq!(screen.selected(), ["dear.txt"]);
        tell(&mut screen, PaneMessage::SearchClosed);
        assert_eq!(
            screen.app.pane().geometry(&screen.app.config).cell,
            cell_before
        );
        assert!(!shown(&mut screen).contains(&"Home".to_string()));
    }
}

#[test]
fn a_search_without_results_says_so() {
    let mut screen = open(ViewMode::Details);
    screen.key("ctrl+f");
    assert_eq!(on_item(&mut screen, "alpha.txt")[0], "alpha.txt");
    let query = Query {
        text: "no such thing".into(),
        recursive: true,
        ..Query::default()
    };
    tell(&mut screen, PaneMessage::SearchEdited(Box::new(query)));
    assert!(shown(&mut screen).contains(&"Nothing found".to_string()));
}

#[test]
fn an_empty_folder_says_so() {
    for mode in MODES {
        let mut screen = open(mode);
        screen.go(screen.path("Music"));
        assert!(shown(&mut screen).contains(&"This folder is empty".to_string()));
        write(screen.path("Music/.one"), "");
        write(screen.path("Music/.two"), "");
        screen.command(Command::Reload);
        let texts = shown(&mut screen);
        assert!(texts.contains(&"This folder is empty".to_string()));
        assert!(texts.contains(&"2 hidden items".to_string()));
        screen.key("ctrl+h");
        let texts = shown(&mut screen);
        assert!(!texts.contains(&"This folder is empty".to_string()));
        assert_eq!(on_item(&mut screen, ".one")[0], ".one");
        let id = pane_id(&screen);
        screen.app.navigate(id, Location::Trash);
        screen.command(Command::Reload);
        assert!(shown(&mut screen).contains(&"The trash is empty".to_string()));
    }
}

#[test]
fn a_filter_without_matches_can_be_cleared() {
    let mut screen = open(ViewMode::Icons);
    tell(&mut screen, PaneMessage::FilterChanged("zzz".into()));
    assert!(shown(&mut screen).contains(&"Nothing matches “zzz”".to_string()));
    press_text(&mut screen, "Clear filter");
    assert_eq!(screen.app.pane().filter, None);
    assert_eq!(on_item(&mut screen, "alpha.txt"), ["alpha.txt"]);
    assert!(!shown(&mut screen).contains(&"Clear filter".to_string()));
}

#[test]
fn an_error_can_be_tried_again() {
    for theme in THEMES {
        let mut config = config(ViewMode::Icons);
        config.appearance.theme = theme.into();
        let mut screen = Screen::with(config, sample);
        screen.go(screen.path("later"));
        let area = zone(&mut screen);
        let texts = texts_in(&mut screen, area);
        let (_, bounds) = texts
            .iter()
            .find(|(text, _)| text.ends_with("no such file or folder"))
            .unwrap_or_else(|| panic!("no error in {texts:?}"));
        let back = rgb(screen.app.style.background);
        assert!(picture(&mut screen).contrast(*bounds, back) >= 4.5);
        press_text(&mut screen, "Try again");
        assert!(shown(&mut screen).contains(&"Try again".to_string()));
        write(screen.path("later/found.txt"), "");
        press_text(&mut screen, "Try again");
        assert_eq!(on_item(&mut screen, "found.txt"), ["found.txt"]);
        assert!(!shown(&mut screen).contains(&"Try again".to_string()));
    }
}

#[test]
fn an_error_with_a_long_path_keeps_its_reason() {
    let mut screen = open(ViewMode::Icons);
    screen.resize(420.0, 300.0);
    screen.go(screen.path(&"a rather long folder name/".repeat(12)));
    let texts = shown(&mut screen);
    let reason = texts
        .iter()
        .find(|text| text.contains('…'))
        .unwrap_or_else(|| panic!("no shortened error in {texts:?}"));
    assert!(reason.ends_with("file or folder"), "{reason}");
    let area = zone(&mut screen);
    let (_, button) = texts_in(&mut screen, area)
        .into_iter()
        .find(|(text, _)| text == "Try again")
        .unwrap();
    assert!(button.y + button.height <= area.y + area.height);
}

#[test]
fn long_names_are_shortened_and_never_overlap() {
    for mode in MODES {
        for size in [11.0, 14.0, 20.0] {
            let mut config = config(mode);
            config.appearance.font_size = size;
            config.view.show_hidden = true;
            let mut screen = Screen::with(config, odd);
            for (width, height) in [(1200.0, 1600.0), (700.0, 500.0), (420.0, 300.0)] {
                screen.resize(width, height);
                screen.key("home");
                no_overlaps(&mut screen);
                screen.key("end");
                no_overlaps(&mut screen);
            }
            screen.resize(700.0, 1600.0);
            let long = on_item(&mut screen, LONG)[0].clone();
            assert!(long.starts_with("a-") && long.contains('…'), "{long}");
            assert!(long.ends_with(".json"), "{long}");
            let words = on_item(&mut screen, WORDS)[0].clone();
            assert!(words.starts_with("A l"), "{words}");
            assert!(words.contains('…') && words.ends_with(".docx"), "{words}");
        }
    }
}

#[test]
fn a_name_in_icons_mode_has_at_most_two_lines() {
    let mut screen = Screen::with(config(ViewMode::Icons), odd);
    let height = |screen: &mut Screen, name: &str| {
        let area = cell(screen, name);
        texts_in(screen, area)[0].1.height
    };
    let one = height(&mut screen, "alpha.txt");
    for name in [LONG, WORDS] {
        assert!((height(&mut screen, name) - one * 2.0).abs() <= 1.0);
    }
}

#[test]
fn a_wider_place_shows_more_of_a_name() {
    let mut screen = Screen::with(with_columns(&[Column::Name, Column::Type]), odd);
    screen.resize(620.0, 700.0);
    let short = on_item(&mut screen, LONG)[0].clone();
    screen.resize(760.0, 700.0);
    let longer = on_item(&mut screen, LONG)[0].clone();
    assert!(longer.chars().count() > short.chars().count());
    screen.resize(1600.0, 700.0);
    assert_eq!(on_item(&mut screen, LONG)[0], LONG);
}

#[test]
fn odd_names_are_shown_and_opened() {
    for mode in MODES {
        let mut screen = Screen::with(config(mode), odd);
        screen.resize(2400.0, 900.0);
        let bad = "bad \u{fffd} bytes.txt";
        let expected = [
            ("line\nbreak.txt", "line↵break.txt"),
            (bad, bad),
            (
                "quote \"double\" and 'single'.txt",
                "quote \"double\" and 'single'.txt",
            ),
            (
                "tab\there and \u{202e}turned.txt",
                "tab\u{fffd}here and \u{fffd}turned.txt",
            ),
        ];
        for (name, text) in expected {
            let shown = on_item(&mut screen, name)[0].clone();
            let (start, end) = shown.split_once('…').unwrap_or((&shown, ""));
            assert!(text.starts_with(start.trim_end()), "{shown}");
            assert!(text.ends_with(end), "{shown}");
            if mode == ViewMode::Details {
                assert_eq!(shown, text);
            }
        }
        screen.open_file(bad);
        let path = screen.home().join(OsStr::from_bytes(b"bad \xff bytes.txt"));
        assert!(screen.did(|effect| matches!(
            effect,
            Effect::Open(files, ..) if files.iter().any(|(known, _)| *known == path)
        )));
    }
}

fn icon_theme(folder: &Path) -> Icons {
    let root = folder.join("icons");
    write(
        root.join("test/index.theme"),
        "[Icon Theme]\nName=test\nDirectories=all\n\n[all]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n",
    );
    for (name, colour) in [
        ("folder", "#ff0000"),
        ("folder-git", "#00ff00"),
        ("text-plain", "#0000ff"),
    ] {
        write(
            root.join(format!("test/all/{name}.svg")),
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><rect width=\"48\" height=\"48\" fill=\"{colour}\"/></svg>"
            ),
        );
    }
    Icons::new(Arc::new(IconTheme::load_from("test", &[root])))
}

#[test]
fn icons_come_from_the_theme_or_are_drawn() {
    for mode in MODES {
        let mut screen = Screen::with(config(mode), |home| {
            sample(home);
            fs::create_dir(home.join("project.git")).unwrap();
            write(home.join("song.mp3"), "x");
        });
        screen.app.icons = icon_theme(screen.folder.path());
        for (name, colour) in [
            ("Documents", [255, 0, 0]),
            ("project.git", [0, 255, 0]),
            ("alpha.txt", [0, 0, 255]),
        ] {
            let area = icon_area(&mut screen, name);
            let picture = picture(&mut screen);
            assert_eq!(picture.at(area.center()), colour, "{name}");
            let size = picture
                .within(area.expand(4.0))
                .filter(|(_, known)| *known == colour)
                .count() as f32;
            assert!((size.sqrt() - area.width).abs() <= 2.0, "{name}: {size}");
        }
        let area = icon_area(&mut screen, "song.mp3");
        let back = rgb(screen.app.style.background);
        assert!(picture(&mut screen).ink(area, back).is_some());
    }
}

#[test]
fn pictures_keep_their_shape() {
    for mode in MODES {
        let mut config = config(mode);
        config.view.icon_size = 64;
        let mut screen = Screen::with(config, |home| {
            fs::create_dir_all(home).unwrap();
            for (name, width, height) in [
                ("wide.png", 400, 100),
                ("tall.png", 100, 400),
                ("tiny.png", 8, 8),
            ] {
                image::RgbImage::from_pixel(width, height, image::Rgb([255, 0, 255]))
                    .save(home.join(name))
                    .unwrap();
            }
        });
        tell(&mut screen, PaneMessage::SetZoom(64));
        screen.wait("the thumbnails", |app| {
            app.pane()
                .entries
                .iter()
                .all(|entry| app.thumbs.contains_key(&entry.path))
        });
        for (name, width, height) in [
            ("wide.png", 64.0, 16.0),
            ("tall.png", 16.0, 64.0),
            ("tiny.png", 8.0, 8.0),
        ] {
            let area = icon_area(&mut screen, name);
            let back = rgb(screen.app.style.background);
            let picture = picture(&mut screen);
            let ink = picture.ink(area, back).expect("a thumbnail");
            assert!((ink.width - width).abs() <= 2.0, "{name}: {ink:?}");
            assert!((ink.height - height).abs() <= 2.0, "{name}: {ink:?}");
            assert!((ink.center_x() - area.center_x()).abs() <= 1.5);
            assert!((ink.center_y() - area.center_y()).abs() <= 1.5);
            assert_eq!(picture.at(area.center()), [255, 0, 255]);
        }
    }
}

#[test]
fn thumbnails_can_be_turned_off() {
    let mut config = config(ViewMode::Icons);
    config.view.thumbnails = false;
    let mut screen = Screen::with(config, |home| {
        fs::create_dir_all(home).unwrap();
        image::RgbImage::from_pixel(64, 64, image::Rgb([255, 0, 255]))
            .save(home.join("picture.png"))
            .unwrap();
    });
    let area = icon_area(&mut screen, "picture.png");
    let picture = picture(&mut screen);
    assert!(
        picture
            .within(area)
            .all(|(_, colour)| colour != [255, 0, 255])
    );
}

#[test]
fn control_and_the_wheel_change_the_size() {
    for mode in MODES {
        let mut screen = open(mode);
        let before = cell(&mut screen, "alpha.txt");
        let point = screen.file_point("alpha.txt");
        screen.move_to(point);
        screen.hold(Modifiers::CTRL);
        screen.wheel(1.0);
        let larger = cell(&mut screen, "alpha.txt");
        assert!(larger.height > before.height);
        no_overlaps(&mut screen);
        screen.wheel(-1.0);
        screen.hold(Modifiers::empty());
        assert!(cell(&mut screen, "alpha.txt").height < larger.height);
        no_overlaps(&mut screen);
    }
}

#[test]
fn compact_rows_are_lower() {
    for mode in [ViewMode::Compact, ViewMode::Details] {
        let mut screen = Screen::with(config(mode), odd);
        let before = cell(&mut screen, "alpha.txt").height;
        screen.app.config.appearance.compact_rows = true;
        tell(&mut screen, PaneMessage::Focus);
        assert!(cell(&mut screen, "alpha.txt").height < before);
        no_overlaps(&mut screen);
        screen.click_file("beta.txt");
        assert_eq!(screen.selected(), ["beta.txt"]);
    }
}

#[test]
fn modes_can_be_switched_with_keys() {
    let mut screen = open(ViewMode::Icons);
    let id = pane_id(&screen);
    screen.key("ctrl+3");
    assert!(screen.is_shown(&ids::column(id, Column::Name)));
    screen.click_file("alpha.txt");
    assert_eq!(screen.selected(), ["alpha.txt"]);
    screen.key("ctrl+2");
    assert!(!screen.is_shown(&ids::column(id, Column::Name)));
    screen.click_file("beta.txt");
    assert_eq!(screen.selected(), ["beta.txt"]);
    screen.key("ctrl+1");
    screen.click_file("gamma.md");
    assert_eq!(screen.selected(), ["gamma.md"]);
}

#[test]
fn the_trash_shows_where_files_came_from() {
    let mut config = with_columns(&[Column::Name]);
    config.view.trash_columns = vec![Column::Name.into(), Column::Location.into()];
    let mut screen = Screen::with(config, sample);
    screen.go(screen.path("Documents"));
    screen.select(&["letter.txt"]);
    screen.key("delete");
    let id = pane_id(&screen);
    screen.app.navigate(id, Location::Trash);
    screen.command(Command::Reload);
    assert_eq!(
        on_item(&mut screen, "letter.txt"),
        ["letter.txt", "~/Documents"]
    );
}

#[test]
fn a_moved_file_is_not_lost_with_a_folder_that_vanishes() {
    let mut screen = open(ViewMode::Details);
    let target: PathBuf = screen.path("Music");
    let to = screen.file_point("Music");
    drag_to(&mut screen, "alpha.txt", to);
    fs::remove_dir(&target).unwrap();
    screen.release(Button::Left);
    assert!(screen.path("alpha.txt").exists() || target.join("alpha.txt").exists());
}
