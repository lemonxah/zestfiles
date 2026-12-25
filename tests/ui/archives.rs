use crate::support::{Screen, plain, sample, write};
use iced::keyboard::Modifiers;
use iced::mouse::Button;
use iced::{Point, Rectangle};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use zestfiles::app::dialog::{Dialog, Password, PasswordFor};
use zestfiles::app::effect::Effect;
use zestfiles::app::menu::MenuEntry;
use zestfiles::app::message::{DragMessage, DropZone, Loaded, Message, OpenIn};
use zestfiles::app::pane::Status;
use zestfiles::app::{Start, ids};
use zestfiles::ui::symbols;
use zestfiles_core::Control;
use zestfiles_core::archive::{self, Compression, Format};
use zestfiles_core::clipboard::Contents;
use zestfiles_core::config::{Archives, Config, StartIn, ViewMode};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::preview::Content;
use zestfiles_core::session::Session;

pub fn pack(sources: &[PathBuf], target: &Path, format: Format, password: Option<&str>) {
    let compression = Compression {
        format,
        level: None,
        password: password.map(Into::into),
    };
    archive::create(sources, target, &compression, &Control::default(), &|_| {}).unwrap();
}

pub fn bundle(home: &Path, name: &str, password: Option<&str>) {
    let tree = home.parent().unwrap().join(format!("tree of {name}"));
    write(tree.join("docs/one.txt"), "one");
    write(tree.join("docs/deep/two.txt"), "two");
    write(tree.join("docs/.secret"), "secret");
    write(tree.join("top.txt"), "top");
    let format = if name.ends_with(".7z") {
        Format::SevenZip
    } else {
        Format::Zip
    };
    pack(
        &[tree.join("docs"), tree.join("top.txt")],
        &home.join(name),
        format,
        password,
    );
}

pub fn files(home: &Path) {
    sample(home);
    bundle(home, "bundle.zip", None);
}

fn details() -> Config {
    let mut config = plain();
    config.view.mode = ViewMode::Details;
    config
}

pub fn browsing(config: Config) -> Screen {
    let mut screen = Screen::with(config, files);
    screen.open_file("bundle.zip");
    assert_eq!(screen.names(), ["docs", "top.txt"]);
    screen
}

pub fn inside(screen: &Screen) -> Option<(PathBuf, PathBuf)> {
    match screen.app.pane().location() {
        Location::Archive { file, inside } => Some((file.clone(), inside.clone())),
        _ => None,
    }
}

pub fn at(screen: &Screen, folder: &str) -> bool {
    inside(screen) == Some((screen.path("bundle.zip"), folder.into()))
}

pub fn opened(screen: &Screen) -> Vec<PathBuf> {
    screen
        .performed
        .iter()
        .filter_map(|effect| match effect {
            Effect::Open(files, ..) => Some(files.iter().map(|(path, _)| path.clone())),
            _ => None,
        })
        .flatten()
        .collect()
}

fn password(screen: &Screen) -> Option<&Password> {
    match screen.app.dialogs.last() {
        Some(Dialog::Password(password)) => Some(password),
        _ => None,
    }
}

fn enter(screen: &mut Screen, text: &str) {
    screen.write(text);
    screen.key("enter");
}

pub fn cached(screen: &Screen) -> Vec<PathBuf> {
    fs::read_dir(screen.app.env.archives.folder())
        .map(|found| found.flatten().map(|entry| entry.path()).collect())
        .unwrap_or_default()
}

