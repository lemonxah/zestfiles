use super::{check_menus, checked, offers, open_all, tag};
use crate::archives::{self, at, browsing, bundle, inside, opened, pack};
use crate::chooser::{chosen, problem};
use crate::dialogs::dialogs_fit;
use crate::drives::server::Network;
use crate::jobs::{
    Gate, asks, drive, mounted, on, opened as small_or_not, pump, small, start_copy, text, usb,
    with_drive,
};
use crate::keys::{focused_in, reach, renamed, round, shown_folder, stop, stop_text};
use crate::paste::{enabled, go, lock, unlock};
use crate::pictures::NEW;
use crate::search::{machine, save_as, searched};
use crate::support::{PATIENCE, Screen, plain, sample, write};
use crate::tree::{details, listed, nested, rows, toggle};
use crate::windows::folder_icon::{
    GREEN, RED, change, choice, chosen as icons, shows_colour, theme,
};
use crate::windows::quick_look::{look, paint, shown};
use crate::windows::web_drop::{drop_at, install_curl, link};
use crate::windows::{asked, folders, moved, starts};
use iced::mouse::Button;
use iced::{Point, window};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use zestfiles::app::dialog::{Confirm, Dialog};
use zestfiles::app::effect::{Effect, JobSpec};
use zestfiles::app::ids;
use zestfiles::app::message::{DragMessage, Dropped, Message, PaneMessage};
use zestfiles::app::views::ViewsMessage;
use zestfiles::app::{App, Start};
use zestfiles::ui::focus::Part;
use zestfiles::ui::jobs;
use zestfiles_core::archive::Format;
use zestfiles_core::config::{Config, ViewMode};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::places;
use zestfiles_core::preview::Content;
use zestfiles_core::session::Session;
use zestfiles_core::web::SentPicture;

const PAINT: [u8; 3] = [200, 30, 30];

fn gallery(home: &Path) {
    sample(home);
    let tree = home.parent().unwrap().join("gallery");
    write(tree.join("docs/one.txt"), "one line\n");
    paint(tree.join("a.png"), 300, 200, PAINT);
    write(tree.join("z.txt"), "last line\n");
    pack(
        &[tree.join("docs"), tree.join("a.png"), tree.join("z.txt")],
        &home.join("bundle.zip"),
        Format::Zip,
        None,
    );
}

fn thumbnails(folder: &Path) -> Vec<PathBuf> {
    let Ok(found) = fs::read_dir(folder) else {
        return Vec::new();
    };
    found
        .flatten()
        .flat_map(|entry| {
            let path = entry.path();
            if path.is_dir() {
                thumbnails(&path)
            } else {
                vec![path]
            }
        })
        .filter(|path| path.extension().is_some_and(|kind| kind == "png"))
        .collect()
}

#[test]
fn items_of_an_archive_are_shown_large() {
    let mut screen = Screen::with(plain(), gallery);
    screen.open_file("bundle.zip");
    assert_eq!(screen.names(), ["docs", "a.png", "z.txt"]);
    screen.menu_on("a.png");
    screen.choose("Large preview");
    assert!(screen.shows("2 of 3") && screen.shows_part("300 × 200"));
    let fitted = look(&screen).fitted.as_ref().unwrap();
    assert_eq!((fitted.width, fitted.height), (300, 200));
    assert_eq!(
        thumbnails(&screen.app.env.thumbnailer.cache),
        Vec::<PathBuf>::new()
    );
    screen.key("right");
    assert!(screen.shows_part("last line"));
    screen.key("home");
    for _ in 0..2 {
        screen.key("left");
    }
    assert_eq!(shown(&screen), "docs");
    assert!(screen.shows("one.txt"));
    screen.key("enter");
    assert!(at(&screen, "docs"));
    screen.click_file("one.txt");
    screen.key("shift+space");
    screen.key("enter");
    assert!(screen.app.quick_look.is_none());
    let [copy] = &opened(&screen)[..] else {
        panic!("one file");
    };
    assert!(copy.starts_with(screen.app.env.archives.folder()));
    assert_eq!(text(copy), "one line\n");
}

#[test]
fn a_locked_item_says_how_to_unlock_it() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        let tree = home.parent().unwrap().join("tree");
        paint(tree.parent().unwrap().join("a.png"), 30, 20, PAINT);
        pack(
            &[tree.parent().unwrap().join("a.png")],
            &home.join("locked.zip"),
            Format::Zip,
            Some("key"),
        );
    });
    screen.open_file("locked.zip");
    screen.click_file("a.png");
    screen.key("shift+space");
    assert!(
        screen.shows("Open the item to enter the password"),
        "{:?}",
        look(&screen)
    );
    assert!(screen.app.dialogs.is_empty());
    screen.key("enter");
    screen.write("key");
    screen.key("enter");
    assert_eq!(opened(&screen).len(), 1);
    screen.key("shift+space");
    assert!(
        look(&screen).fitted.is_some(),
        "{:?}",
        look(&screen).preview
    );
}

