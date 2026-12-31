use crate::chooser;
use crate::dialogs::{LONG, OPENINGS, Opening, awkward, crowded, show};
use crate::jobs::QUESTIONS;
use crate::pictures::NEW;
use crate::support::{Screen, plain, sample, write};
use iced::widget::button::Status;
use iced::widget::selector::Candidate;
use iced::{Background, Color, Rectangle, Size};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use zestfiles::app::ToastKind;
use zestfiles::app::dialog::{
    Confirm, Dialog, DialogMessage, FolderName, OpenHow, Opening as Many, PreferencesPage,
    PropertiesPage,
};
use zestfiles::app::message::Message;
use zestfiles::app::pane;
use zestfiles::app::tags::{TagDialog, TagMessage};
use zestfiles::app::versions::VersionsMessage;
use zestfiles::ui::kit::{self, Look};
use zestfiles::ui::measure;
use zestfiles::ui::style::Style;
use zestfiles_core::actions::Action;
use zestfiles_core::config::Config;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::network::Server;
use zestfiles_core::tags::Tag;
use zestfiles_core::theme::{self, Theme};
use zestfiles_core::versions::{Found, Version};

const WINDOWS: [(f32, f32); 2] = [(420.0, 300.0), (1200.0, 800.0)];

fn page(screen: &mut Screen, page: PreferencesPage) {
    screen.command(Command::Preferences);
    screen.send(Message::Dialog(DialogMessage::PreferencesPage(page)));
}

fn facts(screen: &mut Screen, page: PropertiesPage) {
    screen.select(&[LONG]);
    screen.command(Command::Properties);
    screen.send(Message::Dialog(DialogMessage::PropertiesPage(page)));
}

fn launcher(screen: &mut Screen, text: &str) {
    let path = screen.path("start.desktop");
    write(&path, text);
    screen.command(Command::Reload);
    screen.wait("the launcher", |app| {
        let mut entries = app.pane().entries.iter();
        entries.any(|entry| entry.name == "start.desktop")
    });
    screen.select(&["start.desktop"]);
    screen.key("enter");
}

