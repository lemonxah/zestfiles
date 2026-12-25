use crate::support::{Screen, plain, sample, write};
use iced::mouse::Button;
use iced::{Point, Rectangle};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use zestfiles::app::dialog::{BulkRename, Dialog};
use zestfiles::app::effect::Effect;
use zestfiles::app::menu::MenuEntry;
use zestfiles::app::message::Message;
use zestfiles::app::{Thumb, ids};
use zestfiles_core::config::{Column, Config, FolderSizes, ToolbarItem, ViewMode};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::process::find_program;
use zestfiles_core::rename::Note;

const BROWSER: &str = "defaults.browser";
const SHOW: &str = "defaults.show";
const DIALOGS: &str = "defaults.dialogs";
pub const ORIGINAL: u16 = 0x9003;
const DIGITISED: u16 = 0x9004;

fn root(screen: &Screen) -> PathBuf {
    screen.home().parent().unwrap().to_path_buf()
}

fn program(root: &Path, data: &str, id: &str, name: &str, exec: &str) {
    write(
        root.join(format!("{data}/applications/{id}.desktop")),
        format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={exec} %U\n\
             MimeType=inode/directory;\n"
        ),
    );
}

fn service(root: &Path, data: &str, file: &str, exec: &str) {
    write(
        root.join(format!("{data}/dbus-1/services/{file}.service")),
        format!("[D-BUS Service]\nName=org.freedesktop.FileManager1\nExec={exec}\n"),
    );
}

pub fn desktop(installed: bool) -> Screen {
    let screen = Screen::with(plain(), sample);
    let root = root(&screen);
    program(&root, "usr", "dolphin", "Dolphin", "sh");
    if installed {
        program(&root, "data", "zestfiles", "Zestfiles", "true");
    }
    screen
}

fn scroll_to(screen: &mut Screen, name: &str) -> Rectangle {
    let page = screen.bounds(ids::setting("page:Behaviour"));
    screen.move_to(Point::new(page.x + 4.0, page.center_y()));
    screen.wheel(1000.0);
    for _ in 0..200 {
        if screen.is_shown(&ids::setting(name)) {
            let bounds = screen.bounds(ids::setting(name));
            if bounds.y + bounds.height < page.y + page.height - 40.0 {
                return bounds;
            }
        }
        screen.wheel(-0.5);
    }
    panic!("{name} cannot be scrolled into view");
}

fn open_row(screen: &mut Screen, name: &str) -> Rectangle {
    screen.command(Command::Preferences);
    screen.click("Behaviour");
    scroll_to(screen, name)
}

fn list(screen: &Screen) -> Option<String> {
    fs::read_to_string(&screen.app.env.mimeapps_file).ok()
}

#[test]
fn folders_are_given_to_zestfiles_by_a_click() {
    let mut screen = desktop(true);
    write(
        &screen.app.env.mimeapps_file,
        "[Default Applications]\ninode/directory=dolphin.desktop;\ntext/plain=edit.desktop;\n",
    );
    let before = list(&screen);
    let button = open_row(&mut screen, BROWSER);
    assert!(screen.shows("Default file browser"));
    assert!(screen.shows("Folders are opened by Dolphin"));
    assert_eq!(list(&screen), before);
    screen.click_at(button.center(), Button::Left);
    assert!(screen.shows("Folders are opened by Zestfiles"));
    let saved = list(&screen).unwrap();
    assert!(saved.contains("inode/directory=zestfiles.desktop;dolphin.desktop;"));
    assert!(saved.contains("text/plain=edit.desktop;"));
    let known = screen.app.apps.default_for("inode/directory").unwrap();
    assert_eq!(known.id, "zestfiles.desktop");
    screen.click_at(button.center(), Button::Left);
    assert_eq!(list(&screen).unwrap(), saved);
}

