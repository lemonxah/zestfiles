use crate::support::{PATIENCE, Screen, plain, sample, write};
use iced::mouse::Button;
use iced::{Color, Point, Rectangle};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use zestfiles::app::dialog::{Dialog, DialogMessage, PreferencesPage};
use zestfiles::app::effect::{Effect, JobSpec, Runtime};
use zestfiles::app::menu::MenuEntry;
use zestfiles::app::message::{Loaded, Message, PaneMessage};
use zestfiles::app::tags::{TagDialog, TagForm, TagMessage, colour_id, swatch_id};
use zestfiles::app::{App, ids};
use zestfiles::ui::tags::{colour, paint};
use zestfiles_core::Control;
use zestfiles_core::config::{self, Config, Section};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::tags::{Colour, Tag, Tags};
use zestfiles_core::trash::Trash;

const ATTRIBUTE: &str = "user.xdg.tags";

fn stored(path: &Path) -> Option<Vec<u8>> {
    xattr::get(path, ATTRIBUTE).unwrap()
}

fn text(path: &Path) -> String {
    String::from_utf8(stored(path).unwrap_or_default()).unwrap()
}

fn put(path: &Path, value: impl AsRef<[u8]>) {
    xattr::set(path, ATTRIBUTE, value.as_ref()).unwrap();
}

fn tag(name: &str, colour: &str) -> Tag {
    Tag {
        name: name.into(),
        colour: Colour::parse(colour).unwrap(),
    }
}

fn own() -> Config {
    let mut config = plain();
    config.interface.sections = vec![Section::Tags];
    config.tags = Tags(vec![tag("red", "red"), tag("to do", "#3daee9")]);
    config
}

fn tagged(config: Config, files: &[(&str, &[u8])]) -> Option<Screen> {
    let folder = tempfile::tempdir().unwrap();
    if xattr::set(folder.path(), ATTRIBUTE, b"x").is_err() {
        eprintln!("skipped: no extended attributes here");
        return None;
    }
    Some(Screen::with(config, |home| {
        sample(home);
        for (name, value) in files {
            put(&home.join(name), value);
        }
    }))
}

fn labels(app: &App) -> Vec<(String, Option<bool>)> {
    let menu = app.menu.as_ref().expect("an open menu");
    let find = |entries: &[MenuEntry]| {
        entries.iter().find_map(|entry| match entry {
            MenuEntry::Submenu { label, entries, .. } if label == "Tags" => Some(entries.clone()),
            _ => None,
        })
    };
    find(&menu.entries)
        .expect("a menu of tags")
        .iter()
        .map(|entry| match entry {
            MenuEntry::Item { label, checked, .. } => (label.clone(), *checked),
            _ => ("-".into(), None),
        })
        .collect()
}

fn names(app: &App) -> Vec<String> {
    app.config.tags.iter().map(|tag| tag.name.clone()).collect()
}

fn in_file(screen: &Screen) -> Tags {
    let (config, warnings) = config::load(&screen.app.env.config_file).unwrap();
    assert_eq!(warnings, [""; 0]);
    config.tags
}

fn form(screen: &Screen) -> &TagForm {
    match screen.app.dialogs.last() {
        Some(Dialog::Tag(TagDialog::Edit(form))) => form,
        other => panic!("no form of a tag: {other:?}"),
    }
}

fn sidebar_menu(screen: &mut Screen, label: &str) {
    screen.right_click(label);
    assert!(screen.app.menu.is_some());
}

fn replace(screen: &mut Screen, id: iced::widget::Id, text: &str) {
    screen.click_id(id);
    screen.key("ctrl+a");
    screen.key("backspace");
    screen.write(text);
}

