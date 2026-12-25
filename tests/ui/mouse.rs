use crate::support::{Screen, plain, sample, write};
use iced::keyboard::Modifiers;
use iced::mouse::Button;
use iced::{Point, Vector};
use std::time::Duration;
use zestfiles::app::effect::Effect;
use zestfiles::app::message::{DragMessage, DropAction, DropZone, Message};
use zestfiles::app::pointer::OPEN_AFTER;
use zestfiles_core::config::ViewMode;

fn many(count: usize) -> Screen {
    Screen::with(plain(), |home| {
        for index in 0..count {
            write(home.join(format!("file {index:04}.txt")), "x");
        }
    })
}

fn drag_to(screen: &mut Screen, name: &str, to: Point) {
    let from = screen.file_point(name);
    screen.move_to(from);
    screen.press(Button::Left);
    screen.move_to(from + Vector::new(12.0, 0.0));
    screen.move_to(to);
}

#[test]
fn a_click_selects_one_file() {
    let mut screen = Screen::new();
    screen.click_file("alpha.txt");
    assert_eq!(screen.selected(), ["alpha.txt"]);
    screen.click_file("beta.txt");
    assert_eq!(screen.selected(), ["beta.txt"]);
}

#[test]
fn control_and_shift_extend_the_selection() {
    let mut screen = Screen::new();
    screen.click_file("Documents");
    screen.hold(Modifiers::CTRL);
    screen.click_file("beta.txt");
    assert_eq!(screen.selected(), ["Documents", "beta.txt"]);
    screen.click_file("Documents");
    assert_eq!(screen.selected(), ["beta.txt"]);
    screen.hold(Modifiers::empty());
    screen.click_file("Music");
    screen.hold(Modifiers::SHIFT);
    screen.click_file("alpha.txt");
    assert_eq!(screen.selected(), ["Music", "Pictures", "alpha.txt"]);
}

#[test]
fn a_click_on_empty_space_clears_the_selection() {
    let mut screen = Screen::new();
    screen.click_file("alpha.txt");
    let point = screen.empty_point();
    screen.click_at(point, Button::Left);
    assert!(screen.selected().is_empty());
}

#[test]
fn a_double_click_opens() {
    let mut screen = Screen::new();
    screen.open_file("Documents");
    assert_eq!(screen.names(), ["letter.txt", "notes.md"]);
    screen.open_file("letter.txt");
    assert!(screen.did(|effect| matches!(effect, Effect::Open(..))));
}

#[test]
fn a_single_click_opens_when_wanted() {
    let mut config = plain();
    config.behaviour.single_click = true;
    let mut screen = Screen::with(config, sample);
    screen.click_file("Documents");
    assert_eq!(screen.names(), ["letter.txt", "notes.md"]);
}

#[test]
fn a_middle_click_opens_a_tab() {
    let mut screen = Screen::new();
    let point = screen.file_point("Documents");
    screen.click_at(point, Button::Middle);
    assert_eq!(screen.app.tabs.len(), 2);
    assert_eq!(screen.app.active, 0);
}

#[test]
fn the_side_buttons_go_back_and_forward() {
    let mut screen = Screen::new();
    screen.open_file("Documents");
    let point = screen.empty_point();
    screen.click_at(point, Button::Back);
    assert_eq!(screen.names().len(), 6);
    screen.click_at(point, Button::Forward);
    assert_eq!(screen.names().len(), 2);
}

#[test]
fn a_rectangle_selects_what_it_touches() {
    let mut screen = Screen::new();
    let end = screen.file_point("Documents");
    let start = screen.empty_point();
    screen.move_to(start);
    screen.press(Button::Left);
    screen.move_to(start - Vector::new(20.0, 20.0));
    screen.move_to(end);
    assert_eq!(screen.selected().len(), 6);
    screen.release(Button::Left);
    assert_eq!(screen.selected().len(), 6);
    assert!(screen.app.pane().band.is_none());
}

#[test]
fn a_rectangle_pulled_past_the_edge_scrolls() {
    let mut screen = many(600);
    let bounds = screen.zone(&DropZone::Pane(screen.app.pane().id));
    screen.move_to(Point::new(bounds.x + 3.0, bounds.y + 3.0));
    screen.press(Button::Left);
    screen.move_to(Point::new(
        bounds.x + 200.0,
        bounds.y + bounds.height + 40.0,
    ));
    let before = screen.selected().len();
    for _ in 0..20 {
        screen.later(Duration::from_millis(16));
    }
    assert!(screen.app.pane().offset > 100.0);
    assert!(screen.selected().len() > before);
}

