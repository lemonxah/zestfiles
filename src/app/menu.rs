use crate::app::App;
use crate::app::message::{Message, PaneId};
use crate::app::wheel::Steps;
use crate::ui::measure;
use crate::ui::pointer::{Kind, Pointer};
use iced::mouse::Button;
use iced::{Point, Rectangle, Size};
use std::path::PathBuf;
use zestfiles_core::actions::Action;
use zestfiles_core::nav::Location;

pub const PADDING: f32 = 5.0;
pub const MARGIN: f32 = 6.0;
pub const STRIP: f32 = 18.0;
pub const SEPARATOR: f32 = 9.0;
pub const SPACE: f32 = 10.0;
pub const NARROWEST: f32 = 160.0;
pub const WIDEST: f32 = 420.0;
const OVERLAP: f32 = 3.0;
const STEADY: f32 = 6.0;
const STRIP_ROWS: isize = 3;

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

#[derive(Clone, Debug, PartialEq)]
pub struct Basis {
    pub tabs: Vec<u64>,
    pub pane: PaneId,
    pub location: Location,
    pub selected: Vec<PathBuf>,
    pub actions: Vec<Action>,
}

#[derive(Clone, Debug)]
pub struct Menu {
    pub position: Point,
    pub entries: Vec<MenuEntry>,
    pub open: Vec<usize>,
    pub first: Vec<usize>,
    pub pointer: Point,
    pub moved: bool,
    pub check: Option<u64>,
    pub basis: Option<Box<Basis>>,
    pub wheel: Steps,
}

#[derive(Clone, Debug)]
pub enum MenuMessage {
    Open(Menu),
    Close,
    Hover(Vec<usize>),
    Choose(Vec<usize>),
    Pointer(Pointer),
    Scroll(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    pub path: Vec<usize>,
    pub bounds: Rectangle,
    pub rows: Vec<(usize, Rectangle)>,
    pub above: Option<Rectangle>,
    pub below: Option<Rectangle>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spot {
    Row(Vec<usize>),
    Above(usize),
    Below(usize),
    Gap(usize),
    Outside,
}

pub fn row_height(size: f32) -> f32 {
    (size * 1.9).round()
}

pub fn icon_size(size: f32) -> f32 {
    (size * 1.15).round()
}

pub fn spot(levels: &[Level], point: Point) -> Spot {
    for (depth, level) in levels.iter().enumerate().rev() {
        if !level.bounds.contains(point) {
            continue;
        }
        if level.above.is_some_and(|strip| strip.contains(point)) {
            return Spot::Above(depth);
        }
        if level.below.is_some_and(|strip| strip.contains(point)) {
            return Spot::Below(depth);
        }
        return level
            .rows
            .iter()
            .find(|(_, row)| row.contains(point))
            .map_or(Spot::Gap(depth), |(index, _)| {
                let mut path = level.path.clone();
                path.push(*index);
                Spot::Row(path)
            });
    }
    Spot::Outside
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
            first: Vec::new(),
            pointer: position,
            moved: false,
            check: None,
            basis: None,
            wheel: Steps::default(),
        }
    }