#[test]
fn files_of_every_list_are_shown_large() {
    let mut screen = Screen::with(plain(), sample);
    for name in ["alpha.txt", "beta.txt"] {
        let path = screen.path(name);
        places::add_recent(&screen.app.env.recent_file, &path, "text/plain").unwrap();
    }
    let mut lists = vec![Location::Recent];
    if tag(&screen, "alpha.txt") && tag(&screen, "beta.txt") {
        lists.push(Location::Tag("red".into()));
    }
    for list in lists {
        go(&mut screen, list.clone());
        screen.click_file("alpha.txt");
        screen.key("shift+space");
        assert!(screen.shows_part("alpha"), "{list:?}");
        assert!(screen.shows_part(" of 2"), "{list:?}");
        let other = if screen.names()[0] == "alpha.txt" {
            "right"
        } else {
            "left"
        };
        screen.key(other);
        assert_eq!(shown(&screen), "beta.txt", "{list:?}");
        screen.key("escape");
        assert_eq!(screen.selected(), ["beta.txt"], "{list:?}");
    }

    screen.go(screen.home());
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    go(&mut screen, Location::Trash);
    screen.menu_on("alpha.txt");
    screen.choose("Large preview");
    assert!(screen.shows_part("alpha"));
    screen.key("escape");
    screen.select(&["alpha.txt"]);
    screen.menu_on("alpha.txt");
    assert_eq!(enabled(&screen, "Restore"), Some(true));
}

#[test]
fn results_are_shown_large_while_the_search_stays() {
    let mut screen = searched(sample, "letter");
    screen.wait("the result", |app| app.pane().len() == 1);
    screen.click_file("letter.txt");
    screen.key("shift+space");
    assert_eq!(
        look(&screen).entry.path,
        screen.path("Documents/letter.txt")
    );
    assert!(matches!(
        look(&screen)
            .preview
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap()
            .content,
        Content::Text { .. }
    ));
    screen.key("escape");
    assert!(screen.app.quick_look.is_none());
    assert_eq!(screen.names(), ["letter.txt"]);
    screen.key("shift+space");
    screen.key("enter");
    assert_eq!(opened(&screen), [screen.path("Documents/letter.txt")]);
}

#[test]
fn the_levels_of_folders_are_shown_in_their_order() {
    let mut screen = Screen::with(details(), nested);
    toggle(&mut screen, "one");
    toggle(&mut screen, "one/deep");
    screen.click_file("deep");
    screen.key("shift+space");
    assert!(screen.shows("2 of 9"));
    for name in ["x.txt", "y.txt", "a.txt", "z.txt", "two"] {
        screen.key("right");
        assert_eq!(shown(&screen), name);
        assert_eq!(screen.selected(), [name]);
    }
    screen.key("escape");
    screen.select(&["deep", "x.txt", "y.txt"]);
    screen.key("shift+space");
    assert!(screen.shows_part(" of 3"));
    screen.key("escape");
    screen.click_file("x.txt");
    screen.key("shift+space");
    toggle(&mut screen, "one/deep");
    assert_eq!(rows(&screen).len(), 9);
    assert_eq!(shown(&screen), "x.txt");
}

#[test]
fn a_silent_server_does_not_stop_the_large_preview() {
    let network = Arc::new(Network::default());
    network.remote("nas");
    let mut screen = Screen::start_on(
        network.clone(),
        plain(),
        |_| Session::default(),
        |home| {
            sample(home);
            paint(home.join("nas-picture.png"), 30, 20, PAINT);
            fs::create_dir(home.join("nas")).unwrap();
            fs::rename(home.join("nas-picture.png"), home.join("nas/a.png")).unwrap();
            write(home.join("nas/b.txt"), "from the server\n");
        },
        |_| {},
        |_| Start::default(),
    );
    screen.go(screen.path("nas"));
    screen.click_file("a.png");
    network.silence("nas");
    screen.key("shift+space");
    assert!(look(&screen).is_waiting());
    assert!(network.held() > 0);
    screen.key("right");
    assert_eq!(shown(&screen), "b.txt");
    assert!(look(&screen).is_waiting());
    screen.key("escape");
    assert!(screen.app.quick_look.is_none());
    screen.key("shift+space");
    network.answer();
    screen.settle();
    assert!(screen.shows_part("from the server"));
    screen.key("left");
    assert_eq!(look(&screen).fitted.as_ref().unwrap().width, 30);
}

