use crate::support::Screen;
use std::path::PathBuf;
use zestfiles::app::message::{Message, PaneMessage};
use zestfiles_core::config::ViewMode;
use zestfiles_core::keymap::Command;
use zestfiles_core::session;
use zestfiles_core::view::{GroupKey, SortKey};

const ALL: &str = "Use this view for all folders";
const FORGET: &str = "Forget the views of all folders";

type Look = (ViewMode, SortKey, GroupKey, u32);

fn look(screen: &Screen) -> Look {
    let pane = screen.app.pane();
    (pane.mode, pane.sort.key, pane.group, pane.zoom)
}

fn set(screen: &mut Screen, message: PaneMessage) {
    let id = screen.app.pane().id;
    screen.send(Message::Pane(id, message));
}

fn choose(screen: &mut Screen, label: &str) {
    screen.app.menu = Some(zestfiles::app::menu::Menu::new(
        iced::Point::new(20.0, 20.0),
        screen.app.main_menu(),
    ));
    screen.choose(label);
    assert!(screen.app.menu.is_none());
}

fn look_in(screen: &mut Screen, folder: &str) -> Look {
    screen.go(screen.path(folder));
    look(screen)
}

fn remembered(screen: &Screen) -> Vec<PathBuf> {
    let saved = session::load(&screen.app.env.session_file);
    assert_eq!(saved.folders, screen.app.session.folders);
    saved.folders.into_iter().map(|view| view.path).collect()
}

fn prepared() -> (Screen, Look, Look) {
    let mut screen = Screen::new();
    screen.go(screen.path("Documents"));
    set(&mut screen, PaneMessage::SetMode(ViewMode::Compact));
    let documents = look(&screen);
    screen.go(screen.path("Music"));
    set(&mut screen, PaneMessage::SetMode(ViewMode::Details));
    set(&mut screen, PaneMessage::SortBy(SortKey::Size));
    set(&mut screen, PaneMessage::GroupBy(GroupKey::Type));
    screen.command(Command::ZoomIn);
    let music = look(&screen);
    assert_ne!(documents, music);
    (screen, documents, music)
}

#[test]
fn one_view_is_used_for_all_folders() {
    let (mut screen, _, music) = prepared();
    screen.command(Command::NewTab);
    screen.go(screen.path("Documents"));
    screen.command(Command::PreviousTab);
    choose(&mut screen, ALL);
    assert_eq!(remembered(&screen), Vec::<PathBuf>::new());
    for tab in &screen.app.tabs {
        let pane = tab.pane();
        assert_eq!((pane.mode, pane.zoom), (music.0, music.3));
    }
    assert_eq!(look_in(&mut screen, "Documents"), music);
    assert_eq!(look_in(&mut screen, ""), music);
    assert_eq!(screen.app.config.view.mode, ViewMode::Details);
    let written = std::fs::read_to_string(&screen.app.env.config_file).unwrap();
    assert!(written.contains("details"), "{written}");
}

#[test]
fn using_one_view_for_all_folders_can_be_undone() {
    let (mut screen, documents, _) = prepared();
    let before = screen.app.config.view.clone();
    let home = look_in(&mut screen, "");
    screen.go(screen.path("Music"));
    choose(&mut screen, ALL);
    set(&mut screen, PaneMessage::SetMode(ViewMode::Icons));
    let newer = look(&screen);
    screen.click("Undo");
    assert_eq!(screen.app.config.view, before);
    assert_eq!(look(&screen), newer);
    assert_eq!(remembered(&screen).len(), 2);
    assert_eq!(look_in(&mut screen, "Documents"), documents);
    assert_eq!(look_in(&mut screen, ""), home);
    assert_eq!(look_in(&mut screen, "Music"), newer);
}

#[test]
fn the_views_of_all_folders_are_forgotten() {
    let (mut screen, documents, music) = prepared();
    let default = look_in(&mut screen, "");
    screen.go(screen.path("Music"));
    choose(&mut screen, FORGET);
    assert_eq!(look(&screen), default);
    assert_eq!(remembered(&screen), Vec::<PathBuf>::new());
    assert_eq!(look_in(&mut screen, "Documents"), default);
    screen.click("Undo");
    assert_eq!(remembered(&screen).len(), 2);
    assert_eq!(look(&screen), documents);
    assert_eq!(look_in(&mut screen, "Music"), music);
}
