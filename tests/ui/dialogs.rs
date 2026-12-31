use crate::support::{Screen, plain, sample, write};
use iced::mouse::Button;
use iced::widget::Id;
use iced::{Point, Rectangle};
use iced_test::selector::Candidate;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use zestfiles::app::dialog::{
    ChooseFor, Confirm, Connect, Dialog, DialogMessage, Folders, NewItem, Password, PasswordFor,
    RenameForm, RenameMode, list_row,
};
use zestfiles::app::effect::{Effect, JobSpec};
use zestfiles::app::errands::Errand;
use zestfiles::app::folders::FolderMessage;
use zestfiles::app::ids;
use zestfiles::app::message::{
    DropAction, Failure, FailureKind, Loaded, Message, OpenIn, SidebarItem, SidebarMessage,
};
use zestfiles::app::signin::{SecretMessage, SecretTask};
use zestfiles_core::apps::Apps;
use zestfiles_core::archive::{Destination, Format};
use zestfiles_core::clipboard::{Contents, Files};
use zestfiles_core::config::Config;
use zestfiles_core::devices::{Device, DeviceKind};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::network::{Host, Protocol, Server, Support};
use zestfiles_core::places::{Bookmark, write_bookmarks};
use zestfiles_core::rename::{Case, Part, Place};

pub const LONG: &str = "Quarterly report with a name that is far too long to fit into any dialog of a sensible width and then goes on for a while.txt";

fn top(screen: &Screen) -> &Dialog {
    screen.app.dialogs.last().expect("an open dialog")
}

fn closed(screen: &Screen) -> bool {
    screen.app.dialogs.is_empty()
}

fn read(screen: &Screen, name: &str) -> String {
    fs::read_to_string(screen.path(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn exists(screen: &Screen, name: &str) -> bool {
    fs::symlink_metadata(screen.path(name)).is_ok()
}

fn focused(screen: &mut Screen) -> Option<Id> {
    screen
        .find_all(|candidate| match candidate {
            Candidate::Focusable { id, state, .. } if state.is_focused() => Some(id.cloned()),
            _ => None,
        })
        .into_iter()
        .next()
        .flatten()
}

fn fill(screen: &mut Screen, id: Id, text: &str) {
    screen.click_id(id.clone());
    assert_eq!(focused(screen), Some(id));
    screen.key("ctrl+a");
    if text.is_empty() {
        screen.key("backspace");
    } else {
        screen.write(text);
    }
}

fn pick(screen: &mut Screen, shown: &str, index: usize, options: usize) {
    let row = screen.app.style.size * 1.3 + 12.0;
    let shows = screen.texts();
    let bounds = shows
        .iter()
        .find(|(text, bounds)| text == shown && bounds.height > row - 1.0)
        .unwrap_or_else(|| panic!("no picker shows {shown}: {shows:?}"))
        .1;
    screen.click_at(bounds.center(), Button::Left);
    let below = screen.app.window.height - bounds.y - bounds.height;
    let top = if below > bounds.y {
        bounds.y + bounds.height
    } else {
        bounds.y - row * options as f32
    };
    screen.click_at(
        Point::new(bounds.x + 20.0, top + row * (index as f32 + 0.5)),
        Button::Left,
    );
}

fn frame(screen: &mut Screen) -> Rectangle {
    screen.bounds(ids::dialog_frame())
}

fn inside(outer: Rectangle, inner: Rectangle) -> bool {
    inner.x >= outer.x - 0.5
        && inner.y >= outer.y - 0.5
        && inner.x + inner.width <= outer.x + outer.width + 0.5
        && inner.y + inner.height <= outer.y + outer.height + 0.5
}

fn age(path: PathBuf, days: u64) {
    let time = SystemTime::now() - Duration::from_secs(86_400 * days);
    fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
}

fn paste(screen: &mut Screen, names: &[&str], keys: &str) {
    screen.select(names);
    screen.key("ctrl+c");
    screen.go(screen.path("Music"));
    screen.key(keys);
}

fn clash() -> Screen {
    clash_with(plain())
}

fn clash_with(config: Config) -> Screen {
    let mut screen = Screen::with(config, |home| {
        sample(home);
        write(home.join("Music/alpha.txt"), "a longer text than the other");
        write(home.join("Music/beta.txt"), "old");
        age(home.join("Music/alpha.txt"), 3);
        age(home.join("beta.txt"), 5);
    });
    paste(&mut screen, &["alpha.txt", "beta.txt"], "ctrl+v");
    screen
}

fn single_clash() -> Screen {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("Music/alpha.txt"), "old");
    });
    paste(&mut screen, &["alpha.txt"], "ctrl+v");
    screen
}

fn folder_clash() -> Screen {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("Music/Documents/letter.txt"), "changed\n");
        write(home.join("Music/Documents/other.txt"), "other\n");
        age(home.join("Documents/letter.txt"), 5);
    });
    paste(&mut screen, &["Documents"], "ctrl+v");
    screen
}

#[test]
fn a_conflict_shows_both_files_and_how_they_differ() {
    let mut screen = clash();
    assert!(screen.shows("“alpha.txt” already exists"));
    assert!(screen.shows("New file, from Home"));
    assert!(screen.shows("Existing file, in Music"));
    assert!(screen.shows("6 B"));
    assert!(screen.shows("28 B, larger"));
    let new = screen.text_at("New file, from Home");
    let old = screen.text_at("Existing file, in Music");
    assert!(new.x + new.width <= old.x);
    let newer = screen
        .texts()
        .into_iter()
        .find(|(text, _)| text.ends_with(", newer"))
        .unwrap()
        .1;
    assert!((newer.x - new.x).abs() < 1.0);
    screen.click("Skip");
    assert!(screen.shows("“beta.txt” already exists"));
    let newer = screen
        .texts()
        .into_iter()
        .find(|(text, _)| text.ends_with(", newer"))
        .unwrap()
        .1;
    assert!((newer.x - old.x).abs() < 1.0);
}

#[test]
fn the_buttons_of_a_conflict_do_what_they_say() {
    for (button, kept, copy) in [
        ("Skip", "old", false),
        ("Cancel", "old", false),
        ("Replace", "alpha\n", false),
        ("Keep both", "old", true),
    ] {
        let mut screen = single_clash();
        screen.click(button);
        assert!(closed(&screen), "{button}");
        assert_eq!(read(&screen, "Music/alpha.txt"), kept, "{button}");
        assert_eq!(exists(&screen, "Music/alpha (2).txt"), copy, "{button}");
        assert!(screen.app.jobs.is_empty(), "{button}");
    }
}

#[test]
fn cancel_and_escape_in_a_conflict_stop_the_rest_of_the_job() {
    for escape in [true, false] {
        let mut screen = clash();
        if escape {
            screen.key("escape");
        } else {
            screen.click("Cancel");
        }
        assert!(closed(&screen));
        assert!(screen.app.jobs.is_empty());
        assert_eq!(read(&screen, "Music/beta.txt"), "old");
    }
}

#[test]
fn a_conflict_can_be_solved_with_another_name() {
    let mut screen = single_clash();
    fill(&mut screen, ids::dialog_part("name"), "copy.txt");
    assert!(screen.shows("Rename") && !screen.shows("Keep both"));
    screen.key("enter");
    assert!(closed(&screen));
    assert_eq!(read(&screen, "Music/copy.txt"), "alpha\n");
    assert_eq!(read(&screen, "Music/alpha.txt"), "old");
}

#[test]
fn another_name_answers_only_one_conflict() {
    let mut screen = clash();
    screen.send(Message::Dialog(DialogMessage::ForAll(true)));
    fill(&mut screen, ids::dialog_part("name"), "copy.txt");
    screen.click("Rename");
    assert!(screen.shows("“beta.txt” already exists"));
    assert!(read(&screen, "Music/copy.txt") == "alpha\n");
    screen.send(Message::Dialog(DialogMessage::ForAll(true)));
    screen.click("Skip");
    assert!(closed(&screen));
    assert_eq!(read(&screen, "Music/beta.txt"), "old");
}

#[test]
fn a_conflict_refuses_names_that_do_not_work() {
    let mut screen = single_clash();
    for (name, problem) in [
        ("alpha.txt", "This name is already taken"),
        ("a/b", "/"),
        ("..", ".."),
    ] {
        fill(&mut screen, ids::dialog_part("name"), name);
        assert!(screen.shows_part(problem), "{name}");
        screen.key("enter");
        screen.click("Rename");
        assert_eq!(screen.app.dialogs.len(), 1, "{name}");
    }
    fill(&mut screen, ids::dialog_part("name"), "");
    assert!(screen.shows("Keep both"));
    screen.key("enter");
    assert_eq!(read(&screen, "Music/alpha (2).txt"), "alpha\n");
}

#[test]
fn do_this_for_all_answers_every_conflict() {
    let mut screen = clash();
    screen.click("Do this for all");
    screen.click("Replace");
    assert!(closed(&screen));
    assert_eq!(read(&screen, "Music/alpha.txt"), "alpha\n");
    assert_eq!(read(&screen, "Music/beta.txt"), "beta beta\n");
}

#[test]
fn enter_keeps_both_for_all_when_that_is_chosen() {
    let mut screen = clash();
    screen.click("Do this for all");
    screen.key("enter");
    assert!(closed(&screen));
    assert!(exists(&screen, "Music/alpha (2).txt"));
    assert!(exists(&screen, "Music/beta (2).txt"));
}

#[test]
fn replace_older_replaces_only_older_files() {
    let mut screen = clash();
    screen.click("Replace older");
    assert_eq!(screen.app.dialogs.len(), 1);
    screen.click("Do this for all");
    screen.click("Replace older");
    assert!(closed(&screen));
    assert_eq!(read(&screen, "Music/alpha.txt"), "alpha\n");
    assert_eq!(read(&screen, "Music/beta.txt"), "old");
}

#[test]
fn replacing_says_whether_undo_brings_the_old_item_back() {
    let mut screen = clash();
    assert!(screen.shows("Replace moves the existing item to the trash. Undo brings it back."));
    let mut screen = folder_clash();
    assert!(screen.shows(
        "Merge adds to the existing folder. Replace moves it to the trash, and Undo brings it back."
    ));
    let mut config = plain();
    config.behaviour.trash_replaced = false;
    let mut screen = clash_with(config);
    assert!(screen.shows("Undo does not bring back what is replaced."));
    screen.click("Replace");
    screen.click("Skip");
    assert_eq!(read(&screen, "Music/alpha.txt"), "alpha\n");
    screen.key("ctrl+z");
    assert!(!exists(&screen, "Music/alpha.txt"));
}

#[test]
fn undo_brings_a_replaced_file_back() {
    let mut screen = clash();
    let old = read(&screen, "Music/alpha.txt");
    screen.click("Replace");
    screen.click("Skip");
    assert!(closed(&screen));
    assert_eq!(read(&screen, "Music/alpha.txt"), "alpha\n");
    screen.key("ctrl+z");
    assert_eq!(read(&screen, "Music/alpha.txt"), old);
    screen.key("ctrl+shift+z");
    assert_eq!(read(&screen, "Music/alpha.txt"), "alpha\n");
}