const OTHERS: [Opening; 27] = [
    ("versions list", |screen| {
        screen.select(&[LONG]);
        screen.command(Command::OlderVersions);
        let path = screen.path(LONG);
        let version = Version {
            path: path.clone(),
            snapshot: screen.path(".snapshots/1234/snapshot"),
            made: SystemTime::now(),
            modified: SystemTime::now(),
            size: 123_456_789,
        };
        let found = Ok(Found {
            versions: vec![version; 12],
            snapshots: 1234,
            closed: 12,
            supported: true,
        });
        let message = VersionsMessage::Found(path, found);
        screen.send(Message::Dialog(DialogMessage::Versions(message)));
    }),
    ("versions", |screen| {
        screen.select(&[LONG]);
        screen.command(Command::OlderVersions);
        let path = screen.path(LONG);
        let found = Ok(Found {
            closed: 12,
            supported: true,
            ..Found::default()
        });
        let message = VersionsMessage::Found(path, found);
        screen.send(Message::Dialog(DialogMessage::Versions(message)));
    }),
    ("empty trash", |screen| {
        show(screen, Dialog::Confirm(Confirm::EmptyTrash));
    }),
    ("clear recent", |screen| {
        show(screen, Dialog::Confirm(Confirm::ClearRecent));
    }),
    ("open many", |screen| {
        let paths = (0..40)
            .map(|at| screen.path(&format!("{at}.txt")))
            .collect();
        let how = OpenHow::Default;
        show(screen, Dialog::Confirm(Confirm::Open(Many { paths, how })));
    }),
    ("old trash", |screen| {
        let (items, days) = (12_345, 30);
        show(screen, Dialog::Confirm(Confirm::OldTrash { items, days }));
    }),
    ("close tabs", |screen| {
        let ask_again = true;
        show(screen, Dialog::Confirm(Confirm::CloseTabs { ask_again }));
    }),
    ("overwrite", |screen| {
        let path = screen.path(LONG);
        show(screen, Dialog::Confirm(Confirm::Overwrite(path)));
    }),
    ("launcher", |screen| {
        launcher(
            screen,
            "[Desktop Entry]\nType=Application\nName=Start\nTerminal=true\nPath=/opt/start\n\
             Exec=start --with many --words and --a /long/path/to/a/file.txt\n",
        );
    }),
    ("address", |screen| {
        launcher(
            screen,
            "[Desktop Entry]\nType=Link\nName=Page\nURL=https://example.org/a/long/address\n",
        );
    }),
    ("broken link", |screen| {
        let (path, target) = (screen.path(LONG), PathBuf::from("/nowhere/at/all"));
        let removable = true;
        show(
            screen,
            Dialog::BrokenLink {
                path,
                target,
                removable,
            },
        );
    }),
    ("folder name", |screen| {
        let path = screen.path("Music");
        show(
            screen,
            Dialog::FolderName(FolderName {
                path,
                name: "a/b".into(),
                problem: Some("A name cannot contain a slash or be longer than this".into()),
                busy: false,
            }),
        );
    }),
    ("save search", |screen| {
        screen.key("ctrl+f");
        screen.write("letter");
        screen.command(Command::SaveSearch);
    }),
    ("search name", |screen| {
        show(
            screen,
            Dialog::SearchName {
                from: "Letters".into(),
                name: "Letters".into(),
            },
        );
    }),
    ("new tag", |screen| {
        screen.send(Message::Dialog(DialogMessage::Tag(TagMessage::New {
            for_selection: false,
        })));
    }),
    ("remove tag", |screen| {
        let name = "Work".to_string();
        let from_files = true;
        show(screen, Dialog::Tag(TagDialog::Remove { name, from_files }));
    }),
    ("facts", |screen| facts(screen, PropertiesPage::General)),
    ("permissions", |screen| {
        facts(screen, PropertiesPage::Permissions);
    }),
    ("checksums", |screen| {
        facts(screen, PropertiesPage::Checksums);
    }),
    ("appearance", |screen| {
        page(screen, PreferencesPage::Appearance);
    }),
    ("view", |screen| page(screen, PreferencesPage::View)),
    ("behaviour", |screen| {
        page(screen, PreferencesPage::Behaviour);
    }),
    ("sidebar", |screen| page(screen, PreferencesPage::Sidebar)),
    ("toolbar", |screen| page(screen, PreferencesPage::Toolbar)),
    ("shortcuts", |screen| {
        page(screen, PreferencesPage::Shortcuts);
    }),
    ("actions", |screen| page(screen, PreferencesPage::Actions)),
    ("action", |screen| {
        page(screen, PreferencesPage::Actions);
        screen.send(Message::Dialog(DialogMessage::EditAction(Some(0))));
    }),
];

fn openings() -> impl Iterator<Item = &'static Opening> {
    OPENINGS.iter().chain(&QUESTIONS).chain(&NEW).chain(&OTHERS)
}

fn full(size: f32) -> Config {
    let mut config = plain();
    config.appearance.font_size = size;
    *config.tags = vec![Tag {
        name: "Work".into(),
        ..Tag::default()
    }];
    config.servers = vec![Server {
        name: "Films".into(),
        uri: "smb://server/films".into(),
    }];
    config.actions = vec![Action {
        name: "Convert".into(),
        command: "convert %f %f.png".into(),
        shortcut: "Ctrl+T".into(),
        ..Action::default()
    }];
    config
}

fn every_text(screen: &mut Screen) -> Vec<(String, Rectangle)> {
    screen.find_all(|candidate| match candidate {
        Candidate::Text {
            content, bounds, ..
        } => Some((content.to_string(), bounds)),
        _ => None,
    })
}

fn written(screen: &mut Screen) -> Vec<(String, Rectangle)> {
    let dialogs = std::mem::take(&mut screen.app.dialogs);
    let below = every_text(screen).len();
    screen.app.dialogs = dialogs;
    every_text(screen).split_off(below)
}

