use crate::support::{Screen, plain, sample, write};
use iced::keyboard::Modifiers;
use iced::mouse::Button;
use iced::{Color, Point, Rectangle, Size};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zestfiles::app::effect::JobSpec;
use zestfiles::app::jobs::Job;
use zestfiles::app::message::{
    DragMessage, DropAction, DropZone, JobMessage, Message, PaneMessage,
};
use zestfiles::app::pane::ZOOM_STEPS;
use zestfiles::app::{Drag, DropTarget, STATUS_HEIGHT, ToastKind, status_height, tabs_height};
use zestfiles::ui::{drag, jobs, preview, statusbar, toasts};
use zestfiles_core::Progress;
use zestfiles_core::archive::Item;
use zestfiles_core::config::{Config, ViewMode};
use zestfiles_core::devices::Usage;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::preview::{Content, Preview};
use zestfiles_core::search::Query;
use zestfiles_core::vcs::{Repository, Status};

const GIB: u64 = 1 << 30;
const MIB: u64 = 1 << 20;

fn look(theme: &str, size: f32) -> Config {
    let mut config = plain();
    config.appearance.theme = theme.into();
    config.appearance.font_size = size;
    config
}

fn looks() -> impl Iterator<Item = (&'static str, f32, Size)> {
    [
        ("dark", 14.0, Size::new(1200.0, 800.0)),
        ("light", 11.0, Size::new(700.0, 500.0)),
        ("light", 20.0, Size::new(900.0, 600.0)),
        ("dark", 14.0, Size::new(420.0, 300.0)),
        ("dark", 20.0, Size::new(420.0, 300.0)),
    ]
    .into_iter()
}

fn odd_names() -> Vec<PathBuf> {
    vec![
        "a".repeat(250).into(),
        format!("{}.txt", "many words in one name ".repeat(9)).into(),
        "two\nlines\tand \"quotes\".txt".into(),
        format!("{}.txt", "👩‍👩‍👧‍👦é".repeat(8)).into(),
        OsStr::from_bytes(b"broken \xff\xfe bytes.txt").into(),
        "עברית-العربية.txt".into(),
    ]
}

fn window(screen: &Screen) -> Rectangle {
    Rectangle::with_size(screen.app.window)
}

fn inside(inner: Rectangle, outer: Rectangle) -> bool {
    inner.x >= outer.x - 1.0
        && inner.y >= outer.y - 1.0
        && inner.x + inner.width <= outer.x + outer.width + 1.0
        && inner.y + inner.height <= outer.y + outer.height + 1.0
}

fn status_area(screen: &Screen) -> Rectangle {
    let size = screen.app.window;
    Rectangle::new(
        Point::new(0.0, size.height - STATUS_HEIGHT),
        Size::new(size.width, STATUS_HEIGHT),
    )
}

fn texts_in(screen: &mut Screen, area: Rectangle) -> Vec<(String, Rectangle)> {
    screen
        .texts()
        .into_iter()
        .filter(|(text, bounds)| !text.is_empty() && area.contains(bounds.center()))
        .collect()
}

fn assert_tidy(screen: &mut Screen, area: Rectangle, what: &str) {
    let texts = texts_in(screen, area);
    assert!(!texts.is_empty(), "{what}: nothing is written there");
    for (index, (text, bounds)) in texts.iter().enumerate() {
        assert!(
            inside(*bounds, area),
            "{what}: “{text}” leaves {area:?}: {bounds:?}"
        );
        for (other, taken) in &texts[index + 1..] {
            let overlap = bounds
                .intersection(taken)
                .is_some_and(|shared| shared.width > 1.0 && shared.height > 1.0);
            assert!(!overlap, "{what}: “{text}” covers “{other}”");
        }
    }
}

fn status(screen: &mut Screen) -> String {
    let area = status_area(screen);
    texts_in(screen, area)
        .into_iter()
        .min_by(|(_, a), (_, b)| a.x.total_cmp(&b.x))
        .map(|(text, _)| text)
        .unwrap_or_default()
}

fn pixel(screen: &mut Screen, point: Point) -> Color {
    let file = screen.folder.path().join("picture.png");
    screen.picture(&file);
    let picture = image::open(&file).unwrap().into_rgba8();
    let [red, green, blue, _] = picture.get_pixel(point.x as u32, point.y as u32).0;
    Color::from_rgb8(red, green, blue)
}

#[test]
fn the_status_bar_counts_what_is_shown_and_what_is_hidden() {
    let mut screen = Screen::new();
    assert_eq!(status(&mut screen), "3 folders, 3 files, 1 hidden");
    screen.go(screen.path("Documents"));
    assert_eq!(status(&mut screen), "2 files");
    screen.go(screen.path("Music"));
    assert_eq!(status(&mut screen), "No items");
    write(screen.path("Music/.cover"), "");
    screen.key("f5");
    assert_eq!(status(&mut screen), "No items, 1 hidden");
}

#[test]
fn the_status_bar_names_one_selected_item() {
    let mut screen = Screen::new();
    screen.select(&["beta.txt"]);
    assert_eq!(status(&mut screen), "beta.txt, 10 B");
    screen.select(&["Documents"]);
    assert_eq!(status(&mut screen), "Documents, 2 items");
}

#[test]
fn the_size_of_a_selection_leaves_folders_out() {
    let mut screen = Screen::new();
    screen.key("ctrl+a");
    assert_eq!(status(&mut screen), "3 folders and 3 files (22 B) selected");
    screen.select(&["alpha.txt", "beta.txt"]);
    assert_eq!(status(&mut screen), "2 files (16 B) selected");
    screen.select(&["Documents", "Music"]);
    assert_eq!(status(&mut screen), "2 folders selected");
}

#[test]
fn the_status_bar_follows_changes_on_the_disk() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("delete");
    assert_eq!(status(&mut screen), "3 folders, 1 file, 1 hidden");
}

#[test]
fn a_click_on_the_hidden_mark_hides_hidden_files_again() {
    let mut screen = Screen::new();
    assert!(!screen.is_shown(&statusbar::hidden_id()));
    screen.key("ctrl+h");
    assert_eq!(status(&mut screen), "3 folders, 4 files");
    screen.click_id(statusbar::hidden_id());
    assert!(!screen.app.config.view.show_hidden);
    assert!(!screen.is_shown(&statusbar::hidden_id()));
    assert_eq!(status(&mut screen), "3 folders, 3 files, 1 hidden");
}

#[test]
fn a_click_on_the_filter_mark_clears_the_filter() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    assert!(!screen.is_shown(&statusbar::filter_id()));
    screen.send(Message::Pane(id, PaneMessage::FilterChanged("beta".into())));
    assert_eq!(status(&mut screen), "1 file, 5 filtered out, 1 hidden");
    screen.click_id(statusbar::filter_id());
    assert_eq!(screen.app.pane().filter, None);
    assert_eq!(screen.names().len(), 6);
    assert!(!screen.is_shown(&statusbar::filter_id()));
}