#[test]
fn two_items_of_one_name_do_not_replace_each_other_unasked() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("Music/beta.txt"), "old");
        write(home.join("Pictures/alpha.txt"), "second");
    });
    let paths = ["beta.txt", "alpha.txt", "Pictures/alpha.txt"].map(|name| screen.path(name));
    *screen.app.env.clipboard.lock().unwrap() = Some(Contents::Files(Files {
        paths: paths.to_vec(),
        cut: true,
    }));
    screen.go(screen.path("Music"));
    screen.key("ctrl+v");
    assert!(screen.shows("“beta.txt” already exists"));
    screen.click("Do this for all");
    screen.click("Replace");
    assert!(screen.shows("“alpha.txt” already exists"));
    assert!(screen.shows_part("The existing item was put there by this task."));
    assert_eq!(read(&screen, "Music/beta.txt"), "beta beta\n");
    screen.click("Keep both");
    assert!(closed(&screen));
    assert_eq!(read(&screen, "Music/alpha.txt"), "alpha\n");
    assert_eq!(read(&screen, "Music/alpha (2).txt"), "second");
}

#[test]
fn one_file_offers_nothing_for_all() {
    let mut screen = single_clash();
    assert!(!screen.shows("Do this for all"));
    assert!(!screen.shows("Replace older"));
    let mut screen = clash();
    assert!(screen.shows("Do this for all") && screen.shows("Replace older"));
}

#[test]
fn folders_can_be_merged_replaced_kept_or_skipped() {
    let mut screen = folder_clash();
    assert!(screen.shows("“Documents” already exists"));
    assert!(screen.shows("New folder, from Home"));
    screen.key("enter");
    assert!(screen.shows("“letter.txt” already exists"));
    screen.click("Skip");
    assert!(closed(&screen));
    assert!(exists(&screen, "Music/Documents/other.txt"));
    assert!(exists(&screen, "Music/Documents/notes.md"));
    assert_eq!(read(&screen, "Music/Documents/letter.txt"), "changed\n");

    let mut screen = folder_clash();
    screen.click("Merge newer");
    assert!(closed(&screen));
    assert_eq!(read(&screen, "Music/Documents/letter.txt"), "changed\n");
    assert!(exists(&screen, "Music/Documents/notes.md"));

    let mut screen = folder_clash();
    screen.click("Replace");
    assert!(!exists(&screen, "Music/Documents/other.txt"));
    assert_eq!(read(&screen, "Music/Documents/letter.txt"), "Dear reader\n");

    let mut screen = folder_clash();
    screen.click("Keep both");
    assert!(exists(&screen, "Music/Documents/other.txt"));
    assert!(exists(&screen, "Music/Documents (2)/notes.md"));

    let mut screen = folder_clash();
    screen.click("Skip");
    assert!(!exists(&screen, "Music/Documents/notes.md"));
}

#[test]
fn a_file_in_the_way_of_a_folder_cannot_be_merged() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("Music/Documents"), "a file");
        write(home.join("Music/alpha.txt/inner.txt"), "inside a folder");
    });
    paste(&mut screen, &["Documents", "alpha.txt"], "ctrl+v");
    assert!(screen.shows("Existing file, in Music"));
    assert!(screen.shows("Do this for all"));
    assert!(!screen.shows("Merge") && !screen.shows("Replace older"));
    screen.key("enter");
    assert!(exists(&screen, "Music/Documents (2)/notes.md"));
    assert!(screen.shows(
        "Replace moves the existing folder and everything in it to the trash. Undo brings it back."
    ));
    assert!(!screen.shows("Merge"));
    screen.click("Replace");
    assert_eq!(read(&screen, "Music/alpha.txt"), "alpha\n");
}

#[test]
fn enter_never_skips_a_linked_folder_or_a_new_link() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        symlink(home.join("Pictures"), home.join("link")).unwrap();
        fs::create_dir_all(home.join("Music/link")).unwrap();
        fs::create_dir_all(home.join("Music/Documents")).unwrap();
    });
    paste(&mut screen, &["link"], "ctrl+v");
    assert!(screen.shows("Link to a folder"));
    assert!(!screen.shows("Merge"));
    screen.key("enter");
    let copy = fs::symlink_metadata(screen.path("Music/link (2)")).unwrap();
    assert!(copy.is_symlink());
    screen.go(screen.home());
    paste(&mut screen, &["Documents"], "ctrl+shift+v");
    assert!(!screen.shows("Merge"));
    screen.key("enter");
    let link = fs::symlink_metadata(screen.path("Music/Documents (2)")).unwrap();
    assert!(link.is_symlink());
}

#[test]
fn a_conflict_asks_for_pictures_of_both_files() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        let picture = image::RgbImage::from_pixel(8, 8, image::Rgb([200, 40, 40]));
        picture.save(home.join("photo.png")).unwrap();
        picture.save(home.join("Music/photo.png")).unwrap();
    });
    paste(&mut screen, &["photo.png"], "ctrl+v");
    assert!(screen.shows("“photo.png” already exists"));
    let wanted = [screen.path("photo.png"), screen.path("Music/photo.png")];
    for path in wanted {
        assert!(
            screen.app.thumbs.contains_key(&path),
            "{} has no thumbnail",
            path.display()
        );
    }
}

fn broken_copy(names: &[&str]) -> Screen {
    let mut screen = Screen::new();
    let sources = names.iter().map(|name| screen.path(name)).collect();
    let folder = screen.path("Music");
    screen.app.start_job(JobSpec::Transfer {
        action: DropAction::Copy,
        sources,
        folder,
    });
    screen.send(Message::Nothing);
    screen
}

#[test]
fn a_failure_says_what_failed_and_can_be_retried() {
    let mut screen = broken_copy(&["gone.txt"]);
    assert!(matches!(top(&screen), Dialog::Failure { .. }));
    assert!(screen.shows("“gone.txt” failed"));
    assert!(screen.shows_part("Folder: "));
    assert!(screen.shows_part("Task: "));
    screen.click("Retry");
    assert!(screen.shows("“gone.txt” failed"));
    write(screen.path("gone.txt"), "back again");
    screen.click("Retry");
    assert!(closed(&screen));
    assert_eq!(read(&screen, "Music/gone.txt"), "back again");
}

#[test]
fn a_failure_can_be_skipped_once_or_for_all_or_stop_the_job() {
    let names = ["one.txt", "two.txt", "alpha.txt"];
    let mut screen = broken_copy(&names);
    screen.click("Skip");
    assert!(screen.shows("“two.txt” failed"));
    screen.key("enter");
    assert!(closed(&screen));
    assert!(exists(&screen, "Music/alpha.txt"));

    let mut screen = broken_copy(&names);
    screen.click("Skip all");
    assert!(closed(&screen));
    assert!(exists(&screen, "Music/alpha.txt"));

    let mut screen = broken_copy(&names);
    screen.click("Stop");
    assert!(closed(&screen));
    assert!(!exists(&screen, "Music/alpha.txt"));

    let mut screen = broken_copy(&names);
    screen.key("escape");
    assert!(closed(&screen));
    assert!(!exists(&screen, "Music/alpha.txt"));
}

#[test]
fn deleting_for_good_names_the_item_or_counts_them() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("shift+delete");
    assert!(screen.shows("Delete “alpha.txt” for good?"));
    screen.click("Cancel");
    assert!(closed(&screen) && exists(&screen, "alpha.txt"));
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("shift+delete");
    assert!(screen.shows("Delete 2 items for good?"));
    assert!(screen.shows("They cannot be restored."));
    screen.click("Delete");
    assert!(closed(&screen));
    assert!(!exists(&screen, "alpha.txt") && !exists(&screen, "beta.txt"));
}

#[test]
fn moving_to_the_trash_can_be_confirmed() {
    let mut config = plain();
    config.behaviour.confirm_trash = true;
    let mut screen = Screen::with(config, sample);
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    assert!(screen.shows("Move “alpha.txt” to the trash?"));
    screen.key("escape");
    assert!(exists(&screen, "alpha.txt"));
    screen.key("delete");
    screen.click("Move to trash");
    assert!(!exists(&screen, "alpha.txt"));
    assert_eq!(screen.app.env.trash.list().unwrap().len(), 1);
    let folder = screen.path("Music");
    screen.send(Message::Folder(FolderMessage::Trash(folder.clone())));
    assert!(screen.shows("Move “Music” to the trash?"));
    assert!(folder.exists());
    screen.click("Move to trash");
    assert!(!folder.exists());
}

#[test]
fn emptying_the_trash_says_how_many_items_it_holds() {
    let mut screen = Screen::new();
    screen.command(Command::EmptyTrash);
    assert!(screen.shows("The trash is empty."));
    screen.key("escape");
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    screen.command(Command::EmptyTrash);
    assert!(screen.shows("1 item is deleted for good."));
    screen.key("escape");
    screen.select(&["beta.txt"]);
    screen.key("delete");
    screen.command(Command::EmptyTrash);
    assert!(screen.shows("2 items are deleted for good."));
    screen.click("Empty trash");
    assert!(closed(&screen));
    assert!(screen.app.env.trash.list().unwrap().is_empty());
}

#[test]
fn closing_with_a_running_task_asks_first() {
    let mut screen = single_clash();
    screen.send(Message::CloseRequested);
    assert!(screen.shows("Close the window?"));
    assert!(screen.shows("1 task is still running."));
    let title = screen.app.jobs[0].title.clone();
    assert!(screen.shows(&title));
    screen.click("Cancel");
    assert!(!screen.exited);
    assert!(screen.shows("“alpha.txt” already exists"));
    screen.send(Message::CloseRequested);
    screen.click("Stop and close");
    screen.wait("the end of the program", |app| app.closing);
    assert!(screen.exited);
}

#[test]
fn the_window_closes_with_its_key_while_a_dialog_is_open() {
    for command in [Command::Preferences, Command::NewFolder] {
        let mut screen = Screen::new();
        screen.command(command);
        screen.key("ctrl+t");
        assert_eq!(screen.app.tabs.len(), 1);
        assert!(!closed(&screen));
        screen.key("ctrl+q");
        assert!(screen.exited, "{command:?}");
    }
    let mut screen = single_clash();
    screen.key("ctrl+q");
    assert!(!screen.exited);
    assert!(screen.shows("Close the window?"));
}

#[test]
fn a_new_folder_gets_the_typed_name() {
    let mut screen = Screen::new();
    screen.key("ctrl+shift+n");
    assert!(screen.shows("Name, in Home"));
    assert_eq!(focused(&mut screen), Some(ids::dialog()));
    screen.write("Letters");
    assert!(screen.shows("Letters"));
    screen.key("enter");
    assert!(closed(&screen));
    assert!(screen.path("Letters").is_dir());
    assert_eq!(screen.selected(), ["Letters"]);
}

#[test]
fn a_new_name_is_checked_while_typing() {
    let mut screen = Screen::new();
    screen.key("ctrl+shift+n");
    for (name, problem) in [("Music", "“Music” already exists"), ("a/b", "/")] {
        fill(&mut screen, ids::dialog(), name);
        assert!(screen.shows_part(problem), "{name}");
        screen.click("Create");
        screen.key("enter");
        assert_eq!(screen.app.dialogs.len(), 1, "{name}");
    }
    fill(&mut screen, ids::dialog(), "");
    screen.click("Create");
    screen.key("enter");
    assert_eq!(screen.app.dialogs.len(), 1);
    assert!(!screen.did(|effect| matches!(effect, Effect::NewFolder { .. })));
    fill(&mut screen, ids::dialog(), "Übersicht 📁");
    screen.click("Create");
    assert!(closed(&screen));
    assert!(screen.path("Übersicht 📁").is_dir());
}

