use super::jobs::{accept, leave, picking, stuck};
use crate::archives;
use crate::chooser::chosen;
use crate::jobs::{Gate, busy, opened, pump, queued_pair, running, start_copy, text, usb, waits};
use crate::keys::{focused_in, held, reach, reach_id, stop, stop_text};
use crate::paste::go;
use crate::support::{Screen, plain};
use iced::keyboard::key::Named;
use iced::widget::Id;
use std::time::Duration;
use zestfiles::app::message::Message;
use zestfiles::app::{ToastKind, ids};
use zestfiles::ui::focus::Part;
use zestfiles::ui::jobs;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::session::{self, SavedTab, Session};

fn focused_on(screen: &mut Screen, id: Id) -> bool {
    let place = screen.bounds(id);
    stop(screen).is_some_and(|stop| place.contains(stop.center()))
}

fn visit(screen: &mut Screen, name: &str) {
    let folder = screen.path(name);
    go(screen, Location::Path(folder));
}

fn saved(screen: &Screen) -> Session {
    if !screen.exited {
        screen.runtime.finish();
    }
    session::load(&screen.app.env.session_file)
}

#[test]
fn the_small_window_is_worked_by_key() {
    let mut screen = Screen::new();
    stuck(&mut screen);
    screen.app.jobs[0].started -= Duration::from_secs(1);
    screen.send(Message::Nothing);
    assert_eq!(stop(&mut screen), None);
    screen.key("tab");
    assert!(focused_on(&mut screen, jobs::pause_id(1)));
    screen.key("enter");
    assert!(screen.app.jobs[0].paused && screen.shows("Paused"));
    screen.key("space");
    assert!(!screen.app.jobs[0].paused);
    screen.key("right");
    assert!(focused_on(&mut screen, jobs::cancel_id(1)));
    screen.key("tab");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Show files"));
    screen.key("tab");
    assert!(focused_on(&mut screen, jobs::pause_id(1)));
    for key in ["ctrl+a", "delete", "shift+delete", "ctrl+t", "f2", "f9"] {
        screen.key(key);
    }
    held(&mut screen, Named::Delete);
    assert!(screen.app.dialogs.is_empty() && screen.app.jobs.len() == 1);
    assert_eq!(screen.app.tabs.len(), 1);

    screen.key("escape");
    assert_eq!(stop(&mut screen), None);
    assert!(screen.app.leaving.small && !screen.exited);
    screen.key("shift+tab");
    screen.key("shift+tab");
    assert_eq!(stop_text(&mut screen).as_deref(), Some("Show files"));
    screen.key("ctrl+q");
    assert!(screen.shows("Close the window?"));
    assert!(screen.has_focus(&ids::nothing()) || stop(&mut screen).is_none());
    screen.key("escape");
    assert!(screen.app.dialogs.is_empty() && screen.app.leaving.small);
    reach(&mut screen, "Show files");
    screen.key("enter");
    assert!(!screen.app.leaving.small && screen.shows("alpha.txt"));
    assert_eq!(opened(&screen), [true, false]);
}

#[test]
fn messages_in_the_small_window_are_reached_by_key() {
    let mut screen = Screen::new();
    stuck(&mut screen);
    screen.key("f8");
    assert!(focused_in(&mut screen, Part::Jobs));
    screen.key("f8");
    assert_eq!(stop(&mut screen), None);
    screen.app.toast(ToastKind::Error, "It failed");
    screen.send(Message::Nothing);
    screen.key("shift+f8");
    assert!(focused_in(&mut screen, Part::Notices));
    screen.key("shift+f8");
    assert!(focused_in(&mut screen, Part::Jobs));
    screen.key("f8");
    screen.key("enter");
    assert!(screen.toasts().is_empty() && screen.app.leaving.small);
}

#[test]
fn a_waiting_task_is_started_by_key_in_the_small_window() {
    let gate = Gate::new();
    let (mut screen, first, second) = queued_pair(plain(), &gate, usb("ext4"));
    waits(&mut screen, second);
    screen.key("ctrl+q");
    screen.key("enter");
    assert!(screen.app.leaving.small && screen.shows("2 tasks"));
    reach(&mut screen, "Start now");
    screen.key("enter");
    pump(&mut screen, "the second job", |screen| {
        screen.path("Music/beta.txt").exists()
    });
    assert!(running(&screen, first));
    reach_id(&mut screen, jobs::cancel_id(first));
    gate.release();
    pump(&mut screen, "the end of the program", |screen| {
        screen.exited
    });
}