#[test]
fn a_search_reports_how_much_it_found() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    screen.key("ctrl+f");
    let query = Query {
        text: "a".into(),
        hidden: true,
        ..screen.app.pane().search.clone().unwrap().query
    };
    screen.send(Message::Pane(
        id,
        PaneMessage::SearchEdited(Box::new(query)),
    ));
    screen.wait("the search to finish", |app| {
        app.pane()
            .search
            .as_ref()
            .is_some_and(|search| !search.running)
    });
    let found = screen.names().len();
    assert!(found > 0 && !status(&mut screen).starts_with("Searching"));
    assert!(screen.is_shown(&statusbar::hidden_id()));
    screen.app.pane_mut().search.as_mut().unwrap().running = true;
    assert_eq!(status(&mut screen), format!("Searching, {found} found"));
}

#[test]
fn a_read_only_folder_is_marked() {
    let mut screen = Screen::new();
    assert!(!screen.is_shown(&statusbar::locked_id()));
    screen.app.pane_mut().writable = false;
    assert!(screen.is_shown(&statusbar::locked_id()));
    screen.send(Message::Go(
        zestfiles::app::message::OpenIn::Here,
        Location::Trash,
    ));
    assert!(!screen.is_shown(&statusbar::locked_id()));
}

#[test]
fn the_slider_sets_every_icon_size() {
    let mut screen = Screen::new();
    let bounds = screen.bounds(statusbar::zoom_id());
    let last = ZOOM_STEPS.len() - 1;
    let at = |index: usize| {
        let share = index as f32 / last as f32;
        Point::new(bounds.x + (bounds.width - 0.5) * share, bounds.center().y)
    };
    for (index, step) in ZOOM_STEPS.iter().enumerate() {
        screen.click_at(at(index), Button::Left);
        assert_eq!(screen.app.pane().zoom, *step);
    }
    screen.move_to(at(last));
    screen.press(Button::Left);
    screen.move_to(at(3));
    assert_eq!(screen.app.pane().zoom, ZOOM_STEPS[3]);
    screen.move_to(Point::new(0.0, 0.0));
    assert_eq!(screen.app.pane().zoom, ZOOM_STEPS[0]);
    screen.release(Button::Left);
    screen.move_to(at(5));
    assert_eq!(screen.app.pane().zoom, ZOOM_STEPS[0]);
}

#[test]
fn the_slider_belongs_to_the_focused_pane() {
    let mut screen = Screen::new();
    screen.key("f3");
    screen.key("ctrl+3");
    let bounds = screen.bounds(statusbar::zoom_id());
    screen.click_at(
        Point::new(bounds.x + bounds.width - 0.5, bounds.center().y),
        Button::Left,
    );
    let tab = screen.app.tab();
    assert_eq!(tab.pane().mode, ViewMode::Details);
    assert_eq!(tab.pane().zoom, 256);
    assert_eq!(tab.other().unwrap().zoom, 64);
}

#[test]
fn free_space_is_shown_when_it_is_known() {
    let mut screen = Screen::new();
    assert!(screen.is_shown(&statusbar::space_id()));
    screen.app.pane_mut().usage = Some(Usage {
        total: 500 * GIB,
        free: 180 * GIB,
        available: 170 * GIB,
    });
    assert!(screen.shows("170 GiB free"));
    screen.app.pane_mut().usage = None;
    assert!(!screen.is_shown(&statusbar::space_id()));
}

#[test]
fn a_full_disk_turns_the_bar_red() {
    let mut screen = Screen::new();
    let mut colour = |free: u64| {
        screen.app.pane_mut().usage = Some(Usage {
            total: 500 * GIB,
            free,
            available: free,
        });
        let bounds = screen.bounds(statusbar::space_id());
        pixel(
            &mut screen,
            Point::new(bounds.x + bounds.width - 50.0, bounds.center().y),
        )
    };
    let (roomy, full) = (colour(100 * GIB), colour(2 * GIB));
    assert_ne!(roomy, full);
    assert!(full.r > 0.7 && full.g < 0.5, "{full:?}");
}

#[test]
fn the_status_bar_can_be_turned_off() {
    let mut screen = Screen::new();
    screen.command(Command::ToggleStatusBar);
    assert!(!screen.is_shown(&statusbar::zoom_id()));
    assert!(!screen.shows("3 folders, 3 files, 1 hidden"));
    screen.command(Command::ToggleStatusBar);
    assert!(screen.shows("3 folders, 3 files, 1 hidden"));
}

#[test]
fn the_status_bar_stays_in_order_with_odd_names() {
    for (theme, size, window) in looks() {
        let mut screen = Screen::with(look(theme, size), |home| {
            for name in odd_names() {
                write(home.join(name), "x");
            }
        });
        screen.resize(window.width, window.height);
        screen.app.pane_mut().writable = false;
        screen.app.config.view.show_hidden = true;
        let what = format!("{theme} {size} {window:?}");
        for name in screen.names() {
            screen.select(&[&name]);
            let area = status_area(&screen);
            assert_tidy(&mut screen, area, &what);
            let text = status(&mut screen);
            assert!(text.ends_with(", 1 B"), "{what}: {text}");
            assert!(!text.contains('\n'), "{what}: {text}");
            let locked = screen.bounds(statusbar::locked_id());
            assert!(inside(locked, area), "{what}: {locked:?}");
        }
        assert_eq!(
            screen.is_shown(&statusbar::zoom_id()),
            window.width > 420.0,
            "{what}"
        );
    }
}

fn add_job(screen: &mut Screen, title: &str, steps: &[(u64, Progress)]) -> u64 {
    let start = Instant::now() - Duration::from_secs(20);
    let id = 9_000 + screen.app.jobs.len() as u64;
    let (mut job, _) = Job::new(id, title.into(), JobSpec::EmptyTrash, start);
    let last = steps.last().map_or(0, |(second, _)| *second);
    let first = Instant::now() - Duration::from_secs(last);
    for (second, progress) in steps {
        job.update(progress.clone(), first + Duration::from_secs(*second));
    }
    screen.app.jobs.push(job);
    screen.app.now = Instant::now();
    id
}

fn bytes(done: u64, total: u64, current: &str) -> Progress {
    Progress {
        done_bytes: done,
        total_bytes: total,
        current: current.into(),
        ..Progress::default()
    }
}

fn paused_copy(screen: &mut Screen) -> u64 {
    let id = screen.app.start_job(JobSpec::Transfer {
        action: DropAction::Copy,
        sources: vec![screen.path("alpha.txt")],
        folder: screen.path("Music"),
    });
    let job = screen.app.jobs.iter_mut().find(|job| job.id == id).unwrap();
    job.control.pause();
    job.paused = true;
    job.started -= Duration::from_secs(1);
    screen.send(Message::Nothing);
    id
}

#[test]
fn a_paused_job_waits_until_it_is_resumed() {
    let mut screen = Screen::new();
    let id = paused_copy(&mut screen);
    assert!(screen.shows("Copy “alpha.txt” to Music"));
    assert!(screen.shows("Paused"));
    assert!(!screen.path("Music/alpha.txt").exists());
    screen.click_id(jobs::pause_id(id));
    assert_eq!(
        fs::read_to_string(screen.path("Music/alpha.txt")).unwrap(),
        "alpha\n"
    );
    assert!(screen.app.jobs.is_empty());
    assert!(!screen.is_shown(&jobs::job_id(id)));
}