#[test]
fn the_wheel_scrolls_and_with_control_it_zooms() {
    let mut screen = many(600);
    let point = screen.empty_point();
    screen.move_to(point);
    screen.wheel(-3.0);
    assert!(screen.app.pane().offset > 0.0);
    let zoom = screen.app.pane().zoom;
    screen.hold(Modifiers::CTRL);
    screen.wheel(1.0);
    assert!(screen.app.pane().zoom > zoom);
    screen.wheel(-1.0);
    assert_eq!(screen.app.pane().zoom, zoom);
}

#[test]
fn the_wheel_with_control_does_not_scroll_at_the_largest_zoom() {
    let mut screen = many(600);
    let point = screen.empty_point();
    screen.move_to(point);
    screen.hold(Modifiers::CTRL);
    for _ in 0..40 {
        screen.wheel(1.0);
    }
    screen.hold(Modifiers::empty());
    screen.wheel(-5.0);
    let before = (screen.app.pane().zoom, screen.app.pane().offset);
    assert!(before.1 > 0.0);
    screen.hold(Modifiers::CTRL);
    screen.wheel(1.0);
    assert_eq!((screen.app.pane().zoom, screen.app.pane().offset), before);
}

#[test]
fn dragging_onto_a_folder_moves_the_file() {
    let mut screen = Screen::new();
    let to = screen.file_point("Music");
    drag_to(&mut screen, "alpha.txt", to);
    let drag = screen.app.drag.clone().expect("a drag");
    assert_eq!(drag.action, Some(DropAction::Move));
    assert_eq!(drag.over.unwrap().folder, Some(screen.path("Music")));
    screen.release(Button::Left);
    assert!(screen.path("Music/alpha.txt").is_file());
    assert!(!screen.path("alpha.txt").exists());
    assert!(screen.app.drag.is_none());
}

#[test]
fn dragging_with_control_copies() {
    let mut screen = Screen::new();
    let to = screen.file_point("Music");
    drag_to(&mut screen, "alpha.txt", to);
    screen.hold(Modifiers::CTRL);
    assert_eq!(
        screen.app.drag.as_ref().unwrap().action,
        Some(DropAction::Copy)
    );
    screen.release(Button::Left);
    assert!(screen.path("Music/alpha.txt").is_file());
    assert!(screen.path("alpha.txt").is_file());
}

#[test]
fn dragging_works_in_the_details_view() {
    let mut config = plain();
    config.view.mode = ViewMode::Details;
    let mut screen = Screen::with(config, sample);
    let to = screen.file_point("Music");
    drag_to(&mut screen, "alpha.txt", to);
    screen.release(Button::Left);
    assert!(screen.path("Music/alpha.txt").is_file());
}

#[test]
fn escape_stops_a_drag() {
    let mut screen = Screen::new();
    let to = screen.file_point("Music");
    drag_to(&mut screen, "alpha.txt", to);
    screen.key("escape");
    screen.release(Button::Left);
    assert!(screen.path("alpha.txt").is_file());
}

#[test]
fn dropping_on_the_same_folder_does_nothing() {
    let mut screen = Screen::new();
    let to = screen.empty_point();
    drag_to(&mut screen, "alpha.txt", to);
    assert_eq!(screen.app.drag.as_ref().unwrap().action, None);
    screen.release(Button::Left);
    assert_eq!(screen.names().len(), 6);
    assert!(screen.app.journal.undo_label().is_none());
}

#[test]
fn a_folder_opens_when_a_drag_waits_over_it() {
    let mut screen = Screen::new();
    let to = screen.file_point("Music");
    drag_to(&mut screen, "alpha.txt", to);
    screen.later(OPEN_AFTER / 2);
    assert_eq!(screen.names().len(), 6);
    screen.later(OPEN_AFTER * 2);
    assert_eq!(
        screen.app.pane().folder(),
        Some(screen.path("Music").as_path())
    );
    assert!(screen.app.drag.is_some());
}

