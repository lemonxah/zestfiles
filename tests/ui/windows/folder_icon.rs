use crate::support::{Screen, plain, sample, write};
use iced::Color;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use zestfiles::app::dialog::Dialog;
use zestfiles::app::effect::{Effect, JobSpec};
use zestfiles::app::folder_icon::{FolderIconMessage, Shelf, Task};
use zestfiles::app::ids;
use zestfiles::app::message::{Loaded, Message, OpenIn};
use zestfiles::ui::icons::Icons;
use zestfiles_core::folder_icons::Edit;
use zestfiles_core::icons::IconTheme;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;

pub fn theme(screen: &mut Screen) {
    let root = screen.home().parent().unwrap().join("icons");
    write(
        root.join("test/index.theme"),
        "[Icon Theme]\nName=Test\nDirectories=48\n[48]\nSize=48\nType=Scalable\nMinSize=8\nMaxSize=512\n",
    );
    for (name, colour) in [
        ("folder", "#808080"),
        ("folder-red", "#ff0000"),
        ("folder-green", "#00ff00"),
        ("folder-games", "#0000ff"),
        ("user-info", "#ffff00"),
    ] {
        write(
            root.join(format!("test/48/{name}.svg")),
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\"><rect width=\"48\" height=\"48\" fill=\"{colour}\"/></svg>"
            ),
        );
    }
    screen.app.icons = Icons::new(Arc::new(IconTheme::load_from("test", &[root])));
}

fn themed() -> Screen {
    let mut screen = Screen::new();
    theme(&mut screen);
    screen
}

#[test]
fn pictures_of_a_folder_that_was_left_are_not_listed() {
    let mut screen = themed();
    change(&mut screen, "Music");
    let (first, second) = (screen.path("Documents"), screen.path("Pictures"));
    for folder in [&first, &second] {
        screen.send(Message::FolderIcon(FolderIconMessage::Browse(
            folder.clone(),
        )));
    }
    let picture = first.join("old.png");
    let old = Shelf {
        folders: Vec::new(),
        pictures: vec![(picture.clone(), "old.png".into())],
    };
    screen.send(Message::FolderIcon(FolderIconMessage::Listed(
        first,
        Ok(old),
    )));
    let Some(Dialog::ChangeIcon(state)) = screen.app.dialogs.last() else {
        panic!("no dialog");
    };
    assert_eq!(state.place, second);
    let shelf = state.shelf.as_ref().unwrap().as_ref().unwrap();
    assert!(shelf.pictures.iter().all(|(path, _)| *path != picture));
}

pub fn change(screen: &mut Screen, name: &str) {
    screen.menu_on(name);
    screen.choose("Change icon…");
}

pub fn chosen(screen: &Screen) -> Vec<(PathBuf, String)> {
    let chosen = screen.app.folder_icons.chosen.clone();
    assert_eq!(screen.app.env.folder_icons.read().unwrap(), chosen);
    let home = screen.home();
    chosen
        .into_iter()
        .map(|(path, icon)| (path.strip_prefix(&home).unwrap().to_path_buf(), icon))
        .collect()
}

pub fn choice(path: &str, icon: &str) -> (PathBuf, String) {
    (path.into(), icon.into())
}

pub fn shows_colour(screen: &mut Screen, colour: Color) -> bool {
    let pane = screen.app.pane().area();
    let near = |one: f32, other: f32| (one - other).abs() < 0.03;
    screen
        .colours(pane)
        .iter()
        .any(|shown| near(shown.r, colour.r) && near(shown.g, colour.g) && near(shown.b, colour.b))
}

pub const RED: Color = Color::from_rgb(1.0, 0.0, 0.0);
pub const GREEN: Color = Color::from_rgb(0.0, 1.0, 0.0);

#[test]
fn a_folder_gets_a_colour_and_loses_it_again() {
    let mut screen = themed();
    assert!(!shows_colour(&mut screen, RED));
    change(&mut screen, "Music");
    assert!(screen.shows("Colours"));
    screen.click_id(ids::folder_icon("folder-red"));
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(chosen(&screen), [choice("Music", "folder-red")]);
    assert!(shows_colour(&mut screen, RED));
    change(&mut screen, "Music");
    screen.click("Reset");
    assert_eq!(chosen(&screen), []);
    assert!(!shows_colour(&mut screen, RED));
}

#[test]
fn files_have_no_icon_to_change() {
    let mut screen = themed();
    screen.menu_on("alpha.txt");
    assert!(!screen.shows("Change icon…"));
    screen.key("escape");
    screen.command(Command::ChangeIcon);
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(screen.toasts(), ["Select a folder first"]);
    screen.select(&["Documents", "Music"]);
    screen.command(Command::ChangeIcon);
    screen.click_id(ids::folder_icon("folder-games"));
    let expected = ["Documents", "Music"].map(|name| choice(name, "folder-games"));
    assert_eq!(chosen(&screen), expected);
}

