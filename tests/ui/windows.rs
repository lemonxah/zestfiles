pub mod folder_icon;
pub mod quick_look;
mod views;
pub mod web_drop;
mod wheel;

use crate::support::{Screen, plain, sample, test_env, write};
use iced::futures::StreamExt;
use iced::futures::executor::block_on;
use iced::{Size, Task};
use iced_test::runtime::{Action, task, window};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use zestfiles::app::dialog::{Confirm, Dialog};
use zestfiles::app::effect::Effect;
use zestfiles::app::message::{Message, OpenIn, PaneMessage};
use zestfiles::app::windows::{WindowMessage, request};
use zestfiles::app::{Start, Tab};
use zestfiles::shell::{Shell, settings};
use zestfiles_core::config::{Config, OpenFoldersIn, StartIn, ViewMode};
use zestfiles_core::instance::{self, Request};
use zestfiles_core::keymap::Command;
use zestfiles_core::moved::MovedTab;
use zestfiles_core::nav::Location;
use zestfiles_core::session::Session;

fn in_tabs() -> Config {
    let mut config = plain();
    config.behaviour.open_folders_in = OpenFoldersIn::Tab;
    config
}

pub fn starts(locations: &[&str]) -> Start {
    Start {
        locations: locations.iter().map(ToString::to_string).collect(),
        ..Start::default()
    }
}

pub fn folders(screen: &Screen) -> Vec<PathBuf> {
    let place = |tab: &Tab| tab.pane().folder().unwrap().to_path_buf();
    screen.app.tabs.iter().map(place).collect()
}

pub fn asked(screen: &mut Screen, start: &Start) {
    let home = screen.home();
    let request = request(&in_tabs(), start, &home, &home).expect("a request");
    screen.send(Message::Window(WindowMessage::Asked(Box::new(request))));
}

#[test]
fn only_the_tab_setting_hands_folders_over() {
    let here = Path::new("/");
    assert_eq!(request(&plain(), &starts(&["/tmp"]), here, here), None);
    assert_eq!(request(&in_tabs(), &Start::default(), here, here), None);
    let fresh = Start {
        fresh: true,
        ..starts(&["/tmp"])
    };
    assert_eq!(request(&in_tabs(), &fresh, here, here), None);
    assert!(request(&in_tabs(), &starts(&["/tmp"]), here, here).is_some());
}

#[test]
fn a_folder_from_another_program_opens_a_tab() {
    let mut screen = Screen::new();
    let home = screen.home();
    write(home.join("Documents/odd % #?\n/x"), "");
    asked(&mut screen, &starts(&["Documents/odd % #?\n", "trash:"]));
    assert_eq!(screen.app.tabs.len(), 3);
    assert_eq!(screen.app.active, 2);
    assert_eq!(*screen.app.pane().location(), Location::Trash);
    let odd = screen.app.tabs[1].pane();
    assert_eq!(odd.folder(), Some(&*home.join("Documents/odd % #?\n")));
    assert!(screen.did(|effect| matches!(effect, Effect::Attention(None))));

    asked(&mut screen, &starts(&["Documents/letter.txt"]));
    assert_eq!(screen.app.tabs.len(), 4);
    assert_eq!(screen.selected(), ["letter.txt"]);

    asked(&mut screen, &starts(&["gone"]));
    assert_eq!(screen.app.tabs.len(), 4);
    assert_eq!(
        screen.toasts(),
        [format!("{} does not exist", home.join("gone").display())]
    );
}

#[test]
fn files_shown_by_another_program_are_selected_in_a_tab() {
    let mut screen = Screen::new();
    let home = screen.home();
    let odd = home.join("Music").join(OsStr::from_bytes(b"\xff x"));
    write(&odd, "");
    let start = Start {
        select: vec![home.join("Music/gone"), odd.clone()],
        properties: true,
        ..Start::default()
    };
    asked(&mut screen, &start);
    assert_eq!(folders(&screen), [home.clone(), home.join("Music")]);
    assert_eq!(screen.app.pane().selected_paths(), [odd]);
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Properties(_))
    ));
}

