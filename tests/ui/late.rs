use crate::drives::server::Network;
use crate::paste::holds;
use crate::support::{Screen, plain, sample, write};
use crate::tree::{details, nested, toggle};
use iced::mouse::Button;
use iced::widget::Id;
use iced::{Point, Vector};
use iced_test::selector::Candidate;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zestfiles::app::chooser::ChooserMessage;
use zestfiles::app::dialog::{Confirm, Dialog};
use zestfiles::app::effect::{Effect, JobSpec};
use zestfiles::app::finder::FinderMessage;
use zestfiles::app::message::{
    DropAction, DropZone, Listing, Loaded, Message, OpenIn, PaneMessage, SidebarItem,
    SidebarMessage, TabMessage,
};
use zestfiles::app::outside::System;
use zestfiles::app::{Start, Thumb, ids};
use zestfiles_core::actions::Action;
use zestfiles_core::chooser::Mode;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::search::{Hit, Query, SavedSearch, Scope};
use zestfiles_core::session::Session;
use zestfiles_core::undo::Change;

fn here(screen: &Screen) -> PathBuf {
    screen.app.pane().folder().unwrap().to_path_buf()
}

fn slow_start(network: &Arc<Network>, places: &[&str]) -> Screen {
    network.remote("Documents");
    network.silence("Documents");
    Screen::start_on(
        network.clone(),
        plain(),
        |_| Session::default(),
        sample,
        |_| {},
        |home| Start {
            locations: places
                .iter()
                .map(|name| home.join(name).display().to_string())
                .collect(),
            ..Start::default()
        },
    )
}

fn tab(screen: &mut Screen, folder: &str) {
    let place = Location::Path(screen.path(folder));
    screen.send(Message::Go(OpenIn::NewTab, place));
}

fn search(screen: &mut Screen, text: &str) {
    let id = screen.app.pane().id;
    screen.command(Command::Search);
    screen.send(Message::Pane(
        id,
        PaneMessage::SearchEdited(Box::new(Query {
            text: text.into(),
            ..Query::default()
        })),
    ));
}

#[test]
fn files_are_pasted_where_it_was_asked() {
    let mut screen = Screen::new();
    holds(&screen, &["alpha.txt"], true);
    screen.go(screen.path("Documents"));
    screen.hold_back(|effect| matches!(effect, Effect::ReadClipboard { .. }));
    screen.command(Command::Paste);
    screen.go(screen.path("Music"));
    screen.let_go();
    assert!(screen.path("Documents/alpha.txt").exists());
    assert!(!screen.path("Music/alpha.txt").exists());
}

#[test]
fn a_menu_works_on_the_files_it_was_opened_for() {
    let mut screen = Screen::new();
    screen.menu_on("alpha.txt");
    let pane = screen.app.pane().id;
    screen.app.pane_mut().select_after = vec![screen.path("beta.txt")];
    screen.app.load(pane);
    screen.pump();
    screen.settle();
    if screen.app.menu.is_some() {
        screen.choose("Move to trash");
    }
    assert!(screen.path("beta.txt").exists());
}

#[test]
fn a_menu_closes_when_one_of_its_files_vanishes() {
    let mut screen = Screen::new();
    let pane = screen.app.pane().id;
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.menu_on("beta.txt");
    assert_eq!(screen.app.pane().every_selected().len(), 2);
    std::fs::remove_file(screen.path("alpha.txt")).unwrap();
    screen.app.load(pane);
    screen.pump();
    screen.settle();
    assert_eq!(
        screen.app.pane().every_selected(),
        [screen.path("beta.txt")]
    );
    assert!(screen.app.menu.is_none());
}

#[test]
fn a_menu_closes_when_the_other_pane_becomes_active() {
    let mut screen = Screen::new();
    screen.command(Command::SplitView);
    let other = screen.app.tab().panes[0].id;
    screen.menu_on_background();
    screen.send(Message::Pane(other, PaneMessage::Focus));
    assert_eq!(screen.app.pane().id, other);
    assert!(screen.app.menu.is_none());
}

#[test]
fn a_finished_task_does_not_change_the_files_of_an_open_menu() {
    let mut screen = Screen::new();
    let source = screen.path("Documents/letter.txt");
    screen.app.start_job(JobSpec::Transfer {
        action: zestfiles::app::message::DropAction::Copy,
        sources: vec![source],
        folder: screen.home(),
    });
    screen.hold_back(|effect| matches!(effect, Effect::Job { .. } | Effect::List { .. }));
    screen.settle();
    screen.pump();
    screen.menu_on("alpha.txt");
    screen.let_go();
    assert!(screen.path("letter.txt").exists());
    if screen.app.menu.is_some() {
        screen.choose("Move to trash");
    }
    assert!(screen.path("letter.txt").exists());
}