#[test]
fn nothing_ticks_while_the_only_task_rests() {
    let mut screen = Screen::new();
    let id = paused_copy(&mut screen);
    assert!(screen.shows("Paused"));
    assert_eq!(screen.app.tick_every(), None);
    screen.app.jobs[0].started = screen.app.now;
    assert!(!screen.app.jobs[0].visible(screen.app.now));
    assert!(screen.app.tick_every().is_some());
    screen.app.jobs[0].started -= Duration::from_secs(1);
    screen.app.jobs[0].paused = false;
    assert!(screen.app.tick_every().is_some());
    screen.app.jobs[0].queued = true;
    assert_eq!(screen.app.tick_every(), None);
    screen.click_id(jobs::cancel_id(id));
    screen.wait("the job to stop", |app| app.jobs.is_empty());
}

#[test]
fn a_job_is_cancelled_with_its_button() {
    let mut screen = Screen::new();
    let id = paused_copy(&mut screen);
    screen.click_id(jobs::cancel_id(id));
    screen.wait("the job to stop", |app| app.jobs.is_empty());
    assert!(!screen.path("Music/alpha.txt").exists());
    assert_eq!(screen.toasts(), ["Copy “alpha.txt” to Music was cancelled"]);
}

#[test]
fn a_running_job_is_paused_with_its_button() {
    let mut screen = Screen::new();
    let id = add_job(&mut screen, "Copy films", &[(1, bytes(1, 9, "a.mkv"))]);
    assert!(!screen.shows("Paused"));
    screen.click_id(jobs::pause_id(id));
    assert!(screen.app.jobs[0].paused && screen.app.jobs[0].control.is_paused());
    assert!(screen.shows("Paused"));
    screen.click_id(jobs::pause_id(id));
    assert!(!screen.app.jobs[0].paused && !screen.app.jobs[0].control.is_paused());
    screen.click_id(jobs::cancel_id(id));
    assert!(screen.app.jobs[0].control.is_cancelled());
    assert!(screen.shows("Cancelling"));
    screen.click_id(jobs::pause_id(id));
    assert!(!screen.app.jobs[0].paused);
}

#[test]
fn a_button_that_does_nothing_is_faint() {
    let mut screen = Screen::new();
    let id = add_job(&mut screen, "Copy films", &[]);
    let mut contrast = || {
        let bounds = screen.bounds(jobs::cancel_id(id));
        let background = screen.app.style.toolbar.into_rgba8()[0];
        let file = screen.folder.path().join("button.png");
        screen.picture(&file);
        let picture = image::open(&file).unwrap().into_rgb8();
        let mut most = 0;
        for x in bounds.x as u32..(bounds.x + bounds.width) as u32 {
            for y in bounds.y as u32..(bounds.y + bounds.height) as u32 {
                most = most.max(picture.get_pixel(x, y).0[0].abs_diff(background));
            }
        }
        screen.app.jobs[0].control.cancel();
        most
    };
    let (enabled, disabled) = (contrast(), contrast());
    assert!(
        disabled > 10 && disabled < enabled / 3 * 2,
        "{enabled} {disabled}"
    );
}

#[test]
fn a_job_shows_its_amount_speed_and_time_left() {
    let mut screen = Screen::new();
    add_job(
        &mut screen,
        "Copy films",
        &[
            (0, bytes(0, 4 * GIB, "first.mkv")),
            (2, bytes(512 * MIB, 4 * GIB, "second.mkv")),
            (4, bytes(GIB, 4 * GIB, "third.mkv")),
        ],
    );
    assert!(screen.shows("Copy films"));
    assert!(screen.shows("third.mkv"));
    assert!(screen.shows("1 GiB of 4 GiB, 256 MiB/s, 12 s left"));
    screen.resize(500.0, 600.0);
    assert!(screen.shows("1 GiB of 4 GiB, 12 s left"));
}

#[test]
fn a_job_without_sizes_counts_items() {
    let mut screen = Screen::new();
    let items = |total_items| Progress {
        done_items: 1100,
        total_items,
        ..Progress::default()
    };
    add_job(&mut screen, "Delete 1,200 items", &[(1, items(1200))]);
    assert!(screen.shows("1,100 of 1,200 items"));
    screen.app.jobs.clear();
    add_job(&mut screen, "Empty trash", &[]);
    assert!(screen.shows("Working"));
}

#[test]
fn a_job_that_asks_something_says_that_it_waits() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("Music/alpha.txt"), "other\n");
    });
    screen.select(&["alpha.txt"]);
    screen.key("ctrl+c");
    screen.go(screen.path("Music"));
    screen.key("ctrl+v");
    assert_eq!(screen.app.dialogs.len(), 1);
    assert!(screen.shows("Waiting for an answer"));
    let id = screen.app.jobs[0].id;
    screen.send(Message::Job(id, JobMessage::Cancel));
    screen.wait("the job to stop", |app| app.jobs.is_empty());
    assert!(!screen.shows("Waiting for an answer"));
}

#[test]
fn a_job_that_is_done_quickly_stays_out_of_sight() {
    let mut screen = Screen::new();
    let id = add_job(&mut screen, "Copy films", &[]);
    screen.app.jobs[0].started = screen.app.now;
    assert!(!screen.is_shown(&jobs::job_id(id)));
    screen.app.now += Duration::from_secs(1);
    assert!(screen.is_shown(&jobs::job_id(id)));
}

#[test]
fn three_jobs_are_shown_and_the_others_are_scrolled_to() {
    let mut screen = Screen::new();
    let ids: Vec<u64> = (1..=5)
        .map(|number| add_job(&mut screen, &format!("Copy part {number}"), &[]))
        .collect();
    let shown = |screen: &mut Screen| -> Vec<bool> {
        ids.iter()
            .map(|id| screen.is_shown(&jobs::cancel_id(*id)))
            .collect()
    };
    assert_eq!(shown(&mut screen), [true, true, true, false, false]);
    let point = screen.bounds(jobs::job_id(ids[0])).center();
    screen.move_to(point);
    screen.wheel(-20.0);
    assert_eq!(shown(&mut screen), [false, false, true, true, true]);
    screen.click_id(jobs::cancel_id(ids[4]));
    let cancelled: Vec<bool> = screen
        .app
        .jobs
        .iter()
        .map(|job| job.control.is_cancelled())
        .collect();
    assert_eq!(cancelled, [false, false, false, false, true]);
}

