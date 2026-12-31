mod drives;
mod jobs;
mod small;
mod unpacking;
mod windows;

use crate::archives::{at, browsing, bundle, files, inside, opened, pack};
use crate::chooser::{self, answer, choosing, chosen, mode, problem, saving, typed, types};
use crate::defaults::{ORIGINAL, dated, desktop, new_names, photo, pick};
use crate::details::{asked_inside, asked_media, asks, cleaned, in_trash, on_row, with_columns};
use crate::keys::{
    drive, enter, reach, reach_id, renamed, round, shown_folder, stop, stop_text, walk,
};
use crate::paste::{
    EDITOR, LAUNCHER, enabled, go, holds, labels_in, lock, menu_for, path_menu, programs, unlock,
};
use crate::search::{choose_scope, found, machine, save_as, searched};
use crate::support::{Screen, plain, sample, write};
use crate::tree::{DEEP, deep, details, listed, nested as folders, rows, toggle};
use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::mouse::Button;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use zestfiles::app::dialog::{Confirm, Dialog, DialogMessage};
use zestfiles::app::effect::Effect;
use zestfiles::app::errands::Errand;
use zestfiles::app::folders::FolderMessage;
use zestfiles::app::ids;
use zestfiles::app::menu::MenuEntry;
use zestfiles::app::message::{
    Listing, Loaded, Message, OpenIn, PaneMessage, SidebarItem, SidebarMessage,
};
use zestfiles::app::pane::Status;
use zestfiles::app::tags::{TagDialog, swatch_id};
use zestfiles::ui::focus::Part;
use zestfiles_core::Control;
use zestfiles_core::archive::Format;
use zestfiles_core::chooser::{Mode, Request};
use zestfiles_core::clipboard::Contents;
use zestfiles_core::config::{Archives, Column, Config, Executables, FolderSizes, Section};
use zestfiles_core::entry;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::places::{self, Bookmark};
use zestfiles_core::search::Scope;
use zestfiles_core::session::Session;
use zestfiles_core::tags::{self, Colour};
use zestfiles_core::undo::Change;
use zestfiles_core::view::GroupKey;

pub fn check_entries(entries: &[MenuEntry], place: &str) {
    let separator = |entry: Option<&MenuEntry>| matches!(entry, Some(MenuEntry::Separator));
    assert!(
        !separator(entries.first()) && !separator(entries.last()),
        "{place}: {entries:?}"
    );
    assert!(
        !entries
            .windows(2)
            .any(|pair| separator(pair.first()) && separator(pair.last())),
        "{place}: {entries:?}"
    );
    let mut known = HashSet::new();
    for entry in entries {
        if separator(Some(entry)) {
            continue;
        }
        assert!(known.insert(entry.label()), "{place}: {}", entry.label());
        if let MenuEntry::Submenu { entries, .. } = entry {
            check_entries(entries, &format!("{place}, {}", entry.label()));
        }
    }
}

pub fn check_menu(screen: &mut Screen, place: &str) {
    let menu = screen.app.menu.take().expect("an open menu");
    check_entries(&menu.entries, place);
}

pub fn check_menus(screen: &mut Screen, place: &str, names: &[&str]) {
    screen.app.toasts.clear();
    screen.command(Command::SelectNone);
    screen.menu_on_background();
    check_menu(screen, &format!("{place}, background"));
    screen.click_id(ids::main_menu());
    check_menu(screen, &format!("{place}, main menu"));
    for name in names {
        screen.command(Command::SelectNone);
        screen.menu_on(name);
        check_menu(screen, &format!("{place}, {name}"));
    }
    screen.select(names);
    screen.command(Command::Menu);
    check_menu(screen, &format!("{place}, all items"));
    screen.click_id(ids::main_menu());
    check_menu(screen, &format!("{place}, main menu with a selection"));
}

fn tag(screen: &Screen, name: &str) -> bool {
    tags::change(&screen.path(name), &tags::Change::Add("red".into())).is_ok()
}

#[test]
fn menus_have_no_doubled_entries_in_any_place() {
    let mut screen = Screen::new();
    screen.app.config.interface.tree = true;
    check_menus(&mut screen, "folder", &["Music", "alpha.txt"]);
    let documents = screen.path("Documents");
    lock(&documents);
    screen.go(&documents);
    check_menus(&mut screen, "read-only folder", &["letter.txt"]);
    unlock(&documents);

    for name in ["alpha.txt", "beta.txt"] {
        let path = screen.path(name);
        places::add_recent(&screen.app.env.recent_file, &path, "text/plain").unwrap();
    }
    go(&mut screen, Location::Recent);
    check_menus(&mut screen, "Recent", &["alpha.txt", "beta.txt"]);
    if tag(&screen, "alpha.txt") && tag(&screen, "Music") {
        go(&mut screen, Location::Tag("red".into()));
        check_menus(&mut screen, "tag list", &["Music", "alpha.txt"]);
    }

    screen.go(screen.home());
    screen.select(&["gamma.md"]);
    screen.key("delete");
    go(&mut screen, Location::Trash);
    check_menus(&mut screen, "trash", &["gamma.md"]);

    screen.go(screen.home());
    screen.key("ctrl+f");
    screen.write("letter");
    screen.wait("the result", |app| app.pane().len() == 1);
    screen.select(&["letter.txt"]);
    screen.command(Command::Menu);
    check_menu(&mut screen, "search results");

    let home = screen.home();
    path_menu(&mut screen, &home);
    check_menu(&mut screen, "path bar");
    for item in [
        SidebarItem::Place(Location::Path(home.clone())),
        SidebarItem::Place(Location::Recent),
        SidebarItem::Place(Location::Trash),
        SidebarItem::Bookmark(Bookmark::for_path(&home)),
        SidebarItem::Folder(home),
        SidebarItem::Tag("red".into()),
    ] {
        let place = format!("{item:?}");
        menu_for(&mut screen, item);
        check_menu(&mut screen, &place);
    }
}

#[test]
fn the_main_menu_pastes_into_the_open_folder() {
    let mut screen = Screen::new();
    screen.select(&["Music"]);
    screen.click_id(ids::main_menu());
    assert_eq!(enabled(&screen, "Paste"), Some(false));
    screen.key("escape");
    holds(&screen, &["Documents/letter.txt"], false);
    screen.select(&["Music"]);
    screen.click_id(ids::main_menu());
    assert_eq!(enabled(&screen, "Paste"), Some(true));
    screen.click("Paste");
    assert!(screen.path("letter.txt").exists());
    assert!(!screen.path("Music/letter.txt").exists());

    let documents = screen.path("Documents");
    lock(&documents);
    screen.go(&documents);
    screen.click_id(ids::main_menu());
    let locked = enabled(&screen, "Paste");
    screen.key("escape");
    unlock(&documents);
    assert_eq!(locked, Some(false));
    go(&mut screen, Location::Recent);
    screen.click_id(ids::main_menu());
    assert_eq!(enabled(&screen, "Paste"), Some(false));
}

#[test]
fn files_in_recent_are_tagged_and_their_tag_list_can_change_them() {
    let mut screen = Screen::new();
    if !tag(&screen, "gamma.md") {
        return;
    }
    for name in ["alpha.txt", "Documents/letter.txt"] {
        let path = screen.path(name);
        places::add_recent(&screen.app.env.recent_file, &path, "text/plain").unwrap();
    }
    go(&mut screen, Location::Recent);
    screen.select(&["alpha.txt", "letter.txt"]);
    screen.menu_on("alpha.txt");
    screen.choose("Red");
    assert_eq!(screen.toasts(), [""; 0]);
    assert_eq!(screen.names().len(), 2);

    go(&mut screen, Location::Tag("red".into()));
    let mut names = screen.names();
    names.sort();
    assert_eq!(names, ["alpha.txt", "gamma.md", "letter.txt"]);
    screen.menu_on("letter.txt");
    assert_eq!(enabled(&screen, "Remove from recent"), None);
    assert_eq!(enabled(&screen, "Rename…"), Some(true));
    screen.choose("Rename…");
    screen.write("moved");
    screen.key("enter");
    assert!(screen.path("Documents/moved.txt").exists());
    assert!(screen.names().contains(&"moved.txt".to_string()));
    holds(&screen, &["alpha.txt"], true);
    screen.menu_on_background();
    assert_eq!(enabled(&screen, "Paste"), Some(false));
    screen.key("escape");
    screen.select(&["moved.txt"]);
    screen.key("delete");
    assert!(!screen.names().contains(&"moved.txt".to_string()));
    screen.key("ctrl+z");
    assert!(screen.names().contains(&"moved.txt".to_string()));
    go(&mut screen, Location::Recent);
    assert!(screen.names().contains(&"alpha.txt".to_string()));
}

#[test]
fn photos_get_their_date_in_recent_too() {
    let mut screen = Screen::with(plain(), |home| {
        for (name, year) in [("one/a.jpg", 2021), ("two/b.jpg", 2022)] {
            let taken = format!("{year}:02:03 04:05:06");
            write(home.join(name), "");
            dated(home.join(name), photo(Some((ORIGINAL, &taken))));
        }
    });
    for name in ["one/a.jpg", "two/b.jpg"] {
        let path = screen.path(name);
        places::add_recent(&screen.app.env.recent_file, &path, "image/jpeg").unwrap();
    }
    go(&mut screen, Location::Recent);
    screen.select(&["a.jpg", "b.jpg"]);
    screen.key("f2");
    pick(&mut screen, "Find and replace", 5, 7);
    pick(&mut screen, "Last change", 3, 4);
    let mut names = new_names(&screen);
    names.sort();
    assert_eq!(names, ["a 2021-02-03.jpg", "b 2022-02-03.jpg"]);
    screen.click("Rename");
    let mut shown = screen.names();
    shown.sort();
    assert_eq!(shown, names);
    screen.key("ctrl+z");
    let mut shown = screen.names();
    shown.sort();
    assert_eq!(shown, ["a.jpg", "b.jpg"]);
}

#[test]
fn the_default_file_browser_does_not_open_folders_with_itself() {
    let mut screen = desktop(true);
    screen.send(Message::Dialog(DialogMessage::UseAsDefault));
    screen.send(Message::Dialog(DialogMessage::Close));
    let known = screen.app.apps.default_for("inode/directory").unwrap();
    assert_eq!(known.id, "zestfiles.desktop");
    screen.menu_on("Music");
    assert_eq!(
        labels_in(&screen, "Open with"),
        ["Dolphin", "Other application…"]
    );
    screen.choose("Other application…");
    match screen.app.dialogs.last() {
        Some(Dialog::OpenWith(open)) => {
            assert_eq!(open.selected.as_deref(), Some("dolphin.desktop"));
        }
        other => panic!("{other:?}"),
    }
    assert!(!screen.shows("Zestfiles"));
}

#[test]
fn text_is_pasted_beside_the_tags_of_a_folder() {
    let mut screen = Screen::with(plain(), sample);
    if !tag(&screen, "Music") {
        return;
    }
    *screen.app.env.clipboard.lock().unwrap() = Some(Contents::Text("words".into()));
    go(&mut screen, Location::Tag("red".into()));
    screen.menu_on("Music");
    assert_eq!(enabled(&screen, "Paste into folder"), Some(true));
    screen.choose("Paste into folder");
    assert!(screen.path("Music/Pasted text.txt").exists());
}

fn finish(screen: &mut Screen) {
    screen.wait("the jobs", |app| app.jobs.is_empty());
}

fn nested(home: &Path) {
    sample(home);
    bundle(home, "inner.zip", None);
    let tree = home.parent().unwrap().join("outer");
    fs::create_dir(&tree).unwrap();
    fs::rename(home.join("inner.zip"), tree.join("inner.zip")).unwrap();
    pack(&[tree], &home.join("bundle.zip"), Format::Zip, None);
}

