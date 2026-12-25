use crate::chooser::{choosing, chosen, saving};
use crate::details::{asks, cleaned, in_trash, with_columns};
use crate::jobs::{Gate, pump, queued_pair, running, start_copy, usb, waits};
use crate::settings::reveal;
use crate::support::{Screen, plain, sample, write};
use iced::keyboard::key::{Code, NativeCode, Physical};
use iced::keyboard::{self, Key, Location as KeyLocation, Modifiers, key::Named};
use iced::mouse::{self, Button};
use iced::{Event, Point, Vector};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use zestfiles::app::dialog::{Confirm, Dialog, DialogMessage, PreferencesPage};
use zestfiles::app::effect::{Effect, JobSpec};
use zestfiles::app::message::{DragMessage, DropAction, DropZone, Message};
use zestfiles::app::questions::READ_AFTER;
use zestfiles::app::{Drag, ToastKind, ids};
use zestfiles::ui::jobs;
use zestfiles_core::actions::Action;
use zestfiles_core::config::{Column, Config, ViewMode};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::network::Server;

fn outside(screen: &Screen) -> PathBuf {
    let path = screen.folder.path().join("outside.txt");
    write(&path, "from elsewhere");
    path
}

fn offer(screen: &mut Screen, paths: Vec<PathBuf>, copy_only: bool, point: Point) {
    screen.send(Message::Drag(DragMessage::Motion(point)));
    screen.send(Message::Drag(DragMessage::Files { paths, copy_only }));
    screen.send(Message::Drag(DragMessage::Motion(point)));
}

fn let_go(screen: &mut Screen, paths: Vec<PathBuf>, action: DropAction, point: Point) {
    screen.send(Message::Drag(DragMessage::Drop {
        point,
        paths,
        action,
    }));
}

fn leave(screen: &mut Screen) {
    screen.cursor = Point::new(-1.0, -1.0);
    screen.interact(Event::Mouse(mouse::Event::CursorLeft));
}

fn grab(screen: &mut Screen, name: &str) -> Point {
    let from = screen.file_point(name);
    screen.move_to(from);
    screen.press(Button::Left);
    from
}

fn held_key(screen: &mut Screen, key: Key, modifiers: Modifiers, times: usize) {
    screen.hold(modifiers);
    for time in 0..=times {
        screen.interact(Event::Keyboard(keyboard::Event::KeyPressed {
            key: key.clone(),
            modified_key: key.clone(),
            physical_key: Physical::Unidentified(NativeCode::Unidentified),
            location: KeyLocation::Standard,
            modifiers,
            text: None,
            repeat: time > 0,
        }));
    }
    screen.interact(Event::Keyboard(keyboard::Event::KeyReleased {
        key: key.clone(),
        modified_key: key,
        physical_key: Physical::Code(Code::KeyA),
        location: KeyLocation::Standard,
        modifiers,
    }));
    screen.hold(Modifiers::empty());
}

fn letter(text: &str) -> Key {
    Key::Character(text.into())
}

fn columns() -> Config {
    with_columns(&[Column::Name, Column::Size, Column::Modified, Column::Type])
}

#[test]
fn a_drag_that_only_offers_copies_is_never_moved() {
    for modifiers in [Modifiers::empty(), Modifiers::SHIFT] {
        let mut screen = Screen::new();
        let file = outside(&screen);
        let point = screen.empty_point();
        offer(&mut screen, vec![file.clone()], true, point);
        screen.hold(modifiers);
        let shown = screen.app.drag.as_ref().and_then(|drag| drag.action);
        assert_eq!(shown, Some(DropAction::Copy));
        let_go(&mut screen, vec![file.clone()], DropAction::Copy, point);
        assert!(file.is_file(), "{modifiers:?}");
        assert!(screen.path("outside.txt").is_file(), "{modifiers:?}");
    }
}

#[test]
fn the_question_after_a_drop_offers_no_move_for_files_that_can_only_be_copied() {
    for copy_only in [true, false] {
        let mut config = plain();
        config.behaviour.ask_on_drop = true;
        let mut screen = Screen::with(config, sample);
        let file = outside(&screen);
        let point = screen.empty_point();
        offer(&mut screen, vec![file.clone()], copy_only, point);
        let_go(&mut screen, vec![file.clone()], DropAction::Copy, point);
        assert!(screen.shows("Copy here"));
        assert_eq!(screen.shows("Move here"), !copy_only);
        screen.choose("Copy here");
        assert!(file.is_file());
        assert!(screen.path("outside.txt").is_file());
    }
}