#[test]
fn jobs_stay_in_order_in_every_window() {
    for (theme, size, window) in looks() {
        let mut screen = Screen::with(look(theme, size), sample);
        screen.resize(window.width, window.height);
        let long = "a long name with many words ".repeat(8);
        let mut paused = 0;
        for name in [long.as_str(), "two\nlines", "👩‍👩‍👧‍👦"] {
            paused = add_job(
                &mut screen,
                &format!("Copy “{name}” to {name}"),
                &[
                    (0, bytes(0, 999 * GIB, name)),
                    (4, bytes(777 * MIB, 999 * GIB, name)),
                ],
            );
        }
        screen.app.jobs.last_mut().unwrap().paused = true;
        let what = format!("{theme} {size} {window:?}");
        let first = screen.app.jobs[0].id;
        for id in [first, paused] {
            let Some(area) = screen
                .is_shown(&jobs::job_id(id))
                .then(|| screen.bounds(jobs::job_id(id)))
            else {
                assert_ne!(id, first);
                continue;
            };
            assert_tidy(&mut screen, area, &what);
            for button in [jobs::pause_id(id), jobs::cancel_id(id)] {
                let bounds = screen.bounds(button);
                assert!(inside(bounds, area), "{what}: {bounds:?} leaves {area:?}");
                assert!(bounds.width >= size, "{what}: {bounds:?}");
            }
        }
        let list = screen.bounds(jobs::list_id());
        assert!(list.y > window.height * 0.4, "{what}: {list:?}");
        assert!(list.y + list.height <= window.height - STATUS_HEIGHT + 1.0);
    }
}

#[test]
fn undo_on_a_toast_brings_the_files_back() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("delete");
    assert!(screen.shows("2 items moved to trash"));
    screen.click("Undo");
    assert!(screen.path("alpha.txt").exists() && screen.path("beta.txt").exists());
    assert_eq!(screen.toasts().len(), 1, "{:?}", screen.toasts());
    assert!(!screen.shows("Undo"));
}

#[test]
fn an_old_offer_to_undo_goes_away_with_the_next_change() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    assert!(screen.shows("Undo"));
    screen.select(&["beta.txt"]);
    screen.key("ctrl+d");
    assert!(!screen.shows("Undo"));
    screen.key("ctrl+z");
    assert!(!screen.path("alpha.txt").exists());
    assert_eq!(screen.names().len(), 5);
}

#[test]
fn a_toast_is_closed_with_its_button() {
    let mut screen = Screen::new();
    screen.app.toast(ToastKind::Info, "First");
    screen.app.toast(ToastKind::Error, "Second");
    let id = screen.app.toasts[0].id;
    screen.click_id(toasts::close_id(id));
    assert_eq!(screen.toasts(), ["Second"]);
    assert!(!screen.shows("First") && screen.shows("Second"));
}

#[test]
fn toasts_go_away_by_themselves() {
    let mut screen = Screen::new();
    screen.key("ctrl+z");
    assert!(screen.shows("Nothing to undo"));
    screen.send(Message::Tick);
    assert!(screen.shows("Nothing to undo"));
    screen.app.toasts[0].expires = Instant::now() - Duration::from_secs(1);
    screen.send(Message::Tick);
    assert!(!screen.shows("Nothing to undo"));
}

#[test]
fn the_kind_of_a_toast_is_seen_by_its_colour() {
    let mut screen = Screen::new();
    let mut colours = Vec::new();
    for kind in [ToastKind::Info, ToastKind::Success, ToastKind::Error] {
        screen.app.toasts.clear();
        screen.app.toast(kind, "Text");
        let id = screen.app.toasts[0].id;
        let bounds = screen.bounds(toasts::toast_id(id));
        let file = screen.folder.path().join("toast.png");
        screen.picture(&file);
        let picture = image::open(&file).unwrap().into_rgb8();
        let size = screen.app.style.size * 1.2;
        let mut strongest = (0, [0; 3]);
        for x in 0..size as u32 {
            for y in 0..size as u32 {
                let at = picture.get_pixel(
                    bounds.x as u32 + 8 + x,
                    (bounds.center().y - size / 2.0) as u32 + y,
                );
                let spread = at.0.iter().max().unwrap() - at.0.iter().min().unwrap();
                if spread > strongest.0 {
                    strongest = (spread, at.0);
                }
            }
        }
        colours.push(strongest.1);
    }
    let [info, success, error] = colours[..] else {
        panic!("three kinds")
    };
    assert!(info[2] > info[0], "{info:?}");
    assert!(
        success[1] > success[0] && success[1] > success[2],
        "{success:?}"
    );
    assert!(error[0] > error[1] && error[0] > error[2], "{error:?}");
}

#[test]
fn toasts_block_only_the_clicks_on_themselves() {
    let mut config = plain();
    config.interface.sidebar = false;
    config.interface.preview = true;
    let mut screen = Screen::with(config, sample);
    screen.app.toast(ToastKind::Error, "word ".repeat(60));
    let id = screen.app.toasts[0].id;
    let toast = screen.bounds(toasts::toast_id(id));
    let width = screen.app.config.interface.preview_width;
    let edge = screen.app.window.width - width - 2.0;
    assert!(toast.x < edge && edge < toast.x + toast.width);
    let drag = |screen: &mut Screen, y: f32| {
        screen.move_to(Point::new(edge, y));
        screen.press(Button::Left);
        screen.move_to(Point::new(edge - 60.0, y));
        screen.release(Button::Left);
        screen.app.config.interface.preview_width
    };
    assert_eq!(drag(&mut screen, toast.center().y), width);
    assert!(drag(&mut screen, toast.y - 40.0) > width + 40.0);
}

#[test]
fn toasts_stay_above_the_jobs_and_the_status_bar() {
    let mut screen = Screen::new();
    let job = add_job(&mut screen, "Copy films", &[]);
    screen.app.toast(ToastKind::Info, "Text");
    let toast = screen.app.toasts[0].id;
    let toast = screen.bounds(toasts::toast_id(toast));
    let job = screen.bounds(jobs::job_id(job));
    assert!(toast.y + toast.height < job.y);
    let window = window(&screen);
    assert!(inside(toast, window) && toast.x > window.width / 2.0);
}

#[test]
fn toasts_fit_into_every_window() {
    for (theme, size, area) in looks() {
        let mut screen = Screen::with(look(theme, size), sample);
        screen.resize(area.width, area.height);
        for number in 0..4 {
            screen.app.toast_with(
                ToastKind::Error,
                format!(
                    "{number} /{} the end",
                    "a-long/path without breaks/".repeat(30)
                ),
                Some(("Undo".into(), Message::Nothing)),
            );
        }
        let what = format!("{theme} {size} {area:?}");
        let ids: Vec<u64> = screen.app.toasts.iter().map(|toast| toast.id).collect();
        let shown: Vec<u64> = ids
            .iter()
            .copied()
            .filter(|id| screen.is_shown(&toasts::toast_id(*id)))
            .collect();
        assert_eq!(shown.last(), ids.last(), "{what}: the newest is missing");
        for id in shown {
            let toast = screen.bounds(toasts::toast_id(id));
            let window = window(&screen);
            assert!(inside(toast, window), "{what}: {toast:?}");
            let close = screen.bounds(toasts::close_id(id));
            assert!(inside(close, toast), "{what}: {close:?}");
            assert!(close.width >= size + 12.0, "{what}: {close:?}");
        }
        let text = screen
            .texts()
            .into_iter()
            .rfind(|(text, _)| text.starts_with("3 /"))
            .unwrap();
        assert!(text.0.contains('…') && text.0.ends_with("the end"));
        assert!(text.1.height > size * 2.0, "{what}: the text does not wrap");
        screen.click_id(toasts::close_id(*ids.last().unwrap()));
        assert_eq!(screen.app.toasts.len(), 3, "{what}");
    }
}