#[test]
fn the_button_waits_for_an_installed_program() {
    let mut screen = desktop(false);
    let button = open_row(&mut screen, BROWSER);
    assert!(screen.shows("Folders are opened by Dolphin, no default is set"));
    assert!(screen.shows_part("zestfiles.desktop is not installed"));
    screen.click_at(button.center(), Button::Left);
    assert_eq!(list(&screen), None);
    let root = root(&screen);
    program(&root, "data", "zestfiles", "Zestfiles", "true");
    screen.send(Message::Focused(false));
    screen.send(Message::Focused(true));
    assert!(!screen.shows_part("is not installed"));
    let button = scroll_to(&mut screen, BROWSER);
    screen.click_at(button.center(), Button::Left);
    assert!(list(&screen).unwrap().contains("zestfiles.desktop"));
}

#[test]
fn a_list_that_is_read_first_is_named() {
    let mut screen = desktop(true);
    let file = root(&screen).join("config/test-mimeapps.list");
    write(
        &file,
        "[Default Applications]\ninode/directory=dolphin.desktop;\n",
    );
    let button = open_row(&mut screen, BROWSER);
    assert!(screen.shows("Folders are opened by Dolphin"));
    assert!(screen.shows_part("test-mimeapps.list, which is read first"));
    screen.click_at(button.center(), Button::Left);
    assert_eq!(list(&screen), None);
}

#[test]
fn a_list_that_cannot_be_written_is_reported() {
    let mut screen = desktop(true);
    fs::create_dir_all(&screen.app.env.mimeapps_file).unwrap();
    let button = open_row(&mut screen, BROWSER);
    screen.click_at(button.center(), Button::Left);
    assert_eq!(screen.toasts().len(), 1);
    assert!(screen.shows("Folders are opened by Zestfiles, no default is set"));
}

#[test]
fn the_program_for_show_in_folder_is_named() {
    let mut screen = desktop(true);
    let root = root(&screen);
    open_row(&mut screen, SHOW);
    assert!(screen.shows("No program is started for it"));
    service(&root, "usr", "dolphin", "/usr/bin/sh --daemon");
    service(&root, "usr", "other", "/usr/bin/other");
    screen.send(Message::Focused(true));
    assert!(screen.shows("One of these is started for it, the bus chooses: Dolphin, other"));
    service(&root, "data", "own", "/usr/bin/zestfiles --service");
    screen.send(Message::Focused(true));
    assert!(screen.shows("zestfiles is started for it"));
}

#[test]
fn show_in_folder_is_given_and_taken_back_by_a_click() {
    let mut screen = desktop(true);
    let root = root(&screen);
    write(root.join("bin/zestfiles"), "");
    service(&root, "usr", "dolphin", "/usr/bin/sh --daemon");
    let own = root.join("data/dbus-1/services/zestfiles.FileManager1.service");
    for _ in 0..2 {
        let button = open_row(&mut screen, SHOW);
        assert!(screen.shows("Dolphin is started for it"));
        screen.click_at(button.center(), Button::Left);
        assert!(screen.shows("zestfiles is started for it"));
        assert!(own.is_file());
        assert!(screen.shows("Stop using zestfiles"));
        let button = scroll_to(&mut screen, SHOW);
        screen.click_at(button.center(), Button::Left);
        assert!(screen.shows("Dolphin is started for it"));
        assert!(!own.exists());
        assert!(screen.toasts().is_empty());
        screen.key("escape");
    }
}

#[test]
fn a_package_next_to_another_file_browser_can_be_chosen() {
    let mut screen = desktop(true);
    let root = root(&screen);
    let program = root.join("bin/zestfiles");
    write(&program, "");
    let packaged = "zestfiles.FileManager1";
    service(
        &root,
        "usr",
        packaged,
        &format!("{} --service", program.display()),
    );
    let button = open_row(&mut screen, SHOW);
    assert!(screen.shows("zestfiles is started for it"));
    screen.click_at(button.center(), Button::Left);
    assert!(!root.join("data/dbus-1").exists());
    service(&root, "usr", "dolphin", "/usr/bin/sh --daemon");
    screen.send(Message::Focused(true));
    assert!(screen.shows_part("the bus chooses: Dolphin, zestfiles"));
    let button = scroll_to(&mut screen, SHOW);
    screen.click_at(button.center(), Button::Left);
    assert!(screen.shows("zestfiles is started for it"));
    let link = root.join(format!("data/dbus-1/services/{packaged}.service"));
    assert!(link.is_symlink());
}