#[test]
fn a_new_file_keeps_its_ending_unselected() {
    let mut screen = Screen::new();
    screen.command(Command::NewFile);
    assert!(screen.shows("New file") && screen.shows("New file.txt"));
    screen.write("list");
    screen.key("enter");
    assert_eq!(read(&screen, "list.txt"), "");
}

#[test]
fn a_new_folder_can_take_the_selection() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.command(Command::NewFolderWithSelection);
    assert!(screen.shows("New folder with 2 items"));
    screen.write("Greek");
    screen.click("Create");
    assert!(closed(&screen));
    assert!(exists(&screen, "Greek/alpha.txt") && exists(&screen, "Greek/beta.txt"));
    assert!(!exists(&screen, "alpha.txt"));
}

#[test]
fn a_new_item_that_cannot_be_made_keeps_its_dialog() {
    let mut screen = Screen::new();
    screen.go(screen.path("Pictures"));
    screen.key("ctrl+shift+n");
    fs::remove_dir(screen.path("Pictures")).unwrap();
    screen.write("Holiday");
    screen.key("enter");
    let Dialog::New(NewItem {
        problem: Some(problem),
        busy: false,
        ..
    }) = top(&screen)
    else {
        panic!("{:?}", top(&screen));
    };
    let problem = problem.clone();
    assert!(screen.shows_part(&problem));
}

#[test]
fn a_busy_new_item_is_made_only_once() {
    let mut screen = Screen::new();
    screen.key("ctrl+shift+n");
    let submit = || Message::Dialog(DialogMessage::Submit);
    screen.app.handle(submit());
    screen.app.handle(submit());
    let made = screen
        .app
        .take_effects()
        .iter()
        .filter(|effect| matches!(effect, Effect::NewFolder { .. }))
        .count();
    assert_eq!(made, 1);
}

#[test]
fn selecting_by_pattern_counts_while_typing() {
    let mut screen = Screen::new();
    screen.key("ctrl+s");
    assert_eq!(focused(&mut screen), Some(ids::dialog()));
    screen.click("Select");
    assert_eq!(screen.app.dialogs.len(), 1);
    fill(&mut screen, ids::dialog(), "*.md");
    assert!(screen.shows("1 item matches"));
    fill(&mut screen, ids::dialog(), "*.zip");
    assert!(screen.shows("Nothing matches"));
    screen.click("Select");
    assert_eq!(screen.app.dialogs.len(), 1);
    fill(&mut screen, ids::dialog(), "*.txt");
    assert!(screen.shows("2 items match"));
    screen.click("Select");
    assert!(closed(&screen));
    assert_eq!(screen.selected(), ["alpha.txt", "beta.txt"]);
}

fn with_bookmark(screen: &mut Screen, path: &Path) -> String {
    let bookmark = Bookmark::for_path(path);
    let uri = bookmark.uri.clone();
    write_bookmarks(&screen.app.env.bookmarks_file, &[bookmark]).unwrap();
    screen.send(Message::Sidebar(SidebarMessage::Refresh));
    uri
}

#[test]
fn a_bookmark_gets_another_name_and_back() {
    let mut screen = Screen::new();
    let folder = screen.path("Pictures");
    let uri = with_bookmark(&mut screen, &folder);
    for (typed, title) in [("Holiday", "Holiday"), ("", "Pictures")] {
        screen.send(Message::Sidebar(SidebarMessage::RenameBookmark(
            uri.clone(),
        )));
        assert!(screen.shows("Rename bookmark"));
        fill(&mut screen, ids::dialog(), typed);
        screen.click("Rename");
        assert!(closed(&screen));
        assert_eq!(screen.app.sidebar.bookmarks[0].title(), title);
    }
}

#[test]
fn a_program_is_run_opened_or_left_alone() {
    let start = || {
        let mut screen = Screen::with(plain(), |home| {
            write(home.join("install.sh"), "#!/bin/sh\n");
            let mode = fs::Permissions::from_mode(0o755);
            fs::set_permissions(home.join("install.sh"), mode).unwrap();
        });
        screen.select(&["install.sh"]);
        screen.command(Command::Open);
        assert!(screen.shows("Run or open “install.sh”?"));
        screen
    };
    let mut screen = start();
    screen.click("Run");
    assert!(closed(&screen));
    assert!(screen.did(|effect| matches!(effect, Effect::Execute(_, None))));
    let mut screen = start();
    screen.click("Run in terminal");
    assert!(screen.did(|effect| matches!(effect, Effect::Execute(_, Some(_)))));
    let mut screen = start();
    screen.click("Open");
    assert!(screen.did(|effect| matches!(effect, Effect::Open(..))));
    let mut screen = start();
    screen.click("Cancel");
    assert!(closed(&screen));
    assert!(!screen.did(|effect| matches!(effect, Effect::Execute(..) | Effect::Open(..))));
}

fn rename_dialog(names: &[&str]) -> Screen {
    let mut screen = Screen::new();
    screen.select(names);
    screen.key("f2");
    assert!(matches!(top(&screen), Dialog::BulkRename(_)));
    screen
}

fn form(screen: &Screen) -> &RenameForm {
    match top(screen) {
        Dialog::BulkRename(rename) => &rename.form,
        other => panic!("{other:?}"),
    }
}

fn new_names(screen: &Screen) -> Vec<String> {
    match top(screen) {
        Dialog::BulkRename(rename) => rename
            .previews
            .iter()
            .map(|preview| preview.new.clone())
            .collect(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn find_and_replace_shows_the_new_names_and_renames() {
    let mut screen = rename_dialog(&["alpha.txt", "beta.txt", "gamma.md"]);
    assert!(screen.shows("Rename 3 items"));
    assert!(screen.shows("0 of 3 names change"));
    assert_eq!(focused(&mut screen), Some(ids::dialog()));
    screen.click("Rename");
    assert_eq!(screen.app.dialogs.len(), 1);
    fill(&mut screen, ids::dialog(), "A");
    fill(&mut screen, ids::dialog_part("with"), "o");
    assert!(screen.shows("olpho.txt") && screen.shows("beto.txt"));
    assert!(screen.shows("3 of 3 names change"));
    screen.click("Match case");
    assert!(form(&screen).case_sensitive);
    assert!(screen.shows("0 of 3 names change"));
    screen.click("Match case");
    screen.click("Rename");
    assert!(closed(&screen));
    assert!(exists(&screen, "olpho.txt"));
    assert!(exists(&screen, "beto.txt") && exists(&screen, "gommo.md"));
}

#[test]
fn a_regular_expression_is_checked() {
    let mut screen = rename_dialog(&["alpha.txt", "beta.txt"]);
    screen.click("Regular expression");
    fill(&mut screen, ids::dialog(), "(");
    let Dialog::BulkRename(rename) = top(&screen) else {
        panic!("{:?}", top(&screen));
    };
    let problem = rename.problem.clone().unwrap();
    assert!(screen.shows(&problem));
    screen.click("Rename");
    assert_eq!(screen.app.dialogs.len(), 1);
    fill(&mut screen, ids::dialog(), "^(.)");
    fill(&mut screen, ids::dialog_part("with"), "${1}_");
    assert!(screen.shows("a_lpha.txt") && screen.shows("b_eta.txt"));
}

#[test]
fn problems_with_new_names_are_marked_and_block_the_change() {
    let mut screen = rename_dialog(&["alpha.txt", "beta.txt"]);
    pick(&mut screen, "Find and replace", 6, 7);
    assert_eq!(form(&screen).mode, RenameMode::Template);
    fill(&mut screen, ids::dialog(), "same");
    assert!(screen.shows("Several items get this name"));
    assert!(screen.shows("2 of 2 names change, 2 problems"));
    screen.click("Rename");
    screen.key("enter");
    assert!(!closed(&screen) && exists(&screen, "alpha.txt"));

    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("alpha.md"), "taken");
    });
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("f2");
    pick(&mut screen, "Name", 1, 3);
    assert_eq!(form(&screen).part, Part::Extension);
    fill(&mut screen, ids::dialog(), "txt");
    fill(&mut screen, ids::dialog_part("with"), "md");
    assert!(screen.shows("This name is already taken"));
    assert!(screen.shows("2 of 2 names change, 1 problem"));
    screen.click("Rename");
    assert_eq!(read(&screen, "alpha.md"), "taken");
}

#[test]
fn numbers_can_be_placed_padded_and_stepped() {
    let mut screen = rename_dialog(&["alpha.txt", "beta.txt"]);
    pick(&mut screen, "Find and replace", 1, 7);
    assert_eq!(focused(&mut screen), Some(ids::dialog()));
    assert_eq!(new_names(&screen), ["alpha 01.txt", "beta 02.txt"]);
    screen.key("ctrl+a");
    screen.write("x1a0");
    assert_eq!(form(&screen).start, "10");
    fill(&mut screen, ids::dialog_part("Step"), "-5");
    fill(&mut screen, ids::dialog_part("Digits"), "3");
    fill(&mut screen, ids::dialog_part("Separator"), "_");
    assert_eq!(new_names(&screen), ["alpha_010.txt", "beta_005.txt"]);
    pick(&mut screen, "End", 0, 3);
    assert_eq!(new_names(&screen), ["010_alpha.txt", "005_beta.txt"]);
    pick(&mut screen, "Start", 2, 3);
    assert_eq!(form(&screen).place, Place::At(0));
    fill(&mut screen, ids::dialog_part("Position"), "2");
    fill(&mut screen, ids::dialog_part("Separator"), "");
    assert_eq!(new_names(&screen), ["al010pha.txt", "be005ta.txt"]);
    screen.key("enter");
    assert!(exists(&screen, "al010pha.txt") && exists(&screen, "be005ta.txt"));
}

#[test]
fn every_other_way_to_rename_has_its_fields() {
    let mut screen = rename_dialog(&["alpha.txt", "beta.txt"]);
    pick(&mut screen, "Find and replace", 2, 7);
    screen.write("-new");
    assert_eq!(new_names(&screen), ["alpha-new.txt", "beta-new.txt"]);

    pick(&mut screen, "Insert text", 3, 7);
    assert_eq!(form(&screen).mode, RenameMode::Remove);
    fill(&mut screen, ids::dialog(), "1");
    fill(&mut screen, ids::dialog_part("Characters"), "2");
    assert_eq!(new_names(&screen), ["aha.txt", "ba.txt"]);

    pick(&mut screen, "Remove characters", 4, 7);
    pick(&mut screen, "lower case", 1, 4);
    assert_eq!(form(&screen).case, Case::Upper);
    assert_eq!(new_names(&screen), ["ALPHA.txt", "BETA.txt"]);
    pick(&mut screen, "Name", 2, 3);
    assert_eq!(new_names(&screen), ["ALPHA.TXT", "BETA.TXT"]);
    pick(&mut screen, "Name and extension", 0, 3);

    pick(&mut screen, "Change case", 5, 7);
    pick(&mut screen, "Last change", 2, 4);
    fill(&mut screen, ids::dialog(), "%Y");
    let names = new_names(&screen);
    assert!(names[0].starts_with("alpha 2") && names[0].ends_with(".txt"));

    pick(&mut screen, "Insert date", 6, 7);
    fill(&mut screen, ids::dialog(), "{parent}-{n:3}");
    assert_eq!(new_names(&screen), ["home-001.txt", "home-002.txt"]);
    screen.click("Rename");
    assert!(closed(&screen) && exists(&screen, "home-002.txt"));
}

