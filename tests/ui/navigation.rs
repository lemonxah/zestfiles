use crate::support::{Screen, plain, sample, write};
use zestfiles::app::effect::Effect;
use zestfiles::app::message::{Message, OpenIn, PaneMessage};
use zestfiles_core::config::{Config, StartIn};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::session::Session;

fn here(screen: &Screen) -> String {
    let folder = screen.app.pane().folder().expect("a folder").to_path_buf();
    folder.strip_prefix(screen.home()).map_or_else(
        |_| folder.display().to_string(),
        |rest| format!("~/{}", rest.display()),
    )
}

#[test]
fn enter_opens_a_folder_and_backspace_goes_back() {
    let mut screen = Screen::new();
    screen.select(&["Documents"]);
    screen.key("enter");
    assert_eq!(here(&screen), "~/Documents");
    assert_eq!(screen.names(), ["letter.txt", "notes.md"]);
    screen.key("backspace");
    assert_eq!(here(&screen), "~/");
    screen.key("alt+right");
    assert_eq!(here(&screen), "~/Documents");
    screen.key("alt+left");
    assert_eq!(here(&screen), "~/");
}

#[test]
fn going_up_selects_the_folder_that_was_left() {
    let mut screen = Screen::new();
    screen.go(screen.path("Music"));
    screen.key("alt+up");
    assert_eq!(here(&screen), "~/");
    assert_eq!(screen.selected(), ["Music"]);
}

#[test]
fn going_back_puts_the_cursor_where_it_was() {
    let mut screen = Screen::new();
    screen.key("down");
    screen.key("end");
    assert_eq!(screen.selected(), ["gamma.md"]);
    screen.go(screen.path("Music"));
    screen.key("alt+left");
    assert_eq!(
        screen
            .app
            .pane()
            .selection
            .cursor()
            .map(std::path::Path::to_path_buf),
        Some(screen.path("gamma.md"))
    );
}

#[test]
fn home_returns_to_the_home_folder() {
    let mut screen = Screen::new();
    screen.go("/");
    screen.key("alt+home");
    assert_eq!(here(&screen), "~/");
}

#[test]
fn the_address_accepts_paths_relative_paths_and_the_home_sign() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    for (text, expected) in [
        ("Documents", "~/Documents"),
        ("../Music/", "~/Music"),
        ("~", "~/"),
        ("~/Pictures", "~/Pictures"),
    ] {
        screen.send(Message::GoInput(id, text.into()));
        assert_eq!(here(&screen), expected, "after {text}");
    }
}

#[test]
fn the_address_of_a_file_shows_it_in_its_folder() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    screen.send(Message::GoInput(id, "Documents/notes.md".into()));
    assert_eq!(here(&screen), "~/Documents");
    assert_eq!(screen.selected(), ["notes.md"]);
}

#[test]
fn a_missing_address_is_reported_and_stays() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    screen.send(Message::GoInput(id, "nowhere".into()));
    assert_eq!(here(&screen), "~/");
    assert!(screen.toasts()[0].ends_with("nowhere does not exist"));
}

#[test]
fn a_filter_ends_with_its_folder() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    screen.command(Command::Filter);
    screen.send(Message::Pane(id, PaneMessage::FilterChanged("alp".into())));
    assert_eq!(screen.names(), ["alpha.txt"]);
    screen.go(screen.path("Documents"));
    assert_eq!(screen.names(), ["letter.txt", "notes.md"]);
    screen.go(screen.home());
    assert_eq!(screen.names().len(), 6);
}

#[test]
fn views_of_folders_are_only_remembered_when_wanted() {
    for wanted in [false, true] {
        let mut config = plain();
        config.behaviour.remember_folders = wanted;
        let mut screen = Screen::with(config, sample);
        let before = screen.app.pane().mode;
        screen.go(screen.path("Music"));
        screen.command(Command::CompactView);
        assert_ne!(screen.app.pane().mode, before);
        screen.go(screen.home());
        screen.go(screen.path("Music"));
        assert_eq!(screen.app.pane().mode != before, wanted);
        let music = screen.path("Music");
        assert_eq!(screen.app.session.folder(&music).is_some(), wanted);
    }
}

#[test]
fn a_deleted_folder_shows_an_error() {
    let mut screen = Screen::new();
    screen.go(screen.path("Music"));
    std::fs::remove_dir(screen.path("Music")).unwrap();
    screen.key("f5");
    assert!(matches!(
        screen.app.pane().status,
        zestfiles::app::pane::Status::Failed(_)
    ));
}

#[test]
fn opening_a_file_starts_its_application() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("enter");
    let path = screen.path("alpha.txt");
    assert!(screen.did(|effect| matches!(
        effect,
        Effect::Open(files, _, _) if files.len() == 1 && files[0].0 == path
    )));
}

#[test]
fn several_folders_open_in_tabs() {
    let mut screen = Screen::new();
    screen.select(&["Documents", "Music"]);
    screen.key("ctrl+enter");
    assert_eq!(screen.app.tabs.len(), 3);
    assert_eq!(here(&screen), "~/", "tabs open behind the current one");
}

#[test]
fn the_filter_hides_other_files_and_closes_with_escape() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    screen.key("ctrl+i");
    screen.send(Message::Pane(id, PaneMessage::FilterChanged("eta".into())));
    assert_eq!(screen.names(), ["beta.txt"]);
    screen.key("escape");
    assert_eq!(screen.names().len(), 6);
}