#[test]
fn a_network_address_from_another_program_keeps_the_open_tab() {
    let places = |screen: &Screen| -> Vec<(String, OpenIn)> {
        let connects = screen.performed.iter().filter_map(|effect| match effect {
            Effect::Connect { uri, open, .. } => Some((uri.clone(), *open)),
            _ => None,
        });
        connects.collect()
    };
    let nas = || "smb://nas/media".to_string();
    let mut screen = Screen::new();
    asked(&mut screen, &starts(&["smb://nas/media"]));
    assert_eq!(screen.app.tabs.len(), 1);
    assert_eq!(places(&screen), [(nas(), OpenIn::NewTab)]);

    let addresses = ["smb://nas/media", "sftp://box/srv"];
    let fresh = Screen::start(plain(), Session::default(), sample, |_| starts(&addresses));
    assert_eq!(fresh.app.tabs.len(), 1);
    assert_eq!(
        places(&fresh),
        [
            (nas(), OpenIn::Pane(fresh.app.pane().id)),
            ("sftp://box/srv".into(), OpenIn::NewTab)
        ]
    );
}

struct Running {
    shell: Shell,
    messages: iced::futures::channel::mpsc::UnboundedReceiver<Message>,
}

impl Running {
    fn new(root: &Path, name: &str, meeting: &Path) -> Self {
        let root = root.join(name);
        let env = test_env(&root);
        let (mut shell, messages) =
            Shell::new(env, in_tabs(), Session::default(), Start::default());
        shell.meet(meeting.to_path_buf());
        Self { shell, messages }
    }

    fn asked(&mut self) -> Request {
        loop {
            if let Message::Window(WindowMessage::Asked(request)) =
                block_on(self.messages.next()).expect("a message")
            {
                return *request;
            }
        }
    }
}

#[test]
fn the_window_with_the_last_focus_gets_the_folder() {
    let root = tempfile::tempdir().unwrap();
    let meeting = instance::folder_in(root.path(), OsStr::new("wayland-1"));
    let hand = |name: &str| {
        let home = Path::new("/");
        let request = request(&in_tabs(), &starts(&[name]), home, home).unwrap();
        instance::hand_over(&meeting, &request)
    };
    assert!(!hand("/nobody"));
    let mut first = Running::new(root.path(), "first", &meeting);
    let mut second = Running::new(root.path(), "second", &meeting);
    assert!(hand("/new"));
    assert_eq!(second.asked().locations, ["file:///new"]);
    let _ = first.shell.update(Message::Focused(true));
    assert!(hand("/focused"));
    assert_eq!(first.asked().locations, ["file:///focused"]);
    let _ = first.shell.update(Message::CloseRequested);
    assert!(hand("/other"));
    assert_eq!(second.asked().locations, ["file:///other"]);
    let _ = second.shell.update(Message::CloseRequested);
    assert!(!hand("/nobody"));
}

fn sizes(task: Task<Message>) -> Vec<Size> {
    let Some(actions) = task::into_stream(task) else {
        return Vec::new();
    };
    block_on(actions.collect::<Vec<_>>())
        .into_iter()
        .filter_map(|action| match action {
            Action::Window(window::Action::SetMinSize(_, size)) => size,
            _ => None,
        })
        .collect()
}

#[test]
fn a_larger_scale_makes_the_smallest_window_larger() {
    for (scale, factor) in [(0.5, 1.0), (1.0, 1.0), (1.25, 1.25), (2.0, 2.0), (3.0, 2.0)] {
        let least = settings(Size::new(1100.0, 720.0), false, scale).min_size;
        assert_eq!(
            least,
            Some(Size::new(420.0 * factor, 300.0 * factor)),
            "{scale}"
        );
    }
    let root = tempfile::tempdir().unwrap();
    let meeting = instance::folder_in(root.path(), OsStr::new("wayland-1"));
    let mut running = Running::new(root.path(), "one", &meeting);
    let _ = running
        .shell
        .update(Message::Opened(iced::window::Id::unique()));
    let mut config = running.shell.app.config.clone();
    config.appearance.scale = 2.0;
    let task = running.shell.update(Message::Configure(Box::new(config)));
    assert_eq!(sizes(task), [Size::new(420.0, 300.0)]);
    assert!(sizes(running.shell.update(Message::Nothing)).is_empty());
}

#[test]
fn events_of_a_window_that_was_replaced_are_ignored() {
    let root = tempfile::tempdir().unwrap();
    let meeting = instance::folder_in(root.path(), OsStr::new("wayland-1"));
    let mut running = Running::new(root.path(), "one", &meeting);
    let [old, new] = [(); 2].map(|()| iced::window::Id::unique());
    let _ = running.shell.update(Message::Opened(old));
    let _ = running.shell.update(Message::Opened(new));
    let press = || Box::new(Message::Command(Command::NewTab));
    let _ = running.shell.update(Message::From(old, press()));
    assert_eq!(running.shell.app.tabs.len(), 1);
    let _ = running.shell.update(Message::From(new, press()));
    assert_eq!(running.shell.app.tabs.len(), 2);
}