#[test]
fn trash_files_are_deleted_with_their_records() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.command(Command::Trash);
    screen.send(Message::Go(OpenIn::Here, Location::Trash));
    screen.command(Command::SelectAll);
    screen.command(Command::Delete);
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Confirm(Confirm::Erase(_)))
    ));
    tab(&mut screen, "");
    screen.key("enter");
    let trash = screen.folder.path().join("trash");
    let left = |part: &str| std::fs::read_dir(trash.join(part)).map_or(0, Iterator::count);
    assert_eq!((left("files"), left("info")), (0, 0));
}

#[test]
fn an_own_action_of_an_open_menu_is_not_mistaken_for_another() {
    let action = |name: &str| Action {
        name: name.into(),
        command: format!("{name} %f"),
        ..Action::default()
    };
    let mut config = plain();
    config.actions = vec![action("first"), action("second")];
    let mut screen = Screen::with(config, sample);
    screen.menu_on("alpha.txt");
    let mut changed = screen.app.config.clone();
    changed.actions.remove(0);
    changed.actions.push(action("third"));
    screen.send(Message::Loaded(Loaded::Config(Ok((
        Box::new(changed),
        Vec::new(),
    )))));
    if screen.app.menu.is_some() {
        screen.choose("second");
    }
    assert!(!screen.did(|effect| {
        matches!(effect, Effect::RunAction { action, .. } if action.name != "second")
    }));
}

#[test]
fn a_menu_of_a_tab_works_on_that_tab() {
    let network = Arc::new(Network::default());
    let mut screen = slow_start(&network, &["Documents/gone", "Music", "Pictures"]);
    assert_eq!(places(&screen).len(), 3);
    screen.send(Message::Tab(TabMessage::Select(2)));
    screen.send(Message::Tab(TabMessage::Menu(1, Point::new(300.0, 60.0))));
    network.answer();
    screen.settle();
    assert_eq!(places(&screen).len(), 2);
    if screen.app.menu.is_some() {
        screen.choose("Close tab");
    }
    assert!(places(&screen).contains(&screen.path("Pictures")));
}

#[test]
fn a_menu_closes_when_its_pane_goes_elsewhere() {
    let mut screen = Screen::new();
    holds(&screen, &["alpha.txt"], true);
    screen.menu_on_background();
    let arrived = Loaded::Arrived(OpenIn::Here, Ok(Location::Path(screen.path("Music"))));
    screen.send(Message::Loaded(arrived));
    if screen.app.menu.is_some() {
        screen.choose("Paste");
    }
    assert!(!screen.path("Music/alpha.txt").exists());
}

#[test]
fn going_back_without_a_way_does_not_stop_the_start() {
    for command in [Command::Back, Command::Forward] {
        let network = Arc::new(Network::default());
        let mut screen = slow_start(&network, &["Documents"]);
        screen.command(command);
        network.answer();
        screen.settle();
        assert_eq!(screen.names(), ["letter.txt", "notes.md"], "{command:?}");
    }
}

#[test]
fn a_tab_that_waits_for_its_place_is_not_read_before() {
    let network = Arc::new(Network::default());
    let mut screen = slow_start(&network, &["Documents"]);
    let generation = screen.app.pane().generation;
    screen.app.load(screen.app.pane().id);
    screen.pump();
    assert_eq!(screen.app.pane().generation, generation);
    network.answer();
    screen.settle();
    assert_eq!(screen.names(), ["letter.txt", "notes.md"]);
}

#[test]
fn a_late_listing_does_not_replace_a_newer_selection() {
    let mut screen = Screen::new();
    holds(&screen, &["Documents/letter.txt"], false);
    screen.hold_back(|effect| matches!(effect, Effect::List { .. }));
    screen.command(Command::Paste);
    assert!(screen.path("letter.txt").exists());
    assert!(!screen.held.is_empty());
    screen.click_file("beta.txt");
    screen.let_go();
    assert!(screen.names().contains(&"letter.txt".to_string()));
    assert_eq!(screen.selected(), ["beta.txt"]);
}

