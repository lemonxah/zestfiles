use crate::support::{PATIENCE, Screen, plain, sample, test_env, write};
use iced::keyboard::Modifiers;
use iced::mouse::Button;
use iced::{Point, Size};
use std::path::{Path, PathBuf};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use zestfiles::app::chooser::ChooserMessage;
use zestfiles::app::dialog::{Confirm, Dialog};
use zestfiles::app::effect::{Effect, JobSpec};
use zestfiles::app::ids;
use zestfiles::app::menu::MenuEntry;
use zestfiles::app::message::{DragMessage, DropAction, Message};
use zestfiles::app::{App, Start};
use zestfiles::shell::{self, Shell};
use zestfiles_core::chooser::{Answer, Choice, Filter, Mode, Reply, Request, Rule, load_session};
use zestfiles_core::config::Config;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::places::{path_to_uri, uri_to_path};
use zestfiles_core::session::{SavedTab, Session};

pub fn start(
    config: Config,
    session: Session,
    files: impl FnOnce(&Path),
    request: impl FnOnce(&Path) -> Request,
) -> Screen {
    let mut screen = Screen::start(config, session, files, |home| Start {
        choose: Some(Box::new(request(home))),
        ..Start::default()
    });
    screen.send(Message::Opened(iced::window::Id::unique()));
    screen
}

pub fn with(config: Config, request: impl FnOnce(&Path) -> Request) -> Screen {
    let session = load_session(Path::new("/nowhere/chooser.toml"));
    start(config, session, sample, request)
}

pub fn choosing(request: Request) -> Screen {
    with(plain(), |_| request)
}

pub fn mode(mode: Mode) -> Request {
    Request {
        mode,
        ..Request::default()
    }
}

pub fn saving(name: &str) -> Request {
    Request {
        name: Some(name.into()),
        ..mode(Mode::Save)
    }
}

pub fn types() -> Vec<Filter> {
    let filter = |name: &str, rules: &[Rule]| Filter {
        name: name.into(),
        rules: rules.to_vec(),
    };
    vec![
        filter("Notes", &[Rule::Mime("text/markdown".into())]),
        filter("Text", &[Rule::Glob("*.txt".into())]),
        filter("Everything", &[]),
    ]
}

pub fn answer(screen: &Screen) -> Option<Answer> {
    assert!(screen.exited, "the window is still open");
    screen.app.chooser.as_ref().unwrap().outcome.clone()
}

pub fn chosen(screen: &Screen) -> Vec<PathBuf> {
    answer(screen)
        .expect("a result")
        .uris
        .iter()
        .map(|uri| uri_to_path(uri).unwrap())
        .collect()
}

pub fn typed(screen: &Screen) -> &str {
    &screen.app.chooser.as_ref().unwrap().name
}

pub fn problem(screen: &Screen) -> Option<&str> {
    screen.app.chooser.as_ref().unwrap().problem.as_deref()
}

fn folder(screen: &Screen) -> PathBuf {
    screen.app.pane().folder().unwrap().to_path_buf()
}

fn labels(entries: &[MenuEntry]) -> Vec<String> {
    entries
        .iter()
        .flat_map(|entry| {
            let mut all = vec![entry.label().to_string()];
            if let MenuEntry::Submenu { entries, .. } = entry {
                all.extend(labels(entries));
            }
            all
        })
        .collect()
}

fn pick(screen: &mut Screen, id: &str, index: usize, options: usize) {
    let list = screen.bounds(ids::chooser(id));
    let row = screen.app.style.size * 1.3 + 12.0;
    let right = Point::new(list.x + list.width - 20.0, list.center_y());
    screen.click_at(right, Button::Left);
    let top = list.y - row * options as f32;
    let choice = Point::new(right.x, top + row * (index as f32 + 0.5));
    screen.click_at(choice, Button::Left);
}

fn asks_to_replace(app: &App) -> bool {
    matches!(
        app.dialogs.as_slice(),
        [Dialog::Confirm(Confirm::Overwrite(_))]
    )
}

#[test]
fn a_double_click_enters_folders_and_takes_files() {
    let mut screen = choosing(Request::default());
    screen.open_file("Documents");
    assert!(!screen.exited);
    assert_eq!(folder(&screen), screen.path("Documents"));
    screen.open_file("letter.txt");
    assert_eq!(chosen(&screen), [screen.path("Documents/letter.txt")]);
    assert!(!screen.did(|effect| matches!(effect, Effect::Open(..))));
}