pub fn moved(screen: &Screen) -> MovedTab {
    let found = screen
        .performed
        .iter()
        .rev()
        .find_map(|effect| match effect {
            Effect::MoveTab(_, tab) => Some((**tab).clone()),
            _ => None,
        });
    found.expect("a tab on its way")
}

#[test]
fn a_tab_moves_to_a_new_window_as_it_is() {
    let mut screen = Screen::new();
    let home = screen.home();
    screen.command(Command::NewTab);
    screen.go(home.join("Music"));
    screen.go(home.join("Documents"));
    screen.go(home.clone());
    screen.command(Command::Back);
    let id = screen.app.pane().id;
    screen.send(Message::Pane(id, PaneMessage::SetMode(ViewMode::Details)));
    screen.send(Message::Pane(id, PaneMessage::SetZoom(48)));
    screen.select(&["letter.txt", "notes.md"]);
    screen.command(Command::SplitView);
    screen.go(home.join("Pictures"));
    let before = moved_from(&screen);

    let tab = screen.app.tabs[1].id;
    let point = screen
        .bounds(zestfiles::app::ids::zone(
            &zestfiles::app::message::DropZone::Tab(1),
        ))
        .center();
    screen.click_at(point, iced::mouse::Button::Right);
    screen.click("Move to new window");
    assert_eq!(screen.app.tabs.len(), 1);
    assert!(screen.app.tabs.iter().all(|known| known.id != tab));
    assert_eq!(folders(&screen), [home]);
    assert!(screen.app.closed.is_empty());

    let tab = moved(&screen);
    let folder = screen.home();
    let arrived = Screen::start(
        plain(),
        Session::default(),
        |_| {},
        |_| Start {
            fresh: true,
            tab: Some(Box::new(tab)),
            ..Start::default()
        },
    );
    assert_eq!(arrived.app.tabs.len(), 1);
    assert_eq!(moved_from(&arrived), before);
    let first = &arrived.app.tab().panes[0];
    assert_eq!(first.folder(), Some(&*folder.join("Documents")));
    assert_eq!(first.selected_paths().len(), 2);
    assert_eq!(first.history.past().len(), 2);
    assert_eq!(first.history.future().len(), 1);
}

type Shown = (
    Option<PathBuf>,
    ViewMode,
    u32,
    Vec<PathBuf>,
    Vec<Location>,
    Vec<Location>,
);

fn moved_from(screen: &Screen) -> (usize, Vec<Shown>) {
    let tab = screen.app.tab();
    let panes = tab.panes.iter().map(|pane| {
        (
            pane.folder().map(Path::to_path_buf),
            pane.mode,
            pane.zoom,
            pane.selected_paths(),
            pane.history.past().to_vec(),
            pane.history.future().to_vec(),
        )
    });
    (tab.focused, panes.collect())
}

#[test]
fn a_tab_stays_when_the_new_window_does_not_start() {
    let mut screen = Screen::new();
    screen.command(Command::NewTab);
    let id = screen.app.tabs[0].id;
    let failure = zestfiles_core::Error::Invalid("no window".into()).into();
    screen.send(Message::Window(WindowMessage::TabMoved(id, Err(failure))));
    assert_eq!(screen.app.tabs.len(), 2);
    assert_eq!(screen.toasts(), ["no window"]);
}

#[test]
fn the_only_tab_cannot_move_to_a_new_window() {
    let screen = Screen::new();
    let menu = screen.app.tab_menu(0);
    let entry = menu.iter().find_map(|entry| match entry {
        zestfiles::app::menu::MenuEntry::Item { label, enabled, .. }
            if label == "Move to new window" =>
        {
            Some(*enabled)
        }
        _ => None,
    });
    assert_eq!(entry, Some(false));
}

#[test]
fn messages_of_another_window_are_ignored() {
    let root = tempfile::tempdir().unwrap();
    let mut shell = Running::new(root.path(), "one", root.path()).shell;
    let [own, other] = [(); 2].map(|()| iced::window::Id::unique());
    let _ = shell.update(Message::Opened(own));
    let resized =
        |id, width| Message::From(id, Box::new(Message::Resized(Size::new(width, 500.0))));
    let _ = shell.update(resized(own, 700.0));
    let _ = shell.update(resized(other, 300.0));
    assert_eq!(shell.app.window, Size::new(700.0, 500.0));
}

