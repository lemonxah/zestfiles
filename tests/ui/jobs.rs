use crate::bus::{Bus, Note};
use crate::dialogs::{Opening, awkward, dialogs_fit, show};
use crate::support::{PATIENCE, Screen, plain, sample, write};
use std::fs::{File, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use zestfiles::app::again::GoOn;
use zestfiles::app::dialog::{Confirm, Dialog};
use zestfiles::app::effect::{Effect, Env, JobSpec};
use zestfiles::app::jobs::Job;
use zestfiles::app::message::{DropAction, JobMessage, Message};
use zestfiles::app::questions::Asking;
use zestfiles::app::{Start, ids};
use zestfiles::ui::{jobs, toasts};
use zestfiles_core::archive::{Compression, Format};
use zestfiles_core::clipboard::Files;
use zestfiles_core::config::{Config, KeepAwake, OneAtATime};
use zestfiles_core::devices::Usage;
use zestfiles_core::drives::{Drives, Place};
use zestfiles_core::keymap::Command;
use zestfiles_core::ops::{Again, Question};
use zestfiles_core::session::Session;
use zestfiles_core::trash::Trash;

pub fn drive(kind: &str) -> Place {
    Place {
        id: "stick".into(),
        file_system: kind.into(),
        disks: vec!["sdx".into()],
        ..Place::default()
    }
}

pub fn small(kind: &str, free: u64) -> Place {
    Place {
        usage: Some(Usage {
            total: 1 << 40,
            free,
            available: free,
        }),
        ..drive(kind)
    }
}

pub fn usb(kind: &str) -> Place {
    Place {
        removable: true,
        ..drive(kind)
    }
}

pub fn mounted(folders: Vec<(PathBuf, Place)>) -> Drives {
    Drives::with(move |path| {
        folders
            .iter()
            .find(|(folder, _)| path.starts_with(folder))
            .map(|(_, place)| place.clone())
            .or_else(|| {
                Some(Place {
                    id: "home".into(),
                    file_system: "ext4".into(),
                    disks: vec!["nvme0n1".into()],
                    ..Place::default()
                })
            })
    })
}

pub fn on(config: Config, files: impl FnOnce(&Path), change: impl FnOnce(&mut Env)) -> Screen {
    Screen::start_in(config, Session::default(), files, change, |_| {
        Start::default()
    })
}

pub fn with_drive(place: Place, files: impl FnOnce(&Path)) -> Screen {
    on(
        plain(),
        |home| {
            sample(home);
            files(home);
        },
        |env| env.drives = mounted(vec![(env.home.join("Music"), place)]),
    )
}

pub fn paste(screen: &mut Screen, names: &[&str], key: &str) {
    screen.select(names);
    screen.key(key);
    screen.go(screen.path("Music"));
    screen.key("ctrl+v");
}

pub fn text(path: impl AsRef<Path>) -> String {
    std::fs::read_to_string(path).unwrap()
}

pub fn asks(screen: &Screen) -> bool {
    matches!(screen.app.dialogs.last(), Some(Dialog::Question(_)))
}

pub fn listing(folder: impl AsRef<Path>) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .map(|item| item.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_copy_without_enough_space_asks_first() {
    let mut screen = with_drive(small("ext4", 1000), |home| {
        write(home.join("film.mkv"), vec![7; 9000]);
    });
    paste(&mut screen, &["film.mkv"], "ctrl+c");
    assert!(screen.shows("Not enough space in “Music”"));
    assert!(screen.shows("8.79 KiB are needed and 1000 B are free, 7.81 KiB are missing."));
    screen.key("enter");
    assert!(asks(&screen), "enter must not start the copy");
    screen.key("escape");
    screen.wait("the copy to stop", |app| app.jobs.is_empty());
    assert!(!screen.path("Music/film.mkv").exists());
    assert!(
        screen
            .toasts()
            .iter()
            .any(|text| text.ends_with("was cancelled"))
    );

    screen.key("ctrl+v");
    screen.click("Copy anyway");
    assert_eq!(
        std::fs::read(screen.path("Music/film.mkv")).unwrap().len(),
        9000
    );
    screen.key("ctrl+z");
    assert!(screen.app.jobs.is_empty() && !asks(&screen));
}

#[test]
fn files_that_fat_cannot_hold_are_named_and_skipped() {
    let mut screen = with_drive(drive("vfat"), |home| {
        write(home.join("disc/readme"), "r");
        let file = std::fs::File::create(home.join("disc/film.iso")).unwrap();
        file.set_len(5_000_000_000).unwrap();
    });
    paste(&mut screen, &["disc"], "ctrl+c");
    assert!(screen.shows("“film.iso” is too large for FAT32"));
    assert!(screen.shows("film.iso"));
    assert!(screen.shows("4.66 GiB"));
    assert!(!screen.path("Music/disc").exists());
    screen.click("Skip this file");
    screen.wait("the copy", |app| app.jobs.is_empty());
    assert_eq!(listing(screen.path("Music/disc")), ["readme"]);
}

#[test]
fn names_that_a_drive_refuses_can_be_changed_for_all() {
    let mut screen = with_drive(drive("exfat"), |home| {
        for name in ["trip/12:30.txt", "trip/what?.txt", "trip/plain.txt"] {
            write(home.join(name), name);
        }
    });
    paste(&mut screen, &["trip"], "ctrl+c");
    assert!(screen.shows("“12:30.txt” is not allowed on exFAT"));
    assert!(screen.shows("The name cannot be used because it contains :."));
    assert!(!screen.shows("Keep the name"));
    screen.click_id(ids::dialog_part("name"));
    screen.key("ctrl+a");
    screen.write("a?");
    assert!(screen.shows("This name is not allowed either, it contains ?"));
    screen.key("enter");
    assert!(asks(&screen));
    screen.key("ctrl+a");
    screen.write("noon.txt");
    screen.click("Do this for all");
    screen.key("enter");
    screen.wait("the copy", |app| app.jobs.is_empty());
    let copy = screen.path("Music/trip");
    assert_eq!(listing(&copy), ["noon.txt", "plain.txt", "what_.txt"]);
    assert_eq!(text(copy.join("noon.txt")), "trip/12:30.txt");
}

#[test]
fn a_refused_name_can_be_skipped_or_kept() {
    let mut screen = with_drive(drive("ntfs3"), |home| {
        write(home.join("a:1"), "1");
        write(home.join("b:2"), "2");
    });
    paste(&mut screen, &["a:1", "b:2"], "ctrl+c");
    assert!(screen.shows("“a:1” is not allowed on NTFS"));
    screen.click("Skip");
    assert!(screen.shows("“b:2” is not allowed on NTFS"));
    screen.click("Keep the name");
    screen.wait("the copy", |app| app.jobs.is_empty());
    assert_eq!(listing(screen.path("Music")), ["b:2"]);
}

pub fn without_trash() -> Screen {
    on(plain(), sample, |env| {
        env.trash = Trash::with(PathBuf::from("/proc/zestfiles/Trash"), Vec::new());
    })
}

#[test]
fn a_drive_without_a_trash_offers_to_delete() {
    let mut screen = without_trash();
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    assert!(screen.shows("“alpha.txt” cannot be moved to the trash"));
    assert!(!screen.shows("Skip"));
    for key in ["enter", "space", "enter"] {
        screen.key(key);
        assert!(asks(&screen), "{key} must not delete");
    }
    assert!(screen.path("alpha.txt").exists());
    screen.key("escape");
    screen.wait("the job to stop", |app| app.jobs.is_empty());
    assert!(screen.path("alpha.txt").exists());

    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("delete");
    assert!(screen.shows("2 items cannot be moved to the trash"));
    assert!(screen.shows("beta.txt"));
    screen.click("Delete permanently");
    screen.wait("the files to go", |app| app.jobs.is_empty());
    assert_eq!(screen.app.dialogs.len(), 0);
    assert!(!screen.path("alpha.txt").exists() && !screen.path("beta.txt").exists());
    assert!(screen.path("gamma.md").exists());
}

#[test]
fn a_question_goes_away_with_its_job() {
    let mut screen = without_trash();
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    assert!(asks(&screen));
    let id = screen.app.jobs[0].id;
    screen.send(Message::Job(id, JobMessage::Cancel));
    screen.wait("the job to stop", |app| app.jobs.is_empty());
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.path("alpha.txt").exists());
}

pub struct Gate {
    pub open: Arc<AtomicBool>,
    pub calls: Arc<AtomicUsize>,
}

impl Gate {
    pub fn new() -> Self {
        Self {
            open: Arc::default(),
            calls: Arc::default(),
        }
    }

    pub fn drives(&self, drives: Drives) -> Drives {
        let (open, calls) = (self.open.clone(), self.calls.clone());
        drives.syncing(move |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            let started = Instant::now();
            while !open.load(Ordering::SeqCst) && started.elapsed() < PATIENCE {
                std::thread::sleep(Duration::from_millis(2));
            }
            Ok(())
        })
    }

    pub fn release(&self) {
        self.open.store(true, Ordering::SeqCst);
    }
}