fn packed(files: &[(&str, &str)]) -> Screen {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        let tree = home.parent().unwrap().join("tree");
        let mut sources: Vec<PathBuf> = Vec::new();
        for (name, text) in files {
            write(tree.join(name), text);
            sources.push(tree.join(name));
        }
        pack(&sources, &home.join("bundle.zip"), Format::Zip, None);
    });
    screen.open_file("bundle.zip");
    screen
}

#[test]
fn menus_of_archives_have_no_doubled_entries() {
    let mut screen = Screen::with(plain(), nested);
    check_menus(&mut screen, "folder", &["bundle.zip"]);
    let bundle = screen.path("bundle.zip");
    places::add_recent(&screen.app.env.recent_file, &bundle, "application/zip").unwrap();
    go(&mut screen, Location::Recent);
    check_menus(&mut screen, "Recent", &["bundle.zip"]);
    if tag(&screen, "bundle.zip") {
        go(&mut screen, Location::Tag("red".into()));
        check_menus(&mut screen, "tag list", &["bundle.zip"]);
        screen.open_file("bundle.zip");
        assert_eq!(screen.names(), ["outer"]);
    }
    screen.go(screen.home());
    screen.key("ctrl+f");
    screen.write("bundle");
    screen.wait("the result", |app| app.pane().len() == 1);
    screen.select(&["bundle.zip"]);
    screen.command(Command::Menu);
    check_menu(&mut screen, "search results");
    screen.command(Command::Menu);
    screen.choose("Browse");
    assert_eq!(screen.names(), ["outer"]);
    go(&mut screen, Location::Recent);
    screen.open_file("bundle.zip");
    check_menus(&mut screen, "archive", &["outer"]);
    screen.open_file("outer");
    screen.open_file("inner.zip");
    check_menus(&mut screen, "nested archive", &["docs", "top.txt"]);
    for folder in [
        screen.home(),
        bundle.clone(),
        bundle.join("outer/inner.zip"),
        bundle.join("outer/inner.zip/docs"),
    ] {
        path_menu(&mut screen, &folder);
        check_menu(&mut screen, &folder.to_string_lossy());
    }
}

#[test]
fn many_files_of_an_archive_are_opened_after_a_question() {
    let names: Vec<String> = (10..22).map(|number| format!("{number}.txt")).collect();
    let files: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), "x")).collect();
    let mut screen = packed(&files);
    programs(&mut screen, &[EDITOR]);
    screen.key("ctrl+a");
    screen.key("enter");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Confirm(Confirm::Open(_)))
    ));
    screen.key("escape");
    assert!(opened(&screen).is_empty() && screen.app.jobs.is_empty());
    screen.key("enter");
    screen.click("Open all");
    finish(&mut screen);
    let copies = opened(&screen);
    assert_eq!(copies.len(), 12);
    let cache = screen.app.env.archives.folder().to_path_buf();
    assert!(copies.iter().all(|copy| copy.starts_with(&cache)));

    let single = (
        "single.desktop",
        "Name=Single\nExec=sh %f\nMimeType=text/plain;\n",
    );
    programs(&mut screen, &[single]);
    screen.command(Command::Menu);
    screen.choose("Single");
    assert!(screen.shows("The program is started more than once."));
    screen.click("Open all");
    finish(&mut screen);
    assert!(screen.did(|effect| matches!(
        effect,
        Effect::OpenWith(app, paths, _)
            if app.name == "Single" && paths.len() == 12 && paths[0].starts_with(&cache)
    )));
}

#[test]
fn a_launcher_in_an_archive_is_not_run_without_a_question() {
    let launcher = "[Desktop Entry]\nType=Application\nName=Tool\nExec=sh -c 'exit 0'\n";
    let mut screen = packed(&[("tool.desktop", launcher), ("top.txt", "top")]);
    screen.app.config.behaviour.executables = Executables::Run;
    assert!(screen.shows("tool.desktop"));
    screen.open_file("tool.desktop");
    finish(&mut screen);
    let ran = |screen: &Screen| {
        screen.did(|effect| matches!(effect, Effect::Errand(Errand::RunLauncher(..))))
    };
    match screen.app.dialogs.last() {
        Some(Dialog::Launcher(question)) => {
            let copy = &question.path;
            assert!(copy.starts_with(screen.app.env.archives.folder()));
        }
        other => panic!("{other:?}"),
    }
    assert!(opened(&screen).is_empty() && !ran(&screen));
    screen.click("Run");
    assert!(ran(&screen));

    screen.key("ctrl+a");
    screen.key("enter");
    finish(&mut screen);
    assert!(screen.app.dialogs.is_empty());
    let types: Vec<String> = screen
        .performed
        .iter()
        .filter_map(|effect| match effect {
            Effect::Open(files, ..) => Some(files.iter().map(|(_, mime)| mime.clone())),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(types, ["text/plain", "text/plain"]);
}

#[test]
fn items_of_an_archive_are_copied_to_the_last_targets() {
    let mut screen = browsing(plain());
    let (music, pictures) = (screen.path("Music"), screen.path("Pictures"));
    lock(&pictures);
    screen.app.session.remember_target(pictures.clone());
    screen.app.session.remember_target(music.clone());
    screen.menu_on("docs");
    assert_eq!(
        labels_in(&screen, "Copy to"),
        ["Music", "Pictures", "Copy to other pane", "Copy to…"]
    );
    assert_eq!(enabled(&screen, "Move to"), None);
    assert_eq!(enabled(&screen, "Paste into folder"), None);
    let locked = enabled(&screen, "Pictures");
    unlock(&pictures);
    assert_eq!(locked, Some(false));
    screen.choose("Music");
    finish(&mut screen);
    assert_eq!(fs::read(music.join("docs/one.txt")).unwrap(), b"one");
    assert!(at(&screen, ""));
    screen.key("ctrl+z");
    finish(&mut screen);
    assert!(!music.join("docs").exists());
    screen.app.session.targets.clear();
    screen.menu_on("top.txt");
    screen.choose("Extract to…");
    screen.click("Pictures");
    screen.click("Copy here");
    finish(&mut screen);
    assert!(pictures.join("top.txt").exists());
    assert_eq!(screen.app.session.targets, [pictures]);
}

#[test]
fn the_main_menu_of_an_archive_extracts_everything() {
    let mut screen = browsing(plain());
    screen.select(&["top.txt"]);
    screen.click_id(ids::main_menu());
    for label in ["New folder", "New file", "Paste", "Add bookmark"] {
        assert_eq!(enabled(&screen, label), None, "{label}");
    }
    assert_eq!(enabled(&screen, "Open terminal here"), Some(true));
    screen.choose("Extract all to “bundle/”");
    finish(&mut screen);
    assert!(screen.path("bundle/docs/deep/two.txt").exists());
    assert!(screen.path("bundle/top.txt").exists());
    let docs = screen.path("bundle.zip/docs");
    go(&mut screen, Location::Path(docs));
    screen.open_file("deep");
    screen.select(&["two.txt"]);
    screen.click_id(ids::main_menu());
    screen.choose("Properties");
    match screen.app.dialogs.last() {
        Some(Dialog::Properties(shown)) => {
            assert_eq!(shown.entries[0].path, screen.path("bundle.zip"));
        }
        other => panic!("{other:?}"),
    }
    screen.key("escape");
    assert_eq!(screen.selected(), ["two.txt"]);
}

#[test]
fn the_path_bar_does_not_change_an_archive() {
    let mut screen = browsing(plain());
    let bundle = screen.path("bundle.zip");
    holds(&screen, &["alpha.txt"], false);
    screen.open_file("docs");
    let changes = [
        "New folder…",
        "Paste into folder",
        "Rename folder…",
        "Move to trash",
    ];
    for (folder, properties) in [(bundle.clone(), Some(true)), (bundle.join("docs"), None)] {
        path_menu(&mut screen, &folder);
        for label in changes {
            assert_eq!(enabled(&screen, label), None, "{label}");
        }
        assert_eq!(enabled(&screen, "Properties"), properties);
        assert_eq!(enabled(&screen, "Open in new tab"), Some(true));
    }
    let home = screen.home();
    path_menu(&mut screen, &home);
    assert_eq!(enabled(&screen, "Paste into folder"), Some(true));
    path_menu(&mut screen, &bundle);
    screen.choose("Properties");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Properties(shown)) if shown.entries[0].path == bundle
    ));
    screen.key("escape");
    screen.select(&["deep"]);
    screen.app.toasts.clear();
    screen.command(Command::PasteInto);
    assert_eq!(
        screen.toasts(),
        ["Archives are read-only here. Extract the items to change them"]
    );
}

#[test]
fn a_shown_archive_follows_its_folder() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        fs::create_dir(home.join("box")).unwrap();
        bundle(home, "box/bundle.zip", None);
    });
    screen.go(screen.path("box"));
    screen.open_file("bundle.zip");
    screen.open_file("docs");
    assert_eq!(screen.names(), ["deep", "one.txt"]);
    let folder = screen.path("box");
    path_menu(&mut screen, &folder);
    screen.choose("Rename folder…");
    screen.write("case");
    screen.key("enter");
    let place = |screen: &Screen, name: &str| Some((screen.path(name), PathBuf::from("docs")));
    assert_eq!(inside(&screen), place(&screen, "case/bundle.zip"));
    assert_eq!(screen.names(), ["deep", "one.txt"]);
    screen.command(Command::Undo);
    assert_eq!(inside(&screen), place(&screen, "box/bundle.zip"));

    screen.key("f3");
    screen.go(&folder);
    screen.select(&["bundle.zip"]);
    screen.key("f2");
    screen.write("other");
    screen.key("enter");
    let shown = |screen: &Screen| screen.app.tab().other().unwrap().location().clone();
    let docs = |file: PathBuf| Location::Archive {
        file,
        inside: "docs".into(),
    };
    assert_eq!(shown(&screen), docs(screen.path("box/other.zip")));
    screen.select(&["other.zip"]);
    screen.key("delete");
    finish(&mut screen);
    assert_eq!(shown(&screen), Location::Path(folder));
}

#[test]
fn copies_from_an_archive_are_pasted_when_they_are_ready() {
    let mut screen = browsing(plain());
    let music = screen.path("Music");
    screen.select(&["top.txt"]);
    screen.app.handle(Message::Command(Command::Copy));
    let copying = screen.app.take_effects();
    screen
        .app
        .handle(Message::Folder(FolderMessage::Paste(music.clone())));
    assert_eq!(
        screen.toasts(),
        ["The copied items are still being extracted"]
    );
    let early = screen.app.take_effects();
    assert!(
        !early
            .iter()
            .any(|effect| matches!(effect, Effect::Errand(Errand::Paste { .. })))
    );
    for effect in copying {
        screen.runtime.run(effect);
    }
    finish(&mut screen);
    let home = screen.home();
    screen.go(&home);
    screen.menu_on("Music");
    screen.choose("Paste into folder");
    finish(&mut screen);
    assert_eq!(fs::read(music.join("top.txt")).unwrap(), b"top");
    screen.go(&music);
    fs::remove_file(music.join("top.txt")).unwrap();
    screen.command(Command::PasteLink);
    assert!(
        screen
            .toasts()
            .contains(&"Items copied from an archive cannot be linked. Paste them instead".into()),
        "{:?}",
        screen.toasts()
    );
    assert!(fs::symlink_metadata(music.join("top.txt")).is_err());
}

