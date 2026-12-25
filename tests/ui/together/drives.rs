use super::{ELSEWHERE, check_menu, check_menus, checked, finish, offers, tag};
use crate::archives::{bundle, inside};
use crate::details::{asked_inside, on_row, picture, with_columns};
use crate::drives::server::Network;
use crate::drives::{devices, internal, stick};
use crate::keys::{drive, enter, shown_folder, stop, stop_text, walk};
use crate::paste::{LAUNCHER, enabled, go, holds, menu_for};
use crate::search::{found, save_as};
use crate::support::{Screen, plain, sample, write};
use crate::tree::{details, rows, toggle};
use iced::mouse::Button;
use iced::{Event, Point, window};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zestfiles::app::dialog::{Dialog, DialogMessage};
use zestfiles::app::drives::DriveTask;
use zestfiles::app::effect::{Effect, MOUNTS};
use zestfiles::app::message::{
    DragMessage, DropAction, DropZone, Loaded, Message, OpenIn, SidebarItem, SidebarMessage,
};
use zestfiles::app::{App, Drag, Start, Thumb};
use zestfiles::ui::focus::Part;
use zestfiles_core::chooser::Request;
use zestfiles_core::config::{Column, Config, FolderSizes, OnConnect, Section};
use zestfiles_core::devices::Device;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::network::{Host, Origin, Protocol, Share};
use zestfiles_core::places::{self, Bookmark, write_bookmarks};
use zestfiles_core::session::Session;
use zestfiles_core::trash::Trash;

fn files(home: &Path) {
    sample(home);
    write(home.join("nas/songs/one.ogg"), "one");
    write(home.join("nas/songs/two.ogg"), "two");
    write(home.join("nas/report.txt"), "report");
}

fn on(
    network: &Arc<Network>,
    config: Config,
    files: impl FnOnce(&Path),
    start: impl FnOnce(&Path) -> Start,
) -> Screen {
    let session = |_: &Path| Session::default();
    Screen::start_on(network.clone(), config, session, files, |_| {}, start)
}

fn server(config: Config, files: impl FnOnce(&Path)) -> (Arc<Network>, Screen) {
    let network = Arc::new(Network::default());
    network.remote("nas");
    let screen = on(&network, config, files, |_| Start::default());
    (network, screen)
}

fn choosing(network: &Arc<Network>, request: impl FnOnce(&Path) -> Request) -> Screen {
    let mut screen = on(network, plain(), files, |home| Start {
        choose: Some(Box::new(request(home))),
        ..Start::default()
    });
    screen.send(Message::Opened(window::Id::unique()));
    screen
}

fn answered(network: &Network, screen: &mut Screen) {
    network.answer();
    screen.settle();
}

fn waiting(screen: &Screen) -> Vec<String> {
    let mut toasts = screen.toasts();
    toasts.retain(|text| text.starts_with("Waiting for "));
    toasts
}

fn names(screen: &Screen) -> Vec<String> {
    let rows = rows(screen).into_iter();
    rows.map(|(depth, name)| format!("{}{name}", "- ".repeat(depth)))
        .collect()
}

#[test]
fn a_folder_of_a_silent_server_is_opened_in_place_without_holding_up_others() {
    let (network, mut screen) = server(details(), files);
    network.silence("nas");
    toggle(&mut screen, "nas");
    toggle(&mut screen, "Documents");
    let shown = names(&screen);
    assert!(shown.contains(&"- letter.txt".to_string()), "{shown:?}");
    assert!(!shown.contains(&"- songs".to_string()), "{shown:?}");
    screen.select(&["letter.txt"]);
    screen.key("f2");
    screen.write("answer");
    screen.key("enter");
    assert!(screen.path("Documents/answer.txt").exists());
    answered(&network, &mut screen);
    let shown = names(&screen);
    assert!(shown.contains(&"- songs".to_string()), "{shown:?}");
    toggle(&mut screen, "nas/songs");
    assert!(names(&screen).contains(&"- - one.ogg".to_string()));
}

