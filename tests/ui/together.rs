use crate::defaults::{ORIGINAL, dated, desktop, new_names, photo, pick};
use crate::paste::{enabled, go, holds, labels_in, lock, menu_for, path_menu, unlock};
use crate::support::{Screen, plain, sample, write};
use std::collections::HashSet;
use zestfiles::app::dialog::{Dialog, DialogMessage};
use zestfiles::app::ids;
use zestfiles::app::menu::MenuEntry;
use zestfiles::app::message::{Message, SidebarItem};
use zestfiles_core::clipboard::Contents;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::places::{self, Bookmark};
use zestfiles_core::tags::{self, Change};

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
    tags::change(&screen.path(name), &Change::Add("red".into())).is_ok()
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
