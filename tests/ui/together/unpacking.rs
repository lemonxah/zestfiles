use super::tag;
use crate::archives::{self, bundle, cached};
use crate::bus::{Bus, Note};
use crate::jobs::{Gate, asks, listing, mounted, on, opened, pump, small, start_copy, usb, waits};
use crate::support::{Screen, plain};
use std::path::Path;
use std::time::Duration;
use zestfiles::app::archives::Purpose;
use zestfiles::app::effect::{Effect, Env, JobSpec};
use zestfiles::app::message::Message;
use zestfiles::ui::jobs;
use zestfiles_core::archive::{Choice, Compression, Destination, Format};
use zestfiles_core::config::KeepAwake;
use zestfiles_core::drives::Place;
use zestfiles_core::tags::Change;

fn both(home: &Path) {
    archives::files(home);
    let songs = home.join("Music/songs.zip");
    std::fs::copy(home.join("bundle.zip"), songs).unwrap();
    bundle(home, "secret.zip", Some("sesame"));
}

fn with(change: impl FnOnce(&mut Env)) -> Screen {
    on(plain(), both, change)
}

fn full(free: u64) -> Screen {
    with(|env| env.drives = mounted(vec![(env.home.join("Music"), small("ext4", free))]))
}

fn cache_of(place: Place) -> Screen {
    with(|env| {
        let folder = env.archives.folder().to_path_buf();
        env.drives = mounted(vec![(folder, place)]);
    })
}

fn slow(gate: &Gate) -> Screen {
    let mut screen =
        with(|env| env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("vfat"))])));
    screen.impatient = true;
    screen
}

fn browse(screen: &mut Screen, name: &str) {
    screen.open_file(name);
    screen.wait("the archive", |app| app.pane().len() == 2);
}

fn take_to_music(screen: &mut Screen) {
    screen.menu_on("docs");
    screen.choose("Extract to…");
    screen.click("Music");
    screen.click("Copy here");
}

fn extract(screen: &mut Screen, name: &str, folder: &str) -> u64 {
    let id = screen.app.start_job(JobSpec::Extract {
        archive: screen.path(name),
        destination: Destination::Folder(screen.path(folder)),
        password: None,
        trash: false,
    });
    screen.app.jobs.last_mut().unwrap().started -= Duration::from_secs(1);
    screen.pump();
    id
}

fn docs(screen: &Screen, purpose: Purpose) -> JobSpec {
    JobSpec::Unpack {
        choice: Choice {
            archive: screen.path("bundle.zip"),
            inside: "".into(),
            names: vec!["docs".into()],
            bytes: 12,
        },
        password: None,
        purpose,
    }
}

fn unpack(screen: &mut Screen, purpose: Purpose) -> u64 {
    let spec = docs(screen, purpose);
    let id = screen.app.start_job(spec);
    screen.app.jobs.last_mut().unwrap().started -= Duration::from_secs(1);
    screen.pump();
    id
}

#[test]
fn extracting_without_enough_space_asks_first() {
    let mut screen = full(11);
    screen.go(screen.path("Music"));
    screen.click_file("songs.zip");
    screen.key("ctrl+e");
    assert!(screen.shows("Not enough space in “Music”"));
    assert!(screen.shows("15 B are needed and 11 B are free, 4 B are missing."));
    screen.key("enter");
    assert!(asks(&screen), "enter must not start it");
    screen.key("escape");
    screen.wait("the end", |app| app.jobs.is_empty());
    assert_eq!(listing(screen.path("Music")), ["songs.zip"]);
    assert!(screen.toasts()[0].ends_with("was cancelled"));
    screen.key("ctrl+e");
    screen.click("Extract anyway");
    screen.wait("the end", |app| app.jobs.is_empty());
    assert_eq!(listing(screen.path("Music")), ["songs", "songs.zip"]);
}

