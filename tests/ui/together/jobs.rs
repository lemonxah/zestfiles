use super::tag;
use crate::archives::bundle;
use crate::chooser::{answer, chosen};
use crate::details::{asks as asks_to_clean, cleaned};
use crate::drives::server::Network;
use crate::drives::{devices, stick};
use crate::jobs::{Gate, asks, mounted, on, opened, pump, start_copy, text, usb, without_trash};
use crate::keys::{held, reach, round, stop_text};
use crate::paste::{go, lock, unlock};
use crate::support::{Screen, plain, sample, write};
use crate::tree::{details, rows, toggle};
use iced::keyboard::key::Named;
use iced::{Point, window};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zestfiles::app::Start;
use zestfiles::app::chooser::ChooserMessage;
use zestfiles::app::dialog::{Dialog, Password};
use zestfiles::app::effect::{Effect, JobSpec};
use zestfiles::app::message::{DragMessage, DropAction, Message};
use zestfiles_core::archive::Destination;
use zestfiles_core::config::Config;
use zestfiles_core::nav::Location;
use zestfiles_core::places;
use zestfiles_core::session::Session;
use zestfiles_core::trash::Trash;

const PART: &str = ".Album.zestfiles-part";

fn delete_shown(screen: &mut Screen, name: &str) {
    screen.click_file(name);
    screen.key("delete");
    assert!(
        screen.shows(&format!("“{name}” cannot be moved to the trash")),
        "{:?}",
        screen.toasts()
    );
    screen.key("escape");
    screen.wait("the job to stop", |app| app.jobs.is_empty());
    assert!(screen.names().contains(&name.to_string()));
    screen.key("delete");
    assert!(asks(screen));
    screen.click("Delete permanently");
    screen.wait("the item to go", |app| app.jobs.is_empty());
    assert!(screen.app.dialogs.is_empty());
}

#[test]
fn items_without_a_trash_are_deleted_from_every_list() {
    let mut screen = without_trash();
    for name in ["alpha.txt", "beta.txt"] {
        let path = screen.path(name);
        places::add_recent(&screen.app.env.recent_file, &path, "text/plain").unwrap();
    }
    go(&mut screen, Location::Recent);
    delete_shown(&mut screen, "alpha.txt");
    assert!(!screen.path("alpha.txt").exists());
    go(&mut screen, Location::Recent);
    assert_eq!(screen.names(), ["beta.txt"]);

    if tag(&screen, "beta.txt") {
        go(&mut screen, Location::Tag("red".into()));
        assert_eq!(screen.names(), ["beta.txt"]);
        delete_shown(&mut screen, "beta.txt");
        assert!(!screen.path("beta.txt").exists());
    }

    screen.go(screen.home());
    screen.key("ctrl+f");
    screen.write("letter");
    screen.wait("the result", |app| app.pane().len() == 1);
    delete_shown(&mut screen, "letter.txt");
    screen.wait("the results", |app| app.pane().is_empty());
    assert!(!screen.path("Documents/letter.txt").exists());
}

#[test]
fn items_without_a_trash_are_deleted_from_opened_folders() {
    let mut screen = on(details(), sample, |env| {
        env.trash = Trash::with("/proc/zestfiles/Trash".into(), Vec::new());
    });
    toggle(&mut screen, "Documents");
    delete_shown(&mut screen, "letter.txt");
    assert!(!rows(&screen).iter().any(|(_, name)| name == "letter.txt"));
    assert!(screen.path("Documents").exists());
    assert!(!screen.path("Documents/letter.txt").exists());
}

fn plugged_later() -> (Arc<Mutex<Vec<PathBuf>>>, Screen) {
    let mounted = Arc::new(Mutex::new(Vec::new()));
    let source = mounted.clone();
    let screen = on(plain(), sample, |env| {
        env.trash = Trash::following("/proc/zestfiles/Trash".into(), move || {
            source.lock().unwrap().clone()
        });
    });
    (mounted, screen)
}

#[test]
fn a_drive_that_was_mounted_later_does_not_offer_to_delete() {
    let (mounted, mut screen) = plugged_later();
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    assert!(asks(&screen));
    screen.key("escape");
    screen.wait("the job to stop", |app| app.jobs.is_empty());
    screen.app.toasts.clear();

    mounted.lock().unwrap().push(screen.home());
    screen.key("delete");
    assert!(screen.app.dialogs.is_empty());
    screen.wait("the trash", |app| app.jobs.is_empty());
    assert_eq!(screen.toasts(), ["1 item moved to trash"]);
    assert!(!screen.path("alpha.txt").exists());
    screen.click("Undo");
    screen.wait("the file", |app| app.jobs.is_empty());
    assert_eq!(text(screen.path("alpha.txt")), "alpha\n");

    screen.key("ctrl+f");
    screen.write("letter");
    screen.wait("the result", |app| app.pane().len() == 1);
    screen.click_file("letter.txt");
    screen.key("delete");
    assert!(screen.app.dialogs.is_empty());
    screen.wait("the trash", |app| app.jobs.is_empty());
    assert!(!screen.path("Documents/letter.txt").exists());
    assert_eq!(screen.app.env.trash.list().unwrap().len(), 1);

    mounted.lock().unwrap().clear();
    screen.key("escape");
    screen.click_file("beta.txt");
    screen.key("delete");
    assert!(asks(&screen) && screen.shows("Delete permanently"));
}