fn with_preview(files: impl FnOnce(&Path)) -> Screen {
    let mut config = plain();
    config.interface.preview = true;
    Screen::with(config, files)
}

fn pick(screen: &mut Screen, names: &[&str]) {
    screen.select(names);
    screen.send(Message::Nothing);
}

fn information(screen: &mut Screen) -> Vec<String> {
    let area = screen.bounds(preview::information_id());
    let mut texts = texts_in(screen, area);
    texts.sort_by(|(_, a), (_, b)| (a.y, a.x).partial_cmp(&(b.y, b.x)).unwrap());
    texts.into_iter().map(|(text, _)| text).collect()
}

fn detail(screen: &mut Screen, label: &str) -> Option<String> {
    let area = screen.bounds(preview::information_id());
    let texts = texts_in(screen, area);
    let (_, at) = texts.iter().find(|(text, _)| text == label)?;
    texts
        .iter()
        .find(|(_, other)| (other.y - at.y).abs() < 1.0 && other.x > at.x)
        .map(|(text, _)| text.clone())
}

fn listed(screen: &mut Screen) -> Vec<String> {
    let area = screen.bounds(preview::content_id());
    texts_in(screen, area)
        .into_iter()
        .map(|(text, _)| text)
        .collect()
}

fn photo(path: PathBuf, width: u32, height: u32) {
    image::RgbImage::from_fn(width, height, |x, _| image::Rgb([200, (x % 250) as u8, 40]))
        .save(path)
        .unwrap();
}

#[test]
fn the_preview_opens_and_closes_with_its_key() {
    let mut screen = Screen::new();
    assert!(!screen.is_shown(&preview::information_id()));
    screen.command(Command::TogglePreview);
    assert!(screen.is_shown(&preview::information_id()));
    screen.command(Command::TogglePreview);
    assert!(!screen.is_shown(&preview::information_id()));
}

#[test]
fn settings_changed_in_a_row_are_saved_in_order() {
    let mut screen = Screen::new();
    for _ in 0..21 {
        screen.app.handle(Message::Command(Command::TogglePreview));
    }
    screen.send(Message::Nothing);
    assert!(screen.app.config.interface.preview);
    let (saved, _) = zestfiles_core::config::load(&screen.app.env.config_file).unwrap();
    assert!(saved.interface.preview);
}

#[test]
fn without_a_selection_the_preview_describes_the_folder() {
    let mut screen = with_preview(sample);
    let home = screen.home();
    screen.app.pane_mut().usage = Some(Usage {
        total: 500 * GIB,
        free: 180 * GIB,
        available: 170 * GIB,
    });
    let texts = information(&mut screen);
    assert_eq!(texts[0], "Home");
    assert_eq!(
        detail(&mut screen, "Contents").as_deref(),
        Some("3 folders, 3 files")
    );
    assert_eq!(
        detail(&mut screen, "Size of files").as_deref(),
        Some("22 B")
    );
    assert_eq!(detail(&mut screen, "Hidden").as_deref(), Some("1 item"));
    assert_eq!(
        detail(&mut screen, "Access").as_deref(),
        Some("Read and write")
    );
    assert_eq!(
        detail(&mut screen, "Free space").as_deref(),
        Some("170 GiB of 500 GiB")
    );
    assert_eq!(detail(&mut screen, "Git branch"), None);
    let pane = screen.app.pane_mut();
    pane.writable = false;
    pane.repository = Some(Repository {
        root: home,
        branch: "main".into(),
        ahead: 2,
        behind: 1,
        ..Repository::default()
    });
    assert_eq!(detail(&mut screen, "Access").as_deref(), Some("Read only"));
    assert_eq!(detail(&mut screen, "Git branch").as_deref(), Some("main"));
    assert_eq!(
        detail(&mut screen, "Upstream").as_deref(),
        Some("2 commits ahead, 1 behind")
    );
    screen.go(screen.path("Music"));
    assert_eq!(information(&mut screen)[0], "Music");
    assert_eq!(detail(&mut screen, "Contents").as_deref(), Some("No items"));
    for (location, title) in [
        (Location::Trash, "Trash"),
        (Location::Recent, "Recent"),
        (Location::Network, "Network"),
        (Location::Tag("work".into()), "work"),
    ] {
        screen.send(Message::Go(zestfiles::app::message::OpenIn::Here, location));
        assert_eq!(information(&mut screen)[0], title);
        assert_eq!(detail(&mut screen, "Access"), None);
    }
}

#[test]
fn a_folder_that_cannot_be_read_says_why() {
    let mut screen = with_preview(sample);
    screen.go(screen.path("missing"));
    let problem = detail(&mut screen, "Problem").unwrap();
    assert!(problem.ends_with("no such file or folder"), "{problem}");
}

#[test]
fn a_text_file_is_shown_line_by_line_without_wrapping() {
    let long = "a line that is much too long for the panel ".repeat(20);
    let text = format!("first\n\tindented\nab\ttab\n{long}\nlast\n");
    let shown = text
        .replace("\tindented", "    indented")
        .replace("ab\t", "ab  ");
    let mut screen = with_preview(|home| {
        write(home.join("notes.txt"), &text);
        write(home.join("short.txt"), "one\ntwo\n");
    });
    pick(&mut screen, &["short.txt"]);
    let two = screen.text_at("one\ntwo\n").height;
    pick(&mut screen, &["notes.txt"]);
    let bounds = screen
        .find_all(|candidate| match candidate {
            iced_test::selector::Candidate::Text {
                content, bounds, ..
            } if content.starts_with("first") => Some((content.to_string(), bounds)),
            _ => None,
        })
        .pop()
        .unwrap();
    assert_eq!(bounds.0, shown);
    let lines = bounds.1.height / (two / 3.0);
    assert!((lines - 6.0).abs() < 0.1, "{lines} lines");
    let area = screen.bounds(preview::content_id());
    assert!(bounds.1.width > area.width * 3.0);
    let area = window(&screen);
    let visible = screen.text_at(&shown);
    assert!(inside(visible, area));
}

#[test]
fn a_long_text_scrolls_and_the_next_file_starts_at_its_top() {
    let text = |word: &str| {
        (0..400)
            .map(|n| format!("{word} {n}\n"))
            .collect::<String>()
    };
    let mut screen = with_preview(|home| {
        write(home.join("one.txt"), text("one"));
        write(home.join("two.txt"), text("two"));
    });
    let offset = |screen: &mut Screen| {
        screen
            .find_all(|candidate| match candidate {
                iced_test::selector::Candidate::Scrollable {
                    id: Some(id),
                    translation,
                    ..
                } if *id == preview::content_id() => Some(translation.y),
                _ => None,
            })
            .pop()
            .unwrap()
    };
    pick(&mut screen, &["one.txt"]);
    assert_eq!(offset(&mut screen), 0.0);
    let point = screen.bounds(preview::content_id()).center();
    screen.move_to(point);
    screen.wheel(-10.0);
    assert!(offset(&mut screen) > 100.0);
    screen.send(Message::Nothing);
    assert!(offset(&mut screen) > 100.0);
    pick(&mut screen, &["two.txt"]);
    assert_eq!(offset(&mut screen), 0.0);
}