#[test]
fn file_dialogs_are_given_and_taken_back_by_a_click() {
    let mut screen = desktop(true);
    let root = root(&screen);
    write(root.join("bin/zestfiles"), "");
    let button = open_row(&mut screen, DIALOGS);
    assert!(screen.shows("xdg-desktop-portal is not installed"));
    screen.click_at(button.center(), Button::Left);
    let file = root.join("config/xdg-desktop-portal/test-portals.conf");
    assert!(!file.exists());
    let portal = "usr/dbus-1/services/org.freedesktop.portal.Desktop.service";
    write(root.join(portal), "");
    write(
        root.join("usr/xdg-desktop-portal/portals/gtk.portal"),
        "[portal]\nInterfaces=org.freedesktop.impl.portal.FileChooser;\n",
    );
    let system = root.join("usr/xdg-desktop-portal/test-portals.conf");
    write(&system, "[preferred]\ndefault=gtk\n");
    screen.send(Message::Focused(true));
    assert!(screen.shows("The gtk portal shows them"));
    let button = scroll_to(&mut screen, DIALOGS);
    screen.click_at(button.center(), Button::Left);
    assert!(screen.shows("zestfiles shows them"));
    let text = fs::read_to_string(&file).unwrap();
    assert_eq!(
        text,
        "[preferred]\ndefault=gtk\norg.freedesktop.impl.portal.FileChooser=zestfiles;gtk\n"
    );
    let button = scroll_to(&mut screen, DIALOGS);
    screen.click_at(button.center(), Button::Left);
    assert!(screen.shows("The gtk portal shows them"));
    assert!(!file.exists());
    assert_eq!(
        fs::read_to_string(&system).unwrap(),
        "[preferred]\ndefault=gtk\n"
    );
}

#[test]
fn a_service_that_cannot_be_written_is_reported() {
    let mut screen = desktop(true);
    let root = root(&screen);
    write(root.join("data/dbus-1"), "");
    let button = open_row(&mut screen, SHOW);
    screen.click_at(button.center(), Button::Left);
    assert_eq!(screen.toasts().len(), 1);
    assert!(screen.shows("No program is started for it"));
}

fn labels(entries: &[MenuEntry]) -> Vec<&str> {
    entries
        .iter()
        .map(MenuEntry::label)
        .filter(|label| !label.is_empty())
        .collect()
}