#[test]
fn long_lists_of_names_stay_short_but_show_problems() {
    let mut screen = Screen::with(plain(), |home| {
        for index in 0..260 {
            write(home.join(format!("file {index:03}.txt")), "x");
        }
        write(home.join("FILE 250.txt"), "x");
    });
    screen.key("ctrl+a");
    let names: Vec<String> = screen
        .names()
        .into_iter()
        .filter(|name| name.starts_with("file"))
        .collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    screen.select(&names);
    screen.key("f2");
    let rows = |screen: &mut Screen| {
        screen
            .find_all(|candidate| match candidate {
                Candidate::Text { content, .. } => Some(content.to_string()),
                _ => None,
            })
            .into_iter()
            .collect::<Vec<_>>()
    };
    assert!(rows(&mut screen).contains(&"60 items not shown".to_string()));
    pick(&mut screen, "Find and replace", 4, 7);
    pick(&mut screen, "lower case", 1, 4);
    let shown = rows(&mut screen);
    assert!(shown.contains(&"This name is already taken".to_string()));
    assert!(shown.contains(&"59 items not shown".to_string()));
    assert!(screen.shows("260 of 260 names change, 1 problem"));
}

fn compress(screen: &Screen) -> &zestfiles::app::dialog::Compress {
    match top(screen) {
        Dialog::Compress(compress) => compress,
        other => panic!("{other:?}"),
    }
}

fn format_place(format: Format) -> usize {
    Format::creatable()
        .iter()
        .position(|known| *known == format)
        .unwrap()
}

#[test]
fn compressing_offers_name_format_level_and_password() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.command(Command::Compress);
    assert!(screen.shows("Compress 2 items"));
    assert!(screen.shows("Archive name, in Home"));
    assert_eq!(focused(&mut screen), Some(ids::dialog()));
    screen.write("texts");
    assert_eq!(compress(&screen).name, "texts");
    assert!(screen.shows("Compression level 6"));
    let (fast, small) = (screen.text_at("Fast"), screen.text_at("Small"));
    screen.click_at(Point::new(small.x - 14.0, small.center_y()), Button::Left);
    assert!(screen.shows("Compression level 9"));
    screen.click_at(
        Point::new(fast.x + fast.width + 14.0, fast.center_y()),
        Button::Left,
    );
    assert!(screen.shows("Compression level 1"));
    fill(&mut screen, ids::dialog_secret(), "secret");
    assert_eq!(compress(&screen).password, "secret");

    let shown = if compress(&screen).format == Format::Zip {
        ".zip"
    } else {
        ".tar.zst"
    };
    let formats = Format::creatable().len();
    pick(&mut screen, shown, format_place(Format::Tar), formats);
    assert_eq!(compress(&screen).format, Format::Tar);
    assert!(!screen.shows_part("Compression level"));
    assert!(!screen.is_shown(&ids::dialog_secret()));
    pick(&mut screen, ".tar", format_place(Format::TarGz), formats);
    assert!(screen.shows_part("Compression level"));
    assert!(!screen.is_shown(&ids::dialog_secret()));
}

#[test]
fn an_archive_name_must_work() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.command(Command::Compress);
    assert!(screen.shows("Compress “alpha.txt”"));
    for name in ["a/b", ""] {
        fill(&mut screen, ids::dialog(), name);
        screen.click("Compress");
        screen.key("enter");
        assert_eq!(screen.app.dialogs.len(), 1);
        assert!(screen.app.jobs.is_empty());
    }
    fill(&mut screen, ids::dialog(), "a/b");
    let problem = compress(&screen).problem.clone().unwrap();
    assert!(screen.shows(&problem));
    screen.key("escape");
    assert!(closed(&screen));
}

fn locked_drive() -> Device {
    Device {
        node: "/dev/test1".into(),
        parent: None,
        label: "Backup".into(),
        file_system: "crypto_LUKS".into(),
        size: 2_000_000_000,
        mount: None,
        kind: DeviceKind::Encrypted,
        ejectable: true,
        locked: true,
        system: false,
        uuid: String::new(),
    }
}

fn unlock_dialog() -> Screen {
    let mut screen = Screen::new();
    screen.send(Message::Sidebar(SidebarMessage::Open(
        OpenIn::Here,
        SidebarItem::Device(Box::new(locked_drive())),
    )));
    screen
}

fn unlocked(node: &str, result: Result<PathBuf, Failure>) -> Message {
    Message::Loaded(Loaded::Unlocked {
        node: node.into(),
        open: OpenIn::Here,
        result,
    })
}

fn connected(uri: &str, path: PathBuf) -> Message {
    Message::Loaded(Loaded::Connected {
        uri: uri.into(),
        open: OpenIn::Here,
        path,
    })
}

#[test]
fn a_locked_drive_asks_for_its_password() {
    let mut screen = unlock_dialog();
    assert!(screen.shows("Unlock drive"));
    assert!(screen.shows_part("“Backup”"));
    assert_eq!(focused(&mut screen), Some(ids::dialog()));
    screen.click("Unlock");
    screen.key("enter");
    assert!(!screen.did(|effect| matches!(effect, Effect::Unlock(..))));
    fill(&mut screen, ids::dialog(), "hunter");
    screen.key("enter");
    assert!(screen.did(|effect| matches!(effect, Effect::Unlock(_, text, _) if text == "hunter")));
    assert!(screen.shows("Unlocking") && !screen.shows("Unlock"));
    screen.write("more");
    screen.key("enter");
    let tries = screen
        .performed
        .iter()
        .filter(|effect| matches!(effect, Effect::Unlock(..)))
        .count();
    assert_eq!(tries, 1);

    screen.send(unlocked(
        "/dev/test1",
        Err(Failure {
            kind: FailureKind::WrongPassword,
            text: "wrong".into(),
        }),
    ));
    assert!(screen.shows("The password is wrong"));
    assert!(screen.toasts().is_empty());
    screen.write("right");
    assert!(!screen.shows("The password is wrong"));
    screen.click("Unlock");
    assert!(screen.did(|effect| matches!(effect, Effect::Unlock(_, text, _) if text == "right")));
    let folder = screen.path("Music");
    screen.send(unlocked("/dev/test1", Ok(folder.clone())));
    assert!(closed(&screen));
    assert_eq!(screen.app.pane().folder(), Some(folder.as_path()));
}

#[test]
fn answers_of_another_drive_leave_the_unlock_dialog_open() {
    let mut screen = unlock_dialog();
    fill(&mut screen, ids::dialog(), "hunter");
    screen.key("enter");
    assert!(screen.shows("Unlocking"));
    screen.send(unlocked(
        "/dev/test2",
        Err(Failure {
            kind: FailureKind::WrongPassword,
            text: "wrong".into(),
        }),
    ));
    assert!(screen.shows("Unlocking") && !screen.shows("The password is wrong"));
    let folder = screen.path("Music");
    screen.send(unlocked("/dev/test2", Ok(folder)));
    assert!(screen.shows("Unlocking"));
}

#[test]
fn an_archive_password_can_be_wrong_and_is_hidden() {
    let mut screen = Screen::new();
    screen.app.dialogs.push(Dialog::Password(Password {
        purpose: PasswordFor::Extract {
            archive: screen.path("photos.zip"),
            destination: Destination::Here,
            trash: false,
        },
        password: String::new(),
        shown: false,
        wrong: true,
        busy: false,
    }));
    assert!(screen.shows("“photos.zip” is encrypted."));
    assert!(screen.shows("The password is wrong"));
    fill(&mut screen, ids::dialog(), "secret");
    assert!(!screen.shows("The password is wrong"));
    assert!(matches!(top(&screen), Dialog::Password(password) if password.password == "secret"));
    assert!(screen.shows("Extract"));
    screen.click("Cancel");
    assert!(closed(&screen) && screen.app.jobs.is_empty());
}

fn connect(screen: &Screen) -> &Connect {
    match top(screen) {
        Dialog::Connect(connect) => connect,
        other => panic!("{other:?}"),
    }
}

fn asks_for_password(name: &str) -> Screen {
    let mut screen = match name {
        "drive" => unlock_dialog(),
        _ => Screen::new(),
    };
    match name {
        "archive" => {
            let archive = screen.path("photos.zip");
            screen.app.dialogs.push(Dialog::Password(Password {
                purpose: PasswordFor::Extract {
                    archive,
                    destination: Destination::Here,
                    trash: false,
                },
                password: String::new(),
                shown: false,
                wrong: false,
                busy: false,
            }));
        }
        "server" => {
            screen.command(Command::ConnectServer);
            pick(&mut screen, "Ask when needed", 2, 3);
        }
        "new archive" => {
            screen.select(&["alpha.txt"]);
            screen.command(Command::Compress);
        }
        _ => {}
    }
    screen
}

fn password_fields(name: &str) -> Vec<(Id, Id)> {
    let first = (ids::dialog_secret(), ids::dialog_show());
    match name {
        "drive" | "archive" => vec![(ids::dialog(), ids::dialog_show())],
        "new archive" => vec![first, (ids::dialog_repeat(), ids::dialog_show_repeat())],
        _ => vec![first],
    }
}

#[test]
fn a_typed_password_is_shown_and_hidden_on_request() {
    for name in ["drive", "archive", "server", "new archive"] {
        let mut screen = asks_for_password(name);
        for (field, button) in password_fields(name) {
            fill(&mut screen, field.clone(), "hunter");
            assert!(screen.shows("••••••") && !screen.shows("hunter"), "{name}");
            screen.click_id(button.clone());
            assert!(screen.shows("hunter") && !screen.shows("••••••"), "{name}");
            assert_eq!(focused(&mut screen), Some(field.clone()), "{name}");
            screen.write("2");
            assert!(screen.shows("hunter2"), "{name}");
            screen.key("tab");
            assert_eq!(focused(&mut screen), Some(button.clone()), "{name}");
            screen.key("space");
            assert!(
                screen.shows("•••••••") && !screen.shows("hunter2"),
                "{name}"
            );
            assert_eq!(focused(&mut screen), Some(button), "{name}");
            fill(&mut screen, field, "");
        }
    }
}

