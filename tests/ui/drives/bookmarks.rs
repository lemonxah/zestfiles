use crate::support::{Screen, plain, sample};
use iced::mouse::Button;
use iced::{Point, Rectangle};
use std::path::{Path, PathBuf};
use zestfiles::app::Drag;
use zestfiles::app::message::{DragMessage, DropAction, DropZone, Message, SidebarMessage};
use zestfiles_core::config::Section;
use zestfiles_core::nav::Location;
use zestfiles_core::places::{Bookmark, read_bookmarks, write_bookmarks};

const NAMES: [&str; 4] = ["Documents", "Music", "Pictures", "Videos"];

fn screen() -> Screen {
    let mut config = plain();
    config.interface.sections = vec![Section::Bookmarks];
    let mut screen = Screen::with(config, |home: &Path| {
        sample(home);
        std::fs::create_dir(home.join("Videos")).unwrap();
        std::fs::create_dir(home.join("Work")).unwrap();
    });
    let mut bookmarks: Vec<Bookmark> = NAMES
        .iter()
        .map(|name| Bookmark::for_path(&screen.path(name)))
        .collect();
    bookmarks[2] = Bookmark {
        uri: "sftp://box/srv".into(),
        label: Some("Pictures".into()),
    };
    write_bookmarks(&screen.app.env.bookmarks_file, &bookmarks).unwrap();
    screen.send(Message::Sidebar(SidebarMessage::Refresh));
    assert_eq!(names(&screen), NAMES);
    screen
}

fn names(screen: &Screen) -> Vec<String> {
    let saved = read_bookmarks(&screen.app.env.bookmarks_file).unwrap();
    assert_eq!(saved, screen.app.sidebar.bookmarks);
    saved.iter().map(Bookmark::title).collect()
}

fn row(screen: &mut Screen, index: usize) -> Rectangle {
    screen.zone(&DropZone::BookmarkRow(index))
}

fn part(area: Rectangle, height: f32) -> Point {
    Point::new(area.x + 40.0, area.y + area.height * height)
}

fn grab(screen: &mut Screen, from: usize, to: Point) {
    let start = row(screen, from);
    screen.move_to(start.center());
    screen.press(Button::Left);
    screen.move_to(to);
}

fn drag(screen: &mut Screen, from: usize, to: Point) {
    grab(screen, from, to);
    screen.release(Button::Left);
}

fn hover(screen: &mut Screen, paths: &[PathBuf], point: Point) {
    screen.app.drag = Some(Drag {
        paths: paths.to_vec(),
        copy_only: false,
        own: true,
        native: true,
        point,
        over: None,
        action: None,
        since: screen.app.now,
        edge: None,
    });
    screen.send(Message::Drag(DragMessage::Motion(point)));
}

fn drop(screen: &mut Screen, paths: &[PathBuf], point: Point) {
    hover(screen, paths, point);
    screen.send(Message::Drag(DragMessage::Drop {
        point,
        paths: paths.to_vec(),
        action: DropAction::Move,
    }));
}

#[test]
fn bookmarks_are_put_in_order_by_dragging() {
    let mut screen = screen();
    let home = Location::Path(screen.home());
    let below = part(row(&mut screen, 2), 0.8);
    drag(&mut screen, 0, below);
    assert_eq!(names(&screen), ["Music", "Pictures", "Documents", "Videos"]);
    let top = part(row(&mut screen, 0), 0.2);
    drag(&mut screen, 3, top);
    assert_eq!(names(&screen), ["Videos", "Music", "Pictures", "Documents"]);
    let last = row(&mut screen, 3);
    let under = Point::new(last.center_x(), last.y + last.height + 6.0);
    drag(&mut screen, 1, under);
    assert_eq!(names(&screen), ["Videos", "Pictures", "Documents", "Music"]);
    assert_eq!(*screen.app.pane().location(), home);

    let place = row(&mut screen, 0).center();
    screen.click_at(place, Button::Left);
    assert_eq!(screen.app.pane().folder(), Some(&*screen.path("Videos")));
}

#[test]
fn a_bookmark_that_is_dropped_elsewhere_stays_where_it_is() {
    let mut screen = screen();
    let home = Location::Path(screen.home());
    let own = part(row(&mut screen, 1), 0.9);
    drag(&mut screen, 1, own);
    let beside = part(row(&mut screen, 2), 0.2);
    drag(&mut screen, 1, beside);
    drag(&mut screen, 1, Point::new(700.0, 300.0));
    let target = part(row(&mut screen, 3), 0.9);
    grab(&mut screen, 0, target);
    screen.key("escape");
    screen.release(Button::Left);
    grab(&mut screen, 0, target);
    screen.press(Button::Right);
    screen.release(Button::Left);
    assert_eq!(names(&screen), NAMES);
    assert_eq!(*screen.app.pane().location(), home);
    assert!(screen.app.menu.is_none());
}

#[test]
fn a_folder_dropped_between_two_bookmarks_becomes_one_there() {
    let mut screen = screen();
    let work = [screen.path("Work")];
    let edge = part(row(&mut screen, 1), 0.1);
    hover(&mut screen, &work, edge);
    let over = screen.app.drag.as_ref().unwrap().over.clone().unwrap();
    assert_eq!(over.zone, DropZone::BookmarkGap(1));
    assert!(screen.shows("Add to bookmarks"));
    drop(&mut screen, &work, edge);
    let expected = ["Documents", "Work", "Music", "Pictures", "Videos"];
    assert_eq!(names(&screen), expected);
    assert!(work[0].is_dir());

    let edge = part(row(&mut screen, 4), 0.95);
    drop(&mut screen, &work, edge);
    assert_eq!(names(&screen).last().unwrap(), "Work");
    assert_eq!(names(&screen).len(), 5);
}

#[test]
fn the_middle_of_a_bookmark_and_files_go_into_the_folder() {
    let mut screen = screen();
    let work = screen.path("Work");
    let middle = row(&mut screen, 1).center();
    drop(&mut screen, &[work], middle);
    assert!(screen.path("Music/Work").is_dir());
    let file = screen.path("alpha.txt");
    let edge = part(row(&mut screen, 1), 0.1);
    drop(&mut screen, &[file], edge);
    assert!(screen.path("Music/alpha.txt").exists());
    let file = screen.path("beta.txt");
    let edge = part(row(&mut screen, 2), 0.1);
    drop(&mut screen, std::slice::from_ref(&file), edge);
    assert!(file.exists());
    assert_eq!(names(&screen), NAMES);
}