#[test]
fn the_large_preview_takes_the_keys_of_the_areas() {
    let mut screen = Screen::new();
    screen.click_file("alpha.txt");
    screen.key("shift+space");
    for key in ["f8", "shift+f8", "tab", "shift+tab", "f6", "menu"] {
        screen.key(key);
        assert!(screen.app.quick_look.is_some(), "{key}");
        assert_eq!(stop(&mut screen), None, "{key}");
        assert!(screen.app.menu.is_none(), "{key}");
    }
    screen.key("escape");
    assert_eq!(screen.selected(), ["alpha.txt"]);
    screen.key("f8");
    assert!(stop(&mut screen).is_some());
    screen.key("shift+space");
    assert!(screen.app.quick_look.is_none());
    screen.key("escape");
    screen.key("shift+space");
    assert!(screen.app.quick_look.is_some());
}

#[test]
fn the_large_preview_chooses_in_the_file_chooser() {
    let mut screen = open_all(plain(), |home| {
        gallery(home);
        paint(home.join("photo.png"), 60, 40, PAINT);
    });
    let place = Location::Archive {
        file: screen.path("bundle.zip"),
        inside: PathBuf::new(),
    };
    go(&mut screen, place);
    screen.click_file("a.png");
    screen.key("shift+space");
    assert_eq!(look(&screen).fitted.as_ref().unwrap().width, 300);
    screen.key("enter");
    assert!(!screen.exited && screen.app.quick_look.is_none());
    assert_eq!(
        problem(&screen),
        Some("Items in an archive cannot be chosen. Extract them first")
    );
    screen.go(screen.home());
    screen.click_file("photo.png");
    screen.key("shift+space");
    assert!(screen.shows_part("60 × 40"));
    screen.key("escape");
    assert!(!screen.exited);
    screen.key("shift+space");
    screen.key("enter");
    assert_eq!(chosen(&screen), [screen.path("photo.png")]);
}

#[test]
fn the_small_window_has_no_large_preview() {
    let gate = Gate::new();
    let mut screen = on(plain(), sample, |env| {
        env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))]));
    });
    screen.click_file("beta.txt");
    screen.key("shift+space");
    screen.impatient = true;
    start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the drive", |screen| {
        screen
            .app
            .jobs
            .first()
            .is_some_and(|job| job.progress.writing)
    });
    screen.send(Message::CloseRequested);
    assert!(screen.shows("Close the window?"));
    screen.key("enter");
    assert!(screen.app.leaving.small && screen.app.quick_look.is_none());
    screen.key("shift+space");
    assert!(screen.app.quick_look.is_none());
    gate.release();
    pump(&mut screen, "the end of the program", |screen| {
        screen.exited
    });
}

#[test]
fn a_file_chooser_changes_no_setting_and_opens_no_window() {
    let mut screen = open_all(plain(), |home| {
        machine(home);
        paint(home.join("photo.png"), 60, 40, PAINT);
    });
    let unwanted = [
        "Change icon…",
        "Set as wallpaper",
        "Use this view for all folders",
        "Forget the views of all folders",
        "Move to new window",
    ];
    for name in ["Music", "photo.png"] {
        screen.menu_on(name);
        let entries = screen.app.menu.take().unwrap().entries;
        assert_eq!(offers(&entries, &unwanted), [""; 0], "{name}");
    }
    screen.menu_on_background();
    let entries = screen.app.menu.take().unwrap().entries;
    assert_eq!(offers(&entries, &unwanted), [""; 0]);
    screen.click_id(ids::main_menu());
    let entries = screen.app.menu.take().unwrap().entries;
    assert_eq!(offers(&entries, &unwanted), [""; 0]);
    let icons_before = icons(&screen);
    for (name, command) in [
        ("Music", Command::ChangeIcon),
        ("photo.png", Command::SetWallpaper),
        ("photo.png", Command::MoveTabToWindow),
    ] {
        screen.select(&[name]);
        screen.command(command);
        assert!(screen.app.dialogs.is_empty(), "{command:?}");
    }
    assert!(!screen.did(|effect| matches!(
        effect,
        Effect::Wallpaper { .. } | Effect::MoveTab(..) | Effect::SaveConfig(..)
    )));
    assert_eq!(icons(&screen), icons_before);
}

