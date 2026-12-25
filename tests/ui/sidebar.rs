use crate::support::{PATIENCE, Screen, plain, sample, write};
use iced::mouse::Button;
use iced::widget::Id;
use iced::{Color, Point, Rectangle, Vector};
use iced_test::selector::Candidate;
use image::RgbaImage;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::slice;
use std::sync::Arc;
use std::time::Instant;
use zestfiles::app::dialog::{Dialog, PasswordFor};
use zestfiles::app::effect::Effect;
use zestfiles::app::ids::zone;
use zestfiles::app::message::{
    DragMessage, DropAction, DropZone, Failure, FailureKind, Loaded, Message, OpenIn,
    SidebarMessage,
};
use zestfiles::app::{Drag, Start};
use zestfiles::ui::icons::Icons;
use zestfiles::ui::sidebar::ids;
use zestfiles::ui::tags;
use zestfiles_core::config::{Config, Section};
use zestfiles_core::devices::{Device, DeviceKind, Usage};
use zestfiles_core::icons::IconTheme;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::network::{Host, Origin, Protocol, Server, Share};
use zestfiles_core::places::{Bookmark, Place, path_to_uri, read_bookmarks, write_bookmarks};
use zestfiles_core::session::Session;
use zestfiles_core::theme::Theme;

const GB: u64 = 1_000_000_000;

fn device(name: &str, kind: DeviceKind) -> Device {
    Device {
        node: PathBuf::from("/dev").join(name),
        parent: None,
        label: name.into(),
        file_system: "ext4".into(),
        size: 500 * GB,
        mount: None,
        kind,
        ejectable: false,
        locked: false,
        system: false,
        uuid: String::new(),
    }
}

fn usage(total: u64, free: u64) -> Option<Usage> {
    Some(Usage {
        total,
        free,
        available: free,
    })
}

#[test]
fn the_free_space_of_the_folder_follows_the_drive() {
    let mut screen = Screen::new();
    let home = screen.home();
    let on = |name: &str, mount: &Path| Device {
        mount: Some(mount.into()),
        ..device(name, DeviceKind::Removable)
    };
    let outer = on("outer", Path::new("/"));
    let inner = on("inner", &home);
    let shown = |screen: &Screen| screen.app.pane().usage;
    let mut load = |before: Option<Usage>, devices: Vec<(Device, Option<Usage>)>| {
        screen.app.pane_mut().usage = before;
        screen.send(Message::Loaded(Loaded::Devices(devices)));
        shown(&screen)
    };
    let before = usage(500 * GB, 310 * GB);
    let after = usage(500 * GB, 120 * GB);
    let other = usage(500 * GB, 7 * GB);
    assert_eq!(load(before, vec![(outer.clone(), after)]), after);
    assert_eq!(
        load(before, vec![(inner.clone(), after), (outer.clone(), other)]),
        after
    );
    assert_eq!(
        load(before, vec![(outer.clone(), usage(80 * GB, GB))]),
        before
    );
    assert_eq!(load(before, vec![(outer.clone(), None)]), before);
    assert_eq!(load(None, vec![(outer, after)]), None);
    let elsewhere = on("elsewhere", &home.join("Music"));
    assert_eq!(load(before, vec![(elsewhere, after)]), before);
}

fn share(label: &str, path: &Path, origin: Origin, mounted: bool) -> Share {
    Share {
        label: label.into(),
        source: format!("smb://nas.local/{label}"),
        path: path.into(),
        protocol: Protocol::Smb,
        origin,
        mounted,
    }
}

fn host(name: &str, uri: &str, protocol: Protocol) -> Host {
    Host {
        name: name.into(),
        uri: uri.into(),
        protocol,
    }
}

fn furnish(screen: &mut Screen) {
    let home = screen.home();
    screen.app.sidebar.places = [
        ("Documents", "folder-documents"),
        ("Music", "folder-music"),
        ("Pictures", "folder-pictures"),
    ]
    .map(|(name, icon)| Place {
        label: name.into(),
        path: home.join(name),
        icon: icon.into(),
    })
    .into();
    let bookmarks = [
        Bookmark::for_path(&home.join("Documents")),
        Bookmark {
            uri: path_to_uri(&home.join("gone")),
            label: Some("A project with a very long name that has no place to go".into()),
        },
        Bookmark {
            uri: "sftp://me@box/srv".into(),
            label: None,
        },
    ];
    write_bookmarks(&screen.app.env.bookmarks_file, &bookmarks).unwrap();
    screen.send(Message::Sidebar(SidebarMessage::Refresh));
    let system = Device {
        label: "File system".into(),
        mount: Some("/".into()),
        system: true,
        ..device("nvme0n1p2", DeviceKind::Internal)
    };
    let stick = Device {
        label: "Holiday pictures of everyone, 2019 to 2026".into(),
        mount: Some(home.join("Pictures")),
        ejectable: true,
        ..device("sdb1", DeviceKind::Removable)
    };
    let data = Device {
        label: "Data".into(),
        mount: Some(home.join("Music")),
        ..device("sda1", DeviceKind::Internal)
    };
    let vault = Device {
        label: "Vault".into(),
        locked: true,
        ejectable: true,
        ..device("sdc1", DeviceKind::Encrypted)
    };
    let backup = Device {
        label: "Backup".into(),
        ..device("sdd1", DeviceKind::Internal)
    };
    let phone = Device {
        label: "Pixel".into(),
        ..device("phone", DeviceKind::Phone)
    };
    screen.send(Message::Loaded(Loaded::Devices(vec![
        (system, usage(500 * GB, 120 * GB)),
        (data, usage(4000 * GB, 1500 * GB)),
        (stick, usage(32 * GB, GB)),
        (vault, None),
        (backup, None),
        (phone, None),
    ])));
    screen.send(Message::Loaded(Loaded::Shares(vec![
        share("backup", &home.join("shared"), Origin::Fstab, true),
        share("media", &home.join("media"), Origin::Gvfs, true),
        share("archive", &home.join("archive"), Origin::Fstab, false),
    ])));
    screen.send(Message::Loaded(Loaded::Hosts(vec![
        host("nas", "smb://nas.local", Protocol::Smb),
        host("nas", "sftp://nas.local", Protocol::Sftp),
        host("Build server", "sftp://build.example.com/", Protocol::Sftp),
    ])));
}

fn servers(config: &mut Config) {
    config.servers = vec![Server {
        name: "Build server".into(),
        uri: "sftp://build.example.com".into(),
    }];
}

fn furnished(change: impl FnOnce(&mut Config)) -> Screen {
    let mut config = plain();
    servers(&mut config);
    change(&mut config);
    let mut screen = Screen::with(config, sample);
    furnish(&mut screen);
    screen.resize(900.0, 2400.0);
    screen
}

fn only(section: Section) -> Screen {
    furnished(|config| config.interface.sections = vec![section])
}

fn bare(section: Section) -> Screen {
    let mut config = plain();
    config.interface.sections = vec![section];
    Screen::with(config, sample)
}

fn tree(files: impl FnOnce(&Path)) -> Screen {
    let mut config = plain();
    config.interface.tree = true;
    config.interface.sections = vec![Section::Places];
    let mut screen = Screen::with(config, files);
    screen.resize(900.0, 1600.0);
    screen
}

fn area(screen: &mut Screen) -> Rectangle {
    screen.bounds(ids::scroll())
}

fn texts(screen: &mut Screen) -> Vec<(String, Rectangle)> {
    let area = area(screen);
    screen
        .texts()
        .into_iter()
        .filter(|(_, bounds)| area.contains(bounds.center()))
        .collect()
}

fn labels(screen: &mut Screen) -> Vec<String> {
    texts(screen).into_iter().map(|(text, _)| text).collect()
}

fn shows(screen: &mut Screen, text: &str) -> bool {
    labels(screen).iter().any(|label| label == text)
}

fn all_at(screen: &mut Screen, text: &str) -> Vec<Rectangle> {
    texts(screen)
        .into_iter()
        .filter(|(label, _)| label == text)
        .map(|(_, bounds)| bounds)
        .collect()
}

fn at(screen: &mut Screen, text: &str) -> Rectangle {
    all_at(screen, text)
        .first()
        .copied()
        .unwrap_or_else(|| panic!("“{text}” is not in {:?}", labels(screen)))
}

fn point(screen: &mut Screen, text: &str) -> Point {
    at(screen, text).center()
}

fn press(screen: &mut Screen, text: &str, button: Button) {
    let point = point(screen, text);
    screen.click_at(point, button);
}

fn click(screen: &mut Screen, text: &str) {
    press(screen, text, Button::Left);
}

fn click_action(screen: &mut Screen, path: impl AsRef<Path>) {
    screen.click_id(ids::action(path.as_ref()));
}

fn expand(screen: &mut Screen, folder: impl AsRef<Path>) {
    screen.click_id(ids::expander(folder.as_ref()));
}

fn location(screen: &Screen) -> Location {
    screen.app.pane().location().clone()
}

fn menu_labels(screen: &Screen) -> Vec<String> {
    let menu = screen.app.menu.as_ref().expect("a menu");
    menu.entries
        .iter()
        .map(|entry| entry.label().to_string())
        .filter(|label| !label.is_empty())
        .collect()
}

