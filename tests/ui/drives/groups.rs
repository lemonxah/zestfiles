use crate::support::{Screen, plain, sample};
use iced::Point;
use iced::mouse::Button;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;
use zestfiles::app::dialog::{Dialog, DialogMessage, Facts, Properties};
use zestfiles::app::effect::{Effect, JobSpec};
use zestfiles::app::ids;
use zestfiles::app::message::Message;
use zestfiles_core::keymap::Command;
use zestfiles_core::ownership::{Group, own_groups};

fn state(screen: &Screen) -> &Properties {
    match screen.app.dialogs.last() {
        Some(Dialog::Properties(properties)) => properties,
        _ => panic!("no properties"),
    }
}

fn gid(path: impl AsRef<Path>) -> u32 {
    fs::symlink_metadata(path).unwrap().gid()
}

fn open(screen: &mut Screen, names: &[&str]) {
    screen.select(names);
    screen.command(Command::Properties);
    screen.click("Permissions");
}

fn pretend(screen: &mut Screen, names: &[&str]) -> Vec<Group> {
    let own = state(screen).group().unwrap();
    let groups: Vec<Group> = names
        .iter()
        .enumerate()
        .map(|(index, name)| Group {
            id: if index == 0 { own } else { index as u32 },
            name: name.to_string(),
        })
        .collect();
    let facts = Facts {
        group: Some(names[0].into()),
        groups: groups.clone(),
        ..Facts::default()
    };
    let path = state(screen).entries[0].path.clone();
    screen.send(Message::Dialog(DialogMessage::Facts(path, Box::new(facts))));
    groups
}

fn scroll(screen: &mut Screen) {
    let page = screen.bounds(ids::setting("properties"));
    screen.move_to(page.center());
    screen.wheel(-60.0);
}

fn pick(screen: &mut Screen, option: usize, options: usize) {
    scroll(screen);
    let list = screen.bounds(ids::setting("group"));
    screen.click_at(list.center(), Button::Left);
    let row = screen.app.style.size * 1.3 + 12.0;
    let below = list.y + list.height;
    let first = if screen.app.window.height - below > list.y {
        below
    } else {
        list.y - row * options as f32
    };
    let y = first + row * (option as f32 + 0.5);
    screen.click_at(Point::new(list.center_x(), y), Button::Left);
}

#[test]
fn a_group_is_picked_for_several_files() {
    let mut screen = Screen::with(plain(), sample);
    open(&mut screen, &["alpha.txt", "beta.txt"]);
    let groups = pretend(&mut screen, &["me", "video", "wheel"]);
    pick(&mut screen, 1, 3);
    assert_eq!(state(&screen).new_group, Some(groups[1].id));
    assert!(!screen.shows("Change the group of everything inside"));
    let change = state(&screen).group_change().unwrap();
    assert_eq!(change.group, groups[1].id);
    assert_eq!(change.paths.len(), 2);
    pick(&mut screen, 0, 3);
    assert_eq!(state(&screen).group_change(), None);
    screen.click("Apply");
    assert!(!screen.did(|effect| matches!(effect, Effect::Job { .. })));
}

#[test]
fn files_of_several_groups_get_the_same_one() {
    let mut screen = Screen::with(plain(), sample);
    open(&mut screen, &["alpha.txt", "beta.txt"]);
    let groups = pretend(&mut screen, &["me", "video"]);
    let Some(Dialog::Properties(properties)) = screen.app.dialogs.last_mut() else {
        panic!("no properties");
    };
    properties.entries[1].gid = 4_000_000;
    properties.facts.as_mut().unwrap().group = None;
    pick(&mut screen, 1, 3);
    let change = state(&screen).group_change().unwrap();
    assert_eq!(change.group, groups[0].id);
    assert_eq!(change.paths, [screen.path("beta.txt")]);
    pick(&mut screen, 0, 3);
    assert!(screen.shows("Several groups"));
    assert_eq!(state(&screen).group_change(), None);
}

#[test]
fn nothing_is_offered_without_another_group() {
    let mut screen = Screen::with(plain(), sample);
    open(&mut screen, &["alpha.txt"]);
    pretend(&mut screen, &["me"]);
    scroll(&mut screen);
    assert!(!screen.shows("Belongs to"));
    pretend(&mut screen, &["me", "video"]);
    assert!(screen.shows("Belongs to"));
}

#[test]
fn a_group_is_set_inside_a_folder_and_undone() {
    let mut screen = Screen::with(plain(), sample);
    let folder = screen.path("Documents");
    let letter = screen.path("Documents/letter.txt");
    let own = gid(&folder);
    let mode = fs::metadata(&letter).unwrap().mode();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o2750)).unwrap();
    screen.command(Command::Reload);
    open(&mut screen, &["Documents"]);
    let known = state(&screen).facts.as_ref().unwrap().groups.clone();
    assert_eq!(known, own_groups());
    let Some(other) = known.into_iter().find(|group| group.id != own) else {
        return;
    };
    screen.send(Message::Dialog(DialogMessage::Group(Some(other.id))));
    scroll(&mut screen);
    screen.click("Change the group of everything inside");
    screen.click("Apply");
    screen.wait("the job", |app| app.jobs.is_empty());
    assert!(screen.did(|effect| {
        matches!(effect, Effect::Job { spec, .. }
            if matches!(spec, JobSpec::Group(_, modes) if modes.is_empty()))
    }));
    assert_eq!([gid(&folder), gid(&letter)], [other.id; 2]);
    assert_eq!(fs::metadata(&letter).unwrap().mode(), mode);
    assert_eq!(fs::metadata(&folder).unwrap().mode() & 0o7777, 0o2750);
    screen.command(Command::Undo);
    screen.wait("the job", |app| app.jobs.is_empty());
    assert_eq!([gid(&folder), gid(&letter)], [own; 2]);
    screen.command(Command::Redo);
    screen.wait("the job", |app| app.jobs.is_empty());
    assert_eq!([gid(&folder), gid(&letter)], [other.id; 2]);
}

#[test]
fn group_and_permissions_are_one_step() {
    let mut screen = Screen::with(plain(), sample);
    let file = screen.path("alpha.txt");
    let own = gid(&file);
    fs::set_permissions(&file, fs::Permissions::from_mode(0o640)).unwrap();
    screen.command(Command::Reload);
    let Some(other) = own_groups().into_iter().find(|group| group.id != own) else {
        return;
    };
    open(&mut screen, &["alpha.txt"]);
    screen.send(Message::Dialog(DialogMessage::Group(Some(other.id))));
    screen.click_id(ids::setting("mode:0002"));
    screen.click("Apply");
    screen.wait("the job", |app| app.jobs.is_empty());
    let now = |file: &Path| (gid(file), fs::metadata(file).unwrap().mode() & 0o7777);
    assert_eq!(now(&file), (other.id, 0o642));
    screen.command(Command::Undo);
    screen.wait("the job", |app| app.jobs.is_empty());
    assert_eq!(now(&file), (own, 0o640));
}