#[test]
fn the_end_of_a_long_task_does_not_replace_a_newer_selection() {
    for touched in [false, true] {
        let mut screen = Screen::new();
        for name in ["Documents/letter.txt", "Documents/notes.md"] {
            holds(&screen, &[name], false);
            screen.hold_back(|effect| matches!(effect, Effect::Job { .. }));
            screen.command(Command::Paste);
        }
        assert_eq!(screen.held.len(), 2);
        if touched {
            screen.click_file("beta.txt");
        }
        screen.let_go();
        assert!(screen.path("letter.txt").exists() && screen.path("notes.md").exists());
        let selected = screen.selected();
        if touched {
            assert_eq!(selected, ["beta.txt"]);
        } else {
            let copies = ["letter.txt", "notes.md"].map(String::from);
            assert!(!selected.is_empty());
            assert!(selected.iter().all(|name| copies.contains(name)));
        }
    }
}

#[test]
fn a_late_answer_of_a_bulk_rename_does_not_replace_a_newer_selection() {
    for touched in [false, true] {
        let mut screen = Screen::new();
        let names = ["alpha.txt", "gamma.md"];
        screen.select(&names);
        let changes = names.map(|name| {
            let (from, to) = (screen.path(name), screen.path(&format!("new {name}")));
            std::fs::rename(&from, &to).unwrap();
            Change::Moved { from, to }
        });
        if touched {
            screen.click_file("beta.txt");
        }
        screen.send(Message::Loaded(Loaded::BulkRenamed(Ok(changes.to_vec()))));
        let mut selected = screen.selected();
        selected.sort();
        if touched {
            assert_eq!(selected, ["beta.txt"]);
        } else {
            assert_eq!(selected, ["new alpha.txt", "new gamma.md"]);
        }
    }
}

#[test]
fn a_reload_keeps_the_place_and_the_selection_of_the_other_pane() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        for number in 0..300 {
            write(home.join(format!("many/file {number}.txt")), "");
        }
    });
    let many = screen.path("many");
    screen.go(many.clone());
    screen.command(Command::SelectAll);
    screen.command(Command::SplitView);
    assert_eq!(here(&screen), many);
    let id = screen.app.pane().id;
    let viewport = screen.app.pane().viewport;
    let offset = 200.0;
    screen.send(Message::Pane(
        id,
        PaneMessage::Scrolled { offset, viewport },
    ));
    screen.command(Command::Reload);
    assert!((screen.app.pane().offset - offset).abs() < 1.0);
    assert!(screen.selected().is_empty());
    holds(&screen, &["alpha.txt"], false);
    screen.command(Command::Paste);
    assert_eq!(screen.selected(), ["alpha.txt"]);
    let other = screen.app.tab().other().expect("the other pane");
    assert_eq!(other.len(), 301);
    assert_eq!(other.every_selected().len(), 300);
}

#[test]
fn a_renamed_file_that_replaces_another_is_listed_once() {
    let mut screen = Screen::with(details(), nested);
    toggle(&mut screen, "one");
    let (from, to) = (screen.path("one/a.txt"), screen.path("one/z.txt"));
    std::fs::rename(&from, &to).unwrap();
    screen.hold_back(|effect| matches!(effect, Effect::Branch { .. }));
    let moved = Change::Moved { from, to };
    screen.send(Message::Loaded(Loaded::BulkRenamed(Ok(vec![moved]))));
    assert!(!screen.held.is_empty());
    let names = screen.names();
    assert_eq!(names.iter().filter(|name| *name == "z.txt").count(), 1);
    assert!(!names.contains(&"a.txt".to_string()));
}

#[test]
fn a_menu_closes_when_the_window_gets_another_size() {
    let mut screen = Screen::new();
    screen.menu_on("alpha.txt");
    assert!(screen.app.menu.is_some());
    let size = screen.window();
    screen.resize(size.width - 300.0, size.height - 200.0);
    assert!(screen.app.menu.is_none());
}

#[test]
fn escape_forgets_cut_files_but_no_copied_ones() {
    for cut in [false, true] {
        let mut screen = Screen::new();
        screen.select(&["alpha.txt"]);
        screen.command(if cut { Command::Cut } else { Command::Copy });
        assert!(screen.app.clipboard.is_some());
        screen.key("escape");
        assert!(screen.selected().is_empty() && screen.app.clipboard.is_some());
        screen.key("escape");
        assert_eq!(screen.app.clipboard.is_none(), cut);
        assert_eq!(screen.app.env.clipboard.lock().unwrap().is_none(), cut);
    }
}