#[test]
fn a_program_is_chosen_and_not_run() {
    use std::os::unix::fs::PermissionsExt;
    let mut screen = choosing(Request::default());
    let program = screen.path("Music/run.sh");
    write(&program, "#!/bin/sh\n");
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    screen.go(screen.path("Music"));
    screen.open_file("run.sh");
    assert_eq!(chosen(&screen), [program]);
    assert!(!screen.did(|effect| matches!(effect, Effect::Execute(..))));
}

#[test]
fn the_button_and_the_keys_accept_the_selection() {
    let accept: [fn(&mut Screen); 4] = [
        |screen| screen.click("Open"),
        |screen| screen.key("enter"),
        |screen| screen.key("ctrl+enter"),
        |screen| {
            screen.menu_on("alpha.txt");
            screen.choose("Open");
        },
    ];
    for accept in accept {
        let mut screen = choosing(Request::default());
        screen.click("Open");
        assert!(!screen.exited, "nothing is selected");
        screen.click_file("alpha.txt");
        accept(&mut screen);
        assert_eq!(chosen(&screen), [screen.path("alpha.txt")]);
    }
}

#[test]
fn the_button_enters_a_selected_folder() {
    let mut screen = choosing(Request::default());
    screen.click_file("Documents");
    screen.click("Open");
    assert!(!screen.exited);
    assert_eq!(folder(&screen), screen.path("Documents"));
}

#[test]
fn only_one_file_unless_more_are_asked_for() {
    for multiple in [false, true] {
        let mut screen = choosing(Request {
            multiple,
            ..Request::default()
        });
        screen.click_file("alpha.txt");
        screen.hold(Modifiers::CTRL);
        screen.click_file("gamma.md");
        screen.hold(Modifiers::empty());
        screen.click("Open");
        let all = [screen.path("alpha.txt"), screen.path("gamma.md")];
        assert_eq!(chosen(&screen), all[usize::from(!multiple)..]);
    }
}

#[test]
fn folders_among_the_files_are_not_dropped_silently() {
    let mut screen = choosing(Request {
        multiple: true,
        ..Request::default()
    });
    screen.key("ctrl+a");
    screen.click("Open");
    assert!(!screen.exited);
    assert_eq!(
        problem(&screen),
        Some("Folders are selected. Select only files")
    );
    screen.click_file("beta.txt");
    assert_eq!(problem(&screen), None);
}

#[test]
fn a_file_that_vanished_is_reported() {
    let mut screen = choosing(Request::default());
    screen.click_file("alpha.txt");
    std::fs::remove_file(screen.path("alpha.txt")).unwrap();
    screen.app.accept_choice();
    let path = screen.path("alpha.txt");
    screen.send(Message::Nothing);
    assert!(!screen.exited);
    assert_eq!(
        problem(&screen),
        Some(format!("{} does not exist", path.display()).as_str())
    );
}

#[test]
fn every_way_out_cancels() {
    let leave: [fn(&mut Screen); 5] = [
        |screen| screen.key("escape"),
        |screen| screen.click("Cancel"),
        |screen| screen.key("ctrl+w"),
        |screen| screen.key("ctrl+q"),
        |screen| screen.send(Message::CloseRequested),
    ];
    for leave in leave {
        for request in [Request::default(), saving("new.txt")] {
            let mut screen = choosing(request);
            screen.click_file("alpha.txt");
            leave(&mut screen);
            assert_eq!(answer(&screen), None);
        }
    }
}

#[test]
fn escape_closes_menus_and_searches_first() {
    let mut screen = choosing(Request::default());
    screen.menu_on_background();
    screen.key("escape");
    assert!(screen.app.menu.is_none());
    screen.key("ctrl+f");
    screen.write("letter");
    screen.wait("the hit", |app| app.pane().len() == 1);
    screen.key("escape");
    assert!(screen.app.pane().search.is_none());
    screen.key("ctrl+l");
    screen.key("escape");
    assert!(screen.app.pane().location_edit.is_none());
    screen.key("f2");
    assert!(!screen.exited);
    screen.key("escape");
    assert_eq!(answer(&screen), None);
}