#[test]
fn icons_and_the_wallpaper_need_a_real_file() {
    let mut screen = Screen::with(plain(), |home| {
        gallery(home);
        paint(home.join("photo.png"), 60, 40, PAINT);
    });
    screen.select(&["Music", "photo.png"]);
    screen.key("delete");
    screen.app.toasts.clear();
    go(&mut screen, Location::Trash);
    screen.select(&["Music"]);
    screen.command(Command::ChangeIcon);
    screen.select(&["photo.png"]);
    screen.command(Command::SetWallpaper);
    assert_eq!(
        screen.toasts(),
        [
            "Restore the folder first to change its icon",
            "Restore the picture first to use it as the wallpaper"
        ]
    );
    screen.app.toasts.clear();
    screen.go(screen.home());
    screen.open_file("bundle.zip");
    screen.select(&["docs"]);
    screen.command(Command::ChangeIcon);
    screen.select(&["a.png"]);
    screen.command(Command::SetWallpaper);
    assert_eq!(
        screen.toasts(),
        [
            "Folders in an archive have no icon of their own",
            "Extract the picture to use it as the wallpaper"
        ]
    );
    assert!(screen.app.dialogs.is_empty());
    assert!(!screen.did(|effect| matches!(effect, Effect::Wallpaper { .. })));
    check_menus(&mut screen, "archive", &["docs", "a.png"]);
}

#[test]
fn a_read_only_folder_takes_nothing_from_a_browser() {
    let mut screen = Screen::new();
    install_curl(&screen, "printf x");
    let documents = screen.path("Documents");
    lock(&documents);
    screen.go(&documents);
    let picture = Dropped::Data {
        address: Some("https://a.example/cat.jpg".into()),
        picture: SentPicture {
            mime: "image/png".into(),
            name: None,
            data: vec![1],
        },
    };
    for dropped in [link(None), picture] {
        let point = screen.empty_point();
        screen.send(Message::Drag(DragMessage::DropOther { point, dropped }));
        assert!(screen.app.dialogs.is_empty());
        assert_eq!(screen.toasts().len(), 1);
        assert!(
            screen.toasts()[0].ends_with("is read-only"),
            "{:?}",
            screen.toasts()
        );
        screen.app.toasts.clear();
    }
    let point = screen.empty_point();
    let text = "words".to_string();
    screen.send(Message::Drag(DragMessage::DropText { point, text }));
    assert_eq!(screen.toasts().len(), 1);
    assert_eq!(fs::read_dir(&documents).unwrap().count(), 2);
    unlock(&documents);
}

#[test]
fn lists_and_archives_take_no_links() {
    let mut screen = Screen::with(plain(), gallery);
    install_curl(&screen, "printf x");
    let path = screen.path("alpha.txt");
    places::add_recent(&screen.app.env.recent_file, &path, "text/plain").unwrap();
    let archive = Location::Archive {
        file: screen.path("bundle.zip"),
        inside: PathBuf::new(),
    };
    for place in [Location::Recent, Location::Trash, archive] {
        go(&mut screen, place.clone());
        let point = screen.empty_point();
        let dropped = link(None);
        screen.send(Message::Drag(DragMessage::DropOther { point, dropped }));
        assert!(screen.app.dialogs.is_empty(), "{place:?}");
    }
    screen.go(screen.home());
    screen.key("ctrl+f");
    screen.write("letter");
    checked(&mut screen);
    let point = screen.empty_point();
    let dropped = link(None);
    screen.send(Message::Drag(DragMessage::DropOther { point, dropped }));
    assert!(screen.app.dialogs.is_empty());
}

#[test]
fn a_link_on_a_file_of_an_opened_folder_goes_into_that_folder() {
    let mut screen = Screen::with(details(), nested);
    install_curl(&screen, "cat > /dev/null; printf 'contents'");
    toggle(&mut screen, "one");
    let point = screen.file_point("a.txt");
    drop_at(&mut screen, point, link(None));
    assert!(screen.shows("From a.example to “one”."));
    assert_eq!(
        round(&mut screen, "tab"),
        ["Cancel", "Save a link", "Save the file"]
    );
    reach(&mut screen, "Save the file");
    screen.key("enter");
    screen.wait("the file", |app| app.jobs.is_empty());
    assert_eq!(text(screen.path("one/report.pdf")), "contents");
    assert!(rows(&screen).contains(&(1, "report.pdf".into())));
}

const LARGE: &str = "cat > /dev/null; printf 'HTTP/2 200\\r\\ncontent-length: 5000000000\\r\\n\\r\\n' >&2; printf 'part'";

