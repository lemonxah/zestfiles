use crate::support::{Screen, plain, write};
use iced::keyboard::Modifiers;
use iced::mouse::Button;
use iced::{Point, Vector};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::time::Duration;
use zestfiles::app::dialog::{Confirm, Dialog};
use zestfiles::app::effect::Effect;
use zestfiles::app::ids;
use zestfiles::app::message::{DropAction, DropZone, Loaded, Message, PaneMessage};
use zestfiles_core::clipboard::Contents;
use zestfiles_core::config::{Column, ColumnWidth, Config, FolderSizes, ViewMode};
use zestfiles_core::keymap::Command;
use zestfiles_core::vcs::{Repository, Status};
use zestfiles_core::view::{GroupKey, SortKey};

pub fn details() -> Config {
    let mut config = plain();
    config.view.mode = ViewMode::Details;
    config
}

pub fn nested(home: &Path) {
    write(home.join("one/a.txt"), "aaaa");
    write(home.join("one/deep/x.txt"), "x");
    write(home.join("one/deep/y.txt"), "yy");
    write(home.join("one/z.txt"), "z");
    write(home.join("two/b.txt"), "b");
    write(home.join("file.txt"), "file");
    write(home.join("last.txt"), "last");
}

pub fn open() -> Screen {
    Screen::with(details(), nested)
}

fn arrow(screen: &mut Screen, folder: &str) -> Point {
    let id = ids::arrow(screen.app.pane().id, &screen.path(folder));
    screen.bounds(id).center()
}

pub fn toggle(screen: &mut Screen, folder: &str) {
    let point = arrow(screen, folder);
    screen.click_at(point, Button::Left);
}

pub fn rows(screen: &Screen) -> Vec<(usize, String)> {
    let pane = screen.app.pane();
    (0..pane.len())
        .map(|index| (pane.depth(index), pane.entry(index).unwrap().name.clone()))
        .collect()
}

pub fn listed(expected: &[(usize, &str)]) -> Vec<(usize, String)> {
    expected
        .iter()
        .map(|(depth, name)| (*depth, name.to_string()))
        .collect()
}

pub fn deep() -> Screen {
    let mut screen = open();
    toggle(&mut screen, "one");
    toggle(&mut screen, "one/deep");
    screen
}

pub const DEEP: [(usize, &str); 8] = [
    (0, "one"),
    (1, "deep"),
    (2, "x.txt"),
    (2, "y.txt"),
    (1, "a.txt"),
    (1, "z.txt"),
    (0, "two"),
    (0, "file.txt"),
];

#[test]
fn a_folder_opens_and_closes_with_its_arrow() {
    let mut screen = deep();
    let mut expected = listed(&DEEP);
    expected.push((0, "last.txt".into()));
    assert_eq!(rows(&screen), expected);
    assert!(screen.selected().is_empty());
    let x = |screen: &mut Screen, name: &str| screen.text_at(name).x;
    let (root, child, inner) = (
        x(&mut screen, "one"),
        x(&mut screen, "a.txt"),
        x(&mut screen, "x.txt"),
    );
    assert_eq!(child - root, inner - child);
    assert!(child - root > 10.0);
    assert_eq!(x(&mut screen, "file.txt"), root);
    assert!(screen.shows("2 folders, 2 files"));
    toggle(&mut screen, "one");
    assert_eq!(
        rows(&screen),
        listed(&[(0, "one"), (0, "two"), (0, "file.txt"), (0, "last.txt")])
    );
    toggle(&mut screen, "one");
    assert_eq!(rows(&screen).len(), 7);
}

#[test]
fn files_have_no_arrow_and_other_views_no_levels() {
    let mut screen = deep();
    let id = screen.app.pane().id;
    let file = ids::arrow(id, &screen.path("file.txt"));
    assert!(!screen.is_shown(&file));
    screen.key("ctrl+1");
    assert_eq!(screen.names(), ["one", "two", "file.txt", "last.txt"]);
    let folder = ids::arrow(id, &screen.path("one"));
    assert!(!screen.is_shown(&folder));
    write(screen.path("one/new.txt"), "x");
    screen.key("ctrl+3");
    assert!(screen.names().contains(&"new.txt".to_string()));
    assert_eq!(rows(&screen).len(), 10);
}

