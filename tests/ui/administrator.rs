use crate::chooser::{choosing, saving};
use crate::support::{Screen, plain, sample, write};
use iced::mouse::Button;
use std::fs::{self, Permissions};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use zestfiles::app::dialog::{Confirm, Dialog, DialogMessage, PropertiesPage};
use zestfiles::app::effect::{Effect, Env, JobSpec};
use zestfiles::app::folders::FolderMessage;
use zestfiles::app::ids;
use zestfiles::app::menu::MenuEntry;
use zestfiles::app::message::{DropAction, Message};
use zestfiles::ui::statusbar;
use zestfiles_core::administrator::{Caller, serve};
use zestfiles_core::config::Config;
use zestfiles_core::keymap::Command;
use zestfiles_core::ops::Resolution;

const READ_ONLY: u32 = 0o555;

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().mode() & 0o7777
}

fn helper(folders: Vec<PathBuf>, asked: Arc<AtomicUsize>) -> Caller {
    Caller::Within(Arc::new(move |link| {
        asked.fetch_add(1, Ordering::SeqCst);
        for folder in &folders {
            set_mode(folder, 0o755);
        }
        let input = link.try_clone().unwrap();
        let _ = serve(input, link, Vec::new());
        for folder in folders.iter().rev().filter(|folder| folder.exists()) {
            set_mode(folder, READ_ONLY);
        }
    }))
}

struct System {
    screen: Screen,
    asked: Arc<AtomicUsize>,
}

impl Drop for System {
    fn drop(&mut self) {
        for name in ["system/inner", "system"] {
            let path = self.screen.path(name);
            if path.is_dir() {
                set_mode(&path, 0o755);
            }
        }
    }
}

fn system_with(config: Config, change: impl FnOnce(&mut Env)) -> System {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = asked.clone();
    let mut screen = Screen::with_env(
        config,
        |home| {
            sample(home);
            write(home.join("system/one.conf"), "one");
            write(home.join("system/two.conf"), "two");
            write(home.join("system/inner/deep.conf"), "deep");
            write(home.join("own/one.conf"), "own");
            write(home.join("own/new.conf"), "new");
            set_mode(&home.join("system/inner"), READ_ONLY);
            set_mode(&home.join("system"), READ_ONLY);
        },
        |env| {
            let folders = ["system", "system/inner"].map(|name| env.home.join(name));
            env.administrator = Some(helper(folders.to_vec(), count));
            change(env);
        },
    );
    screen.go(screen.path("system"));
    System { screen, asked }
}

fn system() -> System {
    system_with(plain(), |_| {})
}

fn started() -> System {
    let mut system = system();
    system.screen.command(Command::Administrator);
    assert!(system.screen.app.pane().administrator);
    system.screen.app.toasts.clear();
    system
}

fn is_root() -> bool {
    fs::metadata("/proc/self").unwrap().uid() == 0
}

impl System {
    fn finish(&mut self) {
        self.screen
            .wait("the end of the task", |app| app.jobs.is_empty());
        self.screen.settle();
    }

    fn asked(&self) -> usize {
        self.asked.load(Ordering::SeqCst)
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.screen.path(name)).unwrap_or_default()
    }

    fn exists(&self, name: &str) -> bool {
        self.screen.path(name).symlink_metadata().is_ok()
    }

    fn transfer(&mut self, action: DropAction, names: &[&str], folder: &str) {
        let sources = names.iter().map(|name| self.screen.path(name)).collect();
        let folder = self.screen.path(folder);
        self.screen.app.start_job(JobSpec::Transfer {
            action,
            sources,
            folder,
        });
        self.screen.pump();
    }

    fn answer(&mut self, resolution: Resolution) {
        self.screen
            .wait("a question", |app| !app.dialogs.is_empty());
        self.screen
            .send(Message::Dialog(DialogMessage::Resolve(resolution)));
    }
}