fn drag_over(screen: &mut Screen, paths: &[PathBuf], point: Point) {
    screen.app.drag = Some(Drag {
        paths: paths.to_vec(),
        copy_only: false,
        own: true,
        native: true,
        point,
        over: None,
        action: None,
        since: screen.app.now,
        edge: None,
    });
    screen.send(Message::Drag(DragMessage::Motion(point)));
}

fn drop_at(screen: &mut Screen, paths: &[PathBuf], point: Point) {
    drag_over(screen, paths, point);
    screen.send(Message::Drag(DragMessage::Drop {
        point,
        paths: paths.to_vec(),
        action: DropAction::Move,
    }));
}

fn shot(screen: &mut Screen) -> RgbaImage {
    let file = screen.folder.path().join("shot.png");
    screen.picture(&file);
    image::open(file).unwrap().to_rgba8()
}

fn pixel(image: &RgbaImage, point: Point) -> Color {
    let [red, green, blue, _] = image.get_pixel(point.x as u32, point.y as u32).0;
    Color::from_rgb8(red, green, blue)
}

fn distance(one: Color, other: Color) -> f32 {
    (one.r - other.r).abs() + (one.g - other.g).abs() + (one.b - other.b).abs()
}

fn same(one: Color, other: Color) -> bool {
    distance(one, other) < 0.03
}

fn points(bounds: Rectangle) -> impl Iterator<Item = Point> {
    let across = bounds.x.ceil() as u32..(bounds.x + bounds.width) as u32;
    (bounds.y.ceil() as u32..(bounds.y + bounds.height) as u32)
        .flat_map(move |y| across.clone().map(move |x| Point::new(x as f32, y as f32)))
}

fn painted(image: &RgbaImage, bounds: Rectangle, colour: Color) -> usize {
    points(bounds)
        .filter(|point| same(pixel(image, *point), colour))
        .count()
}

fn contrast(image: &RgbaImage, bounds: Rectangle, ground: Color) -> f32 {
    points(bounds)
        .map(|point| distance(pixel(image, point), ground))
        .fold(0.0, f32::max)
}

fn ground(image: &RgbaImage, text: Rectangle) -> Color {
    pixel(image, Point::new(12.0, text.center_y()))
}

fn blend(over: Color, amount: f32, under: Color) -> Color {
    zestfiles::ui::kit::mix(under, over, amount)
}

fn icon_box(text: Rectangle, size: f32) -> Rectangle {
    Rectangle {
        x: text.x - 8.0 - size,
        y: text.center_y() - size / 2.0,
        width: size,
        height: size,
    }
}

fn assert_tidy(screen: &mut Screen, what: &str) {
    let area = area(screen);
    let right = area.x + area.width - 8.0;
    let shown = screen.find_all(|candidate| match candidate {
        Candidate::Text {
            content,
            bounds,
            visible_bounds: Some(_),
            ..
        } => Some((content.to_string(), bounds)),
        _ => None,
    });
    let shown: Vec<_> = shown
        .into_iter()
        .filter(|(_, bounds)| bounds.x < area.x + area.width && area.contains(bounds.center()))
        .collect();
    assert!(!shown.is_empty(), "{what}: nothing is shown");
    for (index, (text, bounds)) in shown.iter().enumerate() {
        assert!(
            bounds.x >= area.x + 8.0 && bounds.x + bounds.width <= right + 0.5,
            "{what}: “{text}” leaves the sidebar: {bounds:?}"
        );
        for (other, taken) in &shown[index + 1..] {
            assert!(
                bounds
                    .intersection(taken)
                    .is_none_or(|both| both.width < 1.0 || both.height < 1.0),
                "{what}: “{text}” {bounds:?} covers “{other}” {taken:?}"
            );
        }
    }
    let image = shot(screen);
    let back = screen.app.style.sidebar;
    let edge = Rectangle {
        x: right + 1.0,
        width: 6.0,
        ..area
    };
    let stray = points(edge)
        .filter(|point| point.y < image.height() as f32)
        .find(|point| !same(pixel(&image, *point), back));
    assert_eq!(stray, None, "{what}: something is drawn beyond the rows");
}

#[test]
fn places_are_listed_in_order() {
    let mut screen = only(Section::Places);
    let expected = [
        "Places",
        "Home",
        "Documents",
        "Music",
        "Pictures",
        "Recent",
        "Trash",
        "File system",
    ];
    assert_eq!(labels(&mut screen), expected);
    let tops: Vec<f32> = texts(&mut screen).iter().map(|(_, at)| at.y).collect();
    assert!(
        tops.is_sorted_by(|one, next| one + 12.0 < *next),
        "{tops:?}"
    );
}

#[test]
fn a_click_on_a_place_opens_it() {
    let mut screen = only(Section::Places);
    for (name, expected) in [
        ("Documents", Location::Path(screen.path("Documents"))),
        ("Recent", Location::Recent),
        ("Trash", Location::Trash),
        ("File system", Location::Path("/".into())),
        ("Home", Location::Path(screen.home())),
    ] {
        click(&mut screen, name);
        assert_eq!(location(&screen), expected, "{name}");
        assert_eq!(screen.app.tabs.len(), 1);
    }
}

#[test]
fn a_middle_click_opens_a_tab_behind_the_current_one() {
    let mut screen = only(Section::Places);
    press(&mut screen, "Music", Button::Middle);
    assert_eq!(screen.app.tabs.len(), 2);
    assert_eq!(location(&screen), Location::Path(screen.home()));
    assert_eq!(
        *screen.app.tabs[1].pane().location(),
        Location::Path(screen.path("Music"))
    );
}

#[test]
fn a_middle_click_opens_a_window_when_configured() {
    let mut screen = furnished(|config| config.behaviour.middle_click_opens_tab = false);
    press(&mut screen, "Trash", Button::Middle);
    assert_eq!(screen.app.tabs.len(), 1);
    assert!(
        screen
            .did(|effect| matches!(effect, Effect::NewWindow(Some(place)) if place == "trash:///"))
    );
}

#[test]
fn a_right_click_opens_the_menu_under_the_pointer() {
    let mut screen = only(Section::Places);
    let point = point(&mut screen, "Music") + Vector::new(7.0, 3.0);
    screen.click_at(point, Button::Right);
    assert_eq!(screen.app.menu.as_ref().unwrap().position, point);
    assert_eq!(location(&screen), Location::Path(screen.home()));
    screen.choose("Open in new tab");
    assert_eq!(location(&screen), Location::Path(screen.path("Music")));
    assert_eq!(screen.app.tabs.len(), 2);
}

#[test]
fn the_menu_follows_the_pointer_in_a_scrolled_sidebar() {
    let mut screen = only(Section::Tags);
    screen.resize(420.0, 300.0);
    let middle = area(&mut screen).center();
    screen.move_to(middle);
    screen.wheel(-20.0);
    let purple = point(&mut screen, "Purple");
    assert!(purple.y < 300.0);
    screen.click_at(purple, Button::Right);
    assert_eq!(screen.app.menu.as_ref().unwrap().position, purple);
}

#[test]
fn hidden_places_are_left_out_until_shown_again() {
    let mut screen = only(Section::Places);
    for name in ["Music", "Recent", "Trash", "File system"] {
        press(&mut screen, name, Button::Right);
        screen.choose("Hide");
        assert!(!shows(&mut screen, name), "{name} is still shown");
    }
    assert_eq!(
        labels(&mut screen),
        ["Places", "Home", "Documents", "Pictures"]
    );
    let (saved, _) = zestfiles_core::config::load(&screen.app.env.config_file).unwrap();
    assert_eq!(saved.interface.hidden_places.len(), 4);
    press(&mut screen, "Home", Button::Right);
    screen.choose("Show hidden");
    screen.choose("Show all");
    assert_eq!(labels(&mut screen).len(), 8);
}

#[test]
fn sections_follow_the_configured_order() {
    let mut screen = furnished(|config| {
        config.interface.sections = vec![Section::Tags, Section::Network, Section::Places];
    });
    let shown = labels(&mut screen);
    let place = |title: &str| shown.iter().position(|label| label == title);
    assert_eq!(place("Tags"), Some(0));
    assert!(place("Tags") < place("Network") && place("Network") < place("Places"));
    assert_eq!(place("Bookmarks"), None);
    assert_eq!(place("Devices"), None);
    let mut screen = furnished(|config| config.interface.sections.clear());
    assert_eq!(labels(&mut screen), [""; 0]);
}

#[test]
fn a_click_on_a_title_collapses_only_its_section() {
    let mut screen = furnished(|_| {});
    for (title, inside) in [
        ("Places", "Recent"),
        ("Bookmarks", "srv on box"),
        ("Devices", "Backup"),
        ("Network", "Connect to server"),
        ("Tags", "Green"),
    ] {
        let before = labels(&mut screen);
        assert!(before.iter().any(|label| label == inside), "{inside}");
        click(&mut screen, title);
        assert!(!shows(&mut screen, inside), "{title} did not close");
        for other in ["Places", "Bookmarks", "Devices", "Network", "Tags"] {
            assert!(shows(&mut screen, other), "{other} went with {title}");
        }
        click(&mut screen, title);
        assert_eq!(labels(&mut screen), before, "{title} did not open again");
    }
}