#[test]
fn a_huge_text_is_cut_and_says_so() {
    let mut screen = with_preview(|home| {
        write(home.join("big.log"), "0123456789abcde\n".repeat(10_000));
        write(home.join("small.log"), "0123456789abcde\n");
    });
    pick(&mut screen, &["big.log"]);
    assert!(screen.shows("Only the beginning is shown"));
    pick(&mut screen, &["small.log"]);
    assert!(!screen.shows("Only the beginning is shown"));
}

#[test]
fn a_changed_file_is_read_again() {
    let mut screen = with_preview(sample);
    pick(&mut screen, &["alpha.txt"]);
    assert!(screen.shows("alpha\n"));
    write(screen.path("alpha.txt"), "something else\n");
    screen.wait("the new text", |app| {
        app.preview.as_ref().is_some_and(|(_, preview)| {
            matches!(&preview.content, Content::Text { text, .. } if text == "something else\n")
        })
    });
    assert!(screen.shows("something else\n") && !screen.shows("alpha\n"));
    assert_eq!(detail(&mut screen, "Size").as_deref(), Some("15 B"));
}

#[test]
fn a_selected_folder_lists_what_is_in_it() {
    let mut screen = with_preview(|home| {
        sample(home);
        for number in 0..130 {
            write(home.join(format!("Pictures/{number:03}.txt")), "");
        }
    });
    pick(&mut screen, &["Documents"]);
    assert_eq!(information(&mut screen)[0], "Documents");
    assert!(screen.shows("2 items"));
    assert_eq!(listed(&mut screen), ["letter.txt", "notes.md"]);
    pick(&mut screen, &["Music"]);
    assert!(screen.shows("Empty folder"));
    assert!(!screen.is_shown(&preview::content_id()));
    pick(&mut screen, &["Pictures"]);
    assert!(screen.shows("130 items"));
    assert!(listed(&mut screen).contains(&"000.txt".into()));
    let point = screen.bounds(preview::content_id()).center();
    screen.move_to(point);
    screen.wheel(-200.0);
    assert!(screen.shows("30 more"));
}

#[test]
fn an_empty_and_a_binary_file_have_no_text() {
    let mut screen = with_preview(|home| {
        write(home.join("empty.txt"), "");
        write(home.join("data.bin"), [0, 1, 2, 255].repeat(100));
    });
    pick(&mut screen, &["empty.txt"]);
    assert!(screen.shows("Empty file"));
    pick(&mut screen, &["data.bin"]);
    assert!(!screen.shows("Empty file"));
    assert!(!screen.is_shown(&preview::content_id()));
    assert_eq!(detail(&mut screen, "Size").as_deref(), Some("400 B"));
    assert!(detail(&mut screen, "Modified").is_some());
    assert!(detail(&mut screen, "Permissions").is_some());
}

#[test]
fn a_picture_is_shown_with_its_dimensions() {
    let mut config = plain();
    config.interface.preview = true;
    config.view.thumbnails = false;
    let mut screen = Screen::with(config, |home| {
        photo(home.join("wide.png"), 800, 400);
        photo(home.join("tiny.png"), 24, 16);
        write(home.join("broken.png"), "no picture");
    });
    pick(&mut screen, &["wide.png"]);
    assert_eq!(
        detail(&mut screen, "Dimensions").as_deref(),
        Some("800 × 400")
    );
    let bounds = screen.bounds(preview::picture_id());
    let panel = screen.bounds(preview::information_id());
    assert!(inside(bounds, panel) && bounds.width > panel.width * 0.8);
    assert!((bounds.width / bounds.height - 2.0).abs() < 0.05);
    let colour = pixel(&mut screen, bounds.center());
    assert!(colour.r > 0.7 && colour.b < 0.3, "{colour:?}");
    pick(&mut screen, &["tiny.png"]);
    assert_eq!(screen.bounds(preview::picture_id()).height, 16.0);
    pick(&mut screen, &["broken.png"]);
    assert!(!screen.is_shown(&preview::picture_id()));
    assert_eq!(information(&mut screen)[0], "broken.png");
}

#[test]
fn a_picture_above_the_limit_is_not_loaded() {
    let mut config = plain();
    config.interface.preview = true;
    config.view.thumbnail_limit_mb = 0;
    let mut screen = Screen::with(config, |home| photo(home.join("wide.png"), 80, 40));
    pick(&mut screen, &["wide.png"]);
    assert!(!screen.is_shown(&preview::picture_id()));
}

fn show(screen: &mut Screen, name: &str, content: Content, details: &[(&str, &str)]) {
    pick(screen, &[name]);
    screen.app.preview = Some((
        screen.path(name),
        Preview {
            content,
            details: details
                .iter()
                .map(|(label, value)| (label.to_string(), value.to_string()))
                .collect(),
        },
    ));
}

#[test]
fn an_archive_lists_its_items_with_sizes() {
    let mut screen = with_preview(sample);
    let item = |path: &str, size, is_dir| Item {
        path: path.into(),
        size,
        modified: None,
        is_dir,
    };
    let items = vec![item("docs/", 0, true), item("docs/a.txt", 2048, false)];
    show(
        &mut screen,
        "alpha.txt",
        Content::Archive { items, total: 502 },
        &[],
    );
    assert!(screen.shows("502 items"));
    assert_eq!(
        listed(&mut screen),
        ["docs/", "docs/a.txt", "2 KiB", "500 more"]
    );
    show(
        &mut screen,
        "alpha.txt",
        Content::Archive {
            items: Vec::new(),
            total: 0,
        },
        &[],
    );
    assert!(screen.shows("Empty archive"));
}

#[test]
fn music_and_films_show_what_is_known_about_them() {
    let mut screen = with_preview(sample);
    show(
        &mut screen,
        "alpha.txt",
        Content::None,
        &[("Duration", "3 min 20 s"), ("Artist", "Somebody")],
    );
    assert_eq!(
        detail(&mut screen, "Duration").as_deref(),
        Some("3 min 20 s")
    );
    assert_eq!(detail(&mut screen, "Artist").as_deref(), Some("Somebody"));
    assert!(!screen.is_shown(&preview::picture_id()));
    let cover = screen.path("cover.png");
    for (width, height, shown) in [(60, 40, 40.0), (512, 128, 64.0), (100, 900, 210.0)] {
        photo(cover.clone(), width, height);
        screen.app.preview_picture = Some((
            screen.path("alpha.txt"),
            iced::widget::image::Handle::from_bytes(fs::read(&cover).unwrap()),
        ));
        assert_eq!(screen.bounds(preview::picture_id()).height, shown);
    }
}

#[test]
fn several_items_are_counted_and_named() {
    let mut screen = with_preview(sample);
    screen.key("ctrl+a");
    assert_eq!(information(&mut screen)[0], "6 items selected");
    assert_eq!(
        detail(&mut screen, "Contents").as_deref(),
        Some("3 folders, 3 files")
    );
    assert_eq!(
        detail(&mut screen, "Size of files").as_deref(),
        Some("22 B")
    );
    assert_eq!(listed(&mut screen), screen.names());
    pick(&mut screen, &["alpha.txt", "beta.txt"]);
    assert_eq!(detail(&mut screen, "Size").as_deref(), Some("16 B"));
    pick(&mut screen, &["Documents", "Music"]);
    assert_eq!(detail(&mut screen, "Size of files"), None);
    assert_eq!(
        detail(&mut screen, "Contents").as_deref(),
        Some("2 folders")
    );
}

