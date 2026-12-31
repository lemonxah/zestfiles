use crate::archives::{browsing, bundle, files, inside, pack};
use crate::support::{Screen, plain, sample, write};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::process::Command as Program;
use zestfiles::app::dialog::{Dialog, Password};
use zestfiles::app::menu::MenuEntry;
use zestfiles_core::archive::Format;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::trash::Trash;

const ONE: &str = "Extract here and trash the archive";
const SEVERAL: &str = "Extract here and trash the archives";
const ALL: &str = "Extract all here and trash the archive";

fn finish(screen: &mut Screen) {
    screen.wait("the end of the tasks", |app| app.jobs.is_empty());
    screen.settle();
}

fn trashed(screen: &Screen) -> Vec<String> {
    let mut names: Vec<String> = screen
        .app
        .env
        .trash
        .list()
        .unwrap()
        .iter()
        .map(|found| {
            let name = found.item.original.file_name().unwrap();
            name.to_string_lossy().into_owned()
        })
        .collect();
    names.sort();
    names
}

fn enabled(screen: &Screen, label: &str) -> Option<bool> {
    let menu = screen.app.menu.as_ref().expect("an open menu");
    match menu.find(label).and_then(|path| menu.get(&path)) {
        Some(MenuEntry::Item { enabled, .. }) => Some(*enabled),
        _ => None,
    }
}

fn two(home: &Path) {
    files(home);
    bundle(home, "second.zip", None);
}

fn asks_password(screen: &Screen) -> bool {
    matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Password(Password { .. }))
    )
}

#[test]
fn the_archive_goes_to_the_trash_and_undo_brings_it_back() {
    let mut screen = Screen::with(plain(), files);
    let before = fs::read(screen.path("bundle.zip")).unwrap();
    screen.menu_on("bundle.zip");
    screen.choose(ONE);
    finish(&mut screen);
    assert!(!screen.path("bundle.zip").exists());
    assert_eq!(
        fs::read(screen.path("bundle/docs/one.txt")).unwrap(),
        b"one"
    );
    assert_eq!(trashed(&screen), ["bundle.zip"]);
    assert_eq!(
        screen.toasts(),
        ["“bundle.zip” was extracted and moved to the trash"]
    );
    assert!(!screen.names().contains(&"bundle.zip".into()));
    assert_eq!(screen.selected(), ["bundle"]);

    screen.click("Undo");
    finish(&mut screen);
    assert_eq!(fs::read(screen.path("bundle.zip")).unwrap(), before);
    assert!(!screen.path("bundle").exists());
    assert_eq!(trashed(&screen), ["bundle"]);

    screen.command(Command::Redo);
    finish(&mut screen);
    assert!(!screen.path("bundle.zip").exists());
    assert_eq!(fs::read(screen.path("bundle/top.txt")).unwrap(), b"top");
}

#[test]
fn a_plain_extraction_keeps_the_archive() {
    let mut screen = Screen::with(plain(), files);
    screen.select(&["bundle.zip"]);
    screen.command(Command::ExtractHere);
    finish(&mut screen);
    assert!(screen.path("bundle.zip").exists());
    assert!(screen.toasts().is_empty() && trashed(&screen).is_empty());
}

#[test]
fn several_archives_go_and_a_damaged_one_stays() {
    let mut screen = Screen::with(plain(), |home| {
        two(home);
        write(home.join("broken.zip"), "PK\u{3}\u{4} rubbish");
    });
    screen.select(&["bundle.zip", "second.zip", "broken.zip"]);
    let entries = screen.app.context_menu();
    let labels: Vec<&str> = entries
        .iter()
        .filter_map(|entry| match entry {
            MenuEntry::Item { label, .. } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert!(labels.contains(&SEVERAL) && !labels.contains(&ONE));
    screen.command(Command::ExtractAndTrash);
    finish(&mut screen);
    assert_eq!(trashed(&screen), ["bundle.zip", "second.zip"]);
    assert!(screen.path("broken.zip").exists());
    assert!(screen.path("bundle/top.txt").exists() && screen.path("second/top.txt").exists());
}

#[test]
fn an_archive_that_was_not_extracted_completely_stays() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        let tree = home.parent().unwrap().join("links");
        write(tree.join("kept.txt"), "kept");
        symlink("../../../../etc/passwd", tree.join("out")).unwrap();
        pack(&[tree], &home.join("links.tar"), Format::Tar, None);
    });
    screen.select(&["links.tar"]);
    screen.command(Command::ExtractAndTrash);
    finish(&mut screen);
    assert_eq!(fs::read(screen.path("links/kept.txt")).unwrap(), b"kept");
    assert!(screen.path("links.tar").exists() && trashed(&screen).is_empty());
    let toasts = screen.toasts();
    assert_eq!(toasts.len(), 2, "{toasts:?}");
    assert!(toasts.contains(&"“links.tar” was not moved to the trash".into()));
}

#[test]
fn an_archive_with_a_password_goes_after_the_right_one() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        bundle(home, "secret.zip", Some("sesame"));
    });
    screen.select(&["secret.zip"]);
    screen.command(Command::ExtractAndTrash);
    screen.wait("the password", |app| !app.dialogs.is_empty());
    assert!(asks_password(&screen) && screen.path("secret.zip").exists());
    screen.write("wrong");
    screen.key("enter");
    screen.wait("the second question", |app| !app.dialogs.is_empty());
    assert!(asks_password(&screen) && screen.path("secret.zip").exists());
    screen.write("sesame");
    screen.key("enter");
    finish(&mut screen);
    assert_eq!(fs::read(screen.path("secret/top.txt")).unwrap(), b"top");
    assert_eq!(trashed(&screen), ["secret.zip"]);
}