#[test]
fn the_state_is_kept_by_a_reload_and_lost_when_leaving() {
    let mut screen = deep();
    let before = rows(&screen);
    screen.key("f5");
    assert_eq!(rows(&screen), before);
    screen.open_file("two");
    screen.key("alt+up");
    assert_eq!(rows(&screen).len(), 4);
}

#[test]
fn right_and_left_walk_through_the_levels() {
    let mut screen = open();
    screen.select(&["one"]);
    screen.key("right");
    assert_eq!(screen.selected(), ["one"]);
    assert_eq!(rows(&screen).len(), 7);
    screen.key("right");
    assert_eq!(screen.selected(), ["deep"]);
    screen.key("right");
    screen.key("right");
    assert_eq!(screen.selected(), ["x.txt"]);
    screen.key("right");
    assert_eq!(screen.selected(), ["x.txt"]);
    screen.key("down");
    screen.key("down");
    assert_eq!(screen.selected(), ["a.txt"]);
    screen.key("left");
    assert_eq!(screen.selected(), ["one"]);
    screen.key("left");
    assert_eq!(rows(&screen).len(), 4);
    screen.key("left");
    assert_eq!(screen.selected(), ["one"]);
}

#[test]
fn closing_a_folder_selects_it_when_the_selection_was_inside() {
    let mut screen = deep();
    screen.click_file("x.txt");
    toggle(&mut screen, "one");
    assert_eq!(screen.selected(), ["one"]);
    toggle(&mut screen, "one");
    screen.click_file("last.txt");
    toggle(&mut screen, "one");
    assert_eq!(screen.selected(), ["last.txt"]);
}

#[test]
fn a_double_click_on_the_arrow_opens_and_closes_only() {
    let mut screen = open();
    let point = arrow(&mut screen, "one");
    for _ in 0..2 {
        screen.click_at(point, Button::Left);
    }
    assert_eq!(rows(&screen).len(), 4);
    assert!(screen.app.pane().folder() == Some(screen.home().as_path()));
    screen.click_at(point, Button::Left);
    screen.open_file("deep");
    assert_eq!(screen.names(), ["x.txt", "y.txt"]);
}

#[test]
fn every_level_is_sorted_and_filtered() {
    let mut screen = deep();
    let id = screen.app.pane().id;
    screen.send(Message::Pane(
        id,
        PaneMessage::SetSort {
            key: SortKey::Name,
            descending: true,
        },
    ));
    assert_eq!(
        rows(&screen),
        listed(&[
            (0, "two"),
            (0, "one"),
            (1, "deep"),
            (2, "y.txt"),
            (2, "x.txt"),
            (1, "z.txt"),
            (1, "a.txt"),
            (0, "last.txt"),
            (0, "file.txt"),
        ])
    );
    screen.send(Message::Pane(id, PaneMessage::FilterChanged("x.t".into())));
    assert_eq!(
        rows(&screen),
        listed(&[(0, "one"), (1, "deep"), (2, "x.txt")])
    );
    screen.send(Message::Pane(id, PaneMessage::FilterChanged("last".into())));
    assert_eq!(rows(&screen), listed(&[(0, "last.txt")]));
    screen.send(Message::Pane(id, PaneMessage::FilterClosed));
    assert_eq!(rows(&screen).len(), 9);
}

#[test]
fn groups_count_only_their_own_items() {
    let mut screen = deep();
    let id = screen.app.pane().id;
    screen.send(Message::Pane(id, PaneMessage::GroupBy(GroupKey::Type)));
    let groups: Vec<usize> = screen
        .app
        .pane()
        .arrangement
        .groups
        .iter()
        .map(|group| group.range.len())
        .collect();
    assert_eq!(groups, [7, 2]);
    assert_eq!(
        screen
            .texts()
            .iter()
            .filter(|(text, _)| text == "2 items" || text == "7 items")
            .map(|(text, _)| text.as_str())
            .collect::<Vec<_>>()
            .len(),
        3
    );
    assert!(!screen.shows("7 items"));
    screen.click_file("x.txt");
    assert_eq!(screen.selected(), ["x.txt"]);
}