#[test]
fn a_title_reacts_to_a_click_on_its_whole_line() {
    let mut screen = only(Section::Tags);
    let title = screen.bounds(ids::title(Section::Tags));
    screen.click_at(
        Point::new(title.x + title.width - 4.0, title.center_y()),
        Button::Left,
    );
    assert_eq!(labels(&mut screen), ["Tags"]);
}

#[test]
fn the_current_place_is_highlighted_in_every_theme() {
    for theme in ["dark", "light"] {
        let mut screen = furnished(|config| {
            config.appearance.theme = theme.into();
            config.interface.sections = vec![Section::Places, Section::Tags];
        });
        let style = screen.app.style;
        for (name, other) in [("Home", "Trash"), ("Trash", "Home"), ("Blue", "Trash")] {
            click(&mut screen, name);
            screen.move_to(Point::new(800.0, 1000.0));
            let (name, other) = (at(&mut screen, name), at(&mut screen, other));
            let image = shot(&mut screen);
            assert!(same(ground(&image, name), style.selection), "{theme}");
            assert!(same(ground(&image, other), style.sidebar), "{theme}");
            assert!(painted(&image, name, style.selection_text) > 0, "{theme}");
            assert!(painted(&image, other, style.text) > 0, "{theme}");
        }
    }
}

#[test]
fn a_folder_with_two_rows_is_highlighted_once() {
    for (tree, sections, wanted) in [
        (false, vec![Section::Places, Section::Bookmarks], 0),
        (false, vec![Section::Bookmarks, Section::Places], 0),
        (true, vec![Section::Places, Section::Bookmarks], 0),
        (true, vec![Section::Bookmarks, Section::Places], 1),
    ] {
        let mut config = plain();
        config.interface.tree = tree;
        config.interface.sections = sections;
        let mut screen = Screen::with(config, sample);
        screen.resize(900.0, 1600.0);
        let bookmark = Bookmark::for_path(&screen.path("Music"));
        screen.app.sidebar.bookmarks = vec![bookmark];
        if !tree {
            screen.app.sidebar.places.push(Place {
                label: "Music".into(),
                icon: "folder-music".into(),
                path: screen.path("Music"),
            });
        }
        screen.go(screen.path("Music"));
        screen.move_to(Point::new(800.0, 1500.0));
        let rows = all_at(&mut screen, "Music");
        let image = shot(&mut screen);
        let selection = screen.app.style.selection;
        let marked: Vec<bool> = rows
            .iter()
            .map(|row| same(ground(&image, *row), selection))
            .collect();
        let mut expected = vec![false; 2];
        expected[wanted] = true;
        assert_eq!(marked, expected, "tree {tree}");
        screen.app.sidebar.collapsed.insert(Section::Places);
        let row = at(&mut screen, "Music");
        let image = shot(&mut screen);
        assert!(same(ground(&image, row), selection), "tree {tree}, folded");
    }
}

#[test]
fn a_row_under_the_pointer_is_marked() {
    let mut screen = only(Section::Places);
    let row = at(&mut screen, "Music");
    let style = screen.app.style;
    assert!(same(ground(&shot(&mut screen), row), style.sidebar));
    screen.move_to(row.center());
    assert!(same(ground(&shot(&mut screen), row), style.hover));
    screen.move_to(Point::new(800.0, 700.0));
    assert!(same(ground(&shot(&mut screen), row), style.sidebar));
}

#[test]
fn the_folder_shown_in_the_other_tab_is_highlighted_after_a_switch() {
    let mut screen = only(Section::Places);
    press(&mut screen, "Music", Button::Middle);
    screen.key("ctrl+tab");
    let row = at(&mut screen, "Music");
    screen.move_to(Point::new(800.0, 700.0));
    assert!(same(
        ground(&shot(&mut screen), row),
        screen.app.style.selection
    ));
}

fn icons(screen: &mut Screen, colours: &[(&str, &str)]) {
    let root = screen.folder.path().join("icons");
    write(
        root.join("plain/index.theme"),
        "[Icon Theme]\nName=plain\nDirectories=all\n[all]\nSize=48\nMinSize=8\nMaxSize=512\nType=Scalable\n",
    );
    for (name, colour) in colours {
        write(
            root.join(format!("plain/all/{name}.svg")),
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><rect width=\"48\" height=\"48\" fill=\"{colour}\"/></svg>"
            ),
        );
    }
    screen.app.icons = Icons::new(Arc::new(IconTheme::load_from("plain", &[root])));
}

#[test]
fn icons_come_from_the_icon_theme_in_the_configured_size() {
    for size in [16, 32] {
        let mut screen = furnished(|config| {
            config.interface.sidebar_icon_size = size;
        });
        icons(
            &mut screen,
            &[
                ("user-home", "#ff0000"),
                ("folder-music", "#00ff00"),
                ("user-trash-full", "#0000ff"),
                ("drive-harddisk", "#ffff00"),
                ("network-server", "#00ffff"),
                ("folder-remote", "#ff00ff"),
                ("folder", "#ffffff"),
            ],
        );
        let trash = point(&mut screen, "Trash");
        let file = screen.path("alpha.txt");
        drop_at(&mut screen, &[file], trash);
        let image = shot(&mut screen);
        for (name, [red, green, blue]) in [
            ("Home", [255, 0, 0]),
            ("Music", [0, 255, 0]),
            ("Documents", [255, 255, 255]),
            ("Trash", [0, 0, 255]),
            ("Data", [255, 255, 0]),
            ("Build server", [0, 255, 255]),
            ("srv on box", [255, 0, 255]),
            ("media", [255, 0, 255]),
        ] {
            let text = at(&mut screen, name);
            let size = size as f32;
            let row = Rectangle {
                y: text.y - 30.0,
                height: 80.0,
                ..icon_box(text, size)
            };
            let colour = Color::from_rgb8(red, green, blue);
            let across: Vec<f32> = points(row)
                .filter(|point| same(pixel(&image, *point), colour))
                .map(|point| point.x)
                .collect();
            let width = across.iter().copied().fold(0.0, f32::max)
                - across.iter().copied().fold(f32::MAX, f32::min)
                + 1.0;
            assert_eq!(width, size, "{name}");
        }
    }
}

#[test]
fn the_trash_icon_shows_whether_it_is_empty() {
    for themed in [false, true] {
        let mut screen = only(Section::Places);
        assert!(screen.app.sidebar.trash_empty);
        if themed {
            icons(
                &mut screen,
                &[("user-trash", "#ff0000"), ("user-trash-full", "#0000ff")],
            );
        }
        let row = at(&mut screen, "Trash");
        let look = |screen: &mut Screen| -> Vec<u32> {
            screen.move_to(Point::new(800.0, 700.0));
            let image = shot(screen);
            points(icon_box(row, 20.0))
                .map(|at| u32::from_ne_bytes(image.get_pixel(at.x as u32, at.y as u32).0))
                .collect()
        };
        let empty = look(&mut screen);
        let file = screen.path("alpha.txt");
        drop_at(&mut screen, &[file], row.center());
        assert!(!screen.app.sidebar.trash_empty);
        assert_ne!(look(&mut screen), empty, "themed: {themed}");
        press(&mut screen, "Trash", Button::Right);
        screen.choose("Empty trash");
        assert!(matches!(
            screen.app.dialogs.last(),
            Some(Dialog::Confirm(_))
        ));
        screen.key("enter");
        assert!(screen.app.sidebar.trash_empty);
        assert_eq!(look(&mut screen), empty, "themed: {themed}");
    }
}

#[test]
fn files_dropped_on_a_place_are_moved_there() {
    let mut screen = only(Section::Places);
    let file = screen.path("alpha.txt");
    let music = point(&mut screen, "Music");
    drag_over(&mut screen, slice::from_ref(&file), music);
    let row = at(&mut screen, "Music");
    let other = at(&mut screen, "Pictures");
    let image = shot(&mut screen);
    let style = screen.app.style;
    let marked = blend(style.accent, 0.2, style.sidebar);
    assert!(
        same(ground(&image, row), marked),
        "the target is not marked"
    );
    assert!(same(ground(&image, other), style.sidebar));
    drop_at(&mut screen, slice::from_ref(&file), music);
    assert!(!file.exists());
    assert_eq!(
        fs::read_to_string(screen.path("Music/alpha.txt")).unwrap(),
        "alpha\n"
    );
    assert!(screen.app.drag.is_none());
    assert!(same(ground(&shot(&mut screen), row), style.sidebar));
}

#[test]
fn files_can_be_dropped_on_home_from_anywhere() {
    let mut screen = only(Section::Places);
    screen.send(Message::Go(OpenIn::Here, Location::Path("/".into())));
    let file = screen.path("Documents/notes.md");
    let home = point(&mut screen, "Home");
    drop_at(&mut screen, slice::from_ref(&file), home);
    assert!(!file.exists());
    assert!(screen.path("notes.md").exists());
}