#[test]
fn an_archive_in_the_trash_is_not_extracted_there() {
    let mut config = plain();
    config.behaviour.archives = Archives::Extract;
    let mut screen = Screen::with(config, files);
    screen.select(&["bundle.zip"]);
    screen.key("delete");
    finish(&mut screen);
    go(&mut screen, Location::Trash);
    screen.open_file("bundle.zip");
    assert!(inside(&screen).is_some() && screen.app.jobs.is_empty());
    assert_eq!(screen.names(), ["docs", "top.txt"]);
    screen.app.toasts.clear();
    screen.menu_on_background();
    assert_eq!(enabled(&screen, "Extract all here"), Some(false));
    assert_eq!(enabled(&screen, "Extract all to…"), Some(true));
    screen.key("escape");
    screen.menu_on("top.txt");
    assert_eq!(enabled(&screen, "Extract here"), Some(false));
    screen.key("escape");
    for selected in [&["top.txt"][..], &[]] {
        screen.select(selected);
        screen.key("ctrl+e");
        match screen.app.dialogs.last() {
            Some(Dialog::Choose(choose)) => assert_eq!(choose.folder, screen.home()),
            other => panic!("{other:?}"),
        }
        screen.key("escape");
    }
    assert!(screen.app.jobs.is_empty());
}

#[test]
fn an_archive_in_a_read_only_folder_is_browsed_instead_of_extracted() {
    let mut config = plain();
    config.behaviour.archives = Archives::Extract;
    let mut screen = Screen::with(config, |home| {
        files(home);
        fs::create_dir(home.join("Locked")).unwrap();
        fs::copy(home.join("bundle.zip"), home.join("Locked/locked.zip")).unwrap();
        lock(&home.join("Locked"));
    });
    let folder = screen.path("Locked");
    go(&mut screen, Location::Path(folder.clone()));
    if !screen.app.pane().writable {
        screen.open_file("locked.zip");
        assert!(inside(&screen).is_some());
        assert_eq!(screen.names(), ["docs", "top.txt"]);
        assert!(screen.app.jobs.is_empty() && screen.app.dialogs.is_empty());
        assert!(screen.toasts().is_empty(), "{:?}", screen.toasts());
        screen.key("alt+up");
        screen.open_file("locked.zip");
    }
    unlock(&folder);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
}

#[test]
fn archives_in_recent_are_extracted_in_their_own_folder() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        for folder in ["open", "shut"] {
            fs::create_dir(home.join(folder)).unwrap();
            bundle(home, &format!("{folder}/{folder}.zip"), None);
        }
    });
    let shut = screen.path("shut");
    lock(&shut);
    for name in ["open/open.zip", "shut/shut.zip"] {
        let path = screen.path(name);
        places::add_recent(&screen.app.env.recent_file, &path, "application/zip").unwrap();
    }
    go(&mut screen, Location::Recent);
    screen.menu_on("shut.zip");
    let shown = ["Browse", "Extract here", "Extract to “shut/”", "Compress…"]
        .map(|label| enabled(&screen, label));
    let elsewhere = enabled(&screen, "Extract to…");
    screen.key("escape");
    screen.open_file("shut.zip");
    let listed = screen.names();
    screen.menu_on("top.txt");
    let within = enabled(&screen, "Extract here");
    screen.key("escape");
    unlock(&shut);
    assert_eq!(shown, [Some(true), Some(false), Some(false), Some(false)]);
    assert_eq!(elsewhere, Some(true));
    assert_eq!(listed, ["docs", "top.txt"]);
    assert_eq!(within, Some(false));
    go(&mut screen, Location::Recent);
    screen.menu_on("open.zip");
    screen.choose("Extract to “open/”");
    finish(&mut screen);
    assert!(screen.path("open/open/top.txt").exists());
}

#[test]
fn a_nested_archive_leads_up_to_the_archive_around_it() {
    let mut screen = Screen::with(plain(), nested);
    screen.open_file("bundle.zip");
    screen.open_file("outer");
    screen.open_file("inner.zip");
    assert_eq!(screen.names(), ["docs", "top.txt"]);
    let outer = Location::Archive {
        file: screen.path("bundle.zip"),
        inside: "outer".into(),
    };
    assert_eq!(screen.app.tool(Command::Up).behind, Some(outer));
    screen.click_id(ids::main_menu());
    assert_eq!(enabled(&screen, "Extract all here"), Some(false));
    assert_eq!(enabled(&screen, "Extract all to…"), Some(true));
    assert_eq!(enabled(&screen, "Properties"), Some(false));
}

#[test]
fn a_folder_in_an_archive_is_not_opened_with_a_program() {
    let mut screen = browsing(plain());
    programs(&mut screen, &[EDITOR]);
    screen.menu_on("docs");
    assert_eq!(enabled(&screen, "Open with"), None);
    screen.key("escape");
    screen.command(Command::OpenWith);
    assert_eq!(
        screen.toasts(),
        ["Extract the folder to open it with another program"]
    );
    assert!(screen.app.jobs.is_empty() && screen.app.dialogs.is_empty());
    screen.select(&["docs", "top.txt"]);
    screen.command(Command::OpenWith);
    finish(&mut screen);
    match screen.app.dialogs.last() {
        Some(Dialog::OpenWith(open)) => {
            assert_eq!(open.paths.len(), 1);
            assert!(open.paths[0].ends_with("top.txt"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn panes_follow_folders_that_swap_their_names() {
    let mut screen = Screen::new();
    let [music, pictures, aside] = ["Music", "Pictures", ".aside"].map(|name| screen.path(name));
    screen.go(&music);
    screen.key("f3");
    screen.go(&pictures);
    let moves = [(&music, &aside), (&pictures, &music), (&aside, &pictures)];
    let changes = moves.map(|(from, to)| {
        fs::rename(from, to).unwrap();
        Change::Moved {
            from: from.clone(),
            to: to.clone(),
        }
    });
    screen.send(Message::Loaded(Loaded::BulkRenamed(Ok(changes.to_vec()))));
    let shown = |screen: &Screen| {
        let panes = &screen.app.tab().panes;
        let shown: Vec<Location> = panes.iter().map(|pane| pane.location().clone()).collect();
        let passed = panes
            .iter()
            .flat_map(|pane| pane.history.past())
            .any(|location| *location == Location::Path(aside.clone()));
        assert!(!passed, "the name in between is in the history");
        shown
    };
    let [first, second] = [&music, &pictures].map(|path| Location::Path(path.clone()));
    assert_eq!(shown(&screen), [second.clone(), first.clone()]);
    screen.command(Command::Undo);
    finish(&mut screen);
    assert_eq!(shown(&screen), [first, second]);
}

#[test]
fn opened_folders_are_checked_like_the_folder_of_the_tab() {
    let mut screen = Screen::with(details(), folders);
    let one = screen.path("one");
    lock(&one);
    toggle(&mut screen, "one");
    toggle(&mut screen, "two");
    let states = |screen: &mut Screen, names: &[&str]| {
        screen.select(names);
        screen.command(Command::Menu);
        let rename = if names.len() == 1 {
            "Rename…"
        } else {
            "Rename all…"
        };
        let states = ["Cut", "Move to trash", "Duplicate", rename, "Copy"]
            .map(|label| enabled(screen, label));
        check_menu(screen, &format!("{names:?} in the details view"));
        states
    };
    let on = Some(true);
    let off = Some(false);
    assert_eq!(states(&mut screen, &["a.txt"]), [off, off, off, off, on]);
    assert_eq!(states(&mut screen, &["b.txt"]), [on; 5]);
    assert_eq!(states(&mut screen, &["one"]), [on; 5]);
    let both = states(&mut screen, &["one", "a.txt"]);
    assert_eq!(both, [on, on, on, off, on]);
    screen.select(&["a.txt"]);
    screen.key("delete");
    assert!(one.join("a.txt").exists());
    assert_eq!(screen.toasts(), [format!("{} is read-only", one.display())]);
    unlock(&one);
}

#[test]
fn a_folder_and_a_file_inside_are_tagged_together() {
    let mut screen = Screen::with(details(), folders);
    if tags::change(&screen.path("last.txt"), &tags::Change::Add("Red".into())).is_err() {
        return;
    }
    toggle(&mut screen, "one");
    let tagged = |screen: &Screen, name: &str| {
        let shown = screen.app.pane().tags.contains_key(&screen.path(name));
        assert_eq!(shown, !tags::read(&screen.path(name)).is_empty(), "{name}");
        shown
    };
    screen.select(&["one", "a.txt"]);
    screen.send(Message::ToggleTag("Red".into()));
    assert!(tagged(&screen, "one") && tagged(&screen, "one/a.txt"));
    assert!(!tagged(&screen, "one/z.txt"));
    screen.key("f5");
    assert!(tagged(&screen, "one") && tagged(&screen, "one/a.txt"));
    screen.select(&["one", "a.txt"]);
    screen.send(Message::ToggleTag("Red".into()));
    assert!(!tagged(&screen, "one") && !tagged(&screen, "one/a.txt"));
}

#[test]
fn launchers_in_opened_folders_show_their_name() {
    let mut screen = Screen::with(details(), |home| {
        write(home.join("menu/paint.desktop"), LAUNCHER);
        write(home.join("menu/deep/paint.desktop"), LAUNCHER);
    });
    toggle(&mut screen, "menu");
    assert!(screen.shows("Paint") && !screen.shows("paint.desktop"));
    screen.select(&["paint.desktop"]);
    screen.key("enter");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Launcher(_))
    ));
}

#[test]
fn opened_folders_stay_open_however_a_folder_is_renamed() {
    let mut screen = deep();
    let shown = |screen: &Screen, folder: &str| {
        let mut expected = listed(&DEEP);
        expected.push((0, "last.txt".into()));
        expected[0].1 = folder.into();
        let mut rows = rows(screen);
        let start = rows.iter().position(|(_, name)| name == folder).unwrap();
        let block: Vec<_> = rows.drain(start..start + 6).collect();
        assert_eq!(block, expected[..6]);
        assert_eq!(rows, expected[6..]);
    };
    let one = screen.path("one");
    path_menu(&mut screen, &one);
    screen.choose("Rename folder…");
    screen.write("zebra");
    screen.key("enter");
    shown(&screen, "zebra");
    screen.command(Command::Undo);
    shown(&screen, "one");
    screen.command(Command::Redo);
    shown(&screen, "zebra");
    let deep = screen.path("zebra/deep");
    path_menu(&mut screen, &deep);
    screen.choose("Rename folder…");
    screen.write("below");
    screen.key("enter");
    assert!(screen.app.pane().is_open(&screen.path("zebra/below")));
    assert_eq!(rows(&screen).len(), 9);
}

#[test]
fn levels_stay_when_the_folder_of_the_tab_is_renamed() {
    let mut screen = Screen::with(details(), |home| folders(&home.join("work")));
    screen.go(screen.path("work"));
    screen.send(Message::Pane(
        screen.app.pane().id,
        PaneMessage::ToggleFolder(screen.path("work/one")),
    ));
    let before = rows(&screen);
    assert_eq!(before.len(), 7);
    let work = screen.path("work");
    path_menu(&mut screen, &work);
    screen.choose("Rename folder…");
    screen.write("play");
    screen.key("enter");
    let play = screen.path("play");
    assert_eq!(screen.app.pane().folder(), Some(play.as_path()));
    assert_eq!(rows(&screen), before);
    write(play.join("one/new.txt"), "new");
    screen.wait("the new file", |app| app.pane().len() == 8);
}

#[test]
fn an_archive_in_an_opened_folder_is_extracted_beside_it() {
    let mut screen = Screen::with(details(), |home| {
        files(home);
        fs::create_dir_all(home.join("store")).unwrap();
        fs::rename(home.join("bundle.zip"), home.join("store/bundle.zip")).unwrap();
    });
    toggle(&mut screen, "store");
    screen.menu_on("bundle.zip");
    screen.choose("Extract to “bundle/”");
    finish(&mut screen);
    let target = screen.path("store/bundle");
    assert!(target.join("top.txt").is_file());
    assert_eq!(screen.selected(), ["bundle"]);
    let place = rows(&screen);
    assert!(place.contains(&(1, "bundle".into())), "{place:?}");
    screen.command(Command::Undo);
    assert!(!target.exists());
    assert_eq!(rows(&screen), {
        let mut expected = place;
        expected.retain(|(_, name)| name != "bundle");
        expected
    });
}

#[test]
fn files_are_pasted_into_an_opened_folder() {
    let mut screen = deep();
    holds(&screen, &["file.txt"], false);
    screen.menu_on("deep");
    screen.choose("Paste into folder");
    finish(&mut screen);
    assert!(screen.path("one/deep/file.txt").is_file());
    assert_eq!(rows(&screen)[2], (2, "file.txt".to_string()));
    let one = screen.path("one");
    path_menu(&mut screen, &one);
    screen.choose("New folder…");
    screen.write("added");
    screen.key("enter");
    assert!(rows(&screen).contains(&(1, "added".into())));
    path_menu(&mut screen, &one);
    screen.choose("Move to trash");
    assert_eq!(screen.names(), ["two", "file.txt", "last.txt"]);
    assert_eq!(screen.toasts(), ["1 item moved to trash"]);
    screen.command(Command::Undo);
    assert!(screen.path("one/added").is_dir());
}

fn sized(sizes: FolderSizes) -> Config {
    let mut config = with_columns(&[Column::Size, Column::Dimensions]);
    config.view.folder_sizes = sizes;
    config
}

#[test]
fn folders_in_an_archive_are_counted_and_measured_from_its_list() {
    let mut screen = browsing(sized(FolderSizes::Items));
    assert_eq!(on_row(&mut screen, "docs")[1], "3 items");
    let id = screen.app.pane().id;
    let arrow = ids::arrow(id, &screen.path("bundle.zip/docs"));
    assert!(!screen.is_shown(&arrow));
    screen
        .app
        .change_config(|config| config.view.folder_sizes = FolderSizes::Size);
    screen.send(Message::Nothing);
    assert_eq!(on_row(&mut screen, "docs")[1], "12 B");
    let extra = screen.folder.path().join("extra");
    write(extra.join("docs/large.txt"), vec![b'x'; 5000]);
    let target = screen.folder.path().join("new.zip");
    pack(&[extra.join("docs")], &target, Format::Zip, None);
    fs::rename(&target, screen.path("bundle.zip")).unwrap();
    let docs = screen.path("bundle.zip/docs");
    screen.wait("the new size", |app| {
        app.pane().known.size(&docs) == Some(5000)
    });
    screen
        .app
        .change_config(|config| config.view.folder_sizes = FolderSizes::Off);
    screen.send(Message::Nothing);
    assert_eq!(on_row(&mut screen, "docs").len(), 1);
}

#[test]
fn pictures_in_an_archive_are_not_read_from_the_disk() {
    let mut screen = Screen::with(sized(FolderSizes::Items), |home| {
        let tree = home.parent().unwrap().join("tree");
        fs::create_dir_all(tree.join("album")).unwrap();
        for name in ["album/a.png", "b.png"] {
            image::RgbaImage::new(40, 30).save(tree.join(name)).unwrap();
        }
        pack(
            &[tree.join("album"), tree.join("b.png")],
            &home.join("pictures.zip"),
            Format::Zip,
            None,
        );
        image::RgbaImage::new(40, 30)
            .save(home.join("c.png"))
            .unwrap();
    });
    assert_eq!(asked_media(&screen), ["c.png"]);
    screen.performed.clear();
    screen.open_file("pictures.zip");
    assert_eq!(screen.names(), ["album", "b.png"]);
    screen.key("ctrl+1");
    assert!(asked_media(&screen).is_empty());
    assert!(asked_inside(&screen).is_empty());
    assert!(screen.toasts().is_empty());
}

#[test]
fn an_archive_that_left_the_trash_says_so() {
    let mut config = plain();
    config.behaviour.archives = Archives::Browse;
    let mut screen = Screen::with(config, files);
    screen.select(&["bundle.zip"]);
    screen.key("delete");
    go(&mut screen, Location::Trash);
    screen.open_file("bundle.zip");
    assert_eq!(screen.names(), ["docs", "top.txt"]);
    let info = screen.folder.path().join("trash/info/bundle.zip.trashinfo");
    let old = fs::read_to_string(&info)
        .unwrap()
        .lines()
        .map(|line| {
            if line.starts_with("DeletionDate=") {
                "DeletionDate=2001-02-03T04:05:06\n".to_string()
            } else {
                format!("{line}\n")
            }
        })
        .collect::<String>();
    fs::write(&info, old).unwrap();
    screen
        .app
        .change_config(|config| config.behaviour.trash_days = 30);
    screen.send(Message::Nothing);
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Confirm(Confirm::OldTrash { items: 1, days: 30 }))
    ));
    screen.click("Remove");
    screen.wait("the empty tab", |app| {
        matches!(app.pane().status, Status::Failed(_))
    });
    assert!(screen.shows_part("bundle.zip: no such file or folder"));
}