#[test]
fn a_download_without_enough_space_asks_first() {
    let mut screen = with_drive(small("ext4", 1000), |_| {});
    install_curl(&screen, LARGE);
    let folder = screen.path("Music");
    screen.app.start_job(JobSpec::Download {
        address: "https://a.example/film.mkv".into(),
        folder: folder.clone(),
        picture: None,
    });
    screen.send(Message::Nothing);
    assert!(asks(&screen), "{:?}", screen.toasts());
    assert!(screen.shows("Not enough space in “Music”"));
    screen.key("enter");
    assert!(asks(&screen));
    assert!(screen.shows("Save anyway"));
    screen.key("escape");
    screen.wait("the end", |app| app.jobs.is_empty());
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
}

#[test]
fn a_download_that_a_drive_cannot_hold_is_refused() {
    let mut screen = with_drive(drive("vfat"), |_| {});
    install_curl(&screen, LARGE);
    let folder = screen.path("Music");
    screen.app.start_job(JobSpec::Download {
        address: "https://a.example/film.mkv".into(),
        folder: folder.clone(),
        picture: None,
    });
    screen.send(Message::Nothing);
    screen.wait("the end", |app| app.jobs.is_empty());
    assert!(
        screen.shows_part("too large for FAT32"),
        "{:?}",
        screen.toasts()
    );
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);

    install_curl(&screen, "cat > /dev/null; printf 'all'");
    screen.click("Retry");
    screen.wait("the file", |app| app.jobs.is_empty());
    assert_eq!(text(folder.join("film.mkv")), "all");
}

#[test]
fn a_download_waits_for_its_drive_and_goes_on_in_the_small_window() {
    let gate = Gate::new();
    let mut screen = on(plain(), sample, |env| {
        env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))]));
    });
    install_curl(&screen, "cat > /dev/null; printf 'contents'");
    screen.impatient = true;
    start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the drive", |screen| {
        screen.shows("Writing to the drive")
    });
    let id = screen.app.start_job(JobSpec::Download {
        address: "https://a.example/report.pdf".into(),
        folder: screen.path("Music"),
        picture: None,
    });
    screen.app.jobs.last_mut().unwrap().started -= std::time::Duration::from_secs(1);
    pump(&mut screen, "the download to wait", |screen| {
        screen.app.jobs.iter().any(|job| job.id == id && job.queued)
    });
    assert!(screen.shows("Waiting for another task"));
    assert!(!screen.path("Music/report.pdf").exists());
    screen.command(Command::NewTab);
    screen.key("ctrl+q");
    assert!(screen.shows("Close the window?"));
    assert!(!screen.shows("Close 2 tabs?"));
    screen.key("enter");
    assert!(screen.app.leaving.small);
    assert!(!screen.app.takes_requests());
    gate.release();
    pump(&mut screen, "the end of the program", |screen| {
        screen.exited
    });
    assert_eq!(text(screen.path("Music/report.pdf")), "contents");
    assert_eq!(small_or_not(&screen), [true]);
    assert!(screen.app.dialogs.is_empty());
}

#[test]
fn tabs_are_asked_about_only_without_tasks() {
    let gate = Gate::new();
    let mut screen = on(plain(), sample, |env| {
        env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))]));
    });
    screen.command(Command::NewTab);
    screen.impatient = true;
    let id = start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the drive", |screen| {
        screen.shows("Writing to the drive")
    });
    screen.key("ctrl+q");
    let asked = |screen: &Screen| match screen.app.dialogs.as_slice() {
        [Dialog::Confirm(confirm)] => matches!(confirm, Confirm::CloseTabs { .. }),
        other => panic!("{other:?}"),
    };
    assert!(!asked(&screen));
    screen.key("escape");
    screen.click_id(jobs::cancel_id(id));
    gate.release();
    pump(&mut screen, "the task", |screen| screen.app.jobs.is_empty());
    screen.key("ctrl+q");
    assert!(asked(&screen));
    assert_eq!(
        round(&mut screen, "tab").len(),
        4,
        "a check box and three buttons"
    );
    reach(&mut screen, "Close this tab");
    screen.key("enter");
    assert_eq!(screen.app.tabs.len(), 1);
    screen.key("ctrl+q");
    assert!(screen.exited);
}

fn arrives(screen: &Screen) -> Screen {
    arrives_with(screen, plain())
}

fn arrives_with(screen: &Screen, config: Config) -> Screen {
    let tab = moved(screen);
    let searches = screen.app.env.searches_file();
    Screen::start_in(
        config,
        Session::default(),
        |_| {},
        |env| {
            if let Ok(text) = fs::read(&searches) {
                write(env.searches_file(), text);
            }
        },
        |_| Start {
            fresh: true,
            tab: Some(Box::new(tab)),
            ..Start::default()
        },
    )
}

