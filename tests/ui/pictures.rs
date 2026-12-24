use crate::support::{Screen, plain, sample};
use iced::Point;
use zestfiles::app::menu::{Menu, MenuMessage};
use zestfiles::app::message::Message;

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