    pub fn levels(
        &self,
        window: Size,
        size: f32,
        width: impl Fn(&[MenuEntry]) -> f32,
    ) -> Vec<Level> {
        let mut levels: Vec<Level> = Vec::new();
        for depth in 0..=self.open.len() {
            let path = &self.open[..depth];
            let Some(entries) = self.level(path).filter(|entries| !entries.is_empty()) else {
                break;
            };
            let width = width(entries)
                .clamp(NARROWEST, WIDEST.max(size * 30.0))
                .min(window.width - 2.0 * MARGIN)
                .max(1.0);
            let beside = levels.last().and_then(|parent: &Level| {
                let row = parent
                    .rows
                    .iter()
                    .find(|(index, _)| path.last() == Some(index))?;
                Some((parent.bounds, row.1.y))
            });
            let (left, right, top) = match beside {
                Some((parent, row)) => (
                    parent.x + OVERLAP,
                    parent.x + parent.width - OVERLAP,
                    row - PADDING,
                ),
                None if depth == 0 => (self.position.x, self.position.x, self.position.y),
                None => break,
            };
            let height = |entry: &MenuEntry| match entry {
                MenuEntry::Separator => SEPARATOR,
                _ => row_height(size),
            };
            let whole: f32 = entries.iter().map(height).sum::<f32>() + 2.0 * PADDING;
            let room = (window.height - 2.0 * MARGIN).max(1.0);
            let scrolls = whole > room;
            let tall = whole.min(room);
            let fits = |from: usize| {
                let mut left = room - 2.0 * (PADDING + STRIP);
                entries[from..]
                    .iter()
                    .take_while(|entry| {
                        left -= height(entry);
                        left >= 0.0
                    })
                    .count()
                    .max(1)
            };
            let (first, count) = if scrolls {
                let last = (0..entries.len())
                    .find(|from| from + fits(*from) >= entries.len())
                    .unwrap_or(0);
                let mut first = self.first.get(depth).copied().unwrap_or(0).min(last);
                if let Some(marked) = self.open.get(depth).copied() {
                    first = first.min(marked);
                    while first < marked && first + fits(first) <= marked {
                        first += 1;
                    }
                }
                (first, fits(first))
            } else {
                (0, entries.len())
            };
            let x = if right + width <= window.width - MARGIN {
                right
            } else if left - width >= MARGIN {
                (left - width).min(window.width - MARGIN - width)
            } else {
                window.width - MARGIN - width
            }
            .max(MARGIN);
            let y = top.min(window.height - MARGIN - tall).max(MARGIN);
            let bounds = Rectangle::new(Point::new(x, y), Size::new(width, tall));
            let strip = |y: f32| Rectangle::new(Point::new(x, y), Size::new(width, STRIP));
            let mut at = y + PADDING + if scrolls { STRIP } else { 0.0 };
            let rows = entries
                .iter()
                .enumerate()
                .skip(first)
                .take(count)
                .map(|(index, entry)| {
                    let tall = height(entry);
                    let row = Rectangle::new(
                        Point::new(x + PADDING, at),
                        Size::new(width - 2.0 * PADDING, tall),
                    );
                    at += tall;
                    (index, row)
                })
                .collect();
            levels.push(Level {
                path: path.to_vec(),
                bounds,
                rows,
                above: scrolls.then(|| strip(y + PADDING)),
                below: scrolls.then(|| strip(y + tall - PADDING - STRIP)),
            });
        }
        levels
    }

    pub fn scroll(&mut self, levels: &[Level], depth: usize, by: isize) {
        let Some(shown) = levels.get(depth).filter(|level| level.above.is_some()) else {
            return;
        };
        let first = shown.rows.first().map_or(0, |(index, _)| *index);
        self.open.truncate(depth);
        self.first.resize(depth, 0);
        self.first.push(first.saturating_add_signed(by));
    }