fn entry(entries: &[MenuEntry], wanted: &str) -> Option<(bool, Option<bool>)> {
    entries.iter().find_map(|entry| match entry {
        MenuEntry::Item {
            label,
            enabled,
            checked,
            ..
        } if label == wanted => Some((*enabled, *checked)),
        _ => None,
    })
}

#[test]
fn a_read_only_folder_offers_the_mode() {
    if is_root() {
        return;
    }
    let mut system = system();
    let screen = &mut system.screen;
    screen.key("ctrl+shift+n");
    assert!(screen.app.dialogs.is_empty());
    assert!(screen.toasts()[0].ends_with("is read-only"));
    screen.click("As administrator");
    assert!(screen.app.pane().administrator);
    assert!(screen.is_shown(&statusbar::administrator_id()));
    assert!(!screen.is_shown(&statusbar::locked_id()));
    screen.click_id(statusbar::administrator_id());
    assert!(!screen.app.pane().administrator);
    screen.click_id(statusbar::locked_id());
    assert!(screen.app.pane().administrator);
    screen.command(Command::Administrator);
    assert!(!screen.app.pane().administrator);
    screen.select(&["one.conf"]);
    screen.key("f2");
    assert!(screen.app.pane().rename.is_none());
    assert_eq!(system.asked(), 0);
}

#[test]
fn the_menus_have_the_mode_where_it_helps() {
    if is_root() {
        return;
    }
    const TITLE: &str = "Act as administrator";
    let mut system = system();
    let screen = &mut system.screen;
    let paste = |screen: &Screen| entry(&screen.app.context_menu(), "New folder");
    assert_eq!(paste(screen), Some((false, None)));
    let offer = |screen: &Screen| entry(&screen.app.context_menu(), TITLE);
    assert_eq!(offer(screen), Some((true, Some(false))));
    screen.select(&["one.conf"]);
    assert_eq!(offer(screen), Some((true, Some(false))));
    assert!(entry(&screen.app.context_menu(), "Move to trash").is_some());
    screen.command(Command::Administrator);
    assert_eq!(offer(screen), Some((true, Some(true))));
    assert_eq!(entry(&screen.app.context_menu(), "Move to trash"), None);
    let delete = Command::Delete.title();
    assert_eq!(
        entry(&screen.app.context_menu(), delete),
        Some((true, None))
    );
    screen.command(Command::SelectNone);
    assert_eq!(paste(screen), Some((true, None)));
    let own = screen.path("own");
    screen.go(own);
    assert_eq!(offer(screen), None);
}

#[test]
fn new_items_are_made_named_and_deleted() {
    let mut system = started();
    system.screen.key("ctrl+shift+n");
    system.screen.key("ctrl+a");
    system.screen.write("made");
    system.screen.key("enter");
    system.finish();
    assert!(system.screen.app.dialogs.is_empty());
    assert!(system.screen.path("system/made").is_dir());
    assert_eq!(system.screen.selected(), ["made"]);
    assert_eq!(system.asked(), 1);

    system.screen.command(Command::NewFile);
    system.screen.key("ctrl+a");
    system.screen.write("text.txt");
    system.screen.key("enter");
    system.finish();
    assert_eq!(mode(&system.screen.path("system/text.txt")), 0o644);

    system.screen.select(&["text.txt"]);
    system.screen.key("f2");
    system.screen.key("ctrl+a");
    system.screen.write("other.txt");
    system.screen.key("enter");
    system.finish();
    assert!(system.exists("system/other.txt") && !system.exists("system/text.txt"));
    assert_eq!(system.screen.selected(), ["other.txt"]);

    system.screen.select(&["other.txt", "made"]);
    system.screen.key("delete");
    assert!(matches!(
        system.screen.app.dialogs.last(),
        Some(Dialog::Confirm(Confirm::Delete(paths))) if paths.len() == 2
    ));
    system.screen.key("enter");
    system.finish();
    assert_eq!(system.screen.names(), ["inner", "one.conf", "two.conf"]);
    assert_eq!(system.asked(), 4);
    assert!(system.screen.toasts().is_empty());
    assert!(system.screen.app.journal.undo_label().is_none());
    assert_eq!(
        fs::read_dir(system.screen.folder.path().join("trash/files")).map_or(0, Iterator::count),
        0
    );
}