fn names(screen: &Screen) -> Vec<String> {
    let home = screen.home();
    let plain = |text: &str| text.replace(char::is_control, " ");
    let mut names = vec![plain(LONG), plain(&awkward()), "F".repeat(200)];
    names.extend(screen.names().iter().map(|name| plain(name)));
    names.push(home.display().to_string());
    if let Some(Dialog::Properties(state)) = screen.app.dialogs.last()
        && let Some(facts) = &state.facts
    {
        names.extend(facts.owner.clone());
        names.extend(facts.group.clone());
    }
    for name in [
        "/x",
        "/folder/folder/folder/folder/folder/folder/folder/folder/folder/folder",
        "smb://server/films",
        "convert %f %f.png",
        "https://a.example/files/report.pdf?key=1",
        "Convert",
        "File system",
        "Plain text document",
        "Connect to server",
        "Documents",
    ] {
        names.push(name.into());
    }
    names
}

fn is_a_name(shown: &str, names: &[String]) -> bool {
    let parts: Vec<&str> = shown.split('…').collect();
    parts.windows(2).all(|pair| {
        let before: Vec<char> = pair[0].trim_end().chars().rev().take(3).collect();
        let before: String = before.into_iter().rev().collect();
        names.iter().any(|name| name.contains(before.trim()))
    })
}

fn is_cut(style: Style, text: &str, bounds: Rectangle) -> bool {
    if text.contains(char::is_control) || text.is_empty() {
        return false;
    }
    let line = [0.86, 1.0, 1.1, 1.2]
        .into_iter()
        .map(|part| style.size * part)
        .find(|size| (size * 1.3 - bounds.height).abs() < 0.5);
    if let Some(size) = line {
        return measure::width(style, text, size) > bounds.width + 1.5;
    }
    let picker = style.size * 1.3 + 12.0;
    (picker - bounds.height).abs() < 0.5
        && measure::width(style, text, style.size) > bounds.width - 20.0 - style.size
}

fn kind(dialog: &Dialog) -> &'static str {
    match dialog {
        Dialog::Conflict { .. } => "conflict",
        Dialog::Failure { .. } => "failure",
        Dialog::Question(_) => "question",
        Dialog::ChangeIcon(_) => "icon",
        Dialog::WebDrop(_) => "web drop",
        Dialog::Confirm(_) => "confirm",
        Dialog::New(_) => "new",
        Dialog::BulkRename(_) => "rename",
        Dialog::Compress(_) => "compress",
        Dialog::Password(_) => "password",
        Dialog::Connect(_) => "connect",
        Dialog::OpenWith(_) => "open with",
        Dialog::Executable(_) => "executable",
        Dialog::Launcher(_) => "launcher",
        Dialog::BrokenLink { .. } => "broken link",
        Dialog::FolderName(_) => "folder name",
        Dialog::Choose(_) => "choose",
        Dialog::Pattern(_) => "pattern",
        Dialog::BookmarkName { .. } => "bookmark",
        Dialog::SaveSearch(_) => "save search",
        Dialog::SearchName { .. } => "search name",
        Dialog::Properties(_) => "properties",
        Dialog::Versions(_) => "versions",
        Dialog::Preferences(_) => "preferences",
        Dialog::Tag(_) => "tag",
        Dialog::About => "about",
    }
}

const KINDS: usize = 26;

const MOUNT: &str = "Error mounting /dev/sdb1 at /run/media/me/x: wrong fs type, bad option, bad superblock on /dev/sdb1, missing codepage or helper program, or other error";
const DENIED: &str = "You do not have permission to open this folder";
const WRITING: &str =
    "Copy to Music was cancelled. The drive may still be writing, eject it before you remove it";

fn place(screen: &mut Screen, location: Location) {
    let id = screen.app.pane().id;
    screen.app.navigate(id, location);
    screen.send(Message::Nothing);
}

fn failed(screen: &mut Screen, text: &str) {
    screen.app.pane_mut().entries = Vec::new();
    screen.app.pane_mut().status = pane::Status::Failed(text.into());
    screen.send(Message::Nothing);
}

fn told(screen: &mut Screen, text: &str, action: bool) {
    let action = action.then(|| ("Try again".into(), Message::Nothing));
    screen.app.toast_with(ToastKind::Error, text, action);
    screen.send(Message::Nothing);
}

fn looked_at(screen: &mut Screen, name: &str) {
    screen.select(&[name]);
    screen.key("shift+space");
    assert!(screen.app.quick_look.is_some());
    screen.settle();
}