#[test]
fn a_drive_that_comes_while_the_question_is_shown_keeps_the_item() {
    let (mounted, mut screen) = plugged_later();
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    assert!(asks(&screen));
    mounted.lock().unwrap().push(screen.home());
    screen.click("Delete permanently");
    screen.wait("the trash", |app| app.jobs.is_empty());
    assert_eq!(screen.toasts(), ["1 item moved to trash"]);
    assert_eq!(screen.app.env.trash.list().unwrap().len(), 1);
}

const DELETE: &str = "Delete permanently";

#[test]
fn no_key_alone_deletes_for_good() {
    let mut screen = without_trash();
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("delete");
    for key in [
        "enter",
        "space",
        "delete",
        "shift+delete",
        "ctrl+enter",
        "shift+enter",
        "ctrl+a",
        "up",
        "down",
        "left",
        "right",
        "home",
        "end",
        "backspace",
        "d",
        "y",
        "f8",
        "shift+f8",
        "f10",
        "menu",
        "enter",
    ] {
        screen.key(key);
        assert!(asks(&screen) && screen.app.dialogs.len() == 1, "{key}");
        assert_eq!(screen.app.jobs.len(), 1, "{key}");
    }
    for name in [Named::Delete, Named::Enter, Named::Space, Named::Escape] {
        for _ in 0..5 {
            if name != Named::Escape {
                held(&mut screen, name);
                assert!(asks(&screen), "{name:?}");
            }
        }
    }
    screen.key("escape");
    screen.wait("the job to stop", |app| app.jobs.is_empty());
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.path("alpha.txt").exists() && screen.path("beta.txt").exists());
}

#[test]
fn deleting_for_good_by_key_needs_its_button() {
    for (key, first) in [("tab", "Cancel"), ("shift+tab", "Cancel")] {
        let mut screen = without_trash();
        screen.select(&["alpha.txt"]);
        screen.key("delete");
        screen.key(key);
        assert_eq!(stop_text(&mut screen).as_deref(), Some(first), "{key}");
        for name in [Named::Enter, Named::Space, Named::Delete] {
            held(&mut screen, name);
            assert!(asks(&screen), "{name:?}");
        }
        screen.key("enter");
        screen.wait("the job to stop", |app| app.jobs.is_empty());
        assert!(screen.path("alpha.txt").exists());
    }
    let mut screen = without_trash();
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    assert_eq!(round(&mut screen, "tab"), ["Cancel", DELETE]);
    reach(&mut screen, DELETE);
    for name in [Named::Enter, Named::Space, Named::Delete] {
        held(&mut screen, name);
        assert!(asks(&screen), "{name:?}");
    }
    screen.key("delete");
    assert!(asks(&screen));
    screen.key("enter");
    screen.wait("the file to go", |app| app.jobs.is_empty());
    assert!(!screen.path("alpha.txt").exists());
}

#[test]
fn a_held_delete_key_acts_once() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    screen.wait("the trash", |app| app.jobs.is_empty());
    screen.select(&["beta.txt"]);
    for _ in 0..5 {
        held(&mut screen, Named::Delete);
    }
    assert!(screen.app.jobs.is_empty() && screen.path("beta.txt").exists());
}

fn with_leftovers(home: &Path) {
    sample(home);
    write(home.join("Music").join(PART), "half");
    write(home.join("nas").join(PART), "half");
    write(home.join("locked").join(PART), "half");
}

fn offered(screen: &Screen) -> Vec<String> {
    let mut toasts = screen.toasts();
    toasts.retain(|text| text.contains("hidden item"));
    toasts
}