pub fn pump(screen: &mut Screen, what: &str, check: impl Fn(&mut Screen) -> bool) {
    let started = Instant::now();
    while !check(screen) {
        assert!(started.elapsed() < PATIENCE, "waited for {what}");
        screen.pump();
        std::thread::sleep(Duration::from_millis(2));
    }
}

pub fn slow_stick(gate: &Gate) -> Screen {
    let mut screen = on(plain(), sample, |env| {
        env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("vfat"))]));
    });
    screen.impatient = true;
    screen
}

pub fn start_copy(screen: &mut Screen, name: &str, folder: &str) -> u64 {
    let spec = JobSpec::Transfer {
        action: DropAction::Copy,
        sources: vec![screen.path(name)],
        folder: screen.path(folder),
    };
    let id = screen.app.start_job(spec);
    screen.app.jobs.last_mut().unwrap().started -= Duration::from_secs(1);
    screen.pump();
    id
}

#[test]
fn a_copy_to_a_stick_ends_when_the_drive_has_written_it() {
    let gate = Gate::new();
    let mut screen = slow_stick(&gate);
    let id = start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the drive", |screen| {
        screen.shows("Writing to the drive")
    });
    assert!(screen.path("Music/alpha.txt").exists());
    assert_eq!(screen.app.jobs[0].id, id);
    pump(&mut screen, "the write", |_| {
        gate.calls.load(Ordering::SeqCst) == 1
    });
    let other = start_copy(&mut screen, "beta.txt", "Documents");
    pump(&mut screen, "the other job", |screen| {
        !screen.app.jobs.iter().any(|job| job.id == other)
    });
    assert_eq!(gate.calls.load(Ordering::SeqCst), 1);
    assert!(screen.shows("Writing to the drive"));
    gate.release();
    pump(&mut screen, "the end", |screen| screen.app.jobs.is_empty());
    assert!(screen.toasts().is_empty());
}

#[test]
fn waiting_for_the_drive_can_be_cancelled() {
    let gate = Gate::new();
    let mut screen = slow_stick(&gate);
    let id = start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the drive", |screen| {
        screen.shows("Writing to the drive")
    });
    screen.click_id(jobs::cancel_id(id));
    pump(&mut screen, "the job to stop", |screen| {
        screen.app.jobs.is_empty()
    });
    assert_eq!(text(screen.path("Music/alpha.txt")), "alpha\n");
    assert_eq!(
        screen.toasts(),
        ["The drive may still be writing. Eject it before you remove it"]
    );
    gate.release();
}

pub fn running(screen: &Screen, id: u64) -> bool {
    screen.app.jobs.iter().any(|job| job.id == id)
}