#[test]
fn folders_on_a_server_are_not_measured() {
    for allowed in [false, true] {
        let mut config = with_columns(&[Column::Name, Column::Size]);
        config.view.folder_sizes = FolderSizes::Size;
        config.view.remote_thumbnails = allowed;
        let (network, mut screen) = server(config, files);
        let known = |screen: &Screen, name: &str| {
            let known = &screen.app.pane().known;
            let path = screen.path(name);
            (known.size(&path), known.is_measuring(&path))
        };
        screen.wait("the sizes", |app| {
            let known = &app.pane().known;
            !known.is_measuring(&app.env.home.join("Documents"))
        });
        assert_eq!(known(&screen, "Documents"), (Some(20), false));
        assert_eq!(known(&screen, "nas"), (None, false));
        let nas = screen.path("nas");
        network.forget_visits();
        screen.go(&nas);
        assert_eq!(known(&screen, "nas/songs"), (None, false));
        let songs = screen.path("nas/songs");
        let visits = network.visits("songs");
        assert!(allowed || visits.is_empty(), "{visits:?}");
        assert!(visits.iter().all(|path| *path == songs), "{visits:?}");
    }
}

#[test]
fn media_details_on_a_silent_server_do_not_hold_up_near_files() {
    let pictures = |home: &Path| {
        sample(home);
        for index in 0..6 {
            picture(&home.join(format!("nas/far{index}.png")), 30 + index, 20);
        }
        picture(&home.join("near.png"), 12, 8);
        picture(&home.join("next.png"), 13, 9);
    };
    let mut columns = with_columns(&[Column::Name, Column::Dimensions]);
    columns.view.remote_thumbnails = false;
    let (network, mut screen) = server(columns, pictures);
    toggle(&mut screen, "nas");
    let media = |screen: &Screen, name: &str| {
        let known = &screen.app.pane().known;
        known.media(&screen.path(name)).and_then(|media| media.size)
    };
    screen.wait("the near pictures", |app| {
        let next = app.env.home.join("next.png");
        app.pane().known.media(&next).is_some()
    });
    assert_eq!(media(&screen, "near.png"), Some((12, 8)));
    assert_eq!(media(&screen, "nas/far0.png"), None);
    let nas = screen.path("nas");
    let asked = |network: &Network| {
        let visits = network.visits("nas");
        visits.iter().any(|path| *path != nas)
    };
    assert!(!asked(&network));

    let mut config = screen.app.config.clone();
    config.view.remote_thumbnails = true;
    network.silence("far0.png");
    network.silence("far1.png");
    picture(&screen.path("near.png"), 14, 8);
    screen.app.configure(config, false);
    screen.send(Message::Nothing);
    screen.wait("the near pictures", |app| {
        let near = app.env.home.join("near.png");
        let media = app.pane().known.media(&near);
        media.is_some_and(|media| media.size == Some((14, 8)))
    });
    assert_eq!(media(&screen, "nas/far0.png"), None);
    answered(&network, &mut screen);
    screen.wait("the far pictures", |app| {
        let far = app.env.home.join("nas/far5.png");
        app.pane().known.media(&far).is_some()
    });
    assert_eq!(media(&screen, "nas/far0.png"), Some((30, 20)));
    assert_eq!(on_row(&mut screen, "far5.png").len(), 2);
}

#[test]
fn pictures_on_a_server_get_thumbnails_unless_it_is_switched_off() {
    let pictures = |home: &Path| picture(&home.join("nas/far.png"), 30, 20);
    let has_thumbnail = |app: &App| {
        let far = app.env.home.join("nas/far.png");
        matches!(app.thumbs.get(&far), Some(Thumb::Ready(..)))
    };
    let (_network, mut screen) = server(plain(), pictures);
    screen.go(screen.path("nas"));
    screen.wait("the thumbnail", has_thumbnail);

    let mut config = plain();
    config.view.remote_thumbnails = false;
    let (network, mut screen) = server(config, pictures);
    screen.go(screen.path("nas"));
    let far = screen.path("nas/far.png");
    assert!(!screen.app.thumbs.contains_key(&far));
    assert!(!network.visits("nas").contains(&far));
    let mut config = screen.app.config.clone();
    config.view.remote_thumbnails = true;
    screen.app.configure(config, false);
    screen.send(Message::Nothing);
    screen.wait("the thumbnail", has_thumbnail);
}

