use crate::support::{Screen, plain, sample, write};
use iced::keyboard::Modifiers;
use iced::mouse::Button;
use iced::{Point, Vector};
use zestfiles_core::config::{Config, ViewMode};

fn details() -> Config {
    let mut config = plain();
    config.view.mode = ViewMode::Details;
    config
}

fn row_end(screen: &mut Screen, name: &str) -> Point {
    let point = screen.file_point(name);
    let end = screen.empty_point();
    Point::new(end.x, point.y)
}

#[test]
fn a_drag_from_the_empty_part_of_a_row_draws_a_frame() {
    let mut screen = Screen::with(details(), sample);
    let start = row_end(&mut screen, "Music");
    screen.move_to(start);
    screen.press(Button::Left);
    assert_eq!(screen.selected(), ["Music"]);
    screen.move_to(start + Vector::new(-3.0, 0.0));
    assert!(screen.app.pane().band.is_none());
    screen.move_to(start + Vector::new(-12.0, 0.0));
    assert!(screen.app.drag.is_none());
    assert!(screen.app.pane().band.is_some());
    assert_eq!(screen.selected(), ["Music"]);
    let end = screen.file_point("alpha.txt");
    screen.move_to(end);
    assert_eq!(screen.selected(), ["Music", "Pictures", "alpha.txt"]);
    screen.release(Button::Left);
    assert_eq!(screen.selected(), ["Music", "Pictures", "alpha.txt"]);
    assert!(screen.app.pane().band.is_none());
}

#[test]
fn a_frame_from_a_row_keeps_the_selection_with_control() {
    let mut screen = Screen::with(details(), sample);
    screen.click_file("Documents");
    screen.hold(Modifiers::CTRL);
    let start = row_end(&mut screen, "beta.txt");
    screen.move_to(start);
    screen.press(Button::Left);
    let end = row_end(&mut screen, "gamma.md");
    screen.move_to(end - Vector::new(30.0, 0.0));
    assert_eq!(screen.selected(), ["Documents", "beta.txt", "gamma.md"]);
    screen.release(Button::Left);
    assert_eq!(screen.selected(), ["Documents", "beta.txt", "gamma.md"]);
}

#[test]
fn a_click_on_the_empty_part_of_a_row_selects_and_opens_the_menu_of_the_row() {
    let mut screen = Screen::with(details(), sample);
    let point = row_end(&mut screen, "beta.txt");
    screen.click_at(point, Button::Left);
    assert_eq!(screen.selected(), ["beta.txt"]);
    let point = row_end(&mut screen, "gamma.md");
    screen.click_at(point, Button::Right);
    assert_eq!(screen.selected(), ["gamma.md"]);
    assert!(screen.app.menu.as_ref().unwrap().find("Rename…").is_some());
}

#[test]
fn files_are_dragged_by_the_name_the_icon_and_a_selected_row() {
    for font in [11.0, 14.0, 24.0] {
        let mut config = details();
        config.appearance.font_size = font;
        let mut screen = Screen::with(config, sample);
        let text = screen.text_at("alpha.txt");
        let icon = Point::new(text.x - 14.0, text.center_y());
        let first = Point::new(text.x + 1.0, text.center_y());
        let last = Point::new(text.x + text.width - 2.0, text.center_y());
        for start in [icon, first, last] {
            screen.move_to(start);
            screen.press(Button::Left);
            screen.move_to(start + Vector::new(0.0, 12.0));
            let drag = screen.app.drag.as_ref().expect("files are dragged");
            assert_eq!(drag.paths, [screen.path("alpha.txt")]);
            assert!(screen.app.pane().band.is_none());
            screen.key("escape");
            screen.release(Button::Left);
            screen.app.drag = None;
            screen.app.pane_mut().selection.clear();
        }
        let after = Point::new(text.x + text.width + 12.0, text.center_y());
        screen.move_to(after);
        screen.press(Button::Left);
        screen.move_to(after + Vector::new(12.0, 0.0));
        assert!(screen.app.drag.is_none());
        assert!(screen.app.pane().band.is_some());
        screen.release(Button::Left);
        assert_eq!(screen.selected(), ["alpha.txt"]);
        let after = after + Vector::new(60.0, 0.0);
        screen.move_to(after);
        screen.press(Button::Left);
        screen.move_to(after + Vector::new(12.0, 0.0));
        assert!(screen.app.drag.is_some());
        assert!(screen.app.pane().band.is_none());
        screen.release(Button::Left);
    }
}

#[test]
fn a_row_in_the_compact_view_is_dragged_from_any_part() {
    let mut config = plain();
    config.view.mode = ViewMode::Compact;
    let mut screen = Screen::with(config, |home| write(home.join("a.txt"), "a"));
    let point = screen.file_point("a.txt") + Vector::new(80.0, 0.0);
    screen.move_to(point);
    screen.press(Button::Left);
    screen.move_to(point + Vector::new(12.0, 0.0));
    assert!(screen.app.drag.is_some());
}