#[test]
fn a_moved_tab_searches_again() {
    let mut screen = Screen::with(details(), machine);
    screen.command(Command::NewTab);
    screen.key("ctrl+f");
    screen.write("report");
    checked(&mut screen);
    save_as(&mut screen, "Reports");
    screen.select(&["report.md"]);
    let names = screen.names();
    assert!(!names.is_empty());
    screen.command(Command::MoveTabToWindow);
    assert_eq!(screen.app.tabs.len(), 1);
    let mut there = arrives(&screen);
    checked(&mut there);
    assert_eq!(there.names(), names);
    assert_eq!(there.selected(), ["report.md"]);
    let search = there.app.pane().search.as_ref().unwrap();
    assert_eq!(search.saved.as_deref(), Some("Reports"));
    assert!(there.shows("Reports"));
    let id = there.app.pane().id;
    there.click_id(ids::close_search(id));
    assert_eq!(there.app.pane().folder(), Some(&*screen.home()));
    assert!(there.names().contains(&"alpha.txt".to_string()));
}

#[test]
fn a_moved_tab_shows_its_archive() {
    let mut screen = Screen::with(plain(), archives::files);
    screen.command(Command::NewTab);
    screen.open_file("bundle.zip");
    screen.open_file("docs");
    screen.click_file("one.txt");
    screen.command(Command::MoveTabToWindow);
    let mut there = arrives(&screen);
    assert_eq!(
        inside(&there),
        Some((screen.path("bundle.zip"), "docs".into()))
    );
    assert_eq!(there.selected(), ["one.txt"]);
    there.key("alt+left");
    assert_eq!(there.names(), ["docs", "top.txt"]);
    there.key("alt+left");
    assert_eq!(there.app.pane().folder(), Some(&*screen.home()));
}

fn listings(screen: &mut Screen) -> Vec<Message> {
    for effect in screen.app.take_effects() {
        if matches!(effect, Effect::List { .. } | Effect::Branch { .. }) {
            screen.runtime.run(effect);
        }
    }
    let started = Instant::now();
    while screen.runtime.pending() > 0 {
        assert!(started.elapsed() < PATIENCE);
        std::thread::yield_now();
    }
    let deep = screen.path("one/deep");
    let mut found: Vec<Message> = screen
        .receiver
        .try_iter()
        .filter(|message| {
            matches!(
                message,
                Message::Pane(_, PaneMessage::Listed(..) | PaneMessage::Branched { .. })
            )
        })
        .collect();
    found.sort_by_key(|message| match message {
        Message::Pane(_, PaneMessage::Branched { folder, .. }) => 1 + usize::from(*folder == deep),
        _ => 0,
    });
    found
}

#[test]
fn a_moved_tab_keeps_its_selection_in_every_order_of_the_answers() {
    let mut screen = Screen::with(details(), nested);
    screen.command(Command::NewTab);
    toggle(&mut screen, "one");
    toggle(&mut screen, "one/deep");
    screen.select(&["x.txt", "last.txt"]);
    screen.command(Command::MoveTabToWindow);
    let tab = Box::new(moved(&screen));
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        for picks in [false, true] {
            let mut there = Screen::with(details(), sample);
            let start = Start {
                fresh: true,
                tab: Some(tab.clone()),
                ..Start::default()
            };
            there.app = App::new(there.app.env.clone(), details(), Session::default(), start);
            let answers = listings(&mut there);
            assert_eq!(answers.len(), 3);
            for at in order {
                there.app.handle(answers[at].clone());
                if picks && at == 0 {
                    there.app.handle(Message::Command(Command::SelectNone));
                }
            }
            let mut selected = there.selected();
            selected.sort();
            let expected: &[&str] = if picks { &[] } else { &["last.txt", "x.txt"] };
            assert_eq!(selected, expected, "{order:?} {picks}");
        }
    }
}

#[test]
fn a_moved_tab_selects_files_of_a_folder_that_answers_late() {
    let mut screen = Screen::with(details(), nested);
    screen.command(Command::NewTab);
    toggle(&mut screen, "one");
    toggle(&mut screen, "one/deep");
    screen.select(&["x.txt", "last.txt"]);
    screen.command(Command::MoveTabToWindow);
    let tab = moved(&screen);
    let network = Arc::new(Network::default());
    network.silence("deep");
    let mut there = Screen::start_on(
        network,
        details(),
        |_| Session::default(),
        |_| {},
        |_| {},
        |_| Start {
            fresh: true,
            tab: Some(Box::new(tab)),
            ..Start::default()
        },
    );
    assert_eq!(there.selected(), ["last.txt"]);
    there.network.answer();
    there.settle();
    let mut selected = there.selected();
    selected.sort();
    assert_eq!(selected, ["last.txt", "x.txt"]);
}