#[test]
fn an_existing_name_is_told() {
    let mut system = started();
    system.screen.key("ctrl+shift+n");
    let Some(Dialog::New(new)) = system.screen.app.dialogs.last_mut() else {
        panic!("no question for a name");
    };
    new.name = "one.conf".into();
    system.screen.key("enter");
    system.finish();
    assert!(system.screen.toasts()[0].ends_with("one.conf already exists"));
    assert_eq!(system.read("system/one.conf"), "one");
}

#[test]
fn copies_ask_about_existing_files_before_the_password() {
    let mut system = started();
    let names = ["own/one.conf", "own/new.conf"];
    system.transfer(DropAction::Copy, &names, "system");
    system
        .screen
        .wait("a question", |app| !app.dialogs.is_empty());
    assert_eq!(system.asked(), 0);
    system.answer(Resolution::Overwrite);
    system.finish();
    assert_eq!(system.asked(), 1);
    assert_eq!(system.read("system/one.conf"), "own");
    assert_eq!(system.read("system/new.conf"), "new");
    assert_eq!(system.read("own/one.conf"), "own");

    system.transfer(DropAction::Move, &["own/one.conf"], "system");
    system.answer(Resolution::KeepBoth);
    system.finish();
    assert_eq!(system.read("system/one (2).conf"), "own");
    assert!(!system.exists("own/one.conf"));

    system.transfer(DropAction::Move, &["system/two.conf"], "own");
    system.finish();
    assert_eq!(system.read("own/two.conf"), "two");
    assert!(!system.exists("system/two.conf"));
    assert_eq!(system.asked(), 3);
    assert!(system.screen.toasts().is_empty());
}

#[test]
fn a_copy_out_of_the_folder_needs_no_password() {
    let mut system = started();
    system.transfer(DropAction::Copy, &["system/two.conf"], "own");
    system.finish();
    assert_eq!(system.read("own/two.conf"), "two");
    assert_eq!(system.asked(), 0);
}

#[test]
fn the_clipboard_is_pasted_as_administrator() {
    let mut system = started();
    system.screen.app.pane_mut().administrator = false;
    let own = system.screen.path("own");
    system.screen.go(own);
    system.screen.select(&["new.conf"]);
    system.screen.key("ctrl+x");
    let folder = system.screen.path("system");
    system.screen.go(folder);
    system.screen.command(Command::Administrator);
    system.screen.key("ctrl+v");
    system.finish();
    assert_eq!(system.read("system/new.conf"), "new");
    assert!(!system.exists("own/new.conf"));
    assert!(system.screen.app.clipboard.is_none());
    assert_eq!(system.asked(), 1);
}

#[test]
fn several_files_are_renamed_and_gathered() {
    let mut system = started();
    system.screen.select(&["one.conf", "two.conf"]);
    system.screen.key("f2");
    let Some(Dialog::BulkRename(rename)) = system.screen.app.dialogs.last_mut() else {
        panic!("no form for several names");
    };
    let names: Vec<String> = rename
        .previews
        .iter()
        .map(|item| item.old.clone())
        .collect();
    for (preview, name) in rename.previews.iter_mut().zip(names.iter().rev()) {
        preview.new.clone_from(name);
    }
    system
        .screen
        .dispatch(Message::Dialog(DialogMessage::Submit));
    system.finish();
    assert_eq!(system.read("system/one.conf"), "two");
    assert_eq!(system.read("system/two.conf"), "one");

    system.screen.select(&["one.conf", "two.conf"]);
    system.screen.command(Command::NewFolderWithSelection);
    system.screen.key("ctrl+a");
    system.screen.write("both");
    system.screen.key("enter");
    system.finish();
    assert_eq!(system.screen.names(), ["both", "inner"]);
    assert_eq!(system.read("system/both/one.conf"), "two");
    assert_eq!(system.asked(), 2);
}

