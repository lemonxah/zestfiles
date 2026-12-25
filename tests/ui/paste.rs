use crate::support::{Screen, plain, sample, write};
use iced::Point;
use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zestfiles::app::dialog::Dialog;
use zestfiles::app::effect::{Effect, JobSpec};
use zestfiles::app::errands::{Errand, Report};
use zestfiles::app::folders::FolderMessage;
use zestfiles::app::menu::{Menu, MenuEntry, MenuMessage};
use zestfiles::app::message::{Loaded, Message, SidebarItem, SidebarMessage};
use zestfiles_core::apps::Apps;
use zestfiles_core::clipboard::{Contents, Files, Offer};
use zestfiles_core::config::{Config, Executables};
use zestfiles_core::devices::{Device, DeviceKind};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::places::{self, Bookmark};
use zestfiles_core::session;
use zestfiles_core::tags::{self, Change};

pub fn holds(screen: &Screen, names: &[&str], cut: bool) {
    let paths = names.iter().map(|name| screen.path(name)).collect();
    *screen.app.env.clipboard.lock().unwrap() = Some(Contents::Files(Files { paths, cut }));
}

pub fn entry(screen: &Screen, label: &str) -> Option<MenuEntry> {
    let menu = screen.app.menu.as_ref().expect("an open menu");
    menu.find(label).and_then(|path| menu.get(&path)).cloned()
}

pub fn enabled(screen: &Screen, label: &str) -> Option<bool> {
    entry(screen, label).map(|entry| match entry {
        MenuEntry::Item { enabled, .. } => enabled,
        MenuEntry::Submenu { entries, .. } => !entries.is_empty(),
        MenuEntry::Separator => false,
    })
}

pub fn labels_in(screen: &Screen, submenu: &str) -> Vec<String> {
    match entry(screen, submenu) {
        Some(MenuEntry::Submenu { entries, .. }) => {
            let separator = |entry: &MenuEntry| matches!(entry, MenuEntry::Separator);
            assert!(
                !entries
                    .windows(2)
                    .any(|pair| separator(&pair[0]) && separator(&pair[1])),
                "{submenu}: {entries:?}"
            );
            entries
                .iter()
                .filter(|entry| !separator(entry))
                .map(|entry| entry.label().to_string())
                .collect()
        }
        other => panic!("{submenu}: {other:?}"),
    }
}

pub fn menu_for(screen: &mut Screen, item: SidebarItem) {
    screen.app.menu = None;
    screen.send(Message::Sidebar(SidebarMessage::Menu(
        item,
        Point::new(40.0, 40.0),
    )));
}

pub fn path_menu(screen: &mut Screen, folder: &Path) {
    let entries = screen.app.folder_menu(folder);
    screen.app.menu = None;
    screen.send(Message::Menu(MenuMessage::Open(Menu::new(
        Point::new(300.0, 60.0),
        entries,
    ))));
}

pub fn lock(path: &Path) {
    fs::set_permissions(path, fs::Permissions::from_mode(0o555)).unwrap();
}