#[test]
fn a_new_dialog_hides_the_password_again() {
    for name in ["drive", "archive", "server", "new archive"] {
        let mut screen = asks_for_password(name);
        let (field, button) = password_fields(name).remove(0);
        fill(&mut screen, field.clone(), "hunter");
        screen.click_id(button);
        assert!(screen.shows("hunter"), "{name}");
        screen.key("escape");
        assert!(closed(&screen), "{name}");
        match name {
            "drive" => screen.send(Message::Sidebar(SidebarMessage::Open(
                OpenIn::Here,
                SidebarItem::Device(Box::new(locked_drive())),
            ))),
            "server" => {
                screen.command(Command::ConnectServer);
                pick(&mut screen, "Ask when needed", 2, 3);
            }
            "new archive" => screen.command(Command::Compress),
            _ => continue,
        }
        assert!(!screen.shows("hunter"), "{name}");
        fill(&mut screen, field, "hunter");
        assert!(screen.shows("••••••") && !screen.shows("hunter"), "{name}");
    }
}

fn connections(screen: &Screen) -> Vec<&Effect> {
    screen
        .performed
        .iter()
        .filter(|effect| matches!(effect, Effect::Connect { .. }))
        .collect()
}

fn failed(kind: FailureKind, text: &str) -> Message {
    Message::Loaded(Loaded::ConnectFailed {
        uri: "smb://server/films".into(),
        open: OpenIn::Here,
        failure: Failure {
            kind,
            text: text.into(),
        },
    })
}

#[test]
fn a_server_is_connected_and_remembered_when_it_answers() {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    assert_eq!(focused(&mut screen), Some(ids::dialog()));
    screen.click("Connect");
    screen.key("enter");
    assert!(connections(&screen).is_empty());
    fill(&mut screen, ids::dialog(), "smb://server/films");
    assert!(!screen.shows("Name in the sidebar"));
    screen.click("Remember this server");
    fill(&mut screen, ids::dialog_part("name"), "Film server");
    screen.key("enter");
    assert!(matches!(
        connections(&screen)[..],
        [Effect::Connect { uri, credentials: None, accept_host: false, .. }]
            if uri == "smb://server/films"
    ));
    assert!(screen.shows("Connecting"));
    assert!(screen.app.config.servers.is_empty());

    screen.click("Remember this server");
    screen.click("Connecting");
    screen.key("enter");
    assert!(connect(&screen).busy && connect(&screen).remember);
    assert_eq!(connections(&screen).len(), 1);

    let path = screen.path("Music");
    screen.send(connected("smb://server/films", path));
    assert!(closed(&screen));
    let server = &screen.app.config.servers[0];
    assert_eq!(server.name, "Film server");
    assert_eq!(server.uri, "smb://server/films");
}

#[test]
fn a_failed_connection_keeps_the_dialog_and_is_not_remembered() {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    screen.write("smb://server/films");
    screen.click("Remember this server");
    screen.click("Connect");
    screen.send(failed(FailureKind::Other, "The server does not answer"));
    assert!(screen.shows("The server does not answer"));
    assert!(screen.shows("Connect"));
    assert!(screen.app.config.servers.is_empty());
    screen.click_id(ids::dialog());
    screen.key("end");
    screen.write("x");
    assert!(!screen.shows("The server does not answer"));
}

#[test]
fn the_protocol_changes_the_address_and_names_missing_packages() {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    screen.send(Message::Loaded(Loaded::Support(vec![
        Support {
            protocol: Protocol::Nfs,
            available: false,
            package: "gvfs-nfs",
        },
        Support {
            protocol: Protocol::Sftp,
            available: true,
            package: "gvfs",
        },
    ])));
    screen.write("smb://server/films");
    pick(&mut screen, "Windows share", 1, 8);
    assert_eq!(connect(&screen).uri, "sftp://server/films");
    assert!(!screen.shows_part("is not installed"));
    pick(&mut screen, "SFTP", 2, 8);
    assert_eq!(connect(&screen).uri, "nfs://server/films");
    assert!(screen.shows("NFS, not installed"));
    assert!(screen.shows("The package gvfs-nfs is not installed"));
    fill(&mut screen, ids::dialog(), "davs://cloud/");
    assert!(screen.shows("WebDAV over HTTPS"));
    assert!(!screen.shows_part("is not installed"));
}

#[test]
fn a_server_can_be_entered_as_a_guest_or_with_a_password() {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    screen.write("smb://server/films");
    assert!(!screen.is_shown(&ids::dialog_secret()));
    pick(&mut screen, "Ask when needed", 1, 3);
    screen.key("enter");
    assert!(matches!(
        connections(&screen)[..],
        [Effect::Connect { credentials: Some(credentials), .. }] if credentials.anonymous
    ));
    screen.send(failed(FailureKind::PasswordNeeded, "needed"));
    assert!(screen.shows("This server does not accept guests"));
    assert!(screen.shows("With a password"));
    assert_eq!(focused(&mut screen), Some(ids::dialog_secret()));
    screen.write("secret");
    fill(&mut screen, ids::dialog_part("user"), "ada");
    fill(&mut screen, ids::dialog_part("domain"), "HOME");
    assert!(screen.shows("The password is not saved"));
    screen.click("Connect");
    let Effect::Connect {
        credentials: Some(credentials),
        ..
    } = connections(&screen)[1]
    else {
        panic!("no credentials");
    };
    assert_eq!(credentials.user, "ada");
    assert_eq!(credentials.domain, "HOME");
    assert_eq!(credentials.password, "secret");
    assert!(!credentials.anonymous);
    screen.send(failed(FailureKind::WrongPassword, "wrong"));
    assert!(screen.shows("The user name or password is wrong"));
    fill(&mut screen, ids::dialog(), "sftp://server/films");
    assert!(!screen.is_shown(&ids::dialog_part("domain")));
}

#[test]
fn an_unknown_server_is_trusted_only_on_request() {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    screen.write("sftp://server/");
    screen.key("enter");
    screen.send(Message::Loaded(Loaded::UnknownHost {
        uri: "sftp://server/".into(),
        open: OpenIn::Here,
        question: "The fingerprint is SHA256:abc".into(),
    }));
    assert!(screen.shows("The fingerprint is SHA256:abc"));
    screen.key("enter");
    assert_eq!(connections(&screen).len(), 1);
    assert!(screen.shows("The fingerprint is SHA256:abc"));
    screen.hasty = true;
    screen.app.asked_since = Some(Instant::now() + Duration::from_secs(3600));
    screen.click("Trust and connect");
    assert_eq!(connections(&screen).len(), 1);
    screen.hasty = false;
    screen.click("Trust and connect");
    assert!(matches!(
        connections(&screen)[..],
        [
            Effect::Connect {
                accept_host: false,
                ..
            },
            Effect::Connect {
                accept_host: true,
                ..
            }
        ]
    ));
}

#[test]
fn a_question_about_a_server_ends_when_the_address_changes() {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    screen.write("sftp://server/");
    screen.key("enter");
    screen.send(Message::Loaded(Loaded::UnknownHost {
        uri: "sftp://server/".into(),
        open: OpenIn::Here,
        question: "The fingerprint is SHA256:abc".into(),
    }));
    assert!(screen.shows("Trust and connect"));
    screen.click_id(ids::dialog());
    screen.write("other");
    assert!(connect(&screen).question.is_none());
    assert!(!screen.shows("Trust and connect"));
    screen.key("enter");
    assert!(connections(&screen).iter().all(|effect| matches!(
        effect,
        Effect::Connect {
            accept_host: false,
            ..
        }
    )));
    assert_eq!(connections(&screen).len(), 2);
}

#[test]
fn the_shares_of_a_server_can_be_opened() {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    screen.write("smb://server/");
    screen.key("enter");
    let shares = ["films", "music"].map(|name| Host {
        name: name.into(),
        uri: format!("smb://server/{name}"),
        protocol: Protocol::Smb,
    });
    screen.send(Message::Loaded(Loaded::ServerShares {
        uri: "smb://server/".into(),
        open: OpenIn::Here,
        shares: shares.to_vec(),
    }));
    assert!(screen.shows("Shared folders"));
    screen.click("music");
    screen.click("films");
    assert_eq!(connect(&screen).uri, "smb://server/music");
    assert_eq!(connections(&screen).len(), 2);
}

#[test]
fn closing_the_connect_dialog_stops_the_connection() {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    screen.write("smb://server/films");
    screen.key("enter");
    screen.key("escape");
    assert!(closed(&screen));
    let Effect::Connect { control, .. } = connections(&screen)[0] else {
        panic!("no connection");
    };
    assert!(control.is_cancelled());
    screen.send(failed(FailureKind::Cancelled, "cancelled"));
    assert!(closed(&screen) && screen.toasts().is_empty());
}

#[test]
fn a_drive_that_opens_leaves_an_idle_connect_dialog_open() {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    let folder = screen.path("Music");
    screen.send(Message::Loaded(Loaded::Arrived(
        OpenIn::Here,
        Ok(Location::Path(folder)),
    )));
    assert!(matches!(top(&screen), Dialog::Connect(_)));
}

fn busy_connect_dialog() -> Screen {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    screen.send(Message::Secrets(SecretMessage::Available(true)));
    screen.write("smb://server/films");
    pick(&mut screen, "Ask when needed", 2, 3);
    fill(&mut screen, ids::dialog_part("user"), "ada");
    fill(&mut screen, ids::dialog_secret(), "typed");
    screen.click("Save the password");
    screen.click("Remember this server");
    screen.click("Connect");
    assert!(connect(&screen).busy);
    screen
}

fn saves_password(screen: &Screen) -> bool {
    screen.did(|effect| matches!(effect, Effect::Secrets(SecretTask::Save(..))))
}

#[test]
fn only_its_own_server_ends_a_connection() {
    let mut screen = busy_connect_dialog();
    let path = screen.path("Music");
    screen.send(Message::Loaded(Loaded::Arrived(
        OpenIn::Here,
        Ok(Location::Path(path.clone())),
    )));
    screen.send(connected("sftp://other/", path.clone()));
    screen.send(unlocked("/dev/test1", Ok(path.clone())));
    assert!(connect(&screen).busy);
    assert!(!saves_password(&screen));
    assert!(screen.app.config.servers.is_empty());
    screen.send(connected("smb://server/films", path));
    assert!(closed(&screen));
    assert!(saves_password(&screen));
    assert_eq!(screen.app.config.servers[0].uri, "smb://server/films");
}

#[test]
fn a_server_is_remembered_once() {
    let mut screen = busy_connect_dialog();
    let server = |name: &str, uri: &str| Server {
        name: name.into(),
        uri: uri.into(),
    };
    screen.app.config.servers = vec![
        server("Old", "smb://server/films"),
        server("Other", "sftp://other/"),
    ];
    let path = screen.path("Music");
    screen.send(connected("smb://server/films", path));
    assert_eq!(
        screen.app.config.servers,
        [
            server("Other", "sftp://other/"),
            server("", "smb://server/films")
        ]
    );
}

#[test]
fn a_connection_that_was_refused_in_another_dialog_can_be_tried_again() {
    let mut screen = busy_connect_dialog();
    screen.send(Message::Loaded(Loaded::ConnectFailed {
        uri: "smb://server/films".into(),
        open: OpenIn::Here,
        failure: Failure {
            kind: FailureKind::Cancelled,
            text: "cancelled".into(),
        },
    }));
    assert!(!connect(&screen).busy);
    assert_eq!(connect(&screen).problem, None);
    assert!(screen.toasts().is_empty());
    screen.click("Connect");
    assert_eq!(connections(&screen).len(), 2);
}