#[test]
fn pictures_in_folders_on_a_server_are_not_read() {
    let albums = |home: &Path| {
        picture(&home.join("album/a.png"), 30, 20);
        picture(&home.join("nas/b.png"), 30, 20);
    };
    let (network, mut screen) = server(plain(), albums);
    assert_eq!(asked_inside(&screen), ["album", "nas"]);
    screen.wait("the thumbnail", |app| {
        let pane = app.pane();
        let album = pane.find(&app.env.home.join("album")).unwrap();
        !app.previews_inside(pane, album).is_empty()
    });
    let pane = screen.app.pane();
    let nas = pane.find(&screen.path("nas")).unwrap();
    assert!(screen.app.previews_inside(pane, nas).is_empty());
    let visits = network.visits("nas");
    assert!(visits.iter().all(|path| *path == nas.path), "{visits:?}");
}

#[test]
fn an_archive_on_a_silent_server_is_waited_for_and_can_be_left() {
    let archive = |home: &Path| {
        files(home);
        bundle(home, "nas/bundle.zip", None);
    };
    let (network, mut screen) = server(plain(), archive);
    let nas = screen.path("nas");
    screen.go(&nas);
    network.forget_visits();
    screen.menu_on("bundle.zip");
    assert_eq!(enabled(&screen, "Browse"), Some(true));
    assert_eq!(enabled(&screen, "Extract here"), Some(true));
    screen.key("escape");
    assert_eq!(network.visits("nas"), [""; 0].map(PathBuf::from));

    network.silence("bundle.zip");
    screen.open_file("bundle.zip");
    screen.wait("the message", |app| !app.toasts.is_empty());
    let file = screen.path("nas/bundle.zip");
    assert_eq!(
        waiting(&screen),
        [format!("Waiting for {}", file.display())]
    );
    screen.click("Cancel");
    answered(&network, &mut screen);
    assert_eq!(shown_folder(&screen), nas);

    network.silence("bundle.zip");
    screen.open_file("bundle.zip");
    screen.command(Command::Home);
    answered(&network, &mut screen);
    assert_eq!(shown_folder(&screen), screen.home());
    screen.wait("the tab of the archive", |app| app.tabs.len() == 2);
    screen.key("ctrl+tab");
    assert_eq!(inside(&screen), Some((file, PathBuf::new())));
    screen.wait("the list", |app| !app.pane().is_empty());
    check_menus(&mut screen, "archive on a server", &["docs", "top.txt"]);
}

#[test]
fn a_file_chooser_opens_although_its_folder_does_not_answer() {
    let network = Arc::new(Network::default());
    network.remote("nas");
    network.silence("nas");
    let mut screen = choosing(&network, |home| Request {
        folder: Some(home.join("nas/songs")),
        ..Request::default()
    });
    assert_eq!(screen.app.tabs.len(), 1);
    assert_eq!(shown_folder(&screen), screen.path("nas/songs"));
    let then = Instant::now() + Duration::from_secs(2);
    screen.interact(Event::Window(window::Event::RedrawRequested(then)));
    assert!(screen.app.pane().slow && screen.shows("Loading"));
    screen.click("Home");
    assert!(screen.names().contains(&"alpha.txt".to_string()));
    answered(&network, &mut screen);
    assert_eq!(shown_folder(&screen), screen.home());
    screen.open_file("alpha.txt");
    assert!(screen.exited);
}

#[test]
fn a_file_chooser_starts_in_the_first_folder_that_exists() {
    let network = Arc::new(Network::default());
    network.remote("nas");
    let mut screen = choosing(&network, |home| Request {
        folder: Some(home.join("nas/gone")),
        ..Request::default()
    });
    assert_eq!(shown_folder(&screen), screen.home());
    assert!(screen.toasts().is_empty());
    screen.key("escape");

    network.silence("nas");
    let mut screen = choosing(&network, |home| Request {
        file: Some(home.join("nas/songs/two.ogg")),
        folder: Some(home.join("Music")),
        ..Request::default()
    });
    answered(&network, &mut screen);
    assert_eq!(shown_folder(&screen), screen.path("nas/songs"));
    assert_eq!(
        screen.app.pane().selected_paths(),
        [screen.path("nas/songs/two.ogg")]
    );
    assert_eq!(screen.app.tabs.len(), 1);
}