#[test]
fn tags_and_the_git_state_belong_to_the_file() {
    let mut screen = with_preview(sample);
    let (alpha, root) = (screen.path("alpha.txt"), screen.home());
    let pane = screen.app.pane_mut();
    pane.tags
        .insert(alpha.clone(), vec!["red".into(), "work".into()]);
    pane.repository = Some(Repository {
        root,
        branch: "main".into(),
        statuses: [(alpha, Status::Modified)].into_iter().collect(),
        ..Repository::default()
    });
    pick(&mut screen, &["alpha.txt"]);
    assert!(screen.shows("Red") && screen.shows("work"));
    assert_eq!(detail(&mut screen, "Git").as_deref(), Some("Modified"));
    let red = screen.text_at("Red");
    let dot = pixel(&mut screen, Point::new(red.x - 8.0, red.center().y));
    assert!(dot.r > 0.7 && dot.r > dot.g * 1.5, "{dot:?}");
    pick(&mut screen, &["beta.txt"]);
    assert_eq!(detail(&mut screen, "Tags"), None);
    assert_eq!(detail(&mut screen, "Git"), None);
    for (status, text) in [
        (Status::Ignored, "Ignored"),
        (Status::Untracked, "Not tracked"),
        (Status::Added, "Added"),
        (Status::Deleted, "Deleted"),
        (Status::Conflicted, "In conflict"),
    ] {
        let beta = screen.path("beta.txt");
        let repository = screen.app.pane_mut().repository.as_mut().unwrap();
        repository.statuses.insert(beta, status);
        assert_eq!(detail(&mut screen, "Git").as_deref(), Some(text));
    }
}

#[test]
fn links_show_where_they_lead() {
    let mut screen = with_preview(|home| {
        write(home.join("real.txt"), "text\n");
        std::os::unix::fs::symlink("real.txt", home.join("good")).unwrap();
        std::os::unix::fs::symlink("nowhere", home.join("broken")).unwrap();
    });
    pick(&mut screen, &["good"]);
    assert_eq!(detail(&mut screen, "Links to").as_deref(), Some("real.txt"));
    assert!(screen.shows("text\n"));
    pick(&mut screen, &["broken"]);
    assert_eq!(detail(&mut screen, "Links to").as_deref(), Some("nowhere"));
    assert_eq!(detail(&mut screen, "Size"), None);
}

#[test]
fn a_file_in_the_trash_shows_where_it_was() {
    let mut screen = with_preview(sample);
    screen.go(screen.path("Documents"));
    screen.select(&["letter.txt"]);
    screen.key("delete");
    screen.send(Message::Go(
        zestfiles::app::message::OpenIn::Here,
        Location::Trash,
    ));
    pick(&mut screen, &["letter.txt"]);
    assert_eq!(information(&mut screen)[0], "letter.txt");
    assert_eq!(
        detail(&mut screen, "Deleted from").as_deref(),
        Some("~/Documents")
    );
    assert_eq!(detail(&mut screen, "Deleted").as_deref(), Some("Just now"));
    assert!(screen.shows("Dear reader\n"));
}

#[test]
fn a_file_that_cannot_be_read_says_why() {
    let mut screen = with_preview(sample);
    screen.go("/proc/self");
    pick(&mut screen, &["mem"]);
    assert!(detail(&mut screen, "Problem").is_some());
    assert!(!screen.app.awaits_preview());
}

#[test]
fn a_slow_preview_says_that_it_loads() {
    let mut screen = with_preview(sample);
    pick(&mut screen, &["alpha.txt"]);
    assert!(!screen.app.awaits_preview() && screen.app.tick_every().is_none());
    screen.app.preview = None;
    screen.app.preview_since = screen.app.now;
    assert!(screen.app.tick_every().is_some());
    assert!(!screen.shows("Loading"));
    screen.app.now += Duration::from_secs(1);
    assert!(screen.shows("Loading"));
}

#[test]
fn the_preview_stays_in_order_in_every_window() {
    for (theme, size, area) in looks() {
        let mut config = look(theme, size);
        config.interface.preview = true;
        config.interface.sidebar = false;
        config.interface.preview_width = if area.width < 500.0 { 180.0 } else { 280.0 };
        let mut screen = Screen::with(config, |home| {
            for name in odd_names() {
                write(home.join(name), "x\n");
            }
            photo(home.join("photo.png"), 300, 900);
            write(
                home.join("folder").join("n".repeat(200)),
                "many words ".repeat(20),
            );
        });
        screen.resize(area.width, area.height);
        for name in screen.names() {
            pick(&mut screen, &[&name]);
            let what = format!("{theme} {size} {area:?} {name}");
            let path = screen.app.pane().selected_paths().remove(0);
            screen
                .app
                .pane_mut()
                .tags
                .insert(path, vec!["red".into(), "a tag with a long name".repeat(4)]);
            let information = screen.bounds(preview::information_id());
            assert!(information.height >= size * 4.0, "{what}: {information:?}");
            assert_tidy(&mut screen, information, &what);
            if screen.is_shown(&preview::content_id()) {
                let content = screen.bounds(preview::content_id());
                assert!(content.height >= size * 2.0, "{what}: {content:?}");
                assert!(content.y + 1.0 >= information.y + information.height);
                assert_tidy(&mut screen, content, &what);
            }
        }
        screen.key("ctrl+a");
        let content = screen.bounds(preview::content_id());
        assert_tidy(&mut screen, content, "several");
    }
}

fn start_drag(screen: &mut Screen, names: &[&str], point: Point) {
    screen.app.drag = Some(Drag {
        paths: names.iter().map(|name| screen.path(name)).collect(),
        copy_only: false,
        own: true,
        native: false,
        point,
        over: None,
        action: None,
        since: Instant::now(),
        edge: None,
    });
    screen.send(Message::Drag(DragMessage::Motion(point)));
}

fn on_folder(screen: &mut Screen, name: &str) -> Point {
    let pane = screen.app.pane();
    let zone = DropZone::Pane(pane.id);
    let index = pane.index_of(&screen.path(name)).unwrap();
    let rect = pane.geometry(&screen.app.config).rect(index).unwrap();
    let bounds = screen.zone(&zone);
    Point::new(bounds.x + rect.center_x(), bounds.y + rect.center_y())
}

#[test]
fn the_drag_label_tells_what_a_drop_does() {
    let mut screen = Screen::new();
    let point = on_folder(&mut screen, "Music");
    start_drag(&mut screen, &["alpha.txt"], point);
    assert!(screen.shows("alpha.txt") && screen.shows("Move to Music"));
    screen.hold(Modifiers::CTRL);
    assert!(screen.shows("Copy to Music") && !screen.shows("Move to Music"));
    screen.hold(Modifiers::CTRL | Modifiers::SHIFT);
    assert!(screen.shows("Link in Music"));
    screen.hold(Modifiers::empty());
    assert!(screen.shows("Move to Music"));
    let label = screen.bounds(drag::label_id());
    assert!(!label.contains(point) && label.x - point.x < 40.0 && label.y - point.y < 40.0);
    screen.app.config.behaviour.ask_on_drop = true;
    assert!(screen.shows("Drop into Music"));
    screen.send(Message::Drag(DragMessage::Finished(None)));
    assert!(!screen.is_shown(&drag::label_id()));
}