#[test]
fn hidden_files_inside_follow_the_setting() {
    let mut screen = Screen::with(details(), |home| {
        nested(home);
        write(home.join("one/.secret"), "x");
    });
    toggle(&mut screen, "one");
    assert!(!screen.names().contains(&".secret".to_string()));
    screen.key("ctrl+h");
    assert!(screen.names().contains(&".secret".to_string()));
}

#[test]
fn a_new_file_inside_an_open_folder_appears() {
    let mut screen = deep();
    write(screen.path("one/deep/new.txt"), "x");
    let changed = vec![screen.path("one/deep/new.txt")];
    screen.send(Message::Loaded(Loaded::Changed(changed)));
    assert!(screen.names().contains(&"new.txt".to_string()));
    let watched = screen
        .performed
        .iter()
        .rev()
        .find_map(|effect| match effect {
            Effect::Branch {
                watch: Some(watch), ..
            } => Some(watch.clone()),
            _ => None,
        });
    let watched = watched.unwrap();
    for folder in ["one", "one/deep"] {
        assert!(watched.contains(&screen.path(folder)), "{folder}");
    }
    toggle(&mut screen, "one");
    let watched = screen
        .performed
        .iter()
        .rev()
        .find_map(|effect| match effect {
            Effect::Watch(watch) => Some(watch.clone()),
            _ => None,
        });
    assert!(!watched.unwrap().contains(&screen.path("one")));
}

#[test]
fn folders_that_vanish_are_forgotten() {
    let mut screen = deep();
    fs::remove_dir_all(screen.path("one/deep")).unwrap();
    screen.key("f5");
    assert_eq!(
        rows(&screen)[..3],
        listed(&[(0, "one"), (1, "a.txt"), (1, "z.txt")])
    );
    fs::remove_dir_all(screen.path("one")).unwrap();
    screen.key("f5");
    assert_eq!(rows(&screen).len(), 3);
    write(screen.path("one/again.txt"), "x");
    screen.key("f5");
    assert_eq!(rows(&screen).len(), 4);
    toggle(&mut screen, "one");
    fs::remove_dir_all(screen.path("one")).unwrap();
    write(screen.path("one"), "now a file");
    screen.key("f5");
    assert_eq!(rows(&screen).len(), 4);
    assert!(!screen.app.pane().is_open(&screen.path("one")));
    assert!(screen.toasts().is_empty(), "{:?}", screen.toasts());
}

#[test]
fn a_folder_that_cannot_be_read_says_so_and_stays_closed() {
    if fs::read_dir("/proc/1/fd").is_ok() {
        return;
    }
    let mut screen = Screen::with(details(), |home| {
        nested(home);
        fs::create_dir(home.join("locked")).unwrap();
        fs::set_permissions(home.join("locked"), fs::Permissions::from_mode(0o000)).unwrap();
    });
    toggle(&mut screen, "locked");
    assert_eq!(rows(&screen).len(), 5);
    assert_eq!(screen.toasts().len(), 1);
    let locked = screen.path("locked");
    assert!(!screen.app.pane().is_open(&locked));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
}

#[test]
fn links_to_folders_open_and_may_lead_in_circles() {
    let mut screen = Screen::with(details(), |home| {
        nested(home);
        symlink(home, home.join("one/home")).unwrap();
    });
    toggle(&mut screen, "one");
    toggle(&mut screen, "one/home");
    toggle(&mut screen, "one/home/one");
    assert_eq!(
        rows(&screen)
            .iter()
            .filter(|(_, name)| name == "a.txt")
            .map(|(depth, _)| *depth)
            .collect::<Vec<_>>(),
        [3, 1]
    );
}