#[test]
fn a_closing_window_takes_no_more_folders() {
    let mut screen = Screen::new();
    asked(&mut screen, &starts(&["Music"]));
    let tabs = screen.app.tabs.len();
    screen.app.closing = true;
    asked(&mut screen, &starts(&["Documents"]));
    assert_eq!(screen.app.tabs.len(), tabs);
}

#[test]
fn closing_a_window_with_several_tabs_asks() {
    let mut screen = Screen::new();
    screen.command(Command::NewTab);
    screen.key("ctrl+q");
    assert!(!screen.exited);
    assert!(screen.shows("Close 2 tabs?"));
    screen.key("escape");
    assert!(screen.app.dialogs.is_empty());
    screen.send(Message::CloseRequested);
    screen.send(Message::CloseRequested);
    assert_eq!(screen.app.dialogs.len(), 1);
    screen.click("Close this tab");
    assert_eq!(screen.app.tabs.len(), 1);
    assert!(screen.app.dialogs.is_empty());
    assert!(!screen.exited);
    screen.key("ctrl+q");
    assert!(screen.exited);
}

#[test]
fn the_question_about_several_tabs_can_be_turned_off() {
    let mut screen = Screen::new();
    screen.command(Command::NewTab);
    screen.key("ctrl+q");
    screen.click("Ask every time");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Confirm(Confirm::CloseTabs { ask_again: false }))
    ));
    screen.click("Close window");
    assert!(screen.exited);
    let file = screen.app.env.config_file.clone();
    screen.wait("the setting", |_| {
        std::fs::read_to_string(&file).is_ok_and(|text| text.contains("confirm-close-tabs = false"))
    });

    let mut config = plain();
    config.behaviour.confirm_close_tabs = false;
    let mut screen = Screen::with(config, sample);
    screen.command(Command::NewTab);
    screen.key("ctrl+q");
    assert!(screen.exited);
}

fn starting_in(folder: &str) -> Config {
    let mut config = plain();
    config.behaviour.start_in = StartIn::Folder;
    config.behaviour.start_folder = folder.into();
    config
}

#[test]
fn a_chosen_folder_is_shown_at_the_start() {
    let screen = Screen::with(starting_in("~/Documents"), sample);
    assert_eq!(folders(&screen), [screen.path("Documents")]);
    let screen = Screen::with(starting_in("Music"), sample);
    assert_eq!(folders(&screen), [screen.path("Music")]);
    let screen = Screen::with(starting_in("trash:"), sample);
    assert_eq!(*screen.app.pane().location(), Location::Trash);
    let screen = Screen::with(starting_in(" "), sample);
    assert_eq!(folders(&screen), [screen.home()]);
    let screen = Screen::with(starting_in("~/gone"), sample);
    assert_eq!(folders(&screen), [screen.home()]);
    assert_eq!(
        screen.toasts(),
        [format!("{} does not exist", screen.path("gone").display())]
    );
    let named = Screen::start(
        starting_in("~/Documents"),
        Session::default(),
        sample,
        |home| starts(&[home.join("Music").to_str().unwrap()]),
    );
    assert_eq!(folders(&named), [named.path("Music")]);
}

fn stand_in(folder: &Path, script: &str) -> PathBuf {
    let path = folder.join("stand-in");
    let written = std::process::Command::new("sh")
        .args([
            "-c",
            "printf '#!/bin/sh\n%s\n' \"$1\" > \"$0\" && chmod 755 \"$0\"",
        ])
        .arg(&path)
        .arg(script)
        .status();
    assert!(written.unwrap().success());
    path
}

#[test]
fn a_picture_becomes_the_wallpaper() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("two words.png"), "");
    });
    let seen = screen.path("seen");
    let program = stand_in(
        &screen.home(),
        &format!("printf '%s|' \"$@\" > '{}'", seen.display()),
    );
    screen.app.config.behaviour.wallpaper_command = format!("{} -i {{file}}", program.display());
    screen.menu_on("alpha.txt");
    assert!(!screen.shows("Set as wallpaper"));
    screen.key("escape");
    screen.menu_on("two words.png");
    screen.choose("Set as wallpaper");
    assert_eq!(
        std::fs::read_to_string(&seen).unwrap(),
        format!("-i|{}|", screen.path("two words.png").display())
    );
    assert!(screen.toasts().is_empty());

    stand_in(&screen.home(), "echo this is no picture >&2; exit 1");
    screen.command(Command::SetWallpaper);
    assert_eq!(screen.toasts(), ["stand-in: this is no picture"]);
    screen.app.toasts.clear();
    screen.command(Command::SelectAll);
    screen.command(Command::SetWallpaper);
    assert_eq!(screen.toasts(), ["Select one picture"]);
}