#[test]
fn duplicates_and_archives_are_made_and_unpacked_in_the_folder() {
    let mut system = started();
    system.screen.select(&["one.conf"]);
    system.screen.command(Command::Duplicate);
    system.finish();
    assert_eq!(system.read("system/one (2).conf"), "one");

    system.screen.select(&["one.conf", "inner"]);
    system.screen.command(Command::Compress);
    system.screen.key("ctrl+a");
    system.screen.write("both");
    system.screen.key("enter");
    system.finish();
    assert!(
        system.exists("system/both.zip"),
        "{:?}",
        system.screen.toasts()
    );

    system.screen.select(&["both.zip"]);
    system.screen.command(Command::ExtractHere);
    system.finish();
    assert_eq!(system.read("system/both/one.conf"), "one");
    assert_eq!(system.read("system/both/inner/deep.conf"), "deep");
    system.screen.select(&["both.zip"]);
    system.screen.command(Command::ExtractToFolder);
    system.finish();
    assert_eq!(system.read("system/both (2)/one.conf"), "one");
    assert_eq!(system.asked(), 4);
    let staging = &system.screen.app.env.staging;
    assert_eq!(fs::read_dir(staging).unwrap().count(), 0);
}

#[test]
fn an_archive_is_not_moved_to_the_trash_as_administrator() {
    let mut system = started();
    system.screen.select(&["one.conf"]);
    system.screen.command(Command::Compress);
    system.screen.key("ctrl+a");
    system.screen.write("single");
    system.screen.key("enter");
    system.finish();
    let asked = system.asked();
    system.screen.select(&["single.zip"]);
    let entries = system.screen.app.context_menu();
    let offers = |command: Command| {
        entries.iter().any(|entry| {
            matches!(entry, MenuEntry::Item { message: Message::Command(known), .. } if *known == command)
        })
    };
    assert!(offers(Command::ExtractHere) && !offers(Command::ExtractAndTrash));
    system.screen.command(Command::ExtractAndTrash);
    system.finish();
    assert!(system.exists("system/single.zip") && !system.exists("system/one (2).conf"));
    assert_eq!(system.asked(), asked);
    assert!(system.screen.toasts()[0].starts_with("This cannot be done as administrator"));
}

#[test]
fn an_archive_with_one_item_gets_no_folder_of_its_own() {
    let mut system = started();
    system.screen.select(&["one.conf"]);
    system.screen.command(Command::Compress);
    system.screen.key("ctrl+a");
    system.screen.write("single");
    system.screen.key("enter");
    system.finish();
    system.screen.select(&["single.zip"]);
    system.screen.command(Command::ExtractHere);
    system.finish();
    assert_eq!(system.read("system/one (2).conf"), "one");
    assert!(!system.exists("system/single"));
}

#[test]
fn pasted_text_becomes_a_readable_file() {
    let mut system = started();
    *system.screen.app.env.clipboard.lock().unwrap() =
        Some(zestfiles_core::clipboard::Contents::Text("pasted".into()));
    system.screen.app.clipboard = None;
    system.screen.key("ctrl+v");
    system.finish();
    assert_eq!(system.read("system/Pasted text.txt"), "pasted");
    assert_eq!(mode(&system.screen.path("system/Pasted text.txt")), 0o644);
}