pub fn queued_pair(config: Config, gate: &Gate, place: Place) -> (Screen, u64, u64) {
    let mut screen = on(config, sample, |env| {
        env.drives = gate.drives(mounted(vec![(env.home.join("Music"), place)]));
    });
    screen.impatient = true;
    let first = start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the first job to write", |_| {
        gate.calls.load(Ordering::SeqCst) == 1
    });
    let second = start_copy(&mut screen, "beta.txt", "Music");
    (screen, first, second)
}

pub fn waits(screen: &mut Screen, id: u64) {
    pump(screen, "the second job to wait", |screen| {
        screen.app.jobs.iter().any(|job| job.id == id && job.queued)
    });
    assert!(screen.shows("Waiting for another task"));
    assert!(!screen.path("Music/beta.txt").exists());
}

#[test]
fn jobs_on_the_same_stick_run_one_after_another() {
    let gate = Gate::new();
    let (mut screen, first, second) = queued_pair(plain(), &gate, usb("ext4"));
    waits(&mut screen, second);
    assert!(!screen.is_shown(&jobs::pause_id(second)));
    let other = start_copy(&mut screen, "gamma.md", "Documents");
    pump(&mut screen, "the job on another disk", |screen| {
        !running(screen, other)
    });
    assert!(running(&screen, first) && running(&screen, second));
    gate.release();
    pump(&mut screen, "both jobs", |screen| {
        screen.app.jobs.is_empty()
    });
    assert_eq!(listing(screen.path("Music")), ["alpha.txt", "beta.txt"]);
}

#[test]
fn a_move_inside_a_busy_stick_does_not_wait() {
    let gate = Gate::new();
    let mut screen = on(
        plain(),
        |home| {
            sample(home);
            write(home.join("Music/old/song"), "song");
        },
        |env| {
            env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))]));
        },
    );
    screen.impatient = true;
    let first = start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the first job to write", |_| {
        gate.calls.load(Ordering::SeqCst) == 1
    });
    let spec = JobSpec::Transfer {
        action: DropAction::Move,
        sources: vec![screen.path("Music/old/song")],
        folder: screen.path("Music"),
    };
    let second = screen.app.start_job(spec);
    pump(&mut screen, "the move", |screen| {
        assert!(!screen.app.jobs.iter().any(|job| job.queued));
        screen.path("Music/song").exists()
    });
    assert_ne!(first, second);
    assert!(running(&screen, first));
    gate.release();
    pump(&mut screen, "both jobs", |screen| {
        screen.app.jobs.is_empty()
    });
}

#[test]
fn a_question_goes_only_with_its_own_job() {
    let mut screen = on(
        plain(),
        |home| {
            sample(home);
            write(home.join("gamma.md"), "longer than one byte");
        },
        |env| {
            env.drives = mounted(vec![
                (env.home.join("Music"), small("ext4", 1)),
                (env.home.join("Documents"), small("ext4", 1)),
            ]);
        },
    );
    let first = start_copy(&mut screen, "gamma.md", "Music");
    pump(&mut screen, "the first question", |screen| {
        screen.app.dialogs.len() == 1
    });
    let second = start_copy(&mut screen, "gamma.md", "Documents");
    pump(&mut screen, "the second question", |screen| {
        screen.app.dialogs.len() == 2
    });
    screen.send(Message::Job(first, JobMessage::Cancel));
    pump(&mut screen, "the first job to stop", |screen| {
        !running(screen, first)
    });
    assert_eq!(screen.app.dialogs.len(), 1);
    assert!(running(&screen, second));
    screen.key("escape");
    pump(&mut screen, "the second job to stop", |screen| {
        screen.app.jobs.is_empty()
    });
    assert!(screen.app.dialogs.is_empty());
}

#[test]
fn a_waiting_job_starts_at_once_when_told_to() {
    let gate = Gate::new();
    let (mut screen, first, second) = queued_pair(plain(), &gate, usb("ext4"));
    waits(&mut screen, second);
    screen.click("Start now");
    pump(&mut screen, "the second job to copy", |screen| {
        screen.path("Music/beta.txt").exists()
    });
    assert!(running(&screen, first));
    pump(&mut screen, "the button to go", |screen| {
        !screen.shows("Start now")
    });
    gate.release();
    pump(&mut screen, "both jobs", |screen| {
        screen.app.jobs.is_empty()
    });
}

#[test]
fn compressing_asks_when_the_files_do_not_fit() {
    for (format, title) in [
        (Format::TarGz, "“Music” may not have enough space"),
        (Format::Tar, "Not enough space in “Music”"),
    ] {
        let mut screen = with_drive(small("ext4", 1), |_| {});
        let target = screen
            .path("Music")
            .join(format!("pack.{}", format.extension()));
        screen.app.start_job(JobSpec::Compress {
            sources: vec![screen.path("alpha.txt")],
            target: target.clone(),
            compression: Compression {
                format,
                level: None,
                password: None,
            },
        });
        pump(&mut screen, "the question", |screen| {
            screen.app.dialogs.len() == 1
        });
        assert!(screen.shows(title));
        assert!(!target.exists());
        screen.click("Compress anyway");
        screen.wait("the archive", |app| app.jobs.is_empty());
        assert!(target.exists());
    }
}

#[test]
fn jobs_of_two_windows_wait_for_the_same_stick() {
    let run = tempfile::tempdir().unwrap();
    let gate = Gate::new();
    let window = || {
        let mut screen = on(plain(), sample, |env| {
            env.disk_queue = Some(run.path().to_path_buf());
            env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))]));
        });
        screen.impatient = true;
        screen
    };
    let (mut one, mut two) = (window(), window());
    let first = start_copy(&mut one, "alpha.txt", "Music");
    pump(&mut one, "the first job to write", |_| {
        gate.calls.load(Ordering::SeqCst) == 1
    });
    let second = start_copy(&mut two, "beta.txt", "Music");
    waits(&mut two, second);
    one.send(Message::Job(first, JobMessage::Pause));
    pump(&mut two, "the second job to copy", |screen| {
        screen.path("Music/beta.txt").exists()
    });
    let third = start_copy(&mut one, "beta.txt", "Music");
    waits(&mut one, third);
    one.click("Start now");
    pump(&mut one, "the third job to copy", |screen| {
        screen.path("Music/beta.txt").exists()
    });
    one.send(Message::Job(first, JobMessage::Resume));
    gate.release();
    for screen in [&mut one, &mut two] {
        pump(screen, "all jobs", |screen| screen.app.jobs.is_empty());
    }
}

