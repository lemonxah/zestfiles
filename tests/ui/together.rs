use crate::archives::{at, browsing, bundle, files, inside, opened, pack};
use crate::defaults::{ORIGINAL, dated, desktop, new_names, photo, pick};
use crate::paste::{
    EDITOR, enabled, go, holds, labels_in, lock, menu_for, path_menu, programs, unlock,
};
use crate::support::{Screen, plain, sample, write};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use zestfiles::app::dialog::{Confirm, Dialog, DialogMessage};
use zestfiles::app::effect::Effect;
use zestfiles::app::errands::Errand;
use zestfiles::app::folders::FolderMessage;
use zestfiles::app::ids;
use zestfiles::app::menu::MenuEntry;
use zestfiles::app::message::{Loaded, Message, SidebarItem};
use zestfiles_core::archive::Format;
use zestfiles_core::clipboard::Contents;
use zestfiles_core::config::{Archives, Executables};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::places::{self, Bookmark};
use zestfiles_core::tags;
use zestfiles_core::undo::Change;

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