#[test]
fn old_and_unwanted_answers_about_levels_are_dropped() {
    let mut screen = Screen::with(details(), nested);
    toggle(&mut screen, "one");
    let names = screen.names();
    let (id, generation) = (screen.app.pane().id, screen.app.pane().generation);
    let file = zestfiles_core::entry::read(screen.path("two/b.txt")).unwrap();
    let mut answer = |generation, folder: &str| {
        let folder = screen.path(folder);
        let result = Ok(vec![file.clone()]);
        screen.send(Message::Pane(
            id,
            PaneMessage::Branched {
                generation,
                folder,
                result,
            },
        ));
        screen.app.pane().find(&file.path).is_some()
    };
    assert!(!answer(generation - 1, "one"));
    assert!(!answer(generation, "two"));
    screen.hold_back(|effect| matches!(effect, Effect::Branch { .. }));
    toggle(&mut screen, "two");
    assert_eq!(screen.names(), names);
    screen.let_go();
    assert!(screen.names().len() > names.len());
    toggle(&mut screen, "two");
    assert_eq!(screen.names(), names);
}

#[test]
fn hits_of_an_older_search_are_dropped() {
    let mut screen = Screen::new();
    search(&mut screen, "alpha");
    screen.settle();
    let (id, generation) = (screen.app.pane().id, screen.app.pane().generation);
    let entry = zestfiles_core::entry::read(screen.path("beta.txt")).unwrap();
    let hits = vec![Hit { entry, line: None }];
    for (generation, shown) in [(generation - 1, 1), (generation, 2)] {
        let message = PaneMessage::SearchHits(generation, hits.clone());
        screen.send(Message::Pane(id, message));
        assert_eq!(screen.app.pane().len(), shown);
    }
}

#[test]
fn late_results_do_not_replace_a_newer_selection() {
    let mut screen = Screen::new();
    search(&mut screen, "a");
    screen.settle();
    screen.select(&["alpha.txt"]);
    screen.hold_back(|effect| matches!(effect, Effect::Recheck(_)));
    let from = screen.path("alpha.txt");
    let to = screen.path("alps a.txt");
    std::fs::rename(&from, &to).unwrap();
    let moved = Change::Moved { from, to };
    screen.send(Message::Loaded(Loaded::BulkRenamed(Ok(vec![moved]))));
    assert!(!screen.held.is_empty());
    screen.click_file("beta.txt");
    screen.let_go();
    assert!(screen.names().contains(&"alps a.txt".to_string()));
    assert_eq!(screen.selected(), ["beta.txt"]);
}

#[test]
fn a_changed_picture_of_the_same_size_gets_a_new_thumbnail() {
    let mut screen = Screen::new();
    let [changed, same] = ["alpha.txt", "beta.txt"].map(|name| screen.path(name));
    for path in [&changed, &same] {
        screen.app.thumbs.insert(path.clone(), Thumb::Missing);
    }
    let mut news = screen.app.pane().entries.clone();
    let entry = news.iter_mut().find(|entry| entry.path == changed);
    entry.unwrap().modified = Some(std::time::UNIX_EPOCH);
    let (id, generation) = (screen.app.pane().id, screen.app.pane().generation);
    let listing = Box::new(Listing {
        entries: news,
        trashed: Vec::new(),
        usage: None,
        writable: true,
        snapshots: false,
    });
    screen.app.handle(Message::Pane(
        id,
        PaneMessage::Listed(generation, Ok(listing)),
    ));
    assert!(!screen.app.thumbs.contains_key(&changed));
    assert!(screen.app.thumbs.contains_key(&same));
}

#[test]
fn going_back_without_a_way_keeps_the_listing() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    let generation = screen.app.pane().generation;
    for command in [Command::Back, Command::Forward] {
        screen.command(command);
        assert_eq!(screen.selected(), ["alpha.txt", "beta.txt"], "{command:?}");
        assert_eq!(screen.app.pane().generation, generation, "{command:?}");
    }
}

fn places(screen: &Screen) -> Vec<PathBuf> {
    let tabs = screen.app.tabs.iter();
    tabs.map(|tab| tab.pane().folder().unwrap().into())
        .collect()
}

fn deep(home: &Path) {
    sample(home);
    write(home.join("Documents/one/two/deep.txt"), "deep");
}

#[test]
fn panes_leave_a_folder_that_was_deleted_for_good() {
    let mut screen = Screen::with(plain(), deep);
    tab(&mut screen, "Documents/one/two");
    tab(&mut screen, "Documents");
    screen.select(&["one"]);
    screen.command(Command::Delete);
    screen.key("enter");
    assert!(!screen.path("Documents/one").exists());
    let documents = screen.path("Documents");
    assert_eq!(
        places(&screen),
        [screen.home(), documents.clone(), documents]
    );
}