#[test]
fn owner_group_and_permissions_can_be_changed() {
    let mut system = started();
    system.screen.select(&["one.conf"]);
    system.screen.command(Command::Properties);
    system
        .screen
        .send(Message::Dialog(DialogMessage::PropertiesPage(
            PropertiesPage::Permissions,
        )));
    let Some(Dialog::Properties(state)) = system.screen.app.dialogs.last() else {
        panic!("no properties");
    };
    assert_eq!(state.locked, None);
    let accounts = state.accounts.clone().unwrap();
    assert!(accounts.users.iter().any(|user| user.id == 0));
    assert!(accounts.groups.iter().any(|group| group.id == 0));
    assert!(system.screen.shows("Owned by") && system.screen.shows("Belongs to"));
    system
        .screen
        .send(Message::Dialog(DialogMessage::Octal("0600".into())));
    system.screen.click("Apply");
    system.finish();
    assert_eq!(mode(&system.screen.path("system/one.conf")), 0o600);
    assert_eq!(system.asked(), 1);

    if is_root() {
        return;
    }
    system.screen.select(&["one.conf"]);
    system.screen.command(Command::Properties);
    system
        .screen
        .send(Message::Dialog(DialogMessage::Owner(Some(0))));
    system.screen.key("enter");
    system.finish();
    assert_eq!(system.asked(), 2);
    assert!(system.screen.toasts()[0].contains("one.conf"));
}

#[test]
fn files_of_others_say_how_to_change_them() {
    if is_root() || fs::metadata("/etc/hostname").is_err() {
        return;
    }
    let mut screen = Screen::new();
    let entry = zestfiles_core::entry::read("/etc/hostname").unwrap();
    screen.app.open_properties(vec![entry]);
    let Some(Dialog::Properties(state)) = screen.app.dialogs.last() else {
        panic!("no properties");
    };
    assert!(
        state
            .locked
            .as_ref()
            .unwrap()
            .contains("Act as administrator")
    );
    assert!(state.accounts.is_none());
}

#[test]
fn the_mode_ends_in_a_folder_of_the_user() {
    if is_root() {
        return;
    }
    let mut system = started();
    let screen = &mut system.screen;
    screen.key("f5");
    assert!(screen.app.pane().administrator, "after reading again");
    screen.open_file("inner");
    assert!(screen.app.pane().administrator, "in a read-only folder");
    screen.key("backspace");
    screen.command(Command::Home);
    assert!(!screen.app.pane().administrator, "at home");
    screen.go(screen.path("system"));
    assert!(!screen.app.pane().administrator, "back again");
    screen.command(Command::Administrator);
    screen.command(Command::NewTab);
    assert!(!screen.app.pane().administrator, "in a new tab");
}

#[test]
fn only_the_folder_of_the_mode_is_changed_as_administrator() {
    let mut system = system();
    let home = system.screen.home();
    system.screen.go(home);
    system.screen.command(Command::Administrator);
    system.transfer(DropAction::Copy, &["alpha.txt"], "own");
    system.finish();
    assert_eq!(system.read("own/alpha.txt"), "alpha\n");
    assert_eq!(system.asked(), 0, "a folder of the user inside");
    if is_root() {
        return;
    }
    system.transfer(DropAction::Copy, &["alpha.txt"], "system");
    system.finish();
    assert_eq!(system.read("system/alpha.txt"), "alpha\n");
    assert_eq!(system.asked(), 1, "a read-only folder inside");
}

#[test]
fn a_denied_task_can_be_run_as_administrator() {
    if is_root() {
        return;
    }
    let mut system = system();
    system.transfer(DropAction::Copy, &["own/new.conf"], "system");
    system.screen.wait("the end", |app| {
        app.jobs.is_empty() || !app.dialogs.is_empty()
    });
    if !system.screen.app.dialogs.is_empty() {
        system.screen.key("enter");
    }
    system.finish();
    assert!(!system.exists("system/new.conf"));
    system.screen.click("As administrator");
    system.finish();
    assert_eq!(system.read("system/new.conf"), "new");

    let doomed = vec![
        system.screen.path("system/inner"),
        system.screen.path("own"),
    ];
    system.screen.app.start_job(JobSpec::Delete(doomed));
    system.screen.pump();
    while !system.screen.app.jobs.is_empty() {
        system.screen.wait("an answer or the end", |app| {
            app.jobs.is_empty() || !app.dialogs.is_empty()
        });
        if !system.screen.app.dialogs.is_empty() {
            system.screen.key("enter");
        }
    }
    system.screen.settle();
    assert!(system.exists("system/inner") && !system.exists("own"));
    system.screen.click("As administrator");
    system.finish();
    assert!(!system.exists("system/inner"));
    assert_eq!(system.asked(), 2);
}