fn enabled(screen: &Screen, name: &str) -> bool {
    screen
        .app
        .main_menu()
        .iter()
        .find_map(|entry| match entry {
            MenuEntry::Item { label, enabled, .. } if label == name => Some(*enabled),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no entry {name}"))
}

#[test]
fn the_main_menu_has_the_open_folder_and_fits() {
    let mut screen = Screen::new();
    screen.resize(900.0, 600.0);
    screen.click_id(ids::main_menu());
    let menu = screen.app.main_menu();
    let names = labels(&menu);
    let first = names.iter().position(|name| *name == "New folder").unwrap();
    assert_eq!(names[first], "New folder");
    assert_eq!(
        &names[first + 2..first + 6],
        ["Paste", "Add bookmark", "Open terminal here", "Properties"]
    );
    let mut once = names.clone();
    once.sort_unstable();
    once.dedup();
    assert_eq!(once.len(), names.len());
    assert!(!names.contains(&"Empty trash"));
    let shown = screen.texts();
    let mut last = 0.0;
    for name in names {
        let bounds = shown
            .iter()
            .rev()
            .find(|(text, _)| text == name)
            .unwrap_or_else(|| panic!("{name} is not on the screen"))
            .1;
        assert!(
            bounds.y > last && bounds.y + bounds.height <= 600.0,
            "{name}"
        );
        last = bounds.y;
    }
}

#[test]
fn the_main_menu_acts_on_the_open_folder() {
    let mut screen = Screen::new();
    screen.select(&["Music"]);
    screen.click_id(ids::main_menu());
    screen.click("Properties");
    let Some(Dialog::Properties(properties)) = screen.app.dialogs.last() else {
        panic!("{:?}", screen.app.dialogs);
    };
    assert_eq!(properties.entries[0].path, screen.home());
    assert_eq!(screen.selected(), ["Music"]);
    screen.key("escape");

    screen.go(screen.path("Documents"));
    screen.select(&["letter.txt"]);
    screen.click_id(ids::main_menu());
    screen.click("Add bookmark");
    let marks: Vec<_> = screen
        .app
        .sidebar
        .bookmarks
        .iter()
        .filter_map(|mark| mark.path())
        .collect();
    assert_eq!(marks, [screen.path("Documents")]);

    screen.go(screen.home());
    screen.select(&["Music"]);
    screen.click_id(ids::main_menu());
    screen.click("Open terminal here");
    let home = screen.home();
    assert!(screen.did(|effect| matches!(effect, Effect::Terminal(folder, _) if *folder == home)));
}

#[test]
fn the_main_menu_of_the_trash_empties_it() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    let id = screen.app.pane().id;
    screen.app.navigate(id, Location::Trash);
    screen.command(Command::Reload);
    assert_eq!(screen.names(), ["alpha.txt"]);
    let menu = screen.app.main_menu();
    let names = labels(&menu);
    assert!(names.contains(&"Empty trash"));
    for name in ["New folder", "Paste", "Add bookmark", "Properties"] {
        assert!(!names.contains(&name), "{name}");
    }
    assert!(enabled(&screen, "Empty trash"));
    screen.click_id(ids::main_menu());
    screen.click("Empty trash");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Confirm(_))
    ));
    screen.key("escape");
    screen.app.navigate(id, Location::Recent);
    screen.command(Command::Reload);
    assert!(!enabled(&screen, "Paste") && !enabled(&screen, "Properties"));
    assert!(!enabled(&screen, "Open terminal here"));
}

pub fn photo(date: Option<(u16, &str)>) -> Vec<u8> {
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0".to_vec();
    if let Some((tag, text)) = date {
        exif.extend(b"\x01\0\x69\x87\x04\0\x01\0\0\0\x1a\0\0\0\0\0\0\0");
        exif.extend(b"\x01\0");
        exif.extend(tag.to_le_bytes());
        exif.extend(b"\x02\0\x14\0\0\0\x2c\0\0\0\0\0\0\0");
        exif.extend(text.as_bytes());
        exif.push(0);
    } else {
        exif.extend([0; 6]);
    }
    let mut bytes = b"\xff\xd8\xff\xe1".to_vec();
    bytes.extend((exif.len() as u16 + 2).to_be_bytes());
    bytes.extend(exif);
    bytes.extend(b"\xff\xd9");
    bytes
}