#[test]
fn a_folder_is_not_dropped_into_itself_or_a_folder_in_it() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("Music/album/song.ogg"), "song");
    });
    let folder = screen.path("Music");
    screen.go(folder.clone());
    for (name, target) in [("album", "Music/album"), ("", "Music")] {
        let point = if name.is_empty() {
            screen.empty_point()
        } else {
            screen.file_point(name)
        };
        for action in [DropAction::Move, DropAction::Copy, DropAction::Link] {
            offer(&mut screen, vec![folder.clone()], false, point);
            let shown = screen.app.drag.as_ref().unwrap();
            assert_eq!(shown.action, None, "{target}");
            let_go(&mut screen, vec![folder.clone()], action, point);
            assert!(!screen.did(|effect| matches!(effect, Effect::Job { .. })));
            assert!(screen.toasts().is_empty(), "{:?}", screen.toasts());
        }
    }
}

#[test]
fn files_dropped_into_their_own_folder_stay() {
    let mut screen = Screen::new();
    let before = screen.names();
    let point = screen.empty_point();
    let from = grab(&mut screen, "alpha.txt");
    screen.move_to(from + Vector::new(20.0, 0.0));
    screen.move_to(point);
    screen.release(Button::Left);
    let file = screen.path("alpha.txt");
    offer(&mut screen, vec![file.clone()], false, point);
    let_go(&mut screen, vec![file], DropAction::Move, point);
    assert!(!screen.did(|effect| matches!(effect, Effect::Job { .. })));
    assert_eq!(screen.names(), before);
}

#[test]
fn two_clicks_that_change_the_selection_open_nothing() {
    for modifiers in [Modifiers::CTRL, Modifiers::SHIFT] {
        for name in ["Documents", "alpha.txt"] {
            let mut screen = Screen::new();
            let folder = screen.app.pane().location().clone();
            let point = screen.file_point(name);
            screen.hold(modifiers);
            screen.click_at(point, Button::Left);
            screen.click_at(point, Button::Left);
            screen.hold(Modifiers::empty());
            assert_eq!(
                screen.app.pane().location(),
                &folder,
                "{modifiers:?} {name}"
            );
            assert!(!screen.did(|effect| matches!(effect, Effect::Open(..))));
            assert!(screen.app.dialogs.is_empty());
        }
    }
}

#[test]
fn the_middle_button_opens_folders_only() {
    let mut screen = Screen::new();
    for name in ["alpha.txt", "gamma.md"] {
        let point = screen.file_point(name);
        screen.move_to(point);
        screen.press(Button::Middle);
        screen.release(Button::Middle);
    }
    let point = screen.empty_point();
    screen.move_to(point);
    screen.press(Button::Middle);
    screen.release(Button::Middle);
    assert_eq!(screen.app.tabs.len(), 1);
    let point = screen.file_point("Documents");
    screen.move_to(point);
    screen.press(Button::Middle);
    screen.release(Button::Middle);
    assert_eq!(screen.app.tabs.len(), 2);
}

#[test]
fn control_is_let_go_when_the_window_loses_the_focus() {
    let mut screen = Screen::new();
    screen.click_file("alpha.txt");
    screen.hold(Modifiers::CTRL);
    screen.send(Message::Focused(false));
    screen.send(Message::Focused(true));
    screen.click_file("beta.txt");
    assert_eq!(screen.selected(), ["beta.txt"]);
}

#[test]
fn keys_of_a_dialog_do_not_reach_the_sidebar() {
    let mut screen = Screen::new();
    screen.key("f8");
    let folder = screen.app.pane().location().clone();
    screen
        .app
        .dialogs
        .push(Dialog::Confirm(Confirm::EmptyTrash));
    for key in ["shift+f10", "right", "down"] {
        screen.key(key);
        assert_eq!(screen.app.dialogs.len(), 1, "{key}");
        assert_eq!(screen.app.pane().location(), &folder, "{key}");
        assert_eq!(screen.app.tabs.len(), 1, "{key}");
        assert!(screen.app.menu.is_none(), "{key}");
    }
}

