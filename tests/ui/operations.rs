use crate::support::{Screen, plain, write};
use std::fs;
use zestfiles::app::dialog::{Confirm, Dialog, DialogMessage};
use zestfiles::app::message::{DropAction, Message, PaneMessage};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::ops::Resolution;

fn read(screen: &Screen, name: &str) -> String {
    fs::read_to_string(screen.path(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
}

fn exists(screen: &Screen, name: &str) -> bool {
    fs::symlink_metadata(screen.path(name)).is_ok()
}

#[test]
fn copy_and_paste_copies() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("ctrl+c");
    screen.go(screen.path("Music"));
    screen.key("ctrl+v");
    assert_eq!(read(&screen, "Music/alpha.txt"), "alpha\n");
    assert!(exists(&screen, "alpha.txt"));
    assert_eq!(screen.names(), ["alpha.txt"]);
    assert_eq!(screen.selected(), ["alpha.txt"]);
}

#[test]
fn cut_and_paste_moves_and_empties_the_clipboard() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "Documents"]);
    screen.key("ctrl+x");
    screen.go(screen.path("Music"));
    screen.key("ctrl+v");
    assert!(!exists(&screen, "alpha.txt"));
    assert!(!exists(&screen, "Documents"));
    assert_eq!(read(&screen, "Music/Documents/letter.txt"), "Dear reader\n");
    assert!(screen.app.clipboard.is_none());
    screen.key("ctrl+v");
    assert_eq!(screen.toasts(), ["The clipboard is empty"]);
}

#[test]
fn pasting_as_a_link_links() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("ctrl+c");
    screen.go(screen.path("Music"));
    screen.key("ctrl+shift+v");
    let link = screen.path("Music/alpha.txt");
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(fs::read_to_string(link).unwrap(), "alpha\n");
}

#[test]
fn undo_and_redo_reverse_a_move() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("ctrl+x");
    screen.go(screen.path("Music"));
    screen.key("ctrl+v");
    assert!(exists(&screen, "Music/alpha.txt"));
    screen.key("ctrl+z");
    assert!(exists(&screen, "alpha.txt") && !exists(&screen, "Music/alpha.txt"));
    screen.key("ctrl+shift+z");
    assert!(!exists(&screen, "alpha.txt") && exists(&screen, "Music/alpha.txt"));
}

#[test]
fn undo_of_a_copy_removes_the_copy_only() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("ctrl+d");
    assert_eq!(screen.names().len(), 7);
    screen.key("ctrl+z");
    assert_eq!(screen.names().len(), 6);
    assert_eq!(read(&screen, "alpha.txt"), "alpha\n");
}

#[test]
fn undo_without_anything_to_undo_says_so() {
    let mut screen = Screen::new();
    screen.key("ctrl+z");
    assert_eq!(screen.toasts(), ["Nothing to undo"]);
}

#[test]
fn delete_moves_to_the_trash_and_undo_brings_it_back() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("delete");
    assert!(!exists(&screen, "alpha.txt"));
    assert_eq!(screen.toasts(), ["2 items moved to trash"]);
    screen.key("ctrl+z");
    assert_eq!(read(&screen, "alpha.txt"), "alpha\n");
    assert_eq!(read(&screen, "beta.txt"), "beta beta\n");
}

#[test]
fn trashed_files_are_listed_and_restored() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    let id = screen.app.pane().id;
    screen.app.navigate(id, Location::Trash);
    screen.key("f5");
    assert_eq!(screen.names(), ["alpha.txt"]);
    screen.select(&["alpha.txt"]);
    screen.command(Command::Restore);
    assert_eq!(read(&screen, "alpha.txt"), "alpha\n");
    assert!(screen.names().is_empty());
}

#[test]
fn the_trash_is_emptied_after_a_question() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    screen.command(Command::EmptyTrash);
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Confirm(Confirm::EmptyTrash))
    ));
    assert!(!screen.app.env.trash.is_empty());
    screen.key("enter");
    assert!(screen.app.env.trash.is_empty());
}

#[test]
fn an_item_deleted_in_the_trash_leaves_no_record_behind() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("delete");
    let items = screen.app.env.trash.list().unwrap();
    let info = items[0].item.info.parent().unwrap().to_path_buf();
    let records = || std::fs::read_dir(&info).unwrap().count();
    assert_eq!(records(), 2);
    let id = screen.app.pane().id;
    screen.app.navigate(id, Location::Trash);
    screen.key("f5");
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    assert_eq!(records(), 2);
    screen.click("Delete");
    assert_eq!(screen.names(), ["beta.txt"]);
    assert_eq!(records(), 1);
}

