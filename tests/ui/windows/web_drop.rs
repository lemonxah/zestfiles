use super::stand_in;
use crate::support::{Screen, plain, sample, write};
use iced::Point;
use iced::mouse::Button;
use std::time::Duration;
use zestfiles::app::dialog::Dialog;
use zestfiles::app::effect::{Effect, JobSpec};
use zestfiles::app::message::{DragMessage, Dropped, Message};
use zestfiles::ui::jobs;
use zestfiles_core::keymap::Command;
use zestfiles_core::web::SentPicture;

pub const ADDRESS: &str = "https://a.example/files/report.pdf?key=1";

pub fn install_curl(screen: &Screen, script: &str) {
    let curl = screen.app.env.curl.clone();
    let folder = curl.parent().unwrap();
    std::fs::create_dir_all(folder).unwrap();
    let program = stand_in(folder, script);
    std::fs::rename(program, curl).unwrap();
}

fn with_curl(script: &str) -> Screen {
    let screen = Screen::new();
    install_curl(&screen, script);
    screen
}

pub fn drop_at(screen: &mut Screen, point: Point, dropped: Dropped) {
    screen.send(Message::Drag(DragMessage::Motion(point)));
    assert!(screen.did(|effect| matches!(effect, Effect::AcceptDrop(Some(_)))));
    screen.send(Message::Drag(DragMessage::DropOther { point, dropped }));
    assert!(screen.app.drag.is_none());
}

pub fn link(title: Option<&str>) -> Dropped {
    Dropped::Link {
        url: ADDRESS.into(),
        title: title.map(str::to_string),
    }
}

fn read(screen: &Screen, name: &str) -> String {
    std::fs::read_to_string(screen.path(name)).unwrap()
}

#[test]
fn a_dropped_link_can_be_saved_as_a_file() {
    let mut screen = with_curl("cat > /dev/null; printf 'contents'");
    let before = screen.names();
    let point = screen.file_point("Music");
    drop_at(&mut screen, point, link(None));
    assert!(screen.shows("Save “report.pdf”?"));
    assert!(screen.shows("From a.example to “Music”."));
    assert!(!screen.path("Music/report.pdf").exists());
    screen.click("Save the file");
    screen.wait("the file", |app| app.jobs.is_empty());
    assert_eq!(read(&screen, "Music/report.pdf"), "contents");
    assert_eq!(screen.names(), before);
    screen.command(Command::Undo);
    screen.wait("the undo", |app| app.jobs.is_empty());
    assert!(!screen.path("Music/report.pdf").exists());
}

#[test]
fn enter_saves_the_file_next_to_the_others() {
    let mut screen = with_curl("cat > /dev/null; printf 'new'");
    write(screen.path("report.pdf"), "old");
    for _ in 0..2 {
        let point = screen.empty_point();
        drop_at(&mut screen, point, link(Some("The report")));
        assert!(screen.shows("Save “The report”?"));
        screen.key("enter");
        screen.wait("the file", |app| app.jobs.is_empty());
    }
    assert_eq!(read(&screen, "report.pdf"), "old");
    assert_eq!(read(&screen, "report (2).pdf"), "new");
    assert_eq!(read(&screen, "report (3).pdf"), "new");
}

#[test]
fn a_dropped_link_can_be_saved_as_a_link() {
    let mut screen = with_curl("exit 1");
    let point = screen.empty_point();
    drop_at(&mut screen, point, link(Some("../One/two")));
    screen.click("Save a link");
    assert_eq!(
        read(&screen, "One-two.url"),
        format!("[InternetShortcut]\r\nURL={ADDRESS}\r\n")
    );
    assert!(screen.app.dialogs.is_empty());
    assert!(!screen.did(|effect| matches!(effect, Effect::Job { .. })));
}

#[test]
fn a_dropped_link_can_be_refused() {
    let mut screen = with_curl("exit 1");
    let before = screen.names();
    for close in ["Cancel", "escape"] {
        let point = screen.empty_point();
        drop_at(&mut screen, point, link(None));
        assert!(matches!(
            screen.app.dialogs.last(),
            Some(Dialog::WebDrop(_))
        ));
        if close == "Cancel" {
            screen.click(close);
        } else {
            screen.key(close);
        }
        assert!(screen.app.dialogs.is_empty());
    }
    screen.command(Command::Reload);
    assert_eq!(screen.names(), before);
}

#[test]
fn without_curl_only_the_link_is_offered() {
    let mut screen = Screen::new();
    let point = screen.empty_point();
    drop_at(&mut screen, point, link(None));
    assert!(!screen.shows("Save the file"));
    assert!(screen.shows_part("curl is not installed"));
    screen.key("enter");
    assert!(read(&screen, "report.pdf.url").contains(ADDRESS));
}