#[test]
fn drives_are_not_announced_in_a_file_chooser() {
    let network = Arc::new(Network::default());
    let mut screen = choosing(&network, |_| Request::default());
    screen.app.config.behaviour.on_connect = OnConnect::Open;
    devices(&mut screen, &[internal()]);
    let photos = Device {
        mount: Some(screen.path("Pictures")),
        ..stick("sdq", 1, "Photos")
    };
    devices(&mut screen, &[internal(), photos]);
    assert!(screen.toasts().is_empty());
    assert!(!screen.did(|effect| matches!(effect, Effect::Drives(_))));
    screen.click("Photos");
    assert_eq!(shown_folder(&screen), screen.path("Pictures"));
    assert_eq!(screen.app.tabs.len(), 1);
}

#[test]
fn results_on_a_server_are_renamed_with_the_names_beside_them() {
    let (network, mut screen) = server(plain(), |home| {
        files(home);
        write(home.join("Documents/report.txt"), "near");
        write(home.join("nas/taken 1.txt"), "");
    });
    screen.key("ctrl+f");
    screen.write("report");
    checked(&mut screen);
    assert_eq!(found(&screen), ["report.txt", "report.txt"]);
    screen.command(Command::SelectAll);
    network.silence("nas");
    screen.command(Command::Rename);
    assert!(screen.app.dialogs.is_empty());
    screen.wait("the message", |app| !app.toasts.is_empty());
    answered(&network, &mut screen);
    let Some(Dialog::BulkRename(rename)) = screen.app.dialogs.last() else {
        panic!("no rename dialog");
    };
    assert!(waiting(&screen).is_empty());
    let known = rename.known.as_ref().unwrap();
    assert!(known.contains(&screen.path("nas/taken 1.txt")));
    assert!(known.contains(&screen.path("Documents/letter.txt")));
}

#[test]
fn a_saved_search_on_a_silent_server_can_be_left() {
    let (network, mut screen) = server(plain(), files);
    let nas = screen.path("nas");
    screen.go(&nas);
    screen.key("ctrl+f");
    screen.write("one");
    checked(&mut screen);
    save_as(&mut screen, "Songs");
    let home = screen.home();
    screen.go(&home);
    network.silence("nas");
    screen.click("Songs");
    assert!(screen.names().is_empty());
    screen.click("Home");
    let shown = screen.names();
    assert!(shown.contains(&"alpha.txt".to_string()));
    answered(&network, &mut screen);
    assert_eq!(screen.names(), shown);
    screen.click("Songs");
    checked(&mut screen);
    assert_eq!(found(&screen), ["one.ogg"]);
}

#[test]
fn launchers_on_a_server_show_their_file_name() {
    let (network, mut screen) = server(details(), |home| {
        write(home.join("near.desktop"), LAUNCHER);
        write(home.join("nas/far.desktop"), LAUNCHER);
    });
    toggle(&mut screen, "nas");
    let named = |screen: &Screen, name: &str| {
        let pane = screen.app.pane();
        let entry = pane.find(&screen.path(name)).unwrap();
        screen.app.launcher_name(entry).is_some()
    };
    assert!(named(&screen, "near.desktop"));
    assert!(!named(&screen, "nas/far.desktop"));
    network.silence("far.desktop");
    screen.open_file("far.desktop");
    assert!(screen.app.dialogs.is_empty());
    answered(&network, &mut screen);
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Launcher(_))
    ));
}

#[test]
fn a_menu_and_a_paste_do_not_wait_for_a_silent_server() {
    let (network, mut screen) = server(plain(), files);
    holds(&screen, &["alpha.txt"], false);
    network.silence("nas");
    screen.menu_on("nas");
    assert_eq!(enabled(&screen, "Paste into folder"), Some(true));
    screen.choose("Paste into folder");
    assert!(screen.app.menu.is_none());
    screen.open_file("Music");
    assert_eq!(shown_folder(&screen), screen.path("Music"));
    answered(&network, &mut screen);
    finish(&mut screen);
    assert!(screen.path("nas/alpha.txt").exists());
}

#[test]
fn a_tag_list_leaves_servers_out_and_says_nothing() {
    let (network, mut screen) = server(plain(), files);
    if !tag(&screen, "alpha.txt") {
        return;
    }
    network.silence("nas");
    go(&mut screen, Location::Tag("red".into()));
    assert_eq!(screen.names(), ["alpha.txt"]);
    assert!(screen.toasts().is_empty());
    answered(&network, &mut screen);
}