#[test]
fn a_waiting_job_can_be_cancelled() {
    let gate = Gate::new();
    let (mut screen, first, second) = queued_pair(plain(), &gate, usb("ext4"));
    waits(&mut screen, second);
    screen.click_id(jobs::cancel_id(second));
    pump(&mut screen, "the second job to stop", |screen| {
        !running(screen, second)
    });
    assert!(running(&screen, first));
    assert!(!screen.path("Music/beta.txt").exists());
    gate.release();
}

#[test]
fn the_setting_decides_whether_jobs_wait() {
    let with = |mode| {
        let mut config = plain();
        config.behaviour.one_at_a_time = mode;
        config
    };
    let gate = Gate::new();
    let share = Place {
        remote: true,
        disks: Vec::new(),
        ..drive("nfs4")
    };
    let (mut screen, _, second) = queued_pair(with(OneAtATime::Always), &gate, share.clone());
    waits(&mut screen, second);
    screen.app.configure(with(OneAtATime::Never), false);
    pump(&mut screen, "the second job to copy", |screen| {
        screen.path("Music/beta.txt").exists()
    });
    gate.release();
    for (mode, place) in [
        (OneAtATime::Never, usb("ext4")),
        (OneAtATime::Auto, share.clone()),
    ] {
        let gate = Gate::new();
        let (mut screen, first, _) = queued_pair(with(mode), &gate, place);
        pump(&mut screen, "the second job to copy", |screen| {
            assert!(!screen.app.jobs.iter().any(|job| job.queued), "{mode:?}");
            screen.path("Music/beta.txt").exists()
        });
        assert!(running(&screen, first), "{mode:?}");
        gate.release();
    }
}

#[test]
fn a_job_that_waits_for_an_answer_does_not_hold_up_the_others() {
    let gate = Gate::new();
    gate.release();
    let mut screen = on(
        plain(),
        |home| {
            sample(home);
            write(home.join("Music/alpha.txt"), "old");
        },
        |env| {
            env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))]));
        },
    );
    let first = start_copy(&mut screen, "alpha.txt", "Music");
    screen.settle();
    assert!(screen.shows("Waiting for an answer"));
    let second = start_copy(&mut screen, "beta.txt", "Music");
    screen.wait("the second job", |app| {
        !app.jobs.iter().any(|job| job.id == second)
    });
    assert!(running(&screen, first));
    screen.click("Replace");
    screen.wait("the first job", |app| app.jobs.is_empty());
    assert_eq!(text(screen.path("Music/alpha.txt")), "alpha\n");
}

#[test]
fn undoing_a_copy_asks_when_there_is_no_trash() {
    let mut screen = on(plain(), sample, |env| {
        env.trash = Trash::with(PathBuf::from("/proc/zestfiles/Trash"), Vec::new());
    });
    paste(&mut screen, &["alpha.txt", "beta.txt"], "ctrl+c");
    assert_eq!(listing(screen.path("Music")), ["alpha.txt", "beta.txt"]);
    screen.command(Command::Undo);
    assert!(asks(&screen));
    assert!(screen.shows_part("cannot be moved to the trash"));
    screen.key("escape");
    screen.wait("the undo to stop", |app| app.jobs.is_empty());
    assert_eq!(listing(screen.path("Music")), ["alpha.txt", "beta.txt"]);
    screen.command(Command::Undo);
    screen.click("Delete permanently");
    screen.wait("the undo", |app| app.jobs.is_empty());
    assert!(listing(screen.path("Music")).is_empty());
    assert_eq!(text(screen.path("alpha.txt")), "alpha\n");
    screen.command(Command::Redo);
    assert_eq!(listing(screen.path("Music")), ["alpha.txt", "beta.txt"]);
}

fn awake_config(what: KeepAwake) -> Config {
    let mut config = plain();
    config.behaviour.keep_awake = what;
    config
}

#[test]
fn the_computer_stays_awake_while_a_job_runs() {
    let Some(bus) = Bus::start(&[]) else {
        return;
    };
    let gate = Gate::new();
    let mut screen = on(awake_config(KeepAwake::Computer), sample, |env| {
        env.buses.system = bus.address();
        env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))]));
    });
    screen.impatient = true;
    let id = start_copy(&mut screen, "alpha.txt", "Music");
    screen.send(Message::Tick);
    assert!(bus.held().is_empty(), "a short job needs nothing");
    screen.app.jobs[0].started -= Duration::from_secs(5);
    screen.send(Message::Tick);
    let sleep = [("sleep".to_string(), "block".to_string())];
    pump(&mut screen, "the lock", |_| bus.held() == sleep);
    screen.app.configure(awake_config(KeepAwake::Screen), false);
    screen.send(Message::Tick);
    let idle = [("sleep:idle".to_string(), "block".to_string())];
    pump(&mut screen, "the other lock", |_| bus.held() == idle);
    screen.send(Message::Job(id, JobMessage::Pause));
    pump(&mut screen, "no lock during a pause", |_| {
        bus.held().is_empty()
    });
    screen.send(Message::Job(id, JobMessage::Resume));
    pump(&mut screen, "the lock again", |_| bus.held() == idle);
    gate.release();
    pump(&mut screen, "no lock at the end", |screen| {
        screen.app.jobs.is_empty() && bus.held().is_empty()
    });
}