#[test]
fn leftovers_are_offered_where_they_can_be_removed() {
    let network = Arc::new(Network::default());
    network.remote("nas");
    let session = |_: &Path| Session::default();
    let mut screen = Screen::start_on(
        network,
        details(),
        session,
        with_leftovers,
        |_| {},
        |_| Start::default(),
    );
    let locked = screen.path("locked");
    lock(&locked);
    for folder in ["nas", "locked"] {
        toggle(&mut screen, folder);
        assert!(offered(&screen).is_empty(), "{folder}");
    }
    for folder in ["nas", "locked"] {
        screen.go(screen.path(folder));
        assert!(offered(&screen).is_empty(), "{folder}");
    }
    unlock(&locked);
    screen.go(screen.home());
    toggle(&mut screen, "Music");
    assert_eq!(
        offered(&screen),
        ["A stopped task left 1 hidden item in “Music”"]
    );
    screen.click("Remove…");
    assert!(screen.shows("Remove 1 leftover?") && screen.shows(PART));
    screen.click("Remove");
    screen.wait("the leftover to go", |app| app.jobs.is_empty());
    assert!(!screen.path("Music").join(PART).exists());
}

pub fn picking(config: Config, gate: &Gate, files: impl FnOnce(&Path)) -> Screen {
    let mut screen = Screen::start_in(
        config,
        Session::default(),
        files,
        |env| env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))])),
        |_| Start {
            choose: Some(Box::default()),
            ..Start::default()
        },
    );
    screen.send(Message::Opened(window::Id::unique()));
    screen
}

fn picking_busy(gate: &Gate) -> Screen {
    let mut screen = picking(plain(), gate, |home| {
        sample(home);
        bundle(home, "secret.zip", Some("sesame"));
    });
    screen.impatient = true;
    start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the drive", |screen| {
        screen.shows("Writing to the drive")
    });
    screen
}

pub fn accept(screen: &mut Screen, name: &str) {
    screen.select(&[name]);
    screen.click("Open");
    pump(screen, "the question", |screen| {
        screen.shows("Close the window?")
    });
}

pub fn leave(screen: &mut Screen) {
    pump(screen, "the end of the program", |screen| screen.exited);
    assert!(opened(screen).is_empty());
}

#[test]
fn the_file_chooser_waits_for_its_tasks_instead_of_a_small_window() {
    let gate = Gate::new();
    let mut screen = picking_busy(&gate);
    accept(&mut screen, "beta.txt");
    assert!(!screen.shows("Keep running") && !screen.shows_part("small window"));
    screen.key("enter");
    assert!(screen.shows("Waiting for 1 task"));
    for key in ["enter", "space", "delete", "ctrl+a"] {
        screen.key(key);
        assert!(screen.shows("Waiting for 1 task"), "{key}");
    }
    assert!(!screen.exited);
    gate.release();
    leave(&mut screen);
    assert_eq!(chosen(&screen), [screen.path("beta.txt")]);
    assert!(screen.path("Music/alpha.txt").exists());
}

#[test]
fn waiting_in_the_file_chooser_can_be_ended() {
    let gate = Gate::new();
    let mut screen = picking_busy(&gate);
    accept(&mut screen, "beta.txt");
    screen.click("Close when finished");
    screen.click("Keep open");
    assert!(screen.app.dialogs.is_empty());
    screen.send(Message::CloseRequested);
    screen.click("Close when finished");
    screen.click("Stop and close");
    gate.release();
    leave(&mut screen);
    assert_eq!(answer(&screen), None);

    let gate = Gate::new();
    let mut screen = picking_busy(&gate);
    accept(&mut screen, "beta.txt");
    screen.key("enter");
    screen.click("Stop and close");
    gate.release();
    leave(&mut screen);
    assert_eq!(chosen(&screen), [screen.path("beta.txt")]);
}

#[test]
fn the_file_chooser_stops_its_tasks_when_the_program_is_gone() {
    let gate = Gate::new();
    let mut screen = picking_busy(&gate);
    accept(&mut screen, "beta.txt");
    screen.key("enter");
    screen.send(Message::Chooser(ChooserMessage::Abandoned));
    gate.release();
    leave(&mut screen);
    assert_eq!(answer(&screen), None);

    let mut screen = picking(plain(), &Gate::new(), sample);
    let job = zestfiles::app::jobs::Job::new(
        1,
        "Stuck".into(),
        JobSpec::EmptyTrash,
        std::time::Instant::now(),
    );
    screen.app.jobs.push(job.0);
    screen.send(Message::Chooser(ChooserMessage::Abandoned));
    assert!(!screen.exited);
    screen.later(Duration::from_millis(4500));
    assert!(screen.exited);
}