#[test]
fn dropping_can_ask_what_to_do() {
    let mut config = plain();
    config.behaviour.ask_on_drop = true;
    let mut screen = Screen::with(config, sample);
    let to = screen.file_point("Music");
    drag_to(&mut screen, "alpha.txt", to);
    screen.release(Button::Left);
    assert!(screen.path("alpha.txt").is_file());
    screen.choose("Link here");
    assert!(screen.path("Music/alpha.txt").is_symlink());
}

#[test]
fn files_from_another_program_are_copied() {
    let mut screen = Screen::new();
    let outside = screen.folder.path().join("outside.txt");
    write(&outside, "from elsewhere");
    let point = screen.empty_point();
    screen.send(Message::Drag(DragMessage::Motion(point)));
    assert!(screen.app.drag.as_ref().is_some_and(|drag| !drag.own));
    assert!(screen.did(|effect| matches!(effect, Effect::AcceptDrop(Some(_)))));
    screen.send(Message::Drag(DragMessage::Drop {
        point,
        paths: vec![outside.clone()],
        action: DropAction::Copy,
    }));
    assert_eq!(
        std::fs::read_to_string(screen.path("outside.txt")).unwrap(),
        "from elsewhere"
    );
    assert!(outside.is_file());
    assert!(screen.app.drag.is_none());
}

#[test]
fn listed_files_from_another_program_follow_the_same_rules_as_our_own() {
    let mut screen = Screen::new();
    let outside = screen.folder.path().join("outside.txt");
    write(&outside, "from elsewhere");
    let point = screen.empty_point();
    let action = |screen: &Screen| screen.app.drag.as_ref().and_then(|drag| drag.action);

    screen.send(Message::Drag(DragMessage::Motion(point)));
    assert_eq!(action(&screen), Some(DropAction::Copy));
    screen.send(Message::Drag(DragMessage::Files {
        paths: vec![outside.clone()],
        copy_only: false,
    }));
    assert_eq!(action(&screen), Some(DropAction::Move));
    assert!(screen.did(|effect| matches!(effect, Effect::AcceptDrop(Some(DropAction::Move)))));

    screen.send(Message::Drag(DragMessage::Files {
        paths: vec![outside.clone()],
        copy_only: true,
    }));
    assert_eq!(action(&screen), Some(DropAction::Copy));

    let own = screen.path("alpha.txt");
    screen.send(Message::Drag(DragMessage::Files {
        paths: vec![own.clone()],
        copy_only: false,
    }));
    assert_eq!(action(&screen), None);

    let music = screen.file_point("Music");
    screen.send(Message::Drag(DragMessage::Motion(music)));
    assert_eq!(action(&screen), Some(DropAction::Move));
    screen.send(Message::Drag(DragMessage::Drop {
        point: music,
        paths: vec![own.clone()],
        action: DropAction::Move,
    }));
    assert!(!own.exists());
    assert!(screen.path("Music/alpha.txt").is_file());
}

#[test]
fn a_file_list_without_a_drag_is_ignored() {
    let mut screen = Screen::new();
    screen.send(Message::Drag(DragMessage::Files {
        paths: vec!["/a".into()],
        copy_only: false,
    }));
    assert!(screen.app.drag.is_none());
}

#[test]
fn text_from_another_program_becomes_a_file() {
    let mut screen = Screen::new();
    let point = screen.empty_point();
    screen.send(Message::Drag(DragMessage::DropText {
        point,
        text: "quoted".into(),
    }));
    assert_eq!(
        std::fs::read_to_string(screen.path("Dropped text.txt")).unwrap(),
        "quoted"
    );
}

#[test]
fn a_drag_handed_to_the_desktop_can_be_refused() {
    let mut screen = Screen::new();
    screen.send(Message::Drag(DragMessage::Ready));
    let to = screen.file_point("Music");
    let from = screen.file_point("alpha.txt");
    screen.move_to(from);
    screen.press(Button::Left);
    screen.move_to(from + Vector::new(12.0, 0.0));
    assert!(screen.did(|effect| matches!(effect, Effect::StartDrag(paths) if paths.len() == 1)));
    screen.send(Message::Drag(DragMessage::Refused));
    screen.move_to(to);
    screen.release(Button::Left);
    assert!(screen.path("Music/alpha.txt").is_file());
}

#[test]
fn dragging_a_folder_onto_itself_does_nothing() {
    let mut screen = Screen::new();
    let from = screen.file_point("Music");
    drag_to(&mut screen, "Music", from + Vector::new(4.0, 4.0));
    screen.release(Button::Left);
    assert!(screen.path("Music").is_dir());
    assert!(!screen.path("Music/Music").exists());
}