#[test]
fn a_folder_is_not_marked_as_a_target_for_its_own_files() {
    let mut screen = only(Section::Places);
    let file = screen.path("Music/song.ogg");
    write(&file, "song");
    let row = at(&mut screen, "Music");
    drag_over(&mut screen, slice::from_ref(&file), row.center());
    assert!(same(
        ground(&shot(&mut screen), row),
        screen.app.style.sidebar
    ));
    drop_at(&mut screen, slice::from_ref(&file), row.center());
    assert!(file.exists());
}

#[test]
fn a_folder_listed_twice_accepts_files_in_both_rows() {
    let mut screen = furnished(|config| {
        config.interface.sections = vec![Section::Places, Section::Bookmarks];
    });
    let rows = all_at(&mut screen, "Documents");
    assert_eq!(rows.len(), 2);
    for (row, name) in rows.into_iter().zip(["alpha.txt", "beta.txt"]) {
        let file = screen.path(name);
        drop_at(&mut screen, &[file], row.center());
        assert!(screen.path("Documents").join(name).exists(), "{name}");
    }
}

fn bookmark_files(screen: &Screen) -> Vec<String> {
    read_bookmarks(&screen.app.env.bookmarks_file)
        .unwrap()
        .into_iter()
        .map(|bookmark| bookmark.uri)
        .collect()
}

#[test]
fn folders_dropped_on_the_bookmarks_are_added() {
    let mut screen = bare(Section::Bookmarks);
    assert_eq!(
        labels(&mut screen),
        ["Bookmarks", "Drop folders here to add them"]
    );
    let folders = [screen.path("Music"), screen.path("Pictures")];
    let zone = screen.zone(&DropZone::Bookmarks);
    let point = zone.center();
    let style = screen.app.style;
    drag_over(&mut screen, &folders, point);
    let title = at(&mut screen, "Bookmarks");
    assert!(same(
        ground(&shot(&mut screen), title),
        blend(style.accent, 0.12, style.sidebar)
    ));
    drop_at(&mut screen, &folders, point);
    assert_eq!(labels(&mut screen), ["Bookmarks", "Music", "Pictures"]);
    assert_eq!(
        bookmark_files(&screen),
        folders.each_ref().map(|path| path_to_uri(path))
    );
    assert!(folders[0].is_dir() && folders[1].is_dir());
    let title = at(&mut screen, "Bookmarks").center();
    drop_at(&mut screen, &folders, title);
    assert_eq!(
        bookmark_files(&screen).len(),
        2,
        "a bookmark was added twice"
    );
    click(&mut screen, "Pictures");
    assert_eq!(location(&screen), Location::Path(screen.path("Pictures")));
}

#[test]
fn many_folders_dropped_at_once_are_all_saved() {
    let mut screen = bare(Section::Bookmarks);
    let folders: Vec<PathBuf> = (0..30)
        .map(|index| screen.path(&format!("Folder {index}")))
        .collect();
    for folder in &folders {
        fs::create_dir(folder).unwrap();
    }
    let title = point(&mut screen, "Bookmarks");
    drop_at(&mut screen, &folders, title);
    let expected: Vec<String> = folders.iter().map(|path| path_to_uri(path)).collect();
    assert_eq!(bookmark_files(&screen), expected);
}

#[test]
fn folders_can_be_dropped_on_collapsed_bookmarks() {
    let mut screen = bare(Section::Bookmarks);
    click(&mut screen, "Bookmarks");
    let folder = screen.path("Music");
    let title = point(&mut screen, "Bookmarks");
    drop_at(&mut screen, &[folder], title);
    assert_eq!(bookmark_files(&screen).len(), 1);
}

#[test]
fn files_dropped_beside_the_bookmarks_are_refused() {
    let mut screen = bare(Section::Bookmarks);
    let file = screen.path("alpha.txt");
    let title = at(&mut screen, "Bookmarks");
    drag_over(&mut screen, slice::from_ref(&file), title.center());
    assert!(same(
        ground(&shot(&mut screen), title),
        screen.app.style.sidebar
    ));
    drop_at(&mut screen, slice::from_ref(&file), title.center());
    assert!(file.exists());
    assert!(screen.app.sidebar.bookmarks.is_empty());
}

#[test]
fn files_dropped_on_a_bookmark_go_into_its_folder() {
    let mut screen = only(Section::Bookmarks);
    let file = screen.path("alpha.txt");
    let row = point(&mut screen, "Documents");
    drop_at(&mut screen, slice::from_ref(&file), row);
    assert!(!file.exists());
    assert!(screen.path("Documents/alpha.txt").exists());
}

#[test]
fn a_bookmark_is_renamed_moved_and_removed_from_its_menu() {
    let mut screen = bare(Section::Bookmarks);
    for folder in ["Music", "Pictures"] {
        let folder = screen.path(folder);
        screen.send(Message::Sidebar(SidebarMessage::AddBookmark(folder)));
    }
    press(&mut screen, "Pictures", Button::Right);
    screen.choose("Move up");
    assert_eq!(labels(&mut screen), ["Bookmarks", "Pictures", "Music"]);
    press(&mut screen, "Music", Button::Right);
    screen.choose("Rename…");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::BookmarkName { name, .. }) if name == "Music"
    ));
    screen.app.dialogs.clear();
    press(&mut screen, "Pictures", Button::Right);
    screen.choose("Remove bookmark");
    assert_eq!(labels(&mut screen), ["Bookmarks", "Music"]);
    assert!(screen.path("Pictures").is_dir());
}

#[test]
fn a_remote_bookmark_connects() {
    let mut screen = only(Section::Bookmarks);
    click(&mut screen, "srv on box");
    assert!(screen.did(|effect| matches!(
        effect,
        Effect::Connect { uri, open: OpenIn::Pane(_), .. } if uri == "sftp://me@box/srv"
    )));
}

#[test]
fn a_bookmark_fades_while_its_folder_is_gone() {
    for theme in ["dark", "light"] {
        let mut config = plain();
        config.appearance.theme = theme.into();
        config.interface.sections = vec![Section::Bookmarks];
        let mut screen = Screen::with(config, sample);
        for folder in ["Music", "Pictures"] {
            let folder = screen.path(folder);
            screen.send(Message::Sidebar(SidebarMessage::AddBookmark(folder)));
        }
        let strength = |screen: &mut Screen| {
            screen.move_to(Point::new(800.0, 700.0));
            let rows = ["Music", "Pictures"].map(|name| at(screen, name));
            let back = screen.app.style.sidebar;
            let image = shot(screen);
            rows.map(|row| contrast(&image, row, back))
        };
        let [music, pictures] = strength(&mut screen);
        assert!((music - pictures).abs() < 0.1, "{theme}");
        let folder = screen.path("Music");
        fs::remove_dir(&folder).unwrap();
        screen.wait("the folder to be missed", |app| {
            app.sidebar.missing.contains(&folder)
        });
        let [music, pictures] = strength(&mut screen);
        assert!(music < pictures * 0.7, "{theme}: {music} {pictures}");
        assert!(music > pictures * 0.2, "{theme}: {music} {pictures}");
        fs::create_dir(&folder).unwrap();
        screen.wait("the folder to return", |app| app.sidebar.missing.is_empty());
        let [music, pictures] = strength(&mut screen);
        assert!((music - pictures).abs() < 0.1, "{theme}");
    }
}

#[test]
fn nothing_is_dropped_into_a_folder_that_is_gone() {
    let mut screen = only(Section::Bookmarks);
    let file = screen.path("alpha.txt");
    let row = screen
        .texts()
        .into_iter()
        .find(|(text, _)| text.starts_with("A project"))
        .unwrap()
        .1;
    drop_at(&mut screen, slice::from_ref(&file), row.center());
    assert!(file.exists());
    assert!(screen.app.jobs.is_empty() && screen.toasts().is_empty());
}

fn device_bar(screen: &mut Screen, name: &str) -> (usize, usize) {
    let row = at(screen, name);
    let image = shot(screen);
    let style = screen.app.style;
    let below = Rectangle {
        y: row.y + row.height,
        width: 170.0,
        height: 14.0,
        ..row
    };
    let widest = |colour| {
        points(below)
            .map(|point| point.y as u32)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(|y| {
                let line = Rectangle {
                    y: y as f32,
                    height: 1.0,
                    ..below
                };
                painted(&image, line, colour)
            })
            .max()
            .unwrap_or(0)
    };
    (widest(style.accent), widest(style.danger))
}

#[test]
fn mounted_devices_show_their_free_space() {
    let mut screen = only(Section::Devices);
    let shown = labels(&mut screen);
    let free: Vec<&String> = shown.iter().filter(|text| text.contains("free")).collect();
    assert_eq!(free, ["112 GiB free", "1.36 TiB free", "954 MiB free"]);
    let space = at(&mut screen, "112 GiB free");
    let name = at(&mut screen, "File system");
    assert!(space.y >= name.y + name.height - 1.0 && space.y < name.y + 30.0);

    let (used, full) = device_bar(&mut screen, "File system");
    assert!(used > 0 && full == 0, "{used} {full}");
    let device = Device {
        label: "File system".into(),
        mount: Some("/".into()),
        system: true,
        ..device("nvme0n1p2", DeviceKind::Internal)
    };
    screen.send(Message::Loaded(Loaded::Devices(vec![(
        device,
        usage(500 * GB, 310 * GB),
    )])));
    let (less, _) = device_bar(&mut screen, "File system");
    assert!(less < used && less * 3 > used, "{less} {used}");
}