#[test]
fn a_failed_task_keeps_the_file_chooser_open() {
    let gate = Gate::new();
    let mut screen = picking_busy(&gate);
    let archive = screen.path("alpha.txt");
    accept(&mut screen, "beta.txt");
    screen.key("enter");
    screen.app.start_job(JobSpec::Extract {
        archive,
        destination: Destination::Here,
        password: None,
        trash: false,
    });
    pump(&mut screen, "the failure", |screen| {
        screen.app.jobs.len() == 1
    });
    screen.later(Duration::from_secs(60));
    assert!(!screen.toasts().is_empty());
    gate.release();
    pump(&mut screen, "the copy", |screen| screen.app.jobs.is_empty());
    assert!(!screen.exited && screen.app.dialogs.is_empty());
    screen.key("escape");
    leave(&mut screen);
    assert_eq!(answer(&screen), None);
}

fn asks_password(screen: &Screen) -> bool {
    matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Password(Password { busy: false, .. }))
    )
}

fn extract_locked(screen: &mut Screen) {
    let archive = screen.path("secret.zip");
    screen.app.start_job(JobSpec::Extract {
        archive,
        destination: Destination::Folder(screen.path("Documents")),
        password: None,
        trash: false,
    });
    pump(screen, "the password", |screen| asks_password(screen));
}

#[test]
fn a_password_is_asked_while_the_file_chooser_waits() {
    let gate = Gate::new();
    let mut screen = picking_busy(&gate);
    extract_locked(&mut screen);
    screen.send(Message::CloseRequested);
    screen.key("enter");
    assert!(asks_password(&screen));
    gate.release();
    pump(&mut screen, "the copy", |screen| screen.app.jobs.is_empty());
    assert!(!screen.exited);
    screen.write("sesame");
    screen.key("enter");
    leave(&mut screen);
    assert!(screen.path("Documents/top.txt").exists());
}

#[test]
fn a_password_is_asked_in_the_small_window() {
    let gate = Gate::new();
    let mut screen = on(
        plain(),
        |home| {
            sample(home);
            bundle(home, "secret.zip", Some("sesame"));
        },
        |env| env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))])),
    );
    screen.impatient = true;
    start_copy(&mut screen, "alpha.txt", "Music");
    extract_locked(&mut screen);
    screen.send(Message::CloseRequested);
    screen.click("Keep running");
    assert!(asks_password(&screen));
    let window = iced::Rectangle::with_size(screen.app.window);
    for label in ["Cancel", "Extract"] {
        let button = screen.text_at(label);
        assert!(button.is_within(&window), "{label} {button:?}");
    }
    gate.release();
    pump(&mut screen, "the copy", |screen| screen.app.jobs.is_empty());
    assert!(!screen.exited);
    screen.write("sesame");
    screen.key("enter");
    pump(&mut screen, "the end of the program", |screen| {
        screen.exited
    });
    assert!(screen.path("Documents/top.txt").exists());
}

pub fn stuck(screen: &mut Screen) {
    let job = zestfiles::app::jobs::Job::new(
        1,
        "Stuck".into(),
        JobSpec::EmptyTrash,
        std::time::Instant::now(),
    );
    screen.app.jobs.push(job.0);
    screen.send(Message::CloseRequested);
    screen.click("Keep running");
    assert!(screen.app.leaving.small);
}

#[test]
fn the_small_window_leaves_drives_and_the_trash_to_others() {
    let mut screen = cleaned(0, 0);
    screen.app.config.behaviour.trash_days = 30;
    devices(&mut screen, &[]);
    stuck(&mut screen);
    let before = screen.performed.len();
    screen.send(Message::Focused(true));
    devices(&mut screen, &[stick("sdb", 1, "Photos")]);
    assert!(asks_to_clean(&screen).is_none() && screen.toasts().is_empty());
    assert!(
        !screen.performed[before..]
            .iter()
            .any(|effect| matches!(effect, Effect::Drives(_) | Effect::OldTrash { .. }))
    );
    screen.click("Show files");
    screen.send(Message::Focused(true));
    assert!(asks_to_clean(&screen).is_some());
}

#[test]
fn nothing_is_dropped_on_the_small_window() {
    let mut screen = Screen::new();
    stuck(&mut screen);
    let paths = vec![screen.path("Documents/letter.txt")];
    screen.send(Message::Drag(DragMessage::Drop {
        point: Point::new(200.0, 100.0),
        paths,
        action: DropAction::Copy,
    }));
    assert_eq!(screen.app.jobs.len(), 1);
    assert!(screen.app.menu.is_none());
    assert!(!screen.path("letter.txt").exists());
}

#[test]
fn a_place_from_a_message_shows_the_files_again() {
    let mut screen = Screen::new();
    stuck(&mut screen);
    let music = screen.path("Music");
    screen.send(Message::Go(
        zestfiles::app::message::OpenIn::Here,
        Location::Path(music.clone()),
    ));
    assert_eq!(opened(&screen), [true, false]);
    assert_eq!(screen.app.pane().folder(), Some(music.as_path()));
}