#[test]
fn every_icon_of_the_theme_can_be_found() {
    let mut screen = themed();
    change(&mut screen, "Music");
    assert!(!screen.is_shown(&ids::folder_icon("user-info")));
    screen.write("info");
    assert!(!screen.is_shown(&ids::folder_icon("folder-red")));
    screen.click_id(ids::folder_icon("user-info"));
    assert_eq!(chosen(&screen), [choice("Music", "user-info")]);
}

#[test]
fn an_own_picture_is_picked_from_the_disk() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        image::RgbImage::from_pixel(900, 900, image::Rgb([0, 255, 0]))
            .save(home.join("Pictures/green.png"))
            .unwrap();
        write(home.join("Pictures/notes.txt"), "text");
    });
    change(&mut screen, "Music");
    screen.click("Own picture");
    screen.click("Pictures");
    assert!(!screen.shows("notes.txt"));
    screen.click("green.png");
    assert!(screen.app.dialogs.is_empty());
    let [(folder, icon)] = &chosen(&screen)[..] else {
        panic!("one folder");
    };
    assert_eq!(folder, Path::new("Music"));
    assert!(!icon.starts_with(screen.home().to_str().unwrap()));
    std::fs::remove_file(screen.path("Pictures/green.png")).unwrap();
    assert_eq!(image::image_dimensions(icon).unwrap(), (512, 512));
}

#[test]
fn the_icon_follows_renames_moves_and_undo() {
    let mut screen = themed();
    change(&mut screen, "Music");
    screen.click_id(ids::folder_icon("folder-red"));
    screen.click_file("Music");
    screen.key("f2");
    screen.key("ctrl+a");
    screen.write("Songs");
    screen.key("enter");
    assert_eq!(chosen(&screen), [choice("Songs", "folder-red")]);
    screen.key("ctrl+z");
    assert_eq!(chosen(&screen), [choice("Music", "folder-red")]);
    screen.command(Command::Redo);
    assert_eq!(chosen(&screen), [choice("Songs", "folder-red")]);
    screen.click_file("Songs");
    screen.key("ctrl+x");
    screen.open_file("Documents");
    screen.key("ctrl+v");
    assert_eq!(chosen(&screen), [choice("Documents/Songs", "folder-red")]);
    assert!(shows_colour(&mut screen, RED));
    screen.command(Command::Up);
    screen.click_file("Documents");
    screen.key("f2");
    screen.key("ctrl+a");
    screen.write("Papers");
    screen.key("enter");
    assert_eq!(chosen(&screen), [choice("Papers/Songs", "folder-red")]);
}

#[test]
fn a_deleted_folder_leaves_no_icon_behind() {
    let mut screen = themed();
    change(&mut screen, "Music");
    screen.click_id(ids::folder_icon("folder-red"));
    screen.click_file("Music");
    screen.command(Command::Delete);
    screen.key("enter");
    assert!(!screen.path("Music").exists());
    assert_eq!(chosen(&screen), []);
}

#[test]
fn the_icon_of_a_directory_file_is_shown() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        write(
            home.join("Music/.directory"),
            "[Desktop Entry]\nIcon=folder-green\n",
        );
    });
    theme(&mut screen);
    assert!(shows_colour(&mut screen, GREEN));
    assert_eq!(chosen(&screen), []);
    change(&mut screen, "Music");
    screen.click_id(ids::folder_icon("folder-red"));
    assert!(shows_colour(&mut screen, RED));
    assert!(!shows_colour(&mut screen, GREEN));
    let kept = std::fs::read_to_string(screen.path("Music/.directory")).unwrap();
    assert_eq!(kept, "[Desktop Entry]\nIcon=folder-green\n");
    std::fs::remove_file(screen.path("Music/.directory")).unwrap();
    change(&mut screen, "Music");
    screen.click("Reset");
    screen.command(Command::Reload);
    assert!(!shows_colour(&mut screen, GREEN));
}

#[test]
fn choices_of_other_windows_are_read() {
    let mut screen = themed();
    let store = screen.app.env.folder_icons.clone();
    let edit = Edit::Icon(vec![screen.path("Music")], "folder-red".into());
    store.change(&edit, &screen.app.env.thumbnailer).unwrap();
    screen.send(Message::Loaded(Loaded::Changed(vec![store.file()])));
    assert_eq!(chosen(&screen), [choice("Music", "folder-red")]);
    std::fs::write(store.file(), "rubbish").unwrap();
    screen.send(Message::Loaded(Loaded::Changed(vec![store.file()])));
    assert_eq!(screen.toasts().len(), 1);
    assert_eq!(screen.app.folder_icons.chosen.len(), 1);
}