#[test]
fn a_nearly_full_device_is_marked() {
    let mut screen = only(Section::Devices);
    let label = labels(&mut screen)
        .into_iter()
        .find(|text| text.starts_with("Holiday"))
        .unwrap();
    assert!(label.ends_with('…'), "{label}");
    let (used, full) = device_bar(&mut screen, &label);
    assert!(used == 0 && full > 0, "{used} {full}");
}

#[test]
fn units_follow_the_settings() {
    let mut screen = furnished(|config| {
        config.view.units = zestfiles_core::format::Units::Decimal;
    });
    assert!(
        shows(&mut screen, "120 GB free"),
        "{:?}",
        labels(&mut screen)
    );
}

#[test]
fn a_mounted_device_opens_and_takes_files() {
    let mut screen = only(Section::Devices);
    let row = point(&mut screen, "Data");
    let file = screen.path("alpha.txt");
    drop_at(&mut screen, &[file], row);
    assert!(screen.path("Music/alpha.txt").exists());
    click(&mut screen, "Data");
    assert_eq!(location(&screen), Location::Path(screen.path("Music")));
}

#[test]
fn an_unmounted_device_is_mounted_and_shows_that_it_is_busy() {
    let mut screen = only(Section::Devices);
    let node = Path::new("/dev/sdd1");
    let action = ids::action(node);
    assert!(!screen.is_shown(&action));
    click(&mut screen, "Backup");
    assert!(screen.did(|effect| matches!(
        effect,
        Effect::Mount(device, OpenIn::Pane(_)) if device.node == node
    )));
    let mark = screen.bounds(action.clone());
    let accent = screen.app.style.accent;
    screen.move_to(Point::new(800.0, 700.0));
    assert!(painted(&shot(&mut screen), mark, accent) > 3);

    let devices = screen.app.sidebar.devices.clone();
    screen.send(Message::Focused(true));
    screen.send(Message::Loaded(Loaded::Devices(devices)));
    assert!(
        screen.is_shown(&action),
        "the mark went before the device was mounted"
    );
    screen.send(Message::Loaded(Loaded::Settled("/dev/other".into())));
    screen.send(Message::Loaded(Loaded::Arrived(
        OpenIn::Here,
        Err(Failure {
            kind: FailureKind::Other,
            text: "It is broken".into(),
        }),
    )));
    assert!(
        screen.is_shown(&action),
        "the mark went when another device was ready"
    );
    screen.send(Message::Loaded(Loaded::Settled(node.into())));
    assert!(!screen.is_shown(&action));
    assert_eq!(screen.toasts(), ["It is broken"]);
}

#[test]
fn a_locked_device_shows_a_lock_and_asks_for_the_password() {
    let mut screen = only(Section::Devices);
    let row = at(&mut screen, "Vault");
    let open = at(&mut screen, "Backup");
    let beside = |row: Rectangle| Rectangle {
        x: row.x + row.width + 4.0,
        width: 170.0 - row.x - row.width,
        ..row
    };
    let back = screen.app.style.sidebar;
    let image = shot(&mut screen);
    assert!(contrast(&image, beside(row), back) > 0.5);
    assert!(contrast(&image, beside(open), back) < 0.01);
    click(&mut screen, "Vault");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Password(password))
            if matches!(&password.purpose, PasswordFor::Unlock(device) if device.label == "Vault")
    ));
}

#[test]
fn the_eject_button_ejects_or_unmounts_without_opening_the_device() {
    let mut screen = only(Section::Devices);
    screen.go(screen.path("Pictures"));
    click_action(&mut screen, "/dev/sdb1");
    assert!(screen.did(
        |effect| matches!(effect, Effect::Eject(device) if device.node == Path::new("/dev/sdb1"))
    ));
    assert_eq!(location(&screen), Location::Path(screen.home()));
    assert!(screen.app.sidebar.busy.contains(Path::new("/dev/sdb1")));

    click_action(&mut screen, "/dev/sda1");
    assert!(screen.did(
        |effect| matches!(effect, Effect::Unmount(device) if device.node == Path::new("/dev/sda1"))
    ));
    assert_eq!(location(&screen), Location::Path(screen.home()));

    click_action(&mut screen, "/dev/sda1");
    click(&mut screen, "Data");
    let unmounted = |effect: &&Effect| matches!(effect, Effect::Unmount(_));
    assert_eq!(screen.performed.iter().filter(unmounted).count(), 1);
    assert_eq!(location(&screen), Location::Path(screen.home()));
    assert!(!screen.did(|effect| matches!(effect, Effect::Mount(..))));
}

#[test]
fn only_devices_that_can_be_removed_have_an_eject_button() {
    let mut screen = only(Section::Devices);
    let home = Device {
        label: "home".into(),
        mount: Some(screen.home()),
        ..device("sde1", DeviceKind::Internal)
    };
    let mut devices = screen.app.sidebar.devices.clone();
    devices.push((home, None));
    let system = Device {
        system: true,
        ejectable: true,
        mount: Some("/mnt/system".into()),
        ..device("sdg1", DeviceKind::Internal)
    };
    devices.push((system, None));
    screen.send(Message::Loaded(Loaded::Devices(devices)));
    for (name, wanted) in [
        ("sdg1", false),
        ("nvme0n1p2", false),
        ("sda1", true),
        ("sdb1", true),
        ("sdc1", true),
        ("sdd1", false),
        ("phone", false),
        ("sde1", false),
    ] {
        let id = ids::action(&Path::new("/dev").join(name));
        assert_eq!(screen.is_shown(&id), wanted, "{name}");
    }
    press(&mut screen, "home", Button::Right);
    let path = screen.app.menu.as_ref().unwrap().find("Unmount").unwrap();
    screen.send(Message::Menu(zestfiles::app::menu::MenuMessage::Choose(
        path,
    )));
    assert!(!screen.did(|effect| matches!(effect, Effect::Unmount(_))));
}

#[test]
fn an_empty_device_list_says_so() {
    let mut screen = bare(Section::Devices);
    assert_eq!(labels(&mut screen), ["Devices", "No devices"]);
}

#[test]
fn the_network_lists_shares_servers_and_new_hosts_once() {
    let mut screen = only(Section::Network);
    assert_eq!(
        labels(&mut screen),
        [
            "Network",
            "backup",
            "media",
            "archive",
            "Build server",
            "SFTP",
            "nas",
            "SMB",
            "nas",
            "SFTP",
            "Connect to server",
        ]
    );
}

#[test]
fn a_share_opens_or_is_mounted_first() {
    let mut screen = only(Section::Network);
    click(&mut screen, "backup");
    assert_eq!(location(&screen), Location::Path(screen.path("shared")));
    click(&mut screen, "archive");
    assert_eq!(location(&screen), Location::Path(screen.path("shared")));
    assert!(screen.did(
        |effect| matches!(effect, Effect::MountShare(share, OpenIn::Pane(_)) if share.label == "archive")
    ));
    let mark = ids::action(&screen.path("archive"));
    assert!(screen.is_shown(&mark));
    let arrived = Location::Path(screen.path("Music"));
    let share = screen.path("archive");
    screen.send(Message::Loaded(Loaded::Settled(share)));
    screen.send(Message::Loaded(Loaded::Arrived(
        OpenIn::Here,
        Ok(arrived.clone()),
    )));
    assert!(!screen.is_shown(&mark));
    assert_eq!(location(&screen), arrived);
}

#[test]
fn files_dropped_on_a_share_go_there() {
    let mut screen = only(Section::Network);
    fs::create_dir(screen.path("shared")).unwrap();
    let file = screen.path("alpha.txt");
    let row = point(&mut screen, "backup");
    drop_at(&mut screen, &[file], row);
    assert!(screen.path("shared/alpha.txt").exists());
}

#[test]
fn a_share_that_was_connected_here_can_be_disconnected() {
    let mut screen = only(Section::Network);
    assert!(!screen.is_shown(&ids::action(&screen.path("shared"))));
    assert!(!screen.is_shown(&ids::action(&screen.path("archive"))));
    let media = screen.path("media");
    click_action(&mut screen, &media);
    assert!(
        screen.did(|effect| matches!(effect, Effect::Disconnect(share) if share.label == "media"))
    );
    let mark = screen.bounds(ids::action(&media));
    let accent = screen.app.style.accent;
    screen.move_to(Point::new(800.0, 700.0));
    assert!(painted(&shot(&mut screen), mark, accent) > 3);
    click_action(&mut screen, &media);
    let sent = |effect: &&Effect| matches!(effect, Effect::Disconnect(_));
    assert_eq!(screen.performed.iter().filter(sent).count(), 1);
    screen.send(Message::Loaded(Loaded::Settled(media)));
    screen.send(Message::Loaded(Loaded::Notice(
        "media was disconnected".into(),
    )));
    assert_eq!(painted(&shot(&mut screen), mark, accent), 0);
}

