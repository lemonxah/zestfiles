use super::server::Network;
use crate::support::{PATIENCE, Screen, plain, sample, write};
use iced::{Event, window};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use zestfiles::app::Start;
use zestfiles::app::dialog::Dialog;
use zestfiles::app::effect::Effect;
use zestfiles::app::ids;
use zestfiles::app::message::Message;
use zestfiles_core::config::{Config, FolderSizes, StartIn};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::places::{Bookmark, write_bookmarks};
use zestfiles_core::session::{SavedTab, Session};
use zestfiles_core::tags;

fn files(home: &Path) {
    sample(home);
    write(home.join("nas/film.mkv"), "film");
    write(home.join("nas/songs/one.ogg"), "one");
    write(home.join("nas/songs/two.ogg"), "two");
}

fn restored(network: &Arc<Network>, names: &[&str]) -> Screen {
    let mut config = plain();
    config.behaviour.start_in = StartIn::LastSession;
    let session = |home: &Path| Session {
        tabs: names
            .iter()
            .map(|name| SavedTab {
                location: home.join(name).display().to_string(),
                split: None,
            })
            .collect(),
        ..Session::default()
    };
    Screen::start_on(
        network.clone(),
        config,
        session,
        files,
        |_| {},
        |_| Start::default(),
    )
}

fn on(network: &Arc<Network>, config: Config) -> Screen {
    Screen::start_on(
        network.clone(),
        config,
        |_| Session::default(),
        files,
        |_| {},
        |_| Start::default(),
    )
}

fn later(screen: &mut Screen) {
    for seconds in [0, 2] {
        let then = Instant::now() + Duration::from_secs(seconds);
        screen.interact(Event::Window(window::Event::RedrawRequested(then)));
        screen.settle();
    }
}

fn folder(screen: &Screen) -> String {
    let home = screen.home();
    let folder = screen.app.pane().folder().unwrap();
    folder.strip_prefix(home).unwrap().display().to_string()
}

fn type_path(screen: &mut Screen, text: &str) {
    screen.command(Command::EditLocation);
    screen.key("ctrl+a");
    screen.write(text);
    screen.key("enter");
}

fn waiting(screen: &Screen) -> Vec<String> {
    let mut toasts = screen.toasts();
    toasts.retain(|text| text.starts_with("Waiting for "));
    toasts
}

#[test]
fn the_last_tabs_open_although_a_server_is_silent() {
    let network = Arc::new(Network::default());
    network.silence("nas");
    let mut screen = restored(&network, &["nas/songs", "Documents"]);
    assert_eq!(screen.app.tabs.len(), 2);
    assert_eq!(folder(&screen), "nas/songs");
    assert!(!screen.app.pane().slow);
    later(&mut screen);
    assert!(screen.app.pane().slow && screen.shows("Loading"));
    screen.key("ctrl+tab");
    assert_eq!(screen.names(), ["letter.txt", "notes.md"]);
    screen.key("ctrl+tab");
    screen.click("Home");
    assert!(screen.names().contains(&"alpha.txt".to_string()));

    network.answer();
    screen.wait("the server", |_| network.held() == 0);
    assert_eq!(folder(&screen), "");
    assert_eq!(screen.app.tabs.len(), 2);
}

#[test]
fn a_tab_on_a_server_is_filled_when_the_server_answers() {
    let network = Arc::new(Network::default());
    network.silence("nas");
    let mut screen = restored(&network, &["nas/songs", "nas/gone", "nas/film.mkv"]);
    assert!(screen.names().is_empty());
    network.answer();
    screen.wait("the server", |app| {
        network.held() == 0 && !app.pane().is_empty()
    });
    assert_eq!(screen.names(), ["one.ogg", "two.ogg"]);
    screen.key("ctrl+tab");
    assert_eq!(folder(&screen), "");
    screen.key("ctrl+tab");
    assert_eq!(folder(&screen), "nas");
    assert_eq!(screen.app.pane().history.past(), []);
}

#[test]
fn a_typed_path_on_a_silent_server_can_be_left() {
    let network = Arc::new(Network::default());
    let mut screen = on(&network, plain());
    network.silence("nas");
    type_path(&mut screen, "~/nas/songs");
    assert_eq!(folder(&screen), "");
    assert!(waiting(&screen).is_empty());
    screen.wait("the message", |app| !app.toasts.is_empty());
    let place = screen.path("nas/songs");
    assert_eq!(
        waiting(&screen),
        [format!("Waiting for {}", place.display())]
    );
    screen.later(Duration::from_secs(600));
    assert_eq!(waiting(&screen).len(), 1);
    screen.click("Cancel");
    assert!(waiting(&screen).is_empty());
    network.answer();
    screen.wait("the server", |_| network.held() == 0);
    assert_eq!(folder(&screen), "");

    network.silence("nas");
    type_path(&mut screen, "~/nas/songs");
    screen.wait("the message", |app| !app.toasts.is_empty());
    network.answer();
    screen.wait("the server", |app| app.toasts.is_empty());
    assert_eq!(folder(&screen), "nas/songs");
    assert_eq!(screen.names(), ["one.ogg", "two.ogg"]);

    network.silence("nas");
    type_path(&mut screen, "~/nas");
    screen.wait("the message", |app| !app.toasts.is_empty());
    screen.key("escape");
    screen.key("escape");
    assert!(screen.app.pane().location_edit.is_none());
    assert!(waiting(&screen).is_empty());
    network.answer();
    screen.wait("the server", |_| network.held() == 0);
    assert_eq!(folder(&screen), "nas/songs");
}