#[test]
fn renames_of_other_folders_change_nothing() {
    let mut screen = themed();
    change(&mut screen, "Music");
    screen.click_id(ids::folder_icon("folder-red"));
    screen.performed.clear();
    screen.click_file("Pictures");
    screen.key("f2");
    screen.key("ctrl+a");
    screen.write("Photos");
    screen.key("enter");
    assert!(screen.path("Photos").exists());
    assert!(!screen.did(|effect| {
        matches!(effect, Effect::FolderIcon(task) if matches!(**task, Task::Change(_)))
    }));
}

#[test]
fn the_icon_of_a_trashed_folder_goes_with_the_trash() {
    let mut screen = themed();
    change(&mut screen, "Music");
    screen.click_id(ids::folder_icon("folder-red"));
    change(&mut screen, "Pictures");
    screen.click_id(ids::folder_icon("folder-green"));
    screen.select(&["Music"]);
    screen.key("delete");
    assert_eq!(chosen(&screen).len(), 2);
    screen.command(Command::EmptyTrash);
    screen.key("enter");
    assert!(screen.app.env.trash.is_empty());
    assert_eq!(chosen(&screen), [choice("Pictures", "folder-green")]);
}

#[test]
fn the_icon_of_a_folder_goes_when_old_items_are_removed_from_the_trash() {
    let mut screen = themed();
    change(&mut screen, "Music");
    screen.click_id(ids::folder_icon("folder-red"));
    screen.select(&["Music"]);
    screen.key("delete");
    let item = screen.app.env.trash.list().unwrap().remove(0).item;
    let info = std::fs::read_to_string(&item.info).unwrap();
    let at = info.find("DeletionDate=").unwrap();
    write(
        &item.info,
        format!("{}DeletionDate=2001-01-01T10:00:00\n", &info[..at]),
    );
    screen
        .app
        .change_config(|config| config.behaviour.trash_days = 90);
    screen.send(Message::Nothing);
    screen.click("Remove");
    assert!(screen.app.env.trash.is_empty());
    assert_eq!(chosen(&screen), []);
}

#[test]
fn icons_stay_when_the_trash_had_an_item_from_an_unknown_place() {
    for whole in [true, false] {
        let mut screen = themed();
        change(&mut screen, "Music");
        screen.click_id(ids::folder_icon("folder-red"));
        screen.select(&["Pictures"]);
        screen.key("delete");
        let item = screen.app.env.trash.list().unwrap().remove(0).item;
        std::fs::remove_file(&item.info).unwrap();
        if whole {
            screen.command(Command::EmptyTrash);
        } else {
            screen.send(Message::Go(OpenIn::Here, Location::Trash));
            screen.command(Command::SelectAll);
            screen.key("shift+delete");
        }
        screen.key("enter");
        assert!(screen.app.env.trash.is_empty());
        assert_eq!(chosen(&screen), [choice("Music", "folder-red")]);
    }
}

#[test]
fn the_icon_stays_when_a_folder_cannot_be_removed_from_the_trash() {
    let mut screen = themed();
    change(&mut screen, "Music");
    screen.click_id(ids::folder_icon("folder-red"));
    screen.select(&["Music"]);
    screen.key("delete");
    let item = screen.app.env.trash.list().unwrap().remove(0).item;
    let files = item.file.parent().unwrap();
    std::fs::set_permissions(files, Permissions::from_mode(0o500)).unwrap();
    screen.app.start_job(JobSpec::Erase(vec![item.clone()]));
    screen.send(Message::Nothing);
    screen.settle();
    std::fs::set_permissions(files, Permissions::from_mode(0o700)).unwrap();
    assert!(item.file.exists());
    assert_eq!(chosen(&screen), [choice("Music", "folder-red")]);
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn pictures() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pictures");
    for theme in ["dark", "light"] {
        let mut config = plain();
        config.appearance.theme = theme.into();
        let mut screen = Screen::with(config, |home| {
            sample(home);
            image::RgbImage::from_pixel(9, 9, image::Rgb([0, 255, 0]))
                .save(home.join("green.png"))
                .unwrap();
        });
        screen.system_icons();
        change(&mut screen, "Music");
        screen.picture(folder.join(format!("icon-{theme}.png")));
        screen.click("Own picture");
        screen.picture(folder.join(format!("icon-{theme}-own.png")));
        assert!(matches!(
            screen.app.dialogs.last(),
            Some(Dialog::ChangeIcon(_))
        ));
    }
}