#[test]
fn the_computer_may_sleep_when_the_setting_says_so() {
    let Some(bus) = Bus::start(&[]) else {
        return;
    };
    let gate = Gate::new();
    let mut screen = on(awake_config(KeepAwake::No), sample, |env| {
        env.buses.system = bus.address();
        env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))]));
    });
    screen.impatient = true;
    start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the drive", |screen| {
        screen.shows("Writing to the drive")
    });
    screen.app.jobs[0].started -= Duration::from_secs(5);
    screen.send(Message::Tick);
    gate.release();
    pump(&mut screen, "the end", |screen| screen.app.jobs.is_empty());
    assert!(bus.locks.lock().unwrap().is_empty());
    assert!(!screen.did(|effect| matches!(effect, Effect::KeepAwake(_))));
}

#[test]
fn a_long_job_is_announced_when_another_window_has_the_focus() {
    let Some(bus) = Bus::start(&["body", "body-markup"]) else {
        return;
    };
    let mut screen = on(
        plain(),
        |home| {
            sample(home);
            write(home.join("a & <b>.txt"), "x");
        },
        |env| env.buses.session = bus.address(),
    );
    let copy = |screen: &mut Screen, focused: bool, seconds: u64| {
        screen.send(Message::Focused(focused));
        let spec = JobSpec::Duplicate(vec![screen.path("a & <b>.txt")]);
        screen.app.start_job(spec);
        screen.app.jobs[0].started -= Duration::from_secs(seconds);
        screen.pump();
        screen.settle();
        bus.notes()
    };
    assert_eq!(copy(&mut screen, true, 60), []);
    assert_eq!(copy(&mut screen, false, 5), []);
    assert_eq!(
        copy(&mut screen, false, 60),
        [Note {
            title: "Finished".into(),
            text: "Duplicate “a &amp; &lt;b&gt;.txt”".into()
        }]
    );
    screen.app.config.behaviour.notify_after_seconds = 0;
    assert_eq!(copy(&mut screen, false, 60).len(), 1);
}

pub fn busy(gate: &Gate, bus: Option<&Bus>) -> (Screen, u64) {
    let mut screen = on(plain(), sample, |env| {
        env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))]));
        if let Some(bus) = bus {
            env.buses.session = bus.address();
        }
    });
    screen.impatient = true;
    let id = start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the drive", |screen| {
        screen.shows("Writing to the drive")
    });
    (screen, id)
}

pub fn opened(screen: &Screen) -> Vec<bool> {
    screen
        .performed
        .iter()
        .filter_map(|effect| match effect {
            Effect::Window { small, .. } => Some(*small),
            _ => None,
        })
        .collect()
}

#[test]
fn jobs_can_go_on_in_a_small_window() {
    let gate = Gate::new();
    let (mut screen, id) = busy(&gate, None);
    let size = screen.app.window;
    screen.select(&["beta.txt"]);
    screen.key("ctrl+q");
    assert!(screen.shows("1 task is still running."));
    screen.key("enter");
    assert_eq!(opened(&screen), [true]);
    assert!(screen.app.window.width < size.width);
    assert!(screen.shows("Writing to the drive") && screen.shows("1 task"));
    assert!(!screen.shows("beta.txt"));
    for key in ["delete", "shift+delete", "ctrl+a", "ctrl+x"] {
        screen.key(key);
    }
    assert_eq!(screen.app.jobs.len(), 1);
    assert!(screen.app.dialogs.is_empty() && screen.path("beta.txt").exists());
    screen.key("ctrl+q");
    assert!(screen.shows("Stop and close") && !screen.shows("Keep running"));
    screen.click("Cancel");

    screen.click("Show files");
    assert_eq!(opened(&screen), [true, false]);
    assert_eq!(screen.app.window, size);
    assert!(screen.shows("beta.txt") && screen.shows("Writing to the drive"));
    screen.send(Message::CloseRequested);
    screen.click("Keep running");
    gate.release();
    pump(&mut screen, "the end of the program", |screen| {
        screen.exited
    });
    assert!(!running(&screen, id));
    assert_eq!(text(screen.path("Music/alpha.txt")), "alpha\n");
    let session = zestfiles_core::session::load(&screen.app.env.session_file);
    assert_eq!(session.width, size.width);
}

#[test]
fn stopping_the_jobs_cleans_up_before_the_program_ends() {
    let gate = Gate::new();
    let mut screen = on(plain(), sample, |env| {
        env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))]));
    });
    write(screen.path("Music/alpha.txt"), "old");
    screen.impatient = true;
    start_copy(&mut screen, "alpha.txt", "Music");
    pump(&mut screen, "the question", |screen| {
        !screen.app.dialogs.is_empty()
    });
    screen.send(Message::CloseRequested);
    screen.click("Stop and close");
    pump(&mut screen, "the end of the program", |screen| {
        screen.exited
    });
    assert!(screen.app.jobs.is_empty() && screen.app.dialogs.is_empty());
    assert_eq!(listing(screen.path("Music")), ["alpha.txt"]);
    assert_eq!(text(screen.path("Music/alpha.txt")), "old");
}

#[test]
fn a_job_that_does_not_stop_does_not_keep_the_window_forever() {
    let mut screen = Screen::new();
    let spec = JobSpec::EmptyTrash;
    let job = Job::new(1, "Stuck".into(), spec, Instant::now()).0;
    screen.app.jobs.push(job);
    screen.send(Message::CloseRequested);
    screen.click("Stop and close");
    assert!(!screen.exited);
    screen.later(Duration::from_secs(11));
    assert!(screen.exited);
}