#[test]
fn a_selection_with_a_folder_and_its_files_is_handled_once() {
    let mut screen = deep();
    screen.select(&["one", "a.txt", "file.txt"]);
    screen.key("ctrl+c");
    let copied = match screen.app.env.clipboard.lock().unwrap().clone() {
        Some(Contents::Files(files)) => files.paths,
        other => panic!("{other:?}"),
    };
    assert_eq!(copied, [screen.path("one"), screen.path("file.txt")]);
    screen.command(Command::CopyPath);
    assert!(
        screen.did(|effect| matches!(effect, Effect::CopyText(text) if text.lines().count() == 3))
    );
    screen.key("delete");
    assert!(!screen.path("one").exists());
    assert_eq!(screen.names(), ["two", "last.txt"]);
    assert!(
        screen
            .toasts()
            .iter()
            .any(|text| text.starts_with("2 items moved to trash")),
        "{:?}",
        screen.toasts()
    );
    screen.key("ctrl+z");
    assert!(screen.path("one/deep/x.txt").exists());
}

#[test]
fn files_inside_are_deleted_and_renamed_in_place() {
    let mut screen = deep();
    screen.click_file("y.txt");
    screen.key("delete");
    assert!(!screen.path("one/deep/y.txt").exists());
    assert_eq!(rows(&screen).len(), 8);
    screen.click_file("x.txt");
    screen.key("f2");
    let id = screen.app.pane().id;
    let field = screen.bounds(ids::rename(id));
    assert!(field.x > screen.text_at("a.txt").x);
    screen.write("renamed");
    screen.key("enter");
    assert!(screen.path("one/deep/renamed.txt").exists());
    assert_eq!(screen.selected(), ["renamed.txt"]);
    assert_eq!(rows(&screen)[2], (2, "renamed.txt".to_string()));
}

#[test]
fn the_name_field_of_a_short_name_covers_no_other_column() {
    for size in [14.0, 24.0] {
        let mut config = details();
        config.appearance.font_size = size;
        let mut screen = Screen::with(config, nested);
        toggle(&mut screen, "one");
        toggle(&mut screen, "one/deep");
        let sizes = screen.text_at("1 B");
        screen.click_file("x.txt");
        screen.key("f2");
        let id = ids::rename(screen.app.pane().id);
        let field = screen.bounds(id.clone());
        assert!(
            field.x + field.width <= sizes.x,
            "{size}: {field:?} {sizes:?}"
        );
        screen.write(&"long name ".repeat(6));
        let field = screen.bounds(id);
        assert!(field.width >= size * 15.0, "{size}: {field:?}");
    }
}

#[test]
fn a_renamed_folder_stays_open() {
    let mut screen = deep();
    screen.click_file("one");
    screen.key("f2");
    screen.write("other");
    screen.key("enter");
    assert_eq!(rows(&screen).len(), 9);
    assert!(screen.app.pane().is_open(&screen.path("other/deep")));
}

#[test]
fn a_folder_and_a_file_inside_are_renamed_together() {
    let mut screen = open();
    toggle(&mut screen, "two");
    screen.select(&["two", "b.txt"]);
    screen.key("f2");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::BulkRename(rename)) if rename.entries.len() == 2
    ));
}

fn drag(screen: &mut Screen, name: &str, to: Point) {
    let from = screen.file_point(name);
    screen.move_to(from);
    screen.press(Button::Left);
    screen.move_to(from + Vector::new(0.0, 9.0));
    screen.move_to(to);
}

#[test]
fn dropping_on_a_file_inside_uses_its_folder() {
    let mut screen = deep();
    let to = screen.file_point("x.txt");
    drag(&mut screen, "file.txt", to);
    let over = screen.app.drag.as_ref().unwrap().over.clone().unwrap();
    assert_eq!(over.folder, Some(screen.path("one/deep")));
    assert_eq!(over.item, Some(1));
    assert_eq!(over.zone, DropZone::Pane(screen.app.pane().id));
    screen.release(Button::Left);
    assert!(screen.path("one/deep/file.txt").exists());
    assert!(!screen.path("file.txt").exists());
    let empty = screen.empty_point();
    drag(&mut screen, "a.txt", empty);
    assert_eq!(
        screen.app.drag.as_ref().unwrap().action,
        Some(DropAction::Move)
    );
    screen.release(Button::Left);
    assert!(screen.path("a.txt").exists());
}