#[test]
fn a_moved_tab_keeps_its_opened_folders() {
    let mut screen = Screen::with(details(), nested);
    screen.command(Command::NewTab);
    toggle(&mut screen, "one");
    toggle(&mut screen, "one/deep");
    let before = rows(&screen);
    assert_eq!(before.len(), 9);
    screen.select(&["x.txt", "last.txt"]);
    screen.command(Command::MoveTabToWindow);
    let there = arrives_with(&screen, details());
    assert_eq!(rows(&there), before);
    let mut selected = there.selected();
    selected.sort();
    assert_eq!(selected, ["last.txt", "x.txt"]);
}

#[test]
fn a_tab_with_a_nested_archive_stays() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        let tree = home.parent().unwrap().join("outer");
        fs::create_dir_all(&tree).unwrap();
        bundle(&tree, "inner.zip", None);
        pack(
            &[tree.join("inner.zip")],
            &home.join("outer.zip"),
            Format::Zip,
            None,
        );
    });
    screen.command(Command::NewTab);
    screen.open_file("outer.zip");
    screen.open_file("inner.zip");
    assert_eq!(screen.names(), ["docs", "top.txt"]);
    screen.command(Command::MoveTabToWindow);
    assert_eq!(
        screen.toasts(),
        ["A tab that shows an archive inside an archive stays in its window"]
    );
    assert_eq!(screen.app.tabs.len(), 2);
    assert!(!screen.did(|effect| matches!(effect, Effect::MoveTab(..))));
}

#[test]
fn a_tab_is_moved_to_a_window_by_key() {
    let mut screen = Screen::new();
    screen.command(Command::NewTab);
    screen.go(screen.path("Music"));
    while !focused_in(&mut screen, Part::Tabs) {
        screen.key("f8");
    }
    screen.key("menu");
    screen.choose("Move to new window");
    assert_eq!(screen.app.tabs.len(), 1);
    assert_eq!(folders(&screen), [screen.home()]);
    assert_eq!(moved(&screen).panes.len(), 1);
}

fn rename_to(screen: &mut Screen, name: &str) {
    screen.key("ctrl+a");
    screen.write(name);
    screen.key("enter");
}

#[test]
fn icons_follow_a_folder_from_every_place() {
    let mut screen = Screen::with(details(), nested);
    theme(&mut screen);
    toggle(&mut screen, "one");
    change(&mut screen, "deep");
    screen.click_id(ids::folder_icon("folder-red"));
    assert_eq!(icons(&screen), [choice("one/deep", "folder-red")]);
    assert!(shows_colour(&mut screen, RED));

    let one = screen.path("one");
    screen.go(&one);
    while !focused_in(&mut screen, Part::Path) {
        screen.key("f8");
    }
    screen.key("f2");
    rename_to(&mut screen, "first");
    assert_eq!(icons(&screen), [choice("first/deep", "folder-red")]);
    assert_eq!(shown_folder(&screen), screen.path("first"));
    assert!(shows_colour(&mut screen, RED));
    screen.key("escape");
    screen.key("ctrl+z");
    assert_eq!(icons(&screen), [choice("one/deep", "folder-red")]);

    screen.go(screen.home());
    let from = screen.file_point("one");
    let to = screen.file_point("two");
    screen.move_to(from);
    screen.press(Button::Left);
    screen.move_to(Point::new(to.x, to.y - 2.0));
    screen.move_to(to);
    screen.release(Button::Left);
    screen.wait("the move", |app| app.jobs.is_empty());
    assert!(screen.path("two/one/deep").exists());
    assert_eq!(icons(&screen), [choice("two/one/deep", "folder-red")]);
    screen.key("ctrl+z");
    screen.wait("the undo", |app| app.jobs.is_empty());
    assert_eq!(icons(&screen), [choice("one/deep", "folder-red")]);

    screen.key("ctrl+f");
    screen.write("deep");
    checked(&mut screen);
    assert!(shows_colour(&mut screen, RED));
    screen.select(&["deep"]);
    screen.key("f2");
    assert_eq!(renamed(&screen).as_deref(), Some("deep"));
    rename_to(&mut screen, "deeper");
    assert_eq!(icons(&screen), [choice("one/deeper", "folder-red")]);
    assert!(shows_colour(&mut screen, RED));
}