#[test]
fn a_server_never_asks_in_the_dialog_of_another_server() {
    let other = "sftp://other/".to_string();
    let failure = |kind| Failure {
        kind,
        text: "no".into(),
    };
    for message in [
        Message::Loaded(Loaded::ConnectFailed {
            uri: other.clone(),
            open: OpenIn::Here,
            failure: failure(FailureKind::PasswordNeeded),
        }),
        Message::Loaded(Loaded::UnknownHost {
            uri: other.clone(),
            open: OpenIn::Here,
            question: "The fingerprint is SHA256:abc".into(),
        }),
        Message::Secrets(SecretMessage::Refused {
            uri: other.clone(),
            open: OpenIn::Here,
            user: "eve".into(),
            domain: String::new(),
        }),
    ] {
        let mut screen = busy_connect_dialog();
        screen.send(message);
        assert_eq!(screen.app.dialogs.len(), 2);
        let asking = connect(&screen);
        assert_eq!(asking.uri, other);
        assert_eq!(asking.credentials.password, "");
        screen.key("escape");
        let waiting = connect(&screen);
        assert_eq!(waiting.uri, "smb://server/films");
        assert_eq!(waiting.credentials.user, "ada");
        assert!(waiting.question.is_none() && waiting.problem.is_none());
    }
    let mut screen = busy_connect_dialog();
    screen.send(Message::Loaded(Loaded::ConnectFailed {
        uri: other,
        open: OpenIn::Here,
        failure: failure(FailureKind::Other),
    }));
    assert!(connect(&screen).busy && connect(&screen).problem.is_none());
    assert_eq!(screen.toasts(), ["no"]);
}

