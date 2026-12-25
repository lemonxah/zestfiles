use super::App;
use super::menu::{Menu, MenuEntry};
use super::menus::item;
use super::message::{Message, SidebarItem, SidebarMessage};
use iced::Point;
use zestfiles_core::config::Interface;
use zestfiles_core::devices::Device;
use zestfiles_core::nav::Location;
use zestfiles_core::network::normalise_uri;

#[derive(Clone, Debug)]
pub enum HiddenMessage {
    Hide(SidebarItem),
    Show(String),
    ShowAll,
    Menu(Point),
}

pub struct Known {
    pub entry: String,
    pub name: String,
}

fn address(uri: &str) -> String {
    let uri = normalise_uri(uri).unwrap_or_else(|_| uri.to_string());
    let mut address = String::new();
    for letter in uri.trim_end_matches('/').chars() {
        if letter.is_whitespace() || letter.is_control() {
            let mut bytes = [0; 4];
            for byte in letter.encode_utf8(&mut bytes).bytes() {
                address.push_str(&format!("%{byte:02X}"));
            }
        } else {
            address.push(letter);
        }
    }
    address
}

fn device_key(device: &Device) -> String {
    if device.uuid.is_empty() {
        address(&device.node.to_string_lossy())
    } else {
        device.uuid.clone()
    }
}

fn entry_key(entry: &str) -> String {
    let key = entry.split_whitespace().next().unwrap_or_default();
    if key.contains("://") {
        address(key)
    } else {
        key.to_string()
    }
}

fn is_same(entry: &str, key: &str) -> bool {
    !key.is_empty() && entry_key(entry).eq_ignore_ascii_case(key)
}

fn known(key: String, name: &str) -> Known {
    let name: Vec<&str> = name.split_whitespace().collect();
    let name = name.join(" ");
    Known {
        entry: format!("{key} {name}").trim_end().to_string(),
        name: if name.is_empty() { key } else { name },
    }
}

fn key_of(item: &SidebarItem) -> Option<String> {
    match item {
        SidebarItem::Device(device) => Some(device_key(device)),
        SidebarItem::Share(share) => Some(address(&share.source)),
        SidebarItem::Host(host) => Some(address(&host.uri)),
        SidebarItem::Place(_)
        | SidebarItem::Bookmark(_)
        | SidebarItem::Tag(_)
        | SidebarItem::Search(_)
        | SidebarItem::Folder(_) => None,
    }
}

pub fn show_device(interface: &mut Interface, entry: &str) {
    let key = entry_key(entry);
    interface
        .hidden_devices
        .retain(|hidden| !is_same(hidden, &key));
}

pub fn hide_device(interface: &mut Interface, entry: &str) {
    show_device(interface, entry);
    interface.hidden_devices.push(entry.to_string());
}

impl App {
    fn is_hidden(&self, key: &str) -> bool {
        let mut hidden = self.config.interface.hidden_devices.iter();
        hidden.any(|entry| is_same(entry, key))
    }

    pub fn shows_device(&self, device: &Device) -> bool {
        !self.is_hidden(&device_key(device))
    }

    pub fn shows_address(&self, uri: &str) -> bool {
        self.config.interface.hidden_devices.is_empty() || !self.is_hidden(&address(uri))
    }

    pub fn known_places(&self) -> Vec<Known> {
        let home = Location::Path(self.env.home.clone());
        let place = |location: &Location, name: &str| Known {
            entry: location.to_text(),
            name: name.into(),
        };
        let mut places: Vec<Known> = self
            .sidebar
            .places
            .iter()
            .map(|known| place(&Location::Path(known.path.clone()), &known.label))
            .collect();
        if places.iter().all(|known| known.entry != home.to_text()) {
            places.insert(0, place(&home, "Home"));
        }
        places.extend([
            place(&Location::Recent, "Recent"),
            place(&Location::Trash, "Trash"),
        ]);
        let root = Location::Path("/".into());
        if root != home {
            places.push(place(&root, "File system"));
        }
        for hidden in &self.config.interface.hidden_places {
            if places.iter().all(|known| known.entry != *hidden) {
                places.push(Known {
                    entry: hidden.clone(),
                    name: hidden.clone(),
                });
            }
        }
        places
    }

    pub fn known_devices(&self) -> Vec<Known> {
        let sidebar = &self.sidebar;
        let devices = sidebar
            .devices
            .iter()
            .map(|(device, _)| known(device_key(device), &device.label));
        let shares = sidebar
            .shares
            .iter()
            .map(|share| known(address(&share.source), &share.label));
        let hosts = self
            .servers()
            .into_iter()
            .chain(sidebar.hosts.iter().cloned())
            .map(|host| known(address(&host.uri), &host.name));
        let absent = self.config.interface.hidden_devices.iter().map(|entry| {
            let (_, name) = entry.split_once(' ').unwrap_or_default();
            known(entry_key(entry), name)
        });
        let mut all: Vec<Known> = Vec::new();
        for device in devices.chain(shares).chain(hosts).chain(absent) {
            let key = entry_key(&device.entry);
            if !key.is_empty() && !all.iter().any(|known| is_same(&known.entry, &key)) {
                all.push(device);
            }
        }
        all
    }