#[test]
fn menus_of_columns_have_no_doubled_entries() {
    let mut screen = Screen::with(details(), files);
    let id = screen.app.pane().id;
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    for (place, location) in [
        ("folder", Location::Path(screen.home())),
        ("trash", Location::Trash),
        (
            "archive",
            Location::Archive {
                file: screen.path("bundle.zip"),
                inside: PathBuf::new(),
            },
        ),
    ] {
        go(&mut screen, location);
        screen.app.toasts.clear();
        let header = screen.bounds(ids::column(id, Column::Name));
        screen.click_at(header.center(), Button::Right);
        check_menu(&mut screen, &format!("{place}, columns"));
        screen.menu_on_background();
        let sorts = labels_in(&screen, "Sort by");
        assert_eq!(sorts.contains(&"Deleted".to_string()), place == "trash");
        check_menu(&mut screen, &format!("{place}, background in columns"));
    }
}

fn levels(screen: &Screen) -> Vec<(usize, String)> {
    let mut rows = rows(screen);
    rows.retain(|(depth, name)| *depth > 0 || name != "last.txt");
    rows
}

#[test]
fn tab_renames_from_an_opened_folder_into_its_contents() {
    let mut screen = deep();
    screen.select(&["one"]);
    screen.key("f2");
    screen.write("uno");
    screen.key("tab");
    assert_eq!(renamed(&screen).as_deref(), Some("deep"));
    let mut expected = listed(&DEEP);
    expected[0].1 = "uno".into();
    assert_eq!(levels(&screen), expected);
    screen.write("zeta");
    screen.key("tab");
    assert_eq!(renamed(&screen).as_deref(), Some("x.txt"));
    expected[1].1 = "zeta".into();
    assert_eq!(levels(&screen), expected);
    screen.write("z");
    screen.key("tab");
    expected[2].1 = "z.txt".into();
    screen.command(Command::Reload);
    assert_eq!(renamed(&screen).as_deref(), Some("y.txt"));
    assert_eq!(levels(&screen), expected);
    let home = screen.home();
    assert!(home.join("uno/zeta/z.txt").is_file());
    assert!(screen.toasts().is_empty(), "{:?}", screen.toasts());
    screen.key("shift+tab");
    screen.key("shift+tab");
    assert_eq!(renamed(&screen).as_deref(), Some("zeta"));
    screen.key("escape");
    assert_eq!(
        rows(&screen),
        listed(&[
            (0, "two"),
            (0, "uno"),
            (1, "zeta"),
            (2, "y.txt"),
            (2, "z.txt"),
            (1, "a.txt"),
            (1, "z.txt"),
            (0, "file.txt"),
            (0, "last.txt"),
        ])
    );
    for _ in 0..3 {
        screen.command(Command::Undo);
    }
    assert!(home.join("one/deep/x.txt").is_file());
    expected = listed(&DEEP);
    assert_eq!(levels(&screen), expected);
}

#[test]
fn new_files_go_to_the_end_of_their_folder_while_renaming() {
    let mut screen = deep();
    let id = screen.app.pane().id;
    screen.send(Message::Pane(id, PaneMessage::GroupBy(GroupKey::Type)));
    screen.select(&["x.txt"]);
    screen.key("f2");
    screen.write("w");
    screen.key("tab");
    assert_eq!(renamed(&screen).as_deref(), Some("y.txt"));
    let before = rows(&screen);
    write(screen.path("one/deep/a new.txt"), "new");
    write(screen.path("a new folder/inside.txt"), "new");
    screen.wait("the new items", |app| app.pane().len() == 11);
    let mut expected = before;
    let end = expected.iter().position(|(_, name)| name == "y.txt");
    expected.insert(end.unwrap() + 1, (2, "a new.txt".into()));
    expected.push((0, "a new folder".into()));
    assert_eq!(rows(&screen), expected);
    assert_eq!(renamed(&screen).as_deref(), Some("y.txt"));
    let groups = &screen.app.pane().arrangement.groups;
    assert_eq!(groups.first().unwrap().range.start, 0);
    assert_eq!(groups.last().unwrap().range.end, 11);
    assert!(
        groups
            .windows(2)
            .all(|pair| pair[0].range.end == pair[1].range.start)
    );
    screen.key("escape");
    let sorted = rows(&screen);
    let at = sorted.iter().position(|(_, name)| name == "a new.txt");
    assert_eq!(sorted[at.unwrap() - 1], (1, "deep".into()));
    assert_eq!(sorted[at.unwrap() + 1], (2, "w.txt".into()));
}

#[test]
fn renaming_with_tab_stops_at_a_read_only_folder() {
    let mut screen = Screen::with(details(), folders);
    let one = screen.path("one");
    lock(&one);
    toggle(&mut screen, "one");
    screen.select(&["one"]);
    screen.key("f2");
    screen.write("uno");
    screen.key("tab");
    assert_eq!(renamed(&screen), None);
    let uno = screen.path("uno");
    assert!(uno.is_dir());
    assert_eq!(screen.selected(), ["deep"]);
    assert_eq!(rows(&screen)[1], (0, "uno".into()));
    assert!(
        screen
            .toasts()
            .iter()
            .any(|text| text.contains("read-only")),
        "{:?}",
        screen.toasts()
    );
    unlock(&uno);
}

#[test]
fn the_cursor_passes_the_levels_without_opening_them() {
    let mut screen = Screen::with(details(), folders);
    screen.select(&["one"]);
    screen.key("ctrl+down");
    screen.key("ctrl+right");
    assert_eq!(rows(&screen).len(), 4);
    assert_eq!(screen.selected(), ["one"]);
    screen.key("ctrl+home");
    screen.key("right");
    assert_eq!(rows(&screen).len(), 7);
    screen.key("ctrl+down");
    screen.key("ctrl+space");
    assert_eq!(screen.selected(), ["one", "deep"]);
    screen.key("ctrl+down");
    screen.key("left");
    assert_eq!(screen.selected(), ["one"]);
    screen.key("left");
    assert_eq!(rows(&screen).len(), 4);
}

#[test]
fn removing_old_items_needs_a_button_and_not_only_enter() {
    let mut screen = cleaned(30, 0);
    assert_eq!(asks(&screen), Some((2, 30)));
    let kept = in_trash(&screen);
    screen.key("enter");
    assert_eq!(asks(&screen), Some((2, 30)));
    assert_eq!(in_trash(&screen), kept);
    assert_eq!(round(&mut screen, "tab"), ["Cancel", "Turn off", "Remove"]);
    screen.key("escape");
    assert_eq!(asks(&screen), None);

    let mut screen = cleaned(30, 0);
    reach(&mut screen, "Remove");
    screen.key("enter");
    assert_eq!(asks(&screen), None);
    assert_eq!(in_trash(&screen).len(), kept.len() - 2);
}