#[test]
fn hidden_files_appear_and_disappear() {
    let mut screen = Screen::new();
    assert!(!screen.names().contains(&".hidden".into()));
    screen.key("ctrl+h");
    assert!(screen.names().contains(&".hidden".into()));
    screen.key("ctrl+h");
    assert!(!screen.names().contains(&".hidden".into()));
}

#[test]
fn searching_finds_files_in_subfolders() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    screen.key("ctrl+f");
    let mut query = screen.app.pane().search.clone().unwrap().query;
    query.text = "notes".into();
    screen.send(Message::Pane(
        id,
        PaneMessage::SearchEdited(Box::new(query)),
    ));
    screen.wait("the search to finish", |app| {
        app.pane()
            .search
            .as_ref()
            .is_some_and(|search| !search.running)
    });
    assert_eq!(screen.names(), ["notes.md"]);
    screen.key("escape");
    assert_eq!(screen.names().len(), 6);
}

#[test]
fn tabs_open_close_and_come_back() {
    let mut screen = Screen::new();
    screen.key("ctrl+t");
    screen.go(screen.path("Music"));
    assert_eq!(screen.app.tabs.len(), 2);
    screen.key("ctrl+w");
    assert_eq!(screen.app.tabs.len(), 1);
    assert_eq!(here(&screen), "~/");
    screen.key("ctrl+shift+t");
    assert_eq!(screen.app.tabs.len(), 2);
    assert_eq!(here(&screen), "~/Music");
}

#[test]
fn tabs_are_switched_in_a_circle() {
    let mut screen = Screen::new();
    screen.key("ctrl+t");
    screen.key("ctrl+t");
    assert_eq!(screen.app.active, 2);
    screen.key("ctrl+tab");
    assert_eq!(screen.app.active, 0);
    screen.key("ctrl+shift+tab");
    assert_eq!(screen.app.active, 2);
}

#[test]
fn closing_the_last_tab_closes_the_window() {
    let mut screen = Screen::new();
    screen.key("ctrl+w");
    assert!(screen.exited);
}

#[test]
fn the_split_view_has_two_places() {
    let mut screen = Screen::new();
    screen.key("f3");
    assert_eq!(screen.app.tab().panes.len(), 2);
    screen.go(screen.path("Music"));
    assert_eq!(here(&screen), "~/Music");
    screen.key("f6");
    assert_eq!(here(&screen), "~/");
    screen.key("f3");
    assert_eq!(screen.app.tab().panes.len(), 1);
    assert_eq!(here(&screen), "~/", "the focused side stays");
}

#[test]
fn typing_selects_the_first_match() {
    let mut screen = Screen::new();
    screen.write("be");
    assert_eq!(screen.selected(), ["beta.txt"]);
}

#[test]
fn a_letter_bound_to_a_shortcut_is_typed_while_typing() {
    let mut screen = Screen::with(plain(), |home| {
        write(home.join("a b.txt"), "");
        write(home.join("a c.txt"), "");
    });
    screen.write("a c");
    assert_eq!(screen.selected(), ["a c.txt"]);
}

#[test]
fn recent_and_trash_can_be_opened() {
    let mut screen = Screen::new();
    for location in [Location::Trash, Location::Recent, Location::Network] {
        screen.send(Message::Go(OpenIn::Here, location.clone()));
        assert_eq!(*screen.app.pane().location(), location);
        assert_eq!(
            screen.app.pane().status,
            zestfiles::app::pane::Status::Ready
        );
    }
}

#[test]
fn the_last_session_comes_back() {
    let mut config = Config { ..plain() };
    config.behaviour.start_in = StartIn::LastSession;
    config.behaviour.confirm_close_tabs = false;
    let mut screen = Screen::with(config.clone(), sample);
    screen.key("ctrl+t");
    screen.go(screen.path("Documents"));
    screen.key("f3");
    screen.go(screen.path("Music"));
    screen.command(Command::CloseWindow);
    assert!(screen.exited);
    let session = zestfiles_core::session::load(&screen.app.env.session_file);
    assert_eq!(session.tabs.len(), 2);
    assert!(session.tabs[1].location.ends_with("Documents"));
    assert!(session.tabs[1].split.as_ref().unwrap().ends_with("Music"));

    let again = Screen::start(config, session, sample, |_| Default::default());
    assert_eq!(again.app.tabs.len(), 2);
    assert_eq!(again.app.active, 1);
    assert_eq!(again.app.tab().panes.len(), 2);
}

#[test]
fn a_fresh_window_ignores_the_session() {
    let mut config = plain();
    config.behaviour.start_in = StartIn::LastSession;
    let session = Session {
        tabs: vec![Default::default(), Default::default()],
        ..Session::default()
    };
    let screen = Screen::start(config, session, sample, |home| zestfiles::app::Start {
        locations: vec![home.join("Music").display().to_string()],
        ..Default::default()
    });
    assert_eq!(screen.app.tabs.len(), 1);
    assert_eq!(here(&screen), "~/Music");
}

#[test]
fn a_file_without_an_application_asks_for_one() {
    use zestfiles::app::dialog::Dialog;
    use zestfiles::app::message::Loaded;
    let mut screen = Screen::new();
    let path = screen.path("alpha.txt");
    screen.send(Message::Loaded(Loaded::NoApplication(vec![path.clone()])));
    match screen.app.dialogs.last() {
        Some(Dialog::OpenWith(dialog)) => {
            assert_eq!(dialog.paths, [path]);
            assert_eq!(dialog.mime, "text/plain");
        }
        other => panic!("{other:?}"),
    }
}
