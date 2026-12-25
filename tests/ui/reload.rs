use crate::support::{PATIENCE, Screen, plain, sample, test_env, write};
use iced::Color;
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use zestfiles::app::effect::{Edited, Effect, Emit, Env, Runtime};
use zestfiles::app::message::{Loaded, Message};
use zestfiles_core::actions::Action;
use zestfiles_core::config::{self, Config, ViewMode};
use zestfiles_core::nav::Location;
use zestfiles_core::places;
use zestfiles_core::theme::Theme;

fn ready() -> Screen {
    let screen = Screen::with(plain(), sample);
    config::save(&screen.app.env.config_file, &screen.app.config).unwrap();
    screen
}

fn change(screen: &Screen, edit: impl FnOnce(&mut Config)) {
    let mut config = screen.app.config.clone();
    edit(&mut config);
    config::save(&screen.app.env.config_file, &config).unwrap();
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
    for name in ["zesthue", "auto", ""] {
        follows_the_wallpaper(name);
    }
}

fn follows_the_wallpaper(name: &str) {
    let mut config = plain();
    config.appearance.theme = name.into();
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
fn a_wrong_value_is_reported_and_the_rest_applies() {
    let mut screen = ready();
    write(
        &screen.app.env.config_file,
        "[view]\nzooms = 1\nmode = \"huge\"\nshow-hidden = true\n",
    );
    screen.wait("the setting", |app| app.config.view.show_hidden);
    let told = screen.toasts();
    for name in ["view.zooms", "view.mode"] {
        assert!(told.iter().any(|text| text.contains(name)), "{told:?}");
    }
    assert_eq!(screen.app.config.view.mode, Config::default().view.mode);
}

#[test]
fn a_setting_written_by_hand_can_be_taken_back_in_the_window() {
    let mut screen = ready();
    change(&screen, |config| config.view.show_hidden = true);
    screen.wait("the setting", |app| app.config.view.show_hidden);
    screen.key("ctrl+h");
    assert!(!screen.app.config.view.show_hidden);
    let (saved, _) = config::load(&screen.app.env.config_file).unwrap();
    assert!(!saved.view.show_hidden);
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
fn a_shortcut_of_an_action_that_cannot_work_is_told_once() {
    let mut screen = ready();
    change(&screen, |config| {
        config.actions = vec![Action {
            name: "Count".into(),
            command: "wc %F".into(),
            shortcut: "Ctrl+T".into(),
            ..Action::default()
        }];
    });
    screen.wait("the action", |app| !app.config.actions.is_empty());
    let told = "actions.Count: Ctrl+T is used by new-tab";
    assert_eq!(screen.toasts(), [told]);
    change(&screen, |config| config.view.show_hidden = true);
    screen.wait("the setting", |app| app.config.view.show_hidden);
    assert_eq!(screen.toasts(), [told]);
    let again = Screen::with(screen.app.config.clone(), sample);
    assert_eq!(again.toasts(), [told]);
}

#[test]
fn changes_made_in_the_window_are_saved() {
    let mut screen = ready();
    screen.key("ctrl+h");
    let (saved, warnings) = config::load(&screen.app.env.config_file).unwrap();
    assert!(saved.view.show_hidden);
    assert!(warnings.is_empty());
}

#[test]
fn saving_keeps_what_was_written_into_the_file_by_hand() {
    let mut screen = ready();
    let file = screen.app.env.config_file.clone();
    let text = std::fs::read_to_string(&file).unwrap();
    let text = format!("# mine\n{text}\n[behaviour]\nsingle-click = true # by hand\n");
    write(&file, &text);
    screen.key("ctrl+h");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.starts_with("# mine\n"), "{text}");
    assert!(text.contains("single-click = true # by hand"), "{text}");
    assert!(text.contains("show-hidden = true"), "{text}");
    assert!(screen.app.config.view.show_hidden);
    assert!(screen.app.config.behaviour.single_click);
}

fn runtime(root: &Path) -> (Arc<Env>, Runtime, Receiver<Message>) {
    let env = Arc::new(test_env(root));
    let (sender, receiver) = channel();
    let sender = Mutex::new(sender);
    let emit: Emit = Arc::new(move |message| {
        let _ = sender.lock().unwrap().send(message);
    });
    let mut runtime = Runtime::new(env.clone(), emit);
    runtime.save_delay = Duration::ZERO;
    (env, runtime, receiver)
}

fn hidden(shown: bool, single: bool) -> Config {
    let mut config = Config::default();
    config.view.show_hidden = shown;
    config.behaviour.single_click = single;
    config
}

fn save(runtime: &mut Runtime, messages: &Receiver<Message>, from: &Config, to: &Config) -> bool {
    runtime.run(Effect::SaveConfig(Box::new(Edited {
        before: from.clone(),
        config: to.clone(),
    })));
    loop {
        if let Message::Loaded(Loaded::ConfigSaved(_, result)) =
            messages.recv_timeout(PATIENCE).unwrap()
        {
            return result.is_ok();
        }
    }
}

#[test]
fn a_change_that_is_taken_back_leaves_the_file_as_it_was() {
    let folder = tempfile::TempDir::with_prefix("zestfiles-ui-").unwrap();
    let (env, mut runtime, messages) = runtime(folder.path());
    let (before, after) = (hidden(false, false), hidden(true, false));
    assert!(save(&mut runtime, &messages, &before, &after));
    assert_eq!(config::load(&env.config_file).unwrap().0, after);
    assert!(save(&mut runtime, &messages, &after, &before));
    assert_eq!(config::load(&env.config_file).unwrap().0, before);

    runtime.save_delay = Duration::from_secs(3600);
    for (from, to) in [(&before, &after), (&after, &before), (&before, &after)] {
        runtime.run(Effect::SaveConfig(Box::new(Edited {
            before: from.clone(),
            config: to.clone(),
        })));
    }
    runtime.finish();
    assert_eq!(config::load(&env.config_file).unwrap().0, after);
}

#[test]
fn a_change_that_could_not_be_saved_is_saved_with_the_next_one() {
    let folder = tempfile::TempDir::with_prefix("zestfiles-ui-").unwrap();
    let (env, mut runtime, messages) = runtime(folder.path());
    write(&env.config_file, "[view\n");
    let (first, second) = (hidden(true, false), hidden(true, true));
    assert!(!save(&mut runtime, &messages, &Config::default(), &first));
    write(&env.config_file, "[view]\nicon-size = 48\n");
    assert!(save(&mut runtime, &messages, &first, &second));
    let mut expected = second;
    expected.view.icon_size = 48;
    assert_eq!(config::load(&env.config_file).unwrap().0, expected);
}

fn recent(screen: &Screen, name: &str) {
    let path = screen.path(name);
    places::add_recent(&screen.app.env.recent_file, &path, "text/plain").unwrap();
}

fn show(screen: &mut Screen, location: Location) {
    let id = screen.app.pane().id;
    screen.app.navigate(id, location);
    screen.send(Message::Nothing);
}

#[test]
fn recent_follows_other_programs() {
    let mut screen = ready();
    recent(&screen, "alpha.txt");
    show(&mut screen, Location::Recent);
    assert_eq!(screen.names(), ["alpha.txt"]);
    recent(&screen, "Documents/letter.txt");
    screen.wait("the new recent file", |app| app.pane().len() == 2);
    screen.select(&["alpha.txt"]);
    std::fs::remove_file(screen.path("Documents/letter.txt")).unwrap();
    screen.wait("the file to go", |app| app.pane().len() == 1);
    assert_eq!(screen.selected(), ["alpha.txt"]);
    write(screen.path("alpha.txt"), "more than before");
    screen.wait("the new size", |app| {
        app.pane().entry(0).is_some_and(|entry| entry.size == 16)
    });
}

#[test]
fn an_empty_recent_list_is_filled() {
    let mut screen = ready();
    show(&mut screen, Location::Recent);
    assert!(screen.names().is_empty());
    recent(&screen, "beta.txt");
    screen.wait("the first recent file", |app| app.pane().len() == 1);
}