#[test]
fn a_range_and_a_frame_select_across_levels() {
    let mut screen = deep();
    screen.click_file("x.txt");
    screen.hold(Modifiers::SHIFT);
    screen.click_file("a.txt");
    screen.hold(Modifiers::empty());
    assert_eq!(screen.selected(), ["x.txt", "y.txt", "a.txt"]);
    let start = screen.empty_point();
    let end = screen.file_point("z.txt");
    screen.move_to(start);
    screen.press(Button::Left);
    screen.move_to(end);
    screen.release(Button::Left);
    assert_eq!(screen.selected(), ["z.txt", "two", "file.txt", "last.txt"]);
}

#[test]
fn sizes_tags_and_counts_cover_the_levels() {
    let mut config = details();
    config.view.columns = vec![
        ColumnWidth::from(Column::Name),
        ColumnWidth::from(Column::Size),
    ];
    let mut screen = Screen::with(config, nested);
    toggle(&mut screen, "one");
    let deep = screen.path("one/deep");
    assert_eq!(screen.app.pane().counts.get(&deep), Some(&2));
    screen.click_file("a.txt");
    screen.send(Message::ToggleTag("Red".into()));
    let tagged = screen.path("one/a.txt");
    if screen.app.pane().tags.contains_key(&tagged) {
        screen.send(Message::ToggleTag("Red".into()));
        assert_eq!(screen.app.pane().tags.get(&tagged), None);
    }
    screen
        .app
        .change_config(|config| config.view.folder_sizes = FolderSizes::Size);
    screen.send(Message::Nothing);
    assert_eq!(screen.app.pane().known.size(&deep), Some(3));
}

#[test]
fn files_inside_an_untracked_folder_are_untracked() {
    let mut screen = deep();
    let one = screen.path("one");
    let repository = Repository {
        root: screen.home(),
        branch: "main".into(),
        ahead: 0,
        behind: 0,
        statuses: HashMap::from([(one, Status::Untracked)]),
    };
    screen.app.config.view.git_status = true;
    screen.app.config.view.columns = vec![
        ColumnWidth::from(Column::Name),
        ColumnWidth::from(Column::GitStatus),
    ];
    let pane = screen.app.pane();
    let (id, generation) = (pane.id, pane.generation);
    screen.send(Message::Pane(
        id,
        PaneMessage::Repository(generation, Some(Box::new(repository))),
    ));
    let untracked = screen
        .texts()
        .iter()
        .filter(|(text, _)| text == "Untracked")
        .count();
    assert_eq!(untracked, 6);
}

#[test]
fn a_search_shows_no_levels_and_closing_it_brings_them_back() {
    let mut screen = deep();
    screen.key("ctrl+f");
    screen.write("x.txt");
    screen.wait("the search", |app| {
        app.pane()
            .search
            .as_ref()
            .is_some_and(|search| !search.running && search.found == 1)
    });
    assert_eq!(rows(&screen), listed(&[(0, "x.txt")]));
    let id = screen.app.pane().id;
    screen.send(Message::Pane(id, PaneMessage::SearchClosed));
    assert_eq!(rows(&screen).len(), 9);
}

#[test]
fn delete_for_good_names_only_the_outer_items() {
    let mut screen = deep();
    screen.select(&["one", "deep", "x.txt"]);
    screen.key("shift+delete");
    let one = screen.path("one");
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Confirm(Confirm::Delete(paths))) if *paths == [one.clone()]
    ));
    screen.key("escape");
    assert!(one.exists());
}