#[test]
fn a_refused_password_changes_nothing_and_is_told() {
    for (script, expected) in [
        ("exit 126", "was cancelled"),
        ("exit 127", "The administrator rights were not given"),
        (
            "echo 'Error executing command: No authentication agent found.' >&2; exit 127",
            "hyprpolkitagent",
        ),
    ] {
        let mut system = system_with(plain(), |env| {
            env.administrator = Some(Caller::with(["sh", "-c", script].map(Into::into)));
        });
        system.screen.command(Command::Administrator);
        system.screen.app.toasts.clear();
        system.transfer(DropAction::Copy, &["own/new.conf"], "system");
        system.finish();
        let told = system.screen.toasts().join(" ");
        assert!(told.contains(expected), "{told}");
        assert!(!system.exists("system/new.conf"));
        assert!(system.screen.app.pane().administrator);
    }
}

#[test]
fn a_task_is_stopped_while_the_password_is_asked() {
    let mut system = system_with(plain(), |env| {
        let waits = ["sh", "-c", "exec sleep 600"];
        env.administrator = Some(Caller::with(waits.map(Into::into)));
    });
    system.screen.command(Command::Administrator);
    system.transfer(DropAction::Copy, &["own/new.conf"], "system");
    assert_eq!(
        system.screen.app.jobs[0].title,
        "Copy “new.conf” to system as administrator"
    );
    system.screen.app.jobs[0].control.cancel();
    system.finish();
    assert!(!system.exists("system/new.conf"));
}

#[test]
fn a_program_that_others_can_change_is_not_started() {
    let mut system = system_with(plain(), |env| env.administrator = None);
    if is_root() {
        return;
    }
    system.screen.command(Command::Administrator);
    assert!(!system.screen.app.pane().administrator);
    assert!(system.screen.toasts()[0].contains("installed by a package"));
}

#[test]
fn servers_and_the_trash_have_no_mode() {
    let mut system = system();
    let server = system.screen.path("own");
    system.screen.network.remote("own");
    system.screen.go(&server);
    system.screen.command(Command::Administrator);
    assert!(!system.screen.app.pane().administrator);
    assert!(system.screen.toasts()[0].contains("Only folders on this computer"));
    system.screen.app.toasts.clear();
    system.screen.send(Message::Go(
        zestfiles::app::message::OpenIn::Here,
        zestfiles_core::nav::Location::Trash,
    ));
    system.screen.command(Command::Administrator);
    assert!(!system.screen.app.pane().administrator);
}

#[test]
fn a_task_without_a_way_as_administrator_says_so() {
    let mut system = started();
    system.screen.app.start_job(JobSpec::Download {
        address: "https://example.org/x".into(),
        folder: system.screen.path("system"),
        picture: None,
    });
    assert!(system.screen.app.jobs.is_empty());
    assert!(system.screen.toasts()[0].contains("cannot be done as administrator"));
    assert!(!system.screen.did(|effect| matches!(
        effect,
        Effect::Job {
            spec: JobSpec::Download { .. },
            ..
        }
    )));
}