#[test]
fn panes_leave_a_folder_whose_creation_was_undone() {
    let mut screen = Screen::new();
    screen.command(Command::NewFolder);
    screen.key("enter");
    tab(&mut screen, "New folder");
    screen.command(Command::Undo);
    assert!(!screen.path("New folder").exists());
    assert_eq!(places(&screen), [screen.home(), screen.home()]);
    screen.command(Command::Redo);
    assert_eq!(places(&screen), [screen.home(), screen.home()]);
}

#[test]
fn panes_follow_a_folder_that_was_moved_and_moved_back() {
    let mut screen = Screen::with(plain(), deep);
    tab(&mut screen, "Documents/one/two");
    tab(&mut screen, "Music");
    holds(&screen, &["Documents/one"], true);
    screen.command(Command::Paste);
    assert!(screen.path("Music/one/two").is_dir());
    let moved = [
        screen.home(),
        screen.path("Music/one/two"),
        screen.path("Music"),
    ];
    assert_eq!(places(&screen), moved);
    screen.command(Command::Undo);
    let back = [
        screen.home(),
        screen.path("Documents/one/two"),
        screen.path("Music"),
    ];
    assert_eq!(places(&screen), back);
}

#[test]
fn panes_stay_in_a_folder_that_could_not_be_deleted() {
    let mut screen = Screen::with(plain(), deep);
    tab(&mut screen, "Documents/one/two");
    tab(&mut screen, "Documents");
    let one = screen.path("Documents/one");
    let before = places(&screen);
    let id = screen.app.start_job(JobSpec::Delete(vec![one]));
    screen.hold_back(|effect| matches!(effect, Effect::Job { .. }));
    screen.pump();
    screen.app.jobs[0].control.cancel();
    screen.let_go();
    assert!(screen.app.jobs.iter().all(|job| job.id != id));
    assert!(screen.path("Documents/one/two").is_dir());
    assert_eq!(places(&screen), before);
}

#[test]
fn a_place_that_was_asked_for_opens_in_its_own_tab() {
    let mut screen = Screen::new();
    screen.hold_back(|effect| matches!(effect, Effect::Mount(..)));
    let device = crate::drives::stick("sdq", 1, "Photos");
    crate::drives::devices(&mut screen, std::slice::from_ref(&device));
    screen.send(Message::Sidebar(SidebarMessage::Mount(Box::new(device))));
    tab(&mut screen, "Documents");
    let [Effect::Mount(_, open)] = screen.held.as_slice() else {
        panic!("one drive is mounted: {:?}", screen.held);
    };
    let arrived = Loaded::Arrived(*open, Ok(Location::Path(screen.path("Pictures"))));
    screen.send(Message::Loaded(arrived));
    assert_eq!(here(&screen), screen.path("Documents"));
    let first = screen.app.tabs[0].pane();
    assert_eq!(first.folder(), Some(&*screen.path("Pictures")));
}

#[test]
fn a_renamed_result_is_checked_again_after_the_selection_moved_on() {
    let mut screen = Screen::with(details(), |home| {
        sample(home);
        write(home.join("report one.txt"), "1");
        write(home.join("report two.txt"), "2");
    });
    search(&mut screen, "report");
    assert_eq!(screen.names(), ["report one.txt", "report two.txt"]);
    screen.select(&["report one.txt"]);
    screen.command(Command::Rename);
    let id = screen.app.pane().id;
    screen.send(Message::Pane(
        id,
        PaneMessage::RenameEdited("other.txt".into()),
    ));
    screen.hold_back(|effect| matches!(effect, Effect::Rename { .. }));
    screen.send(Message::Pane(id, PaneMessage::RenameSubmitted));
    screen.click_file("report two.txt");
    screen.let_go();
    assert!(screen.path("other.txt").exists());
    let names = screen.names();
    assert!(!names.contains(&"report one.txt".to_string()), "{names:?}");
}