const PLACES: [Opening; 17] = [
    ("trash", |screen| place(screen, Location::Trash)),
    ("recent", |screen| place(screen, Location::Recent)),
    ("network", |screen| place(screen, Location::Network)),
    ("tag", |screen| place(screen, Location::Tag("Work".into()))),
    ("empty", |screen| {
        let empty = screen.path("Documents/empty");
        fs::create_dir_all(&empty).unwrap();
        write(empty.join(".hidden"), "x");
        place(screen, Location::Path(empty));
    }),
    ("filter", |screen| {
        screen.command(Command::Filter);
        screen.write("letters");
    }),
    ("denied", |screen| failed(screen, DENIED)),
    ("not mounted", |screen| failed(screen, MOUNT)),
    ("message", |screen| told(screen, WRITING, false)),
    ("offer", |screen| told(screen, WRITING, true)),
    ("long message", |screen| told(screen, MOUNT, false)),
    ("messages", |screen| {
        told(screen, DENIED, false);
        told(screen, WRITING, true);
    }),
    ("file", |screen| {
        let text = "a line of text\n".repeat(80_000);
        write(screen.path("alpha.txt"), text);
        looked_at(screen, "alpha.txt");
    }),
    ("data", |screen| {
        fs::write(screen.path("alpha.txt"), [0, 159, 146, 150]).unwrap();
        looked_at(screen, "alpha.txt");
    }),
    ("no preview", |screen| {
        looked_at(screen, "alpha.txt");
        let look = screen.app.quick_look.as_mut().unwrap();
        look.preview = Some(Err(MOUNT.into()));
        screen.send(Message::Nothing);
    }),
    ("panel", |screen| {
        let text = "a line of text\n".repeat(80_000);
        write(screen.path("alpha.txt"), text);
        screen.command(Command::TogglePreview);
        screen.select(&["alpha.txt"]);
        screen.settle();
    }),
    ("search", |screen| {
        screen.command(Command::Search);
        screen.write("letter");
        screen.key("enter");
        screen.settle();
    }),
];

fn faults(screen: &mut Screen, names: &[String], shown: Vec<(String, Rectangle)>) -> Vec<String> {
    let style = screen.app.style;
    let fault = |(text, bounds): (String, Rectangle)| {
        let what = if text.contains('…') && !is_a_name(&text, names) {
            "shortened"
        } else if is_cut(style, &text, bounds) {
            "cut"
        } else if bounds.height < 1.0 && !text.is_empty() {
            "without a place"
        } else {
            return None;
        };
        Some(format!("{what} “{text}” {bounds:?}"))
    };
    shown.into_iter().filter_map(fault).collect()
}

fn places_are_whole(size: f32) {
    let mut wrong = BTreeSet::new();
    for (name, open) in &PLACES {
        for (width, height) in WINDOWS {
            let mut config = full(size);
            config.interface.status_bar = false;
            let mut screen = crowded(config);
            screen.resize(width, height);
            open(&mut screen);
            let names = names(&screen);
            let shown = every_text(&mut screen);
            let seen = screen.texts();
            for (text, bounds) in &shown {
                let button = ["Try again", "Clear filter"].contains(&text.as_str());
                let whole = |known: &(String, Rectangle)| {
                    known.0 == *text && known.1.height > bounds.height - 0.5
                };
                if button && !seen.iter().any(whole) {
                    wrong.insert(format!("{name} {width}: “{text}” is out of sight"));
                }
            }
            for fault in faults(&mut screen, &names, shown) {
                wrong.insert(format!("{name} {width}: {fault}"));
            }
        }
    }
    let list: Vec<&str> = wrong.iter().map(String::as_str).collect();
    assert!(
        wrong.is_empty(),
        "{} texts\n{}",
        list.len(),
        list.join("\n")
    );
}

#[test]
fn every_message_is_shown_whole_in_normal_letters() {
    places_are_whole(14.0);
}

#[test]
fn every_message_is_shown_whole_in_large_letters() {
    places_are_whole(20.0);
}

#[test]
fn the_problems_of_the_file_chooser_are_shown_whole() {
    for size in [11.0, 14.0, 20.0, 24.0] {
        for (width, height) in WINDOWS {
            for text in [
                "Items in an archive cannot be chosen. Extract them first",
                "Folders are selected. Select only files",
                "Choose a folder to save in",
            ] {
                let mut screen = chooser::with(full(size), |_| chooser::saving("letter.txt"));
                screen.resize(width, height);
                screen.app.chooser.as_mut().unwrap().problem = Some(text.into());
                screen.send(Message::Nothing);
                assert!(screen.shows(text), "{size} {width}: {:?}", screen.texts());
            }
        }
    }
}