#[test]
fn the_session_is_saved_when_the_window_gets_small() {
    let gate = Gate::new();
    let (mut screen, _) = busy(&gate, None);
    let size = screen.app.window;
    visit(&mut screen, "Documents");
    screen.command(Command::NewTab);
    visit(&mut screen, "Pictures");
    screen.send(Message::CloseRequested);
    screen.click("Keep running");
    assert!(screen.app.window.width < size.width);
    let kept = saved(&screen);
    let folders = |session: &Session| {
        let tabs = session.tabs.iter();
        tabs.map(|tab| tab.location.clone()).collect::<Vec<_>>()
    };
    let expected = ["Documents", "Pictures"].map(|name| screen.path(name).display().to_string());
    assert_eq!(folders(&kept), expected);
    assert_eq!((kept.width, kept.height), (size.width, size.height));
    assert_eq!(kept.active, 1);

    let other = Session {
        width: 777.0,
        tabs: vec![SavedTab {
            location: screen.path("Music").display().to_string(),
            split: None,
        }],
        ..Session::default()
    };
    session::save(&screen.app.env.session_file, &other).unwrap();
    gate.release();
    pump(&mut screen, "the end of the program", |screen| {
        screen.exited
    });
    let kept = saved(&screen);
    assert_eq!((kept.width, folders(&kept)), (777.0, folders(&other)));
}

#[test]
fn shown_files_are_saved_like_before() {
    let gate = Gate::new();
    let (mut screen, _) = busy(&gate, None);
    let size = screen.app.window;
    screen.send(Message::CloseRequested);
    screen.click("Keep running");
    session::save(&screen.app.env.session_file, &Session::default()).unwrap();
    screen.click("Show files");
    visit(&mut screen, "Music");
    gate.release();
    pump(&mut screen, "the copy", |screen| screen.app.jobs.is_empty());
    assert!(!screen.exited);
    screen.send(Message::CloseRequested);
    assert!(screen.exited);
    let kept = saved(&screen);
    assert_eq!((kept.width, kept.height), (size.width, size.height));
    assert_eq!(
        kept.tabs[0].location,
        screen.path("Music").display().to_string()
    );
}

#[test]
fn an_extraction_in_the_file_chooser_ends_before_the_window_closes() {
    let gate = Gate::new();
    let mut screen = picking(plain(), &gate, archives::files);
    std::fs::copy(screen.path("bundle.zip"), screen.path("Music/songs.zip")).unwrap();
    let music = screen.path("Music");
    screen.go(&music);
    screen.click_file("songs.zip");
    screen.impatient = true;
    screen.key("ctrl+e");
    pump(&mut screen, "the drive", |screen| {
        screen.app.jobs.iter().any(|job| job.progress.writing)
    });
    accept(&mut screen, "songs.zip");
    screen.key("enter");
    assert!(screen.shows("Waiting for 1 task") && !screen.app.leaving.small);
    gate.release();
    leave(&mut screen);
    assert_eq!(chosen(&screen), [screen.path("Music/songs.zip")]);
    assert_eq!(text(screen.path("Music/songs/top.txt")), "top");
}

#[test]
fn a_folder_is_made_at_once_while_the_file_chooser_has_a_task() {
    let gate = Gate::new();
    let mut screen = picking(plain(), &gate, crate::support::sample);
    screen.impatient = true;
    start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the drive", |screen| {
        screen.shows("Writing to the drive")
    });
    screen.key("ctrl+shift+n");
    screen.write("Fresh");
    screen.send(Message::CloseRequested);
    assert!(screen.shows("Close the window?"));
    screen.key("escape");
    screen.write("er");
    screen.key("enter");
    pump(&mut screen, "the folder", |screen| {
        screen.path("Fresher").exists()
    });
    assert!(screen.app.jobs.len() == 1 && !screen.exited);
    screen.send(Message::CloseRequested);
    screen.click("Stop and close");
    gate.release();
    leave(&mut screen);
    assert!(screen.path("Fresher").is_dir());
}