#[test]
fn the_closed_tab_comes_back_where_it_was_or_stays_closed() {
    let mut screen = Screen::new();
    tab(&mut screen, "Documents");
    screen.command(Command::CloseTab);
    while screen.app.tabs.len() < 100 {
        tab(&mut screen, "Music");
    }
    let order: Vec<u64> = screen.app.tabs.iter().map(|tab| tab.id).collect();
    screen.command(Command::ReopenTab);
    let after: Vec<u64> = screen.app.tabs.iter().map(|tab| tab.id).collect();
    assert_eq!(order, after);
    let shown = here(&screen);
    let search = SavedSearch {
        name: "letters".into(),
        text: "letter".into(),
        ..SavedSearch::default()
    };
    screen.send(Message::Sidebar(SidebarMessage::Open(
        OpenIn::NewTab,
        SidebarItem::Search(Box::new(search)),
    )));
    assert!(screen.app.pane().search.is_none());
    assert_eq!(here(&screen), shown);
    screen.command(Command::CloseTab);
    screen.app.closed.pop();
    screen.command(Command::ReopenTab);
    assert_eq!(here(&screen), screen.path("Documents"));
}

#[test]
fn files_are_not_sent_into_the_folder_behind_a_search() {
    let mut screen = Screen::new();
    screen.command(Command::SplitView);
    screen.go(screen.path("Documents"));
    search(&mut screen, "letter");
    let id = screen.app.pane().id;
    let everywhere = FinderMessage::Scope(Scope::Home);
    screen.send(Message::Pane(id, PaneMessage::Finder(everywhere)));
    screen.command(Command::OtherPane);
    screen.select(&["alpha.txt"]);
    screen.key("shift+f6");
    assert!(screen.path("alpha.txt").exists());
}

#[test]
fn the_answer_of_a_paste_leaves_the_dialog_for_a_new_folder_alone() {
    let mut screen = Screen::new();
    *screen.app.env.clipboard.lock().unwrap() = Some(zestfiles_core::clipboard::Contents::Text(
        "some text".into(),
    ));
    screen.hold_back(|effect| matches!(effect, Effect::NewFile { .. } | Effect::NewFolder { .. }));
    screen.command(Command::Paste);
    screen.command(Command::NewFolder);
    screen.key("enter");
    let first = screen.held.remove(0);
    assert!(matches!(first, Effect::NewFile { .. }));
    screen.runtime.run(first);
    screen.settle();
    assert!(matches!(screen.app.dialogs.last(), Some(Dialog::New(new)) if new.busy));
    screen.let_go();
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.path("New folder").is_dir());
}

#[test]
fn a_closed_tab_is_not_waited_for() {
    let network = Arc::new(Network::default());
    let mut screen = slow_start(&network, &[]);
    tab(&mut screen, "Music");
    let id = screen.app.pane().id;
    let text = screen.path("Documents").display().to_string();
    screen.send(Message::GoInput(id, text));
    screen.wait("the note", |app| !app.toasts.is_empty());
    screen.command(Command::CloseTab);
    assert!(screen.toasts().is_empty());
    assert!(screen.app.lookups.is_empty());
    network.answer();
    screen.settle();
}

#[test]
fn the_middle_button_on_back_steps_back_in_the_file_chooser() {
    let mut screen = crate::chooser::choosing(crate::chooser::mode(Mode::Open));
    screen.open_file("Documents");
    assert_eq!(here(&screen), screen.path("Documents"));
    let back = screen
        .bounds(zestfiles::app::ids::tool(Command::Back))
        .center();
    screen.click_at(back, Button::Middle);
    assert_eq!(here(&screen), screen.home());
    assert!(screen.app.pane().history.past().is_empty());
    assert_eq!(screen.app.pane().history.future().len(), 1);
}

#[test]
fn a_new_file_in_an_opened_folder_is_selected_alone() {
    let mut screen = Screen::with(details(), nested);
    toggle(&mut screen, "one");
    holds(&screen, &["last.txt"], false);
    screen.click_file("one");
    screen.command(Command::PasteInto);
    assert_eq!(screen.selected(), ["last.txt"]);
    let one = screen.path("one/last.txt");
    assert_eq!(screen.app.pane().every_selected(), [one]);
}

#[test]
fn files_of_several_levels_are_selected_whichever_folder_answers_first() {
    for touched in [false, true] {
        let mut screen = Screen::with(details(), nested);
        toggle(&mut screen, "one");
        toggle(&mut screen, "two");
        write(screen.path("one/new.txt"), "new");
        write(screen.path("two/other.txt"), "other");
        let wanted = ["last.txt", "one/new.txt", "two/other.txt"];
        let paths = wanted.iter().map(|name| screen.path(name)).collect();
        screen.app.pane_mut().select_after = paths;
        screen.hold_back(|effect| matches!(effect, Effect::Branch { .. }));
        screen.command(Command::Reload);
        assert_eq!(screen.selected(), ["last.txt"]);
        if touched {
            screen.click_file("file.txt");
        }
        screen.let_go();
        let mut selected = screen.selected();
        selected.sort();
        if touched {
            assert_eq!(selected, ["file.txt"]);
        } else {
            assert_eq!(selected, ["last.txt", "new.txt", "other.txt"]);
        }
    }
}

