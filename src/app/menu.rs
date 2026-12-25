use crate::app::message::Message;
use iced::Point;

#[derive(Clone, Debug)]
pub enum MenuEntry {
    Item {
        label: String,
        icon: &'static str,
        app_icon: Option<String>,
        shortcut: String,
        checked: Option<bool>,
        enabled: bool,
        danger: bool,
        message: Message,
    },
    Submenu {
        label: String,
        icon: &'static str,
        entries: Vec<MenuEntry>,
    },
    Separator,
}

impl MenuEntry {
    pub fn label(&self) -> &str {
        match self {
            Self::Item { label, .. } | Self::Submenu { label, .. } => label,
            Self::Separator => "",
        }
    }

    fn selectable(&self) -> bool {
        match self {
            Self::Item { enabled, .. } => *enabled,
            Self::Submenu { entries, .. } => !entries.is_empty(),
            Self::Separator => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Menu {
    pub position: Point,
    pub entries: Vec<MenuEntry>,
    pub open: Vec<usize>,
}

#[derive(Clone, Debug)]
pub enum MenuMessage {
    Open(Menu),
    Close,
    Hover(Vec<usize>),
    Choose(Vec<usize>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKey {
    Up,
    Down,
    Left,
    Right,
    Enter,
}

impl Menu {
    pub fn new(position: Point, entries: Vec<MenuEntry>) -> Self {
        Self {
            position,
            entries: tidy(entries),
            open: Vec::new(),
        }
    }

    pub fn get(&self, path: &[usize]) -> Option<&MenuEntry> {
        let (last, parents) = path.split_last()?;
        self.level(parents)?.get(*last)
    }

    pub fn level(&self, path: &[usize]) -> Option<&[MenuEntry]> {
        let mut entries = self.entries.as_slice();
        for index in path {
            match entries.get(*index)? {
                MenuEntry::Submenu { entries: inner, .. } => entries = inner,
                _ => return None,
            }
        }
        Some(entries)
    }

    pub fn find(&self, label: &str) -> Option<Vec<usize>> {
        fn search(entries: &[MenuEntry], label: &str) -> Option<Vec<usize>> {
            for (index, entry) in entries.iter().enumerate() {
                if entry.label() == label {
                    return Some(vec![index]);
                }
                if let MenuEntry::Submenu { entries, .. } = entry
                    && let Some(mut rest) = search(entries, label)
                {
                    rest.insert(0, index);
                    return Some(rest);
                }
            }
            None
        }
        search(&self.entries, label)
    }

    pub fn key(&mut self, key: MenuKey) -> Option<Vec<usize>> {
        match key {
            MenuKey::Up | MenuKey::Down => {
                let parents = self
                    .open
                    .split_last()
                    .map_or(&[][..], |(_, parents)| parents)
                    .to_vec();
                let entries = self.level(&parents)?;
                let count = entries.len();
                let current = self.open.last().copied();
                let next = (1..=count)
                    .map(|step| match (key, current) {
                        (MenuKey::Down, Some(at)) => (at + step) % count,
                        (MenuKey::Down, None) => step - 1,
                        (_, Some(at)) => (at + count - step % count) % count,
                        (_, None) => count - step,
                    })
                    .find(|index| entries[*index].selectable())?;
                self.open = parents;
                self.open.push(next);
                None
            }
            MenuKey::Right => {
                if let Some(MenuEntry::Submenu { entries, .. }) = self.get(&self.open.clone())
                    && let Some(first) = entries.iter().position(MenuEntry::selectable)
                {
                    self.open.push(first);
                }
                None
            }
            MenuKey::Left => {
                if self.open.len() > 1 {
                    self.open.pop();
                }
                None
            }
            MenuKey::Enter => match self.get(&self.open)? {
                MenuEntry::Item { enabled: true, .. } => Some(self.open.clone()),
                MenuEntry::Submenu { .. } => self.key(MenuKey::Right),
                _ => None,
            },
        }
    }
}

fn tidy(entries: Vec<MenuEntry>) -> Vec<MenuEntry> {
    let mut tidy: Vec<MenuEntry> = Vec::with_capacity(entries.len());
    for entry in entries {
        let separator = matches!(entry, MenuEntry::Separator);
        if separator
            && tidy
                .last()
                .is_none_or(|last| matches!(last, MenuEntry::Separator))
        {
            continue;
        }
        tidy.push(entry);
    }
    while matches!(tidy.last(), Some(MenuEntry::Separator)) {
        tidy.pop();
    }
    tidy
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(label: &str, enabled: bool) -> MenuEntry {
        MenuEntry::Item {
            label: label.into(),
            icon: "",
            app_icon: None,
            shortcut: String::new(),
            checked: None,
            enabled,
            danger: false,
            message: Message::Nothing,
        }
    }

    fn menu() -> Menu {
        Menu::new(
            Point::ORIGIN,
            vec![
                MenuEntry::Separator,
                item("a", true),
                MenuEntry::Separator,
                MenuEntry::Separator,
                item("off", false),
                MenuEntry::Submenu {
                    label: "more".into(),
                    icon: "",
                    entries: vec![item("x", false), item("y", true)],
                },
                MenuEntry::Separator,
            ],
        )
    }

    #[test]
    fn stray_separators_are_removed() {
        let labels: Vec<_> = menu()
            .entries
            .iter()
            .map(|e| e.label().to_owned())
            .collect();
        assert_eq!(labels, ["a", "", "off", "more"]);
    }

    #[test]
    fn arrows_skip_what_cannot_be_chosen_and_wrap() {
        let mut menu = menu();
        menu.key(MenuKey::Down);
        assert_eq!(menu.open, [0]);
        menu.key(MenuKey::Down);
        assert_eq!(menu.open, [3]);
        menu.key(MenuKey::Down);
        assert_eq!(menu.open, [0]);
        menu.key(MenuKey::Up);
        assert_eq!(menu.open, [3]);
    }

    #[test]
    fn submenus_open_close_and_choose() {
        let mut menu = menu();
        menu.key(MenuKey::Up);
        assert!(menu.key(MenuKey::Enter).is_none());
        assert_eq!(menu.open, [3, 1]);
        assert_eq!(menu.key(MenuKey::Enter), Some(vec![3, 1]));
        menu.key(MenuKey::Left);
        assert_eq!(menu.open, [3]);
        menu.key(MenuKey::Left);
        assert_eq!(menu.open, [3]);
    }

    #[test]
    fn entries_are_found_by_label() {
        assert_eq!(menu().find("y"), Some(vec![3, 1]));
        assert_eq!(menu().find("nothing"), None);
    }

    #[test]
    fn a_menu_without_choices_ignores_keys() {
        let mut menu = Menu::new(Point::ORIGIN, vec![item("off", false)]);
        for key in [
            MenuKey::Up,
            MenuKey::Down,
            MenuKey::Left,
            MenuKey::Right,
            MenuKey::Enter,
        ] {
            assert!(menu.key(key).is_none());
        }
        assert!(menu.open.is_empty());
    }
}
