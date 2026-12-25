use super::{attach, devices, internal, stick};
use crate::support::{Screen, plain, sample};
use iced::mouse::Button;
use iced::{Point, Vector};
use zestfiles::app::dialog::{Dialog, PreferencesPage};
use zestfiles::app::message::{Loaded, Message};
use zestfiles::ui::sidebar::ids;
use zestfiles_core::config::{Config, Section, load};
use zestfiles_core::devices::Device;
use zestfiles_core::network::{Host, Origin, Protocol, Server, Share};

fn host(name: &str, uri: &str) -> Host {
    Host {
        name: name.into(),
        uri: uri.into(),
        protocol: Protocol::Smb,
    }
}

fn screen(change: impl FnOnce(&mut Config)) -> Screen {
    let mut config = plain();
    config.servers.push(Server {
        name: "Films".into(),
        uri: "smb://nas/films/".into(),
    });
    change(&mut config);
    let mut screen = Screen::with(config, sample);
    screen.resize(1000.0, 1200.0);
    fill(&mut screen);
    screen
}

fn fill(screen: &mut Screen) {
    let share = Share {
        label: "Album".into(),
        source: "//nas/my album".into(),
        path: screen.path("Pictures"),
        protocol: Protocol::Smb,
        origin: Origin::Fstab,
        mounted: true,
    };
    let unnamed = Device {
        uuid: String::new(),
        ..stick("sr", 0, "Disc")
    };
    devices(screen, &[internal(), stick("sdq", 1, "Photos"), unnamed]);
    screen.send(Message::Loaded(Loaded::Shares(vec![share])));
    screen.send(Message::Loaded(Loaded::Hosts(vec![
        host("Printer", "smb://printer"),
        host("Films again", "smb://nas/films"),
    ])));
}

fn right_click(screen: &mut Screen, text: &str) {
    let (_, bounds) = sidebar(screen)
        .into_iter()
        .find(|(label, _)| label == text)
        .unwrap_or_else(|| panic!("{text} is not in the sidebar"));
    screen.click_at(bounds.center(), Button::Right);
}

fn sidebar(screen: &mut Screen) -> Vec<(String, iced::Rectangle)> {
    let area = screen.bounds(ids::scroll());
    let mut texts = screen.texts();
    texts.retain(|(_, bounds)| area.contains(bounds.center()));
    texts
}

fn shows(screen: &mut Screen, text: &str) -> bool {
    sidebar(screen).iter().any(|(label, _)| label == text)
}

fn hidden(screen: &Screen) -> Vec<String> {
    let (saved, warnings) = load(&screen.app.env.config_file).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(saved.interface, screen.app.config.interface);
    saved.interface.hidden_devices
}

#[test]
fn a_drive_a_server_and_a_share_are_hidden_from_their_menu() {
    let mut screen = screen(|_| {});
    for name in ["Photos", "Disc", "Album", "Films", "Printer"] {
        right_click(&mut screen, name);
        screen.choose("Hide");
        assert!(!shows(&mut screen, name), "{name} is still shown");
    }
    assert!(shows(&mut screen, "Data"));
    assert!(!shows(&mut screen, "Films again"));
    assert_eq!(screen.app.config.servers.len(), 1);
    let entries = hidden(&screen);
    assert_eq!(entries[0], "sdq-1 Photos");
    assert_eq!(entries[1], "/dev/sr0 Disc");
    assert_eq!(entries.len(), 5);

    fill(&mut screen);
    assert!(!shows(&mut screen, "Photos") && !shows(&mut screen, "Album"));
    let elsewhere = Device {
        node: "/dev/sdx1".into(),
        ..stick("sdq", 1, "Photos")
    };
    devices(&mut screen, &[elsewhere]);
    assert!(!shows(&mut screen, "Photos"));
    assert!(shows(&mut screen, "All devices are hidden"));
    fill(&mut screen);

    right_click(&mut screen, "Data");
    screen.choose("Photos");
    assert!(shows(&mut screen, "Photos"));
    right_click(&mut screen, "Photos");
    screen.choose("Films");
    assert!(shows(&mut screen, "Films"));
    right_click(&mut screen, "Films");
    screen.choose("Show all");
    for name in ["Disc", "Album", "Printer"] {
        assert!(shows(&mut screen, name), "{name} is still hidden");
    }
    assert!(hidden(&screen).is_empty());
}

#[test]
fn hidden_entries_come_back_from_the_titles_and_the_empty_part() {
    let mut screen = screen(|config| {
        config.interface.sections = vec![Section::Devices];
        config.interface.hidden_devices = vec!["SDQ-1 Photos".into(), "sdz-9".into()];
    });
    screen.send(Message::Loaded(Loaded::Devices(Vec::new())));
    let title = screen.bounds(ids::title(Section::Devices));
    let point = title.center() + Vector::new(20.0, 2.0);
    screen.click_at(point, Button::Right);
    assert_eq!(screen.app.menu.as_ref().unwrap().position, point);
    assert!(screen.app.sidebar.collapsed.is_empty());
    screen.choose("Photos");
    assert_eq!(hidden(&screen), ["sdz-9"]);

    let area = screen.bounds(ids::scroll());
    let point = Point::new(area.center_x(), area.y + area.height - 30.0);
    screen.click_at(point, Button::Right);
    assert_eq!(screen.app.menu.as_ref().unwrap().position, point);
    screen.choose("sdz-9");
    assert!(hidden(&screen).is_empty());

    screen.click_at(point, Button::Right);
    screen.click("Sidebar preferences");
    let Some(Dialog::Preferences(preferences)) = screen.app.dialogs.last() else {
        panic!("no preferences");
    };
    assert_eq!(preferences.page, PreferencesPage::Sidebar);
    assert!(screen.app.menu.is_none());
}

#[test]
fn a_hidden_drive_is_not_announced() {
    let mut screen = screen(|config| {
        config.interface.hidden_devices = vec!["sdv-1 Backup".into()];
    });
    for (disk, number, toasts) in [("sdv", 51, 0), ("sdw", 52, 1)] {
        attach(&screen, disk, number, "");
        let mut present = vec![internal(), stick("sdq", 1, "Photos")];
        present.push(stick(disk, 1, "Backup"));
        devices(&mut screen, &present);
        assert_eq!(screen.toasts().len(), toasts, "{disk}");
    }
}

#[test]
fn an_encrypted_drive_stays_hidden_when_it_is_unlocked() {
    let list = |children: &str| {
        let text = format!(
            "{{\"blockdevices\":[{{\"name\":\"sdq\",\"path\":\"/dev/sdq\",\"type\":\"disk\",\
             \"rm\":true,\"hotplug\":true,\"size\":9000,\"fstype\":\"crypto_LUKS\",\
             \"label\":\"Safe\",\"uuid\":\"outer\",\"mountpoints\":[]{children}}}]}}"
        );
        zestfiles_core::devices::parse_lsblk(&text).unwrap()
    };
    let locked = list("");
    let open = list(
        ",\"children\":[{\"name\":\"luks\",\"path\":\"/dev/mapper/luks\",\"type\":\"crypt\",\
         \"size\":8000,\"fstype\":\"ext4\",\"label\":\"Secrets\",\"uuid\":\"inner\",\
         \"mountpoints\":[]}]",
    );
    assert!(locked[0].locked && !open[0].locked);
    let mut screen = screen(|config| config.interface.sections = vec![Section::Devices]);
    devices(&mut screen, &locked);
    right_click(&mut screen, "Safe");
    screen.choose("Hide");
    devices(&mut screen, &open);
    assert!(shows(&mut screen, "All devices are hidden"));
}