#[test]
fn files_of_an_inner_level_are_selected_when_it_answers_first() {
    let mut screen = Screen::with(details(), nested);
    let id = screen.app.pane().id;
    screen.hold_back(|effect| matches!(effect, Effect::Branch { .. }));
    let wanted = ["one/a.txt", "one/deep/x.txt"].map(|name| screen.path(name));
    screen.app.pane_mut().select_after = wanted.to_vec();
    for folder in ["one", "one/deep"] {
        let folder = screen.path(folder);
        screen.send(Message::Pane(id, PaneMessage::ToggleFolder(folder)));
    }
    assert_eq!(screen.held.len(), 2);
    screen.let_go_of_the_last();
    assert!(screen.selected().is_empty());
    screen.let_go_of_the_last();
    let mut selected = screen.selected();
    selected.sort();
    assert_eq!(selected, ["a.txt", "x.txt"]);
}

#[test]
fn files_of_the_trash_are_dragged_out_but_not_onto_the_trash() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.command(Command::Trash);
    screen.send(Message::Go(OpenIn::Here, Location::Trash));
    let empty = screen.empty_point();
    let trash = screen.zone(&DropZone::Trash).center();
    for (name, to) in [("alpha.txt", empty), ("beta.txt", trash)] {
        let from = screen.file_point(name);
        screen.move_to(from);
        screen.press(Button::Left);
        screen.move_to(to);
        screen.move_to(to + Vector::new(2.0, 0.0));
        let drag = screen.app.drag.as_ref().expect("a drag");
        let zone = drag.over.as_ref().map(|target| &target.zone);
        assert_eq!((zone, drag.action), (Some(&DropZone::Trash), None));
        screen.release(Button::Left);
        assert!(screen.app.dialogs.is_empty(), "{:?}", screen.app.dialogs);
    }
    let mut names = screen.names();
    names.sort();
    assert_eq!(names, ["alpha.txt", "beta.txt"]);
    let jobs = screen.performed.iter();
    let jobs = jobs.filter(|effect| matches!(effect, Effect::Job { .. }));
    assert_eq!(jobs.count(), 1);

    let entries = &screen.app.pane().entries;
    let sources = entries.iter().map(|entry| entry.path.clone()).collect();
    let documents = screen.path("Documents");
    screen.app.start_job(JobSpec::Transfer {
        action: DropAction::Move,
        sources,
        folder: documents.clone(),
    });
    screen.pump();
    screen.settle();
    assert!(documents.join("alpha.txt").exists() && documents.join("beta.txt").exists());
    assert!(screen.app.env.trash.is_empty());
}

fn focused(screen: &mut Screen) -> Vec<Option<Id>> {
    screen.find_all(|candidate| match candidate {
        Candidate::Focusable { id, state, .. } if state.is_focused() => Some(id.cloned()),
        _ => None,
    })
}

#[test]
fn a_click_into_a_field_takes_the_focus_from_the_other_controls() {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    screen.key("tab");
    assert_eq!(focused(&mut screen), [None]);
    screen.click_id(ids::dialog());
    assert_eq!(focused(&mut screen), [Some(ids::dialog())]);
    screen.write("sftp://10.0.0.1/");
    screen.key("enter");
    let connects = |effect: &Effect| matches!(effect, Effect::Connect { uri, .. } if uri == "sftp://10.0.0.1/");
    assert!(screen.did(connects));
}

#[test]
fn a_dialog_that_arrives_late_closes_an_open_menu() {
    let mut screen = Screen::new();
    screen.hold_back(|effect| matches!(effect, Effect::Job { .. }));
    let missing = screen.path("missing.txt");
    screen.app.start_job(JobSpec::Trash(vec![missing]));
    screen.pump();
    screen.menu_on("alpha.txt");
    assert!(screen.app.menu.is_some());
    screen.let_go();
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Failure { .. })
    ));
    assert!(screen.app.menu.is_none());
}

#[test]
fn a_question_above_another_dialog_gives_the_focus_back_to_that_dialog() {
    let mut screen = Screen::start(plain(), Session::default(), sample, |_| Start {
        choose: Some(Box::new(crate::chooser::saving("alpha.txt"))),
        ..Start::default()
    });
    screen.hold_back(|effect| matches!(effect, Effect::CheckChoice(..)));
    screen.send(Message::Chooser(ChooserMessage::Accept));
    screen.command(Command::NewFolder);
    screen.let_go();
    assert!(matches!(
        screen.app.dialogs[..],
        [Dialog::New(_), Dialog::Confirm(Confirm::Overwrite(_))]
    ));
    screen.key("escape");
    assert_eq!(focused(&mut screen), [Some(ids::dialog())]);
}