fn press(screen: &mut Screen, setting: &str) {
    let id = ids::setting(&format!("tags:{setting}"));
    let window = screen.app.window;
    screen.move_to(Point::new(window.width / 2.0, window.height / 2.0));
    for _ in 0..200 {
        let known = id.clone();
        let (bounds, visible) = screen
            .find_all(move |candidate| {
                (candidate.id() == Some(&known))
                    .then(|| (candidate.bounds(), candidate.visible_bounds()))
            })
            .first()
            .copied()
            .unwrap_or_else(|| panic!("{setting} is not on the page"));
        if let Some(visible) = visible
            && visible.height >= bounds.height - 0.5
        {
            screen.click_at(visible.center(), Button::Left);
            return;
        }
        screen.wheel(-0.5);
    }
    panic!("{setting} is never visible");
}

fn close_to(one: Color, other: Color) -> bool {
    let near = |one: f32, other: f32| (one - other).abs() < 0.02;
    near(one.r, other.r) && near(one.g, other.g) && near(one.b, other.b)
}

#[test]
fn tags_of_the_settings_file_are_used_and_followed() {
    let Some(mut screen) = tagged(own(), &[("alpha.txt", b"to do")]) else {
        return;
    };
    assert!(screen.shows("Red") && screen.shows("to do"));
    assert!(!screen.shows("Orange"));
    screen.menu_on("alpha.txt");
    assert_eq!(
        labels(&screen.app),
        [
            ("Red".into(), Some(false)),
            ("to do".into(), Some(true)),
            ("-".into(), None),
            ("New tag…".into(), None),
        ]
    );
    screen.key("escape");
    write(
        &screen.app.env.config_file,
        "[interface]\nsections = [\"tags\"]\n\n[[tags]]\nname = \"仕事\"\ncolour = \"green\"\n",
    );
    screen.send(Message::Loaded(Loaded::Changed(vec![
        screen.app.env.config_file.clone(),
    ])));
    screen.wait("the new tags", |app| names(app) == ["仕事"]);
    assert!(screen.shows("仕事") && !screen.shows("Red"));
    screen.menu_on("alpha.txt");
    assert_eq!(
        labels(&screen.app),
        [
            ("仕事".into(), Some(false)),
            ("-".into(), None),
            ("to do".into(), Some(true)),
            ("-".into(), None),
            ("New tag…".into(), None),
        ]
    );
}

#[test]
fn a_tag_goes_on_all_selected_files_and_off_again() {
    let files: &[(&str, &[u8])] = &[("alpha.txt", b"\xff, a b ,red"), ("beta.txt", b"x")];
    let Some(mut screen) = tagged(own(), files) else {
        return;
    };
    let (alpha, beta) = (screen.path("alpha.txt"), screen.path("beta.txt"));
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.menu_on("alpha.txt");
    assert_eq!(labels(&screen.app)[0], ("Red".into(), Some(false)));
    screen.choose("Red");
    assert_eq!(stored(&alpha).unwrap(), b"\xff, a b ,red");
    assert_eq!(text(&beta), "x,red");
    screen.menu_on("alpha.txt");
    assert_eq!(labels(&screen.app)[0], ("Red".into(), Some(true)));
    screen.choose("Red");
    assert_eq!(stored(&alpha).unwrap(), b"\xff, a b ");
    assert_eq!(text(&beta), "x");
    assert_eq!(screen.toasts(), [""; 0]);
    screen.key("ctrl+z");
    screen.wait("the tag to come back", |app| app.jobs.is_empty());
    assert_eq!(stored(&alpha).unwrap(), b"\xff, a b ,red");
    assert_eq!(text(&beta), "x,red");
    assert_eq!(screen.app.pane().tags[&beta], ["x", "red"]);
    screen.key("ctrl+z");
    screen.wait("the first tags", |app| app.jobs.is_empty());
    assert_eq!(text(&beta), "x");
    assert_eq!(screen.app.pane().tags[&beta], ["x"]);
    screen.command(Command::Redo);
    screen.wait("the tag again", |app| app.jobs.is_empty());
    assert_eq!(text(&beta), "x,red");
}