#[test]
fn a_held_key_opens_the_large_preview_once() {
    let mut screen = Screen::new();
    screen.click_file("alpha.txt");
    held_key(&mut screen, Key::Named(Named::Space), Modifiers::SHIFT, 5);
    assert!(screen.app.quick_look.is_some());
    held_key(&mut screen, Key::Named(Named::Space), Modifiers::SHIFT, 5);
    assert!(screen.app.quick_look.is_none());
}

#[test]
fn a_drop_on_a_dialog_does_not_reach_the_folder_behind_it() {
    let mut screen = Screen::new();
    let file = outside(&screen);
    let point = screen.empty_point();
    screen.command(Command::Preferences);
    offer(&mut screen, vec![file.clone()], false, point);
    let shown = screen.app.drag.as_ref().and_then(|drag| drag.action);
    assert_eq!(shown, None);
    let_go(&mut screen, vec![file.clone()], DropAction::Move, point);
    assert!(file.is_file());
    assert!(!screen.path("outside.txt").exists());
    screen.send(Message::Drag(DragMessage::DropText {
        point,
        text: "quoted".into(),
    }));
    assert!(!screen.path("Dropped text.txt").exists());
}

#[test]
fn a_drag_closes_the_large_preview() {
    let mut screen = Screen::new();
    let file = outside(&screen);
    let point = screen.empty_point();
    screen.select(&["alpha.txt"]);
    screen.command(Command::QuickLook);
    offer(&mut screen, vec![file], false, point);
    assert!(screen.app.quick_look.is_none());
}

#[test]
fn a_press_ends_when_the_pointer_is_taken_away() {
    let mut screen = Screen::new();
    let from = grab(&mut screen, "alpha.txt");
    leave(&mut screen);
    let to = screen.file_point("Music");
    screen.move_to(from + Vector::new(12.0, 0.0));
    screen.move_to(to);
    assert!(screen.app.drag.is_none());
    screen.release(Button::Left);
    assert!(screen.path("alpha.txt").is_file());
}

#[test]
fn a_frame_ends_when_the_pointer_is_taken_away() {
    let mut screen = Screen::with(plain(), |home| {
        for index in 0..600 {
            write(home.join(format!("file {index:04}.txt")), "x");
        }
    });
    let area = screen.app.pane().area();
    screen.move_to(Point::new(area.x + 3.0, area.y + 3.0));
    screen.press(Button::Left);
    screen.move_to(Point::new(area.x + 200.0, area.y + area.height + 40.0));
    assert!(screen.app.pane().band.is_some());
    leave(&mut screen);
    assert!(screen.app.pane().band.is_none());
    let chosen = screen.selected();
    let offset = screen.app.pane().offset;
    for _ in 0..5 {
        screen.later(Duration::from_millis(16));
    }
    screen.move_to(Point::new(area.x + 300.0, area.y + 100.0));
    assert_eq!(screen.app.pane().offset, offset);
    assert_eq!(screen.selected(), chosen);
}

#[test]
fn a_drag_inside_the_window_ends_when_the_pointer_is_taken_away() {
    let mut screen = Screen::new();
    let from = grab(&mut screen, "alpha.txt");
    screen.move_to(from + Vector::new(12.0, 0.0));
    let to = screen.file_point("Music");
    screen.move_to(to);
    assert!(screen.app.drag.is_some());
    leave(&mut screen);
    assert!(screen.app.drag.is_none());
    screen.move_to(to);
    screen.click_at(to, Button::Left);
    assert!(screen.path("alpha.txt").is_file());
}