#[test]
fn a_click_on_a_server_or_host_connects() {
    let mut screen = only(Section::Network);
    for (name, address) in [
        ("Build server", "sftp://build.example.com"),
        ("nas", "smb://nas.local"),
    ] {
        click(&mut screen, name);
        assert!(
            screen.did(|effect| matches!(effect, Effect::Connect { uri, .. } if uri == address)),
            "{name}"
        );
    }
    press(&mut screen, "Build server", Button::Right);
    assert_eq!(
        menu_labels(&screen),
        [
            "Open",
            "Open in new tab",
            "Open in new window",
            "Remove server",
            "Copy address",
            "Forget the password",
            "Hide",
            "Show hidden"
        ]
    );
    screen.choose("Remove server");
    assert!(screen.app.config.servers.is_empty());
    assert!(
        shows(&mut screen, "Build server"),
        "the found host is gone too"
    );
}

#[test]
fn connect_to_server_opens_the_dialog() {
    let mut screen = bare(Section::Network);
    click(&mut screen, "Connect to server");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Connect(_))
    ));
}

#[test]
fn the_network_is_searched_again_from_the_title() {
    let mut screen = bare(Section::Network);
    assert_eq!(labels(&mut screen), ["Network", "Connect to server"]);
    screen.click_id(ids::discover());
    assert!(screen.did(|effect| matches!(effect, Effect::Discover)));
    assert_eq!(
        labels(&mut screen),
        ["Network", "No servers found", "Connect to server"]
    );
    assert!(screen.is_shown(&ids::discover()));

    screen.app.discover();
    screen.app.discover();
    let searches = |effect: &Effect| matches!(effect, Effect::Discover);
    assert_eq!(
        screen
            .app
            .take_effects()
            .into_iter()
            .filter(searches)
            .count(),
        1
    );
    assert!(!screen.is_shown(&ids::discover()));
    assert_eq!(labels(&mut screen), ["Network", "Connect to server"]);
    let title = at(&mut screen, "Network");
    let line = Rectangle {
        x: title.x + 100.0,
        width: 90.0,
        ..title
    };
    let accent = screen.app.style.accent;
    screen.move_to(Point::new(800.0, 700.0));
    assert!(painted(&shot(&mut screen), line, accent) > 3);

    screen.send(Message::Loaded(Loaded::Hosts(vec![host(
        "nas",
        "smb://nas.local",
        Protocol::Smb,
    )])));
    assert_eq!(
        labels(&mut screen),
        ["Network", "nas", "SMB", "Connect to server"]
    );
    assert_eq!(painted(&shot(&mut screen), line, accent), 0);
}

#[test]
fn a_search_that_finds_only_known_servers_says_so() {
    let mut screen = only(Section::Network);
    screen.send(Message::Loaded(Loaded::Hosts(vec![host(
        "build",
        "sftp://build.example.com/",
        Protocol::Sftp,
    )])));
    assert!(shows(&mut screen, "No other servers found"));
    assert!(!shows(&mut screen, "build"));
}

#[test]
fn every_tag_has_its_colour_and_opens_its_files() {
    for theme in ["dark", "light"] {
        let mut screen = furnished(|config| {
            config.appearance.theme = theme.into();
            config.interface.sections = vec![Section::Tags];
        });
        let names = ["Red", "Orange", "Yellow", "Green", "Blue", "Purple", "Grey"];
        assert_eq!(labels(&mut screen)[1..], names);
        let image = shot(&mut screen);
        let style = screen.app.style;
        let mut seen: Vec<Color> = Vec::new();
        for name in names {
            let row = at(&mut screen, name);
            let dot = pixel(&image, icon_box(row, 20.0).center());
            assert!(
                same(dot, tags::colour(&screen.app, &name.to_lowercase())),
                "{name}"
            );
            assert!(
                distance(dot, style.sidebar) > 0.4,
                "{theme}: {name} is hard to see"
            );
            for other in &seen {
                assert!(
                    distance(dot, *other) > 0.15,
                    "{theme}: {name} looks like another"
                );
            }
            seen.push(dot);
        }
        let hue = |index: usize| (seen[index].r, seen[index].g, seen[index].b);
        assert!(
            matches!(hue(0), (r, g, b) if r > g && r > b),
            "{theme}: red"
        );
        assert!(
            matches!(hue(3), (r, g, b) if g > r && g > b),
            "{theme}: green"
        );
        assert!(
            matches!(hue(4), (r, g, b) if b > r && b > g),
            "{theme}: blue"
        );
        click(&mut screen, "Purple");
        assert_eq!(location(&screen), Location::Tag("purple".into()));
    }
}

#[test]
fn a_long_sidebar_scrolls_and_keeps_its_place() {
    let mut screen = furnished(|_| {});
    screen.resize(420.0, 300.0);
    assert!(shows(&mut screen, "Home") && !shows(&mut screen, "Grey"));
    let middle = area(&mut screen).center();
    screen.move_to(middle);
    screen.wheel(-200.0);
    assert!(shows(&mut screen, "Grey") && !shows(&mut screen, "Home"));
    let before = at(&mut screen, "Grey");
    let area = area(&mut screen);
    assert!(before.y + before.height <= area.y + area.height);
    screen.send(Message::Sidebar(SidebarMessage::Refresh));
    let devices = screen.app.sidebar.devices.clone();
    screen.send(Message::Loaded(Loaded::Devices(devices)));
    screen.command(Command::ToggleHidden);
    assert_eq!(at(&mut screen, "Grey"), before);
    click(&mut screen, "Green");
    assert_eq!(location(&screen), Location::Tag("green".into()));
}

fn difficult(screen: &mut Screen) {
    let strange = OsStr::from_bytes(b"caf\xe9 \xff");
    let names = [
        "an extremely long folder name that goes on and on and on and never stops ".repeat(12),
        "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW".into(),
        "two\nlines and\ttabs".into(),
        "“quotes” 'and' \"more\" & <b>tags</b>".into(),
        "👨‍👩‍👧‍👦 🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉🎉".into(),
        "فارسی نام بسیار بلند برای یک پوشه".into(),
        "x".into(),
        " ".into(),
    ];
    let home = screen.home();
    let mut bookmarks: Vec<Bookmark> = names
        .iter()
        .map(|name| Bookmark::for_path(&home.join(name)))
        .collect();
    bookmarks.push(Bookmark::for_path(&home.join(strange)));
    write_bookmarks(&screen.app.env.bookmarks_file, &bookmarks).unwrap();
    screen.send(Message::Sidebar(SidebarMessage::Refresh));
    let devices = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let device = Device {
                label: name.clone(),
                mount: (index % 2 == 0).then(|| home.join(name)),
                ejectable: index % 3 == 0,
                locked: index % 4 == 1,
                ..device(&format!("sd{index}"), DeviceKind::Removable)
            };
            (device, usage(u64::MAX, u64::MAX / 3))
        })
        .collect();
    screen.send(Message::Loaded(Loaded::Devices(devices)));
    let hosts = names
        .iter()
        .enumerate()
        .map(|(index, name)| host(name, &format!("davs://host{index}"), Protocol::Davs))
        .collect();
    screen.send(Message::Loaded(Loaded::Hosts(hosts)));
    let shares = names
        .iter()
        .map(|name| share(name, &home.join(name), Origin::Gvfs, true))
        .collect();
    screen.send(Message::Loaded(Loaded::Shares(shares)));
}

#[test]
fn difficult_names_stay_on_one_line_inside_their_row() {
    let mut screen = furnished(|_| {});
    difficult(&mut screen);
    screen.resize(900.0, 2600.0);
    assert_tidy(&mut screen, "difficult names");
    let shown = labels(&mut screen);
    let long: Vec<&String> = shown
        .iter()
        .filter(|text| text.starts_with("an extr"))
        .collect();
    assert_eq!(long.len(), 4, "{shown:?}");
    assert!(
        long.iter()
            .all(|text| text.ends_with('…') && text.len() < 40)
    );
    assert!(
        shown.iter().any(|text| text.starts_with("two lines")),
        "{shown:?}"
    );
    assert!(
        shown.iter().any(|text| text.starts_with("caf")),
        "{shown:?}"
    );
    assert!(shown.iter().all(|text| !text.contains(char::is_control)));
    let one = at(&mut screen, "x");
    for (text, bounds) in texts(&mut screen) {
        assert!(
            bounds.height <= one.height + 0.5,
            "{text} takes more than a line"
        );
    }
}

#[test]
fn an_invalid_name_still_opens_its_folder() {
    let mut screen = bare(Section::Bookmarks);
    let folder = screen.home().join(OsStr::from_bytes(b"caf\xe9"));
    fs::create_dir(&folder).unwrap();
    write(folder.join("menu.txt"), "menu");
    screen.send(Message::Sidebar(SidebarMessage::AddBookmark(
        folder.clone(),
    )));
    click(&mut screen, "caf\u{fffd}");
    assert_eq!(location(&screen), Location::Path(folder));
    assert_eq!(screen.names(), ["menu.txt"]);
}