#[test]
fn a_file_from_a_search_can_be_taken() {
    let mut screen = choosing(Request::default());
    screen.key("ctrl+f");
    screen.write("letter");
    screen.wait("the hit", |app| app.pane().len() == 1);
    screen.open_file("letter.txt");
    assert_eq!(chosen(&screen), [screen.path("Documents/letter.txt")]);
}

#[test]
fn folders_are_chosen_without_files_in_the_way() {
    let mut screen = choosing(mode(Mode::Folder));
    assert_eq!(screen.names(), ["Documents", "Music", "Pictures"]);
    screen.open_file("Documents");
    assert_eq!(screen.names(), [""; 0]);
    assert!(screen.shows("No folders here"));
    screen.click("Choose");
    assert_eq!(chosen(&screen), [screen.path("Documents")]);

    let mut screen = choosing(mode(Mode::Folder));
    screen.click_file("Music");
    screen.click("Choose");
    assert_eq!(chosen(&screen), [screen.path("Music")]);

    let mut screen = choosing(Request {
        multiple: true,
        ..mode(Mode::Folder)
    });
    screen.key("ctrl+a");
    screen.click("Choose");
    assert_eq!(chosen(&screen).len(), 3);
}

#[test]
fn the_stem_of_the_name_is_replaced_by_typing() {
    let mut screen = choosing(saving("report.txt"));
    assert!(screen.has_focus(&ids::chooser("name")));
    screen.write("new");
    assert_eq!(typed(&screen), "new.txt");
    screen.key("enter");
    assert_eq!(chosen(&screen), [screen.path("new.txt")]);
    assert!(!screen.path("new.txt").exists());
}

#[test]
fn tab_leaves_the_name_and_shift_tab_returns() {
    let mut screen = choosing(saving("a.txt"));
    screen.key("tab");
    assert!(!screen.has_focus(&ids::chooser("name")));
    screen.write("doc");
    assert_eq!(screen.selected(), ["Documents"]);
    screen.key("enter");
    assert_eq!(folder(&screen), screen.path("Documents"));
    screen.key("shift+tab");
    assert!(screen.has_focus(&ids::chooser("name")));
    screen.write("b");
    screen.key("enter");
    assert_eq!(chosen(&screen), [screen.path("Documents/b.txt")]);
}

#[test]
fn an_empty_name_cannot_be_saved() {
    let mut screen = choosing(mode(Mode::Save));
    screen.click("Save");
    assert!(!screen.exited);
    screen.key("enter");
    assert_eq!(problem(&screen), Some("Type a name"));
    assert!(screen.has_focus(&ids::chooser("name")));
    screen.write("a");
    assert_eq!(problem(&screen), None);
    screen.click("Save");
    assert_eq!(chosen(&screen), [screen.path("a")]);
}

#[test]
fn an_existing_file_is_replaced_only_after_a_question() {
    let mut screen = choosing(saving("alpha.txt"));
    screen.click("Save");
    assert!(asks_to_replace(&screen.app));
    assert!(screen.shows("Replace “alpha.txt”?"));
    assert!(!screen.exited);
    screen.key("escape");
    assert!(screen.app.dialogs.is_empty());
    assert!(!screen.exited, "escape only closes the question");

    screen.open_file("beta.txt");
    assert!(asks_to_replace(&screen.app));
    screen.click("Replace");
    assert_eq!(chosen(&screen), [screen.path("beta.txt")]);
    let contents = std::fs::read_to_string(screen.path("beta.txt")).unwrap();
    assert_eq!(contents, "beta beta\n");
}

#[test]
fn an_answer_to_an_older_name_is_ignored() {
    let mut screen = choosing(saving("first.txt"));
    screen.hasty = true;
    screen.impatient = true;
    screen.send(Message::Chooser(ChooserMessage::Accept));
    let asked: Vec<u64> = screen
        .performed
        .iter()
        .filter_map(|effect| match effect {
            Effect::CheckChoice(number, _) => Some(*number),
            _ => None,
        })
        .collect();
    let old = *asked.last().expect("a check of the name");
    screen.send(Message::Chooser(ChooserMessage::Name("second.txt".into())));
    let first = screen.path("first.txt");
    screen.send(Message::Chooser(ChooserMessage::Checked(
        old,
        Reply::Ready(vec![first]),
    )));
    assert!(!screen.exited);
    assert!(screen.app.chooser.as_ref().unwrap().outcome.is_none());
    screen.send(Message::Chooser(ChooserMessage::Accept));
    screen.impatient = false;
    screen.settle();
    assert_eq!(chosen(&screen), [screen.path("second.txt")]);
}