#[test]
fn servers_that_connect_together_each_ask_for_their_password() {
    let mut screen = Screen::new();
    let uris = ["smb://one/a", "smb://two/b"];
    for uri in uris {
        screen.app.connect(uri.into(), None, OpenIn::NewTab);
    }
    screen.settle();
    assert!(screen.shows("Connecting to smb://two/b"));
    for uri in uris {
        screen.send(Message::Loaded(Loaded::ConnectFailed {
            uri: uri.into(),
            open: OpenIn::Here,
            failure: Failure {
                kind: FailureKind::PasswordNeeded,
                text: "needed".into(),
            },
        }));
    }
    assert!(screen.toasts().is_empty());
    let asked: Vec<&str> = screen
        .app
        .dialogs
        .iter()
        .map(|dialog| match dialog {
            Dialog::Connect(connect) => connect.uri.as_str(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(asked, uris);
}

#[test]
fn a_server_that_asks_opens_where_it_was_chosen() {
    let uri = "sftp://server/srv";
    for retry in ["password", "host", "saved"] {
        for chosen in [OpenIn::Here, OpenIn::NewTab] {
            let mut screen = Screen::new();
            let first = screen.app.pane().id;
            screen.app.connect(uri.into(), None, chosen);
            screen.command(Command::NewTab);
            let Effect::Connect { open, .. } = connections(&screen)[0] else {
                panic!("no connection");
            };
            let open = *open;
            screen.send(match retry {
                "password" => Message::Loaded(Loaded::ConnectFailed {
                    uri: uri.into(),
                    open,
                    failure: Failure {
                        kind: FailureKind::PasswordNeeded,
                        text: "needed".into(),
                    },
                }),
                "host" => Message::Loaded(Loaded::UnknownHost {
                    uri: uri.into(),
                    open,
                    question: "The fingerprint is SHA256:abc".into(),
                }),
                _ => Message::Secrets(SecretMessage::Refused {
                    uri: uri.into(),
                    open,
                    user: "ada".into(),
                    domain: String::new(),
                }),
            });
            screen.click(if retry == "host" {
                "Trust and connect"
            } else {
                "Connect"
            });
            let Effect::Connect { open, .. } = connections(&screen)[1] else {
                panic!("no connection");
            };
            let expected = match chosen {
                OpenIn::Here => OpenIn::Pane(first),
                chosen => chosen,
            };
            assert_eq!(*open, expected, "{retry}");
        }
    }
}

#[test]
fn the_password_of_a_drive_waits_for_its_own_drive() {
    let mut screen = unlock_dialog();
    fill(&mut screen, ids::dialog(), "hunter");
    screen.key("enter");
    let path = screen.path("Music");
    screen.send(Message::Loaded(Loaded::Arrived(
        OpenIn::Here,
        Ok(Location::Path(path.clone())),
    )));
    screen.send(unlocked("/dev/test2", Ok(path)));
    assert!(matches!(top(&screen), Dialog::Password(password) if password.busy));
}

#[test]
fn answers_of_a_connection_reach_only_the_dialog_of_that_server() {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    screen.write("sftp://10.0.0.2/");
    let before = connect(&screen).clone();

    screen.send(Message::Loaded(Loaded::ConnectFailed {
        uri: "sftp://10.0.0.1/".into(),
        open: OpenIn::Here,
        failure: Failure {
            kind: FailureKind::Other,
            text: "No route to 10.0.0.1".into(),
        },
    }));
    assert_eq!(*connect(&screen), before);
    assert_eq!(screen.toasts(), ["No route to 10.0.0.1"]);

    screen.send(Message::Loaded(Loaded::UnknownHost {
        uri: "sftp://10.0.0.1/".into(),
        open: OpenIn::Here,
        question: "The key of 10.0.0.1 is not known".into(),
    }));
    assert_eq!(connect(&screen).uri, "sftp://10.0.0.1/");
    screen.key("escape");
    assert_eq!(*connect(&screen), before);
    screen.key("enter");
    assert!(matches!(
        connections(&screen)[..],
        [Effect::Connect { uri, accept_host: false, .. }] if uri == "sftp://10.0.0.2/"
    ));
}

#[test]
fn only_the_awaited_server_closes_the_connect_dialog() {
    let mut screen = Screen::new();
    screen.command(Command::ConnectServer);
    fill(&mut screen, ids::dialog(), "sftp://10.0.0.2/");
    screen.click("Remember this server");
    screen.key("enter");
    assert!(connect(&screen).busy);
    let folder = screen.path("Music");
    let place = Location::Path(folder.clone());
    for arrived in [
        Message::Loaded(Loaded::Arrived(OpenIn::Here, Ok(place))),
        unlocked("/dev/other", Ok(folder.clone())),
        connected("sftp://10.0.0.1/", folder.clone()),
    ] {
        screen.send(arrived);
        assert!(connect(&screen).busy);
        assert!(screen.app.config.servers.is_empty());
    }
    screen.send(connected("sftp://10.0.0.2/", folder));
    assert!(closed(&screen));
    assert_eq!(screen.app.config.servers[0].uri, "sftp://10.0.0.2/");
}

fn install_apps(screen: &mut Screen) {
    let data = screen.folder.path().join("apps");
    for (id, name, mimes) in [
        ("quill", "Quill", "text/plain;"),
        ("feather", "Feather", "text/plain;"),
        ("canvas", "Canvas", "image/png;"),
        ("deck", "Deck", "application/pdf;"),
    ] {
        write(
            data.join(format!("applications/{id}.desktop")),
            format!(
                "[Desktop Entry]\nType=Application\nName={name}\nComment=The {id} program\nExec=true %F\nMimeType={mimes}\n"
            ),
        );
    }
    let mimeapps = data.join("mimeapps.list");
    write(
        &mimeapps,
        "[Default Applications]\ntext/plain=quill.desktop\n",
    );
    screen.app.apps = Arc::new(Apps::load(&[data], &[mimeapps]));
}

fn open_with_dialog() -> Screen {
    let mut screen = Screen::new();
    install_apps(&mut screen);
    screen.select(&["alpha.txt"]);
    screen.command(Command::OpenWith);
    screen
}

fn opened_with(screen: &Screen) -> Option<String> {
    screen.performed.iter().find_map(|effect| match effect {
        Effect::OpenWith(app, _, _) => Some(app.id.clone()),
        _ => None,
    })
}

fn chosen(screen: &Screen) -> Option<&str> {
    match top(screen) {
        Dialog::OpenWith(open) => open.selected.as_deref(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn recommended_applications_come_first() {
    let mut screen = open_with_dialog();
    assert!(screen.shows("Open “alpha.txt” with"));
    let order = [
        "Recommended",
        "Quill",
        "Feather",
        "Other applications",
        "Canvas",
        "Deck",
    ];
    let places = order.map(|name| screen.text_at(name).y);
    assert!(places.is_sorted(), "{places:?}");
    assert!(
        (screen.text_at("Default").center_y() - screen.text_at("Quill").center_y()).abs() < 2.0
    );
    screen.key("enter");
    assert_eq!(opened_with(&screen).as_deref(), Some("quill.desktop"));
}

#[test]
fn applications_can_be_filtered_and_stepped_through() {
    let mut screen = open_with_dialog();
    assert_eq!(focused(&mut screen), Some(ids::dialog()));
    screen.key("down");
    assert_eq!(chosen(&screen), Some("feather.desktop"));
    screen.key("down");
    screen.key("down");
    screen.key("down");
    assert_eq!(chosen(&screen), Some("deck.desktop"));
    screen.key("up");
    assert_eq!(chosen(&screen), Some("canvas.desktop"));
    screen.write("dec");
    assert_eq!(chosen(&screen), Some("deck.desktop"));
    assert!(!screen.shows("Quill") && !screen.shows("Recommended"));
    screen.write("zzz");
    assert!(screen.shows("No application matches"));
    screen.click("Open");
    screen.key("enter");
    assert_eq!(screen.app.dialogs.len(), 1);
    fill(&mut screen, ids::dialog(), "");
    assert!(screen.shows("Quill"));
}

#[test]
fn an_application_can_become_the_default() {
    let mut screen = open_with_dialog();
    screen.click("Feather");
    assert_eq!(chosen(&screen), Some("feather.desktop"));
    let label = screen
        .texts()
        .into_iter()
        .map(|(text, _)| text)
        .find(|text| text.starts_with("Always use for this type of file"))
        .unwrap();
    screen.click(&label);
    screen.click("Open");
    assert!(closed(&screen));
    assert_eq!(opened_with(&screen).as_deref(), Some("feather.desktop"));
    assert!(screen.did(|effect| matches!(
        effect,
        Effect::SetDefault(mimes, id) if mimes == &["text/plain"] && id == "feather.desktop"
    )));
}

#[test]
fn a_second_click_on_an_application_opens_it() {
    let mut screen = open_with_dialog();
    screen.click("Canvas");
    assert!(!closed(&screen));
    screen.click("Canvas");
    assert!(closed(&screen));
    assert_eq!(opened_with(&screen).as_deref(), Some("canvas.desktop"));
}

#[test]
fn a_command_opens_the_file_instead() {
    let mut screen = open_with_dialog();
    fill(&mut screen, ids::dialog_part("command"), "less -S");
    assert!(screen.shows("The files are added after the command"));
    assert!(!screen.shows_part("Always use"));
    screen.key("enter");
    assert!(closed(&screen));
    let path = screen.path("alpha.txt");
    assert!(screen.did(|effect| matches!(
        effect,
        Effect::Shell { command, paths, .. } if command == "less -S" && paths.as_slice() == [path.as_path()]
    )));
    assert_eq!(opened_with(&screen), None);
}

#[test]
fn without_applications_a_command_still_works() {
    let mut screen = Screen::new();
    screen.app.apps = Arc::new(Apps::default());
    screen.select(&["alpha.txt"]);
    screen.command(Command::OpenWith);
    assert!(screen.shows("No applications were found"));
    screen.key("down");
    screen.click("Open");
    assert_eq!(screen.app.dialogs.len(), 1);
    fill(&mut screen, ids::dialog_part("command"), "cat");
    screen.click("Open");
    assert!(closed(&screen));
}

#[test]
fn stepping_through_applications_keeps_the_chosen_one_in_view() {
    let mut screen = Screen::new();
    let data = screen.folder.path().join("apps");
    for index in 0..60 {
        write(
            data.join(format!("applications/app{index:02}.desktop")),
            format!("[Desktop Entry]\nType=Application\nName=App {index:02}\nExec=true\n"),
        );
    }
    screen.app.apps = Arc::new(Apps::load(&[data], &[]));
    screen.select(&["alpha.txt"]);
    screen.command(Command::OpenWith);
    assert!(!screen.shows("App 40"));
    for _ in 0..41 {
        screen.key("down");
    }
    let row = screen.text_at("App 40");
    let list = screen.bounds(ids::dialog_list());
    assert!(inside(list, row), "{list:?} {row:?}");
    assert!(row.height > 0.0 && list.height > list_row(14.0) * 3.0);
}

fn choose_dialog(command: Command, names: &[&str]) -> Screen {
    let mut screen = Screen::new();
    screen.select(names);
    screen.command(command);
    screen
}

fn chosen_folder(screen: &Screen) -> &Path {
    match top(screen) {
        Dialog::Choose(choose) => &choose.folder,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_folder_is_chosen_by_clicking() {
    let mut screen = choose_dialog(Command::CopyTo, &["alpha.txt"]);
    assert!(screen.shows("Copy “alpha.txt” to"));
    let home = screen.home().display().to_string();
    assert!(screen.shows(&home));
    screen.click("Music");
    assert_eq!(chosen_folder(&screen), screen.path("Music"));
    assert!(screen.shows("No folders"));
    screen.click("Copy here");
    assert!(closed(&screen));
    assert_eq!(read(&screen, "Music/alpha.txt"), "alpha\n");
    assert!(exists(&screen, "alpha.txt"));

    let mut screen = choose_dialog(Command::MoveTo, &["alpha.txt", "beta.txt"]);
    assert!(screen.shows("Move 2 items to"));
    screen.click("Documents");
    screen.key("enter");
    assert!(exists(&screen, "Documents/beta.txt") && !exists(&screen, "beta.txt"));
}

#[test]
fn the_folder_chooser_goes_up_home_and_to_bookmarks() {
    let mut screen = choose_dialog(Command::CopyTo, &["alpha.txt"]);
    let shared = screen.folder.path().join("shared drive");
    fs::create_dir_all(shared.join("inner")).unwrap();
    with_bookmark(&mut screen, &shared);
    screen.click_id(ids::dialog_part("go-up"));
    assert_eq!(chosen_folder(&screen), screen.home().parent().unwrap());
    screen.click("shared drive");
    assert_eq!(chosen_folder(&screen), shared);
    assert!(screen.shows("inner"));
    screen.click_id(ids::dialog_part("go-home"));
    assert_eq!(chosen_folder(&screen), screen.home());
    screen.click("File system");
    assert_eq!(chosen_folder(&screen), Path::new("/"));
    screen.click_id(ids::dialog_part("go-up"));
    assert_eq!(chosen_folder(&screen), Path::new("/"));
}

#[test]
fn the_folder_chooser_takes_an_address() {
    let mut screen = choose_dialog(Command::CopyTo, &["alpha.txt"]);
    fill(&mut screen, ids::dialog(), "~/Music");
    assert!(screen.shows("Open folder") && !screen.shows("Copy here"));
    screen.key("enter");
    assert_eq!(chosen_folder(&screen), screen.path("Music"));
    assert!(screen.shows("Copy here"));
    let missing = screen.path("nowhere").display().to_string();
    fill(&mut screen, ids::dialog(), &missing);
    screen.click("Open folder");
    assert!(screen.shows(&format!("{missing} does not exist")));
    let file = screen.path("alpha.txt").display().to_string();
    fill(&mut screen, ids::dialog(), &file);
    screen.key("enter");
    assert!(screen.shows(&format!("{file} is not a folder")));
    assert_eq!(chosen_folder(&screen), screen.path("Music"));
    assert!(screen.app.jobs.is_empty());
}

#[test]
fn a_folder_made_in_the_chooser_is_entered() {
    let mut screen = choose_dialog(Command::CopyTo, &["alpha.txt"]);
    screen.click("Music");
    screen.click_id(ids::dialog_part("folder-new"));
    assert!(screen.shows("Name, in Music"));
    screen.write("Jazz");
    screen.key("enter");
    assert_eq!(chosen_folder(&screen), screen.path("Music/Jazz"));
    assert_eq!(screen.app.pane().folder(), Some(screen.home().as_path()));
    screen.click("Copy here");
    assert!(exists(&screen, "Music/Jazz/alpha.txt"));
}

#[test]
fn a_folder_that_cannot_take_files_says_so() {
    let mut screen = choose_dialog(Command::CopyTo, &["alpha.txt"]);
    let home = screen.home();
    let listed = |result| Message::Dialog(DialogMessage::ChooseListed(home.clone(), result));
    screen.send(listed(Ok(Folders {
        list: Vec::new(),
        writable: false,
    })));
    assert!(screen.shows("This folder is read-only"));
    screen.click("Copy here");
    screen.key("enter");
    screen.click_id(ids::dialog_part("folder-new"));
    assert_eq!(screen.app.dialogs.len(), 1);
    screen.send(listed(Err(Failure {
        kind: FailureKind::Other,
        text: "Permission denied".into(),
    })));
    assert!(screen.shows("Permission denied"));
    assert!(!screen.shows("This folder is read-only"));
    screen.click("Copy here");
    assert_eq!(screen.app.dialogs.len(), 1);
}

#[test]
fn hidden_folders_are_left_out_of_the_chooser() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        fs::create_dir_all(home.join(".secret")).unwrap();
    });
    screen.select(&["alpha.txt"]);
    screen.command(Command::CopyTo);
    assert!(!screen.shows(".secret"));
    screen.key("escape");
    screen.key("ctrl+h");
    screen.command(Command::CopyTo);
    assert!(screen.shows(".secret"));
}

#[test]
fn extracting_asks_for_a_folder() {
    let mut screen = Screen::new();
    let archives = vec![screen.path("a.zip"), screen.path("b.zip")];
    screen.app.choose_folder(ChooseFor::Extract(archives));
    screen.send(Message::Nothing);
    assert!(screen.shows("Extract 2 items to"));
    assert!(screen.shows("Extract here"));
}

#[test]
fn tab_moves_only_through_the_dialog() {
    let mut screen = Screen::new();
    screen.key("ctrl+l");
    screen.command(Command::ConnectServer);
    let fields = [ids::dialog(), ids::dialog_part("name")];
    screen.click("Remember this server");
    screen.click_id(ids::dialog());
    let mut round = |key: &str| -> Vec<Id> {
        let mut seen = Vec::new();
        loop {
            screen.key(key);
            let stops = screen.find_all(|candidate| match candidate {
                Candidate::Focusable { id, state, .. } if state.is_focused() => Some(id.cloned()),
                _ => None,
            });
            assert_eq!(stops.len(), 1);
            seen.extend(stops.into_iter().flatten());
            if seen.last() == Some(&fields[0]) {
                return seen;
            }
        }
    };
    assert_eq!(round("tab"), [fields[1].clone(), fields[0].clone()]);
    assert_eq!(round("shift+tab"), [fields[1].clone(), fields[0].clone()]);
}

#[test]
fn tab_scrolls_to_a_field_out_of_sight() {
    let mut screen = Screen::new();
    screen.resize(420.0, 300.0);
    screen.select(&["alpha.txt"]);
    screen.command(Command::Compress);
    let body = screen.bounds(ids::dialog_body());
    for _ in 0..3 {
        screen.key("tab");
    }
    assert_eq!(focused(&mut screen), Some(ids::dialog_secret()));
    let field = screen.bounds(ids::dialog_secret());
    assert!(inside(body, field), "{body:?} {field:?}");
    assert!(field.height > 20.0, "{field:?}");
    for _ in 0..3 {
        screen.key("shift+tab");
    }
    let field = screen.bounds(ids::dialog());
    assert!(field.height > 20.0, "{field:?}");
}

#[test]
fn a_dialog_that_opens_by_itself_takes_the_keys() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join("Music/alpha.txt"), "old");
    });
    screen.key("ctrl+shift+n");
    assert_eq!(focused(&mut screen), Some(ids::dialog()));
    let (source, folder) = (screen.path("alpha.txt"), screen.path("Music"));
    screen.app.start_job(JobSpec::Transfer {
        action: DropAction::Copy,
        sources: vec![source],
        folder,
    });
    screen.send(Message::Nothing);
    assert!(matches!(top(&screen), Dialog::Conflict { .. }));
    assert_eq!(focused(&mut screen), None);
    screen.write("typed");
    assert!(screen.shows("alpha (2).txt"));
    screen.click("Skip");
    assert!(matches!(top(&screen), Dialog::New(new) if new.name == "New folder"));
    assert_eq!(focused(&mut screen), Some(ids::dialog()));
}

#[test]
fn the_field_of_a_dialog_is_ready_again_when_the_one_above_closes() {
    let mut screen = choose_dialog(Command::CopyTo, &["alpha.txt"]);
    screen.click_id(ids::dialog_part("folder-new"));
    screen.key("escape");
    assert!(matches!(top(&screen), Dialog::Choose(_)));
    assert_eq!(focused(&mut screen), Some(ids::dialog()));
}

pub type Opening = (&'static str, fn(&mut Screen));

pub fn show(screen: &mut Screen, dialog: Dialog) {
    screen.app.dialogs.push(dialog);
    screen.send(Message::Nothing);
}

pub fn awkward() -> String {
    format!("line\nbreak \"quoted\" 🎉🎉 {}", "W".repeat(140))
}

pub const OPENINGS: [Opening; 18] = [
    ("about", |screen| {
        screen.command(Command::About);
    }),
    ("conflict", |screen| {
        paste(screen, &[LONG], "ctrl+v");
        assert!(matches!(top(screen), Dialog::Conflict { .. }));
    }),
    ("folder conflict", |screen| {
        paste(screen, &["Documents"], "ctrl+v");
        fill(screen, ids::dialog_part("name"), "a/b");
    }),
    ("failure", |screen| {
        show(
            screen,
            Dialog::Failure {
                job: 1,
                path: PathBuf::from("/x").join(awkward()),
                text: format!("/x: {}", "a very long reason ".repeat(20)),
            },
        );
    }),
    ("delete", |screen| {
        let path = Path::new("/x").join(OsStr::from_bytes(b"bad \xff\xfe name"));
        show(screen, Dialog::Confirm(Confirm::Delete(vec![path])));
    }),
    ("trash", |screen| {
        show(
            screen,
            Dialog::Confirm(Confirm::Trash(vec![PathBuf::from(awkward())])),
        );
    }),
    ("new", |screen| {
        screen.key("ctrl+shift+n");
        fill(screen, ids::dialog(), "Music");
    }),
    ("rename", |screen| {
        screen.key("ctrl+a");
        screen.key("f2");
        let form = RenameForm {
            mode: RenameMode::Number,
            place: Place::At(0),
            ..RenameForm::default()
        };
        screen.send(Message::Dialog(DialogMessage::Rename(Box::new(form))));
    }),
    ("rename problem", |screen| {
        screen.key("ctrl+a");
        screen.key("f2");
        let form = RenameForm {
            mode: RenameMode::Template,
            template: "same".into(),
            ..RenameForm::default()
        };
        screen.send(Message::Dialog(DialogMessage::Rename(Box::new(form))));
    }),
    ("compress", |screen| {
        screen.select(&[LONG]);
        screen.command(Command::Compress);
    }),
    ("password", |screen| {
        let mut device = locked_drive();
        device.label = awkward();
        show(
            screen,
            Dialog::Password(Password {
                purpose: PasswordFor::Unlock(Box::new(device)),
                password: "x".repeat(200),
                shown: false,
                wrong: true,
                busy: false,
            }),
        );
    }),
    ("connect", |screen| {
        show(
            screen,
            Dialog::Connect(Connect {
                uri: format!("smb://{}/", "server".repeat(30)),
                name: awkward(),
                remember: true,
                ask_credentials: true,
                problem: Some("no answer ".repeat(30)),
                question: Some(format!("The fingerprint is {}", "0123456789".repeat(20))),
                shares: (0..12)
                    .map(|index| Host {
                        name: format!("{index} {}", awkward()),
                        uri: format!("smb://server/{index}"),
                        protocol: Protocol::Smb,
                    })
                    .collect(),
                ..Connect::default()
            }),
        );
    }),
    ("connecting", |screen| {
        screen.command(Command::ConnectServer);
        screen.write("smb://server/films");
        screen.key("enter");
    }),
    ("open with", |screen| {
        install_apps(screen);
        screen.select(&[LONG]);
        screen.command(Command::OpenWith);
    }),
    ("executable", |screen| {
        show(screen, Dialog::Executable(PathBuf::from(awkward())));
    }),
    ("choose", |screen| {
        screen.select(&[LONG]);
        screen.command(Command::CopyTo);
    }),
    ("pattern", |screen| {
        screen.key("ctrl+s");
    }),
    ("bookmark", |screen| {
        show(
            screen,
            Dialog::BookmarkName {
                uri: format!("file:///{}", "folder/".repeat(60)),
                name: awkward(),
            },
        );
    }),
];

#[test]
fn the_main_menu_tells_about_the_program() {
    let opened = |screen: &Screen| {
        screen.did(|effect| {
            matches!(effect, Effect::Errand(Errand::OpenAddress(address, ..))
                if address == "https://github.com/lemonxah/zestfiles")
        })
    };
    let about = |screen: &mut Screen| {
        screen.click_id(ids::main_menu());
        screen.choose("About Zestfiles");
        assert!(matches!(top(screen), Dialog::About));
    };
    let mut screen = Screen::new();
    about(&mut screen);
    for text in [
        env!("CARGO_PKG_VERSION"),
        "MIT",
        "https://github.com/lemonxah/zestfiles",
    ] {
        assert!(screen.shows(text), "{text}");
    }
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    about(&mut screen);
    screen.key("escape");
    assert!(screen.app.dialogs.is_empty());
    about(&mut screen);
    screen.click("Close");
    assert!(screen.app.dialogs.is_empty());
    assert!(!opened(&screen));
    about(&mut screen);
    screen.click("Open website");
    assert!(screen.app.dialogs.is_empty());
    assert!(opened(&screen));
}

pub fn crowded(config: Config) -> Screen {
    Screen::with(config, |home| {
        sample(home);
        write(home.join(LONG), "x");
        write(home.join("Music").join(LONG), "y");
        write(home.join("Music/Documents/letter.txt"), "z");
        write(home.join("two\nlines \"and\" quotes 🎉.txt"), "x");
        let broken = home.join(OsStr::from_bytes(b"broken \xff.txt"));
        write(broken, "x");
        fs::create_dir_all(home.join("F".repeat(200))).unwrap();
    })
}

fn main_buttons(screen: &mut Screen) -> Vec<(String, Rectangle)> {
    let body = screen.bounds(ids::dialog_body());
    let dialogs = std::mem::take(&mut screen.app.dialogs);
    let below = screen.texts().len();
    screen.app.dialogs = dialogs;
    screen
        .texts()
        .into_iter()
        .skip(below)
        .filter(|(_, bounds)| bounds.y >= body.y + body.height)
        .collect()
}

#[test]
fn every_dialog_fits_into_every_window() {
    dialogs_fit(&OPENINGS);
}

pub fn dialogs_fit(openings: &[Opening]) {
    for (theme, size, width, height) in [
        ("dark", 14.0, 1200.0, 800.0),
        ("light", 11.0, 420.0, 300.0),
        ("dark", 14.0, 420.0, 300.0),
        ("light", 20.0, 420.0, 300.0),
        ("dark", 20.0, 700.0, 500.0),
    ] {
        for (name, open) in openings {
            let case = format!("{name}, {theme}, size {size}, {width}x{height}");
            let mut config = plain();
            config.appearance.theme = theme.into();
            config.appearance.font_size = size;
            let mut screen = crowded(config);
            open(&mut screen);
            screen.resize(width, height);
            let frame = frame(&mut screen);
            let window = Rectangle::new(Point::ORIGIN, iced::Size::new(width, height));
            assert!(inside(window, frame), "{case}: {frame:?}");
            assert!(frame.width > 200.0 && frame.height > 80.0, "{case}");

            let body = screen.bounds(ids::dialog_body());
            assert!(body.height > size, "{case}: the body is {}", body.height);
            let buttons = main_buttons(&mut screen);
            assert!(buttons.len() >= 2, "{case}: {buttons:?}");
            for (index, (label, bounds)) in buttons.iter().enumerate() {
                assert!(inside(frame, *bounds), "{case}: {label} {bounds:?}");
                assert!(
                    bounds.height > size,
                    "{case}: {label} is cut to {}",
                    bounds.height
                );
                for (other, place) in &buttons[index + 1..] {
                    assert!(
                        bounds.intersection(place).is_none(),
                        "{case}: {label} and {other} overlap"
                    );
                }
            }
            let last = buttons.last().unwrap().1;
            let edge = frame.x + frame.width - (last.x + last.width);
            assert!((20.0..=40.0).contains(&edge), "{case}: {edge}");
        }
    }
}

#[test]
fn names_never_leave_their_place_or_break_a_line() {
    let mut screen = crowded(plain());
    let folder = "F".repeat(200);
    screen.select(&[LONG, &folder, "two\nlines \"and\" quotes 🎉.txt"]);
    screen.key("f2");
    let list = screen.bounds(ids::dialog_list());
    let rows: Vec<_> = screen
        .texts()
        .into_iter()
        .filter(|(_, bounds)| {
            bounds.y >= list.y
                && bounds.y + bounds.height <= list.y + list.height
                && bounds.x >= list.x
        })
        .collect();
    assert!(rows.iter().any(|(text, _)| text.contains('…')));
    assert!(rows.iter().any(|(text, _)| text.contains("two lines")));
    for (text, bounds) in &rows {
        assert!(!text.contains('\n'), "{text}");
        assert!(bounds.height < 14.0 * 2.0, "{text}: {}", bounds.height);
        assert!(
            bounds.x + bounds.width <= list.x + list.width,
            "{text} is wider than the list"
        );
    }
    let mut lines: Vec<_> = rows.iter().map(|(_, bounds)| *bounds).collect();
    lines.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    for pair in lines.windows(2) {
        if (pair[0].y - pair[1].y).abs() < 2.0 {
            assert!(pair[0].x + pair[0].width <= pair[1].x + 0.5, "{pair:?}");
        }
    }
}

#[test]
fn a_very_long_name_leaves_room_for_the_end_of_the_title() {
    let mut screen = Screen::with(plain(), |home| write(home.join(LONG), "x"));
    screen.select(&[LONG]);
    screen.key("shift+delete");
    let title = screen
        .texts()
        .into_iter()
        .map(|(text, _)| text)
        .find(|text| text.starts_with("Delete “"))
        .unwrap();
    assert!(
        title.contains('…') && title.ends_with("a while.txt” for good?"),
        "{title}"
    );
}

#[test]
fn an_unreadable_name_can_still_be_copied_elsewhere() {
    let name = OsStr::from_bytes(b"broken \xff.txt");
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(home.join(name), "new");
        write(home.join("Music").join(name), "old");
    });
    let shown = screen
        .names()
        .into_iter()
        .find(|name| name.starts_with("broken"))
        .unwrap();
    paste(&mut screen, &[&shown], "ctrl+v");
    assert!(screen.shows(&format!("“{shown}” already exists")));
    screen.click("Replace");
    let copied = fs::read(screen.path("Music").join(name)).unwrap();
    assert_eq!(copied, b"new");
}

