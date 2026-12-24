use crate::support::Screen;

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