#[test]
fn items_of_an_archive_are_counted_alone_for_the_space() {
    let mut screen = full(10);
    browse(&mut screen, "bundle.zip");
    take_to_music(&mut screen);
    assert!(screen.shows("Not enough space in “Music”"));
    assert!(screen.shows("12 B are needed and 10 B are free, 2 B are missing."));
    screen.key("escape");
    screen.wait("the end", |app| app.jobs.is_empty());
    assert_eq!(listing(screen.path("Music")), ["songs.zip"]);
    take_to_music(&mut screen);
    screen.click("Extract anyway");
    screen.wait("the end", |app| app.jobs.is_empty());
    assert_eq!(listing(screen.path("Music")), ["docs", "songs.zip"]);

    let mut screen = full(12);
    browse(&mut screen, "bundle.zip");
    take_to_music(&mut screen);
    screen.wait("the end", |app| app.jobs.is_empty());
    assert_eq!(listing(screen.path("Music")), ["docs", "songs.zip"]);
}

#[test]
fn the_private_folder_for_opened_items_is_checked_too() {
    let mut screen = cache_of(small("ext4", 2));
    browse(&mut screen, "bundle.zip");
    screen.click_file("docs");
    screen.key("ctrl+c");
    assert!(asks(&screen));
    assert!(screen.shows_part("Not enough space in “") && screen.shows("Extract anyway"));
    screen.key("escape");
    screen.wait("the end", |app| app.jobs.is_empty());
    assert!(screen.app.clipboard.is_none());
    screen.open_file("top.txt");
    assert!(asks(&screen));
    screen.click("Extract anyway");
    screen.wait("the end", |app| app.jobs.is_empty());
    assert_eq!(archives::opened(&screen).len(), 1);
}

#[test]
fn extracting_waits_for_other_tasks_on_the_same_stick() {
    let gate = Gate::new();
    let mut screen = slow(&gate);
    start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the drive", |screen| {
        screen.shows("Writing to the drive")
    });
    let id = extract(&mut screen, "bundle.zip", "Music");
    waits(&mut screen, id);
    screen.click_id(jobs::cancel_id(id));
    let folder = screen.path("Music");
    let id = unpack(&mut screen, Purpose::Folder(folder));
    waits(&mut screen, id);
    assert!(!screen.path("Music/docs").exists());
    gate.release();
    pump(&mut screen, "the end", |screen| screen.app.jobs.is_empty());
    assert!(screen.path("Music/docs/one.txt").exists());
}

#[test]
fn archives_end_when_the_drive_has_written_them() {
    let gate = Gate::new();
    let mut screen = slow(&gate);
    let compress = JobSpec::Compress {
        sources: vec![screen.path("Documents")],
        target: screen.path("Music/new.zip"),
        compression: Compression {
            format: Format::Zip,
            level: None,
            password: None,
        },
    };
    let writes = |screen: &mut Screen, id: u64| {
        pump(screen, "the drive", |screen| {
            screen.shows("Writing to the drive")
        });
        screen.click_id(jobs::cancel_id(id));
        pump(screen, "the end", |screen| screen.app.jobs.is_empty());
        assert_eq!(
            screen.toasts(),
            ["The drive may still be writing. Eject it before you remove it"]
        );
        screen.app.toasts.clear();
    };
    let folder = screen.path("Music");
    let id = unpack(&mut screen, Purpose::Folder(folder));
    writes(&mut screen, id);
    assert!(screen.path("Music/docs/one.txt").exists());

    let id = extract(&mut screen, "bundle.zip", "Music");
    writes(&mut screen, id);
    assert!(screen.path("Music/top.txt").exists());

    let id = screen.app.start_job(compress);
    screen.app.jobs[0].started -= Duration::from_secs(1);
    screen.pump();
    writes(&mut screen, id);
    assert!(screen.path("Music/new.zip").exists());
    gate.release();
}