#[test]
fn tabs_columns_and_borders_are_let_go_when_the_pointer_is_taken_away() {
    let mut screen = Screen::with(columns(), sample);
    for name in ["Documents", "Music"] {
        screen.command(Command::NewTab);
        screen.go(screen.path(name));
    }
    let order = |screen: &Screen| -> Vec<Location> {
        let tabs = screen.app.tabs.iter();
        tabs.map(|tab| tab.pane().location().clone()).collect()
    };
    let before = order(&screen);
    let first = screen.zone(&DropZone::Tab(0)).center();
    let last = screen.zone(&DropZone::Tab(2)).center();
    screen.move_to(first);
    screen.press(Button::Left);
    leave(&mut screen);
    screen.move_to(last);
    assert_eq!(order(&screen), before);
    screen.release(Button::Left);

    let id = screen.app.pane().id;
    let columns = screen.app.config.view.columns.clone();
    let size = screen.bounds(ids::column(id, Column::Size)).center();
    let kind = screen.bounds(ids::column(id, Column::Type)).center();
    screen.move_to(size);
    screen.press(Button::Left);
    leave(&mut screen);
    screen.move_to(kind + Vector::new(20.0, 0.0));
    screen.release(Button::Left);
    assert_eq!(screen.app.config.view.columns, columns);

    let edge = screen.bounds(ids::grip(id, Column::Size)).center();
    screen.move_to(edge);
    screen.press(Button::Left);
    leave(&mut screen);
    screen.move_to(kind);
    assert_eq!(screen.app.config.view.columns, columns);
    screen.release(Button::Left);

    let width = screen.app.config.interface.sidebar_width;
    let area = screen.app.pane().area();
    screen.move_to(Point::new(screen.app.panels().sidebar, area.center_y()));
    screen.press(Button::Left);
    leave(&mut screen);
    screen.move_to(Point::new(400.0, area.center_y()));
    assert_eq!(screen.app.config.interface.sidebar_width, width);
}

#[test]
fn borders_are_moved_within_limits_and_their_places_are_saved() {
    let mut config = plain();
    config.interface.preview = true;
    let mut screen = Screen::with(config, sample);
    screen.resize(1800.0, 800.0);
    let middle = screen.app.pane().area().center_y();
    let saves = |screen: &Screen| {
        let saves = screen.performed.iter().filter_map(|effect| match effect {
            Effect::SaveConfig(edited) => {
                let interface = &edited.config.interface;
                Some((interface.sidebar_width, interface.preview_width))
            }
            _ => None,
        });
        saves.collect::<Vec<_>>()
    };
    let drag = |screen: &mut Screen, from: f32, to: f32| {
        screen.move_to(Point::new(from, middle));
        screen.press(Button::Left);
        screen.move_to(Point::new(to, middle));
        screen.release(Button::Left);
    };
    for (to, wanted) in [(1700.0, 480.0), (2.0, 120.0), (300.0, 300.0)] {
        let edge = screen.app.panels().sidebar + 2.0;
        drag(&mut screen, edge, to);
        let width = screen.app.config.interface.sidebar_width;
        assert!((width - wanted).abs() < 5.0, "{to}: {width}");
        assert_eq!(saves(&screen).last().unwrap().0, width);
    }
    for (to, wanted) in [(2.0, 700.0), (1798.0, 180.0), (1500.0, 300.0)] {
        let edge = 1800.0 - screen.app.panels().preview - 2.0;
        drag(&mut screen, edge, to);
        let width = screen.app.config.interface.preview_width;
        assert!((width - wanted).abs() < 5.0, "{to}: {width}");
        assert_eq!(saves(&screen).last().unwrap().1, width);
    }

    screen.command(Command::SplitView);
    let ratio = |screen: &Screen| screen.app.tabs[0].ratio;
    for (to, wanted) in [(1.0, 0.15), (1799.0, 0.85)] {
        let edge = screen.app.tabs[0].panes[0].area();
        let edge = edge.x + edge.width + 2.0;
        drag(&mut screen, edge, to);
        assert!((ratio(&screen) - wanted).abs() < 0.001, "{to}");
    }
}

#[test]
fn a_double_click_opens_only_the_file_that_was_clicked_twice() {
    let mut screen = Screen::new();
    let point = screen.file_point("alpha.txt");
    screen.click_at(point, Button::Left);
    write(screen.path("aa.txt"), "new");
    screen.command(Command::Reload);
    screen.wait("the new file", |app| {
        app.pane()
            .entries
            .iter()
            .any(|entry| entry.name == "aa.txt")
    });
    let now = screen.file_point("aa.txt");
    assert!(now.distance(point) < 4.0, "{now:?} {point:?}");
    screen.click_at(point, Button::Left);
    assert!(!screen.did(|effect| matches!(effect, Effect::Open(..))));
    screen.click_at(point, Button::Left);
    screen.click_at(point, Button::Left);
    assert!(screen.did(|effect| matches!(effect, Effect::Open(..))));
}