#[test]
fn tags_of_other_programs_are_shown_and_can_be_taken_off() {
    let files: &[(&str, &[u8])] = &[("alpha.txt", b"Projekt \xc3\x9c,red"), ("beta.txt", b"red")];
    let mut config = own();
    config.interface.preview = true;
    let Some(mut screen) = tagged(config, files) else {
        return;
    };
    screen.click_file("alpha.txt");
    assert!(screen.shows("Projekt Ü"));
    assert_eq!(colour(&screen.app, "Projekt Ü"), screen.app.style.muted);
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.menu_on("alpha.txt");
    assert!(labels(&screen.app).contains(&("Projekt Ü".into(), Some(false))));
    screen.key("escape");
    screen.select(&["alpha.txt"]);
    screen.menu_on("alpha.txt");
    assert!(labels(&screen.app).contains(&("Projekt Ü".into(), Some(true))));
    screen.choose("Projekt Ü");
    assert_eq!(text(&screen.path("alpha.txt")), "red");
    assert!(!screen.shows("Projekt Ü"));
    assert_eq!(names(&screen.app), ["red", "to do"]);
}

#[test]
fn a_new_tag_is_made_from_the_menu_and_put_on_the_files() {
    let Some(mut screen) = tagged(own(), &[("alpha.txt", b"mine")]) else {
        return;
    };
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.menu_on("alpha.txt");
    screen.choose("New tag…");
    assert!(screen.shows("New tag for 2 items"));
    assert!(screen.has_focus(&ids::dialog()));
    screen.key("enter");
    assert_eq!(names(&screen.app).len(), 2);
    screen.write("Größe L");
    screen.click_id(swatch_id(Colour::Purple));
    assert_eq!(form(&screen).colour, "purple");
    screen.click("Create");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(screen.app.config.tags[2], tag("Größe L", "purple"));
    assert_eq!(in_file(&screen), screen.app.config.tags);
    assert_eq!(text(&screen.path("alpha.txt")), "mine,Größe L");
    assert_eq!(text(&screen.path("beta.txt")), "Größe L");
    assert_eq!(stored(&screen.path("gamma.md")), None);
    let row = screen.text_at("Größe L");
    let area = Rectangle {
        x: row.x - 30.0,
        width: 28.0,
        ..row
    };
    let wanted = paint(screen.app.style, Colour::Purple);
    assert!(
        screen
            .colours(area)
            .into_iter()
            .any(|shown| close_to(shown, wanted))
    );
}

#[test]
fn names_and_colours_that_cannot_be_used_say_why() {
    let Some(mut screen) = tagged(own(), &[]) else {
        return;
    };
    screen.menu_on("alpha.txt");
    screen.choose("New tag…");
    for (name, reason) in [
        ("a,b", "commas separate the tags"),
        ("to do", "already a tag named “to do”"),
        ("Red", "already a tag named “Red”"),
        (&"ü".repeat(128), "needs 256 bytes and 255"),
    ] {
        replace(&mut screen, ids::dialog(), name);
        assert!(screen.shows_part(reason), "{name}: {:?}", screen.texts());
        screen.key("enter");
        screen.click("Create");
        assert_eq!(names(&screen.app), ["red", "to do"]);
        assert_eq!(screen.app.dialogs.len(), 1);
    }
    replace(&mut screen, ids::dialog(), "fine");
    replace(&mut screen, colour_id(), "pinkish");
    assert!(screen.shows_part("“pinkish” is not a colour"));
    screen.key("enter");
    assert_eq!(names(&screen.app).len(), 2);
    replace(&mut screen, colour_id(), "3DAEE9");
    screen.key("enter");
    assert_eq!(screen.app.config.tags[2], tag("fine", "#3daee9"));
    assert_eq!(text(&screen.path("alpha.txt")), "fine");
}