#[test]
fn both_panes_of_a_split_view_have_their_own_levels() {
    let mut screen = deep();
    screen.command(Command::SplitView);
    let panes = &screen.app.tab().panes;
    assert_eq!(panes.len(), 2);
    let counts: Vec<usize> = panes.iter().map(|pane| pane.len()).collect();
    assert!(counts.contains(&9) && counts.contains(&4), "{counts:?}");
}

#[test]
fn properties_count_a_file_inside_a_selected_folder_once() {
    let mut screen = deep();
    screen.select(&["two", "one", "deep", "x.txt", "a.txt"]);
    screen.command(Command::Properties);
    let outer = [screen.path("one"), screen.path("two")];
    let counted = screen
        .performed
        .iter()
        .rev()
        .find_map(|effect| match effect {
            Effect::Totals(paths, _) => Some(paths.clone()),
            _ => None,
        });
    assert_eq!(counted.unwrap(), outer);
    let Some(Dialog::Properties(properties)) = screen.app.dialogs.last() else {
        panic!("no properties");
    };
    assert_eq!(properties.totals.files, 5);
}

#[test]
fn the_summary_of_the_folder_leaves_out_the_levels() {
    let mut screen = deep();
    screen.resize(1400.0, 800.0);
    screen.command(Command::TogglePreview);
    screen.settle();
    assert!(screen.shows("Size of files"));
    let summaries = screen
        .texts()
        .iter()
        .filter(|(text, _)| text == "2 folders, 2 files")
        .count();
    assert_eq!(summaries, 2);
    assert!(screen.shows("8 B"));
}

#[test]
fn the_details_view_of_the_config_file_brings_the_levels_back() {
    let mut screen = deep();
    let config = screen.app.config.clone();
    let mut icons = config.clone();
    icons.view.mode = ViewMode::Icons;
    screen.send(Message::Loaded(Loaded::Config(Ok((
        Box::new(icons),
        Vec::new(),
    )))));
    assert_eq!(rows(&screen).len(), 4);
    write(screen.path("one/deep/new.txt"), "x");
    screen.send(Message::Loaded(Loaded::Config(Ok((
        Box::new(config),
        Vec::new(),
    )))));
    assert_eq!(rows(&screen).len(), 10);
    assert!(screen.names().contains(&"new.txt".to_string()));
}

#[test]
fn a_slow_folder_shows_that_it_is_loading() {
    let mut screen = open();
    let id = screen.app.pane().id;
    let one = screen.path("one");
    screen
        .app
        .handle(Message::Pane(id, PaneMessage::ToggleFolder(one.clone())));
    let held = screen.app.take_effects();
    assert!(
        held.iter()
            .any(|effect| matches!(effect, Effect::Branch { folder, .. } if *folder == one))
    );
    let arrow = ids::arrow(id, &one);
    assert!(screen.is_shown(&arrow));
    assert!(screen.app.tick_every().is_some());
    screen.later(Duration::from_secs(2));
    assert!(screen.app.pane().is_slow(&one, screen.app.now));
    assert!(!screen.is_shown(&arrow));
    screen.key("f5");
    assert!(screen.is_shown(&arrow));
    assert_eq!(rows(&screen).len(), 7);
    assert!(!screen.app.pane().is_slow(&one, screen.app.now));
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn tree_pictures() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pictures");
    fs::create_dir_all(&folder).unwrap();
    for theme in ["dark", "light"] {
        for (size, width) in [
            (11.0, 1000.0),
            (14.0, 1000.0),
            (24.0, 1000.0),
            (14.0, 520.0),
        ] {
            let mut config = details();
            config.appearance.theme = theme.into();
            config.appearance.font_size = size;
            let mut screen = Screen::with(config, nested);
            screen.system_icons();
            screen.resize(width, 520.0);
            toggle(&mut screen, "one");
            toggle(&mut screen, "one/deep");
            screen.click_file("y.txt");
            screen.key("f2");
            screen.picture(folder.join(format!("tree-{theme}-{size}-{width}.png")));
        }
    }
}