#[test]
fn an_archive_is_browsed_like_a_folder() {
    let mut screen = browsing(details());
    assert!(at(&screen, ""));
    assert!(!screen.shows("bundle"));
    assert!(screen.shows("bundle.zip"));
    screen.open_file("docs");
    assert!(at(&screen, "docs"));
    assert_eq!(screen.names(), ["deep", "one.txt"]);
    assert!(screen.shows("bundle.zip") && screen.shows("docs"));
    screen.key("ctrl+h");
    assert_eq!(screen.names(), ["deep", ".secret", "one.txt"]);
    screen.key("ctrl+h");
    screen.open_file("deep");
    assert_eq!(screen.names(), ["two.txt"]);
    screen.key("alt+up");
    assert!(at(&screen, "docs"));
    assert_eq!(screen.selected(), ["deep"]);
    screen.key("alt+left");
    assert!(at(&screen, "docs/deep"));
    screen.key("alt+right");
    assert!(at(&screen, "docs"));
    screen.click("bundle.zip");
    assert!(at(&screen, ""));
    assert_eq!(screen.selected(), ["docs"]);
    screen.key("alt+up");
    assert_eq!(screen.app.pane().folder(), Some(screen.home().as_path()));
    assert_eq!(screen.selected(), ["bundle.zip"]);
    assert_eq!(fs::read_dir(screen.home()).unwrap().count(), 8);
}

#[test]
fn sorting_filtering_and_selecting_work_in_an_archive() {
    let mut screen = browsing(details());
    screen.click("Name");
    assert_eq!(screen.names(), ["docs", "top.txt"]);
    screen.key("ctrl+f");
    screen.write("top");
    assert_eq!(screen.names(), ["top.txt"]);
    screen.key("escape");
    assert_eq!(screen.names(), ["docs", "top.txt"]);
    screen.key("ctrl+a");
    assert_eq!(screen.selected(), ["docs", "top.txt"]);
    assert!(!screen.did(|effect| matches!(
        effect,
        Effect::Tags { paths, .. } if paths.iter().any(|path| path.ends_with("top.txt"))
    )));
}

#[test]
fn an_archive_can_be_typed_and_edited_as_an_address() {
    let mut screen = Screen::with(plain(), files);
    screen.key("ctrl+l");
    screen.write("bundle.zip/docs/");
    screen.key("enter");
    assert!(at(&screen, "docs"));
    screen.key("ctrl+l");
    assert!(screen.shows("~/bundle.zip/docs/"));
    screen.key("ctrl+a");
    screen.write("deep");
    screen.key("enter");
    assert!(at(&screen, "docs/deep"));
    screen.key("ctrl+l");
    screen.key("ctrl+a");
    screen.write("~/bundle.zip/nothing");
    screen.key("enter");
    assert!(screen.shows_part("bundle.zip has no folder “nothing”"));
    screen.key("ctrl+l");
    screen.key("ctrl+a");
    screen.write("~/bundle.zip");
    screen.key("enter");
    assert_eq!(screen.app.pane().folder(), Some(screen.home().as_path()));
    assert_eq!(screen.selected(), ["bundle.zip"]);
}

#[test]
fn archives_are_restored_with_the_last_tabs() {
    let mut config = plain();
    config.behaviour.start_in = StartIn::LastSession;
    let mut first = browsing(config.clone());
    first.open_file("docs");
    first.app.store_session();
    let saved = first.app.session.tabs[0].location.clone();
    assert_eq!(
        saved,
        format!("{}/docs/", first.path("bundle.zip").display())
    );
    let session = Session {
        tabs: first.app.session.tabs.clone(),
        ..Session::default()
    };
    let second = Screen::start(config, session, sample, |_| Start::default());
    assert_eq!(second.names(), ["deep", "one.txt"]);
    assert_eq!(
        inside(&second),
        Some((first.path("bundle.zip"), "docs".into()))
    );
}

#[test]
fn an_archive_on_the_command_line_needs_a_slash_to_be_browsed() {
    let screen = Screen::start(plain(), Session::default(), files, |home| Start {
        locations: vec![format!("{}/", home.join("bundle.zip").display())],
        ..Start::default()
    });
    assert!(at(&screen, ""));
    let screen = Screen::start(plain(), Session::default(), files, |home| Start {
        locations: vec![home.join("bundle.zip").display().to_string()],
        ..Start::default()
    });
    assert_eq!(screen.selected(), ["bundle.zip"]);
}