#[test]
fn a_clicked_file_gives_its_name() {
    let mut screen = choosing(saving("mine.txt"));
    screen.click_file("gamma.md");
    assert_eq!(typed(&screen), "gamma.md");
    screen.click_file("Documents");
    assert_eq!(typed(&screen), "gamma.md");
    screen.click("Save");
    assert!(asks_to_replace(&screen.app));
}

#[test]
fn moving_an_old_file_away_keeps_the_typed_name() {
    let mut screen = choosing(saving("alpha.txt"));
    screen.click_file("alpha.txt");
    screen.key("f2");
    screen.write("old");
    screen.key("enter");
    assert_eq!(screen.selected(), ["old.txt"]);
    assert_eq!(typed(&screen), "alpha.txt");
    screen.click("Save");
    assert_eq!(chosen(&screen), [screen.path("alpha.txt")]);
}

#[test]
fn a_typed_path_leads_to_its_folder() {
    let mut screen = choosing(saving("page.html"));
    for letter in ["ctrl+a", "backspace"] {
        screen.key(letter);
    }
    screen.write("Music");
    screen.key("enter");
    assert_eq!(
        problem(&screen),
        Some("“Music” is a folder. Choose another name")
    );
    screen.write("/");
    screen.key("enter");
    assert_eq!(folder(&screen), screen.path("Music"));
    assert_eq!(typed(&screen), "page.html");
    assert_eq!(problem(&screen), None);
    screen.key("enter");
    assert_eq!(chosen(&screen), [screen.path("Music/page.html")]);
}

#[test]
fn names_that_are_not_text_survive() {
    use std::os::unix::ffi::OsStrExt;
    let odd = std::ffi::OsStr::from_bytes(b"\xffab.txt");
    let mut screen = with(plain(), |home| {
        write(home.join("Music").join(odd), "");
        Request {
            name: Some(odd.into()),
            ..mode(Mode::Save)
        }
    });
    screen.key("enter");
    assert_eq!(chosen(&screen), [screen.home().join(odd)]);

    let mut screen = with(plain(), |home| {
        write(home.join("Music").join(odd), "");
        Request {
            folder: Some(home.join("Music")),
            ..mode(Mode::Save)
        }
    });
    screen.click_file("\u{fffd}ab.txt");
    screen.click("Save");
    screen.click("Replace");
    assert_eq!(chosen(&screen), [screen.path("Music").join(odd)]);
}

#[test]
fn a_hit_in_another_folder_is_replaced_there() {
    let mut screen = choosing(saving("a.txt"));
    screen.click_file("alpha.txt");
    screen.key("ctrl+f");
    screen.write("letter");
    screen.wait("the hit", |app| app.pane().len() == 1);
    screen.click_file("letter.txt");
    assert_eq!(typed(&screen), "Documents/letter.txt");
    screen.click("Save");
    screen.click("Replace");
    assert_eq!(chosen(&screen), [screen.path("Documents/letter.txt")]);
}

#[test]
fn several_files_are_saved_under_free_names() {
    let mut screen = choosing(Request {
        files: vec!["alpha.txt".into(), "b.txt".into(), "b.txt".into()],
        ..mode(Mode::SaveFiles)
    });
    assert_eq!(screen.names(), ["Documents", "Music", "Pictures"]);
    assert!(screen.shows_part("alpha.txt, b.txt, b.txt"));
    screen.click("Save");
    assert_eq!(
        chosen(&screen),
        ["alpha (2).txt", "b.txt", "b (2).txt"].map(|name| screen.path(name))
    );
}

#[test]
fn files_that_do_not_match_the_filter_are_hidden() {
    let mut screen = choosing(Request {
        filters: types(),
        current: 1,
        ..Request::default()
    });
    assert_eq!(
        screen.names(),
        ["Documents", "Music", "Pictures", "alpha.txt", "beta.txt"]
    );
    pick(&mut screen, "filter", 0, 3);
    assert_eq!(
        screen.names(),
        ["Documents", "Music", "Pictures", "gamma.md"]
    );
    screen.go(screen.path("Documents"));
    assert_eq!(screen.names(), ["notes.md"]);
    screen.open_file("notes.md");
    assert_eq!(answer(&screen).unwrap().filter, Some(1));
}