#[test]
fn escape_while_something_is_carried_does_nothing_else() {
    let mut screen = Screen::with(columns(), sample);
    screen.command(Command::Filter);
    screen.write("a");
    assert!(screen.app.pane().filter.is_some());
    let id = screen.app.pane().id;
    let from = screen.bounds(ids::column(id, Column::Size)).center();
    let to = screen.bounds(ids::column(id, Column::Type)).center();
    screen.move_to(from);
    screen.press(Button::Left);
    screen.move_to(from + Vector::new(12.0, 0.0));
    screen.move_to(to + Vector::new(20.0, 0.0));
    screen.key("escape");
    screen.release(Button::Left);
    assert!(screen.app.pane().filter.is_some());
    screen.key("escape");
    assert!(screen.app.pane().filter.is_none());
}

#[test]
fn escape_while_a_bookmark_is_carried_does_nothing_else() {
    let mut screen = Screen::new();
    for name in ["Documents", "Music"] {
        screen.select(&[name]);
        screen.command(Command::AddBookmark);
    }
    screen.select(&["alpha.txt"]);
    let first = screen.zone(&DropZone::BookmarkRow(0));
    let second = screen.zone(&DropZone::BookmarkRow(1));
    screen.move_to(first.center());
    screen.press(Button::Left);
    screen.move_to(second.center() + Vector::new(0.0, 8.0));
    screen.key("escape");
    screen.release(Button::Left);
    assert_eq!(screen.selected(), ["alpha.txt"]);
}

#[test]
fn a_key_that_is_held_runs_a_command_once() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    held_key(&mut screen, letter("d"), Modifiers::CTRL, 5);
    let copies = screen.names().len() - 6;
    assert_eq!(copies, 1);
    screen.select(&["alpha.txt"]);
    screen.key("ctrl+c");
    held_key(&mut screen, letter("v"), Modifiers::CTRL, 5);
    assert_eq!(screen.names().len(), 8);
    held_key(&mut screen, letter("t"), Modifiers::CTRL, 5);
    held_key(&mut screen, letter("t"), Modifiers::CTRL, 5);
    held_key(&mut screen, letter("t"), Modifiers::CTRL, 5);
    assert_eq!(screen.app.tabs.len(), 4);
    held_key(&mut screen, letter("w"), Modifiers::CTRL, 5);
    assert_eq!(screen.app.tabs.len(), 3);
}

#[test]
fn a_key_that_is_held_still_moves_and_zooms() {
    let mut config = plain();
    config.view.mode = ViewMode::Details;
    let mut screen = Screen::with(config, sample);
    screen.select(&["Documents"]);
    held_key(
        &mut screen,
        Key::Named(Named::ArrowDown),
        Modifiers::empty(),
        2,
    );
    assert_eq!(screen.selected(), [screen.names()[3].clone()]);
    let zoom = screen.app.pane().zoom;
    held_key(&mut screen, letter("="), Modifiers::CTRL, 2);
    assert!(screen.app.pane().zoom > zoom);
    screen.command(Command::NewTab);
    screen.command(Command::NewTab);
    held_key(&mut screen, Key::Named(Named::Tab), Modifiers::CTRL, 1);
    assert_eq!(screen.app.active, 1);
}

#[test]
fn escape_that_is_held_takes_one_step() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.command(Command::Properties);
    held_key(
        &mut screen,
        Key::Named(Named::Escape),
        Modifiers::empty(),
        4,
    );
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(screen.selected(), ["alpha.txt"]);
}

#[test]
fn a_drag_that_was_stopped_stays_stopped() {
    let mut screen = Screen::new();
    screen.send(Message::Drag(DragMessage::Ready));
    let from = grab(&mut screen, "alpha.txt");
    screen.move_to(from + Vector::new(12.0, 0.0));
    let to = screen.file_point("Music");
    screen.send(Message::Drag(DragMessage::Motion(to)));
    assert!(screen.app.drag.as_ref().is_some_and(|drag: &Drag| drag.own));
    screen.key("escape");
    screen.send(Message::Drag(DragMessage::Motion(to)));
    let file = screen.path("alpha.txt");
    let_go(&mut screen, vec![file], DropAction::Move, to);
    assert!(screen.path("alpha.txt").is_file());
}