#[test]
fn a_file_is_opened_from_a_private_read_only_copy() {
    let mut screen = browsing(plain());
    screen.open_file("top.txt");
    let files = opened(&screen);
    let [copy] = files.as_slice() else {
        panic!("{files:?}");
    };
    assert_eq!(fs::read(copy).unwrap(), b"top");
    assert!(copy.starts_with(screen.app.env.archives.folder()));
    assert!(copy.ends_with("top.txt"));
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(copy), 0o400);
    assert_eq!(mode(copy.parent().unwrap()), 0o700);
    assert!(screen.app.journal.undo_label().is_none());
    assert!(at(&screen, "") && screen.toasts().is_empty());
}

#[test]
fn open_with_gets_an_extracted_copy() {
    let mut screen = browsing(plain());
    screen.menu_on("top.txt");
    screen.choose("Other application…");
    let Some(Dialog::OpenWith(dialog)) = screen.app.dialogs.last() else {
        panic!("no dialog");
    };
    assert_eq!(dialog.mime, "text/plain");
    assert_eq!(fs::read(&dialog.paths[0]).unwrap(), b"top");
}

#[test]
fn small_files_are_previewed_and_folders_are_counted() {
    let mut config = plain();
    config.interface.preview = true;
    let mut screen = Screen::with(config, |home| {
        sample(home);
        let tree = home.parent().unwrap().join("tree");
        write(tree.join("note.txt"), "hello from inside\n");
        write(tree.join("large.bin"), vec![7; (8 << 20) + 1]);
        write(tree.join("docs/one.txt"), "one");
        write(tree.join("docs/two.txt"), "two");
        image::RgbImage::from_pixel(40, 30, image::Rgb([200, 30, 30]))
            .save(tree.join("red.png"))
            .unwrap();
        let sources: Vec<PathBuf> = ["docs", "large.bin", "note.txt", "red.png"]
            .iter()
            .map(|name| tree.join(name))
            .collect();
        pack(&sources, &home.join("bundle.zip"), Format::Zip, None);
    });
    screen.open_file("bundle.zip");
    assert!(screen.shows("Read only"));
    screen.click_file("note.txt");
    assert!(screen.shows_part("hello from inside"));
    screen.click_file("docs");
    assert!(screen.shows("one.txt") && screen.shows("two.txt"));
    let before = cached(&screen);
    screen.click_file("large.bin");
    assert!(screen.shows_part("too large"));
    assert_eq!(cached(&screen), before);
    screen.click_file("red.png");
    let red = screen.path("bundle.zip/red.png");
    assert!(
        matches!(&screen.app.preview, Some((path, preview)) if *path == red
            && matches!(preview.content, Content::Image { width: 40, height: 30 }))
    );
    assert!(matches!(&screen.app.preview_picture, Some((path, _)) if *path == red));
    assert!(!screen.app.env.thumbnailer.cache.exists());
}

#[test]
fn copy_to_extracts_with_conflicts_and_undo() {
    let mut screen = browsing(plain());
    write(screen.path("Music/docs/one.txt"), "mine");
    screen.menu_on("docs");
    screen.choose("Extract to…");
    let Some(Dialog::Choose(choose)) = screen.app.dialogs.last() else {
        panic!("no dialog");
    };
    assert_eq!(choose.folder, screen.home());
    screen.click("Music");
    screen.click("Copy here");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Conflict { .. })
    ));
    screen.click("Merge");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Conflict { .. })
    ));
    screen.click("Skip");
    screen.wait("the extraction", |app| app.jobs.is_empty());
    let music = screen.path("Music/docs");
    assert_eq!(fs::read(music.join("one.txt")).unwrap(), b"mine");
    assert_eq!(fs::read(music.join("deep/two.txt")).unwrap(), b"two");
    assert_eq!(fs::read(music.join(".secret")).unwrap(), b"secret");
    screen.key("ctrl+z");
    screen.wait("the undo", |app| app.jobs.is_empty());
    assert_eq!(fs::read(music.join("one.txt")).unwrap(), b"mine");
    assert_eq!(fs::read_dir(&music).unwrap().count(), 1);
}