#[test]
fn a_filter_that_leaves_nothing_is_explained() {
    let mut screen = choosing(Request {
        filters: types(),
        ..Request::default()
    });
    write(screen.path("Music/song.ogg"), "");
    screen.go(screen.path("Music"));
    assert_eq!(screen.names(), [""; 0]);
    assert!(screen.shows("No files of this type here"));
    screen.go(screen.path("Pictures"));
    assert!(screen.shows("This folder is empty"));
}

#[test]
fn a_hidden_selection_is_not_chosen() {
    let mut screen = choosing(Request {
        filters: types(),
        current: 2,
        ..Request::default()
    });
    screen.click_file("alpha.txt");
    screen.send(Message::Chooser(ChooserMessage::Filter(0)));
    assert!(screen.selected().is_empty());
    screen.click("Open");
    assert!(!screen.exited);
}

#[test]
fn choices_are_returned() {
    let mut screen = choosing(Request {
        choices: vec![
            Choice {
                id: "encoding".into(),
                label: "Encoding".into(),
                options: vec![
                    ("u8".into(), "Unicode".into()),
                    ("l1".into(), "Latin".into()),
                    ("jp".into(), "Japanese".into()),
                ],
                value: "l1".into(),
            },
            Choice {
                id: "again".into(),
                label: "Again".into(),
                options: Vec::new(),
                value: "true".into(),
            },
            Choice {
                id: "never".into(),
                label: "Never".into(),
                ..Choice::default()
            },
        ],
        ..Request::default()
    });
    pick(&mut screen, "choice:encoding", 2, 3);
    screen.click_id(ids::chooser("choice:again"));
    screen.click_id(ids::chooser("choice:never"));
    screen.open_file("alpha.txt");
    let pairs = [("encoding", "jp"), ("again", "false"), ("never", "true")];
    assert_eq!(
        answer(&screen).unwrap(),
        Answer {
            uris: vec![path_to_uri(&screen.path("alpha.txt"))],
            choices: pairs
                .iter()
                .map(|(id, value)| (id.to_string(), value.to_string()))
                .collect(),
            filter: None,
        }
    );
}

#[test]
fn escape_closes_an_open_list_and_not_the_window() {
    let mut screen = choosing(Request {
        filters: types(),
        ..Request::default()
    });
    screen.click_id(ids::chooser("filter"));
    screen.key("escape");
    assert!(!screen.exited);
    screen.key("escape");
    assert_eq!(answer(&screen), None);
}

#[test]
fn a_new_folder_can_be_made_and_used() {
    let mut screen = choosing(saving("a.txt"));
    screen.click_id(ids::tool(Command::NewFolder));
    screen.write("Fresh");
    screen.key("enter");
    assert!(screen.path("Fresh").is_dir());
    assert_eq!(typed(&screen), "a.txt");
    screen.open_file("Fresh");
    screen.click("Save");
    assert_eq!(chosen(&screen), [screen.path("Fresh/a.txt")]);
}

#[test]
fn the_window_has_no_tabs_and_no_second_pane() {
    let mut config = plain();
    config.interface.always_show_tabs = true;
    let mut screen = with(config, |_| Request::default());
    assert!(!screen.app.shows_tabs());
    for key in ["ctrl+t", "f3", "ctrl+n", "ctrl+shift+t", "ctrl+,", "f1"] {
        screen.key(key);
        assert_eq!(screen.app.tabs.len(), 1, "{key}");
        assert_eq!(screen.app.tab().panes.len(), 1, "{key}");
        assert!(screen.app.dialogs.is_empty(), "{key}");
    }
    assert!(!screen.did(|effect| matches!(effect, Effect::NewWindow(_))));
    let point = screen.file_point("Documents");
    screen.click_at(point, Button::Middle);
    assert_eq!(screen.app.tabs.len(), 1);
    assert_eq!(folder(&screen), screen.path("Documents"));
    assert!(!screen.is_shown(&ids::tool(Command::SplitView)));
    assert!(!screen.shows("Trash"));
}