fn hold_the_clock(screen: &mut Screen) {
    let asked = screen.app.asked_since.as_mut().expect("a new question");
    *asked += Duration::from_secs(3600);
}

fn program(home: &Path) {
    sample(home);
    let script = home.join("run.sh");
    write(&script, "#!/bin/sh\n");
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    write(
        home.join("start.desktop"),
        "[Desktop Entry]\nType=Application\nName=Start\nExec=start\n",
    );
    symlink("/nowhere/at/all", home.join("lost")).unwrap();
}

#[test]
fn a_question_is_not_answered_by_a_key_that_was_pressed_before_it_was_seen() {
    for name in ["run.sh", "start.desktop", "lost"] {
        let mut screen = Screen::with(plain(), program);
        screen.hasty = true;
        screen.select(&[name]);
        screen.key("enter");
        assert_eq!(screen.app.dialogs.len(), 1, "{name}");
        hold_the_clock(&mut screen);
        screen.key("enter");
        assert_eq!(screen.app.dialogs.len(), 1, "{name}");
        assert!(!screen.did(|effect| matches!(effect, Effect::Execute(..) | Effect::Job { .. })));
        screen.app.asked_since = Instant::now().checked_sub(READ_AFTER);
        screen.key("enter");
        assert!(screen.app.dialogs.is_empty(), "{name}");
    }
}

#[test]
fn a_second_enter_does_not_replace_a_file() {
    let mut screen = choosing(saving("alpha.txt"));
    screen.hasty = true;
    screen.key("enter");
    assert!(screen.shows("Replace “alpha.txt”?"));
    hold_the_clock(&mut screen);
    screen.key("enter");
    assert!(!screen.exited);
    assert!(screen.shows("Replace “alpha.txt”?"));
    screen.app.asked_since = Instant::now().checked_sub(READ_AFTER);
    screen.key("enter");
    assert_eq!(chosen(&screen), [screen.path("alpha.txt")]);
}

#[test]
fn a_click_meant_for_something_else_removes_nothing_from_the_trash() {
    let mut screen = cleaned(30, 0);
    let button = screen.text_at("Remove").center();
    screen.hasty = true;
    screen.app.asked_since = Some(Instant::now());
    hold_the_clock(&mut screen);
    screen.click_at(button, Button::Left);
    assert_eq!(asks(&screen), Some((2, 30)));
    assert_eq!(in_trash(&screen).len(), 4);
    screen.app.asked_since = Instant::now().checked_sub(READ_AFTER);
    screen.click_at(button, Button::Left);
    screen.settle();
    assert_eq!(asks(&screen), None);
    assert_eq!(in_trash(&screen).len(), 2);
}

#[test]
fn a_second_click_does_not_answer_the_next_conflict() {
    let mut screen = Screen::with(plain(), |home| {
        for name in ["one.txt", "two.txt"] {
            write(home.join(name), "new");
            write(home.join("Music").join(name), "old");
        }
    });
    screen.select(&["one.txt", "two.txt"]);
    screen.key("ctrl+c");
    screen.go(screen.path("Music"));
    screen.key("ctrl+v");
    let name = |screen: &Screen| match screen.app.dialogs.last() {
        Some(Dialog::Conflict { conflict, .. }) => conflict.target.name.clone(),
        other => panic!("{other:?}"),
    };
    let first = name(&screen);
    let button = screen.text_at("Replace").center();
    screen.hasty = true;
    screen.app.asked_since = None;
    screen.click_at(button, Button::Left);
    let second = name(&screen);
    assert_ne!(first, second);
    hold_the_clock(&mut screen);
    screen.click_at(button, Button::Left);
    assert_eq!(name(&screen), second);
    assert_eq!(
        fs::read_to_string(screen.path("Music").join(&second)).unwrap(),
        "old"
    );
    screen.app.asked_since = Instant::now().checked_sub(READ_AFTER);
    screen.click_at(button, Button::Left);
    screen.settle();
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(
        fs::read_to_string(screen.path("Music").join(&second)).unwrap(),
        "new"
    );
}