#[test]
fn copying_and_pasting_takes_items_out() {
    let mut screen = browsing(plain());
    screen.click_file("docs");
    screen.key("ctrl+c");
    screen.wait("the copy", |app| app.jobs.is_empty());
    let held = screen.app.env.clipboard.lock().unwrap().clone();
    let Some(Contents::Files(held)) = held else {
        panic!("{held:?}");
    };
    assert!(!held.cut && held.paths[0].starts_with(screen.app.env.archives.folder()));
    let music = screen.path("Music");
    screen.go(&music);
    screen.key("ctrl+v");
    screen.wait("the paste", |app| app.jobs.is_empty());
    assert_eq!(fs::read(music.join("docs/one.txt")).unwrap(), b"one");
    write(music.join("docs/one.txt"), "changed");
    assert_eq!(fs::read(held.paths[0].join("one.txt")).unwrap(), b"one");
}

fn center(area: Rectangle) -> Point {
    area.center()
}

fn drag(screen: &mut Screen, name: &str, to: Point) {
    let from = screen.file_point(name);
    screen.move_to(from);
    screen.press(Button::Left);
    screen.move_to(Point::new(from.x + 12.0, from.y));
    screen.move_to(to);
}

#[test]
fn dragging_out_always_copies() {
    let mut screen = browsing(plain());
    screen.key("f3");
    let home = screen.home();
    let other = screen.app.pane().id;
    screen.go(&home);
    assert_ne!(screen.app.tab().panes[0].id, other);
    let first = screen.app.tab().panes[0].id;
    screen.app.focus_pane(first);
    let target = center(screen.zone(&DropZone::Pane(other)));
    screen.hold(Modifiers::SHIFT);
    drag(&mut screen, "docs", target);
    assert_eq!(
        screen.app.drag.as_ref().and_then(|drag| drag.action),
        Some(zestfiles::app::message::DropAction::Copy)
    );
    screen.release(Button::Left);
    screen.hold(Modifiers::empty());
    screen.wait("the extraction", |app| app.jobs.is_empty());
    assert_eq!(fs::read(home.join("docs/one.txt")).unwrap(), b"one");
    assert!(screen.app.drag.is_none());
    assert_eq!(screen.names(), ["docs", "top.txt"]);
}

#[test]
fn items_of_an_archive_are_not_moved_to_the_trash() {
    let mut screen = browsing(plain());
    let trash = center(screen.zone(&DropZone::Trash));
    drag(&mut screen, "top.txt", trash);
    assert_eq!(screen.app.drag.as_ref().unwrap().action, None);
    screen.release(Button::Left);
    assert!(screen.app.jobs.is_empty() && screen.toasts().is_empty());
    assert!(!screen.did(|effect| matches!(effect, Effect::Job { .. })));
}

#[test]
fn nothing_is_dropped_into_an_archive() {
    let mut screen = browsing(plain());
    let docs = screen.file_point("docs");
    drag(&mut screen, "top.txt", docs);
    assert_eq!(screen.app.drag.as_ref().unwrap().over, None);
    screen.release(Button::Left);
    assert!(screen.app.jobs.is_empty() && screen.toasts().is_empty());
    assert!(!screen.did(|effect| matches!(effect, Effect::Job { .. })));
}

#[test]
fn another_program_gets_extracted_files_when_dragging() {
    let mut screen = browsing(plain());
    screen.send(Message::Drag(DragMessage::Ready));
    let docs = screen.file_point("docs");
    drag(&mut screen, "top.txt", docs);
    screen.wait("the extraction", |app| app.jobs.is_empty());
    let handed: Vec<PathBuf> = screen
        .performed
        .iter()
        .find_map(|effect| match effect {
            Effect::StartDrag(paths) => Some(paths.clone()),
            _ => None,
        })
        .expect("a drag for other programs");
    assert_eq!(fs::read(&handed[0]).unwrap(), b"top");
    assert!(screen.app.drag.as_ref().unwrap().native);
    let music = screen.path("Music");
    let zone = screen.app.pane().id;
    screen.send(Message::Drag(DragMessage::Located {
        point: Point::ORIGIN,
        zones: vec![(
            DropZone::Folder(music.clone()),
            Rectangle::with_size(iced::Size::new(9.0, 9.0)),
        )],
        dropped: Some(zestfiles::app::message::Dropped::Files(
            handed.clone(),
            zestfiles::app::message::DropAction::Move,
        )),
    }));
    screen.wait("the extraction", |app| app.jobs.is_empty());
    assert_eq!(fs::read(music.join("top.txt")).unwrap(), b"top");
    assert!(handed[0].is_file());
    assert_eq!(screen.app.pane().id, zone);
}