#[test]
fn a_tag_is_renamed_on_the_files_from_the_sidebar() {
    let files: &[(&str, &[u8])] = &[
        ("alpha.txt", b"\xff,to do,x"),
        ("Documents/letter.txt", b"to do"),
        ("beta.txt", b"to do list"),
    ];
    let Some(mut screen) = tagged(own(), files) else {
        return;
    };
    screen.click("to do");
    assert_eq!(screen.names().len(), 2);
    sidebar_menu(&mut screen, "to do");
    screen.choose("Edit tag…");
    assert_eq!(form(&screen).name, "to do");
    assert!(!screen.shows("Rename it on the files"));
    screen.write("done");
    assert!(screen.shows("Rename it on the files"));
    replace(&mut screen, colour_id(), "green");
    screen.key("enter");
    screen.wait("the job", |app| app.jobs.is_empty());
    assert_eq!(
        in_file(&screen).0,
        [tag("red", "red"), tag("done", "green")]
    );
    assert_eq!(stored(&screen.path("alpha.txt")).unwrap(), b"\xff,done,x");
    assert_eq!(text(&screen.path("Documents/letter.txt")), "done");
    assert_eq!(text(&screen.path("beta.txt")), "to do list");
    assert_eq!(*screen.app.pane().location(), Location::Tag("done".into()));
    assert_eq!(screen.names().len(), 2);
    assert_eq!(
        screen.toasts(),
        ["“to do” was renamed to “done” on 2 items"]
    );
}

#[test]
fn a_rename_can_leave_the_files_alone() {
    let Some(mut screen) = tagged(own(), &[("alpha.txt", b"to do")]) else {
        return;
    };
    sidebar_menu(&mut screen, "to do");
    screen.choose("Edit tag…");
    screen.write("done");
    screen.click("Rename it on the files");
    screen.click("Save");
    assert_eq!(names(&screen.app), ["red", "done"]);
    assert_eq!(text(&screen.path("alpha.txt")), "to do");
    assert!(!screen.did(|effect| matches!(effect, Effect::Job { .. })));
}

#[test]
fn a_new_colour_needs_no_work_on_files() {
    let Some(mut screen) = tagged(own(), &[("alpha.txt", b"red")]) else {
        return;
    };
    sidebar_menu(&mut screen, "Red");
    screen.choose("Edit tag…");
    assert_eq!(form(&screen).name, "Red");
    screen.click_id(swatch_id(Colour::Blue));
    screen.click("Save");
    assert_eq!(in_file(&screen)[0], tag("red", "blue"));
    assert_eq!(text(&screen.path("alpha.txt")), "red");
    assert!(!screen.did(|effect| matches!(effect, Effect::Job { .. })));
    assert_eq!(
        colour(&screen.app, "red"),
        paint(screen.app.style, Colour::Blue)
    );
}

#[test]
fn a_removed_tag_stays_on_the_files_unless_chosen() {
    let files: &[(&str, &[u8])] = &[("alpha.txt", b"to do,x"), ("Documents/letter.txt", b"red")];
    let Some(mut screen) = tagged(own(), files) else {
        return;
    };
    sidebar_menu(&mut screen, "to do");
    screen.choose("Remove tag…");
    assert!(screen.shows("Remove the tag “to do”?"));
    assert!(screen.shows_part("Files that have it keep it"));
    assert_eq!(names(&screen.app).len(), 2);
    screen.key("escape");
    assert_eq!(names(&screen.app).len(), 2);
    sidebar_menu(&mut screen, "to do");
    screen.choose("Remove tag…");
    screen.click("Remove");
    assert_eq!(names(&screen.app), ["red"]);
    assert_eq!(text(&screen.path("alpha.txt")), "to do,x");
    sidebar_menu(&mut screen, "Red");
    screen.choose("Remove tag…");
    screen.click("Remove it from the files");
    assert!(screen.shows_part("Files in other places keep it"));
    screen.click("Remove");
    screen.wait("the job", |app| app.jobs.is_empty());
    assert_eq!(stored(&screen.path("Documents/letter.txt")), None);
    assert_eq!(text(&screen.path("alpha.txt")), "to do,x");
    assert_eq!(screen.toasts(), ["“Red” was removed from 1 item"]);
    screen.key("ctrl+z");
    screen.wait("the tag to come back", |app| app.jobs.is_empty());
    assert_eq!(text(&screen.path("Documents/letter.txt")), "red");
    assert_eq!(names(&screen.app), [""; 0]);
    assert_eq!(in_file(&screen), Tags(Vec::new()));
    screen.click("New tag");
    screen.write("first");
    screen.key("enter");
    assert_eq!(in_file(&screen).0, [tag("first", "red")]);
}