#[test]
fn a_question_is_shown_in_the_small_window_and_announced() {
    let Some(bus) = Bus::start(&[]) else {
        return;
    };
    let gate = Gate::new();
    let (mut screen, _) = busy(&gate, Some(&bus));
    write(screen.path("Documents/beta.txt"), "old");
    screen.send(Message::CloseRequested);
    screen.click("Keep running");
    screen.send(Message::Focused(false));
    start_copy(&mut screen, "beta.txt", "Documents");
    pump(&mut screen, "the question", |screen| {
        screen.shows("“beta.txt” already exists")
    });
    pump(&mut screen, "the notification", |_| !bus.notes().is_empty());
    assert_eq!(
        bus.notes(),
        [Note {
            title: "Waiting for an answer".into(),
            text: "Copy “beta.txt” to Documents".into()
        }]
    );
    let window = iced::Rectangle::with_size(screen.app.window);
    for label in ["Cancel", "Skip", "Replace", "Keep both"] {
        let button = screen.text_at(label);
        assert!(button.is_within(&window), "{label} {button:?}");
    }
    screen.click("Replace");
    gate.release();
    pump(&mut screen, "the end of the program", |screen| {
        screen.exited
    });
    assert_eq!(text(screen.path("Documents/beta.txt")), "beta beta\n");
}

#[test]
fn a_failure_keeps_the_small_window_until_it_is_read() {
    let gate = Gate::new();
    let (mut screen, _) = busy(&gate, None);
    screen.send(Message::CloseRequested);
    screen.click("Keep running");
    let archive = screen.path("alpha.txt");
    screen.app.start_job(JobSpec::Extract {
        archive,
        destination: zestfiles_core::archive::Destination::Here,
        password: None,
        trash: false,
    });
    gate.release();
    pump(&mut screen, "both jobs", |screen| {
        screen.app.jobs.is_empty()
    });
    screen.later(Duration::from_secs(60));
    assert!(!screen.exited);
    assert!(screen.shows("All tasks are finished"));
    let toast = screen.app.toasts[0].id;
    screen.click_id(toasts::close_id(toast));
    assert!(screen.exited);
}

pub fn album(files: usize) -> Screen {
    album_on(files, |_| {})
}

pub fn album_on(files: usize, change: impl FnOnce(&mut Env)) -> Screen {
    on(
        plain(),
        |home| {
            sample(home);
            for number in 0..files {
                write(home.join(format!("Album/{number:03}")), "picture");
            }
            drop(UnixListener::bind(home.join("Album/last")).unwrap());
        },
        change,
    )
}

pub fn stopped_copy(files: usize) -> Screen {
    let mut screen = album(files);
    paste(&mut screen, &["Album"], "ctrl+c");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Failure { .. })
    ));
    screen.key("escape");
    screen
}

pub fn now_a_file(screen: &Screen) {
    std::fs::remove_file(screen.path("Album/last")).unwrap();
    write(screen.path("Album/last"), "last");
}

fn number_of(path: PathBuf) -> u64 {
    std::fs::metadata(path).unwrap().ino()
}

#[test]
fn a_stopped_folder_copy_goes_on_where_it_stopped() {
    let mut screen = stopped_copy(120);
    assert!(screen.shows("Keep the unfinished copy of “Album”?"));
    assert!(screen.shows("120 of 122 items were copied, 840 B."));
    screen.key("enter");
    assert_eq!(screen.toasts(), ["Copy “Album” to Music was cancelled"]);
    assert_eq!(listing(screen.path("Music")), ["Album"]);
    assert_eq!(listing(screen.path("Music/Album")).len(), 120);
    let first = number_of(screen.path("Music/Album/000"));
    now_a_file(&screen);
    screen.click("Continue");
    screen.wait("the rest", |app| app.jobs.is_empty());
    assert!(screen.app.dialogs.is_empty() && screen.toasts().is_empty());
    assert_eq!(listing(screen.path("Music")), ["Album"]);
    assert_eq!(text(screen.path("Music/Album/last")), "last");
    assert_eq!(number_of(screen.path("Music/Album/000")), first);
    screen.key("ctrl+z");
    assert_eq!(listing(screen.path("Music/Album")).len(), 120);
    screen.key("ctrl+z");
    assert!(!screen.path("Music/Album").exists());
}

#[test]
fn a_stopped_copy_to_a_stick_says_that_the_drive_may_still_write() {
    let gate = Gate::new();
    let mut screen = album_on(120, |env| {
        env.drives = gate.drives(mounted(vec![(env.home.join("Music"), usb("ext4"))]));
    });
    paste(&mut screen, &["Album"], "ctrl+c");
    screen.key("escape");
    screen.click("Keep");
    screen.wait("the end", |app| app.jobs.is_empty());
    assert_eq!(gate.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        screen.toasts(),
        [
            "Copy “Album” to Music was cancelled. The drive may still be writing, eject it before you remove it"
        ]
    );
}

#[test]
fn copying_again_and_merging_goes_on_too() {
    let mut screen = stopped_copy(120);
    screen.key("escape");
    now_a_file(&screen);
    screen.key("ctrl+v");
    screen.click("Merge");
    screen.wait("the rest", |app| app.jobs.is_empty());
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(listing(screen.path("Music/Album")).len(), 121);
}

#[test]
fn a_stopped_folder_copy_can_be_thrown_away() {
    let mut screen = stopped_copy(120);
    screen.click("Remove");
    screen.wait("the end", |app| app.jobs.is_empty());
    assert_eq!(listing(screen.path("Music")), [""; 0]);
    assert!(!screen.shows("Continue"));
    let mut screen = stopped_copy(3);
    screen.wait("the end", |app| app.jobs.is_empty());
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(listing(screen.path("Music")), [""; 0]);
}

#[test]
fn closing_never_asks_about_unfinished_copies() {
    let mut screen = album(120);
    screen.impatient = true;
    start_copy(&mut screen, "Album", "Music");
    pump(&mut screen, "the failure", |screen| {
        !screen.app.dialogs.is_empty()
    });
    screen.send(Message::CloseRequested);
    screen.click("Stop and close");
    pump(&mut screen, "the end of the program", |screen| {
        screen.exited
    });
    assert_eq!(listing(screen.path("Music")), [""; 0]);
}