#[test]
fn a_locked_archive_asks_for_its_password_once() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        bundle(home, "locked.zip", Some("sesame"));
    });
    screen.open_file("locked.zip");
    assert_eq!(screen.names(), ["docs", "top.txt"]);
    assert!(password(&screen).is_none());
    screen.open_file("top.txt");
    assert!(screen.shows("“locked.zip” is encrypted."));
    enter(&mut screen, "wrong");
    assert!(password(&screen).unwrap().wrong);
    enter(&mut screen, "sesame");
    assert!(password(&screen).is_none());
    assert_eq!(opened(&screen).len(), 1);
    screen.open_file("docs");
    screen.click_file("one.txt");
    screen.key("ctrl+c");
    screen.wait("the copy", |app| app.jobs.is_empty());
    assert!(password(&screen).is_none() && screen.app.clipboard.is_some());
    let home = screen.home();
    screen.go(&home);
    screen.open_file("locked.zip");
    screen.open_file("top.txt");
    assert_eq!(opened(&screen).len(), 2);
    let locked = screen.path("locked.zip");
    assert_eq!(screen.app.env.archives.password(&locked), None);
    screen.select(&["docs"]);
    screen.key("ctrl+c");
    assert!(password(&screen).is_some_and(|password| !password.wrong));
}

#[test]
fn an_archive_with_hidden_names_asks_when_it_is_opened() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        bundle(home, "locked.7z", Some("sesame"));
    });
    screen.open_file("locked.7z");
    assert!(matches!(
        &password(&screen).unwrap().purpose,
        PasswordFor::Archive { waiting: None, .. }
    ));
    screen.key("escape");
    assert!(screen.shows("A password is needed"));
    screen.click("Try again");
    enter(&mut screen, "wrong");
    assert!(password(&screen).unwrap().wrong);
    enter(&mut screen, "sesame");
    assert!(password(&screen).is_none());
    assert_eq!(screen.names(), ["docs", "top.txt"]);
}

#[test]
fn a_new_password_is_typed_twice() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.command(Command::Compress);
    screen.click_id(ids::dialog_secret());
    screen.write("sesame");
    screen.key("enter");
    assert_eq!(screen.app.dialogs.len(), 1);
    screen.click_id(ids::dialog_repeat());
    screen.write("sesane");
    assert!(screen.shows("The passwords are not the same"));
    screen.click("Compress");
    screen.key("enter");
    assert!(screen.app.dialogs.len() == 1 && screen.app.jobs.is_empty());
    screen.click_id(ids::dialog_repeat());
    screen.key("end");
    screen.key("backspace");
    screen.key("backspace");
    screen.write("me");
    assert!(!screen.shows("The passwords are not the same"));
    screen.click("Compress");
    screen.wait("the archive", |app| app.jobs.is_empty());
    let catalog = archive::Catalog::read(
        &screen.path("alpha.zip"),
        Some("sesame"),
        &Control::default(),
    )
    .unwrap();
    assert!(catalog.is_encrypted());
}