#[test]
fn a_tag_is_edited_and_opened_by_key() {
    let mut screen = Screen::new();
    enter(&mut screen, Part::Sidebar);
    walk(&mut screen, "down", "Green");
    screen.key("f2");
    let form = |screen: &Screen| match screen.app.dialogs.last() {
        Some(Dialog::Tag(TagDialog::Edit(form))) => (form.name.clone(), form.colour.clone()),
        other => panic!("{other:?}"),
    };
    assert_eq!(form(&screen).0, "Green");
    reach_id(&mut screen, swatch_id(Colour::NAMED[0]));
    let first = stop(&mut screen).unwrap();
    screen.key("right");
    assert!(stop(&mut screen).unwrap().x > first.x);
    screen.key("space");
    assert_eq!(form(&screen).1, Colour::NAMED[1].to_string());
    reach(&mut screen, "Save");
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    let tag = screen
        .app
        .config
        .tags
        .iter()
        .find(|tag| tag.name == "green");
    assert_eq!(tag.unwrap().colour, Colour::NAMED[1]);

    enter(&mut screen, Part::Sidebar);
    walk(&mut screen, "down", "Green");
    screen.key("menu");
    check_menu(&mut screen, "tag with the ring");
    walk(&mut screen, "down", "Green");
    screen.key("enter");
    assert_eq!(*screen.app.pane().location(), Location::Tag("green".into()));
}

#[test]
fn the_questions_before_opening_are_answered_by_key() {
    let mut screen = Screen::with(plain(), |home| {
        write(home.join("paint.desktop"), LAUNCHER);
        std::os::unix::fs::symlink("nowhere", home.join("lost")).unwrap();
    });
    screen.select(&["paint.desktop"]);
    screen.key("enter");
    assert_eq!(round(&mut screen, "tab"), ["Cancel", "Open as text", "Run"]);
    reach(&mut screen, "Cancel");
    screen.key("space");
    assert!(screen.app.dialogs.is_empty());
    screen.select(&["lost"]);
    screen.key("enter");
    assert_eq!(round(&mut screen, "tab"), ["Cancel", "Move link to trash"]);
    reach(&mut screen, "Move link to trash");
    screen.key("enter");
    assert!(screen.path("lost").symlink_metadata().is_err());
    let recent = screen.path("paint.desktop");
    places::add_recent(&screen.app.env.recent_file, &recent, "text/plain").unwrap();
    screen.command(Command::ClearRecent);
    assert_eq!(round(&mut screen, "tab"), ["Cancel", "Clear list"]);
    reach(&mut screen, "Clear list");
    screen.key("enter");
    assert!(
        places::read_recent(&screen.app.env.recent_file, 10)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn folders_of_the_tree_and_the_path_are_renamed_by_key() {
    let mut config = details();
    config.interface.tree = true;
    config.interface.sections = vec![Section::Places];
    let mut screen = Screen::with(config, folders);
    toggle(&mut screen, "one");
    toggle(&mut screen, "one/deep");
    enter(&mut screen, Part::Sidebar);
    if !screen.app.sidebar.tree_open.contains(&screen.home()) {
        screen.key("right");
    }
    walk(&mut screen, "down", "one");
    screen.key("f2");
    assert!(screen.shows("Rename folder"));
    screen.write("uno");
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.app.pane().is_open(&screen.path("uno/deep")));

    screen.go(screen.path("uno/deep"));
    enter(&mut screen, Part::Path);
    screen.key("left");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("uno"));
    screen.key("f2");
    screen.write("one");
    screen.key("enter");
    assert_eq!(shown_folder(&screen), screen.path("one/deep"));
    enter(&mut screen, Part::Path);
    screen.key("home");
    screen.key("f2");
    assert!(screen.app.dialogs.is_empty());
}

#[test]
fn the_path_and_the_tabs_of_an_archive_are_used_by_key() {
    let mut screen = browsing(plain());
    screen.open_file("docs");
    assert!(at(&screen, "docs"));
    enter(&mut screen, Part::Path);
    assert_eq!(stop_text(&mut screen).as_deref(), Some("docs"));
    for _ in 0..2 {
        screen.key("f2");
        assert!(screen.app.dialogs.is_empty());
        screen.key("menu");
        check_menu(&mut screen, "part of an archive in the path bar");
        walk(&mut screen, "left", "bundle.zip");
    }
    screen.key("ctrl+enter");
    assert_eq!(screen.app.tabs.len(), 2);
    assert!(at(&screen, ""));
    screen.key("alt+1");
    assert!(at(&screen, "docs"));
    screen.key("ctrl+shift+pagedown");
    assert_eq!(screen.app.active, 1);
    assert!(at(&screen, "docs"));
    enter(&mut screen, Part::Path);
    screen.key("left");
    screen.key("enter");
    assert!(at(&screen, ""));
    assert_eq!(stop(&mut screen), None);
    screen.key("delete");
    assert_eq!(screen.toasts().len(), 1);
    enter(&mut screen, Part::Sidebar);
    screen.app.toasts.clear();
    screen.key("delete");
    assert!(screen.toasts().is_empty());
}

#[test]
fn the_drive_of_an_archive_is_ejected_by_key() {
    let mut screen = Screen::with(plain(), |home| {
        files(home);
        fs::create_dir_all(home.join("stick")).unwrap();
        fs::rename(home.join("bundle.zip"), home.join("stick/bundle.zip")).unwrap();
    });
    let stick = screen.path("stick");
    screen.send(Message::Loaded(Loaded::Devices(vec![(
        drive("stick", Some(stick.clone()), true),
        None,
    )])));
    screen.go(&stick);
    screen.open_file("bundle.zip");
    assert!(inside(&screen).is_some());
    screen.key("ctrl+m");
    assert!(
        screen.did(|effect| matches!(effect, Effect::Eject(device) if device.label == "stick"))
    );
}

#[test]
fn the_choices_of_a_search_are_reached_by_key() {
    let mut screen = Screen::new();
    screen.key("ctrl+f");
    reach(&mut screen, "Contents");
    screen.key("space");
    let query = |screen: &Screen| screen.app.pane().search.as_ref().unwrap().query.clone();
    assert!(query(&screen).contents);
    screen.key("right");
    let subfolders = query(&screen).recursive;
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Subfolders"));
    screen.key("enter");
    assert_eq!(query(&screen).recursive, !subfolders);
}

#[test]
fn a_new_name_that_is_listed_before_the_answer_keeps_the_field_and_the_levels() {
    let mut screen = deep();
    screen.select(&["one"]);
    screen.key("f2");
    for new in ["uno", "low"] {
        screen.app.tabs[0].panes[0].rename.as_mut().unwrap().text = new.into();
        screen.app.handle(Message::Key {
            key: Key::Named(Named::Tab),
            modified: Key::Named(Named::Tab),
            modifiers: Modifiers::empty(),
            text: None,
            held: false,
        });
    }
    assert_eq!(renamed(&screen).as_deref(), Some("x.txt"));
    let before = rows(&screen);
    let (id, generation) = (screen.app.pane().id, screen.app.pane().generation);
    let home = screen.home();
    let mut entries = entry::list(&home, &Control::default()).unwrap();
    let early = entries.iter_mut().find(|entry| entry.name == "one");
    let early = early.unwrap();
    (early.name, early.path) = ("uno".into(), screen.path("uno"));
    let listing = Listing {
        entries,
        trashed: Vec::new(),
        usage: None,
        writable: true,
        snapshots: false,
    };
    let gone = PaneMessage::Branched {
        generation,
        folder: home.join("one/deep"),
        result: Err(None),
    };
    for message in [PaneMessage::Listed(generation, Ok(Box::new(listing))), gone] {
        screen.app.handle(Message::Pane(id, message));
        assert_eq!(renamed(&screen).as_deref(), Some("x.txt"));
        assert_eq!(rows(&screen), before);
    }
    screen.send(Message::Nothing);
    assert_eq!(renamed(&screen).as_deref(), Some("x.txt"));
    assert!(screen.path("uno/low/x.txt").is_file() && screen.toasts().is_empty());
    let mut expected = listed(&DEEP);
    for (row, name) in [(0, "uno"), (1, "low")] {
        expected[row].1 = name.into();
    }
    assert_eq!(levels(&screen), expected);
}

fn say_gone(screen: &mut Screen, folder: &str) {
    let gone = PaneMessage::Branched {
        generation: screen.app.pane().generation,
        folder: screen.path(folder),
        result: Err(None),
    };
    let id = screen.app.pane().id;
    screen.app.handle(Message::Pane(id, gone));
}

#[test]
fn levels_stay_when_undo_moves_a_folder_before_its_answer_comes() {
    let mut screen = deep();
    let before = levels(&screen);
    screen.select(&["one"]);
    screen.key("f2");
    screen.write("uno");
    screen.key("enter");
    let renamed = levels(&screen);
    assert_ne!(renamed, before);
    screen.app.handle(Message::Command(Command::Undo));
    say_gone(&mut screen, "uno");
    assert_eq!(levels(&screen), renamed);
    screen.send(Message::Nothing);
    assert_eq!(levels(&screen), before);
    screen.app.handle(Message::Command(Command::Redo));
    say_gone(&mut screen, "one");
    screen.send(Message::Nothing);
    assert_eq!(levels(&screen), renamed);
    say_gone(&mut screen, "uno");
    assert_eq!(rows(&screen).len(), 4);
}

#[test]
fn a_folder_that_is_gone_is_closed_after_the_answer_to_a_rename() {
    let mut screen = deep();
    screen.select(&["file.txt"]);
    screen.key("f2");
    screen.app.tabs[0].panes[0].rename.as_mut().unwrap().text = "one".into();
    screen.app.finish_rename(screen.app.pane().id);
    fs::remove_dir_all(screen.path("one/deep")).unwrap();
    say_gone(&mut screen, "one/deep");
    assert!(rows(&screen).contains(&(2, "x.txt".into())));
    screen.send(Message::Nothing);
    screen.wait("the folder to go", |app| {
        !app.pane().order().iter().any(|path| path.ends_with("deep"))
    });
    assert!(screen.toasts()[0].ends_with("one already exists"));
    assert!(!screen.app.pane().is_open(&screen.path("one/deep")));
}

#[test]
fn a_folder_and_its_contents_are_renamed_faster_than_the_answers_come() {
    let mut screen = deep();
    screen.select(&["one"]);
    screen.key("f2");
    for (old, new) in [("one", "uno"), ("deep", "low"), ("x.txt", "z.txt")] {
        assert_eq!(renamed(&screen).as_deref(), Some(old));
        let tab = &mut screen.app.tabs[0];
        tab.panes[0].rename.as_mut().unwrap().text = new.into();
        screen.app.handle(Message::Key {
            key: Key::Named(Named::Tab),
            modified: Key::Named(Named::Tab),
            modifiers: Modifiers::empty(),
            text: None,
            held: false,
        });
    }
    screen.send(Message::Nothing);
    assert!(screen.path("uno/low/z.txt").is_file());
    assert!(screen.toasts().is_empty(), "{:?}", screen.toasts());
    assert_eq!(renamed(&screen).as_deref(), Some("y.txt"));
    let mut expected = listed(&DEEP);
    for (row, name) in [(0, "uno"), (1, "low"), (2, "z.txt")] {
        expected[row].1 = name.into();
    }
    assert_eq!(levels(&screen), expected);
}

#[test]
fn listed_files_of_other_folders_are_renamed_with_tab() {
    let files = ["alpha.txt", "Documents/letter.txt", "beta.txt"];
    let mut screen = Screen::new();
    let mut places = vec![Location::Recent];
    if files.iter().filter(|name| tag(&screen, name)).count() == files.len() {
        places.push(Location::Tag("red".into()));
    }
    for (age, name) in (0..).zip(files) {
        let path = screen.path(name);
        let time = SystemTime::now() - Duration::from_secs(60 * age);
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(time).unwrap();
        places::add_recent(&screen.app.env.recent_file, &path, "text/plain").unwrap();
    }
    for (round, location) in places.into_iter().enumerate() {
        go(&mut screen, location.clone());
        let mut expected = screen.names();
        assert_eq!(expected.len(), 3, "{location:?}");
        screen.key("home");
        screen.key("f2");
        for index in 0..3 {
            let old = expected[index].clone();
            assert_eq!(renamed(&screen), Some(old), "{location:?}");
            let name = format!("{} {round}.txt", ["z", "m", "a"][index]);
            screen.key("ctrl+a");
            screen.write(&name);
            screen.key("tab");
            expected[index] = name;
            if index < 2 {
                assert_eq!(screen.names(), expected, "{location:?}");
            }
        }
        assert_eq!(renamed(&screen), None);
        if round > 0 {
            expected.sort();
        }
        assert_eq!(screen.names(), expected, "{location:?}");
        assert!(screen.toasts().is_empty(), "{:?}", screen.toasts());
        for name in &expected {
            let found = [screen.path(name), screen.path("Documents").join(name)];
            assert!(found.iter().any(|path| path.is_file()), "{name}");
        }
    }
}