#[test]
fn failed_items_can_be_tried_again() {
    let mut screen = album(3);
    paste(&mut screen, &["Album"], "ctrl+c");
    screen.click("Skip");
    screen.wait("the end", |app| app.jobs.is_empty());
    now_a_file(&screen);
    screen.click("Retry");
    screen.wait("the retry", |app| app.jobs.is_empty());
    assert!(screen.app.dialogs.is_empty() && screen.toasts().is_empty());
    assert_eq!(listing(screen.path("Music")), ["Album"]);
    assert_eq!(text(screen.path("Music/Album/last")), "last");
}

#[test]
fn a_move_that_goes_on_empties_the_clipboard_at_the_end() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("Free/one"), "one");
        write(home.join("Locked/two"), "two");
    });
    let mode = |screen: &Screen, mode| {
        std::fs::set_permissions(screen.path("Locked"), Permissions::from_mode(mode)).unwrap();
    };
    let cut = Files {
        paths: vec![screen.path("Free/one"), screen.path("Locked/two")],
        cut: true,
    };
    screen.app.clipboard = Some(cut.clone());
    mode(&screen, 0o555);
    let id = screen.app.start_job(JobSpec::Transfer {
        action: DropAction::Move,
        sources: cut.paths.clone(),
        folder: screen.path("Music"),
    });
    screen.app.jobs.last_mut().unwrap().clears_clipboard = true;
    screen.pump();
    screen.settle();
    assert!(running(&screen, id) && !screen.app.dialogs.is_empty());
    screen.key("escape");
    screen.wait("the end", |app| app.jobs.is_empty());
    assert_eq!(listing(screen.path("Music")), ["one"]);
    assert_eq!(screen.app.clipboard, Some(cut));
    mode(&screen, 0o755);
    screen.click("Continue");
    screen.wait("the rest", |app| app.jobs.is_empty());
    assert_eq!(listing(screen.path("Music")), ["one", "two"]);
    assert!(!screen.path("Locked/two").exists());
    assert_eq!(screen.app.clipboard, None);
}

#[test]
fn going_on_with_a_move_leaves_copied_files_in_the_clipboard() {
    for cut in [false, true] {
        let mut screen = Screen::new();
        let source = screen.path("alpha.txt");
        let files = Files {
            paths: vec![source.clone()],
            cut,
        };
        screen.app.clipboard = Some(files.clone());
        let target = None;
        let spec = JobSpec::GoOn {
            action: DropAction::Move,
            items: vec![Again { source, target }],
            folder: screen.path("Music"),
        };
        screen.send(Message::GoOn(Box::new(GoOn { spec, cut: true })));
        assert!(screen.path("Music/alpha.txt").exists());
        assert_eq!(screen.app.clipboard, (!cut).then_some(files));
    }
}

#[test]
fn leftovers_of_a_killed_program_are_offered_for_removal() {
    let part = "Music/.Album.zestfiles-part";
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join(part).join("in/file"), "half");
        write(home.join("Music/.mine.part"), "mine");
        write(home.join("Music/.used.zestfiles-part"), "in use");
    });
    let used = File::open(screen.path("Music/.used.zestfiles-part")).unwrap();
    used.try_lock().unwrap();
    screen.go(screen.path("Music"));
    assert_eq!(
        screen.toasts(),
        ["A stopped task left 1 hidden item in “Music”"]
    );
    screen.click("Remove…");
    assert!(screen.shows("Remove 1 leftover?") && screen.shows(".Album.zestfiles-part"));
    assert!(!screen.shows(".used.zestfiles-part"));
    screen.click("Remove");
    screen.wait("the end", |app| app.jobs.is_empty());
    assert_eq!(
        listing(screen.path("Music")),
        [".mine.part", ".used.zestfiles-part"]
    );
    drop(used);
    screen.key("f5");
    assert!(screen.shows("Remove…"));
    screen.click("Remove…");
    screen.key("escape");
    screen.key("f5");
    assert!(screen.toasts().is_empty(), "it is offered once");
    assert!(screen.path("Music/.used.zestfiles-part").exists());
}

#[test]
fn a_replaced_folder_without_its_replacement_comes_back() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("Music/.Album.zestfiles-old/song"), "only copy");
    });
    screen.go(screen.path("Music"));
    assert_eq!(
        screen.toasts(),
        ["“Album” is missing, a task that replaced or renamed it was stopped"]
    );
    screen.click("Restore");
    assert_eq!(text(screen.path("Music/Album/song")), "only copy");
    assert_eq!(listing(screen.path("Music")), ["Album"]);
    assert_eq!(screen.selected(), ["Album"]);
}

fn asked(question: Question) -> Dialog {
    Dialog::Question(Box::new(Asking::new(1, question)))
}

fn show_all(screen: &mut Screen, question: Question) {
    let Dialog::Question(mut asking) = asked(question) else {
        return;
    };
    asking.for_all = true;
    asking.name = "a/b".into();
    show(screen, Dialog::Question(asking));
}

fn many_jobs(screen: &mut Screen) {
    for _ in 0..7 {
        let spec = JobSpec::Delete(vec![awkward().into()]);
        let job = Job::new(1, spec.title(Path::new("/")), spec, Instant::now()).0;
        screen.app.jobs.push(job);
    }
}