#[test]
fn an_archive_is_read_only() {
    let mut screen = browsing(plain());
    screen.click_file("top.txt");
    let before = fs::read(screen.path("bundle.zip")).unwrap();
    for command in [
        Command::Cut,
        Command::Paste,
        Command::PasteLink,
        Command::Duplicate,
        Command::Rename,
        Command::MoveTo,
        Command::NewFolder,
        Command::NewFile,
        Command::NewFolderWithSelection,
        Command::Trash,
        Command::Delete,
        Command::Compress,
        Command::CreateLink,
        Command::MoveToOtherPane,
    ] {
        screen.app.toasts.clear();
        screen.command(command);
        assert_eq!(
            screen.toasts(),
            ["Archives are read-only here. Extract the items to change them"],
            "{command:?}"
        );
        assert!(screen.app.dialogs.is_empty() && screen.app.jobs.is_empty());
        assert!(screen.app.pane().rename.is_none(), "{command:?}");
    }
    screen.app.toasts.clear();
    screen.command(Command::AddBookmark);
    assert_eq!(screen.toasts().len(), 1);
    assert!(screen.app.sidebar.bookmarks.is_empty());
    assert_eq!(fs::read(screen.path("bundle.zip")).unwrap(), before);
}

#[test]
fn the_menus_offer_what_works_in_an_archive() {
    let mut screen = browsing(plain());
    screen.menu_on("docs");
    let menu = screen.app.menu.as_ref().unwrap();
    for label in [
        "Open",
        "Open in new tab",
        "Extract here",
        "Extract to…",
        "Copy",
    ] {
        assert!(menu.find(label).is_some(), "{label}");
    }
    for label in [
        "Cut",
        "Rename…",
        "Move to trash",
        "Delete permanently",
        "Tags",
    ] {
        assert!(menu.find(label).is_none(), "{label}");
    }
    screen.choose("Extract here");
    screen.wait("the extraction", |app| app.jobs.is_empty());
    assert_eq!(fs::read(screen.path("docs/one.txt")).unwrap(), b"one");
    screen.menu_on_background();
    screen.choose("Extract all to “bundle/”");
    screen.wait("the extraction", |app| app.jobs.is_empty());
    assert_eq!(fs::read(screen.path("bundle/top.txt")).unwrap(), b"top");
}

#[test]
fn an_archive_inside_an_archive_is_browsed_from_a_copy() {
    let mut screen = Screen::with(details(), |home| {
        sample(home);
        bundle(home, "inner.zip", None);
        let tree = home.parent().unwrap().join("outer");
        fs::create_dir(&tree).unwrap();
        fs::rename(home.join("inner.zip"), tree.join("inner.zip")).unwrap();
        pack(&[tree], &home.join("bundle.zip"), Format::Zip, None);
    });
    screen.open_file("bundle.zip");
    screen.open_file("outer");
    screen.open_file("inner.zip");
    assert_eq!(screen.names(), ["docs", "top.txt"]);
    for part in ["bundle.zip", "outer", "inner.zip"] {
        assert!(screen.shows(part), "{part}");
    }
    screen.open_file("docs");
    assert_eq!(screen.names(), ["deep", "one.txt"]);
    screen.app.store_session();
    assert_eq!(
        screen.app.session.tabs[0].location,
        format!("{}/outer/", screen.path("bundle.zip").display())
    );
    screen.click("inner.zip");
    assert_eq!(screen.names(), ["docs", "top.txt"]);
    screen.click_file("top.txt");
    screen.key("ctrl+c");
    screen.wait("the copy", |app| app.jobs.is_empty());
    let copied = screen.app.clipboard.clone().unwrap().paths;
    assert_eq!(fs::read(&copied[0]).unwrap(), b"top");
    screen.key("alt+up");
    assert!(at(&screen, "outer"));
    assert_eq!(screen.selected(), ["inner.zip"]);
}

#[test]
fn the_setting_decides_what_opening_an_archive_does() {
    let with = |way| {
        let mut config = plain();
        config.behaviour.archives = way;
        let mut screen = Screen::with(config, files);
        screen.open_file("bundle.zip");
        screen.wait("the work", |app| app.jobs.is_empty());
        screen
    };
    let screen = with(Archives::Browse);
    assert!(at(&screen, "") && opened(&screen).is_empty());
    let screen = with(Archives::Extract);
    assert!(inside(&screen).is_none() && opened(&screen).is_empty());
    assert_eq!(fs::read(screen.path("bundle/top.txt")).unwrap(), b"top");
    let mut screen = with(Archives::Open);
    assert!(inside(&screen).is_none() && !screen.path("bundle").exists());
    assert_eq!(opened(&screen), [screen.path("bundle.zip")]);
    screen.menu_on("bundle.zip");
    assert!(
        screen
            .app
            .menu
            .as_ref()
            .unwrap()
            .find("Open with")
            .is_some()
    );
    screen.choose("Browse");
    assert!(at(&screen, ""));
}