#[test]
fn files_in_open_folders_outside_the_home_folder_are_changed_too() {
    let Some(mut screen) = tagged(own(), &[]) else {
        return;
    };
    let outside = screen.folder.path().canonicalize().unwrap().join("outside");
    write(outside.join("seen/a"), "");
    write(outside.join("other/b"), "");
    put(&outside.join("seen/a"), "red");
    put(&outside.join("other/b"), "red");
    screen.go(outside.join("seen"));
    sidebar_menu(&mut screen, "Red");
    screen.choose("Remove tag…");
    screen.click("Remove it from the files");
    screen.click("Remove");
    screen.wait("the job", |app| app.jobs.is_empty());
    assert_eq!(stored(&outside.join("seen/a")), None);
    assert_eq!(text(&outside.join("other/b")), "red");
    assert!(screen.did(|effect| matches!(
        effect,
        Effect::Job { spec: JobSpec::Retag { known, .. }, .. } if known.len() == 1
    )));
}

#[test]
fn the_preferences_edit_the_list() {
    let Some(mut screen) = tagged(own(), &[("alpha.txt", b"red")]) else {
        return;
    };
    screen.command(Command::Preferences);
    screen.send(Message::Dialog(DialogMessage::PreferencesPage(
        PreferencesPage::Sidebar,
    )));
    press(&mut screen, "1:up");
    assert_eq!(names(&screen.app), ["to do", "red"]);
    press(&mut screen, "0:down");
    assert_eq!(names(&screen.app), ["red", "to do"]);
    press(&mut screen, "add");
    screen.write("العمل");
    screen.key("enter");
    assert_eq!(names(&screen.app), ["red", "to do", "العمل"]);
    assert!(matches!(
        screen.app.dialogs.as_slice(),
        [Dialog::Preferences(_)]
    ));
    press(&mut screen, "1:edit");
    screen.write("later");
    screen.click("Save");
    press(&mut screen, "0:remove");
    screen.click("Remove");
    screen.wait("the job", |app| app.jobs.is_empty());
    assert_eq!(names(&screen.app), ["later", "العمل"]);
    assert_eq!(in_file(&screen), screen.app.config.tags);
    assert_eq!(text(&screen.path("alpha.txt")), "red");
    assert_eq!(screen.app.dialogs.len(), 1);
}

#[test]
fn a_list_of_tagged_files_follows_the_menu() {
    let files: &[(&str, &[u8])] = &[("alpha.txt", b"red,to do"), ("beta.txt", b"red")];
    let Some(mut screen) = tagged(own(), files) else {
        return;
    };
    screen.click("Red");
    assert_eq!(screen.names(), ["alpha.txt", "beta.txt"]);
    screen.menu_on("alpha.txt");
    screen.choose("Red");
    assert_eq!(screen.names(), ["beta.txt"]);
    assert_eq!(text(&screen.path("alpha.txt")), "to do");
    screen.key("ctrl+z");
    screen.wait("the file to come back", |app| app.jobs.is_empty());
    assert_eq!(screen.names(), ["alpha.txt", "beta.txt"]);
}