#[test]
fn an_undo_that_fails_says_why_and_replaces_nothing() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    std::fs::write(screen.path("alpha.txt"), "newer").unwrap();
    screen.key("ctrl+z");
    assert_eq!(read(&screen, "alpha.txt"), "newer");
    assert_eq!(screen.app.env.trash.list().unwrap().len(), 1);
    let toasts = screen.toasts();
    assert!(
        toasts.iter().any(|text| text.contains("already exists")),
        "{toasts:?}"
    );
}

#[test]
fn a_stopped_undo_can_be_repeated() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("delete");
    screen.app.handle(Message::Command(Command::Undo));
    screen.app.jobs[0].control.cancel();
    screen.send(Message::Nothing);
    assert!(screen.app.jobs.is_empty());
    assert!(!exists(&screen, "alpha.txt") && !exists(&screen, "beta.txt"));
    screen.command(Command::Undo);
    assert!(exists(&screen, "alpha.txt") && exists(&screen, "beta.txt"));
}

#[test]
fn deleting_for_good_asks_first() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("shift+delete");
    assert!(exists(&screen, "alpha.txt"));
    screen.key("escape");
    assert!(screen.app.dialogs.is_empty() && exists(&screen, "alpha.txt"));
    screen.key("shift+delete");
    screen.key("enter");
    assert!(!exists(&screen, "alpha.txt"));
    assert!(screen.app.env.trash.is_empty());
}

#[test]
fn renaming_keeps_the_extension_and_can_be_undone() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    screen.select(&["alpha.txt"]);
    screen.key("f2");
    assert_eq!(screen.app.pane().rename.as_ref().unwrap().text, "alpha.txt");
    screen.send(Message::Pane(
        id,
        PaneMessage::RenameEdited("first.txt".into()),
    ));
    screen.send(Message::Pane(id, PaneMessage::RenameSubmitted));
    assert_eq!(read(&screen, "first.txt"), "alpha\n");
    assert_eq!(screen.selected(), ["first.txt"]);
    screen.key("ctrl+z");
    assert!(exists(&screen, "alpha.txt") && !exists(&screen, "first.txt"));
}

#[test]
fn renaming_to_a_taken_name_is_refused() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    screen.select(&["alpha.txt"]);
    screen.key("f2");
    screen.send(Message::Pane(
        id,
        PaneMessage::RenameEdited("beta.txt".into()),
    ));
    screen.send(Message::Pane(id, PaneMessage::RenameSubmitted));
    assert_eq!(read(&screen, "alpha.txt"), "alpha\n");
    assert_eq!(read(&screen, "beta.txt"), "beta beta\n");
    assert_eq!(screen.toasts().len(), 1);
}

#[test]
fn a_new_folder_is_made_and_selected() {
    let mut screen = Screen::new();
    screen.key("ctrl+shift+n");
    assert!(matches!(screen.app.dialogs.last(), Some(Dialog::New(_))));
    screen.send(Message::Dialog(DialogMessage::Text("Work".into())));
    screen.key("enter");
    assert!(screen.path("Work").is_dir());
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(screen.selected(), ["Work"]);
    screen.key("ctrl+z");
    assert!(!exists(&screen, "Work"));
}

#[test]
fn a_new_file_gets_a_free_name() {
    let mut screen = Screen::with(plain(), |home| write(home.join("New file.txt"), "old"));
    screen.key("ctrl+alt+n");
    screen.key("enter");
    assert_eq!(screen.names().len(), 2);
    assert_eq!(read(&screen, "New file.txt"), "old");
}

#[test]
fn a_name_with_a_slash_is_refused() {
    let mut screen = Screen::new();
    screen.key("ctrl+shift+n");
    screen.send(Message::Dialog(DialogMessage::Text("a/b".into())));
    screen.key("enter");
    assert_eq!(screen.app.dialogs.len(), 1);
    assert!(!exists(&screen, "a"));
}

#[test]
fn a_selection_moves_into_a_new_folder() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.command(Command::NewFolderWithSelection);
    screen.send(Message::Dialog(DialogMessage::Text("Greek".into())));
    screen.key("enter");
    assert_eq!(read(&screen, "Greek/alpha.txt"), "alpha\n");
    assert!(!exists(&screen, "beta.txt"));
    screen.key("ctrl+z");
    assert!(exists(&screen, "alpha.txt") && !exists(&screen, "Greek"));
}

