use crate::support::{Screen, plain, sample, write};
use iced::Color;
use zestfiles_core::config::{Config, ViewMode};
use zestfiles_core::theme::Theme;

fn ready() -> Screen {
    let screen = Screen::with(plain(), sample);
    zestfiles_core::config::save(&screen.app.env.config_file, &screen.app.config).unwrap();
    screen
}

fn change(screen: &Screen, edit: impl FnOnce(&mut Config)) {
    let mut config = screen.app.config.clone();
    edit(&mut config);
    zestfiles_core::config::save(&screen.app.env.config_file, &config).unwrap();
}

#[test]
fn a_changed_config_file_changes_the_open_window() {
    let mut screen = ready();
    change(&screen, |config| {
        config.view.show_hidden = true;
        config.view.mode = ViewMode::Details;
        config.appearance.font_size = 18.0;
    });
    screen.wait("the new settings", |app| app.config.view.show_hidden);
    assert!(screen.names().contains(&".hidden".into()));
    assert_eq!(screen.app.pane().mode, ViewMode::Details);
    assert_eq!(screen.app.style.size, 18.0);
}

#[test]
fn a_changed_theme_file_recolours_the_open_window() {
    let mut screen = ready();
    let file = screen.app.env.themes.join("mine.toml");
    write(&file, "background = \"#101010\"\naccent = \"#ff0000\"\n");
    change(&screen, |config| config.appearance.theme = "mine".into());
    screen.wait("the theme", |app| {
        app.style.accent == Color::from_rgb8(255, 0, 0)
    });
    write(&file, "background = \"#101010\"\naccent = \"#00ff00\"\n");
    screen.wait("the new colour", |app| {
        app.style.accent == Color::from_rgb8(0, 255, 0)
    });
}

#[test]
fn the_zesthue_theme_applies_when_the_wallpaper_changes() {
    let mut config = plain();
    config.appearance.theme = "zesthue".into();
    let mut screen = Screen::with(config, sample);
    assert_eq!(screen.app.theme, Theme::dark());
    let file = screen.app.env.themes.join("zesthue.toml");
    write(&file, include_str!("../fixtures/zesthue.toml"));
    screen.wait("the generated colours", |app| {
        app.style.accent == Color::from_rgb8(0xff, 0xb7, 0x79)
    });
    let other = include_str!("../fixtures/zesthue.toml").replace("#ffb779", "#79b7ff");
    let fresh = file.with_extension("new");
    write(&fresh, other);
    std::fs::rename(&fresh, &file).unwrap();
    screen.wait("colours of a replaced file", |app| {
        app.style.accent == Color::from_rgb8(0x79, 0xb7, 0xff)
    });
}

#[test]
fn a_broken_theme_is_reported_and_the_window_stays_usable() {
    let mut screen = ready();
    write(screen.app.env.themes.join("bad.toml"), "accent = 3\n");
    change(&screen, |config| config.appearance.theme = "bad".into());
    screen.wait("a report", |app| !app.toasts.is_empty());
    assert!(screen.toasts()[0].contains("bad"));
    assert_eq!(screen.names().len(), 6);
}

#[test]
fn a_broken_config_keeps_the_old_settings() {
    let mut screen = ready();
    write(&screen.app.env.config_file, "[view\nmode = ");
    screen.wait("a report", |app| !app.toasts.is_empty());
    assert_eq!(screen.app.config.appearance.theme, "dark");
}

#[test]
fn files_made_by_other_programs_appear() {
    let mut screen = ready();
    write(screen.path("delta.txt"), "delta");
    screen.wait("the new file", |app| app.pane().len() == 7);
    std::fs::remove_file(screen.path("delta.txt")).unwrap();
    screen.wait("the file to go", |app| app.pane().len() == 6);
}

#[test]
fn a_refresh_keeps_the_selection() {
    let mut screen = ready();
    screen.select(&["beta.txt"]);
    write(screen.path("delta.txt"), "delta");
    screen.wait("the new file", |app| app.pane().len() == 7);
    assert_eq!(screen.selected(), ["beta.txt"]);
}

#[test]
fn bookmarks_changed_elsewhere_appear() {
    let mut screen = ready();
    let uri = zestfiles_core::places::path_to_uri(&screen.path("Music"));
    write(&screen.app.env.bookmarks_file, format!("{uri} Songs\n"));
    screen.wait("the bookmark", |app| app.sidebar.bookmarks.len() == 1);
    assert_eq!(screen.app.sidebar.bookmarks[0].title(), "Songs");
}

#[test]
fn a_new_shortcut_works_at_once() {
    let mut screen = ready();
    change(&screen, |config| {
        config
            .keys
            .insert("toggle-hidden".into(), vec!["Ctrl+Shift+H".into()]);
    });
    screen.wait("the shortcut", |app| !app.config.keys.is_empty());
    screen.key("ctrl+h");
    assert!(!screen.app.config.view.show_hidden);
    screen.key("ctrl+shift+h");
    assert!(screen.app.config.view.show_hidden);
}

#[test]
fn changes_made_in_the_window_are_saved() {
    let mut screen = ready();
    screen.key("ctrl+h");
    let (saved, warnings) = zestfiles_core::config::load(&screen.app.env.config_file).unwrap();
    assert!(saved.view.show_hidden);
    assert!(warnings.is_empty());
}