    pub fn pointer(&mut self, levels: &[Level], pointer: Pointer) -> Option<MenuMessage> {
        let spot = spot(levels, pointer.window);
        match pointer.kind {
            Kind::Move => {
                self.pointer = pointer.window;
                self.moved |= self.position.distance(pointer.window) > STEADY;
                match spot {
                    Spot::Row(path) => (path != self.open).then_some(MenuMessage::Hover(path)),
                    _ => None,
                }
            }
            Kind::Press(_) => match spot {
                Spot::Outside => Some(MenuMessage::Close),
                Spot::Above(depth) => {
                    self.scroll(levels, depth, -STRIP_ROWS);
                    None
                }
                Spot::Below(depth) => {
                    self.scroll(levels, depth, STRIP_ROWS);
                    None
                }
                Spot::Row(_) | Spot::Gap(_) => {
                    self.moved = true;
                    None
                }
            },
            Kind::Release(Button::Left | Button::Right) if self.moved => match spot {
                Spot::Row(path) => Some(MenuMessage::Choose(path)),
                _ => None,
            },
            _ => None,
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

impl App {
    pub fn menu_levels(&self) -> Vec<Level> {
        let Some(menu) = &self.menu else {
            return Vec::new();
        };
        let style = self.style;
        menu.levels(self.window, style.size, |entries| {
            entries
                .iter()
                .map(|entry| match entry {
                    MenuEntry::Separator => 0.0,
                    MenuEntry::Submenu { label, .. } => {
                        measure::width(style, label, style.size) + icon_size(style.size)
                    }
                    MenuEntry::Item {
                        label, shortcut, ..
                    } => {
                        let label = measure::width(style, label, style.size);
                        if shortcut.is_empty() {
                            label
                        } else {
                            label
                                + 1.5 * SPACE
                                + measure::width(style, shortcut, shortcut_size(style.size))
                        }
                    }
                })
                .fold(0.0, f32::max)
                + icon_size(style.size)
                + 4.0 * SPACE
                + 2.0 * PADDING
                + 1.0
        })
    }
}

pub fn shortcut_size(size: f32) -> f32 {
    size * 0.86
}

pub(super) fn tidy(entries: Vec<MenuEntry>) -> Vec<MenuEntry> {
    let mut kept: Vec<MenuEntry> = Vec::with_capacity(entries.len());
    for entry in entries {
        match entry {
            MenuEntry::Separator if matches!(kept.last(), None | Some(MenuEntry::Separator)) => {}
            MenuEntry::Submenu {
                label,
                icon,
                entries,
            } => kept.push(MenuEntry::Submenu {
                label,
                icon,
                entries: tidy(entries),
            }),
            entry => kept.push(entry),
        }
    }
    while matches!(kept.last(), Some(MenuEntry::Separator)) {
        kept.pop();
    }
    kept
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
    fn stray_separators_are_removed_from_submenus() {
        let menu = Menu::new(
            Point::ORIGIN,
            vec![MenuEntry::Submenu {
                label: "more".into(),
                icon: "",
                entries: vec![
                    MenuEntry::Separator,
                    item("x", true),
                    MenuEntry::Separator,
                    MenuEntry::Separator,
                    item("y", true),
                    MenuEntry::Separator,
                ],
            }],
        );
        let MenuEntry::Submenu { entries, .. } = &menu.entries[0] else {
            panic!("no submenu");
        };
        let labels: Vec<_> = entries.iter().map(MenuEntry::label).collect();
        assert_eq!(labels, ["x", "", "y"]);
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

    const WINDOW: Size = Size::new(800.0, 600.0);

    fn levels(menu: &Menu, window: Size) -> Vec<Level> {
        menu.levels(window, 14.0, |_| 200.0)
    }

    fn at(menu: &Menu, position: Point) -> Menu {
        Menu {
            position,
            ..menu.clone()
        }
    }

    fn inside(level: &Level, window: Size) -> bool {
        let bounds = level.bounds;
        bounds.x >= MARGIN
            && bounds.y >= MARGIN
            && bounds.x + bounds.width <= window.width - MARGIN
            && bounds.y + bounds.height <= window.height - MARGIN
    }

    fn pointer(kind: Kind, window: Point) -> Pointer {
        Pointer {
            kind,
            point: window,
            window,
            bounds: WINDOW,
        }
    }

    #[test]
    fn a_menu_opens_at_the_pointer_and_stays_in_the_window() {
        let menu = menu();
        let free = levels(&at(&menu, Point::new(100.0, 100.0)), WINDOW);
        assert_eq!(free[0].bounds.position(), Point::new(100.0, 100.0));
        for corner in [
            Point::new(799.0, 599.0),
            Point::new(0.0, 0.0),
            Point::new(799.0, 0.0),
            Point::new(0.0, 599.0),
        ] {
            let mut menu = at(&menu, corner);
            menu.open = vec![3, 1];
            let levels = levels(&menu, WINDOW);
            assert_eq!(levels.len(), 2);
            assert!(levels.iter().all(|level| inside(level, WINDOW)));
        }
    }

    #[test]
    fn a_submenu_opens_beside_its_row_on_the_free_side() {
        let mut menu = at(&menu(), Point::new(100.0, 100.0));
        menu.open = vec![3];
        let shown = levels(&menu, WINDOW);
        assert_eq!(shown[1].path, [3]);
        assert_eq!(shown[1].bounds.x, 100.0 + 200.0 - OVERLAP);
        assert_eq!(shown[1].rows[0].1.y, shown[0].rows[3].1.y);
        menu.position.x = 500.0;
        let shown = levels(&menu, WINDOW);
        assert_eq!(shown[1].bounds.x, 500.0 + OVERLAP - 200.0);
    }

    #[test]
    fn a_tall_menu_scrolls_and_follows_the_keyboard() {
        let window = Size::new(420.0, 300.0);
        let entries = (0..40)
            .map(|index| item(&index.to_string(), true))
            .collect();
        let mut menu = Menu::new(Point::new(10.0, 200.0), entries);
        let shown = levels(&menu, window);
        assert!(inside(&shown[0], window));
        assert!(shown[0].above.is_some() && shown[0].below.is_some());
        assert_eq!(shown[0].rows[0].0, 0);
        let count = shown[0].rows.len();
        assert!(count > 3 && count < 40);
        menu.scroll(&shown, 0, 3);
        assert_eq!(levels(&menu, window)[0].rows[0].0, 3);
        menu.scroll(&levels(&menu, window), 0, 100);
        let end = levels(&menu, window);
        assert_eq!(end[0].rows.last().unwrap().0, 39);
        menu.scroll(&end, 0, -100);
        assert_eq!(levels(&menu, window)[0].rows[0].0, 0);
        for index in [39, 20, 0, count] {
            menu.open = vec![index];
            let shown = levels(&menu, window);
            assert!(shown[0].rows.iter().any(|(row, _)| *row == index));
            let below = shown[0].below.unwrap();
            assert!(
                shown[0]
                    .rows
                    .iter()
                    .all(|(_, row)| row.y + row.height <= below.y)
            );
        }
    }

    #[test]
    fn the_right_click_that_opens_a_menu_does_not_choose() {
        let mut menu = at(&menu(), Point::new(100.0, 100.0));
        let shown = levels(&menu, WINDOW);
        let row = shown[0].rows[0].1.center();
        let near = Point::new(103.0, 103.0);
        assert!(
            menu.pointer(&shown, pointer(Kind::Move, near)).is_none() || !menu.moved,
            "a small movement is not a choice"
        );
        assert!(
            menu.pointer(&shown, pointer(Kind::Release(Button::Right), near))
                .is_none()
        );
        menu.pointer(&shown, pointer(Kind::Move, row));
        assert!(matches!(
            menu.pointer(&shown, pointer(Kind::Release(Button::Right), row)),
            Some(MenuMessage::Choose(path)) if path == [0]
        ));
    }

    #[test]
    fn a_menu_that_opens_below_the_pointer_needs_a_second_click() {
        let window = Size::new(300.0, 200.0);
        let corner = at(&menu(), Point::new(150.0, 190.0));
        let row = levels(&corner, window)[0].rows[2].1;
        let place = Point::new(150.0, row.center_y());
        let mut menu = at(&menu(), place);
        let shown = levels(&menu, window);
        assert_eq!(spot(&shown, place), Spot::Row(vec![2]));
        for button in [Button::Left, Button::Right] {
            let release = pointer(Kind::Release(button), place);
            assert!(menu.pointer(&shown, release).is_none());
        }
        menu.pointer(&shown, pointer(Kind::Press(Button::Left), place));
        assert!(matches!(
            menu.pointer(&shown, pointer(Kind::Release(Button::Left), place)),
            Some(MenuMessage::Choose(_))
        ));
    }

    #[test]
    fn enter_does_not_choose_a_disabled_entry_under_the_pointer() {
        let mut menu = menu();
        menu.open = vec![2];
        assert_eq!(menu.get(&[2]).map(MenuEntry::label), Some("off"));
        assert_eq!(menu.key(MenuKey::Enter), None);
        menu.open = vec![3, 0];
        assert_eq!(menu.key(MenuKey::Enter), None);
        menu.open = vec![0];
        assert_eq!(menu.key(MenuKey::Enter), Some(vec![0]));
    }

    #[test]
    fn a_press_outside_closes_and_one_inside_does_not() {
        let mut menu = at(&menu(), Point::new(100.0, 100.0));
        let shown = levels(&menu, WINDOW);
        for button in [Button::Left, Button::Right, Button::Middle] {
            let outside = pointer(Kind::Press(button), Point::new(10.0, 10.0));
            assert!(matches!(
                menu.pointer(&shown, outside),
                Some(MenuMessage::Close)
            ));
            let inside = pointer(Kind::Press(button), shown[0].rows[2].1.center());
            assert!(menu.pointer(&shown, inside).is_none());
        }
        assert_eq!(
            spot(
                &shown,
                shown[0].bounds.position() + iced::Vector::new(1.0, 1.0)
            ),
            Spot::Gap(0)
        );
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