fn bookmarked(files: impl FnOnce(&Path)) -> Screen {
    let mut config = plain();
    config.interface.sections = vec![Section::Bookmarks];
    let mut screen = Screen::with(config, files);
    let bookmarks = ["Documents", "Music"].map(|name| Bookmark::for_path(&screen.path(name)));
    write_bookmarks(&screen.app.env.bookmarks_file, &bookmarks).unwrap();
    screen.send(Message::Sidebar(SidebarMessage::Refresh));
    screen
}

#[test]
fn items_of_an_archive_do_not_become_bookmarks() {
    let mut screen = bookmarked(|home| {
        sample(home);
        bundle(home, "bundle.zip", None);
    });
    screen.open_file("bundle.zip");
    let row = screen.zone(&DropZone::BookmarkRow(1));
    let edge = Point::new(row.x + 40.0, row.y + 1.0);
    let paths = vec![screen.path("bundle.zip/docs")];
    for native in [false, true] {
        screen.app.drag = Some(Drag {
            paths: paths.clone(),
            copy_only: false,
            own: true,
            native,
            point: edge,
            over: None,
            action: None,
            since: screen.app.now,
            edge: None,
        });
        screen.send(Message::Drag(DragMessage::Motion(edge)));
        let drag = screen.app.drag.as_ref().unwrap();
        let over = drag.over.as_ref().map(|over| over.zone.clone());
        assert!(!matches!(over, Some(DropZone::BookmarkGap(_))), "{over:?}");
    }
    screen.send(Message::Drag(DragMessage::Drop {
        point: edge,
        paths,
        action: DropAction::Copy,
    }));
    finish(&mut screen);
    assert_eq!(screen.app.sidebar.bookmarks.len(), 2);
    assert!(screen.path("Music/docs/one.txt").exists());
}

#[test]
fn bookmarks_above_saved_searches_are_sorted_and_reached_by_key() {
    let mut screen = bookmarked(sample);
    screen.key("ctrl+f");
    screen.write("letter");
    checked(&mut screen);
    save_as(&mut screen, "Letters");
    let first = screen.zone(&DropZone::BookmarkRow(0));
    let second = screen.zone(&DropZone::BookmarkRow(1));
    screen.move_to(first.center());
    screen.press(Button::Left);
    screen.move_to(Point::new(second.x + 40.0, second.y + second.height - 1.0));
    screen.release(Button::Left);
    let titles = |screen: &Screen| {
        let known = screen.app.sidebar.bookmarks.iter();
        known.map(Bookmark::title).collect::<Vec<_>>()
    };
    assert_eq!(titles(&screen), ["Music", "Documents"]);
    enter(&mut screen, Part::Sidebar);
    walk(&mut screen, "up", "Bookmarks");
    screen.key("down");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Music"));
    screen.key("down");
    screen.key("down");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Letters"));
    screen.key("up");
    screen.key("menu");
    screen.choose("Move up");
    assert_eq!(titles(&screen), ["Documents", "Music"]);
}

fn plugged(screen: &Screen) -> Device {
    drive("stick", Some(screen.path("stick")), true)
}

#[test]
fn a_drive_that_is_ejected_leaves_archives_and_open_folders() {
    let mut screen = Screen::with(details(), |home| {
        sample(home);
        write(home.join("stick/photos/a.jpg"), "");
        bundle(home, "stick/bundle.zip", None);
    });
    let stick = plugged(&screen);
    devices(&mut screen, &[stick]);
    toggle(&mut screen, "stick");
    toggle(&mut screen, "stick/photos");
    screen.key("f3");
    screen.go(screen.path("stick"));
    screen.open_file("bundle.zip");
    assert!(inside(&screen).is_some());
    screen.key("ctrl+m");
    assert!(screen.did(|effect| matches!(effect, Effect::Eject(_))));
    let panes = &screen.app.tab().panes;
    let home = Location::Path(screen.home());
    assert!(panes.iter().all(|pane| *pane.location() == home));
    assert!(panes.iter().all(|pane| pane.open_folders().count() == 0));
    let Some(Effect::Watch(watched)) = screen
        .performed
        .iter()
        .rfind(|effect| matches!(effect, Effect::Watch(_)))
    else {
        panic!("nothing is watched");
    };
    let stick = screen.path("stick");
    assert!(!watched.iter().any(|path| path.starts_with(&stick)));
}