#[test]
fn a_failed_download_is_reported_and_leaves_nothing() {
    let mut screen =
        with_curl("printf 'half'; echo 'curl: (22) It returned error: 404' >&2; exit 22");
    let before = screen.names();
    let point = screen.empty_point();
    drop_at(&mut screen, point, link(None));
    screen.click("Save the file");
    screen.wait("the end", |app| app.jobs.is_empty());
    assert!(
        screen.shows_part("“report.pdf” could not be saved from a.example: It returned error: 404")
    );
    screen.command(Command::Reload);
    assert_eq!(screen.names(), before);
}

#[test]
fn a_download_shows_progress_and_can_be_cancelled() {
    let mut screen = with_curl(
        "printf 'HTTP/2 200\\r\\ncontent-length: 8\\r\\n' >&2; printf 'half'; exec sleep 40",
    );
    let id = screen.app.start_job(JobSpec::Download {
        address: ADDRESS.into(),
        folder: screen.home(),
        picture: None,
    });
    screen.app.jobs[0].paused = true;
    screen.send(Message::Nothing);
    screen.wait("the first part", |app| {
        let progress = &app.jobs[0].progress;
        (progress.done_bytes, progress.total_bytes) == (4, 8)
    });
    screen.app.jobs[0].started -= Duration::from_secs(1);
    assert!(screen.shows("Save “report.pdf”"));
    screen.click_id(jobs::cancel_id(id));
    screen.wait("the end", |app| app.jobs.is_empty());
    let left: Vec<_> = std::fs::read_dir(screen.home())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.contains("report"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_dropped_picture_becomes_a_file() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("Dropped picture.png"), "old");
    });
    let picture = |mime: &str, name: Option<&str>| Dropped::Data {
        address: Some("blob:https://a.example/1".into()),
        picture: SentPicture {
            mime: mime.into(),
            name: name.map(str::to_string),
            data: b"\x89PNG\r\n\x00\xff".to_vec(),
        },
    };
    let point = screen.empty_point();
    drop_at(&mut screen, point, picture("image/png", None));
    let point = screen.file_point("Music");
    let named = picture("application/octet-stream", Some("../../.cat.webp"));
    drop_at(&mut screen, point, named);
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(read(&screen, "Dropped picture.png"), "old");
    for name in ["Dropped picture (2).png", "Music/cat.webp"] {
        let written = std::fs::read(screen.path(name)).unwrap();
        assert_eq!(written, b"\x89PNG\r\n\x00\xff", "{name}");
    }
}

fn dragged_picture() -> Dropped {
    Dropped::Data {
        address: Some("https://a.example/cat.jpg".into()),
        picture: SentPicture {
            mime: "image/png".into(),
            name: Some("cat.jpg".into()),
            data: b"copy".to_vec(),
        },
    }
}

#[test]
fn a_dropped_picture_is_fetched_from_its_page_without_a_question() {
    let mut screen =
        with_curl("cat > /dev/null; printf 'Content-Type: image/jpeg\\r\\n' >&2; printf original");
    let point = screen.file_point("Music");
    drop_at(&mut screen, point, dragged_picture());
    assert!(screen.app.dialogs.is_empty());
    screen.wait("the picture", |app| app.jobs.is_empty());
    assert_eq!(read(&screen, "Music/cat.jpg"), "original");
    assert!(screen.toasts().is_empty(), "{:?}", screen.toasts());
    screen.command(Command::Undo);
    screen.wait("the undo", |app| app.jobs.is_empty());
    assert!(!screen.path("Music/cat.jpg").exists());
}

#[test]
fn the_copy_of_the_browser_is_saved_when_the_page_does_not_answer() {
    let refusing = with_curl("echo 'curl: (22) It returned error: 403' >&2; exit 22");
    for (mut screen, reason) in [
        (refusing, "It returned error: 403"),
        (Screen::new(), "curl is not installed"),
    ] {
        let point = screen.empty_point();
        drop_at(&mut screen, point, dragged_picture());
        screen.wait("the picture", |app| app.jobs.is_empty());
        assert_eq!(read(&screen, "cat.png"), "copy");
        assert!(!screen.path("cat.jpg").exists());
        assert!(screen.shows_part(reason), "{:?}", screen.toasts());
        assert!(screen.shows_part("The copy from the browser was saved"));
    }
}

#[test]
fn links_are_only_taken_by_folders() {
    let mut screen = with_curl("exit 1");
    let trash = screen
        .zone(&zestfiles::app::message::DropZone::Trash)
        .center();
    drop_at(&mut screen, trash, link(None));
    assert!(screen.app.dialogs.is_empty());
    let point = screen.empty_point();
    let odd = Dropped::Link {
        url: "file:///etc/passwd".into(),
        title: None,
    };
    drop_at(&mut screen, point, odd);
    assert!(screen.app.dialogs.is_empty());
    screen.click_at(point, Button::Left);
}