#[test]
fn a_list_of_tagged_files_gets_the_files_tagged_in_the_other_pane() {
    let Some(mut screen) = tagged(own(), &[("alpha.txt", b"red")]) else {
        return;
    };
    screen.click("Red");
    screen.command(Command::SplitView);
    screen.go(screen.home());
    screen.menu_on("gamma.md");
    screen.choose("Red");
    let [list, folder] = screen.app.tab().panes.as_slice() else {
        panic!("no split");
    };
    assert_eq!(folder.folder(), Some(screen.home().as_path()));
    let mut names: Vec<&str> = list.entries.iter().map(|entry| &*entry.name).collect();
    names.sort_unstable();
    assert_eq!(names, ["alpha.txt", "gamma.md"]);
}

#[test]
fn trashed_files_are_not_listed_with_a_tag() {
    let Some(screen) = tagged(own(), &[("alpha.txt", b"red")]) else {
        return;
    };
    let mut env = (*screen.app.env).clone();
    let trash = env.home.join("trash");
    write(trash.join("files/old"), "");
    put(&trash.join("files/old"), "red");
    env.trash = Trash::with(trash, Vec::new());
    let (sender, receiver) = channel();
    let sender = Mutex::new(sender);
    let runtime = Runtime::new(
        Arc::new(env),
        Arc::new(move |message| {
            let _ = sender.lock().unwrap().send(message);
        }),
    );
    let pane = screen.app.pane();
    runtime.run(Effect::List {
        pane: pane.id,
        generation: pane.generation,
        location: Location::Tag("red".into()),
        control: Control::default(),
        watch: Vec::new(),
    });
    let Ok(Message::Pane(_, PaneMessage::Listed(_, Ok(listing)))) = receiver.recv_timeout(PATIENCE)
    else {
        panic!("no list of files");
    };
    let names: Vec<&str> = listing
        .entries
        .iter()
        .map(|entry| entry.name.as_str())
        .collect();
    assert_eq!(names, ["alpha.txt"]);
}

#[test]
fn search_results_know_their_tags() {
    let Some(mut screen) = tagged(own(), &[("Documents/letter.txt", b"red")]) else {
        return;
    };
    screen.command(Command::Search);
    screen.write("letter");
    screen.key("enter");
    screen.wait("the result", |app| {
        app.pane().len() == 1 && !app.pane().tags.is_empty()
    });
    screen.menu_on("letter.txt");
    assert_eq!(labels(&screen.app)[0], ("Red".into(), Some(true)));
    screen.choose("Red");
    assert_eq!(stored(&screen.path("Documents/letter.txt")), None);
    assert_eq!(screen.names(), ["letter.txt"]);
}

#[test]
fn a_file_system_without_attributes_is_named() {
    let mut screen = Screen::with(own(), sample);
    screen.go("/proc/self");
    screen.select(&["comm"]);
    screen.key("menu");
    screen.choose("Red");
    let toasts = screen.toasts();
    assert_eq!(toasts.len(), 1);
    assert!(
        toasts[0].ends_with("this file system does not support tags"),
        "{toasts:?}"
    );
}

#[test]
fn the_tag_dialogs_fit_every_window() {
    let Some(mut screen) = tagged(own(), &[]) else {
        return;
    };
    let long = "Long name ".repeat(25);
    for (theme, font, width, height) in [
        ("dark", 14.0, 1200.0, 800.0),
        ("light", 11.0, 420.0, 300.0),
        ("light", 24.0, 420.0, 300.0),
        ("dark", 24.0, 900.0, 600.0),
    ] {
        let mut config = own();
        config.appearance.theme = theme.into();
        config.appearance.font_size = font;
        config.tags.push(tag(long.trim(), "accent"));
        screen.app.configure(config, true);
        screen.resize(width, height);
        for message in [
            TagMessage::New {
                for_selection: false,
            },
            TagMessage::Edit(long.trim().into()),
            TagMessage::Remove(long.trim().into()),
        ] {
            screen.send(Message::Dialog(DialogMessage::Tag(message)));
            for (text, area) in screen.texts() {
                assert!(
                    area.x >= 0.0 && area.x + area.width <= width + 0.5,
                    "{theme} {font} {width}: {text} {area:?}"
                );
            }
            let cancel = screen.text_at("Cancel");
            assert!(cancel.y + cancel.height <= height, "{cancel:?}");
            screen.key("escape");
            assert!(screen.app.dialogs.is_empty());
        }
    }
}