fn neighbours(screen: &mut Screen) -> [SidebarItem; 3] {
    let share = Share {
        label: "Album".into(),
        source: "//nas/album".into(),
        path: screen.path("Pictures"),
        protocol: Protocol::Smb,
        origin: Origin::Fstab,
        mounted: true,
    };
    let host = Host {
        name: "Printer".into(),
        uri: "smb://printer".into(),
        protocol: Protocol::Smb,
    };
    let photos = Device {
        mount: Some(screen.path("Music")),
        ..stick("sdq", 1, "Photos")
    };
    devices(screen, &[internal(), photos.clone()]);
    screen.send(Message::Loaded(Loaded::Shares(vec![share.clone()])));
    screen.send(Message::Loaded(Loaded::Hosts(vec![host.clone()])));
    [
        SidebarItem::Device(Box::new(photos)),
        SidebarItem::Share(share),
        SidebarItem::Host(host),
    ]
}

#[test]
fn menus_of_drives_and_servers_have_no_doubled_entries() {
    let mut config = plain();
    config.interface.hidden_devices = vec!["sdz-9 Data".into()];
    let network = Arc::new(Network::default());
    let mut own = on(&network, config.clone(), sample, |_| Start::default());
    let mut chooser = choosing(&network, |_| Request::default());
    chooser.app.config.interface = config.interface;
    for (screen, chooses) in [(&mut own, false), (&mut chooser, true)] {
        for item in neighbours(screen) {
            let place = format!("{item:?}");
            menu_for(screen, item);
            let entries = screen.app.menu.as_ref().unwrap().entries.clone();
            assert_eq!(enabled(screen, "Hide").is_some(), !chooses, "{place}");
            if chooses {
                let unwanted = [&ELSEWHERE[..], &["Hide", "Sidebar preferences"]].concat();
                assert_eq!(offers(&entries, &unwanted), [""; 0], "{place}");
            }
            check_menu(screen, &place);
        }
        let area = screen.bounds(zestfiles::ui::sidebar::ids::scroll());
        let empty = Point::new(area.center_x(), area.y + area.height - 4.0);
        screen.click_at(empty, Button::Right);
        assert_eq!(screen.app.menu.is_some(), !chooses);
        if !chooses {
            assert_eq!(enabled(screen, "Data"), Some(true));
            check_menu(screen, "empty part of the sidebar");
        }
    }
}

#[test]
fn a_drive_is_hidden_and_shown_by_key() {
    let mut config = plain();
    config.interface.sections = vec![Section::Devices];
    let mut screen = Screen::with(config, sample);
    neighbours(&mut screen);
    enter(&mut screen, Part::Sidebar);
    walk(&mut screen, "down", "Photos");
    screen.key("menu");
    screen.choose("Hide");
    assert!(!screen.shows("Photos"));
    assert_eq!(screen.app.config.interface.hidden_devices, ["sdq-1 Photos"]);
    screen.select(&["alpha.txt"]);
    screen.command(Command::Menu);
    let copies = crate::paste::labels_in(&screen, "Copy to");
    assert!(!copies.contains(&"Photos".to_string()), "{copies:?}");
    screen.key("escape");

    enter(&mut screen, Part::Sidebar);
    walk(&mut screen, "up", "Devices");
    screen.key("menu");
    assert_eq!(enabled(&screen, "Photos"), Some(true));
    screen.choose("Photos");
    assert!(screen.shows("Photos"));
    walk(&mut screen, "up", "Devices");
    screen.key("menu");
    screen.choose("Sidebar preferences");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Preferences(_))
    ));
    for _ in 0..100 {
        screen.key("tab");
        let place = stop(&mut screen).unwrap();
        let mut texts = screen.texts().into_iter();
        if texts.any(|(text, bounds)| {
            text == "Photos"
                && bounds.x > 300.0
                && place
                    .expand(4.0)
                    .contains(Point::new(place.x, bounds.center_y()))
        }) {
            break;
        }
    }
    screen.key("space");
    assert_eq!(screen.app.config.interface.hidden_devices, ["sdq-1 Photos"]);
}