#[test]
fn a_listing_keeps_the_open_menu_and_its_files() {
    let mut screen = Screen::new();
    screen.hold_back(|effect| matches!(effect, Effect::List { .. }));
    screen.select(&["alpha.txt"]);
    screen.command(Command::Duplicate);
    screen.settle();
    assert!(!screen.held.is_empty());
    screen.menu_on("beta.txt");
    let beta = [screen.path("beta.txt")];
    let before = screen.app.pane().len();
    screen.let_go();
    assert_eq!(screen.app.pane().len(), before + 1);
    assert!(screen.app.menu.is_some());
    assert_eq!(screen.app.pane().every_selected(), beta);
}

#[test]
#[ignore = "measures the time for 50 000 files, best in a release build"]
fn many_files_do_not_block_the_window() {
    let count = 50_000;
    let mut screen = Screen::with(plain(), |home| {
        for number in 0..count {
            write(home.join(format!("file {number}.txt")), "");
        }
    });
    Arc::make_mut(&mut screen.app.env).outside = Arc::new(System::default());
    let pane = screen.app.pane().id;
    let paths: Vec<PathBuf> = screen
        .app
        .pane()
        .entries
        .iter()
        .map(|entry| entry.path.clone())
        .collect();
    for path in &paths[count - 4_000..] {
        screen.app.thumbs.insert(path.clone(), Thumb::Missing);
    }
    let listing = Box::new(Listing {
        entries: screen.app.pane().entries.clone(),
        trashed: Vec::new(),
        usage: None,
        writable: true,
        snapshots: false,
    });
    let generation = screen.app.pane().generation;
    screen.app.pane_mut().select_after = paths;
    let mut slow = Vec::new();
    let mut measure = |name: &str, screen: &mut Screen, message: Message| {
        let started = Instant::now();
        screen.app.handle(message);
        let took = started.elapsed();
        println!("{name}: {took:?}");
        if took > Duration::from_secs(1) {
            slow.push(format!("{name}: {took:?}"));
        }
        screen.app.take_effects();
    };
    measure(
        "a new listing",
        &mut screen,
        Message::Pane(pane, PaneMessage::Listed(generation, Ok(listing))),
    );
    for command in [
        Command::SelectAll,
        Command::Copy,
        Command::Cut,
        Command::Trash,
        Command::Open,
        Command::Menu,
    ] {
        measure(command.name(), &mut screen, Message::Command(command));
    }
    assert_eq!(slow, Vec::<String>::new());
}

#[test]
#[ignore = "measures the time for 10 000 renamed files, best in a release build"]
fn many_renamed_files_do_not_block_the_window() {
    let count = 10_000;
    let mut screen = Screen::with(plain(), |home| {
        for number in 0..count {
            write(home.join(format!("many/file {number}.txt")), "");
        }
    });
    let many = screen.path("many");
    screen.send(Message::Go(OpenIn::Here, Location::Path(many)));
    screen.settle();
    let changes: Vec<Change> = screen
        .app
        .pane()
        .entries
        .iter()
        .map(|entry| Change::Moved {
            from: entry.path.clone(),
            to: entry.path.with_extension("md"),
        })
        .collect();
    let limit = Duration::from_secs(1);
    let renamed = |screen: &mut Screen| {
        screen.command(Command::SelectAll);
        let message = Message::Loaded(Loaded::BulkRenamed(Ok(changes.clone())));
        let started = Instant::now();
        screen.app.handle(message);
        let took = started.elapsed();
        println!("{took:?}");
        screen.app.take_effects();
        assert!(took < limit, "{took:?}");
    };
    renamed(&mut screen);
    let home = screen.home();
    screen.send(Message::Go(OpenIn::Here, Location::Path(home)));
    screen.settle();
    let pane = screen.app.pane().id;
    screen.command(Command::Search);
    let query = Query {
        text: "file".into(),
        recursive: true,
        ..Query::default()
    };
    screen.send(Message::Pane(
        pane,
        PaneMessage::SearchEdited(Box::new(query)),
    ));
    screen.settle();
    assert_eq!(screen.app.pane().len(), count);
    renamed(&mut screen);
}