#[test]
fn everything_stays_inside_at_every_size() {
    for theme in ["dark", "light"] {
        for (width, icon) in [
            (120.0, 16),
            (150.0, 24),
            (210.0, 20),
            (210.0, 48),
            (480.0, 32),
        ] {
            for size in [11.0, 14.0, 20.0] {
                let mut screen = furnished(|config| {
                    config.appearance.theme = theme.into();
                    config.appearance.font_size = size;
                    config.interface.sidebar_width = width;
                    config.interface.sidebar_icon_size = icon;
                });
                screen.resize(900.0, 3600.0);
                assert_tidy(&mut screen, &format!("{theme}, {width}, {icon}, {size}"));
                for node in ["/dev/sda1", "/dev/sdb1"] {
                    let button = screen.bounds(ids::action(Path::new(node)));
                    assert!(button.x > 40.0 && button.x + button.width <= width - 8.0);
                }
                let search = screen.bounds(ids::discover());
                assert!(search.x > 40.0 && search.x + search.width <= width - 8.0);
            }
        }
    }
}

#[test]
fn the_smallest_window_with_the_largest_font_still_works() {
    let mut screen = furnished(|config| config.appearance.font_size = 20.0);
    screen.resize(420.0, 300.0);
    let middle = area(&mut screen).center();
    screen.move_to(middle);
    for _ in 0..100 {
        let labels = labels(&mut screen);
        if labels.iter().any(|text| text.starts_with("Connect")) {
            break;
        }
        screen.wheel(-1.0);
    }
    let label = labels(&mut screen)
        .into_iter()
        .find(|text| text.starts_with("Connect"))
        .expect("the row to connect");
    click(&mut screen, &label);
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Connect(_))
    ));
}

#[test]
fn a_hint_with_the_full_path_appears_beside_the_row() {
    let mut screen = only(Section::Places);
    let row = at(&mut screen, "Documents");
    let edge = area(&mut screen);
    let beside = Rectangle {
        x: edge.x + edge.width + 8.0,
        y: row.y,
        width: 60.0,
        height: row.height,
    };
    let raised = screen.app.style.raised;
    assert_eq!(painted(&shot(&mut screen), beside, raised), 0);
    let started = Instant::now();
    let mut step = 0.0;
    loop {
        step = 1.0 - step;
        screen.move_to(row.center() + Vector::new(step, 0.0));
        if painted(&shot(&mut screen), beside, raised) > 100 {
            break;
        }
        assert!(started.elapsed() < PATIENCE, "no hint appeared");
    }
    screen.move_to(Point::new(800.0, 700.0));
    assert_eq!(painted(&shot(&mut screen), beside, raised), 0);
}

fn deep(home: &Path) {
    sample(home);
    for folder in [
        "Documents/Projects/One/Two/Three",
        "Documents/Archive",
        "Music/Albums",
        ".config/app/themes",
    ] {
        fs::create_dir_all(home.join(folder)).unwrap();
    }
}

#[test]
fn the_tree_opens_and_closes_folders() {
    let mut screen = tree(deep);
    assert_eq!(
        labels(&mut screen),
        [
            "Places",
            "Home",
            "Documents",
            "Music",
            "Pictures",
            "Recent",
            "Trash",
            "File system"
        ]
    );
    let documents = screen.path("Documents");
    expand(&mut screen, &documents);
    let names = labels(&mut screen);
    assert_eq!(
        names[2..6],
        ["Documents", "Archive", "Projects", "Music"],
        "{names:?}"
    );
    let steps = ["Home", "Documents", "Archive"].map(|name| at(&mut screen, name).x);
    assert!(steps[0] < steps[1] && steps[1] < steps[2], "{steps:?}");
    assert_eq!(location(&screen), Location::Path(screen.home()));

    click(&mut screen, "Projects");
    assert_eq!(
        location(&screen),
        Location::Path(screen.path("Documents/Projects"))
    );
    press(&mut screen, "Archive", Button::Middle);
    assert_eq!(screen.app.tabs.len(), 2);
    expand(&mut screen, &documents);
    assert!(!shows(&mut screen, "Archive"));
    let home = screen.home();
    expand(&mut screen, &home);
    assert!(!shows(&mut screen, "Documents"));
}

#[test]
fn the_tree_shows_no_hidden_folders_from_an_older_answer() {
    let mut screen = tree(|home| {
        sample(home);
        std::fs::create_dir(home.join(".cache")).unwrap();
    });
    assert!(!shows(&mut screen, ".cache"));
    screen.hold_back(|effect| matches!(effect, Effect::Tree(..)));
    screen.command(Command::ToggleHidden);
    screen.command(Command::ToggleHidden);
    screen.settle();
    assert_eq!(screen.held.len(), 2);
    while let Some(newest) = screen.held.pop() {
        screen.runtime.run(newest);
        screen.settle();
    }
    assert!(!shows(&mut screen, ".cache"));
    screen.let_go();
    screen.command(Command::ToggleHidden);
    screen.settle();
    assert!(shows(&mut screen, ".cache"));
}

#[test]
fn a_folder_without_folders_loses_its_expander() {
    let mut screen = tree(deep);
    let pictures = screen.path("Pictures");
    let music = screen.path("Music");
    assert!(screen.is_shown(&ids::expander(&pictures)));
    let before = at(&mut screen, "Pictures");
    expand(&mut screen, &pictures);
    assert!(!screen.is_shown(&ids::expander(&pictures)));
    assert_eq!(at(&mut screen, "Pictures"), before);
    expand(&mut screen, &music);
    assert!(screen.is_shown(&ids::expander(&music)));
    assert!(shows(&mut screen, "Albums"));
}

#[test]
fn a_late_answer_does_not_fill_a_folder_that_was_closed() {
    let mut screen = Screen::new();
    let folder = screen.path("Music");
    let inside = vec![(folder.join("Old"), "Old".to_string())];
    let answer = Message::Loaded(Loaded::Tree(folder.clone(), false, inside));
    screen.send(answer.clone());
    assert!(screen.app.sidebar.tree.is_empty());
    screen.app.sidebar.tree_open.insert(folder.clone());
    screen.send(answer);
    assert!(screen.app.sidebar.tree.contains_key(&folder));
}

#[test]
fn the_tree_opens_down_to_the_current_folder() {
    let mut screen = tree(deep);
    screen.go(screen.path("Documents/Projects/One/Two"));
    screen.move_to(Point::new(800.0, 700.0));
    let names = labels(&mut screen);
    assert_eq!(
        names[2..8],
        ["Documents", "Archive", "Projects", "One", "Two", "Music"],
        "{names:?}"
    );
    let row = at(&mut screen, "Two");
    let style = screen.app.style;
    assert!(same(ground(&shot(&mut screen), row), style.selection));
}

#[test]
fn a_window_that_starts_with_the_tree_shows_the_current_folder() {
    let mut config = plain();
    config.interface.tree = true;
    let mut screen = Screen::start(config, Session::default(), deep, |home| Start {
        locations: vec![home.join("Documents/Projects").to_string_lossy().into()],
        ..Start::default()
    });
    assert!(shows(&mut screen, "Projects"));
    screen.key("ctrl+t");
    screen.go(screen.path("Music/Albums"));
    let music = screen.path("Music");
    expand(&mut screen, &music);
    let documents = screen.path("Documents");
    expand(&mut screen, &documents);
    assert!(!shows(&mut screen, "Projects") && !shows(&mut screen, "Albums"));
    screen.key("ctrl+tab");
    assert!(shows(&mut screen, "Projects") && !shows(&mut screen, "Albums"));
}

#[test]
fn turning_the_tree_on_and_off_changes_the_places() {
    let mut screen = only(Section::Places);
    screen.go(screen.path("Documents"));
    let home = screen.home();
    assert!(!screen.is_shown(&ids::expander(&home)));
    screen.command(Command::ToggleTree);
    assert!(screen.is_shown(&ids::expander(&home)));
    assert_eq!(all_at(&mut screen, "Documents").len(), 1);
    screen.command(Command::ToggleTree);
    assert!(!screen.is_shown(&ids::expander(&home)));
}

#[test]
fn the_tree_is_shown_without_the_places_section() {
    let mut screen = tree(deep);
    screen.app.config.interface.sections = vec![Section::Tags];
    let names = labels(&mut screen);
    assert_eq!(names[..2], ["Places", "Home"]);
    assert!(!names.contains(&"Trash".into()) && names.contains(&"Tags".into()));
}

#[test]
fn a_hidden_current_folder_is_shown_in_the_tree() {
    let mut screen = tree(deep);
    screen.go(screen.path(".config/app"));
    let names = labels(&mut screen);
    assert_eq!(names[2..5], [".config", "app", "Documents"], "{names:?}");
    screen.go(screen.home());
    assert!(!shows(&mut screen, ".config"));
    screen.command(Command::ToggleHidden);
    assert!(shows(&mut screen, ".config"));
}