pub fn dated(path: PathBuf, bytes: Vec<u8>) {
    write(&path, bytes);
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

fn photos(home: &Path) {
    dated(
        home.join("a.jpg"),
        photo(Some((ORIGINAL, "2021:02:03 04:05:06"))),
    );
    dated(
        home.join("b.jpg"),
        photo(Some((DIGITISED, "2022:02:03 04:05:06"))),
    );
    dated(home.join("c.jpg"), photo(None));
}

fn rename(screen: &Screen) -> &BulkRename {
    match screen.app.dialogs.last() {
        Some(Dialog::BulkRename(rename)) => rename,
        other => panic!("{other:?}"),
    }
}

pub fn new_names(screen: &Screen) -> Vec<String> {
    rename(screen)
        .previews
        .iter()
        .map(|preview| preview.new.clone())
        .collect()
}

pub fn pick(screen: &mut Screen, shown: &str, index: usize, options: usize) {
    let row = screen.app.style.size * 1.3 + 12.0;
    let bounds = screen
        .texts()
        .into_iter()
        .find(|(text, bounds)| text == shown && bounds.height > row - 1.0)
        .unwrap_or_else(|| panic!("no picker shows {shown}"))
        .1;
    screen.click_at(bounds.center(), Button::Left);
    let end = bounds.y + bounds.height;
    let top = if screen.app.window.height - end > bounds.y {
        end
    } else {
        bounds.y - row * options as f32
    };
    screen.click_at(
        Point::new(bounds.x + 20.0, top + row * (index as f32 + 0.5)),
        Button::Left,
    );
}

#[test]
fn photos_get_the_date_they_were_taken() {
    let mut screen = Screen::with(plain(), photos);
    screen.select(&["a.jpg", "b.jpg", "c.jpg"]);
    screen.key("f2");
    pick(&mut screen, "Find and replace", 5, 7);
    assert!(!screen.did(|effect| matches!(effect, Effect::ReadMedia { .. })));
    pick(&mut screen, "Last change", 3, 4);
    assert!(screen.did(|effect| matches!(effect, Effect::ReadMedia { .. })));
    let names = ["a 2021-02-03.jpg", "b 2022-02-03.jpg", "c 2001-09-09.jpg"];
    assert_eq!(new_names(&screen), names);
    let notes: Vec<_> = rename(&screen)
        .previews
        .iter()
        .map(|preview| preview.note)
        .collect();
    assert_eq!(
        notes,
        [None, Some(Note::Digitised), Some(Note::Changed(None))]
    );
    assert!(screen.shows("No date taken, the date of digitising is used"));
    assert!(screen.shows("No date taken, the last change is used"));
    assert!(screen.shows("3 of 3 names change, 2 names with another date"));
    let reads = |screen: &Screen| {
        let effects = screen.performed.iter();
        effects
            .filter(|effect| matches!(effect, Effect::ReadMedia { .. }))
            .count()
    };
    let before = reads(&screen);
    for text in ["_", "-", " "] {
        screen.click_id(ids::dialog_part("Separator"));
        screen.key("ctrl+a");
        screen.write(text);
        assert!(new_names(&screen)[0].starts_with(&format!("a{text}2021")));
    }
    assert_eq!(reads(&screen), before);
    screen.click("Rename");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(screen.names(), names);
    screen.key("ctrl+z");
    assert_eq!(screen.names(), ["a.jpg", "b.jpg", "c.jpg"]);
}

#[test]
fn nothing_is_renamed_before_the_files_are_read() {
    let mut screen = Screen::with(plain(), photos);
    screen.select(&["a.jpg", "b.jpg", "c.jpg"]);
    screen.key("f2");
    pick(&mut screen, "Find and replace", 5, 7);
    pick(&mut screen, "Last change", 3, 4);
    let Some(Dialog::BulkRename(rename)) = screen.app.dialogs.last_mut() else {
        panic!("no dialog");
    };
    assert!(rename.ready());
    let path = rename.entries[1].path.clone();
    rename.found.photos.remove(&path);
    assert!(!rename.ready());
    assert!(screen.shows("Reading files, 2 of 3 done"));
    screen.click("Rename");
    assert_eq!(screen.app.dialogs.len(), 1);
    assert_eq!(screen.names(), ["a.jpg", "b.jpg", "c.jpg"]);
    let cancelled = |screen: &Screen| {
        screen.did(
            |effect| matches!(effect, Effect::ReadMedia { control, .. } if control.is_cancelled()),
        )
    };
    assert!(!cancelled(&screen));
    screen.key("escape");
    assert!(cancelled(&screen));
}

#[test]
fn a_date_that_gives_the_same_name_twice_is_a_conflict() {
    let mut screen = Screen::with(plain(), |home| {
        for name in ["a.jpg", "b.jpg"] {
            dated(
                home.join(name),
                photo(Some((ORIGINAL, "2021:02:03 04:05:06"))),
            );
        }
    });
    screen.select(&["a.jpg", "b.jpg"]);
    screen.key("f2");
    pick(&mut screen, "Find and replace", 6, 7);
    let input = screen.bounds(ids::dialog());
    screen.click_at(input.center(), Button::Left);
    screen.key("ctrl+a");
    screen.write("{taken}");
    assert_eq!(new_names(&screen), ["2021-02-03.jpg", "2021-02-03.jpg"]);
    assert_eq!(rename(&screen).problems(), 2);
    assert!(!rename(&screen).ready());
    screen.write(" {n}");
    assert_eq!(new_names(&screen), ["2021-02-03 1.jpg", "2021-02-03 2.jpg"]);
    assert!(rename(&screen).ready());
}

fn song(title: &str, track: &str) -> Vec<u8> {
    let mut list = b"INFO".to_vec();
    for (name, text) in [(b"INAM", title), (b"IART", "AC/DC"), (b"IPRT", track)] {
        let mut text = text.as_bytes().to_vec();
        text.push(0);
        list.extend(name);
        list.extend((text.len() as u32).to_le_bytes());
        if text.len() % 2 == 1 {
            text.push(0);
        }
        list.extend(text);
    }
    let mut body = b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x40\x1f\0\0\x01\0\x08\0".to_vec();
    body.extend(b"LIST");
    body.extend((list.len() as u32).to_le_bytes());
    body.extend(list);
    body.extend(b"data\x40\x1f\0\0");
    body.extend([128; 8000]);
    let mut bytes = b"RIFF".to_vec();
    bytes.extend((body.len() as u32).to_le_bytes());
    bytes.extend(body);
    bytes
}

#[test]
fn music_is_named_by_its_tags() {
    let mut screen = Screen::with(plain(), |home| {
        write(home.join("x.wav"), song("First", "1"));
        write(home.join("y.wav"), song("Second", "2"));
        write(home.join("z.txt"), "no music");
    });
    screen.select(&["x.wav", "y.wav"]);
    screen.key("f2");
    pick(&mut screen, "Find and replace", 6, 7);
    let input = screen.bounds(ids::dialog());
    screen.click_at(input.center(), Button::Left);
    screen.key("ctrl+a");
    screen.write("{track:2} {artist} - {title}");
    if find_program("ffprobe").is_none() {
        assert!(screen.shows_part("ffprobe is not installed"));
        return;
    }
    let names = ["01 AC-DC - First.wav", "02 AC-DC - Second.wav"];
    assert_eq!(new_names(&screen), names);
    screen.key("ctrl+a");
    screen.write("{album}");
    assert!(screen.shows("The album is not known"));
    assert!(!rename(&screen).ready());
}

fn behind(screen: &mut Screen, command: Command) -> Vec<Location> {
    let before = (screen.app.active, screen.app.pane().location().clone());
    let button = screen.bounds(ids::tool(command));
    screen.click_at(button.center(), Button::Middle);
    assert_eq!(
        before,
        (screen.app.active, screen.app.pane().location().clone())
    );
    screen
        .app
        .tabs
        .iter()
        .skip(1)
        .map(|tab| tab.panes[0].location().clone())
        .collect()
}

#[test]
fn a_middle_click_on_the_toolbar_opens_a_tab_behind() {
    for (command, target) in [
        (Command::Back, Some("Music")),
        (Command::Forward, Some("Pictures")),
        (Command::Up, Some("")),
        (Command::Home, Some("")),
        (Command::Reload, None),
    ] {
        let mut config = plain();
        for item in [ToolbarItem::Home, ToolbarItem::Reload] {
            if !config.interface.toolbar.contains(&item) {
                config.interface.toolbar.push(item);
            }
        }
        let mut screen = Screen::with(config, sample);
        for name in ["Music", "Documents", "Pictures"] {
            screen.go(screen.path(name));
        }
        screen.command(Command::Back);
        let expected: Vec<_> = target
            .map(|name| Location::Path(screen.home().join(name).components().collect()))
            .into_iter()
            .collect();
        assert_eq!(behind(&mut screen, command), expected, "{command:?}");
        assert_eq!(screen.app.pane().history.future().len(), 1);
    }
}

#[test]
fn a_middle_click_without_a_target_does_nothing() {
    let mut screen = Screen::new();
    for command in [Command::Back, Command::Forward] {
        assert!(behind(&mut screen, command).is_empty());
    }
    let mut config = plain();
    config.behaviour.middle_click_opens_tab = false;
    let mut screen = Screen::with(config, sample);
    screen.go(screen.path("Music"));
    assert!(behind(&mut screen, Command::Up).is_empty());
    assert!(screen.did(|effect| matches!(effect, Effect::NewWindow(Some(_)))));
}

fn change(screen: &Screen, edit: impl FnOnce(&mut Config)) {
    let mut config = screen.app.config.clone();
    edit(&mut config);
    zestfiles_core::config::save(&screen.app.env.config_file, &config).unwrap();
}

#[test]
fn folder_counts_follow_the_config_file() {
    let mut config = plain();
    config.view.mode = ViewMode::Details;
    config.view.columns = [Column::Name, Column::Size].map(Into::into).into();
    config.view.folder_sizes = FolderSizes::Off;
    let mut screen = Screen::with(config, sample);
    zestfiles_core::config::save(&screen.app.env.config_file, &screen.app.config).unwrap();
    screen.command(Command::NewTab);
    assert!(!screen.shows("2 items"));
    change(&screen, |config| {
        config.view.folder_sizes = FolderSizes::Items
    });
    screen.wait("the counts", |app| {
        app.config.view.folder_sizes == FolderSizes::Items
            && app
                .tabs
                .iter()
                .all(|tab| tab.panes.iter().all(|pane| pane.counts.len() == 3))
    });
    assert!(screen.shows("2 items"));
    change(&screen, |config| {
        config.view.folder_sizes = FolderSizes::Off
    });
    screen.wait("the setting", |app| {
        app.config.view.folder_sizes == FolderSizes::Off
    });
    assert!(!screen.shows("2 items"));
}

#[test]
fn git_status_follows_the_config_file() {
    let mut screen = Screen::new();
    zestfiles_core::config::save(&screen.app.env.config_file, &screen.app.config).unwrap();
    let asked = |screen: &Screen| {
        let home = screen.home();
        screen.did(|effect| matches!(effect, Effect::Repository { folder, .. } if *folder == home))
    };
    assert!(!asked(&screen));
    change(&screen, |config| config.view.git_status = true);
    screen.wait("the setting", |app| app.config.view.git_status);
    assert!(asked(&screen));
}

#[test]
fn thumbnails_follow_the_config_file() {
    let mut config = plain();
    config.view.thumbnails = false;
    let mut screen = Screen::with(config, |home| {
        image::RgbImage::new(4, 4)
            .save(home.join("small.png"))
            .unwrap();
        let noise: Vec<u8> = (0..700_u32 * 700 * 3)
            .map(|at| (at.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect();
        image::save_buffer(
            home.join("large.png"),
            &noise,
            700,
            700,
            image::ColorType::Rgb8,
        )
        .unwrap();
    });
    zestfiles_core::config::save(&screen.app.env.config_file, &screen.app.config).unwrap();
    let ready = |app: &zestfiles::app::App, name: &str| {
        matches!(
            app.thumbs.get(&app.env.home.join(name)),
            Some(Thumb::Ready(..))
        )
    };
    assert!(screen.app.thumbs.is_empty());
    change(&screen, |config| config.view.thumbnails = true);
    screen.wait("the thumbnails", |app| {
        ready(app, "small.png") && ready(app, "large.png")
    });
    let size = fs::metadata(screen.path("large.png")).unwrap().len();
    assert!(size > 1 << 20);
    change(&screen, |config| config.view.thumbnail_limit_mb = 1);
    screen.wait("the limit", |app| {
        app.config.view.thumbnail_limit_mb == 1
            && ready(app, "small.png")
            && !ready(app, "large.png")
    });
    change(&screen, |config| config.view.thumbnail_limit_mb = 50);
    screen.wait("the old limit", |app| ready(app, "large.png"));
    change(&screen, |config| config.view.thumbnails = false);
    screen.wait("the setting", |app| !app.config.view.thumbnails);
    let small = screen.path("small.png");
    screen.app.thumbs.insert(small, Thumb::Missing);
    change(&screen, |config| config.view.thumbnails = true);
    screen.wait("a thumbnail that could not be made", |app| {
        ready(app, "small.png")
    });
}