pub fn unlock(path: &Path) {
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

pub fn go(screen: &mut Screen, location: Location) {
    let id = screen.app.pane().id;
    screen.app.navigate(id, location);
    screen.send(Message::Nothing);
}

pub fn drive(name: &str, mount: &Path) -> Device {
    Device {
        node: PathBuf::from("/dev").join(name),
        parent: None,
        uuid: String::new(),
        label: name.into(),
        file_system: "ext4".into(),
        size: 1_000_000,
        mount: Some(mount.into()),
        kind: DeviceKind::Removable,
        ejectable: true,
        locked: false,
        system: false,
    }
}

fn with_keys(keys: &[(&str, &str)]) -> Config {
    let mut config = plain();
    for (command, key) in keys {
        config
            .keys
            .insert(command.to_string(), vec![key.to_string()]);
    }
    config
}

pub fn programs(screen: &mut Screen, files: &[(&str, &str)]) {
    let data = screen.folder.path().join("programs");
    for (name, keys) in files {
        write(
            data.join("applications").join(name),
            format!("[Desktop Entry]\nType=Application\n{keys}"),
        );
    }
    screen.app.apps = Arc::new(Apps::load(&[data], &[]));
}

pub fn transfers(screen: &Screen) -> Vec<PathBuf> {
    screen
        .performed
        .iter()
        .filter_map(|effect| match effect {
            Effect::Job {
                spec: JobSpec::Transfer { folder, .. },
                ..
            } => Some(folder.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn files_are_pasted_into_the_folder_under_the_pointer() {
    let mut screen = Screen::new();
    holds(&screen, &["alpha.txt", "Documents/letter.txt"], false);
    screen.menu_on("Music");
    assert_eq!(enabled(&screen, "Paste into folder"), Some(true));
    screen.choose("Paste into folder");
    assert!(screen.path("Music/alpha.txt").exists());
    assert!(screen.path("Music/letter.txt").exists());
    assert!(screen.path("alpha.txt").exists());
    assert_eq!(screen.app.pane().folder(), Some(screen.home().as_path()));
    screen.command(Command::Undo);
    assert!(!screen.path("Music/alpha.txt").exists());
    assert!(!screen.path("Music/letter.txt").exists());
}

#[test]
fn cut_files_are_moved_once() {
    let mut screen = Screen::with(with_keys(&[("paste-into", "Ctrl+Alt+V")]), sample);
    screen.select(&["alpha.txt"]);
    screen.key("ctrl+x");
    screen.select(&["Music"]);
    screen.key("ctrl+alt+v");
    assert!(!screen.path("alpha.txt").exists());
    assert!(screen.path("Music/alpha.txt").exists());
    assert_eq!(*screen.app.env.clipboard.lock().unwrap(), None);
    screen.key("ctrl+z");
    assert!(screen.path("alpha.txt").exists());
    assert!(!screen.path("Music/alpha.txt").exists());
}

#[test]
fn pasting_into_needs_one_writable_folder_and_something_to_paste() {
    let mut screen = Screen::with(with_keys(&[("paste-into", "Ctrl+Alt+V")]), sample);
    screen.menu_on("Music");
    assert_eq!(enabled(&screen, "Paste into folder"), Some(false));
    screen.key("escape");
    screen.menu_on("alpha.txt");
    assert_eq!(enabled(&screen, "Paste into folder"), None);
    screen.key("escape");
    holds(&screen, &["alpha.txt"], false);
    let folder = screen.path("Music");
    lock(&folder);
    screen.menu_on("Music");
    assert_eq!(enabled(&screen, "Paste into folder"), Some(false));
    screen.key("escape");
    screen.key("ctrl+alt+v");
    unlock(&folder);
    let problem = format!("{} is read-only", folder.display());
    assert!(screen.toasts().contains(&problem), "{:?}", screen.toasts());
    screen.select(&["Music", "Pictures"]);
    screen.key("ctrl+alt+v");
    assert!(
        screen
            .toasts()
            .contains(&"Select one folder to paste into it".to_string())
    );
    assert!(transfers(&screen).is_empty());
}

#[test]
fn text_is_pasted_into_a_folder_as_a_file() {
    let mut screen = Screen::new();
    *screen.app.env.clipboard.lock().unwrap() = Some(Contents::Text("words".into()));
    screen.menu_on("Music");
    screen.choose("Paste into folder");
    let file = screen.path("Music/Pasted text.txt");
    assert_eq!(fs::read_to_string(file).unwrap(), "words");
}

#[test]
fn an_empty_clipboard_makes_paste_grey() {
    let mut screen = Screen::new();
    screen.menu_on_background();
    assert_eq!(enabled(&screen, "Paste"), Some(false));
    assert_eq!(enabled(&screen, "Paste as link"), Some(false));
    screen.key("escape");
    *screen.app.env.clipboard.lock().unwrap() = Some(Contents::Image {
        extension: "png",
        bytes: vec![1],
    });
    screen.menu_on_background();
    assert_eq!(enabled(&screen, "Paste"), Some(true));
    assert_eq!(enabled(&screen, "Paste as link"), Some(false));
    screen.key("escape");
    holds(&screen, &["alpha.txt"], false);
    screen.menu_on_background();
    assert_eq!(enabled(&screen, "Paste"), Some(true));
    assert_eq!(enabled(&screen, "Paste as link"), Some(true));
}

#[test]
fn every_place_in_the_sidebar_and_path_bar_takes_files() {
    let mut screen = Screen::new();
    holds(&screen, &["alpha.txt"], false);
    let folder = |screen: &Screen, name: &str| {
        let folder = screen.path(name);
        fs::create_dir_all(&folder).unwrap();
        folder
    };
    let bookmark = folder(&screen, "marked");
    let mount = folder(&screen, "stick");
    let tree = folder(&screen, "tree");
    let place = folder(&screen, "place");
    for (item, folder) in [
        (
            SidebarItem::Bookmark(Bookmark::for_path(&bookmark)),
            &bookmark,
        ),
        (
            SidebarItem::Device(Box::new(drive("stick", &mount))),
            &mount,
        ),
        (SidebarItem::Folder(tree.clone()), &tree),
        (SidebarItem::Place(Location::Path(place.clone())), &place),
    ] {
        menu_for(&mut screen, item);
        screen.choose("Paste into folder");
        assert!(folder.join("alpha.txt").exists(), "{}", folder.display());
    }
    let music = screen.path("Music");
    path_menu(&mut screen, &music);
    screen.choose("Paste into folder");
    assert!(music.join("alpha.txt").exists());
    let mut unmounted = drive("stick", &mount);
    unmounted.mount = None;
    for item in [
        SidebarItem::Device(Box::new(unmounted)),
        SidebarItem::Place(Location::Recent),
        SidebarItem::Tag("red".into()),
    ] {
        menu_for(&mut screen, item);
        assert_eq!(enabled(&screen, "Paste into folder"), None);
        assert_eq!(enabled(&screen, "Properties"), None);
    }
}

#[test]
fn places_show_their_properties() {
    let mut screen = Screen::new();
    let music = screen.path("Music");
    for item in [
        SidebarItem::Bookmark(Bookmark::for_path(&music)),
        SidebarItem::Device(Box::new(drive("stick", &music))),
        SidebarItem::Folder(music.clone()),
    ] {
        menu_for(&mut screen, item);
        screen.choose("Properties");
        match screen.app.dialogs.last() {
            Some(Dialog::Properties(shown)) => assert_eq!(shown.entries[0].path, music),
            other => panic!("{other:?}"),
        }
        screen.key("escape");
    }
    let missing = Bookmark::for_path(&screen.path("gone"));
    menu_for(&mut screen, SidebarItem::Bookmark(missing));
    screen.choose("Properties");
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.toasts().contains(&"gone does not exist".to_string()));
}

#[test]
fn a_folder_is_made_from_the_tree_and_the_path_bar() {
    let mut screen = Screen::new();
    let music = screen.path("Music");
    menu_for(&mut screen, SidebarItem::Folder(music.clone()));
    screen.choose("New folder…");
    screen.write("inside");
    screen.key("enter");
    assert!(music.join("inside").is_dir());
    assert!(screen.app.dialogs.is_empty());
    path_menu(&mut screen, &music);
    screen.choose("New folder…");
    screen.key("enter");
    assert!(music.join("New folder").is_dir());
    screen.command(Command::Undo);
    assert!(!music.join("New folder").exists());
    lock(&music);
    path_menu(&mut screen, &music);
    let locked = ["New folder…", "Paste into folder"].map(|label| enabled(&screen, label));
    let allowed = enabled(&screen, "Rename folder…");
    unlock(&music);
    assert_eq!(locked, [Some(false); 2]);
    assert_eq!(allowed, Some(true));
}

#[test]
fn renaming_the_open_folder_keeps_it_open() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        fs::create_dir_all(home.join("Documents/inner")).unwrap();
    });
    let (old, new) = (screen.path("Documents"), screen.path("Papers"));
    screen.go(old.join("inner"));
    path_menu(&mut screen, &old);
    screen.choose("Rename folder…");
    assert!(screen.shows("Rename folder"));
    screen.write("Papers");
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert!(new.join("inner").is_dir() && !old.exists());
    let inner = new.join("inner");
    assert_eq!(screen.app.pane().folder(), Some(inner.as_path()));
    screen.command(Command::Undo);
    assert!(old.join("inner").is_dir() && !new.exists());
    let inner = old.join("inner");
    assert_eq!(screen.app.pane().folder(), Some(inner.as_path()));
    screen.command(Command::Redo);
    let inner = new.join("inner");
    assert_eq!(screen.app.pane().folder(), Some(inner.as_path()));
}

#[test]
fn a_taken_folder_name_is_explained() {
    let mut screen = Screen::new();
    let music = screen.path("Music");
    menu_for(&mut screen, SidebarItem::Folder(music));
    screen.choose("Rename folder…");
    screen.write("a/b");
    screen.key("enter");
    assert!(screen.path("Music").is_dir());
    screen.key("ctrl+a");
    screen.key("backspace");
    screen.write("Pictures");
    screen.key("enter");
    match screen.app.dialogs.last() {
        Some(Dialog::FolderName(name)) => {
            assert!(name.problem.is_some() && !name.busy, "{name:?}");
        }
        other => panic!("{other:?}"),
    }
    assert!(screen.path("Music").is_dir() && screen.path("Pictures").is_dir());
}

#[test]
fn the_open_folder_can_go_to_the_trash() {
    let mut screen = Screen::new();
    let folder = screen.path("Documents");
    screen.go(&folder);
    path_menu(&mut screen, &folder);
    screen.choose("Move to trash");
    assert!(!folder.exists());
    assert_eq!(screen.app.pane().folder(), Some(screen.home().as_path()));
    screen.command(Command::Undo);
    assert!(folder.join("letter.txt").exists());
}

#[test]
fn the_open_folder_goes_to_the_trash_after_a_question_when_it_is_wanted() {
    let mut config = plain();
    config.behaviour.confirm_trash = true;
    let mut screen = Screen::with(config, sample);
    let folder = screen.path("Documents");
    screen.go(&folder);
    path_menu(&mut screen, &folder);
    screen.choose("Move to trash");
    assert!(screen.shows("Move “Documents” to the trash?"));
    assert!(folder.is_dir());
    screen.click("Move to trash");
    assert!(!folder.exists());
}

#[test]
fn home_and_the_file_system_are_not_renamed_or_trashed() {
    let mut screen = Screen::new();
    let home = screen.home();
    for folder in [home.as_path(), home.parent().unwrap(), Path::new("/")] {
        path_menu(&mut screen, folder);
        assert_eq!(enabled(&screen, "Rename folder…"), Some(false));
        assert_eq!(enabled(&screen, "Move to trash"), Some(false));
    }
}

pub const EDITOR: (&str, &str) = (
    "editor.desktop",
    "Name=Editor\nExec=sh %F\nMimeType=inode/directory;text/plain;\n",
);
pub const VIEWER: (&str, &str) = (
    "viewer.desktop",
    "Name=Viewer\nExec=sh %f\nMimeType=text/plain;\n",
);
pub const OWN: (&str, &str) = (
    "zestfiles.desktop",
    "Name=zestfiles\nExec=sh %U\nMimeType=inode/directory;\nCategories=FileManager;\n",
);

fn opened_with(screen: &Screen) -> Vec<(String, Vec<PathBuf>)> {
    screen
        .performed
        .iter()
        .filter_map(|effect| match effect {
            Effect::OpenWith(app, paths, _) => Some((app.name.clone(), paths.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn folders_open_with_other_programs() {
    let mut screen = Screen::new();
    programs(&mut screen, &[EDITOR, VIEWER, OWN]);
    let (music, pictures) = (screen.path("Music"), screen.path("Pictures"));
    screen.select(&["Music", "Pictures"]);
    let point = screen.file_point("Music");
    screen.click_at(point, iced::mouse::Button::Right);
    assert_eq!(
        labels_in(&screen, "Open with"),
        ["Editor", "Other application…"]
    );
    screen.choose("Editor");
    assert_eq!(
        opened_with(&screen),
        [("Editor".into(), vec![music, pictures])]
    );
    screen.command(Command::SelectNone);
    screen.menu_on_background();
    assert_eq!(
        labels_in(&screen, "Open with"),
        ["Editor", "Other application…"]
    );
    screen.choose("Other application…");
    assert!(screen.shows("Editor") && screen.shows("Viewer"));
    assert!(!screen.shows("zestfiles"));
    assert!(!screen.shows_part("Always use"));
    screen.key("enter");
    assert_eq!(
        opened_with(&screen).last().unwrap(),
        &("Editor".to_string(), vec![screen.home()])
    );
}

fn recent_names(screen: &mut Screen) -> Vec<String> {
    let mut names = screen.names();
    names.sort();
    names
}

pub fn recent_screen(config: Config) -> Screen {
    let mut screen = Screen::with(config, |home| {
        sample(home);
        write(home.join("locked/fixed.txt"), "fixed\n");
    });
    for name in [
        "alpha.txt",
        "beta.txt",
        "Documents/letter.txt",
        "locked/fixed.txt",
    ] {
        let path = screen.path(name);
        places::add_recent(&screen.app.env.recent_file, &path, "text/plain").unwrap();
    }
    lock(&screen.path("locked"));
    go(&mut screen, Location::Recent);
    screen
}

#[test]
fn commands_in_recent_depend_on_the_selected_files() {
    let mut screen = recent_screen(plain());
    let locked = screen.path("locked");
    let commands = [
        "Cut",
        "Move to…",
        "Rename…",
        "Duplicate",
        "Create link",
        "Compress…",
        "Move to trash",
        "Delete permanently",
    ];
    screen.menu_on("fixed.txt");
    for label in commands {
        assert_eq!(enabled(&screen, label), Some(false), "{label}");
    }
    assert_eq!(enabled(&screen, "Copy"), Some(true));
    screen.key("escape");
    for key in ["ctrl+x", "f2", "delete", "shift+delete"] {
        screen.app.toasts.clear();
        screen.key(key);
        let problem = format!("{} is read-only", locked.display());
        assert_eq!(screen.toasts(), [problem], "{key}");
    }
    assert!(screen.app.clipboard.is_none() && screen.app.dialogs.is_empty());
    screen.menu_on("alpha.txt");
    for label in commands {
        assert_eq!(enabled(&screen, label), Some(true), "{label}");
    }
    screen.key("escape");
    unlock(&locked);
}

#[test]
fn recent_files_that_vanish_during_renaming_go_when_it_ends() {
    let mut screen = recent_screen(plain());
    let letter = screen.path("Documents/letter.txt");
    let rows = screen.app.pane().len();
    screen.select(&["beta.txt"]);
    screen.key("f2");
    screen.key("tab");
    assert!(screen.app.pane().rename.is_some() && screen.app.pane().hold.is_some());
    screen.app.start_job(JobSpec::Delete(vec![letter.clone()]));
    screen.pump();
    screen.settle();
    assert!(!letter.exists());
    assert_eq!(screen.app.pane().len(), rows);
    screen.key("escape");
    assert_eq!(screen.app.pane().len(), rows - 1);
    unlock(&screen.path("locked"));
}

#[test]
fn an_older_answer_about_read_only_folders_is_ignored() {
    let mut screen = recent_screen(plain());
    let (pane, generation) = (screen.app.pane().id, screen.app.pane().generation);
    let home = screen.home();
    screen.command(Command::Reload);
    screen.send(Message::Loaded(Loaded::Errand(Report::ParentsChecked {
        pane,
        generation,
        folders: vec![home.clone()],
        read_only: HashSet::from([home]),
    })));
    screen.menu_on("alpha.txt");
    assert_eq!(enabled(&screen, "Move to trash"), Some(true));
    screen.key("escape");
    unlock(&screen.path("locked"));
}

#[test]
fn files_are_renamed_trashed_and_compressed_from_recent() {
    let mut screen = recent_screen(plain());
    unlock(&screen.path("locked"));
    screen.select(&["letter.txt"]);
    screen.key("f2");
    screen.write("renamed");
    screen.key("enter");
    assert!(screen.path("Documents/renamed.txt").exists());
    assert_eq!(
        recent_names(&mut screen),
        ["alpha.txt", "beta.txt", "fixed.txt", "renamed.txt"]
    );
    assert_eq!(screen.selected(), ["renamed.txt"]);
    screen.command(Command::Undo);
    assert!(screen.path("Documents/letter.txt").exists());
    assert!(recent_names(&mut screen).contains(&"letter.txt".to_string()));
    screen.select(&["letter.txt"]);
    screen.command(Command::Duplicate);
    assert!(screen.path("Documents/letter (2).txt").exists());
    screen.select(&["letter.txt"]);
    screen.command(Command::Compress);
    match screen.app.dialogs.last() {
        Some(Dialog::Compress(compress)) => {
            assert_eq!(compress.folder, screen.path("Documents"));
        }
        other => panic!("{other:?}"),
    }
    screen.key("escape");
    screen.select(&["letter.txt", "alpha.txt"]);
    screen.app.toasts.clear();
    screen.command(Command::CreateLink);
    assert_eq!(
        screen.toasts(),
        ["The selected items are in different folders"]
    );
    screen.key("delete");
    assert!(!screen.path("Documents/letter.txt").exists());
    assert!(!screen.path("alpha.txt").exists());
    assert_eq!(recent_names(&mut screen), ["beta.txt", "fixed.txt"]);
}

#[test]
fn files_leave_recent_without_being_deleted() {
    let mut screen = recent_screen(with_keys(&[("remove-recent", "Ctrl+Alt+R")]));
    unlock(&screen.path("locked"));
    screen.menu_on("beta.txt");
    screen.choose("Remove from recent");
    assert_eq!(
        recent_names(&mut screen),
        ["alpha.txt", "fixed.txt", "letter.txt"]
    );
    screen.select(&["alpha.txt", "fixed.txt"]);
    screen.key("ctrl+alt+r");
    assert_eq!(recent_names(&mut screen), ["letter.txt"]);
    for name in ["alpha.txt", "beta.txt", "locked/fixed.txt"] {
        assert!(screen.path(name).exists());
    }
    menu_for(&mut screen, SidebarItem::Place(Location::Recent));
    screen.choose("Clear recent files");
    assert!(screen.shows("Clear the list of recent files?"));
    screen.key("escape");
    assert_eq!(recent_names(&mut screen), ["letter.txt"]);
    screen.menu_on_background();
    screen.choose("Clear recent files");
    screen.click("Clear list");
    assert!(screen.names().is_empty());
    assert!(screen.path("Documents/letter.txt").exists());
    screen.go(screen.home());
    screen.menu_on("alpha.txt");
    assert_eq!(enabled(&screen, "Remove from recent"), None);
}

#[test]
fn search_results_can_be_changed_where_their_folder_can() {
    let mut screen = Screen::with(plain(), |home| {
        write(home.join("top/open/found.txt"), "");
        write(home.join("top/shut/found too.txt"), "");
    });
    let top = screen.path("top");
    lock(&top);
    lock(&top.join("shut"));
    screen.go(&top);
    screen.key("ctrl+f");
    screen.write("found");
    screen.wait("both results", |app| app.pane().len() == 2);
    screen.menu_on("found.txt");
    let open = enabled(&screen, "Move to trash");
    screen.key("escape");
    screen.menu_on("found too.txt");
    let shut = enabled(&screen, "Move to trash");
    unlock(&top);
    unlock(&top.join("shut"));
    assert_eq!((open, shut), (Some(true), Some(false)));
}

#[test]
fn copies_go_to_the_last_targets_bookmarks_and_drives() {
    let mut screen = Screen::new();
    let stick = screen.folder.path().join("stick");
    fs::create_dir(&stick).unwrap();
    let bookmarks = ["Documents", ""].map(|name| Bookmark::for_path(&screen.path(name)));
    places::write_bookmarks(&screen.app.env.bookmarks_file, &bookmarks).unwrap();
    screen.send(Message::Sidebar(SidebarMessage::Refresh));
    let mut system = drive("Disk", &screen.path("Pictures"));
    system.system = true;
    screen.app.sidebar.devices = vec![(drive("Stick", &stick), None), (system, None)];
    let gone = screen.path("Documents");
    screen.app.sidebar.missing.insert(gone.clone());
    screen.menu_on("alpha.txt");
    assert!(!labels_in(&screen, "Copy to").contains(&"Documents".to_string()));
    screen.key("escape");
    screen.app.sidebar.missing.remove(&gone);
    screen.menu_on("alpha.txt");
    assert_eq!(
        labels_in(&screen, "Copy to"),
        ["Documents", "Stick", "Copy to other pane", "Copy to…"]
    );
    screen.choose("Copy to…");
    screen.click("Music");
    screen.key("enter");
    screen.key("enter");
    assert!(screen.path("Music/alpha.txt").exists());
    assert_eq!(screen.app.session.targets, [screen.path("Music")]);
    screen.menu_on("beta.txt");
    screen.choose("Documents");
    assert!(screen.path("Documents/beta.txt").exists());
    assert_eq!(screen.app.session.targets[0], screen.path("Documents"));
    let saved = session::load(&screen.app.env.session_file);
    assert_eq!(saved.targets, screen.app.session.targets);
    screen.menu_on("gamma.md");
    let labels = labels_in(&screen, "Move to");
    assert_eq!(labels[0], "Documents");
    assert_eq!(
        labels.iter().filter(|label| *label == "Documents").count(),
        1
    );
}

#[test]
fn files_of_a_read_only_folder_are_only_copied_to_known_targets() {
    let mut screen = Screen::new();
    screen.app.session.remember_target(screen.path("Music"));
    let to_music = |screen: &Screen, submenu: &str| match entry(screen, submenu) {
        Some(MenuEntry::Submenu { entries, .. }) => entries
            .iter()
            .find_map(|entry| match entry {
                MenuEntry::Item { label, enabled, .. } if label == "Music" => Some(*enabled),
                _ => None,
            })
            .expect("the target"),
        other => panic!("{submenu}: {other:?}"),
    };
    screen.menu_on("alpha.txt");
    assert!(to_music(&screen, "Copy to") && to_music(&screen, "Move to"));
    screen.key("escape");
    screen.app.pane_mut().writable = false;
    screen.menu_on("alpha.txt");
    assert!(to_music(&screen, "Copy to"));
    assert!(!to_music(&screen, "Move to"));
}

#[test]
fn a_target_in_the_menu_moves_and_can_be_undone() {
    let mut screen = Screen::new();
    let music = screen.path("Music");
    screen.app.session.remember_target(music.clone());
    screen.app.session.remember_target(screen.path("gone"));
    screen.menu_on("Music");
    assert!(!labels_in(&screen, "Move to").contains(&"Music".to_string()));
    screen.key("escape");
    screen.menu_on("alpha.txt");
    assert_eq!(enabled(&screen, "gone"), Some(false));
    let menu = screen.app.menu.as_ref().unwrap();
    let mut path = menu.find("Move to").unwrap();
    let place = labels_in(&screen, "Move to")
        .iter()
        .position(|label| label == "Music")
        .unwrap();
    path.push(place);
    screen.send(Message::Menu(MenuMessage::Choose(path)));
    assert!(music.join("alpha.txt").exists() && !screen.path("alpha.txt").exists());
    screen.command(Command::Undo);
    assert!(screen.path("alpha.txt").exists());
}

fn many(home: &Path) {
    for index in 10..21 {
        write(home.join(format!("{index}.txt")), "");
        fs::create_dir(home.join(format!("folder {index}"))).unwrap();
    }
}

#[test]
fn many_files_are_opened_after_a_question() {
    let mut screen = Screen::with(plain(), many);
    let opened = |screen: &Screen| {
        screen
            .performed
            .iter()
            .filter_map(|effect| match effect {
                Effect::Open(files, _, _) => Some(files.len()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let names: Vec<String> = (10..21).map(|index| format!("{index}.txt")).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    screen.select(&names[..10]);
    screen.key("enter");
    assert_eq!(opened(&screen), [10]);
    screen.select(&names);
    screen.key("enter");
    assert!(screen.shows("Open 11 items?"));
    screen.key("escape");
    assert_eq!(opened(&screen), [10]);
    screen.key("enter");
    screen.click("Open all");
    assert_eq!(opened(&screen), [10, 11]);
}

#[test]
fn many_tabs_and_programs_are_opened_after_a_question() {
    let mut screen = Screen::with(plain(), many);
    programs(&mut screen, &[EDITOR, VIEWER]);
    let folders: Vec<String> = (10..21).map(|index| format!("folder {index}")).collect();
    let folders: Vec<&str> = folders.iter().map(String::as_str).collect();
    screen.select(&folders);
    screen.command(Command::OpenInNewTab);
    assert_eq!(screen.app.tabs.len(), 1);
    screen.click("Open all");
    assert_eq!(screen.app.tabs.len(), 12);
    let paths: Vec<PathBuf> = (10..21)
        .map(|index| screen.path(&format!("{index}.txt")))
        .collect();
    let with = |app: &str| Message::OpenWith {
        app: app.into(),
        paths: paths.clone(),
    };
    screen.send(with("editor.desktop"));
    assert_eq!(opened_with(&screen).len(), 1);
    screen.send(with("viewer.desktop"));
    assert_eq!(opened_with(&screen).len(), 1);
    screen.click("Open all");
    assert_eq!(opened_with(&screen).len(), 2);
}

#[test]
fn a_broken_link_says_where_it_points() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        symlink("/no/such place", home.join("broken")).unwrap();
        symlink("alpha.txt", home.join("fine")).unwrap();
    });
    screen.open_file("broken");
    assert!(screen.shows("“broken” is a broken link"));
    assert!(screen.shows("/no/such place"));
    assert!(!screen.did(|effect| matches!(effect, Effect::Open(..))));
    screen.click("Cancel");
    assert!(screen.path("broken").symlink_metadata().is_ok());
    screen.open_file("broken");
    screen.click("Move link to trash");
    assert!(screen.path("broken").symlink_metadata().is_err());
    screen.command(Command::Undo);
    assert!(screen.path("broken").is_symlink());
    screen.select(&["broken", "fine"]);
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert!(
        screen
            .toasts()
            .contains(&"1 broken link was not opened".to_string())
    );
    assert!(screen.did(|effect| matches!(effect, Effect::Open(files, _, _) if files.len() == 1)));
}

pub const LAUNCHER: &str = "[Desktop Entry]\nType=Application\nName=Paint\nExec=paint --new \"two words\" %F\nIcon=brush\n";

fn launchers(home: &Path) {
    write(home.join("paint.desktop"), LAUNCHER);
    write(
        home.join("invoice.desktop"),
        LAUNCHER.replace("Paint", "Invoice.pdf"),
    );
    write(
        home.join("damaged.desktop"),
        "[Desktop Entry]\nName=Paint too\n",
    );
    write(
        home.join("page.url"),
        "[InternetShortcut]\r\nURL=https://example.org/a?b=1\r\n",
    );
    write(
        home.join("local.url"),
        "[InternetShortcut]\nURL=file:///etc/hosts\n",
    );
    write(
        home.join("link.desktop"),
        "[Desktop Entry]\nType=Link\nName=A page\nURL=http://example.org/\n",
    );
}

#[test]
fn launchers_show_their_name() {
    let mut screen = Screen::with(plain(), launchers);
    assert!(screen.shows("Paint"));
    assert!(!screen.shows("paint.desktop"));
    for name in ["invoice.desktop", "damaged.desktop", "link.desktop"] {
        assert!(screen.shows(name), "{name}");
    }
    screen.select(&["paint.desktop"]);
    screen.key("f2");
    assert!(screen.shows("paint.desktop"));
    screen.key("escape");
    write(
        screen.path("paint.desktop"),
        LAUNCHER.replace("Paint", "Draw"),
    );
    screen.command(Command::Reload);
    assert!(screen.shows("Draw"));
}

#[test]
fn a_launcher_runs_only_after_its_command_was_shown() {
    for setting in [Executables::Ask, Executables::Run] {
        let mut config = plain();
        config.behaviour.executables = setting;
        let mut screen = Screen::with(config, launchers);
        let ran = |effect: &Effect| matches!(effect, Effect::Errand(Errand::RunLauncher(..)));
        screen.open_file("paint.desktop");
        assert!(screen.shows("Run or open “paint.desktop”?"));
        assert!(screen.shows("paint --new 'two words'"));
        assert!(!screen.did(ran));
        screen.click("Cancel");
        assert!(!screen.did(ran));
        screen.open_file("paint.desktop");
        screen.click("Open as text");
        assert!(!screen.did(ran));
        assert!(screen.did(|effect| matches!(effect, Effect::Open(..))));
        screen.open_file("paint.desktop");
        write(screen.path("paint.desktop"), "[Desktop Entry]\n");
        screen.click("Run");
        assert!(screen.did(|effect| matches!(
            effect,
            Effect::Errand(Errand::RunLauncher(program, _))
                if program.command_text() == "paint --new 'two words'"
        )));
    }
    let mut config = plain();
    config.behaviour.executables = Executables::Open;
    let mut screen = Screen::with(config, launchers);
    screen.open_file("paint.desktop");
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.did(|effect| matches!(effect, Effect::Open(..))));
}

#[test]
fn web_links_open_after_a_question() {
    let mut screen = Screen::with(plain(), launchers);
    let opened = |screen: &Screen| {
        screen
            .performed
            .iter()
            .filter_map(|effect| match effect {
                Effect::Errand(Errand::OpenAddress(address, ..)) => Some(address.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    screen.open_file("page.url");
    assert!(screen.shows("https://example.org/a?b=1"));
    screen.click("Cancel");
    assert!(opened(&screen).is_empty());
    screen.open_file("page.url");
    screen.click("Open address");
    screen.open_file("link.desktop");
    screen.click("Open address");
    assert_eq!(
        opened(&screen),
        ["https://example.org/a?b=1", "http://example.org/"]
    );
    screen.open_file("local.url");
    assert!(screen.app.dialogs.is_empty());
    assert!(
        screen
            .toasts()
            .iter()
            .any(|text| text.contains("Only http and https addresses are opened"))
    );
    assert_eq!(opened(&screen).len(), 2);
    screen.open_file("damaged.desktop");
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.did(|effect| matches!(effect, Effect::Open(..))));
}

#[test]
fn a_folder_is_not_pasted_into_itself() {
    let mut screen = Screen::new();
    holds(&screen, &["Documents"], false);
    screen.menu_on("Documents");
    screen.choose("Paste into folder");
    assert!(!screen.path("Documents/Documents").exists());
    assert!(screen.path("Documents/letter.txt").exists());
    assert!(!screen.toasts().is_empty() || !screen.app.dialogs.is_empty());
}

#[test]
fn a_missing_place_cannot_be_pasted_into() {
    let mut screen = Screen::new();
    holds(&screen, &["alpha.txt"], false);
    let gone = screen.path("gone");
    menu_for(
        &mut screen,
        SidebarItem::Bookmark(Bookmark::for_path(&gone)),
    );
    assert_eq!(enabled(&screen, "Paste into folder"), Some(false));
    screen.send(Message::Folder(FolderMessage::Paste(gone.clone())));
    assert!(!gone.exists());
    assert_eq!(
        screen.toasts(),
        [format!("{} does not exist", gone.display())]
    );
}

#[test]
fn a_menu_is_checked_once_and_only_by_its_own_answer() {
    let mut screen = Screen::new();
    holds(&screen, &["alpha.txt"], false);
    screen.menu_on("Music");
    let checks = |screen: &Screen| {
        screen
            .performed
            .iter()
            .filter(|effect| matches!(effect, Effect::Errand(Errand::CheckMenu { .. })))
            .count()
    };
    assert_eq!(checks(&screen), 1);
    let id = screen.app.menu.as_ref().unwrap().check.unwrap();
    let answer = |menu| {
        Message::Loaded(Loaded::Errand(Report::MenuChecked {
            menu,
            read_only: HashSet::new(),
            offer: Some(Offer::default()),
        }))
    };
    screen.send(answer(id + 1_000_000));
    assert_eq!(enabled(&screen, "Paste into folder"), Some(true));
    screen.send(answer(id));
    assert_eq!(enabled(&screen, "Paste into folder"), Some(false));
    assert_eq!(checks(&screen), 1);
    let entries = screen.app.context_menu();
    screen.send(Message::Menu(MenuMessage::Open(Menu::new(
        Point::new(40.0, 40.0),
        entries,
    ))));
    assert_eq!(checks(&screen), 2);
    assert_eq!(enabled(&screen, "Paste into folder"), Some(true));
}

#[test]
fn commands_in_a_tag_list_depend_on_the_selected_files() {
    let mut screen = Screen::with(plain(), |home| {
        write(home.join("open/free.txt"), "");
        write(home.join("shut/fixed.txt"), "");
    });
    for name in ["open/free.txt", "shut/fixed.txt"] {
        if tags::change(&screen.path(name), &Change::Add("red".into())).is_err() {
            return;
        }
    }
    let shut = screen.path("shut");
    lock(&shut);
    go(&mut screen, Location::Tag("red".into()));
    assert_eq!(recent_names(&mut screen), ["fixed.txt", "free.txt"]);
    screen.menu_on("fixed.txt");
    assert_eq!(enabled(&screen, "Move to trash"), Some(false));
    assert_eq!(enabled(&screen, "Remove from recent"), None);
    screen.key("escape");
    screen.select(&["fixed.txt", "free.txt"]);
    screen.key("delete");
    unlock(&shut);
    assert!(shut.join("fixed.txt").exists() && screen.path("open/free.txt").exists());
    screen.select(&["free.txt"]);
    screen.key("delete");
    assert!(!screen.path("open/free.txt").exists());
}

#[test]
fn the_tree_follows_renamed_and_trashed_folders() {
    let mut config = plain();
    config.interface.tree = true;
    let mut screen = Screen::with(config, |home| {
        fs::create_dir_all(home.join("branch/leaf")).unwrap();
        fs::create_dir_all(home.join("other")).unwrap();
    });
    let (branch, twig) = (screen.path("branch"), screen.path("twig"));
    let home = screen.home();
    for folder in [&home, &branch] {
        if !screen.app.sidebar.tree_open.contains(folder) {
            screen.send(Message::Sidebar(SidebarMessage::TreeToggle(folder.clone())));
        }
    }
    assert!(screen.app.sidebar.tree.contains_key(&branch));
    menu_for(&mut screen, SidebarItem::Folder(branch.clone()));
    screen.choose("Rename folder…");
    screen.write("twig");
    screen.key("enter");
    let holds = |screen: &Screen, folder: &Path| {
        screen
            .app
            .sidebar
            .tree
            .get(&home)
            .is_some_and(|children| children.iter().any(|(child, _)| child == folder))
    };
    assert!(holds(&screen, &twig) && !holds(&screen, &branch));
    assert_eq!(screen.app.sidebar.tree[&twig][0].0, twig.join("leaf"));
    menu_for(&mut screen, SidebarItem::Folder(twig.clone()));
    screen.choose("Move to trash");
    assert!(!holds(&screen, &twig));
    screen.command(Command::Undo);
    assert!(twig.join("leaf").is_dir());
}

#[test]
fn several_launchers_open_as_text() {
    let mut screen = Screen::with(plain(), launchers);
    screen.select(&["paint.desktop", "page.url"]);
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.did(|effect| matches!(
        effect,
        Effect::Open(files, _, _)
            if files.len() == 2 && files.iter().all(|(_, mime)| mime == "text/plain")
    )));
}