#[test]
fn a_folder_of_a_silent_server_shows_that_it_waits_and_can_be_left() {
    let network = Arc::new(Network::default());
    let mut screen = on(&network, plain());
    network.silence("nas");
    screen.open_file("nas");
    later(&mut screen);
    assert!(screen.app.pane().slow && screen.shows("Loading"));
    screen.command(Command::Properties);
    screen.wait("the message", |app| !app.toasts.is_empty());
    assert!(screen.app.dialogs.is_empty());
    screen.command(Command::Back);
    assert!(screen.names().contains(&"nas".to_string()));
    network.answer();
    screen.wait("the server", |app| !app.dialogs.is_empty());
    let Some(Dialog::Properties(properties)) = screen.app.dialogs.last() else {
        panic!("no properties");
    };
    assert_eq!(properties.entries[0].name, "nas");
    assert_eq!(folder(&screen), "");
    assert!(screen.toasts().is_empty());
}

#[test]
fn completing_a_path_on_a_silent_server_does_not_stop_typing() {
    let network = Arc::new(Network::default());
    let mut screen = on(&network, plain());
    network.silence("nas");
    screen.command(Command::EditLocation);
    screen.key("ctrl+a");
    screen.write("~/nas/so");
    let edit = screen.app.pane().location_edit.as_ref().unwrap();
    assert_eq!(edit.text, "~/nas/so");
    assert!(edit.completions.is_empty());
    screen.key("ctrl+a");
    screen.write("~/Doc");
    let edit = screen.app.pane().location_edit.as_ref().unwrap();
    assert_eq!(edit.completions, ["~/Documents/"]);
    network.answer();
    screen.wait("the server", |_| network.held() == 0);
    let edit = screen.app.pane().location_edit.as_ref().unwrap();
    assert_eq!(edit.completions, ["~/Documents/"]);
}

#[test]
fn choosing_a_folder_on_a_silent_server_can_be_left() {
    let network = Arc::new(Network::default());
    let mut screen = on(&network, plain());
    screen.select(&["alpha.txt"]);
    screen.command(Command::CopyTo);
    network.silence("nas");
    let edit = |screen: &mut Screen, text: &str| {
        screen.click_id(ids::dialog());
        screen.key("ctrl+a");
        screen.write(text);
        screen.key("enter");
    };
    edit(&mut screen, "~/nas");
    screen.wait("the message", |app| !app.toasts.is_empty());
    screen.key("escape");
    screen.key("escape");
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.toasts().is_empty());
    network.answer();
    screen.wait("the server", |_| network.held() == 0);

    screen.select(&["alpha.txt"]);
    screen.command(Command::CopyTo);
    let home = screen.home();
    edit(&mut screen, "~/nas/film.mkv");
    let problem = format!("{} is not a folder", home.join("nas/film.mkv").display());
    assert!(screen.shows(&problem));
}

#[test]
fn a_new_folder_in_another_silent_folder_is_named_when_it_answers() {
    let network = Arc::new(Network::default());
    let mut screen = on(&network, plain());
    network.forget_visits();
    screen.command(Command::NewFolder);
    assert_eq!(screen.app.dialogs.len(), 1);
    assert_eq!(network.visits("home"), [""; 0].map(Path::new));
    screen.key("escape");
    std::fs::create_dir(screen.path("nas/New folder")).unwrap();
    screen.select(&["alpha.txt"]);
    screen.command(Command::CopyTo);
    screen.send(Message::Dialog(
        zestfiles::app::dialog::DialogMessage::ChooseFolder(screen.path("nas")),
    ));
    network.silence("nas");
    screen.click_id(ids::dialog_part("folder-new"));
    assert_eq!(screen.app.dialogs.len(), 1);
    network.answer();
    screen.wait("the server", |app| app.dialogs.len() == 2);
    let Some(Dialog::New(new)) = screen.app.dialogs.last() else {
        panic!("no name dialog");
    };
    assert_eq!(new.name, "New folder (2)");
}