#[test]
fn dialogs_follow_the_theme() {
    let mut shades = Vec::new();
    for theme in ["dark", "light"] {
        let mut config = plain();
        config.appearance.theme = theme.into();
        let mut screen = Screen::with(config, sample);
        screen.key("ctrl+shift+n");
        let frame = frame(&mut screen);
        let path = screen.folder.path().join("picture.png");
        screen.picture(&path);
        let picture = image::open(path).unwrap().into_rgba8();
        let pixel = picture.get_pixel(
            (frame.x + 12.0) as u32,
            (frame.y + frame.height / 2.0) as u32,
        );
        let raised = screen.app.style.raised.into_rgba8();
        for (seen, wanted) in pixel.0.iter().zip(raised) {
            assert!(seen.abs_diff(wanted) <= 2, "{theme}: {pixel:?} {raised:?}");
        }
        shades.push(pixel.0);
    }
    assert_ne!(shades[0], shades[1]);
}

#[test]
fn a_picker_cut_by_the_edge_does_not_paint_outside_the_body() {
    let mut config = plain();
    config.appearance.theme = "light".into();
    let mut screen = Screen::with(config, sample);
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("f2");
    pick(&mut screen, "Find and replace", 1, 7);
    let raised = screen.app.style.raised.into_rgba8();
    let path = screen.folder.path().join("picture.png");
    for height in (230..=330).step_by(5) {
        screen.resize(420.0, height as f32);
        let body = screen.bounds(ids::dialog_body());
        let frame = frame(&mut screen);
        screen.picture(&path);
        let picture = image::open(&path).unwrap().into_rgba8();
        let below = (body.y + body.height + 2.0) as u32..(body.y + body.height + 14.0) as u32;
        for y in below {
            for x in (frame.x + 4.0) as u32..(frame.x + frame.width / 2.0) as u32 {
                let pixel = picture.get_pixel(x, y).0;
                assert!(
                    pixel.iter().zip(raised).all(|(a, b)| a.abs_diff(b) <= 2),
                    "{pixel:?} at {x}, {y} in a window {height} high"
                );
            }
        }
    }
}