#[test]
fn both_buttons_of_a_connected_drive_are_reached_by_key() {
    let mut screen = Screen::with(plain(), sample);
    devices(&mut screen, &[internal()]);
    devices(&mut screen, &[internal(), stick("sdq", 1, "Photos")]);
    screen.wait("the message", |app| !app.toasts.is_empty());
    walk(&mut screen, "f8", "Open");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Open"));
    screen.key("tab");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Mount"));
    screen.key("enter");
    assert!(
        screen.did(|effect| matches!(effect, Effect::Drives(DriveTask::Mount(volumes, false)) if volumes.len() == 1))
    );
}

#[test]
fn recent_files_on_a_server_are_opened_and_shown_where_they_are() {
    let (network, mut screen) = server(plain(), files);
    for name in ["nas/report.txt", "alpha.txt"] {
        let path = screen.path(name);
        places::add_recent(&screen.app.env.recent_file, &path, "text/plain").unwrap();
    }
    go(&mut screen, Location::Recent);
    check_menus(&mut screen, "Recent", &["report.txt", "alpha.txt"]);
    network.silence("nas");
    screen.select(&["report.txt"]);
    screen.command(Command::Properties);
    assert_eq!(screen.app.dialogs.len(), 1);
    screen.send(Message::Dialog(DialogMessage::Close));
    screen.open_file("alpha.txt");
    assert!(screen.did(|effect| matches!(effect, Effect::Open(..))));
    screen.menu_on("report.txt");
    screen.choose("Show in folder");
    screen.send(Message::Go(
        OpenIn::Here,
        Location::Path(screen.path("Music")),
    ));
    answered(&network, &mut screen);
    assert_eq!(shown_folder(&screen), screen.path("Music"));
    fs::remove_file(screen.path("nas/report.txt")).unwrap();
}

#[test]
fn the_trash_of_a_drive_comes_and_goes_with_the_drive() {
    let mounted = Arc::new(Mutex::new(Vec::new()));
    let source = mounted.clone();
    let own = |home: &Path| {
        let user = fs::metadata(home).unwrap().uid();
        home.join(format!("stick/.Trash-{user}"))
    };
    let files = |home: &Path| {
        sample(home);
        let own = own(home);
        write(own.join("files/old.txt"), "old");
        bundle(&own.join("files"), "old.zip", None);
        for name in ["old.txt", "old.zip"] {
            let text = format!("[Trash Info]\nPath={name}\nDeletionDate=2026-01-02T03:04:05\n");
            write(own.join(format!("info/{name}.trashinfo")), &text);
        }
    };
    let mut screen = Screen::with_env(plain(), files, |env| {
        env.trash = Trash::following(env.home.join("trash"), move || {
            source.lock().unwrap().clone()
        });
    });
    let own = own(&screen.home());
    let watches = |screen: &Screen| {
        let mut effects = screen.performed.iter().rev();
        effects.find_map(|effect| match effect {
            Effect::Watch(paths) => Some(paths.contains(&own.join("files"))),
            _ => None,
        })
    };
    let mount = |screen: &mut Screen, mounts: Vec<PathBuf>| {
        *mounted.lock().unwrap() = mounts;
        screen.send(Message::Loaded(Loaded::Changed(vec![MOUNTS.into()])));
    };
    go(&mut screen, Location::Trash);
    assert!(screen.names().is_empty() && screen.app.sidebar.trash_empty);
    assert_ne!(watches(&screen), Some(true));

    let stick = screen.path("stick");
    mount(&mut screen, vec![stick]);
    let mut shown = screen.names();
    shown.sort();
    assert_eq!(shown, ["old.txt", "old.zip"]);
    assert!(!screen.app.sidebar.trash_empty);
    assert_eq!(watches(&screen), Some(true));
    check_menus(&mut screen, "trash of a drive", &["old.txt", "old.zip"]);
    screen.open_file("old.zip");
    assert!(inside(&screen).is_some());
    screen.menu_on("top.txt");
    assert_eq!(enabled(&screen, "Extract here"), Some(false));
    screen.key("escape");
    go(&mut screen, Location::Trash);
    fs::remove_file(own.join("files/old.txt")).unwrap();
    screen.send(Message::Loaded(Loaded::Changed(vec![own.join("files")])));
    assert_eq!(screen.names(), ["old.zip"]);

    mount(&mut screen, Vec::new());
    assert!(screen.names().is_empty() && screen.app.sidebar.trash_empty);
    assert_eq!(watches(&screen), Some(false));
    assert!(own.join("files/old.zip").exists());
}
