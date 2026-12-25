use crate::support::{Screen, plain, sample, write};
use iced::Point;
use zestfiles::app::dialog::{DialogMessage, PreferencesPage, PropertiesPage};
use zestfiles::app::menu::{Menu, MenuMessage};
use zestfiles::app::message::Message;
use zestfiles_core::config::ViewMode;
use zestfiles_core::keymap::Command;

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