#[test]
fn menus_have_only_what_works() {
    let gone = [
        "Open in new tab",
        "Open in new window",
        "Open in other pane",
        "New tab",
        "New window",
        "Reopen closed tab",
        "Split view",
        "Preferences",
        "Keyboard shortcuts",
        "Use as default view",
        "Copy to other pane",
        "Move to other pane",
        "Remove from sidebar",
        "Select all",
        "By pattern…",
    ];
    let mut screen = choosing(saving("a.txt"));
    let mut menus = Vec::new();
    screen.menu_on("Documents");
    menus.push(screen.app.menu.take().unwrap());
    screen.menu_on_background();
    menus.push(screen.app.menu.take().unwrap());
    screen.click_id(ids::main_menu());
    menus.push(screen.app.menu.take().unwrap());
    screen.right_click("Recent");
    menus.extend(screen.app.menu.take());
    for menu in &menus {
        let labels = labels(&menu.entries);
        for label in gone {
            assert!(!labels.iter().any(|known| known == label), "{label}");
        }
        assert!(!matches!(menu.entries.first(), Some(MenuEntry::Separator)));
        for pair in menu.entries.windows(2) {
            assert!(!matches!(
                pair,
                [MenuEntry::Separator, MenuEntry::Separator]
            ));
        }
    }
    let kept = labels(&menus[0].entries);
    for label in ["Open", "Rename…", "Copy", "Move to trash", "Properties"] {
        assert!(kept.iter().any(|known| known == label), "{label}");
    }
    let mut screen = choosing(Request {
        multiple: true,
        ..Request::default()
    });
    screen.menu_on_background();
    screen.choose("Select all");
    assert_eq!(screen.selected().len(), 6);
}

#[test]
fn nothing_of_the_normal_window_changes() {
    let mut screen = choosing(Request::default());
    let state = screen.folder.path().join("state");
    screen.key("ctrl+h");
    assert!(screen.names().contains(&".hidden".to_string()));
    screen.key("ctrl+1");
    screen.key("ctrl+3");
    screen.resize(700.0, 500.0);
    screen.open_file("Documents");
    screen.open_file("letter.txt");
    assert!(answer(&screen).is_some());
    assert!(!state.join("session.toml").exists());
    assert!(!screen.app.env.config_file.exists());
    let session = load_session(&state.join("chooser.toml"));
    assert_eq!((session.width, session.height), (700.0, 500.0));
    assert_eq!(session.tabs.len(), 1);
    assert_eq!(
        session.tabs[0].location,
        Location::Path(screen.path("Documents")).to_text()
    );
}

#[test]
fn a_cancelled_window_keeps_its_size_and_not_its_folder() {
    let mut screen = choosing(Request::default());
    screen.resize(800.0, 500.0);
    screen.open_file("Documents");
    screen.key("escape");
    let session = load_session(&screen.folder.path().join("state/chooser.toml"));
    assert_eq!((session.width, session.height), (800.0, 500.0));
    assert!(session.tabs.is_empty());
}

#[test]
fn it_starts_where_it_should() {
    let at = |request: fn(&Path) -> Request| {
        let mut session = Session::default();
        let mut home = PathBuf::new();
        let folder = tempfile::tempdir().unwrap();
        session.tabs = vec![SavedTab {
            location: folder.path().display().to_string(),
            split: None,
        }];
        let screen = start(plain(), session, sample, |path| {
            home = path.to_path_buf();
            request(path)
        });
        let shown = screen.app.pane().folder().unwrap();
        if shown == folder.path() {
            return ("last".to_string(), screen.selected());
        }
        let shown = shown.strip_prefix(&home).unwrap().display().to_string();
        (shown, screen.selected())
    };
    assert_eq!(at(|_| Request::default()).0, "last");
    let given = at(|home| Request {
        folder: Some(home.join("Music")),
        ..Request::default()
    });
    assert_eq!(given.0, "Music");
    let missing = at(|home| Request {
        folder: Some(home.join("gone")),
        ..Request::default()
    });
    assert_eq!(missing.0, "last");
    let existing = at(|home| Request {
        file: Some(home.join("Documents/notes.md")),
        folder: Some(home.join("Music")),
        ..mode(Mode::Save)
    });
    assert_eq!(existing, ("Documents".into(), vec!["notes.md".into()]));
    let new = at(|home| Request {
        file: Some(home.join("Documents/new.md")),
        folder: Some(home.join("Music")),
        ..mode(Mode::Save)
    });
    assert_eq!(new, ("Documents".into(), Vec::new()));
}

#[test]
fn the_first_window_starts_in_the_home_folder() {
    let screen = choosing(Request::default());
    assert_eq!(folder(&screen), screen.home());
    assert!(screen.toasts().is_empty());
}

