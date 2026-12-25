use crate::support::{Screen, plain, sample};
use zestfiles::app::Start;
use zestfiles_core::session::Session;

#[test]
fn a_new_window_lists_the_home_folder() {
    let screen = Screen::new();
    assert_eq!(
        screen.names(),
        [
            "Documents",
            "Music",
            "Pictures",
            "alpha.txt",
            "beta.txt",
            "gamma.md"
        ]
    );
}

#[test]
fn files_to_show_open_one_tab_for_each_folder() {
    let mut screen = Screen::start(plain(), Session::default(), sample, |home| Start {
        select: ["alpha.txt", "Documents/letter.txt", "beta.txt"]
            .map(|name| home.join(name))
            .to_vec(),
        ..Start::default()
    });
    assert_eq!(screen.app.tabs.len(), 2);
    assert_eq!(screen.app.active, 1);
    assert_eq!(screen.selected(), ["letter.txt"]);
    screen.key("ctrl+shift+tab");
    assert_eq!(screen.selected(), ["alpha.txt", "beta.txt"]);
}

#[test]
fn a_file_to_show_that_is_gone_still_opens_its_folder() {
    let screen = Screen::start(plain(), Session::default(), sample, |home| Start {
        select: vec![home.join("Documents/gone.txt")],
        ..Start::default()
    });
    assert_eq!(screen.names(), ["letter.txt", "notes.md"]);
    assert!(screen.selected().is_empty());
}

#[test]
fn a_narrow_window_gives_the_files_room_before_the_panels() {
    let mut config = plain();
    config.interface.preview = true;
    let mut screen = Screen::with(config, sample);
    for width in [420.0, 520.0, 640.0, 900.0] {
        screen.resize(width, 400.0);
        assert!(screen.app.pane().area().width >= 200.0, "{width}");
        let point = screen.file_point("Documents");
        assert!((0.0..width).contains(&point.x), "{width}");
    }
    assert!(screen.app.config.interface.preview);
}