#[test]
fn an_item_that_is_being_opened_does_not_keep_the_window() {
    let mut screen = cache_of(small("ext4", 2));
    browse(&mut screen, "bundle.zip");
    screen.open_file("top.txt");
    assert!(asks(&screen));
    screen.send(Message::CloseRequested);
    screen.wait("the end of the program", |app| app.jobs.is_empty());
    assert!(screen.exited && opened(&screen).is_empty());
    assert!(archives::opened(&screen).is_empty() && screen.toasts().is_empty());
}

#[test]
fn an_item_that_is_being_copied_stays_out_of_the_small_window() {
    let gate = Gate::new();
    let mut screen = with(|env| {
        let folder = env.archives.folder().to_path_buf();
        env.drives = gate.drives(mounted(vec![
            (env.home.join("Music"), usb("ext4")),
            (folder, small("ext4", 2)),
        ]));
    });
    browse(&mut screen, "bundle.zip");
    screen.click_file("docs");
    screen.impatient = true;
    start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the drive", |screen| {
        screen.shows("Writing to the drive")
    });
    screen.key("ctrl+c");
    pump(&mut screen, "the question", |screen| asks(screen));
    screen.send(Message::CloseRequested);
    assert!(screen.shows("1 task is still running."));
    screen.key("escape");
    assert!(asks(&screen) && screen.app.jobs.len() == 2);
    screen.send(Message::CloseRequested);
    screen.click("Keep running");
    pump(&mut screen, "the copy alone", |screen| {
        screen.app.jobs.len() == 1
    });
    assert_eq!(screen.app.title(), "1 task — zestfiles");
    assert!(screen.app.dialogs.is_empty() && screen.toasts().is_empty());
    assert!(screen.app.clipboard.is_none());
    gate.release();
    pump(&mut screen, "the end of the program", |screen| {
        screen.exited
    });
    assert!(cached(&screen).is_empty());
}

#[test]
fn long_tasks_of_archives_and_tags_are_announced() {
    let Some(bus) = Bus::start(&[]) else {
        return;
    };
    let mut screen = with(|env| env.buses.session = bus.address());
    let note = |title: &str, text: &str| Note {
        title: title.into(),
        text: text.into(),
    };
    let long = |screen: &mut Screen| {
        screen.app.jobs[0].started -= Duration::from_secs(60);
        screen.pump();
        screen.settle();
        screen.app.dialogs.clear();
        let notes = bus.notes();
        notes.last().cloned()
    };
    screen.send(Message::Focused(false));
    let locked = JobSpec::Extract {
        archive: screen.path("secret.zip"),
        destination: Destination::Here,
        password: None,
        trash: false,
    };
    screen.app.start_job(locked);
    assert_eq!(
        long(&mut screen),
        Some(note("Waiting for an answer", "Extract “secret.zip”"))
    );

    let spec = docs(&screen, Purpose::Clipboard);
    screen.app.start_job(spec);
    assert_eq!(long(&mut screen), Some(note("Finished", "Extract “docs”")));
    assert!(screen.app.clipboard.is_some());

    if tag(&screen, "beta.txt") {
        let retag = JobSpec::Retag {
            change: Change::Remove("red".into()),
            known: vec![screen.home()],
        };
        screen.app.start_job(retag);
        assert_eq!(long(&mut screen).unwrap().title, "Finished");
    }
}

#[test]
fn the_computer_stays_awake_while_items_are_extracted() {
    let gate = Gate::new();
    let mut screen = slow(&gate);
    screen.app.config.behaviour.keep_awake = KeepAwake::Computer;
    let folder = screen.path("Music");
    unpack(&mut screen, Purpose::Folder(folder));
    pump(&mut screen, "the drive", |screen| {
        screen.app.jobs[0].progress.writing
    });
    screen.app.jobs[0].started -= Duration::from_secs(5);
    screen.send(Message::Tick);
    assert!(screen.did(|effect| matches!(effect, Effect::KeepAwake(KeepAwake::Computer))));
    gate.release();
    pump(&mut screen, "the end", |screen| screen.app.jobs.is_empty());
    screen.send(Message::Tick);
    assert!(screen.did(|effect| matches!(effect, Effect::KeepAwake(KeepAwake::No))));
}