#[test]
fn a_taken_name_asks_and_can_keep_both() {
    let mut screen = Screen::new();
    write(screen.path("Music/alpha.txt"), "other");
    screen.select(&["alpha.txt"]);
    screen.key("ctrl+c");
    screen.go(screen.path("Music"));
    screen.key("ctrl+v");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Conflict { .. })
    ));
    assert_eq!(read(&screen, "Music/alpha.txt"), "other");
    screen.send(Message::Dialog(DialogMessage::Resolve(
        Resolution::KeepBoth,
    )));
    assert_eq!(screen.names().len(), 2);
    assert_eq!(read(&screen, "Music/alpha.txt"), "other");
}

#[test]
fn a_taken_name_can_be_replaced_or_skipped() {
    for (resolution, expected) in [
        (Resolution::Overwrite, "alpha\n"),
        (Resolution::Skip, "other"),
    ] {
        let mut screen = Screen::new();
        write(screen.path("Music/alpha.txt"), "other");
        screen.select(&["alpha.txt"]);
        screen.key("ctrl+c");
        screen.go(screen.path("Music"));
        screen.key("ctrl+v");
        screen.send(Message::Dialog(DialogMessage::Resolve(resolution)));
        assert_eq!(read(&screen, "Music/alpha.txt"), expected);
        assert!(screen.app.jobs.is_empty());
    }
}

#[test]
fn escape_stops_a_job_that_asks() {
    let mut screen = Screen::new();
    write(screen.path("Music/alpha.txt"), "other");
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("ctrl+c");
    screen.go(screen.path("Music"));
    screen.key("ctrl+v");
    screen.key("escape");
    assert!(screen.app.jobs.is_empty() && screen.app.dialogs.is_empty());
    assert_eq!(read(&screen, "Music/alpha.txt"), "other");
    assert!(!exists(&screen, "Music/beta.txt"));
}

#[test]
fn files_go_to_the_other_pane() {
    let mut screen = Screen::new();
    screen.key("f3");
    screen.go(screen.path("Music"));
    screen.key("f6");
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("shift+f5");
    assert_eq!(read(&screen, "Music/alpha.txt"), "alpha\n");
    assert!(exists(&screen, "alpha.txt"));
    let other = screen.app.tab().other().unwrap();
    assert_eq!(other.len(), 2, "the other pane shows the copies");
}

#[test]
fn a_read_only_folder_refuses_new_files() {
    use std::os::unix::fs::PermissionsExt;
    let mut screen = Screen::new();
    let folder = screen.path("Music");
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    screen.go(&folder);
    if screen.app.pane().writable {
        return;
    }
    screen.key("ctrl+shift+n");
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.toasts()[0].ends_with("is read-only"));
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn copy_path_and_name_reach_the_clipboard() {
    use zestfiles_core::clipboard::Contents;
    let mut screen = Screen::new();
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("ctrl+shift+c");
    let expected = format!(
        "{}\n{}",
        screen.path("alpha.txt").display(),
        screen.path("beta.txt").display()
    );
    assert_eq!(
        *screen.app.env.clipboard.lock().unwrap(),
        Some(Contents::Text(expected))
    );
    screen.command(Command::CopyName);
    assert_eq!(
        *screen.app.env.clipboard.lock().unwrap(),
        Some(Contents::Text("alpha.txt\nbeta.txt".into()))
    );
}

#[test]
fn pasted_text_becomes_a_file() {
    use zestfiles_core::clipboard::Contents;
    let mut screen = Screen::new();
    *screen.app.env.clipboard.lock().unwrap() = Some(Contents::Text("a note".into()));
    screen.key("ctrl+v");
    assert_eq!(read(&screen, "Pasted text.txt"), "a note");
    assert_eq!(screen.selected(), ["Pasted text.txt"]);
}

#[test]
fn select_by_pattern_selects() {
    let mut screen = Screen::new();
    screen.key("ctrl+s");
    screen.send(Message::Dialog(DialogMessage::Text("*.txt".into())));
    screen.key("enter");
    assert_eq!(screen.selected(), ["alpha.txt", "beta.txt"]);
    screen.key("ctrl+shift+i");
    assert_eq!(
        screen.selected(),
        ["Documents", "Music", "Pictures", "gamma.md"]
    );
}

#[test]
fn moving_a_folder_into_itself_fails_without_damage() {
    let mut screen = Screen::new();
    let folder = screen.path("Documents");
    screen
        .app
        .start_job(zestfiles::app::effect::JobSpec::Transfer {
            action: DropAction::Move,
            sources: vec![folder.clone()],
            folder: folder.clone(),
        });
    screen.send(Message::Nothing);
    if let Some(Dialog::Failure { .. }) = screen.app.dialogs.last() {
        screen.key("escape");
    }
    assert_eq!(read(&screen, "Documents/letter.txt"), "Dear reader\n");
    assert!(!exists(&screen, "Documents/Documents"));
}