#[test]
fn a_double_click_removes_only_one_entry_of_the_preferences() {
    let mut config = plain();
    for name in ["one", "two", "three"] {
        config.actions.push(Action {
            name: name.into(),
            command: name.into(),
            ..Action::default()
        });
        config.servers.push(Server {
            name: name.into(),
            uri: format!("sftp://{name}/"),
        });
    }
    for (page, button) in [
        (PreferencesPage::Actions, "actions:0:remove"),
        (PreferencesPage::Sidebar, "servers:0:remove"),
    ] {
        let mut screen = Screen::with(config.clone(), sample);
        screen.command(Command::Preferences);
        screen.send(Message::Dialog(DialogMessage::PreferencesPage(page)));
        let left = |screen: &Screen| match page {
            PreferencesPage::Actions => screen.app.config.actions.len(),
            _ => screen.app.config.servers.len(),
        };
        let point = reveal(&mut screen, button).center();
        screen.hasty = true;
        screen.app.asked_since = None;
        screen.click_at(point, Button::Left);
        assert_eq!(left(&screen), 2, "{button}");
        hold_the_clock(&mut screen);
        screen.click_at(point, Button::Left);
        assert_eq!(left(&screen), 2, "{button}");
        screen.app.asked_since = Instant::now().checked_sub(READ_AFTER);
        screen.click_at(point, Button::Left);
        assert_eq!(left(&screen), 1, "{button}");
    }
}

#[test]
fn a_second_click_does_not_answer_the_question_of_another_task() {
    let folders = ["Music", "Documents"];
    let mut screen = Screen::with(plain(), |home| {
        write(home.join("one.txt"), "new");
        for folder in ["Music", "Documents"] {
            write(home.join(folder).join("one.txt"), "old");
        }
    });
    for folder in folders {
        screen.app.start_job(JobSpec::Transfer {
            action: DropAction::Copy,
            sources: vec![screen.path("one.txt")],
            folder: screen.path(folder),
        });
        screen.send(Message::Nothing);
    }
    assert_eq!(screen.app.dialogs.len(), 2);
    let button = screen.text_at("Replace").center();
    screen.hasty = true;
    screen.app.asked_since = None;
    screen.click_at(button, Button::Left);
    screen.click_at(button, Button::Left);
    assert_eq!(screen.app.dialogs.len(), 1);
    hold_the_clock(&mut screen);
    screen.click_at(button, Button::Left);
    screen.settle();
    assert_eq!(screen.app.dialogs.len(), 1);
    let old = folders
        .iter()
        .filter(|folder| fs::read(screen.path(folder).join("one.txt")).unwrap() == b"old");
    assert_eq!(old.count(), 1);
}

#[test]
fn a_double_click_cancels_only_one_task() {
    let gate = Gate::new();
    let (mut screen, first, second) = queued_pair(plain(), &gate, usb("ext4"));
    waits(&mut screen, second);
    let third = start_copy(&mut screen, "gamma.md", "Music");
    pump(&mut screen, "the third job to wait", |screen| {
        screen
            .app
            .jobs
            .iter()
            .any(|job| job.id == third && job.queued)
    });
    let point = screen.bounds(jobs::cancel_id(second)).center();
    screen.hasty = true;
    screen.app.asked_since = None;
    screen.click_at(point, Button::Left);
    hold_the_clock(&mut screen);
    pump(&mut screen, "the second job to stop", |screen| {
        !running(screen, second)
    });
    screen.click_at(point, Button::Left);
    let cancelled = |screen: &Screen, id| {
        let mut jobs = screen.app.jobs.iter();
        jobs.any(|job| job.id == id && job.control.is_cancelled())
    };
    assert!(running(&screen, third) && !cancelled(&screen, third));
    assert!(running(&screen, first) && !cancelled(&screen, first));
    gate.release();
}

#[test]
fn a_double_click_answers_only_one_message() {
    let mut screen = Screen::new();
    for name in ["First", "Second"] {
        let action = Some(("Go".into(), Message::Command(Command::NewTab)));
        screen.app.toast_with(ToastKind::Error, name, action);
    }
    screen.send(Message::Nothing);
    let point = screen.text_at("Go").center();
    screen.hasty = true;
    screen.app.asked_since = None;
    screen.click_at(point, Button::Left);
    assert_eq!(screen.app.tabs.len(), 2);
    hold_the_clock(&mut screen);
    let point = screen.text_at("Go").center();
    screen.click_at(point, Button::Left);
    assert_eq!(screen.app.tabs.len(), 2);
    assert_eq!(screen.toasts().len(), 1);
}