#[test]
fn all_parts_of_a_split_archive_go_together() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        let mut number = 1u32;
        let noise: Vec<u8> = (0..5000)
            .map(|_| {
                number = number.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (number >> 24) as u8
            })
            .collect();
        let source = home.parent().unwrap().join("noise.bin");
        write(&source, noise);
        let made = Program::new("7z")
            .args(["a", "-v2k", "-bd"])
            .arg(home.join("noise.7z"))
            .arg(source)
            .output()
            .unwrap();
        assert!(made.status.success());
        write(home.join("noise.7z.009"), "another file");
        write(home.join("other.7z.002"), "another file");
    });
    let parts = ["noise.7z.001", "noise.7z.002", "noise.7z.003"];
    assert!(parts.iter().all(|part| screen.path(part).exists()));
    screen.select(&["noise.7z.002"]);
    screen.command(Command::ExtractAndTrash);
    finish(&mut screen);
    assert_eq!(fs::metadata(screen.path("noise.bin")).unwrap().len(), 5000);
    assert_eq!(trashed(&screen), parts);
    assert!(screen.path("noise.7z.009").exists() && screen.path("other.7z.002").exists());
    screen.command(Command::Undo);
    finish(&mut screen);
    assert!(parts.iter().all(|part| screen.path(part).exists()));
    assert!(!screen.path("noise.bin").exists());
}

fn without_trash() -> Screen {
    let mut screen = Screen::with_env(plain(), files, |env| {
        let blocked = env.home.parent().unwrap().join("blocked");
        write(&blocked, "");
        env.trash = Trash::with(blocked.join("trash"), Vec::new());
    });
    screen.select(&["bundle.zip"]);
    screen.command(Command::ExtractAndTrash);
    screen.wait("the question", |app| !app.dialogs.is_empty());
    assert!(screen.shows("“bundle.zip” cannot be moved to the trash"));
    assert!(screen.path("bundle/top.txt").exists());
    screen
}

#[test]
fn without_a_trash_folder_a_question_comes_before_the_archive_is_deleted() {
    let mut screen = without_trash();
    screen.click("Cancel");
    finish(&mut screen);
    assert!(screen.path("bundle.zip").exists() && screen.path("bundle/top.txt").exists());
    assert_eq!(screen.toasts(), ["“bundle.zip” was not moved to the trash"]);

    let mut screen = without_trash();
    screen.click("Delete permanently");
    finish(&mut screen);
    assert!(!screen.path("bundle.zip").exists() && screen.path("bundle/top.txt").exists());
    assert!(!screen.names().contains(&"bundle.zip".into()));
}

#[test]
fn a_tab_that_shows_the_archive_goes_to_its_folder() {
    let mut screen = browsing(plain());
    screen.select(&["top.txt"]);
    screen.command(Command::ExtractAndTrash);
    finish(&mut screen);
    assert!(screen.path("bundle.zip").exists() && !screen.path("bundle").exists());
    assert_eq!(screen.toasts().len(), 1);

    screen.app.toasts.clear();
    screen.menu_on_background();
    assert_eq!(enabled(&screen, ALL), Some(true));
    screen.choose(ALL);
    finish(&mut screen);
    assert_eq!(inside(&screen), None);
    assert_eq!(screen.app.pane().folder(), Some(screen.home().as_path()));
    assert_eq!(fs::read(screen.path("bundle/top.txt")).unwrap(), b"top");
    assert_eq!(trashed(&screen), ["bundle.zip"]);
}

#[test]
fn an_archive_in_the_trash_is_left_alone() {
    let mut screen = Screen::with(plain(), files);
    screen.select(&["bundle.zip"]);
    screen.key("delete");
    finish(&mut screen);
    screen.send(zestfiles::app::message::Message::Go(
        zestfiles::app::message::OpenIn::Here,
        Location::Trash,
    ));
    screen.settle();
    screen.select(&["bundle.zip"]);
    screen.command(Command::ExtractAndTrash);
    assert!(screen.app.jobs.is_empty());
    screen.app.toasts.clear();
    screen.open_file("bundle.zip");
    assert!(inside(&screen).is_some());
    screen.menu_on_background();
    assert_eq!(enabled(&screen, ALL), Some(false));
    screen.key("escape");
    screen.command(Command::ExtractAndTrash);
    assert!(screen.app.jobs.is_empty());
    assert_eq!(trashed(&screen), ["bundle.zip"]);
}

#[test]
fn a_read_only_folder_does_not_offer_it() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        fs::create_dir(home.join("fixed")).unwrap();
        bundle(&home.join("fixed"), "bundle.zip", None);
        fs::rename(home.join("fixed/bundle.zip"), home.join("fixed/a.zip")).unwrap();
    });
    let folder = screen.path("fixed");
    let set = |mode| fs::set_permissions(&folder, fs::Permissions::from_mode(mode)).unwrap();
    set(0o555);
    if fs::write(folder.join("probe"), "").is_ok() {
        return;
    }
    screen.go(&folder);
    screen.menu_on("a.zip");
    let offered = enabled(&screen, ONE);
    screen.key("escape");
    screen.command(Command::ExtractAndTrash);
    let idle = screen.app.jobs.is_empty();
    set(0o755);
    assert_eq!(offered, Some(false));
    assert!(idle && folder.join("a.zip").exists());
}