pub const QUESTIONS: [Opening; 9] = [
    ("partial", |screen| {
        show(
            screen,
            asked(Question::Partial {
                path: PathBuf::from("/x").join(awkward()),
                target: PathBuf::from("/y").join(awkward()),
                items: 120_340,
                total: 1_200_340,
                bytes: 40 << 30,
            }),
        );
    }),
    ("leftovers", |screen| {
        let paths = (0..9)
            .map(|number| PathBuf::from(format!("/x/.{number}{}", awkward())))
            .collect();
        show(screen, Dialog::Confirm(Confirm::Leftovers(paths)));
    }),
    ("room", |screen| {
        show(
            screen,
            asked(Question::Room {
                folder: PathBuf::from("/x").join(awkward()),
                needed: 40 << 30,
                free: 31 << 30,
            }),
        );
    }),
    ("too large", |screen| {
        let files = (0..9)
            .map(|number| (PathBuf::from(format!("{number}{}", awkward())), 5 << 30))
            .collect();
        show(
            screen,
            asked(Question::TooLarge {
                folder: "/run/media/me/STICK".into(),
                files,
                limit: u64::from(u32::MAX),
                file_system: Some("FAT32"),
            }),
        );
    }),
    ("name", |screen| {
        show_all(
            screen,
            Question::Name {
                path: PathBuf::from("/x").join(awkward()),
                name: awkward(),
                reason: "it has letters that are not valid UTF-8".into(),
                suggested: awkward().replace('\n', "_"),
                file_system: None,
                can_stay: true,
            },
        );
    }),
    ("no trash", |screen| {
        let paths = (0..9)
            .map(|number| PathBuf::from(format!("/x/{number}{}", awkward())))
            .collect();
        show(
            screen,
            asked(Question::NoTrash {
                paths,
                total: 12,
                again: false,
            }),
        );
    }),
    ("no trash again", |screen| {
        show_all(
            screen,
            Question::NoTrash {
                paths: vec![PathBuf::from("/x").join(awkward())],
                total: 12,
                again: true,
            },
        );
    }),
    ("closing", |screen| {
        many_jobs(screen);
        show(screen, Dialog::Confirm(Confirm::Close { jobs: 7 }));
    }),
    ("finishing", |screen| {
        many_jobs(screen);
        show(screen, Dialog::Confirm(Confirm::Finishing));
    }),
];

#[test]
fn every_question_fits_into_every_window() {
    dialogs_fit(&QUESTIONS);
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn pictures() {
    for (theme, size, width, height) in [
        ("dark", 14.0, 1000.0, 700.0),
        ("light", 14.0, 1000.0, 700.0),
        ("light", 24.0, 900.0, 700.0),
        ("dark", 11.0, 420.0, 300.0),
    ] {
        for (name, open) in &QUESTIONS {
            let mut config = plain();
            config.appearance.theme = theme.into();
            config.appearance.font_size = size;
            let mut screen = Screen::with(config, sample);
            screen.system_icons();
            open(&mut screen);
            screen.resize(width, height);
            screen.picture(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("target/pictures/jobs-{name}-{theme}-{size}.png")),
            );
        }
    }
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn panel_pictures() {
    for (theme, size, width, height) in [
        ("dark", 14.0, 1000.0, 600.0),
        ("light", 24.0, 900.0, 700.0),
        ("light", 11.0, 420.0, 300.0),
        ("dark", 24.0, 420.0, 400.0),
    ] {
        let mut config = plain();
        config.appearance.theme = theme.into();
        config.appearance.font_size = size;
        let mut screen = Screen::with(config, sample);
        screen.system_icons();
        for number in 0..3 {
            let spec = JobSpec::Transfer {
                action: DropAction::Copy,
                sources: vec!["/home/me/Holiday pictures".into()],
                folder: "/run/media/me/STICK".into(),
            };
            let started = Instant::now() - Duration::from_secs(5);
            let mut job = Job::new(number, spec.title(Path::new("/")), spec, started).0;
            job.progress.total_bytes = 5 << 30;
            job.progress.done_bytes = 2 << 30;
            job.progress.current = "IMG_2034.JPG".into();
            job.progress.writing = number == 0;
            job.queued = number == 1;
            screen.app.jobs.push(job);
        }
        screen.send(Message::Nothing);
        screen.resize(width, height);
        screen.picture(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("target/pictures/panel-{theme}-{size}-{width}.png")),
        );
    }
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn small_window_pictures() {
    for (theme, size) in [("dark", 14.0), ("light", 24.0), ("light", 11.0)] {
        let mut config = plain();
        config.appearance.theme = theme.into();
        config.appearance.font_size = size;
        let mut screen = Screen::with(config, |home| {
            sample(home);
            write(home.join("Music/alpha.txt"), "old");
        });
        screen.system_icons();
        start_copy(&mut screen, "beta.txt", "Music");
        for number in 1..4 {
            let spec = JobSpec::Transfer {
                action: DropAction::Copy,
                sources: vec!["/home/me/Holiday pictures".into()],
                folder: "/run/media/me/STICK".into(),
            };
            let started = Instant::now() - Duration::from_secs(5);
            let mut job = Job::new(number, spec.title(Path::new("/")), spec, started).0;
            job.progress.total_bytes = 5 << 30;
            job.progress.done_bytes = 2 << 30;
            job.progress.current = "IMG_2034.JPG".into();
            job.queued = number == 2;
            screen.app.jobs.push(job);
        }
        let file = |name: &str| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("target/pictures/small-{name}-{theme}-{size}.png"))
        };
        screen.send(Message::CloseRequested);
        screen.picture(file("ask"));
        screen.click("Keep running");
        screen.picture(file("jobs"));
        start_copy(&mut screen, "alpha.txt", "Music");
        screen.wait("the question", |app| !app.dialogs.is_empty());
        screen.picture(file("question"));
    }
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn toast_pictures() {
    for (theme, size, width, height) in [
        ("dark", 14.0, 1000.0, 600.0),
        ("light", 24.0, 900.0, 700.0),
        ("light", 11.0, 420.0, 300.0),
    ] {
        let mut config = plain();
        config.appearance.theme = theme.into();
        config.appearance.font_size = size;
        let mut screen = Screen::with(config, |home| {
            sample(home);
            write(home.join("Music/.Holidays.zestfiles-old/song"), "only copy");
            write(home.join("Music/.Film.mkv.zestfiles-part"), "half");
            for number in 0..120 {
                write(home.join(format!("Album/{number:03}")), "picture");
            }
            drop(UnixListener::bind(home.join("Album/last")).unwrap());
        });
        screen.system_icons();
        paste(&mut screen, &["Album"], "ctrl+c");
        screen.key("escape");
        screen.key("enter");
        screen.resize(width, height);
        screen.picture(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join(format!("target/pictures/toasts-{theme}-{size}.png")),
        );
    }
}