#[test]
fn a_file_that_cannot_be_changed_does_not_stop_the_others() {
    let Some(mut screen) = tagged(own(), &[]) else {
        return;
    };
    let (alpha, beta) = (screen.path("alpha.txt"), screen.path("beta.txt"));
    fs::set_permissions(&alpha, fs::Permissions::from_mode(0o444)).unwrap();
    if xattr::set(&alpha, ATTRIBUTE, b"x").is_ok() {
        return;
    }
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.menu_on("beta.txt");
    screen.choose("to do");
    assert_eq!(
        screen.toasts(),
        [format!("{}: permission denied", alpha.display())]
    );
    assert_eq!(text(&beta), "to do");
    assert_eq!(screen.app.pane().tags.get(&beta).unwrap(), &["to do"]);
    assert_eq!(screen.app.pane().tags.get(&alpha), None);
}

#[test]
fn a_tag_list_follows_other_programs() {
    let Some(mut screen) = tagged(
        own(),
        &[("alpha.txt", b"red"), ("Documents/letter.txt", b"red")],
    ) else {
        return;
    };
    let id = screen.app.pane().id;
    screen.app.navigate(id, Location::Tag("red".into()));
    screen.send(Message::Nothing);
    assert_eq!(screen.names(), ["alpha.txt", "letter.txt"]);
    screen.select(&["letter.txt"]);
    let lists = |screen: &Screen| {
        let is_list = |effect: &&Effect| matches!(effect, Effect::List { .. });
        screen.performed.iter().filter(is_list).count()
    };
    let before = lists(&screen);

    put(&screen.path("beta.txt"), "red");
    screen.wait("the newly tagged file", |app| app.pane().len() == 3);
    put(&screen.path("alpha.txt"), "blue");
    screen.wait("the file without the tag", |app| app.pane().len() == 2);
    assert_eq!(screen.names(), ["beta.txt", "letter.txt"]);
    fs::rename(screen.path("beta.txt"), screen.path("other.txt")).unwrap();
    screen.wait("the new name", |app| {
        app.pane()
            .entries
            .iter()
            .any(|entry| entry.name == "other.txt")
    });
    assert_eq!(screen.names(), ["letter.txt", "other.txt"]);
    assert_eq!(screen.selected(), ["letter.txt"]);
    write(screen.path("untagged.txt"), "x");
    fs::remove_file(screen.path("Documents/letter.txt")).unwrap();
    screen.wait("the file to go", |app| app.pane().len() == 1);
    assert_eq!(screen.names(), ["other.txt"]);
    assert_eq!(lists(&screen), before);
}

#[test]
fn a_change_during_the_search_for_a_tag_is_not_lost() {
    let Some(mut screen) = tagged(own(), &[("alpha.txt", b"red")]) else {
        return;
    };
    let id = screen.app.pane().id;
    screen.app.navigate(id, Location::Tag("red".into()));
    screen.send(Message::Nothing);
    screen.hold_back(|effect| matches!(effect, Effect::List { .. }));
    screen.key("f5");
    assert_eq!(screen.held.len(), 1);
    put(&screen.path("beta.txt"), "red");
    let beta = screen.path("beta.txt");
    screen.send(Message::Loaded(Loaded::Changed(vec![beta.clone()])));
    assert!(screen.app.pane().missed.contains(&beta));
    screen.let_go();
    screen.wait("both files", |app| app.pane().len() == 2);
    assert!(screen.app.pane().missed.is_empty());
}