fn dropped(administrator: bool) -> System {
    let mut system = system();
    system.screen.command(Command::SplitView);
    let own = system.screen.path("own");
    system.screen.go(own);
    let screen = &mut system.screen;
    let other = screen.app.tab().other().unwrap().id;
    screen.app.find_pane_mut(other).unwrap().administrator = administrator;
    let from = screen.file_point("new.conf");
    let target = screen.bounds(ids::files(other)).center();
    screen.move_to(from);
    screen.press(Button::Left);
    screen.move_to(iced::Point::new(from.x + 30.0, from.y + 30.0));
    screen.move_to(target);
    screen.release(Button::Left);
    screen.pump();
    system
}

#[test]
fn a_drop_on_the_folder_is_accepted_in_the_mode() {
    if is_root() {
        return;
    }
    let mut system = dropped(false);
    system
        .screen
        .wait("a question", |app| !app.dialogs.is_empty());
    system.screen.key("escape");
    system.finish();
    assert_eq!(system.asked(), 0);
    assert!(!system.exists("system/new.conf"));

    let mut system = dropped(true);
    system.finish();
    assert_eq!(system.read("system/new.conf"), "new");
    assert_eq!(system.asked(), 1);
}

#[test]
fn staging_folders_of_ended_programs_are_removed() {
    let mut system = started();
    let staging = system.screen.app.env.staging.clone();
    let own = staging.join(format!("{}-999", std::process::id()));
    for (folder, name) in [(staging.join("4194305-1"), "old"), (own.clone(), "mine")] {
        write(folder.join("inner").join(name), "x");
        set_mode(&folder.join("inner"), READ_ONLY);
    }
    system.screen.select(&["one.conf"]);
    system.screen.command(Command::Compress);
    system.screen.key("enter");
    system.finish();
    assert!(!staging.join("4194305-1").exists());
    assert!(own.join("inner/mine").exists());
    set_mode(&own.join("inner"), 0o755);
}

#[test]
fn a_folder_of_the_tree_is_renamed_as_administrator() {
    let mut system = started();
    let inner = system.screen.path("system/inner");
    system
        .screen
        .send(Message::Folder(FolderMessage::Rename(inner)));
    system.screen.key("ctrl+a");
    system.screen.write("outer");
    system.screen.key("enter");
    system.finish();
    assert!(system.screen.app.dialogs.is_empty());
    assert!(!system.exists("system/inner"));
    assert_eq!(system.read("system/outer/deep.conf"), "deep");
    assert_eq!(system.asked(), 1);
}

#[test]
fn file_dialogs_of_other_programs_do_not_offer_the_mode() {
    if is_root() {
        return;
    }
    let mut screen = choosing(saving("new.txt"));
    let folder = screen.path("Music");
    set_mode(&folder, READ_ONLY);
    screen.go(&folder);
    assert!(!screen.app.pane().writable);
    screen.key("ctrl+shift+n");
    assert!(!screen.shows("As administrator"));
    screen.command(Command::Administrator);
    assert!(!screen.app.pane().administrator);
    assert_eq!(
        entry(&screen.app.context_menu(), "Act as administrator"),
        None
    );
    set_mode(&folder, 0o755);
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn pictures() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pictures");
    fs::create_dir_all(&folder).unwrap();
    for theme in ["dark", "light"] {
        let mut config = plain();
        config.appearance.theme = theme.into();
        let mut system = system_with(config, |_| {});
        system.screen.key("ctrl+shift+n");
        system
            .screen
            .picture(folder.join(format!("administrator-offer-{theme}.png")));
        system.screen.click("As administrator");
        system.screen.app.toasts.clear();
        system.screen.menu_on_background();
        system
            .screen
            .picture(folder.join(format!("administrator-menu-{theme}.png")));
        system.screen.key("escape");
        system.screen.select(&["inner"]);
        system.screen.command(Command::Properties);
        system
            .screen
            .send(Message::Dialog(DialogMessage::PropertiesPage(
                PropertiesPage::Permissions,
            )));
        system
            .screen
            .picture(folder.join(format!("administrator-owner-{theme}.png")));
    }
}