#[test]
fn the_drag_label_shows_only_the_files_where_nothing_would_happen() {
    let mut screen = Screen::new();
    let point = on_folder(&mut screen, "alpha.txt");
    start_drag(&mut screen, &["alpha.txt", "beta.txt", "Music"], point);
    assert!(screen.shows("3 items"));
    assert!(!screen.shows_part("Move to") && !screen.shows_part("Copy to"));
}

#[test]
fn the_drag_label_names_the_trash_and_the_bookmarks() {
    let mut screen = Screen::new();
    start_drag(&mut screen, &["Music"], Point::new(400.0, 300.0));
    for (zone, action, text) in [
        (DropZone::Trash, DropAction::Move, "Move to trash"),
        (DropZone::Bookmarks, DropAction::Link, "Add to bookmarks"),
    ] {
        let drag = screen.app.drag.as_mut().unwrap();
        drag.action = Some(action);
        drag.over = Some(DropTarget {
            zone,
            folder: None,
            item: None,
        });
        assert!(screen.shows(text));
    }
}

#[test]
fn only_folders_can_become_bookmarks() {
    let mut screen = Screen::new();
    for (name, action) in [("Music", Some(DropAction::Link)), ("alpha.txt", None)] {
        start_drag(&mut screen, &[name], Point::new(400.0, 300.0));
        let zone = Rectangle::new(Point::new(300.0, 200.0), Size::new(200.0, 200.0));
        screen.send(Message::Drag(DragMessage::Located {
            point: Point::new(400.0, 300.0),
            zones: vec![(DropZone::Bookmarks, zone)],
            dropped: None,
        }));
        assert_eq!(screen.app.drag.as_ref().unwrap().action, action);
    }
}

#[test]
fn files_from_other_programs_show_where_they_go() {
    let mut screen = Screen::new();
    let point = on_folder(&mut screen, "Music");
    screen.send(Message::Drag(DragMessage::Motion(point)));
    assert!(screen.shows("Copy to Music"));
    screen.send(Message::Drag(DragMessage::Leave));
    assert!(!screen.is_shown(&drag::label_id()));
}

#[test]
fn a_drag_that_left_the_window_has_no_label() {
    let mut screen = Screen::new();
    let point = on_folder(&mut screen, "Music");
    start_drag(&mut screen, &["alpha.txt"], point);
    screen.app.drag.as_mut().unwrap().native = true;
    assert!(screen.is_shown(&drag::label_id()));
    screen.send(Message::Drag(DragMessage::Leave));
    assert!(screen.app.drag.is_some());
    assert!(!screen.is_shown(&drag::label_id()));
}

#[test]
fn the_drag_label_stays_inside_the_window_and_lets_clicks_through() {
    for (theme, size, area) in looks() {
        let mut screen = Screen::with(look(theme, size), |home| {
            for name in odd_names() {
                write(home.join(name), "x");
            }
        });
        screen.resize(area.width, area.height);
        let target = DropTarget {
            zone: DropZone::Folder(screen.home()),
            folder: Some("/a/folder with quite a long name that goes on and on".into()),
            item: None,
        };
        for path in screen
            .app
            .pane()
            .order()
            .into_iter()
            .map(Path::to_path_buf)
            .collect::<Vec<_>>()
        {
            for x in [0.0, 0.5, 0.97, 1.0] {
                for y in [0.0, 0.5, 0.97, 1.0] {
                    let point = Point::new(area.width * x, area.height * y);
                    screen.app.drag = Some(Drag {
                        paths: vec![path.clone()],
                        copy_only: false,
                        own: true,
                        native: false,
                        point,
                        over: Some(target.clone()),
                        action: Some(DropAction::Copy),
                        since: Instant::now(),
                        edge: None,
                    });
                    let label = screen.bounds(drag::label_id());
                    let window = window(&screen);
                    let what = format!("{theme} {size} {area:?} {point:?} {label:?}");
                    assert!(inside(label, window), "{what}");
                    assert!(!label.contains(point), "{what}");
                    assert!(label.height > size * 2.0, "{what}");
                }
            }
        }
    }
    let mut screen = Screen::new();
    let slider = screen.bounds(statusbar::zoom_id());
    let point = Point::new(slider.x, slider.y - 24.0);
    start_drag(&mut screen, &["alpha.txt"], point);
    let label = screen.bounds(drag::label_id());
    screen.app.drag.as_mut().unwrap().point.y += slider.center().y - label.center().y;
    let label = screen.bounds(drag::label_id());
    let click = Point::new(slider.x + slider.width - 0.5, slider.center().y);
    assert!(label.contains(click), "{label:?} {click:?}");
    screen.click_at(click, Button::Left);
    assert_eq!(screen.app.pane().zoom, 256);
}

#[test]
fn the_bottom_takes_its_colours_from_the_theme() {
    for theme in ["dark", "light"] {
        let mut config = look(theme, 14.0);
        config.interface.preview = true;
        let mut screen = Screen::with(config, sample);
        add_job(&mut screen, "Copy films", &[]);
        let style = screen.app.style;
        let area = status_area(&screen);
        let bar = pixel(&mut screen, Point::new(4.0, area.center().y));
        let list = screen.bounds(jobs::list_id());
        let job = pixel(&mut screen, Point::new(4.0, list.center().y));
        assert_eq!((bar, job), (style.toolbar, style.toolbar));
        let (x, width) = (list.x + 12.0, 40.0);
        screen.app.jobs[0].progress = bytes(1, 1, "a");
        let file = screen.folder.path().join("bar.png");
        screen.picture(&file);
        let picture = image::open(&file).unwrap().into_rgb8();
        let accent = style.accent.into_rgba8();
        let found = (list.y as u32..(list.y + list.height) as u32)
            .any(|y| picture.get_pixel((x + width) as u32, y).0 == accent[..3]);
        assert!(found, "{theme}: no progress in the accent colour");
    }
}

#[test]
fn the_bars_leave_room_for_large_text() {
    for size in [11.0, 14.0, 24.0, 32.0] {
        let mut config = plain();
        config.appearance.font_size = size;
        config.interface.always_show_tabs = true;
        let mut screen = Screen::with(config, sample);
        let window = Rectangle::with_size(Size::new(1200.0, 800.0));
        let status = status_height(size);
        let text = screen.text_at("3 folders, 3 files, 1 hidden");
        assert!(text.y >= window.height - status + 2.0, "{size}: {text:?}");
        assert!(text.y + text.height <= window.height - 2.0, "{size}");
        let tab = screen.zone(&DropZone::Tab(0));
        assert_eq!(tab.height, tabs_height(size));
        let pane = screen.app.pane().id;
        let files = screen.zone(&DropZone::Pane(pane));
        assert_eq!(files.y, tab.y + tab.height, "{size}");
        assert_eq!(files.y + files.height, window.height - status, "{size}");
    }
}
