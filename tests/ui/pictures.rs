use crate::chooser::{saving, start, types};
use crate::dialogs::Opening;
use crate::support::{Screen, plain, sample, write};
use crate::windows::web_drop::{install_curl, link};
use iced::Point;
use std::path::Path;
use zestfiles::app::dialog::{DialogMessage, PreferencesPage, PropertiesPage};
use zestfiles::app::ids;
use zestfiles::app::menu::{Menu, MenuMessage};
use zestfiles::app::message::{DragMessage, Message};
use zestfiles_core::chooser::Request;
use zestfiles_core::config::Config;
use zestfiles_core::config::ViewMode;
use zestfiles_core::keymap::Command;
use zestfiles_core::session::Session;

fn folder() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pictures")
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn menus() {
    for theme in ["dark", "light"] {
        let mut config = plain();
        config.appearance.theme = theme.into();
        let mut screen = Screen::with(config, sample);
        screen.system_icons();
        let entries = screen.app.context_menu();
        screen.app.menu = Some(Menu::new(Point::new(120.0, 60.0), entries));
        let path = screen.app.menu.as_ref().unwrap().find("Sort by").unwrap();
        screen.send(Message::Menu(MenuMessage::Hover(path)));
        screen.picture(folder().join(format!("menu-{theme}.png")));
    }
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn windows() {
    for (theme, mode) in [
        ("dark", ViewMode::Icons),
        ("dark", ViewMode::Details),
        ("light", ViewMode::Compact),
    ] {
        let mut config = plain();
        config.appearance.theme = theme.into();
        config.view.mode = mode;
        config.interface.preview = mode == ViewMode::Icons;
        let mut screen = Screen::with(config, |home| {
            sample(home);
            for name in [
                "Report 2026.pdf",
                "budget.ods",
                "bundle.zip",
                "song.flac",
                "clip.mkv",
                "main.rs",
                "notes with a rather long name that needs two lines.txt",
            ] {
                write(home.join(name), name.repeat(200));
            }
            image::RgbImage::from_fn(640, 400, |x, y| {
                image::Rgb([(x / 3) as u8, (y / 2) as u8, 140])
            })
            .save(home.join("gradient.png"))
            .unwrap();
        });
        screen.system_icons();
        screen.select(&["gradient.png"]);
        screen.settle();
        screen.picture(folder().join(format!("window-{theme}-{mode:?}.png")));
    }
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn dialogs() {
    for theme in ["dark", "light"] {
        for page in PreferencesPage::ALL {
            let mut config = plain();
            config.appearance.theme = theme.into();
            let mut screen = Screen::with(config, sample);
            screen.system_icons();
            screen.command(Command::Preferences);
            screen.send(Message::Dialog(DialogMessage::PreferencesPage(page)));
            screen.picture(folder().join(format!("preferences-{theme}-{page:?}.png")));
        }
        for page in [
            PropertiesPage::General,
            PropertiesPage::Permissions,
            PropertiesPage::Checksums,
        ] {
            let mut config = plain();
            config.appearance.theme = theme.into();
            let mut screen = Screen::with(config, sample);
            screen.system_icons();
            screen.select(&["alpha.txt"]);
            screen.command(Command::Properties);
            screen.send(Message::Dialog(DialogMessage::PropertiesPage(page)));
            screen.picture(folder().join(format!("properties-{theme}-{page:?}.png")));
        }
    }
}

const SIZES: [(&str, f32, f32, f32); 6] = [
    ("dark", 11.0, 1000.0, 700.0),
    ("light", 14.0, 1000.0, 700.0),
    ("dark", 24.0, 1200.0, 800.0),
    ("light", 24.0, 900.0, 700.0),
    ("light", 11.0, 420.0, 300.0),
    ("dark", 14.0, 420.0, 300.0),
];

fn varied(home: &Path) {
    sample(home);
    for name in [
        "Report 2026.pdf",
        "bundle.zip",
        "song.flac",
        "main.rs",
        "notes with a rather long name that needs two lines.txt",
    ] {
        write(home.join(name), name.repeat(200));
    }
    image::RgbImage::from_fn(1500, 1000, |x, y| {
        image::Rgb([(x / 6) as u8, (y / 4) as u8, 140])
    })
    .save(home.join("gradient.png"))
    .unwrap();
}

pub const NEW: [Opening; 4] = [
    ("link", |screen| {
        install_curl(screen, "exit 1");
        let point = screen.empty_point();
        let dropped = link(Some("The report of the year with a rather long title"));
        screen.send(Message::Drag(DragMessage::DropOther { point, dropped }));
    }),
    ("icon", |screen| {
        screen.select(&["Music"]);
        screen.command(Command::ChangeIcon);
    }),
    ("icon-own", |screen| {
        screen.select(&["Music"]);
        screen.command(Command::ChangeIcon);
        screen.click("Own picture");
    }),
    ("close", |screen| {
        screen.command(Command::NewTab);
        screen.command(Command::CloseWindow);
    }),
];

fn sized(theme: &str, size: f32) -> Config {
    let mut config = plain();
    config.appearance.theme = theme.into();
    config.appearance.font_size = size;
    config
}

#[test]
#[ignore = "writes pictures to target/pictures"]
fn sizes() {
    for (theme, size, width, height) in SIZES {
        let file =
            |name: &str| folder().join(format!("sizes/{name}-{theme}-{size}-{width}x{height}.png"));
        for mode in [ViewMode::Icons, ViewMode::Compact, ViewMode::Details] {
            let mut config = sized(theme, size);
            config.view.mode = mode;
            config.interface.preview = mode == ViewMode::Icons;
            config.interface.tree = mode == ViewMode::Details;
            let mut screen = Screen::with(config, varied);
            screen.system_icons();
            screen.resize(width, height);
            screen.select(&["gradient.png"]);
            screen.command(Command::NewTab);
            screen.command(Command::PreviousTab);
            screen.picture(file(&format!("window-{mode:?}")));
        }
        for page in PreferencesPage::ALL {
            let mut screen = Screen::with(sized(theme, size), sample);
            screen.system_icons();
            screen.resize(width, height);
            screen.command(Command::Preferences);
            screen.send(Message::Dialog(DialogMessage::PreferencesPage(page)));
            let list = screen.bounds(ids::setting(&format!("page:{}", page.title())));
            screen.move_to(list.center());
            for part in 1..=5 {
                screen.picture(file(&format!("preferences-{page:?}-{part}")));
                screen.wheel(-(list.height * 0.9 / 60.0));
            }
        }
        for (name, open) in NEW {
            let mut screen = Screen::with(sized(theme, size), varied);
            screen.system_icons();
            open(&mut screen);
            screen.resize(width, height);
            screen.picture(file(name));
        }
        let mut screen = Screen::with(sized(theme, size), varied);
        screen.system_icons();
        screen.resize(width, height);
        for name in ["gradient.png", "main.rs", "Documents", "song.flac"] {
            screen.select(&[name]);
            screen.command(Command::QuickLook);
            screen.picture(file(&format!("large-{name}")));
            screen.command(Command::QuickLook);
        }
        for name in ["gradient.png", "Music"] {
            screen.select(&[name]);
            screen.command(Command::Menu);
            screen.picture(file(&format!("menu-{name}")));
            screen.key("escape");
        }
        for (name, request) in [
            ("save", saving("Report 2026.pdf")),
            (
                "open",
                Request {
                    filters: types(),
                    ..Request::default()
                },
            ),
        ] {
            let config = sized(theme, size);
            let mut screen = start(config, Session::default(), varied, |_| request);
            screen.system_icons();
            screen.resize(width, height);
            screen.picture(file(&format!("chooser-{name}")));
        }
    }
}