    pub fn hides_place(&self, entry: &str) -> bool {
        let mut hidden = self.config.interface.hidden_places.iter();
        hidden.any(|place| place == entry)
    }

    pub fn hides_device(&self, entry: &str) -> bool {
        self.is_hidden(&entry_key(entry))
    }

    pub(super) fn hide_entry(&self, target: &SidebarItem) -> MenuEntry {
        let hide = HiddenMessage::Hide(target.clone());
        item("Hide", "", Message::Sidebar(SidebarMessage::Hidden(hide)))
    }

    pub(super) fn show_hidden_entry(&self) -> MenuEntry {
        let mut hidden: Vec<Known> = self.known_places();
        hidden.retain(|known| self.hides_place(&known.entry));
        let mut devices = self.known_devices();
        devices.retain(|known| self.hides_device(&known.entry));
        hidden.extend(devices);
        let show = |label: &str, message| {
            item(label, "", Message::Sidebar(SidebarMessage::Hidden(message)))
        };
        let several = hidden.len() > 1;
        let mut entries: Vec<MenuEntry> = hidden
            .iter()
            .map(|known| show(&known.name, HiddenMessage::Show(known.entry.clone())))
            .collect();
        if several {
            entries.push(MenuEntry::Separator);
            entries.push(show("Show all", HiddenMessage::ShowAll));
        }
        MenuEntry::Submenu {
            label: "Show hidden".into(),
            icon: "",
            entries,
        }
    }

    pub(super) fn hidden_message(&mut self, message: HiddenMessage) {
        match message {
            HiddenMessage::Hide(SidebarItem::Place(location)) => {
                let place = location.to_text();
                self.change_config(|config| {
                    if !config.interface.hidden_places.contains(&place) {
                        config.interface.hidden_places.push(place);
                    }
                });
            }
            HiddenMessage::Hide(target) => {
                let Some(key) = key_of(&target) else {
                    return;
                };
                let entry = self
                    .known_devices()
                    .into_iter()
                    .find(|known| is_same(&known.entry, &key))
                    .map_or(key, |known| known.entry);
                self.change_config(|config| hide_device(&mut config.interface, &entry));
            }
            HiddenMessage::Show(entry) => self.change_config(|config| {
                let interface = &mut config.interface;
                interface.hidden_places.retain(|place| *place != entry);
                show_device(interface, &entry);
            }),
            HiddenMessage::ShowAll => self.change_config(|config| {
                config.interface.hidden_places.clear();
                config.interface.hidden_devices.clear();
            }),
            HiddenMessage::Menu(point) => {
                let preferences = Message::Sidebar(SidebarMessage::Preferences);
                let entries = vec![
                    self.show_hidden_entry(),
                    item("Sidebar preferences", "preferences-system", preferences),
                ];
                self.menu = Some(Menu::new(point, entries));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_entry_is_found_by_its_first_word() {
        assert!(is_same("ab-CD Backup drive", "AB-cd"));
        assert!(is_same("ab-CD", "ab-CD"));
        assert!(!is_same("ab-CDE Backup", "ab-CD"));
        assert!(!is_same("Backup ab-CD", "ab-CD"));
        assert!(!is_same("", "") && !is_same("  ", ""));
        assert!(is_same(
            "smb://nas/films/ Films",
            &address("smb://nas/films")
        ));
        assert!(!is_same("smb://nas Files", &address("smb://nas/films")));
    }

    #[test]
    fn an_address_is_one_word() {
        assert_eq!(address("//nas/my films\n"), address("//nas/my films\n"));
        for uri in ["//nas/my films", "nas:/a\u{a0}b\n", "smb://nas/a%20b/"] {
            let key = address(uri);
            assert_eq!(key.split_whitespace().count(), 1, "{key}");
            assert!(is_same(&known(key.clone(), "a\nname").entry, &key), "{key}");
        }
    }

    #[test]
    fn hiding_twice_keeps_one_entry() {
        let mut interface = Interface::default();
        hide_device(&mut interface, "ab-CD Old name");
        hide_device(&mut interface, "AB-cd New name");
        hide_device(&mut interface, "ef Other");
        assert_eq!(interface.hidden_devices, ["AB-cd New name", "ef Other"]);
        show_device(&mut interface, "ab-cd");
        assert_eq!(interface.hidden_devices, ["ef Other"]);
    }
}