#[test]
fn passwords_of_archives_are_given_by_key() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.command(Command::Compress);
    reach_id(&mut screen, ids::dialog_secret());
    screen.write("sesame");
    screen.key("tab");
    screen.key("tab");
    let repeat = screen.bounds(ids::dialog_repeat());
    assert!(repeat.contains(stop(&mut screen).unwrap().center()));
    screen.write("sesame");
    reach(&mut screen, "Compress");
    screen.key("space");
    screen.wait("the archive", |app| app.jobs.is_empty());
    assert!(screen.app.dialogs.is_empty());

    screen.open_file("alpha.zip");
    screen.open_file("alpha.txt");
    assert_eq!(round(&mut screen, "tab"), ["", "Cancel", "Password"]);
    screen.send(Message::Dialog(DialogMessage::Close));
    screen.open_file("alpha.txt");
    screen.write("sesame");
    reach(&mut screen, "Extract");
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(opened(&screen).len(), 1);
}

fn checked(screen: &mut Screen) {
    screen.wait("the results", |app| {
        app.tabs
            .iter()
            .flat_map(|tab| &tab.panes)
            .filter_map(|pane| pane.search.as_ref())
            .all(|search| !search.running && !search.checking)
    });
}

fn saved_item(screen: &Screen) -> SidebarItem {
    SidebarItem::Search(Box::new(screen.app.sidebar.searches[0].clone()))
}

fn is_grey(screen: &Screen, label: &str) -> bool {
    enabled(screen, label) == Some(false)
}

#[test]
fn menus_of_searches_have_no_doubled_entries() {
    let mut screen = searched(machine, "report");
    for (scope, name) in [(0, "report.md"), (1, "report.md"), (2, "annual report.txt")] {
        choose_scope(&mut screen, scope);
        checked(&mut screen);
        check_menus(&mut screen, &format!("search {scope}"), &[name]);
        screen.menu_on_background();
        assert_eq!(enabled(&screen, "Save this search"), Some(true));
        assert!(is_grey(&screen, "New folder"));
        screen.key("escape");
    }
    save_as(&mut screen, "Reports");
    let item = saved_item(&screen);
    menu_for(&mut screen, item);
    check_menu(&mut screen, "saved search");
    screen.key("escape");
    screen.menu_on_background();
    assert_eq!(enabled(&screen, "Save this search"), None);
    screen.key("escape");
    go(&mut screen, Location::Recent);
    let back = screen.bounds(ids::tool(Command::Back));
    screen.click_at(back.center(), Button::Right);
    check_menu(&mut screen, "visited places");
}

#[test]
fn a_saved_search_goes_back_to_an_archive() {
    let mut screen = browsing(plain());
    write(screen.path("Documents/top.md"), "");
    screen.go(screen.home());
    screen.key("ctrl+f");
    screen.write("top");
    let id = screen.app.pane().id;
    assert_eq!(
        screen.app.pane().search.as_ref().unwrap().scope,
        Scope::Folder
    );
    choose_scope(&mut screen, 1);
    save_as(&mut screen, "Tops");
    screen.click_id(ids::close_search(id));
    screen.open_file("bundle.zip");
    screen.open_file("docs");
    screen.click("Tops");
    checked(&mut screen);
    assert_eq!(found(&screen), ["top.md"]);
    screen.menu_on("top.md");
    assert_eq!(enabled(&screen, "Move to trash"), Some(true));
    screen.key("escape");
    screen.click_id(ids::close_search(id));
    assert!(at(&screen, "docs"));
    assert_eq!(screen.names(), ["deep", "one.txt"]);

    screen.key("ctrl+f");
    assert!(screen.app.pane().search.is_none() && screen.app.pane().filter.is_some());
    screen.write("one");
    assert_eq!(screen.names(), ["one.txt"]);
    let back = screen.bounds(ids::tool(Command::Back));
    screen.click_at(back.center(), Button::Right);
    let menu = screen.app.menu.as_ref().expect("the visited places");
    let labels: Vec<&str> = menu.entries.iter().map(MenuEntry::label).collect();
    assert_eq!(labels, ["bundle.zip", "Home", "bundle.zip", "Home"]);
    screen.key("down");
    screen.key("enter");
    assert!(at(&screen, ""));
}

#[test]
fn results_from_elsewhere_are_changed_where_they_are() {
    let mut screen = Screen::with(plain(), |home| {
        for name in [
            "shut/found.txt",
            "open/found one.txt",
            "open/deep/found two.txt",
        ] {
            write(home.join(name), name);
        }
    });
    let shut = screen.path("shut");
    lock(&shut);
    screen.go(&shut);
    screen.key("ctrl+f");
    screen.write("found");
    choose_scope(&mut screen, 1);
    checked(&mut screen);
    screen.menu_on("found.txt");
    let locked = ["Move to trash", "Rename…", "Compress…", "Create link"]
        .map(|label| (label, is_grey(&screen, label)));
    screen.key("escape");
    screen.menu_on("found one.txt");
    let open = ["Move to trash", "Rename…", "Compress…", "Create link"]
        .map(|label| (label, is_grey(&screen, label)));
    screen.key("escape");
    unlock(&shut);
    assert_eq!(locked.map(|(_, grey)| grey), [true; 4], "{locked:?}");
    assert_eq!(open.map(|(_, grey)| grey), [false; 4], "{open:?}");

    screen.select(&["found one.txt", "found two.txt"]);
    screen.command(Command::Menu);
    assert!(is_grey(&screen, "New folder with selection"));
    screen.key("escape");
    screen.select(&["found two.txt"]);
    screen.command(Command::OpenTerminal);
    let deep = screen.path("open/deep");
    assert!(screen.did(|effect| matches!(effect, Effect::Terminal(folder, _) if *folder == deep)));
    screen.command(Command::Compress);
    screen.key("enter");
    finish(&mut screen);
    checked(&mut screen);
    assert!(screen.path("open/deep/found two.zip").exists());
    assert!(screen.names().contains(&"found two.zip".to_string()));

    holds(&screen, &["open/found one.txt"], false);
    screen.command(Command::SelectNone);
    for command in [Command::Paste, Command::NewFolder] {
        screen.app.toasts.clear();
        screen.command(command);
        assert_eq!(
            screen.toasts(),
            ["Files cannot be added here"],
            "{command:?}"
        );
        assert!(screen.app.dialogs.is_empty());
    }
    assert!(!screen.path("shut/found one.txt").exists());
}

#[test]
fn results_wait_for_the_end_of_renaming() {
    let mut screen = Screen::with(plain(), |home| {
        for name in ["old 1.txt", "old 2.desktop", "three/old 3.txt"] {
            write(home.join(name), LAUNCHER);
        }
    });
    let tagged = tag(&screen, "old 1.txt");
    screen.key("ctrl+f");
    screen.write("old");
    checked(&mut screen);
    screen.key("down");
    let order = screen.names();
    assert_eq!(order, ["old 1.txt", "old 2.desktop", "old 3.txt"]);
    screen.key("f2");
    screen.write("first old");
    screen.key("tab");
    screen.write("second");
    screen.key("tab");
    write(screen.path("old 4.txt"), "");
    let changed = Loaded::Changed(vec![screen.path("old 4.txt")]);
    screen.send(Message::Loaded(changed));
    assert_eq!(
        screen.names(),
        ["first old.txt", "second.desktop", "old 3.txt"]
    );
    assert_eq!(renamed(&screen).as_deref(), Some("old 3.txt"));
    screen.key("escape");
    checked(&mut screen);
    assert_eq!(found(&screen), ["first old.txt", "old 3.txt", "old 4.txt"]);
    assert_eq!(screen.selected(), ["old 3.txt"]);
    let first = screen.path("first old.txt");
    assert_eq!(screen.app.pane().tags.contains_key(&first), tagged);
    screen.command(Command::Undo);
    checked(&mut screen);
    assert!(screen.names().contains(&"old 2.desktop".to_string()));
    let launcher = screen.path("old 2.desktop");
    assert!(screen.app.launchers.contains_key(&launcher));
}

fn rename_folder(screen: &mut Screen, folder: &Path, name: &str) {
    screen.send(Message::Folder(FolderMessage::Rename(folder.to_path_buf())));
    screen.write(name);
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
}

#[test]
fn results_stay_when_the_folder_behind_them_changes() {
    let mut screen = Screen::with(details(), folders);
    write(screen.path("one/deep/more z.txt"), "");
    screen.go(screen.path("one/deep"));
    screen.key("ctrl+f");
    screen.write("z");
    choose_scope(&mut screen, 1);
    checked(&mut screen);
    assert_eq!(found(&screen), ["more z.txt", "z.txt"]);
    screen.select(&["z.txt"]);
    let one = screen.path("one");
    rename_folder(&mut screen, &one, "uno");
    checked(&mut screen);
    assert_eq!(found(&screen), ["more z.txt", "z.txt"]);
    assert_eq!(
        screen.app.pane().selected_paths(),
        [screen.path("uno/z.txt")]
    );
    assert_eq!(shown_folder(&screen), screen.path("uno/deep"));

    choose_scope(&mut screen, 0);
    checked(&mut screen);
    assert_eq!(screen.names(), ["more z.txt"]);
    let uno = screen.path("uno");
    rename_folder(&mut screen, &uno, "one");
    checked(&mut screen);
    assert_eq!(screen.app.pane().folder(), Some(&*screen.path("one/deep")));
    assert_eq!(screen.names(), ["more z.txt"]);
    let shown = &screen.app.pane().entry(0).unwrap().path;
    assert_eq!(*shown, screen.path("one/deep/more z.txt"));

    choose_scope(&mut screen, 1);
    checked(&mut screen);
    let deep = screen.path("one/deep");
    screen.send(Message::Folder(FolderMessage::Trash(deep)));
    finish(&mut screen);
    checked(&mut screen);
    assert_eq!(screen.names(), ["z.txt"]);
    assert_eq!(shown_folder(&screen), screen.path("one"));
    let id = screen.app.pane().id;
    screen.click_id(ids::close_search(id));
    assert_eq!(found(&screen), ["a.txt", "z.txt"]);
    assert_eq!(screen.app.pane().status, Status::Ready);
}

#[test]
fn results_stay_when_the_drive_behind_them_is_ejected() {
    let mut screen = Screen::with(plain(), |home| {
        write(home.join("stick/report.txt"), "");
        write(home.join("Documents/report.md"), "");
    });
    let stick = screen.path("stick");
    screen.go(&stick);
    screen.key("ctrl+f");
    screen.write("report");
    choose_scope(&mut screen, 1);
    checked(&mut screen);
    let device = Box::new(drive("stick", Some(stick), true));
    screen.send(Message::Sidebar(SidebarMessage::Eject(device.clone())));
    assert_eq!(found(&screen), ["report.md", "report.txt"]);
    assert_eq!(shown_folder(&screen), screen.home());
    choose_scope(&mut screen, 0);
    screen.go(screen.path("stick"));
    screen.send(Message::Sidebar(SidebarMessage::Eject(device)));
    assert!(screen.app.pane().search.is_none());
    assert_eq!(shown_folder(&screen), screen.home());
}