#[test]
fn a_given_name_beats_the_name_of_the_file() {
    let mut screen = with(plain(), |home| Request {
        file: Some(home.join("alpha.txt")),
        ..saving("other.txt")
    });
    assert_eq!(screen.selected(), ["alpha.txt"]);
    assert_eq!(typed(&screen), "other.txt");
    screen.key("enter");
    assert_eq!(chosen(&screen), [screen.path("other.txt")]);
}

#[test]
fn a_click_gives_the_name_of_a_file_that_was_selected() {
    let mut screen = with(plain(), |home| Request {
        file: Some(home.join("alpha.txt")),
        ..saving("other.txt")
    });
    screen.click_file("alpha.txt");
    assert_eq!(typed(&screen), "alpha.txt");
    screen.click_id(ids::chooser("name"));
    screen.key("ctrl+a");
    screen.write("mine.txt");
    assert_eq!(typed(&screen), "mine.txt");
    screen.open_file("alpha.txt");
    assert!(asks_to_replace(&screen.app));
    screen.click("Replace");
    assert_eq!(chosen(&screen), [screen.path("alpha.txt")]);
}

#[test]
fn the_result_leaves_the_window() {
    let folder = tempfile::tempdir().unwrap();
    let env = test_env(folder.path());
    let home = env.home.clone();
    sample(&home);
    let start = Start {
        choose: Some(Box::new(saving("new.txt"))),
        ..Start::default()
    };
    let env = start.env(env);
    let session = start.session(&env);
    let (mut shell, mut messages) = Shell::new(env, plain(), session, start);
    let _ = shell.update(Message::Chooser(ChooserMessage::Accept));
    let started = Instant::now();
    while shell.answer().is_none() {
        assert!(started.elapsed() < PATIENCE);
        while let Ok(message) = messages.try_recv() {
            let _ = shell.update(message);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(
        shell.answer().unwrap().uris,
        [path_to_uri(&home.join("new.txt"))]
    );
    assert!(folder.path().join("state/chooser.toml").exists());
}

#[test]
fn an_address_of_a_file_is_taken() {
    let mut screen = choosing(Request::default());
    screen.key("ctrl+l");
    screen.write("Documents/letter.txt");
    screen.key("enter");
    assert_eq!(chosen(&screen), [screen.path("Documents/letter.txt")]);

    let mut screen = choosing(saving("a.txt"));
    screen.key("ctrl+l");
    screen.write("Documents/letter.txt");
    screen.key("enter");
    assert!(!screen.exited);
    assert_eq!(folder(&screen), screen.path("Documents"));
    assert_eq!(typed(&screen), "letter.txt");
}

#[test]
fn one_click_enters_folders_and_two_take_files() {
    let mut config = plain();
    config.behaviour.single_click = true;
    let mut screen = with(config, |_| Request::default());
    screen.click_file("alpha.txt");
    assert!(!screen.exited);
    assert_eq!(screen.selected(), ["alpha.txt"]);
    screen.press(Button::Left);
    assert_eq!(chosen(&screen), [screen.path("alpha.txt")]);
}

#[test]
fn a_hasty_double_click_on_a_folder_takes_nothing_from_it() {
    let mut config = plain();
    config.behaviour.single_click = true;
    let mut screen = with(config, |_| Request::default());
    screen.open_file("Documents");
    assert_eq!(folder(&screen), screen.path("Documents"));
    assert!(!screen.exited);
}

#[test]
fn dropped_files_are_shown_and_not_copied() {
    let mut screen = choosing(Request {
        multiple: true,
        ..Request::default()
    });
    let paths = vec![
        screen.path("Documents/letter.txt"),
        screen.path("Documents/notes.md"),
    ];
    let point = screen.empty_point();
    screen.send(Message::Drag(DragMessage::Motion(point)));
    screen.send(Message::Drag(DragMessage::Drop {
        point,
        paths,
        action: DropAction::Copy,
    }));
    assert_eq!(folder(&screen), screen.path("Documents"));
    assert_eq!(screen.selected(), ["letter.txt", "notes.md"]);
    assert!(!screen.did(|effect| matches!(effect, Effect::Job { .. })));
    assert!(!screen.path("letter.txt").exists());
}

#[test]
fn servers_are_not_remembered() {
    let mut screen = choosing(Request::default());
    screen.send(Message::Command(Command::ConnectServer));
    assert!(screen.shows("Connect to a server"));
    assert!(!screen.shows("Remember this server"));
}

#[test]
fn running_tasks_are_asked_about() {
    let mut screen = choosing(Request::default());
    screen.click_file("alpha.txt");
    write(screen.path("Music/alpha.txt"), "other");
    screen.app.start_job(JobSpec::Transfer {
        action: DropAction::Copy,
        sources: vec![screen.path("alpha.txt")],
        folder: screen.path("Music"),
    });
    screen.send(Message::Nothing);
    screen.app.dialogs.clear();
    screen.click("Open");
    assert!(!screen.exited);
    assert!(screen.shows("Close the window?"));
    screen.click("Stop and close");
    assert_eq!(chosen(&screen), [screen.path("alpha.txt")]);
}

#[test]
fn a_question_that_was_left_does_not_keep_the_result() {
    let mut screen = choosing(Request::default());
    screen.click_file("alpha.txt");
    write(screen.path("Music/alpha.txt"), "other");
    screen.app.start_job(JobSpec::Transfer {
        action: DropAction::Copy,
        sources: vec![screen.path("alpha.txt")],
        folder: screen.path("Music"),
    });
    screen.send(Message::Nothing);
    screen.app.dialogs.clear();
    screen.click("Open");
    screen.key("escape");
    screen.send(Message::CloseRequested);
    screen.click("Stop and close");
    assert_eq!(answer(&screen), None);
}

#[test]
fn the_window_ends_with_its_input() {
    let (sender, messages) = channel();
    let sender = std::sync::Mutex::new(sender);
    shell::wait_for_end(
        std::io::Cursor::new(b"anything".to_vec()),
        std::sync::Arc::new(move |message| {
            let _ = sender.lock().unwrap().send(message);
        }),
    );
    let message = messages.recv_timeout(Duration::from_secs(20)).unwrap();
    let mut screen = choosing(saving("a.txt"));
    screen.send(message);
    assert_eq!(answer(&screen), None);
}

#[test]
fn the_title_and_the_label_come_from_the_program() {
    let mut screen = choosing(Request {
        title: "Attach a picture".into(),
        accept: "Attach".into(),
        ..Request::default()
    });
    assert_eq!(screen.app.title(), "Attach a picture");
    assert!(screen.shows("Attach a picture"));
    screen.click_file("alpha.txt");
    screen.click("Attach");
    assert_eq!(chosen(&screen), [screen.path("alpha.txt")]);
}

#[test]
fn the_bar_fits_into_small_windows_and_large_letters() {
    let long = "A rather long text that has no room anywhere in a small window ".repeat(3);
    for font in [11.0, 24.0] {
        for size in [Size::new(420.0, 300.0), Size::new(960.0, 640.0)] {
            let mut config = plain();
            config.appearance.font_size = font;
            let mut screen = with(config, |_| Request {
                title: long.clone(),
                accept: long.clone(),
                filters: vec![Filter {
                    name: long.clone(),
                    rules: Vec::new(),
                }],
                choices: (0..12)
                    .map(|number| Choice {
                        id: number.to_string(),
                        label: long.clone(),
                        options: vec![("a".into(), long.clone()); number % 2],
                        ..Choice::default()
                    })
                    .collect(),
                ..saving("a.txt")
            });
            screen.resize(size.width, size.height);
            let name = screen.bounds(ids::chooser("name"));
            let filter = screen.bounds(ids::chooser("filter"));
            let cancel = screen.bounds(ids::chooser("cancel"));
            let accept = screen.bounds(ids::chooser("accept"));
            let list = screen.bounds(ids::files(screen.app.pane().id));
            for part in [name, filter, cancel, accept] {
                assert!(part.width > font * 2.0, "{part:?}");
                assert!(part.height >= font * 1.3 + 10.0, "{part:?}");
                assert!(part.x + part.width <= size.width, "{part:?}");
                assert!(part.y + part.height <= size.height, "{part:?}");
            }
            assert!(filter.x + filter.width <= cancel.x);
            assert!(cancel.x + cancel.width <= accept.x);
            assert!(list.height > 60.0, "{list:?}");
            let one = filter.center();
            assert!(!accept.contains(Point::new(one.x, one.y)));
        }
    }
}