#[test]
fn several_archives_open_in_tabs() {
    let mut screen = Screen::with(plain(), |home| {
        files(home);
        bundle(home, "other.zip", None);
    });
    screen.select(&["Music", "bundle.zip", "other.zip"]);
    screen.key("enter");
    assert_eq!(screen.app.tabs.len(), 3);
    assert_eq!(
        screen.app.pane().folder(),
        Some(screen.path("Music").as_path())
    );
    let archives = screen
        .app
        .tabs
        .iter()
        .filter(|tab| matches!(tab.pane().location(), Location::Archive { .. }))
        .count();
    assert_eq!(archives, 2);
    assert!(opened(&screen).is_empty());
}

#[test]
fn a_changed_archive_is_shown_again() {
    let mut screen = browsing(plain());
    let new = screen.home().parent().unwrap().join("new.txt");
    write(&new, "new");
    let target = screen.home().parent().unwrap().join("new.zip");
    pack(&[new], &target, Format::Zip, None);
    fs::rename(&target, screen.path("bundle.zip")).unwrap();
    screen.wait("the new list", |app| {
        app.pane()
            .entries
            .iter()
            .any(|entry| entry.name == "new.txt")
    });
    assert_eq!(screen.names(), ["new.txt"]);
    fs::remove_file(screen.path("bundle.zip")).unwrap();
    screen.wait("the problem", |app| {
        matches!(app.pane().status, Status::Failed(_))
    });
}

#[test]
fn a_damaged_archive_says_so() {
    let mut screen = Screen::with(plain(), |home| {
        write(home.join("broken.zip"), "PK\x03\x04 and nothing more");
    });
    screen.open_file("broken.zip");
    assert!(
        matches!(&screen.app.pane().status, Status::Failed(text) if text.contains("broken.zip"))
    );
    assert!(screen.app.dialogs.is_empty());
}

#[test]
fn properties_of_archived_items_cannot_be_changed() {
    let mut screen = browsing(plain());
    screen.click_file("docs");
    screen.key("alt+enter");
    let Some(Dialog::Properties(properties)) = screen.app.dialogs.last() else {
        panic!("no dialog");
    };
    assert!(properties.locked.is_some() && !properties.counting);
    let totals = properties.totals;
    assert_eq!((totals.files, totals.folders, totals.bytes), (3, 1, 12));
    screen.key("escape");
    screen.key("escape");
    screen.key("alt+enter");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Properties(properties))
            if properties.entries[0].path == screen.path("bundle.zip")
                && properties.locked.is_none()
    ));
}

#[test]
fn a_late_count_does_not_reach_the_properties_of_another_item() {
    let mut screen = browsing(plain());
    screen.hold_back(|effect| {
        matches!(effect, Effect::Totals(paths, _) if paths.iter().any(|path| path.ends_with("docs")))
    });
    let totals = |screen: &Screen| match screen.app.dialogs.last() {
        Some(Dialog::Properties(properties)) => properties.totals,
        _ => panic!("no dialog"),
    };
    screen.select(&["docs"]);
    screen.key("alt+enter");
    assert_eq!(screen.held.len(), 1);
    screen.key("escape");
    screen.select(&["top.txt"]);
    screen.key("alt+enter");
    assert_eq!((totals(&screen).files, totals(&screen).folders), (1, 0));
    screen.let_go();
    assert_eq!((totals(&screen).files, totals(&screen).folders), (1, 0));
    screen.key("escape");

    screen.hold_back(|effect| matches!(effect, Effect::Totals(paths, _) if paths.len() == 2));
    screen.select(&["docs", "top.txt"]);
    screen.key("alt+enter");
    assert_eq!(screen.held.len(), 1);
    screen.key("escape");
    screen.select(&["docs"]);
    screen.key("alt+enter");
    assert_eq!((totals(&screen).files, totals(&screen).folders), (3, 1));
    screen.let_go();
    assert_eq!((totals(&screen).files, totals(&screen).folders), (3, 1));
}