#[test]
fn dragging_several_files_takes_all_of_them() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    let to = screen.file_point("Music");
    drag_to(&mut screen, "alpha.txt", to);
    screen.release(Button::Left);
    assert!(screen.path("Music/alpha.txt").is_file());
    assert!(screen.path("Music/beta.txt").is_file());
}

#[test]
fn a_press_on_a_selected_file_keeps_the_others_until_released() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    let point = screen.file_point("alpha.txt");
    screen.move_to(point);
    screen.press(Button::Left);
    assert_eq!(screen.selected().len(), 2);
    screen.release(Button::Left);
    assert_eq!(screen.selected(), ["alpha.txt"]);
}

#[test]
fn switching_tabs_keeps_each_scroll_position() {
    let mut screen = many(600);
    let point = screen.empty_point();
    screen.move_to(point);
    screen.wheel(-10.0);
    let offset = screen.app.pane().offset;
    assert!(offset > 0.0);
    screen.key("ctrl+t");
    assert_eq!(screen.app.pane().offset, 0.0);
    screen.key("ctrl+tab");
    assert_eq!(screen.app.pane().offset, offset);
    screen.move_to(point);
    screen.wheel(-1.0);
    assert!(screen.app.pane().offset > offset);
}

#[test]
fn a_new_folder_starts_at_the_top_and_back_returns_to_the_place() {
    let mut screen = Screen::with(plain(), |home| {
        for index in 0..600 {
            write(home.join(format!("folder {index:04}/inside.txt")), "x");
        }
    });
    screen.key("end");
    let offset = screen.app.pane().offset;
    assert!(offset > 0.0);
    screen.key("enter");
    assert_eq!(screen.names(), ["inside.txt"]);
    assert_eq!(screen.app.pane().offset, 0.0);
    screen.key("backspace");
    assert_eq!(screen.app.pane().offset, offset);
}

#[test]
fn dragging_files_to_an_edge_scrolls_until_the_pointer_leaves_it() {
    for mode in [ViewMode::Icons, ViewMode::Compact, ViewMode::Details] {
        let mut config = plain();
        config.view.mode = mode;
        let mut screen = Screen::with(config, |home| {
            for index in 0..600 {
                write(home.join(format!("file {index:04}.txt")), "x");
            }
        });
        let area = screen.app.pane().area();
        let below = Point::new(area.x + 120.0, area.y + area.height - 6.0);
        drag_to(&mut screen, "file 0000.txt", below);
        for _ in 0..30 {
            screen.later(Duration::from_millis(16));
        }
        let reached = screen.app.pane().offset;
        assert!(reached > 100.0);
        screen.move_to(area.center());
        screen.later(Duration::from_millis(16));
        assert_eq!(screen.app.pane().offset, reached);
        screen.move_to(Point::new(area.x + 120.0, area.y + 4.0));
        for _ in 0..200 {
            screen.later(Duration::from_millis(16));
        }
        assert_eq!(screen.app.pane().offset, 0.0);
        screen.key("escape");
    }
}

#[test]
fn a_right_click_beside_an_open_menu_opens_the_next_one() {
    let mut screen = Screen::new();
    let empty = screen.empty_point();
    screen.click_at(empty, Button::Right);
    assert_eq!(screen.app.menu.as_ref().unwrap().position, empty);
    assert!(screen.shows("New folder"));
    let file = screen.file_point("Documents");
    screen.click_at(file, Button::Right);
    let menu = screen.app.menu.as_ref().unwrap();
    assert_eq!(menu.position, file);
    assert_eq!(screen.selected(), ["Documents"]);
    assert!(screen.shows_part("Rename"));
    assert!(!screen.shows("New folder"));
    screen.click_at(empty, Button::Left);
    assert!(screen.app.menu.is_none());
    assert_eq!(screen.selected(), ["Documents"]);
}

#[test]
fn files_behind_an_open_menu_do_not_react() {
    let mut screen = Screen::new();
    let file = screen.file_point("Documents");
    let empty = screen.empty_point();
    screen.click_at(empty, Button::Right);
    screen.move_to(file);
    assert!(screen.app.menu.is_some());
    assert!(screen.app.pane().hovered.is_none());
    screen.click_at(file, Button::Left);
    assert!(screen.app.menu.is_none());
    assert!(screen.selected().is_empty());
}
