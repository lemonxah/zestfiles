use crate::support::{Screen, plain, sample};
use iced::keyboard::Modifiers;
use iced::mouse::{self, ScrollDelta};
use iced::{Event, Vector};
use zestfiles::app::message::DropZone;
use zestfiles::app::pane::ZOOM_STEPS;
use zestfiles_core::config::ViewMode;
use zestfiles_core::keymap::Command;

fn scroll(screen: &mut Screen, delta: ScrollDelta) {
    screen.interact(Event::Mouse(mouse::Event::WheelScrolled { delta }));
}

fn touch(screen: &mut Screen, x: f32, y: f32) {
    scroll(screen, ScrollDelta::Pixels { x, y });
}

fn zoom_place(screen: &Screen) -> usize {
    let zoom = screen.app.pane().zoom;
    ZOOM_STEPS.iter().position(|step| *step == zoom).unwrap()
}

fn over_files() -> Screen {
    let mut config = plain();
    config.view.mode = ViewMode::Icons;
    let mut screen = Screen::with(config, sample);
    let point = screen.empty_point();
    screen.move_to(point);
    screen
}

#[test]
fn touchpad_scrolling_adds_up_to_zoom_steps() {
    let mut screen = over_files();
    let start = zoom_place(&screen);
    screen.hold(Modifiers::CTRL);
    for _ in 0..11 {
        touch(&mut screen, 0.0, 5.0);
    }
    assert_eq!(zoom_place(&screen), start);
    touch(&mut screen, 0.0, 5.0);
    assert_eq!(zoom_place(&screen), start + 1);
    touch(&mut screen, 0.0, 55.0);
    touch(&mut screen, 0.0, -30.0);
    touch(&mut screen, 0.0, -20.0);
    assert_eq!(zoom_place(&screen), start + 1);
    touch(&mut screen, 0.0, -10.0);
    assert_eq!(zoom_place(&screen), start);
    touch(&mut screen, 0.0, 120.0);
    assert_eq!(zoom_place(&screen), start + 2);
    touch(&mut screen, 90.0, 0.0);
    assert_eq!(zoom_place(&screen), start + 2);
    assert_eq!(screen.app.pane().offset, 0.0);
}

#[test]
fn a_fine_wheel_zooms_once_for_every_notch() {
    let mut screen = over_files();
    let start = zoom_place(&screen);
    screen.hold(Modifiers::CTRL);
    for _ in 0..8 {
        scroll(&mut screen, ScrollDelta::Lines { x: 0.0, y: 0.125 });
    }
    assert_eq!(zoom_place(&screen), start + 1);
    scroll(&mut screen, ScrollDelta::Lines { x: 0.0, y: -1.0 });
    assert_eq!(zoom_place(&screen), start);
}

#[test]
fn letting_go_of_control_forgets_a_started_step() {
    let mut screen = over_files();
    let start = zoom_place(&screen);
    for _ in 0..3 {
        screen.hold(Modifiers::CTRL);
        touch(&mut screen, 0.0, 40.0);
        screen.hold(Modifiers::empty());
    }
    assert_eq!(zoom_place(&screen), start);
}

#[test]
fn slow_scrolling_moves_the_tabs_as_far_as_fast_scrolling() {
    let moved = |parts: &[f32]| {
        let mut screen = Screen::new();
        for _ in 0..29 {
            screen.command(Command::NewTab);
        }
        let start = screen.zone(&DropZone::Tab(29));
        screen.move_to(start.center());
        for part in parts {
            touch(&mut screen, *part, 0.0);
        }
        screen.zone(&DropZone::Tab(29)).x - start.x
    };
    assert_eq!(moved(&[30.0]), 30.0);
    assert_eq!(moved(&[0.3; 100]), 30.0);
    assert_eq!(moved(&[0.3; 4]), 1.0);
    assert_eq!(moved(&[10.4, 10.4, 10.4]), 31.0);
}

#[test]
fn a_long_menu_scrolls_a_row_for_every_thirty_pixels() {
    let mut screen = Screen::new();
    screen.resize(420.0, 300.0);
    screen.menu_on_background();
    let level = screen.app.menu_levels().remove(0);
    let centre = level.bounds.center();
    screen.move_to(centre + Vector::new(1.0, 0.0));
    let first = |screen: &Screen| screen.app.menu_levels()[0].rows[0].0;
    let start = first(&screen);
    for _ in 0..2 {
        touch(&mut screen, 0.0, -10.0);
    }
    assert_eq!(first(&screen), start);
    touch(&mut screen, 0.0, -10.0);
    assert!(first(&screen) > start);
    touch(&mut screen, 0.0, 30.0);
    assert_eq!(first(&screen), start);
}