#[test]
fn icons_of_directory_files_are_shown_in_levels_and_results() {
    let mut screen = Screen::with(details(), |home| {
        nested(home);
        write(
            home.join("one/deep/.directory"),
            "[Desktop Entry]\nIcon=folder-green\n",
        );
    });
    theme(&mut screen);
    assert!(!shows_colour(&mut screen, GREEN));
    toggle(&mut screen, "one");
    assert!(shows_colour(&mut screen, GREEN));
    toggle(&mut screen, "one");
    screen.key("ctrl+f");
    screen.write("deep");
    checked(&mut screen);
    assert!(shows_colour(&mut screen, GREEN));
}

#[test]
fn icons_are_changed_by_key() {
    let mut screen = Screen::new();
    theme(&mut screen);
    screen.click_file("Music");
    screen.key("menu");
    screen.choose("Change icon…");
    let seen = round(&mut screen, "tab");
    for text in ["Own picture", "Cancel"] {
        assert!(seen.iter().any(|shown| shown == text), "{seen:?}");
    }
    let place = screen.bounds(ids::folder_icon("folder-red"));
    for _ in 0..40 {
        screen.key("tab");
        if stop(&mut screen).is_some_and(|stop| place.contains(stop.center())) {
            break;
        }
    }
    screen.key("enter");
    assert_eq!(icons(&screen), [choice("Music", "folder-red")]);
    assert!(stop_text(&mut screen).is_none());
}

#[test]
fn one_view_for_all_folders_opens_their_levels() {
    let mut screen = Screen::with(details(), nested);
    toggle(&mut screen, "one");
    let expected = rows(&screen);
    let id = screen.app.pane().id;
    screen.send(Message::Pane(id, PaneMessage::SetMode(ViewMode::Icons)));
    assert_eq!(rows(&screen).len(), 4);
    screen.command(Command::NewTab);
    screen.go(screen.path("two"));
    let id = screen.app.pane().id;
    screen.send(Message::Pane(id, PaneMessage::SetMode(ViewMode::Details)));
    screen.send(Message::Views(ViewsMessage::UseForAll));
    screen.command(Command::PreviousTab);
    assert_eq!(rows(&screen), expected);
}

#[test]
fn folders_from_other_programs_open_beside_the_present_work() {
    let mut screen = Screen::new();
    screen.click_file("alpha.txt");
    screen.key("shift+space");
    screen.send(Message::Opened(window::Id::unique()));
    asked(&mut screen, &starts(&["Documents"]));
    assert_eq!(screen.app.tabs.len(), 2);
    assert!(screen.app.quick_look.is_none());
    assert_eq!(shown_folder(&screen), screen.path("Documents"));
    assert_eq!(rows(&screen), listed(&[(0, "letter.txt"), (0, "notes.md")]));
}

#[test]
fn an_archive_from_another_program_is_browsed_in_a_tab() {
    let mut screen = Screen::with(plain(), archives::files);
    let home = screen.home();
    asked(&mut screen, &starts(&["bundle.zip/"]));
    assert_eq!(folders_or_archives(&screen), ["home", "bundle.zip"]);
    assert_eq!(screen.names(), ["docs", "top.txt"]);
    asked(&mut screen, &starts(&["bundle.zip"]));
    assert_eq!(shown_folder(&screen), home);
    assert_eq!(screen.selected(), ["bundle.zip"]);
    let mut browsed = browsing(plain());
    browsed.command(Command::NewTab);
    assert_eq!(browsed.app.tabs.len(), 2);
}

fn folders_or_archives(screen: &Screen) -> Vec<String> {
    let places = screen.app.tabs.iter().map(|tab| {
        let path = match tab.pane().location() {
            Location::Archive { file, .. } => file.clone(),
            Location::Path(path) => path.clone(),
            other => panic!("{other:?}"),
        };
        path.file_name().unwrap().to_string_lossy().into_owned()
    });
    places.collect()
}

#[test]
fn the_new_dialogs_fit_into_every_window() {
    dialogs_fit(&NEW);
}

#[test]
fn a_file_from_a_browser_can_be_chosen() {
    let mut screen = open_all(plain(), sample);
    install_curl(&screen, "cat > /dev/null; printf 'contents'");
    let point = screen.empty_point();
    drop_at(&mut screen, point, link(None));
    screen.click("Save the file");
    screen.wait("the file", |app| app.jobs.is_empty());
    assert!(!screen.exited);
    screen.click_file("report.pdf");
    screen.key("enter");
    assert_eq!(chosen(&screen), [screen.path("report.pdf")]);
}
