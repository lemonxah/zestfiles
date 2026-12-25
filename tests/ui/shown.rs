use crate::dialogs::{LONG, OPENINGS, Opening, awkward, crowded, show};
use crate::jobs::QUESTIONS;
use crate::pictures::NEW;
use crate::support::{Screen, plain, write};
use iced::Rectangle;
use iced::widget::selector::Candidate;
use std::collections::BTreeSet;
use std::path::PathBuf;
use zestfiles::app::dialog::{
    Confirm, Dialog, DialogMessage, FolderName, OpenHow, Opening as Many, PreferencesPage,
    PropertiesPage,
};
use zestfiles::app::message::Message;
use zestfiles::app::tags::{TagDialog, TagMessage};
use zestfiles::ui::measure;
use zestfiles::ui::style::Style;
use zestfiles_core::actions::Action;
use zestfiles_core::config::Config;
use zestfiles_core::keymap::Command;
use zestfiles_core::network::Server;
use zestfiles_core::tags::Tag;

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

const OTHERS: [Opening; 25] = [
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

fn written(screen: &mut Screen) -> Vec<(String, Rectangle)> {
    let all = |screen: &mut Screen| {
        screen.find_all(|candidate| match candidate {
            Candidate::Text {
                content, bounds, ..
            } => Some((content.to_string(), bounds)),
            _ => None,
        })
    };
    let dialogs = std::mem::take(&mut screen.app.dialogs);
    let below = all(screen).len();
    screen.app.dialogs = dialogs;
    all(screen).split_off(below)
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
        Dialog::Preferences(_) => "preferences",
        Dialog::Tag(_) => "tag",
    }
}

const KINDS: usize = 24;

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
            let style = screen.app.style;
            for (text, bounds) in written(&mut screen) {
                let what = if text.contains('…') && !is_a_name(&text, &names) {
                    "shortened"
                } else if is_cut(style, &text, bounds) {
                    "cut"
                } else {
                    continue;
                };
                wrong.insert(format!("{name} {width}: {what} “{text}” {bounds:?}"));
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