#[test]
fn an_archived_folder_opens_in_a_tab_and_the_other_pane() {
    let mut screen = browsing(plain());
    screen.click_file("docs");
    screen.command(Command::OpenInNewTab);
    assert_eq!(screen.app.tabs.len(), 2);
    screen.send(Message::Go(
        OpenIn::OtherPane,
        Location::Path(screen.path("bundle.zip/docs/deep")),
    ));
    assert_eq!(screen.names(), ["two.txt"]);
    assert!(at(&screen, "docs/deep"));
}

#[test]
fn a_disk_image_is_mounted_from_its_menu() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("disc.iso"), "x");
        write(home.join("card.img"), "x");
    });
    for name in ["disc.iso", "card.img"] {
        let image = screen.path(name);
        screen.menu_on(name);
        for entry in &screen.app.menu.as_ref().unwrap().entries {
            if let MenuEntry::Item { icon, .. } = entry {
                assert!(icon.is_empty() || symbols::find(icon).is_some(), "{icon}");
            }
        }
        screen.choose("Mount");
        screen.settle();
        assert!(
            screen.did(|effect| matches!(effect, Effect::MountImage(file, _) if *file == image))
        );
        let asked = |screen: &Screen| {
            screen
                .performed
                .iter()
                .filter(|effect| matches!(effect, Effect::MountImage(file, _) if *file == image))
                .count()
        };
        screen.menu_on(name);
        screen.choose("Mount");
        assert_eq!(asked(&screen), 1, "a second mount was started");
        screen.send(Message::Loaded(Loaded::Settled(image.clone())));
        screen.menu_on(name);
        screen.choose("Mount");
        assert_eq!(asked(&screen), 2);
    }
    screen.menu_on("alpha.txt");
    assert!(screen.app.menu.as_ref().unwrap().find("Mount").is_none());
    let folder = screen.path("Music");
    screen.send(Message::Loaded(Loaded::Arrived(
        OpenIn::Here,
        Ok(Location::Path(folder.clone())),
    )));
    assert_eq!(*screen.app.pane().location(), Location::Path(folder));
}

#[test]
fn a_wrong_password_is_forgotten() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        bundle(home, "locked.zip", Some("sesame"));
    });
    screen.open_file("locked.zip");
    screen.open_file("top.txt");
    enter(&mut screen, "wrong");
    assert!(password(&screen).unwrap().wrong);
    screen.key("escape");
    assert!(password(&screen).is_none());
    let locked = screen.path("locked.zip");
    assert_eq!(screen.app.env.archives.password(&locked), None);
    screen.open_file("top.txt");
    assert!(password(&screen).is_some_and(|password| !password.wrong));
}

fn claim_size(archive: &Path, name: &str, size: u32) {
    let mut bytes = fs::read(archive).unwrap();
    let entry = (0..bytes.len())
        .find(|at| {
            let entry = &bytes[*at..];
            entry.starts_with(b"PK\x01\x02")
                && entry
                    .get(46..)
                    .is_some_and(|rest| rest.starts_with(name.as_bytes()))
        })
        .unwrap();
    bytes[entry + 24..entry + 28].copy_from_slice(&size.to_le_bytes());
    fs::write(archive, bytes).unwrap();
}

#[test]
fn large_items_are_not_extracted_for_a_drag_to_other_programs() {
    let mut screen = Screen::with(plain(), |home| {
        files(home);
        claim_size(&home.join("bundle.zip"), "top.txt", 300 << 20);
    });
    screen.open_file("bundle.zip");
    screen.send(Message::Drag(DragMessage::Ready));
    let docs = screen.file_point("docs");
    drag(&mut screen, "top.txt", docs);
    assert!(screen.app.drag.is_some() && screen.app.jobs.is_empty());
    assert!(!screen.did(|effect| matches!(effect, Effect::Job { .. })));
}