#[test]
fn every_message_is_shown_whole_in_the_largest_letters() {
    places_are_whole(24.0);
}

fn focusable(screen: &mut Screen) -> Vec<Rectangle> {
    screen.find_all(|candidate| match candidate {
        Candidate::Focusable { visible_bounds, .. } => visible_bounds,
        _ => None,
    })
}

#[test]
fn everything_that_can_be_clicked_in_a_dialog_takes_the_focus() {
    let mut wrong = BTreeSet::new();
    for (name, open) in openings() {
        let mut screen = crowded(full(14.0));
        open(&mut screen);
        screen.resize(1200.0, 800.0);
        if matches!(screen.app.dialogs.last(), Some(Dialog::OpenWith(_))) {
            let chosen = |screen: &Screen| match screen.app.dialogs.last() {
                Some(Dialog::OpenWith(open)) => open.selected.clone(),
                _ => None,
            };
            let first = chosen(&screen);
            screen.key("down");
            assert_ne!(chosen(&screen), first);
            continue;
        }
        if *name == "versions list" {
            screen.key("down");
            let Some(Dialog::Versions(versions)) = screen.app.dialogs.last() else {
                panic!("the dialog closed");
            };
            assert_eq!(versions.selected, 1);
            continue;
        }
        let area = written(&mut screen)
            .into_iter()
            .map(|(_, bounds)| bounds)
            .reduce(|all, bounds| all.union(&bounds))
            .expect("a dialog with texts")
            .expand(20.0);
        let area = area
            .intersection(&Rectangle::with_size(Size::new(1200.0, 800.0)))
            .expect("a dialog in the window");
        let clicked = screen.pointed(area, 12);
        assert!(!clicked.is_empty(), "{name}");
        let reached = focusable(&mut screen);
        for point in clicked {
            if !reached.iter().any(|stop| stop.expand(3.0).contains(point)) {
                wrong.insert(format!("{name}: {point:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_small_dialog_scrolls_to_the_control_with_the_focus() {
    let mut wrong = BTreeSet::new();
    for (name, open) in openings() {
        let mut screen = crowded(full(24.0));
        open(&mut screen);
        screen.resize(420.0, 300.0);
        let mut places: Vec<Rectangle> = Vec::new();
        for _ in 0..80 {
            screen.key("tab");
            let whole = screen.find_all(|candidate| match candidate {
                Candidate::Focusable {
                    bounds,
                    visible_bounds,
                    state,
                    ..
                } if state.is_focused() => Some((bounds, visible_bounds)),
                _ => None,
            });
            let [(bounds, seen)] = whole.as_slice() else {
                panic!("{name}: {} controls have the focus", whole.len());
            };
            if places.first() == Some(bounds) {
                break;
            }
            places.push(*bounds);
            let seen = seen.unwrap_or_default();
            if seen.height < bounds.height.min(30.0) - 1.0 {
                wrong.insert(format!("{name}: {} of {}", seen.height, bounds.height));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

fn dialogs_are_whole(size: f32) {
    let mut wrong = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for (name, open) in openings() {
        let mut screen = crowded(full(size));
        open(&mut screen);
        let dialog = screen.app.dialogs.last();
        seen.insert(kind(
            dialog.unwrap_or_else(|| panic!("{name} did not open")),
        ));
        let names = names(&screen);
        for (width, height) in WINDOWS {
            screen.resize(width, height);
            let shown = written(&mut screen);
            for fault in faults(&mut screen, &names, shown) {
                wrong.insert(format!("{name} {width}: {fault}"));
            }
        }
    }
    let list: Vec<&str> = wrong.iter().map(String::as_str).collect();
    assert!(
        wrong.is_empty(),
        "{} texts\n{}",
        list.len(),
        list.join("\n")
    );
    assert_eq!(seen.len(), KINDS, "{seen:?}");
}

#[test]
fn every_dialog_shows_its_sentences_whole_in_small_letters() {
    dialogs_are_whole(11.0);
}

#[test]
fn every_dialog_shows_its_sentences_whole_in_normal_letters() {
    dialogs_are_whole(14.0);
}

#[test]
fn every_dialog_shows_its_sentences_whole_in_large_letters() {
    dialogs_are_whole(20.0);
}

#[test]
fn every_dialog_shows_its_sentences_whole_in_the_largest_letters() {
    dialogs_are_whole(24.0);
}

fn light(colour: Color) -> f32 {
    let part = |value: f32| {
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * part(colour.r) + 0.7152 * part(colour.g) + 0.0722 * part(colour.b)
}

fn over(colour: Color, ground: Color) -> Color {
    let blend = |front: f32, back: f32| front * colour.a + back * (1.0 - colour.a);
    Color::from_rgb(
        blend(colour.r, ground.r),
        blend(colour.g, ground.g),
        blend(colour.b, ground.b),
    )
}

fn contrast(front: Color, back: Color) -> f32 {
    let (front, back) = (light(over(front, back)), light(back));
    (front.max(back) + 0.05) / (front.min(back) + 0.05)
}

#[test]
fn the_texts_of_buttons_are_readable_in_every_theme() {
    let generated = include_str!("../fixtures/zesthue.toml");
    let generated = theme::parse("generated", generated).unwrap();
    for theme in [Theme::dark(), Theme::light(), generated] {
        for opacity in [1.0, 0.2] {
            let mut config = plain();
            config.appearance.opacity = opacity;
            let style = Style::new(&theme, &config);
            for look in [
                Look::Flat,
                Look::Selected,
                Look::Outlined,
                Look::Primary,
                Look::Danger,
            ] {
                for status in [Status::Active, Status::Hovered, Status::Pressed] {
                    let button = kit::button_style(style, look, status);
                    let Some(Background::Color(ground)) = button.background else {
                        panic!("{look:?} has no background");
                    };
                    let ground = over(ground, style.raised);
                    let found = contrast(button.text_color, ground);
                    let what = format!("{} {opacity} {look:?} {status:?}: {found}", theme.name);
                    assert!(found >= 4.0, "{what}");
                }
            }
        }
    }
}

#[test]
fn the_large_preview_hides_the_files_behind_it() {
    let mut config = plain();
    config.appearance.opacity = 0.5;
    let mut screen = Screen::with(config, sample);
    let behind = screen.text_at("alpha.txt");
    let ground = |screen: &mut Screen| {
        let mut colours: Vec<_> = screen.colours(behind);
        colours.sort_by(|a, b| a.r.total_cmp(&b.r));
        colours.dedup();
        colours.len()
    };
    assert!(ground(&mut screen) > 1);
    looked_at(&mut screen, "beta.txt");
    assert!(
        !screen
            .texts()
            .iter()
            .any(|(text, bounds)| { text != "alpha.txt" && bounds.intersects(&behind) })
    );
    assert_eq!(ground(&mut screen), 1);
}

#[test]
fn the_entry_that_deletes_is_readable_in_a_window_that_is_see_through() {
    let mut config = plain();
    config.appearance.opacity = 0.2;
    let mut screen = Screen::with(config, sample);
    screen.menu_on("alpha.txt");
    let entry = screen.text_at(Command::Delete.title());
    screen.move_to(entry.center());
    let danger = screen.app.style.danger;
    let found = screen
        .colours(entry)
        .into_iter()
        .map(|colour| contrast(colour, danger))
        .fold(1.0, f32::max);
    assert!(found >= 4.0, "{found}");
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn pictures() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pictures");
    for (theme, size, width, height) in [
        ("dark", 14.0, 1200.0, 800.0),
        ("light", 14.0, 420.0, 300.0),
        ("dark", 24.0, 420.0, 300.0),
        ("light", 24.0, 1200.0, 800.0),
    ] {
        for (name, open) in PLACES.iter().chain(&OTHERS) {
            let mut config = full(size);
            config.appearance.theme = theme.into();
            let mut screen = crowded(config);
            screen.system_icons();
            screen.resize(width, height);
            open(&mut screen);
            let file = format!("shown-{name}-{theme}-{size}.png");
            screen.picture(folder.join(file));
        }
    }
}