#[test]
fn a_saved_search_is_used_by_key() {
    let mut screen = searched(machine, "report");
    save_as(&mut screen, "Reports");
    screen.key("escape");
    screen.key("escape");
    let trip = screen.path("Pictures/trip");
    write(trip.join("photo.txt"), "");
    screen.go(&trip);
    enter(&mut screen, Part::Sidebar);
    walk(&mut screen, "down", "Reports");
    screen.key("menu");
    check_menu(&mut screen, "saved search with the ring");
    walk(&mut screen, "down", "Reports");
    screen.key("f2");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::SearchName { .. })
    ));
    screen.write("Papers");
    assert_eq!(round(&mut screen, "tab"), ["Cancel", "Rename", "Papers"]);
    reach(&mut screen, "Rename");
    screen.key("space");
    assert!(screen.app.dialogs.is_empty());
    enter(&mut screen, Part::Sidebar);
    walk(&mut screen, "down", "Papers");
    screen.key("delete");
    assert!(screen.toasts().is_empty());
    screen.key("ctrl+enter");
    checked(&mut screen);
    assert_eq!(screen.app.tabs.len(), 2);
    assert_eq!(found(&screen), ["report.md"]);
    screen.key("alt+1");
    assert_eq!(shown_folder(&screen), trip);
    enter(&mut screen, Part::Sidebar);
    walk(&mut screen, "down", "Papers");
    screen.key("enter");
    checked(&mut screen);
    assert_eq!(found(&screen), ["report.md"]);
    assert_eq!(stop(&mut screen), None);
    screen.key("down");
    screen.key("menu");
    assert_eq!(enabled(&screen, "Show in folder"), Some(true));
}

#[test]
fn a_search_is_saved_by_key() {
    let mut screen = searched(machine, "report");
    let button = ids::save_search(screen.app.pane().id);
    reach_id(&mut screen, button);
    screen.key("space");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::SaveSearch(_))
    ));
    assert_eq!(round(&mut screen, "tab"), ["Cancel", "Save", "report"]);
    reach(&mut screen, "Save");
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(screen.app.sidebar.searches.len(), 1);
    let field = ids::search(screen.app.pane().id);
    assert!(screen.has_focus(&field));
}

#[test]
fn the_place_of_a_search_is_changed_by_key() {
    let mut screen = searched(machine, "report");
    let id = screen.app.pane().id;
    let scope = |screen: &Screen| screen.app.pane().search.as_ref().unwrap().scope;
    reach_id(&mut screen, ids::scope(id));
    for wanted in [Scope::Home, Scope::Everywhere] {
        screen.key("down");
        assert_eq!(scope(&screen), wanted);
        let list = screen.bounds(ids::scope(id));
        assert!(list.contains(stop(&mut screen).unwrap().center()));
    }
    checked(&mut screen);
    assert_eq!(found(&screen).len(), 3);
    reach_id(&mut screen, ids::search(id));
    screen.key("down");
    assert_eq!(screen.selected().len(), 1);
    choose_scope(&mut screen, 0);
    assert!(screen.has_focus(&ids::search(id)));
}

#[test]
fn visited_places_are_listed_by_key() {
    let mut screen = browsing(plain());
    screen.open_file("docs");
    screen.go(screen.path("Music"));
    enter(&mut screen, Part::Toolbar);
    let back = screen.bounds(ids::tool(Command::Back));
    assert!(back.contains(stop(&mut screen).unwrap().center()));
    screen.key("menu");
    let menu = screen.app.menu.as_ref().expect("the visited places");
    let labels: Vec<&str> = menu.entries.iter().map(MenuEntry::label).collect();
    assert_eq!(labels, ["docs", "bundle.zip", "Home"]);
    assert!(menu.position.y >= back.y + back.height);
    screen.key("down");
    screen.key("down");
    screen.key("enter");
    assert!(screen.app.menu.is_none());
    assert!(at(&screen, ""));
    assert_eq!(screen.app.pane().history.future().len(), 2);
    screen.key("right");
    screen.key("menu");
    screen.key("escape");
    assert!(screen.app.menu.is_none());
    assert!(at(&screen, ""));
}

#[test]
fn levels_come_back_after_a_search_of_the_home_folder() {
    let mut screen = deep();
    let before = rows(&screen);
    screen.key("ctrl+f");
    screen.write("txt");
    choose_scope(&mut screen, 1);
    checked(&mut screen);
    assert!(rows(&screen).iter().all(|(depth, _)| *depth == 0));
    screen.command(Command::SelectNone);
    screen.select(&["x.txt"]);
    screen.key("f2");
    screen.write("w");
    screen.key("enter");
    checked(&mut screen);
    assert_eq!(screen.selected(), ["w.txt"]);
    let id = screen.app.pane().id;
    screen.click_id(ids::close_search(id));
    screen.wait("the levels", |app| app.pane().len() == before.len());
    let mut expected = before;
    expected[2].1 = "w.txt".into();
    assert_eq!(rows(&screen), expected);
}

fn open_all(config: Config, files: impl FnOnce(&Path)) -> Screen {
    let request = |_: &Path| Request {
        multiple: true,
        ..Request::default()
    };
    chooser::start(config, Session::default(), files, request)
}

fn seal(screen: &mut Screen) -> SidebarItem {
    screen.key("ctrl+f");
    screen.write("report");
    checked(screen);
    save_as(screen, "Reports");
    let id = screen.app.pane().id;
    screen.click_id(ids::close_search(id));
    saved_item(screen)
}

fn check_one_window(screen: &Screen, what: &str) {
    let app = &screen.app;
    assert_eq!((app.tabs.len(), app.tab().panes.len()), (1, 1), "{what}");
    assert!(
        !screen.did(|effect| matches!(effect, Effect::NewWindow(_))),
        "{what}"
    );
}

fn offers(entries: &[MenuEntry], unwanted: &[&str]) -> Vec<String> {
    entries
        .iter()
        .flat_map(|entry| match entry {
            MenuEntry::Submenu { entries, .. } => offers(entries, unwanted),
            entry if unwanted.contains(&entry.label()) => vec![entry.label().to_string()],
            _ => Vec::new(),
        })
        .collect()
}

const ELSEWHERE: [&str; 15] = [
    "Open in new tab",
    "Open in new window",
    "Open in other pane",
    "New tab",
    "New window",
    "Reopen closed tab",
    "Split view",
    "Copy to other pane",
    "Move to other pane",
    "New tag…",
    "Edit tag…",
    "Remove tag…",
    "Use as default view",
    "Preferences",
    "About Zestfiles",
];

#[test]
fn menus_of_the_file_chooser_have_no_doubled_entries() {
    let files = |home: &Path| {
        machine(home);
        bundle(home, "bundle.zip", None);
    };
    let mut screen = open_all(plain(), files);
    screen.app.config.interface.tree = true;
    let saved = seal(&mut screen);
    let home = screen.home();
    let path = screen.path("alpha.txt");
    places::add_recent(&screen.app.env.recent_file, &path, "text/plain").unwrap();
    let mut places = vec![
        (Location::Path(home.clone()), vec!["Music", "bundle.zip"]),
        (Location::Recent, vec!["alpha.txt"]),
        (
            Location::Archive {
                file: screen.path("bundle.zip"),
                inside: PathBuf::new(),
            },
            vec!["docs", "top.txt"],
        ),
    ];
    if tag(&screen, "alpha.txt") && tag(&screen, "Music") {
        places.push((Location::Tag("red".into()), vec!["Music", "alpha.txt"]));
    }
    for (place, names) in places {
        go(&mut screen, place.clone());
        check_menus(&mut screen, &format!("{place:?}"), &names);
        screen.menu_on(names[0]);
        let entries = screen.app.menu.take().unwrap().entries;
        assert_eq!(offers(&entries, &ELSEWHERE), [""; 0], "{place:?}");
        screen.click_id(ids::main_menu());
        let entries = screen.app.menu.take().unwrap().entries;
        assert_eq!(offers(&entries, &ELSEWHERE), [""; 0], "{place:?}");
    }
    screen.go(&home);
    screen.key("ctrl+f");
    screen.write("letter");
    checked(&mut screen);
    screen.select(&["letter.txt"]);
    screen.command(Command::Menu);
    check_menu(&mut screen, "results");
    path_menu(&mut screen, &home);
    check_menu(&mut screen, "path bar");
    for item in [
        saved,
        SidebarItem::Place(Location::Path(home.clone())),
        SidebarItem::Place(Location::Recent),
        SidebarItem::Bookmark(Bookmark::for_path(&home)),
        SidebarItem::Folder(home),
        SidebarItem::Tag("red".into()),
    ] {
        let place = format!("{item:?}");
        menu_for(&mut screen, item);
        let entries = screen.app.menu.as_ref().unwrap().entries.clone();
        assert_eq!(offers(&entries, &ELSEWHERE), [""; 0], "{place}");
        check_menu(&mut screen, &place);
    }
}

#[test]
fn the_file_chooser_stays_one_window() {
    let mut screen = open_all(plain(), machine);
    let saved = seal(&mut screen);
    let folder = SidebarItem::Folder(screen.path("Documents"));
    for open in [
        OpenIn::NewTab,
        OpenIn::NewWindow,
        OpenIn::OtherPane,
        OpenIn::Here,
    ] {
        for item in [&saved, &folder] {
            screen.go(screen.path("Music"));
            let message = SidebarMessage::Open(open, item.clone());
            screen.send(Message::Sidebar(message));
            checked(&mut screen);
            check_one_window(&screen, &format!("{open:?}"));
            assert!(
                screen.names().contains(&"report.md".to_string()),
                "{open:?}"
            );
        }
    }
    for item in [saved, folder] {
        screen.go(screen.path("Music"));
        screen.send(Message::Sidebar(SidebarMessage::OpenBehind(item)));
        checked(&mut screen);
        check_one_window(&screen, "middle click");
        assert!(screen.names().contains(&"report.md".to_string()));
    }
    let shown = shown_folder(&screen);
    for command in [
        Command::TabOne,
        Command::TabTwo,
        Command::TabNine,
        Command::MoveTabLeft,
        Command::MoveTabRight,
        Command::NewTab,
        Command::SplitView,
        Command::OtherPane,
        Command::Preferences,
        Command::Shortcuts,
        Command::About,
    ] {
        screen.command(command);
        check_one_window(&screen, command.title());
        assert!(screen.app.dialogs.is_empty(), "{command:?}");
        assert_eq!(shown_folder(&screen), shown, "{command:?}");
    }
    let up = screen.bounds(ids::tool(Command::Up));
    screen.click_at(up.center(), Button::Middle);
    check_one_window(&screen, "middle click on Up");
    assert_eq!(shown_folder(&screen), screen.home());
}

const SEALED: &str = "Items in an archive cannot be chosen. Extract them first";