#[test]
fn the_tree_follows_changes_on_the_disk() {
    let mut screen = tree(deep);
    screen.go(screen.path("Documents/Projects/One"));
    let extra = screen.path("Documents/Extra");
    fs::create_dir(&extra).unwrap();
    let documents = screen.path("Documents");
    screen.wait("the new folder", |app| {
        app.sidebar.tree[&documents]
            .iter()
            .any(|(path, _)| *path == extra)
    });
    assert!(shows(&mut screen, "Extra"));
    fs::remove_dir(&extra).unwrap();
    screen.wait("the folder to go", |app| {
        app.sidebar.tree[&documents]
            .iter()
            .all(|(path, _)| *path != extra)
    });
    assert!(!shows(&mut screen, "Extra"));
}

#[test]
fn the_current_folder_is_scrolled_into_view() {
    let mut screen = tree(|home| {
        sample(home);
        for index in 0..60 {
            fs::create_dir_all(home.join(format!("Music/Album {index}/Disc"))).unwrap();
        }
    });
    screen.resize(700.0, 400.0);
    screen.go(screen.path("Music/Album 45"));
    screen.move_to(Point::new(600.0, 200.0));
    let shown = at(&mut screen, "Album 45");
    let area = area(&mut screen);
    assert!(shown.y > area.y && shown.y + shown.height < area.y + area.height);
    screen.move_to(area.center());
    screen.wheel(200.0);
    assert!(
        shows(&mut screen, "Home"),
        "the user can no longer scroll away"
    );
    screen.move_to(area.center() + Vector::new(1.0, 1.0));
    assert!(shows(&mut screen, "Home"), "the sidebar jumped back");
    screen.go(screen.path("Music/Album 46"));
    screen.move_to(Point::new(600.0, 200.0));
    assert!(shows(&mut screen, "Album 46"));
}

#[test]
fn files_can_be_dropped_into_the_tree() {
    let mut screen = tree(deep);
    let documents = screen.path("Documents");
    expand(&mut screen, &documents);
    let file = screen.path("alpha.txt");
    let row = point(&mut screen, "Archive");
    drop_at(&mut screen, &[file], row);
    assert!(screen.path("Documents/Archive/alpha.txt").exists());
}

#[test]
fn a_folder_of_the_tree_is_bookmarked_from_its_menu() {
    let mut screen = tree(deep);
    let documents = screen.path("Documents");
    expand(&mut screen, &documents);
    press(&mut screen, "Archive", Button::Right);
    assert!(!menu_labels(&screen).contains(&"Hide".into()));
    screen.choose("Add bookmark");
    let folder = screen.path("Documents/Archive");
    assert_eq!(bookmark_files(&screen), [path_to_uri(&folder)]);
}

#[test]
fn a_deep_tree_keeps_its_names_readable() {
    let path = (0..24)
        .map(|index| format!("Level {index}"))
        .collect::<PathBuf>();
    let mut screen = tree(|home| fs::create_dir_all(home.join(&path)).unwrap());
    for width in [120.0, 210.0] {
        screen.app.config.interface.sidebar_width = width;
        screen.go(screen.home());
        screen.go(screen.path(path.to_str().unwrap()));
        assert_tidy(&mut screen, "a deep tree");
        let shown = labels(&mut screen);
        assert!(
            shown.iter().filter(|text| text.starts_with("Lev")).count() == 24,
            "{shown:?}"
        );
    }
}

#[test]
fn the_home_folder_is_not_opened_twice_in_the_tree() {
    let mut screen = tree(deep);
    let mut folder = PathBuf::from("/");
    let home = screen.home();
    let parts: Vec<_> = home
        .strip_prefix("/")
        .unwrap()
        .iter()
        .map(OsStr::to_os_string)
        .collect();
    expand(&mut screen, "/");
    folder.push(&parts[0]);
    for part in &parts[1..] {
        screen.send(Message::Sidebar(SidebarMessage::TreeToggle(folder.clone())));
        folder.push(part);
    }
    assert_eq!(folder, home);
    let sidebar = area(&mut screen);
    let shown: Vec<Id> = screen
        .find_all(|candidate| Some((candidate.id()?.clone(), candidate.bounds())))
        .into_iter()
        .filter(|(_, bounds)| bounds.x < sidebar.x + sidebar.width && bounds.y >= sidebar.y)
        .map(|(id, _)| id)
        .collect();
    let count = |wanted: Id| shown.iter().filter(|id| **id == wanted).count();
    assert_eq!(count(zone(&DropZone::Folder(home.clone()))), 2);
    assert_eq!(count(ids::expander(&home)), 1);
    let documents = zone(&DropZone::Folder(home.join("Documents")));
    assert_eq!(count(documents), 1);
}

#[test]
fn colours_follow_the_theme_at_once() {
    let mut screen = only(Section::Places);
    let row = at(&mut screen, "Home");
    for theme in [Theme::light(), Theme::dark()] {
        screen.send(Message::Loaded(Loaded::Theme(Box::new(theme), None)));
        screen.move_to(Point::new(800.0, 700.0));
        let style = screen.app.style;
        let image = shot(&mut screen);
        assert!(same(ground(&image, row), style.selection));
        assert!(same(pixel(&image, Point::new(3.0, row.y)), style.sidebar));
    }
}

#[test]
fn a_bookmarks_file_that_cannot_be_read_is_not_overwritten() {
    let mut screen = Screen::new();
    let file = screen.app.env.bookmarks_file.clone();
    std::fs::create_dir_all(&file).unwrap();
    screen.send(Message::Sidebar(SidebarMessage::Refresh));
    assert_eq!(screen.toasts().len(), 1);
    let folder = screen.path("Music");
    screen.send(Message::Sidebar(SidebarMessage::AddBookmark(
        folder.clone(),
    )));
    assert!(screen.app.sidebar.bookmarks.is_empty());
    assert!(!screen.did(|effect| matches!(effect, Effect::SaveBookmarks(..))));
    std::fs::remove_dir(&file).unwrap();
    screen.send(Message::Sidebar(SidebarMessage::Refresh));
    screen.send(Message::Sidebar(SidebarMessage::AddBookmark(folder)));
    assert_eq!(screen.app.sidebar.bookmarks.len(), 1);
    assert!(file.is_file());
}

#[test]
fn home_is_listed_once() {
    let mut screen = Screen::new();
    let home = screen.home();
    screen.app.sidebar.places = vec![
        Place {
            label: "Home".into(),
            path: home.clone(),
            icon: "user-home".into(),
        },
        Place {
            label: "Documents".into(),
            path: home.join("Documents"),
            icon: "folder-documents".into(),
        },
    ];
    let homes = labels(&mut screen)
        .into_iter()
        .filter(|text| text == "Home")
        .count();
    assert_eq!(homes, 1);
}

#[test]
fn an_old_reading_of_the_bookmarks_does_not_undo_a_change() {
    let mut screen = bare(Section::Bookmarks);
    let folder = screen.path("Music");
    let added = Bookmark::for_path(&folder);
    let old = screen.app.sidebar.bookmark_saves;
    screen.send(Message::Sidebar(SidebarMessage::AddBookmark(folder)));
    let shown = |screen: &Screen| screen.app.sidebar.bookmarks.clone();
    assert_eq!(shown(&screen), std::slice::from_ref(&added));
    let read = |saves, bookmarks: Vec<Bookmark>| {
        Message::Loaded(Loaded::Places {
            bookmarks: Ok(bookmarks),
            saves,
            trash_empty: true,
        })
    };
    screen.send(read(old, Vec::new()));
    assert_eq!(shown(&screen), std::slice::from_ref(&added));
    let newer = Bookmark::for_path(&screen.path("Pictures"));
    let now = screen.app.sidebar.bookmark_saves;
    screen.send(read(now, vec![added.clone(), newer.clone()]));
    assert_eq!(shown(&screen), [added, newer]);
}

#[test]
fn a_new_bookmark_keeps_those_of_other_programs() {
    let mut screen = bare(Section::Bookmarks);
    let other = Bookmark::for_path(&screen.path("Pictures"));
    write_bookmarks(&screen.app.env.bookmarks_file, std::slice::from_ref(&other)).unwrap();
    let folder = screen.path("Music");
    let added = Bookmark::for_path(&folder);
    screen.send(Message::Sidebar(SidebarMessage::AddBookmark(folder)));
    assert_eq!(screen.app.sidebar.bookmarks, [other.clone(), added.clone()]);
    assert_eq!(bookmark_files(&screen), [other.uri, added.uri]);
}

#[test]
fn reading_the_bookmarks_waits_for_changes_that_are_being_saved() {
    let screen = bare(Section::Bookmarks);
    let folder = |number: usize| PathBuf::from(format!("/{number}"));
    let mut before = Vec::new();
    for number in 1..=40 {
        let after = vec![Bookmark::for_path(&folder(number))];
        let save = Effect::SaveBookmarks(before, after.clone());
        screen.runtime.run(save);
        before = after;
        screen.runtime.run(Effect::LoadPlaces);
    }
    let mut readings = 0;
    while readings < 40 {
        let message = screen.receiver.recv_timeout(PATIENCE).unwrap();
        let Message::Loaded(Loaded::Places {
            bookmarks, saves, ..
        }) = message
        else {
            continue;
        };
        readings += 1;
        let path = bookmarks.unwrap()[0].path().unwrap();
        let found: usize = path.to_str().unwrap()[1..].parse().unwrap();
        assert!(found >= saves && saves > 0, "{found} after {saves}");
    }
}