#[test]
fn bookmarks_are_shown_while_the_templates_are_on_a_silent_server() {
    let network = Arc::new(Network::default());
    network.remote("nas");
    network.silence("nas");
    let files = |home: &Path| {
        files(home);
        write(home.join("nas/templates/Letter.txt"), "Dear");
        let bookmark = Bookmark::for_path(&home.join("Music"));
        write_bookmarks(&home.join("nas/bookmarks"), &[bookmark]).unwrap();
    };
    let mut screen = Screen::start_on(
        network.clone(),
        plain(),
        |_| Session::default(),
        files,
        |env| {
            env.templates = env.home.join("nas/templates");
            env.bookmarks_file = env.home.join("nas/bookmarks");
        },
        |_| Start::default(),
    );
    assert_eq!(screen.app.sidebar.bookmarks.len(), 1);
    screen.click_at(iced::Point::new(700.0, 600.0), iced::mouse::Button::Right);
    assert!(
        screen
            .app
            .menu
            .as_ref()
            .unwrap()
            .find("Letter.txt")
            .is_none()
    );
    screen.key("escape");
    network.answer();
    screen.wait("the server", |_| network.held() == 0);
    screen.click_at(iced::Point::new(700.0, 600.0), iced::mouse::Button::Right);
    assert!(
        screen
            .app
            .menu
            .as_ref()
            .unwrap()
            .find("Letter.txt")
            .is_some()
    );
}

fn pick(screen: &mut Screen, name: &str) {
    screen.select(&[name]);
    screen.send(Message::Nothing);
}

fn read_nothing(network: &Network, screen: &Screen) -> bool {
    let nas = screen.path("nas");
    network
        .visits("nas")
        .iter()
        .all(|visited| *visited == nas || visited.ends_with("one.ogg"))
}

#[test]
fn counts_tags_and_previews_are_read_on_a_server_only_when_allowed() {
    let network = Arc::new(Network::default());
    network.remote("nas");
    let mut config = plain();
    config.view.remote_thumbnails = false;
    config.view.folder_sizes = FolderSizes::Items;
    config.interface.preview = true;
    let mut screen = on(&network, config);
    let red = tags::Change::Add("red".into());
    let tagged = tags::change(&screen.path("nas/film.mkv"), &red).is_ok();
    assert!(screen.app.pane().counts.contains_key(&screen.path("Music")));
    assert!(!screen.app.pane().counts.contains_key(&screen.path("nas")));
    pick(&mut screen, "nas");
    assert!(screen.shows("Not read in network folders"));
    let place = screen.path("nas");
    screen.go(place);
    assert!(screen.app.pane().counts.is_empty() && screen.app.pane().tags.is_empty());
    pick(&mut screen, "songs");
    assert!(screen.shows("Not read in network folders"));
    assert!(read_nothing(&network, &screen));

    let mut config = screen.app.config.clone();
    config.view.remote_thumbnails = true;
    screen.app.configure(config, false);
    screen.send(Message::Nothing);
    let songs = screen.path("nas/songs");
    assert_eq!(screen.app.pane().counts.get(&songs), Some(&2));
    assert_eq!(!screen.app.pane().tags.is_empty(), tagged);
    pick(&mut screen, "film.mkv");
    pick(&mut screen, "songs");
    assert!(!screen.shows("Not read in network folders"));
    assert!(
        screen.did(|effect| matches!(effect, Effect::Preview(entry, ..) if entry.path == songs))
    );
}

#[test]
fn renaming_on_a_server_knows_the_names_that_are_taken() {
    let network = Arc::new(Network::default());
    network.remote("nas");
    let mut screen = on(&network, plain());
    let place = screen.path("nas/songs");
    screen.send(Message::Go(
        zestfiles::app::message::OpenIn::Here,
        Location::Path(place),
    ));
    write(screen.path("nas/songs/unseen.ogg"), "x");
    screen.select(&["one.ogg", "two.ogg"]);
    screen.command(Command::Rename);
    let Some(Dialog::BulkRename(rename)) = screen.app.dialogs.last() else {
        panic!("no rename dialog");
    };
    let known = rename.known.as_ref().unwrap();
    assert!(known.contains(&screen.path("nas/songs/one.ogg")));
    assert!(screen.is_shown(&ids::dialog()));
}

fn rename(screen: &Screen, path: &str, name: &str) {
    screen.runtime.run(Effect::Rename {
        pane: screen.app.pane().id,
        path: screen.path(path),
        name: name.into(),
    });
}

#[test]
fn renaming_on_a_silent_server_does_not_hold_up_other_places() {
    let network = Arc::new(Network::default());
    network.remote("nas");
    network.remote("other");
    let mut screen = on(&network, plain());
    write(screen.path("other/a.txt"), "x");
    network.silence("nas");
    rename(&screen, "nas/film.mkv", "one.mkv");
    rename(&screen, "nas/one.mkv", "two.mkv");
    rename(&screen, "alpha.txt", "one.txt");
    rename(&screen, "one.txt", "two.txt");
    rename(&screen, "other/a.txt", "b.txt");
    let started = Instant::now();
    while !(screen.path("two.txt").exists() && screen.path("other/b.txt").exists()) {
        assert!(started.elapsed() < PATIENCE, "the renames wait");
        std::thread::yield_now();
    }
    assert!(screen.path("nas/film.mkv").exists());
    network.answer();
    screen.settle();
    assert!(screen.path("nas/two.mkv").exists());
    assert!(!screen.path("nas/one.mkv").exists());
    assert_eq!(screen.toasts(), Vec::<String>::new());
}