#[test]
fn the_contents_of_an_archive_are_not_chosen() {
    let archive = |screen: &Screen| Location::Archive {
        file: screen.path("bundle.zip"),
        inside: PathBuf::new(),
    };
    let mut screen = open_all(plain(), files);
    let place = archive(&screen);
    go(&mut screen, place);
    assert_eq!(screen.names(), ["docs", "top.txt"]);
    screen.open_file("top.txt");
    assert_eq!(problem(&screen), Some(SEALED));
    assert!(!screen.exited && opened(&screen).is_empty());
    screen.menu_on("top.txt");
    assert_eq!(enabled(&screen, "Open"), None);
    assert_eq!(enabled(&screen, "Extract to…"), Some(true));
    screen.key("escape");
    screen.menu_on("docs");
    screen.choose("Open");
    assert!(at(&screen, "docs"));
    assert_eq!(problem(&screen), None);
    screen.go(screen.home());
    screen.open_file("bundle.zip");
    assert_eq!(chosen(&screen), [screen.path("bundle.zip")]);

    let mut screen = chooser::start(plain(), Session::default(), files, |_| saving("mine.txt"));
    let place = archive(&screen);
    go(&mut screen, place);
    screen.key("ctrl+enter");
    assert_eq!(problem(&screen), Some("Choose a folder to save in"));
    screen.key("tab");
    screen.key("alt+up");
    assert_eq!(screen.selected(), ["bundle.zip"]);
    assert_eq!(typed(&screen), "mine.txt");
    screen.key("alt+left");
    screen.click_file("top.txt");
    assert_eq!(typed(&screen), "top.txt");
    screen.go(screen.home());
    screen.key("ctrl+enter");
    assert_eq!(chosen(&screen), [screen.path("top.txt")]);

    for kind in [Mode::Folder, Mode::SaveFiles] {
        let mut screen = chooser::start(plain(), Session::default(), files, |_| Request {
            files: vec!["a.txt".into()],
            ..mode(kind)
        });
        let place = archive(&screen);
        go(&mut screen, place);
        assert_eq!(screen.names(), ["docs"]);
        assert!(!screen.app.can_accept(), "{kind:?}");
        screen.click_file("docs");
        screen.key("ctrl+enter");
        assert_eq!(problem(&screen), Some(SEALED), "{kind:?}");
        assert!(!screen.exited);
    }
}

#[test]
fn results_from_elsewhere_are_chosen_where_they_are() {
    let start = |request: Request| {
        let mut screen = chooser::start(plain(), Session::default(), machine, |home| Request {
            folder: Some(home.join("Documents")),
            ..request
        });
        screen.key("ctrl+f");
        screen.write("e");
        choose_scope(&mut screen, 1);
        checked(&mut screen);
        screen
    };
    let mut screen = start(saving("mine.txt"));
    screen.key("ctrl+enter");
    assert_eq!(problem(&screen), Some("Choose a folder to save in"));
    for name in ["beta.txt", "report.md"] {
        screen.click_file(name);
        let path = PathBuf::from(typed(&screen));
        assert!(path.is_absolute() && path.ends_with(name), "{path:?}");
    }
    screen.key("ctrl+enter");
    screen.click("Replace");
    assert_eq!(chosen(&screen), [screen.path("Documents/report.md")]);

    let mut screen = start(mode(Mode::Folder));
    assert_eq!(screen.names(), ["Documents", "Pictures"]);
    assert!(!screen.app.can_accept());
    screen.key("ctrl+enter");
    assert_eq!(problem(&screen), Some("Select a folder"));
    screen.click_file("Pictures");
    screen.key("ctrl+enter");
    assert_eq!(chosen(&screen), [screen.path("Pictures")]);

    let mut screen = start(Request {
        filters: types(),
        ..Request::default()
    });
    assert_eq!(
        found(&screen),
        ["Documents", "Pictures", "notes.md", "report.md"]
    );
    assert!(screen.shows_part("4 found"));
    choose_scope(&mut screen, 0);
    checked(&mut screen);
    assert_eq!(found(&screen), ["notes.md", "report.md"]);
    assert!(screen.shows_part("2 found"));
    screen.key("ctrl+a");
    screen.write("letter");
    checked(&mut screen);
    assert!(screen.shows("No files of this type here"));
}

#[test]
fn listed_files_of_other_folders_are_chosen() {
    for tagged in [false, true] {
        let mut screen = open_all(plain(), sample);
        let path = screen.path("Documents/letter.txt");
        let place = if tagged {
            if tags::change(&path, &tags::Change::Add("red".into())).is_err() {
                return;
            }
            Location::Tag("red".into())
        } else {
            places::add_recent(&screen.app.env.recent_file, &path, "text/plain").unwrap();
            Location::Recent
        };
        go(&mut screen, place);
        assert_eq!(screen.names(), ["letter.txt"]);
        screen.open_file("letter.txt");
        assert_eq!(chosen(&screen), [path]);
    }
}

#[test]
fn levels_follow_the_filter_of_the_file_chooser() {
    let request = |mode: Mode| {
        move |_: &Path| Request {
            mode,
            filters: types(),
            current: 2,
            ..Request::default()
        }
    };
    let tree = |home: &Path| {
        folders(home);
        write(home.join("one/deep/w.md"), "");
        write(home.join("one/b.md"), "");
    };
    let mut screen = chooser::start(details(), Session::default(), tree, request(Mode::Open));
    toggle(&mut screen, "one");
    toggle(&mut screen, "one/deep");
    screen.select(&["w.md"]);
    screen.key("shift+tab");
    walk(&mut screen, "shift+tab", "Everything");
    screen.key("home");
    let shown = [
        (0, "one"),
        (1, "deep"),
        (2, "w.md"),
        (1, "b.md"),
        (0, "two"),
    ];
    assert_eq!(rows(&screen), listed(&shown));
    assert_eq!(screen.selected(), ["w.md"]);
    screen.key("escape");
    screen.key("ctrl+enter");
    assert_eq!(chosen(&screen), [screen.path("one/deep/w.md")]);

    let mut screen = chooser::start(details(), Session::default(), tree, request(Mode::Save));
    toggle(&mut screen, "one");
    toggle(&mut screen, "one/deep");
    screen.click_file("x.txt");
    assert_eq!(typed(&screen), "one/deep/x.txt");
    screen.key("ctrl+enter");
    screen.click("Replace");
    assert_eq!(chosen(&screen), [screen.path("one/deep/x.txt")]);

    let mut screen = chooser::start(details(), Session::default(), tree, request(Mode::Folder));
    toggle(&mut screen, "one");
    assert_eq!(
        rows(&screen),
        listed(&[(0, "one"), (1, "deep"), (0, "two")])
    );
    screen.click_file("deep");
    screen.key("ctrl+enter");
    assert_eq!(chosen(&screen), [screen.path("one/deep")]);
}

#[test]
fn the_bar_of_the_file_chooser_is_used_by_key() {
    let request = || Request {
        filters: types(),
        current: 2,
        ..Request::default()
    };
    let mut screen = choosing(request());
    screen.select(&["alpha.txt"]);
    screen.key("tab");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Everything"));
    assert_eq!(round(&mut screen, "tab"), ["Cancel", "Open", "Everything"]);
    screen.key("escape");
    assert_eq!(stop(&mut screen), None);
    assert!(!screen.exited);
    screen.key("shift+tab");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Open"));
    screen.key("delete");
    assert!(screen.path("alpha.txt").exists());
    screen.key("enter");
    assert_eq!(chosen(&screen), [screen.path("alpha.txt")]);

    let mut screen = choosing(request());
    screen.select(&["beta.txt"]);
    enter(&mut screen, Part::Chooser);
    walk(&mut screen, "tab", "Cancel");
    screen.key("ctrl+enter");
    assert_eq!(chosen(&screen), [screen.path("beta.txt")]);

    let mut screen = choosing(request());
    screen.key("shift+f8");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Everything"));
    walk(&mut screen, "tab", "Cancel");
    screen.key("space");
    assert_eq!(answer(&screen), None);

    let mut screen = choosing(request());
    screen.key("shift+f8");
    screen.key("escape");
    assert!(!screen.exited);
    screen.key("escape");
    assert_eq!(answer(&screen), None);
}

#[test]
fn the_name_to_save_is_reached_by_key() {
    let mut screen = choosing(Request {
        filters: types(),
        ..saving("alpha.txt")
    });
    let name = ids::chooser("name");
    assert!(screen.has_focus(&name));
    screen.key("tab");
    assert_eq!(stop(&mut screen), None);
    screen.key("tab");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Notes"));
    walk(&mut screen, "tab", "Save");
    screen.key("tab");
    assert!(screen.has_focus(&name));
    screen.key("enter");
    let question = |screen: &Screen| {
        matches!(
            screen.app.dialogs.as_slice(),
            [Dialog::Confirm(Confirm::Overwrite(_))]
        )
    };
    assert!(question(&screen));
    screen.key("tab");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Cancel"));
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty() && !screen.exited);
    assert!(screen.has_focus(&name));
    screen.write("other");
    screen.key("enter");
    assert_eq!(chosen(&screen), [screen.path("other.txt")]);
}

#[test]
fn renaming_in_turn_keeps_the_name_to_save() {
    let mut screen = choosing(saving("mine.txt"));
    screen.click_file("alpha.txt");
    screen.key("shift+tab");
    screen.key("ctrl+a");
    screen.write("mine.txt");
    screen.key("tab");
    screen.key("f2");
    screen.write("old");
    screen.key("tab");
    assert_eq!(renamed(&screen).as_deref(), Some("beta.txt"));
    assert_eq!(typed(&screen), "mine.txt");
    screen.write("older");
    screen.key("enter");
    finish(&mut screen);
    assert!(screen.path("old.txt").exists() && screen.path("older.txt").exists());
    assert_eq!(typed(&screen), "mine.txt");

    let mut screen = choosing(saving("mine.txt"));
    screen.key("ctrl+f");
    screen.write("letter");
    checked(&mut screen);
    screen.click_file("letter.txt");
    assert_eq!(typed(&screen), "Documents/letter.txt");
    screen.key("shift+tab");
    screen.key("ctrl+a");
    screen.write("mine.txt");
    screen.key("tab");
    screen.key("f2");
    screen.write("new letter");
    screen.key("enter");
    finish(&mut screen);
    checked(&mut screen);
    assert_eq!(screen.names(), ["new letter.txt"]);
    assert_eq!(typed(&screen), "mine.txt");
}

#[test]
fn the_file_chooser_leaves_the_trash_and_the_settings_alone() {
    let mut config = plain();
    config.behaviour.trash_days = 1;
    config.interface.tree = true;
    let mut screen = open_all(config, sample);
    screen.send(Message::Focused(true));
    screen.send(Message::Focused(false));
    screen.later(Duration::from_secs(86400));
    screen.send(Message::Focused(true));
    assert!(!screen.did(|effect| matches!(effect, Effect::OldTrash { .. })));
    enter(&mut screen, Part::Sidebar);
    walk(&mut screen, "down", "Red");
    screen.key("f2");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Red"));
    screen.key("enter");
    assert_eq!(*screen.app.pane().location(), Location::Tag("red".into()));
    screen.app.config.tags = tags::Tags(Vec::new());
    screen.go(screen.home());
    assert!(!screen.shows("Tags") && !screen.shows("New tag"));
    screen.menu_on("alpha.txt");
    let entries = screen.app.menu.take().unwrap().entries;
    assert!(!entries.iter().any(|entry| entry.label() == "Tags"));
    screen.key("f9");
    screen.key("f7");
    screen.key("ctrl+3");
    screen.open_file("alpha.txt");
    assert_eq!(chosen(&screen), [screen.path("alpha.txt")]);
    let state = screen.app.env.session_file.parent().unwrap().to_path_buf();
    assert!(!screen.app.env.config_file.exists());
    assert!(!state.join("session.toml").exists() && state.join("chooser.toml").exists());
}

#[test]
fn chosen_files_are_not_opened() {
    let files = |home: &Path| {
        sample(home);
        write(home.join("tool.desktop"), LAUNCHER);
        std::os::unix::fs::symlink("gone", home.join("broken")).unwrap();
        for index in 0..30 {
            write(home.join(format!("many/{index}.txt")), "");
        }
    };
    let mut screen = open_all(plain(), files);
    screen.open_file("broken");
    assert!(problem(&screen).is_some_and(|text| text.contains("cannot be read")));
    assert!(screen.app.dialogs.is_empty() && !screen.exited);
    screen.open_file("tool.desktop");
    assert_eq!(chosen(&screen), [screen.path("tool.desktop")]);
    assert!(opened(&screen).is_empty() && screen.app.dialogs.is_empty());

    let mut screen = open_all(plain(), files);
    screen.go(screen.path("many"));
    screen.key("ctrl+a");
    screen.key("enter");
    assert_eq!(chosen(&screen).len(), 30);
    assert!(opened(&screen).is_empty() && screen.app.dialogs.is_empty());
}
