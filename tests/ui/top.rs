use crate::support::{PATIENCE, Screen, plain, sample, write};
use iced::mouse::Button;
use iced::{Color, Event, Point, Rectangle, window};
use iced_test::selector::Candidate;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};
use zestfiles::app::effect::Effect;
use zestfiles::app::menu::MenuEntry;
use zestfiles::app::message::{
    DragMessage, DropAction, DropZone, Message, OpenIn, PaneMessage, TabMessage,
};
use zestfiles::app::toolbar::commands;
use zestfiles::app::{TABS_HEIGHT, TOOLBAR_HEIGHT, ids};
use zestfiles::shell;
use zestfiles_core::config::{Config, ToolbarItem, ViewMode};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::search::TypeFilter;

const ALL_TOOLS: [ToolbarItem; 16] = [
    ToolbarItem::Back,
    ToolbarItem::Forward,
    ToolbarItem::Up,
    ToolbarItem::Home,
    ToolbarItem::Reload,
    ToolbarItem::Location,
    ToolbarItem::Search,
    ToolbarItem::NewFolder,
    ToolbarItem::ViewMode,
    ToolbarItem::DiskUsage,
    ToolbarItem::SplitView,
    ToolbarItem::Preview,
    ToolbarItem::Hidden,
    ToolbarItem::Undo,
    ToolbarItem::Terminal,
    ToolbarItem::Menu,
];

const DEEP: &str = "Documents/work/customers/north/invoices/2026/december";

fn every_tool() -> Config {
    let mut config = plain();
    config.interface.toolbar = ALL_TOOLS.to_vec();
    config
}

fn deep(home: &Path) {
    sample(home);
    std::fs::create_dir_all(home.join(DEEP)).unwrap();
}

fn looks() -> Vec<(&'static str, f32, f32, f32)> {
    let mut looks = Vec::new();
    for theme in ["dark", "light"] {
        for size in [11.0, 14.0, 20.0] {
            for (width, height) in [(1200.0, 800.0), (420.0, 300.0)] {
                looks.push((theme, size, width, height));
            }
        }
    }
    looks
}

fn dressed(config: Config, look: (&str, f32, f32, f32), files: impl FnOnce(&Path)) -> Screen {
    let (theme, size, width, height) = look;
    let mut config = config;
    config.appearance.theme = theme.into();
    config.appearance.font_size = size;
    let mut screen = Screen::with(config, files);
    screen.resize(width, height);
    screen
}

fn here(screen: &Screen) -> PathBuf {
    screen.app.pane().folder().expect("a folder").to_path_buf()
}

fn in_bar(screen: &mut Screen, text: &str) -> Option<Rectangle> {
    let bar = screen.bounds(ids::path_bar());
    screen
        .texts()
        .into_iter()
        .find(|(shown, bounds)| shown == text && bar.contains(bounds.center()))
        .map(|(_, bounds)| bounds)
}

fn in_list(screen: &mut Screen, text: &str) -> Option<Rectangle> {
    let text = text.to_string();
    let list = ids::completions();
    let mut inside = false;
    screen
        .find_all(move |candidate| {
            inside |= candidate.id() == Some(&list);
            match candidate {
                Candidate::Text {
                    content,
                    visible_bounds: Some(bounds),
                    ..
                } if inside && content == text => Some(bounds),
                _ => None,
            }
        })
        .pop()
}

fn crumb_in_bar(screen: &mut Screen, path: &Path) -> Rectangle {
    let id = crumb(path);
    let bar = screen.bounds(ids::path_bar());
    screen
        .find_all(shell::zone_bounds)
        .into_iter()
        .find(|(known, bounds)| *known == id && bar.contains(bounds.center()))
        .expect("the folder in the bar")
        .1
}

fn click_in_bar(screen: &mut Screen, text: &str, button: Button) {
    let place = in_bar(screen, text).unwrap_or_else(|| panic!("{text} is not in the bar"));
    screen.click_at(place.center(), button);
}

fn press_tool(screen: &mut Screen, command: Command) {
    screen.click_id(ids::tool(command));
}

fn crumb(path: impl Into<PathBuf>) -> iced::widget::Id {
    ids::zone(&DropZone::Folder(path.into()))
}

fn within(inner: Rectangle, outer: Rectangle) -> bool {
    const SLACK: f32 = 0.51;
    inner.x >= outer.x - SLACK
        && inner.y >= outer.y - SLACK
        && inner.x + inner.width <= outer.x + outer.width + SLACK
        && inner.y + inner.height <= outer.y + outer.height + SLACK
}

fn apart(bounds: &[Rectangle]) -> bool {
    bounds
        .windows(2)
        .all(|pair| pair[0].x + pair[0].width <= pair[1].x + 0.51)
}

fn close_to(one: Color, other: Color, slack: f32) -> bool {
    let near = |one: f32, other: f32| (one - other).abs() < slack;
    near(one.r, other.r) && near(one.g, other.g) && near(one.b, other.b)
}

fn has_colour(screen: &mut Screen, area: Rectangle, colour: Color) -> bool {
    screen
        .colours(area)
        .iter()
        .any(|seen| close_to(*seen, colour, 0.06))
}

fn filled_with(screen: &mut Screen, area: Rectangle, colour: Color) -> bool {
    let seen = screen.colours(area);
    let same = seen
        .iter()
        .filter(|seen| close_to(**seen, colour, 0.006))
        .count();
    same * 2 > seen.len()
}

fn labels(screen: &Screen) -> Vec<String> {
    screen
        .app
        .menu
        .as_ref()
        .expect("an open menu")
        .entries
        .iter()
        .map(MenuEntry::label)
        .filter(|label| !label.is_empty())
        .map(str::to_owned)
        .collect()
}

fn drag_file(screen: &mut Screen, point: Point) {
    screen.send(Message::Drag(DragMessage::Motion(point)));
}

fn drop_file(screen: &mut Screen, point: Point, path: PathBuf) {
    screen.send(Message::Drag(DragMessage::Drop {
        point,
        paths: vec![path],
        action: DropAction::Move,
    }));
}

fn shown_tools(screen: &mut Screen) -> Vec<(String, Rectangle)> {
    let mut places = vec![("location".to_string(), ids::path_bar())];
    places.push(("menu".into(), ids::main_menu()));
    places.push(("more".into(), ids::more_tools()));
    for command in ALL_TOOLS.iter().flat_map(|item| commands(*item)) {
        places.push((command.name().into(), ids::tool(*command)));
    }
    let mut shown = Vec::new();
    for (name, id) in places {
        if screen.is_shown(&id) {
            shown.push((name, screen.bounds(id)));
        }
    }
    shown.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
    shown
}

fn tool_names(screen: &mut Screen) -> Vec<String> {
    shown_tools(screen)
        .into_iter()
        .map(|(name, _)| name)
        .collect()
}

#[test]
fn the_toolbar_has_the_chosen_items_in_their_order() {
    let mut config = plain();
    config.interface.toolbar = vec![
        ToolbarItem::Menu,
        ToolbarItem::Up,
        ToolbarItem::Location,
        ToolbarItem::Back,
    ];
    let mut screen = Screen::with(config, sample);
    assert_eq!(tool_names(&mut screen), ["menu", "up", "location", "back"]);
}

#[test]
fn the_standard_toolbar() {
    let mut screen = Screen::new();
    assert_eq!(
        tool_names(&mut screen),
        [
            "back",
            "forward",
            "up",
            "location",
            "search",
            "icon-view",
            "compact-view",
            "details-view",
            "split-view",
            "toggle-preview",
            "menu"
        ]
    );
}

#[test]
fn a_toolbar_without_items_takes_no_room_and_still_edits_the_address() {
    let mut config = plain();
    config.interface.toolbar.clear();
    let mut screen = Screen::with(config, sample);
    assert!(shown_tools(&mut screen).is_empty());
    let id = screen.app.pane().id;
    assert_eq!(screen.zone(&DropZone::Pane(id)).y, 0.0);
    screen.key("ctrl+l");
    assert!(screen.has_focus(&ids::location(id)));
    screen.write("~/Music");
    screen.key("enter");
    assert_eq!(here(&screen), screen.path("Music"));
    assert!(shown_tools(&mut screen).is_empty());
}

#[test]
fn back_forward_and_up_follow_the_places_seen() {
    let mut screen = Screen::new();
    screen.go(screen.path("Documents"));
    press_tool(&mut screen, Command::Up);
    assert_eq!(here(&screen), screen.home());
    press_tool(&mut screen, Command::Back);
    assert_eq!(here(&screen), screen.path("Documents"));
    press_tool(&mut screen, Command::Forward);
    assert_eq!(here(&screen), screen.home());
}

#[test]
fn tools_that_cannot_act_are_pale_and_do_nothing() {
    for theme in ["dark", "light"] {
        let mut config = every_tool();
        config.appearance.theme = theme.into();
        let mut screen = Screen::with(config, sample);
        screen.resize(1600.0, 600.0);
        let text = screen.app.style.text;
        for command in [Command::Back, Command::Forward, Command::Undo] {
            let before = screen.performed.len();
            press_tool(&mut screen, command);
            assert_eq!(screen.performed.len(), before, "{command:?} did something");
            screen.move_to(Point::new(800.0, 500.0));
            let area = screen.bounds(ids::tool(command));
            assert!(!has_colour(&mut screen, area, text), "{command:?} {theme}");
        }
        let area = screen.bounds(ids::tool(Command::Up));
        assert!(has_colour(&mut screen, area, text), "{theme}");

        screen.go("/");
        let before = here(&screen);
        press_tool(&mut screen, Command::Up);
        assert_eq!(here(&screen), before);
        screen.move_to(Point::new(800.0, 500.0));
        let area = screen.bounds(ids::tool(Command::Up));
        assert!(!has_colour(&mut screen, area, text), "{theme}");
        let area = screen.bounds(ids::tool(Command::Back));
        assert!(has_colour(&mut screen, area, text), "{theme}");

        screen.send(Message::Go(OpenIn::Here, Location::Trash));
        press_tool(&mut screen, Command::NewFolder);
        assert!(screen.app.dialogs.is_empty());
    }
}

#[test]
fn undo_takes_back_the_last_change() {
    let mut screen = Screen::with(every_tool(), sample);
    screen.resize(1600.0, 600.0);
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    assert!(!screen.path("alpha.txt").exists());
    let title = screen.app.tool(Command::Undo).title;
    assert!(title.starts_with("Undo "), "{title}");
    assert!(title.ends_with(" (Ctrl+Z)"), "{title}");
    press_tool(&mut screen, Command::Undo);
    assert!(screen.path("alpha.txt").exists());
}

#[test]
fn home_reload_terminal_and_new_folder() {
    let mut screen = Screen::with(every_tool(), sample);
    screen.resize(1600.0, 600.0);
    screen.go(screen.path("Music"));
    press_tool(&mut screen, Command::OpenTerminal);
    let music = screen.path("Music");
    assert!(screen.did(|effect| matches!(effect, Effect::Terminal(folder, _) if *folder == music)));
    let lists = |screen: &Screen| {
        screen
            .performed
            .iter()
            .filter(|effect| matches!(effect, Effect::List { .. }))
            .count()
    };
    let before = lists(&screen);
    press_tool(&mut screen, Command::Reload);
    assert_eq!(lists(&screen), before + 1);
    press_tool(&mut screen, Command::Home);
    assert_eq!(here(&screen), screen.home());
    press_tool(&mut screen, Command::NewFolder);
    screen.wait("the new folder", |app| {
        !app.dialogs.is_empty() || app.pane().rename.is_some()
    });
}

#[test]
fn toggles_switch_and_show_their_state() {
    for theme in ["dark", "light"] {
        let mut config = every_tool();
        config.appearance.theme = theme.into();
        config.interface.preview = false;
        let mut screen = Screen::with(config, sample);
        screen.resize(1600.0, 600.0);
        let accent = screen.app.style.accent;
        let state = |screen: &Screen, command| match command {
            Command::SplitView => screen.app.tab().panes.len() > 1,
            Command::TogglePreview => screen.app.config.interface.preview,
            Command::ToggleHidden => screen.app.config.view.show_hidden,
            _ => screen.app.pane().search.is_some(),
        };
        for command in [
            Command::TogglePreview,
            Command::ToggleHidden,
            Command::Search,
            Command::SplitView,
        ] {
            for on in [false, true, false] {
                assert_eq!(state(&screen, command), on, "{command:?}");
                screen.move_to(Point::new(5.0, 590.0));
                let area = screen.bounds(ids::tool(command));
                assert_eq!(has_colour(&mut screen, area, accent), on, "{command:?}");
                if !on || state(&screen, command) {
                    press_tool(&mut screen, command);
                }
            }
            if state(&screen, command) {
                press_tool(&mut screen, command);
            }
        }
    }
}

#[test]
fn the_three_view_modes_are_offered_and_the_current_one_is_marked() {
    let mut screen = Screen::new();
    let modes = [
        (Command::DetailsView, ViewMode::Details),
        (Command::CompactView, ViewMode::Compact),
        (Command::IconView, ViewMode::Icons),
    ];
    for (command, mode) in modes {
        press_tool(&mut screen, command);
        assert_eq!(screen.app.pane().mode, mode);
        screen.move_to(Point::new(5.0, 700.0));
        let accent = screen.app.style.accent;
        for (other, _) in modes {
            let area = screen.bounds(ids::tool(other));
            assert_eq!(has_colour(&mut screen, area, accent), other == command);
        }
    }
}

#[test]
fn hints_name_the_command_and_its_shortcut() {
    let mut config = plain();
    config
        .keys
        .insert("split-view".into(), vec!["Ctrl+Shift+S".into()]);
    config.keys.insert("search".into(), Vec::new());
    let mut screen = Screen::with(config, sample);
    let title = |screen: &Screen, command| screen.app.tool(command).title;
    assert_eq!(title(&screen, Command::Back), "Back (Alt+Left)");
    assert_eq!(
        title(&screen, Command::SplitView),
        "Split view (Ctrl+Shift+S)"
    );
    assert_eq!(title(&screen, Command::Search), "Search");
    assert_eq!(title(&screen, Command::Undo), "Undo (Ctrl+Z)");

    let button = screen.bounds(ids::tool(Command::SplitView));
    let below = Rectangle {
        x: button.x,
        y: TOOLBAR_HEIGHT + 2.0,
        width: button.width,
        height: 16.0,
    };
    let empty = screen.colours(below);
    screen.move_to(button.center());
    let started = Instant::now();
    while screen.colours(below) == empty {
        assert!(started.elapsed() < PATIENCE, "no hint appeared");
        screen.interact(Event::Window(
            window::Event::RedrawRequested(Instant::now()),
        ));
    }
}

#[test]
fn labels_are_shown_when_wanted_and_when_there_is_room() {
    let mut config = every_tool();
    config.interface.toolbar_labels = true;
    let mut screen = Screen::with(config, sample);
    screen.resize(2400.0, 600.0);
    for label in [
        "Back",
        "Forward",
        "Up",
        "Reload",
        "Search",
        "New folder",
        "Icons",
        "Compact",
        "Details",
        "Split",
        "Preview",
        "Hidden",
        "Undo",
        "Terminal",
        "Menu",
    ] {
        assert!(screen.shows(label), "{label} is missing");
    }
    let bounds: Vec<Rectangle> = shown_tools(&mut screen)
        .into_iter()
        .map(|(_, bounds)| bounds)
        .collect();
    assert!(apart(&bounds), "{bounds:?}");
    screen.click("Details");
    assert_eq!(screen.app.pane().mode, ViewMode::Details);
    screen.click("Menu");
    assert!(screen.app.menu.is_some());

    screen.resize(700.0, 600.0);
    assert!(!screen.shows("Forward"));
    assert!(screen.is_shown(&ids::tool(Command::Back)));

    let mut plain = Screen::new();
    assert!(!plain.shows("Back"));
}

#[test]
fn the_menu_button_opens_the_main_menu_below_itself() {
    let mut screen = Screen::new();
    let button = screen.bounds(ids::main_menu());
    screen.click_id(ids::main_menu());
    let menu = screen.app.menu.as_ref().expect("the menu");
    assert_eq!(menu.position.x, button.x);
    let gap = menu.position.y - (button.y + button.height);
    assert!((0.0..=8.0).contains(&gap), "{gap} below the button");
    let expected: Vec<String> = screen
        .app
        .main_menu()
        .iter()
        .map(MenuEntry::label)
        .filter(|label| !label.is_empty())
        .map(str::to_owned)
        .collect();
    assert_eq!(labels(&screen), expected);
    screen.choose("New tab");
    assert_eq!(screen.app.tabs.len(), 2);
}

#[test]
fn tools_never_leave_the_toolbar_or_cover_each_other() {
    for look in looks() {
        let mut screen = dressed(every_tool(), look, deep);
        screen.go(screen.path(DEEP));
        let bar = Rectangle {
            x: 0.0,
            y: 0.0,
            width: look.2,
            height: TOOLBAR_HEIGHT,
        };
        let shown = shown_tools(&mut screen);
        let bounds: Vec<Rectangle> = shown.iter().map(|(_, bounds)| *bounds).collect();
        assert!(
            bounds.iter().all(|one| within(*one, bar)),
            "{look:?} {shown:?}"
        );
        assert!(apart(&bounds), "{look:?} {shown:?}");
        let names: Vec<&str> = shown.iter().map(|(name, _)| name.as_str()).collect();
        assert!(
            names.contains(&"location") && names.contains(&"menu"),
            "{names:?}"
        );
        let path = screen.bounds(ids::path_bar());
        assert!(path.width > look.1 * 10.0, "{look:?} {path:?}");
        let pane = screen.app.pane().id;
        assert_eq!(screen.zone(&DropZone::Pane(pane)).y, TOOLBAR_HEIGHT);
    }
}

#[test]
fn tools_without_room_move_into_a_menu() {
    let mut screen = Screen::with(every_tool(), sample);
    screen.resize(420.0, 300.0);
    assert!(!screen.is_shown(&ids::tool(Command::ToggleHidden)));
    let button = screen.bounds(ids::more_tools());
    screen.click_id(ids::more_tools());
    let menu = screen.app.menu.as_ref().expect("the menu");
    assert_eq!(menu.position.x, button.x);
    let labels = labels(&screen);
    for command in ALL_TOOLS.iter().flat_map(|item| commands(*item)) {
        let listed = labels.contains(&command.title().to_string());
        let shown = screen.is_shown(&ids::tool(*command));
        assert!(listed != shown, "{command:?} is offered {listed} {shown}");
    }
    let entries = &screen.app.menu.as_ref().unwrap().entries;
    for entry in entries {
        if let MenuEntry::Item {
            label,
            enabled,
            checked,
            ..
        } = entry
        {
            match label.as_str() {
                "Undo" => assert!(!enabled),
                "Icon view" => assert_eq!(*checked, Some(true)),
                "Details view" => assert_eq!(*checked, Some(false)),
                _ => {}
            }
        }
    }
    screen.choose("Show hidden files");
    assert!(screen.app.config.view.show_hidden);
    screen.resize(1600.0, 600.0);
    assert!(!screen.is_shown(&ids::more_tools()));
    assert!(screen.is_shown(&ids::tool(Command::ToggleHidden)));
}

#[test]
fn every_folder_above_can_be_clicked() {
    let mut screen = Screen::with(plain(), deep);
    screen.go(screen.path("Documents/work/customers"));
    let names: Vec<String> = ["Home", "Documents", "work", "customers"]
        .map(str::to_owned)
        .to_vec();
    let bounds: Vec<Rectangle> = names
        .iter()
        .map(|name| in_bar(&mut screen, name).expect("a folder"))
        .collect();
    assert!(apart(&bounds), "{bounds:?}");
    click_in_bar(&mut screen, "Documents", Button::Left);
    assert_eq!(here(&screen), screen.path("Documents"));
    assert_eq!(screen.selected(), ["work"], "the folder it came from");
    assert!(in_bar(&mut screen, "customers").is_none());
    click_in_bar(&mut screen, "Home", Button::Left);
    assert_eq!(here(&screen), screen.home());
    assert_eq!(screen.selected(), ["Documents"]);
}

#[test]
fn places_outside_the_home_folder_start_at_the_root() {
    let mut screen = Screen::new();
    let outside = screen.home().parent().unwrap().join("outside");
    std::fs::create_dir(&outside).unwrap();
    screen.go(&outside);
    assert!(in_bar(&mut screen, "outside").is_some());
    assert!(in_bar(&mut screen, "Home").is_none());
    screen.go("/");
    click_in_bar(&mut screen, "/", Button::Left);
    assert_eq!(here(&screen), Path::new("/"));
}

#[test]
fn the_current_folder_stands_out() {
    for theme in ["dark", "light"] {
        let look = (theme, 14.0, 1200.0, 800.0);
        let mut screen = dressed(plain(), look, sample);
        screen.go(screen.path("Documents"));
        screen.move_to(Point::new(5.0, 700.0));
        let text = screen.app.style.text;
        let current = in_bar(&mut screen, "Documents").expect("a folder");
        let above = in_bar(&mut screen, "Home").expect("a folder");
        assert!(has_colour(&mut screen, current, text), "{theme}");
        assert!(!has_colour(&mut screen, above, text), "{theme}");
    }
}

#[test]
fn folders_without_room_are_behind_a_button() {
    let mut screen = Screen::with(plain(), deep);
    screen.go(screen.path(DEEP));
    assert!(!screen.is_shown(&ids::hidden_folders()));
    screen.resize(560.0, 400.0);
    assert!(in_bar(&mut screen, "december").is_some());
    assert!(in_bar(&mut screen, "Home").is_none());
    let button = screen.bounds(ids::hidden_folders());
    screen.click_id(ids::hidden_folders());
    let menu = screen.app.menu.as_ref().expect("the menu");
    assert!((menu.position.x - button.x).abs() < 1.0);
    assert!(menu.position.y >= button.y + button.height);
    let hidden = labels(&screen);
    assert_eq!(hidden[..2], ["Home", "Documents"]);
    let mut every = hidden.clone();
    every.extend(
        [
            "Home",
            "Documents",
            "work",
            "customers",
            "north",
            "invoices",
            "2026",
            "december",
        ]
        .into_iter()
        .filter(|name| in_bar(&mut screen, name).is_some())
        .map(str::to_owned),
    );
    assert_eq!(every.len(), 8, "{every:?}");
    screen.choose("Documents");
    assert_eq!(here(&screen), screen.path("Documents"));
    assert_eq!(screen.selected(), ["work"]);
}

#[test]
fn a_middle_click_on_a_folder_opens_a_tab_or_a_window() {
    let mut screen = Screen::new();
    screen.go(screen.path("Documents"));
    click_in_bar(&mut screen, "Home", Button::Middle);
    assert_eq!(screen.app.tabs.len(), 2);
    assert_eq!(here(&screen), screen.path("Documents"));
    let home = screen.home();
    assert!(
        screen
            .app
            .tabs
            .iter()
            .any(|tab| tab.pane().folder() == Some(&home))
    );

    let mut config = plain();
    config.behaviour.middle_click_opens_tab = false;
    let mut screen = Screen::with(config, sample);
    screen.go(screen.path("Documents"));
    click_in_bar(&mut screen, "Home", Button::Middle);
    assert_eq!(screen.app.tabs.len(), 1);
    let home = screen.home().display().to_string();
    assert!(screen.did(|effect| matches!(
        effect,
        Effect::NewWindow(Some(place)) if *place == home
    )));
}

#[test]
fn a_right_click_on_a_folder_opens_a_menu() {
    let mut screen = Screen::new();
    screen.go(screen.path("Documents"));
    let point = in_bar(&mut screen, "Home").expect("home").center();
    screen.click_at(point, Button::Right);
    assert_eq!(screen.app.menu.as_ref().unwrap().position, point);
    screen.choose("Copy path");
    let home = screen.home().display().to_string();
    assert!(screen.did(|effect| matches!(effect, Effect::CopyText(text) if *text == home)));
    click_in_bar(&mut screen, "Home", Button::Right);
    screen.choose("Open in other pane");
    assert_eq!(screen.app.tab().panes.len(), 2);
    assert_eq!(here(&screen), screen.home());

    let bar = screen.bounds(ids::path_bar());
    let free = Point::new(bar.x + bar.width - 12.0, bar.center().y);
    screen.click_at(free, Button::Right);
    screen.choose("Edit location");
    assert!(screen.app.pane().location_edit.is_some());
}

#[test]
fn files_can_be_dropped_on_a_folder_in_the_path() {
    let mut screen = Screen::new();
    screen.go(screen.path("Documents"));
    let home = screen.home();
    let place = crumb_in_bar(&mut screen, &home);
    let accent = screen.app.style.accent;
    assert!(!has_colour(&mut screen, place, accent));
    drag_file(&mut screen, place.center());
    let over = screen.app.drag.as_ref().unwrap().over.clone().unwrap();
    assert_eq!(over.folder, Some(home));
    assert!(has_colour(&mut screen, place, accent));
    let letter = screen.path("Documents/letter.txt");
    drop_file(&mut screen, place.center(), letter.clone());
    assert!(!letter.exists());
    assert!(screen.path("letter.txt").exists());
    assert!(!has_colour(&mut screen, place, accent));
}

#[test]
fn a_folder_shown_twice_takes_drops_in_both_places() {
    let id = crumb("/home/me");
    let first = Rectangle::new(Point::new(100.0, 10.0), iced::Size::new(50.0, 20.0));
    let second = Rectangle::new(Point::new(0.0, 100.0), iced::Size::new(200.0, 20.0));
    let zone = DropZone::Folder("/home/me".into());
    let found = [
        (id.clone(), first),
        (ids::zone(&DropZone::Trash), second),
        (id.clone(), second),
    ];
    assert_eq!(
        shell::located(&found, vec![(id, zone.clone())]),
        [(zone.clone(), first), (zone, second)]
    );
}

fn free_space(screen: &mut Screen) -> Point {
    let bar = screen.bounds(ids::path_bar());
    Point::new(bar.x + bar.width - 12.0, bar.center().y)
}

#[test]
fn a_click_beside_the_folders_edits_the_address() {
    let mut screen = Screen::new();
    screen.go(screen.path("Documents"));
    let id = screen.app.pane().id;
    let bar = screen.bounds(ids::path_bar());
    let point = free_space(&mut screen);
    screen.click_at(point, Button::Left);
    assert!(screen.has_focus(&ids::location(id)));
    assert!(screen.shows("~/Documents/"));
    assert_eq!(
        screen.bounds(ids::location(id)),
        bar,
        "the bar stays in place"
    );
    screen.write("~/Music");
    assert!(screen.shows("~/Music"), "typing replaces the old address");
    screen.key("enter");
    assert_eq!(here(&screen), screen.path("Music"));
    assert!(!screen.is_shown(&ids::location(id)));
    assert!(in_bar(&mut screen, "Music").is_some());
}

#[test]
fn escape_and_clicks_elsewhere_leave_the_address() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    screen.key("ctrl+l");
    screen.write("~/Mus");
    assert!(in_list(&mut screen, "Music").is_some());
    screen.key("escape");
    assert!(screen.app.pane().location_edit.is_none());
    assert!(!screen.is_shown(&ids::location(id)));
    assert!(in_bar(&mut screen, "Home").is_some());

    screen.key("ctrl+l");
    screen.write("~/Mus");
    screen.click_at(Point::new(700.0, 600.0), Button::Left);
    assert!(screen.app.pane().location_edit.is_none());
    assert_eq!(here(&screen), screen.home());

    screen.key("ctrl+l");
    screen.key("ctrl+t");
    assert!(
        screen
            .app
            .tabs
            .iter()
            .all(|tab| tab.pane().location_edit.is_none())
    );
}

#[test]
fn an_address_that_does_not_exist_stays_for_correction() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    screen.key("ctrl+l");
    screen.write("~/nowhere");
    screen.key("enter");
    assert!(screen.has_focus(&ids::location(id)));
    assert!(screen.shows("~/nowhere"));
    assert!(screen.toasts()[0].ends_with("does not exist"));
}

#[test]
fn completions_appear_below_the_address_and_are_picked_with_the_mouse() {
    let mut screen = Screen::with(plain(), deep);
    let id = screen.app.pane().id;
    screen.key("ctrl+l");
    assert!(!screen.is_shown(&ids::completions()));
    screen.write("~/");
    let bar = screen.bounds(ids::path_bar());
    let mut last = bar.y + bar.height;
    for name in ["Documents", "Music", "Pictures"] {
        let place = in_list(&mut screen, name).expect("a completion");
        assert!(place.y >= last, "{name} is below");
        assert!(place.x >= bar.x && place.x + place.width <= bar.x + bar.width);
        last = place.y + place.height;
    }
    assert!(last < 300.0);
    let place = in_list(&mut screen, "Documents").expect("a completion");
    screen.click_at(place.center(), Button::Left);
    assert_eq!(here(&screen), screen.home());
    assert!(screen.shows("~/Documents/"));
    assert!(in_list(&mut screen, "work").is_some());
    assert!(screen.has_focus(&ids::location(id)));
    screen.write("work");
    assert!(
        screen.shows("~/Documents/work"),
        "typing goes on at the end"
    );
    screen.key("enter");
    assert_eq!(here(&screen), screen.path("Documents/work"));
}

#[test]
fn completions_are_picked_with_the_keyboard() {
    let mut screen = Screen::with(plain(), deep);
    screen.key("ctrl+l");
    screen.write("~/");
    let selection = screen.app.style.selection;
    let marked = |screen: &mut Screen, name: &str| {
        let place = in_list(screen, name).expect("a completion");
        has_colour(screen, place, selection)
    };
    assert!(!marked(&mut screen, "Music"));
    screen.key("down");
    screen.key("down");
    assert!(marked(&mut screen, "Music"));
    screen.key("up");
    assert!(!marked(&mut screen, "Music"));
    assert!(marked(&mut screen, "Documents"));
    screen.key("tab");
    assert!(screen.shows("~/Documents/"));
    assert_eq!(here(&screen), screen.home());
    screen.key("up");
    screen.key("enter");
    assert_eq!(here(&screen), screen.path("Documents/work"));
}

#[test]
fn a_long_list_of_completions_scrolls_with_the_choice() {
    for look in looks() {
        let mut screen = dressed(plain(), look, |home| {
            for number in 0..40 {
                std::fs::create_dir_all(home.join(format!("folder{number}"))).unwrap();
            }
        });
        screen.key("ctrl+l");
        screen.write("~/fold");
        assert!(in_list(&mut screen, "folder0").is_some(), "{look:?}");
        assert!(in_list(&mut screen, "folder30").is_none(), "{look:?}");
        for _ in 0..31 {
            screen.key("down");
        }
        let place = in_list(&mut screen, "folder30").expect("the choice");
        let list = screen.bounds(ids::completions());
        assert!(within(place, list), "{look:?} {place:?} {list:?}");
        assert!(list.y + list.height <= look.3, "{look:?} {list:?}");
        assert!(list.x + list.width <= look.2, "{look:?} {list:?}");
        assert!(in_list(&mut screen, "folder0").is_none(), "{look:?}");
        let point = list.center();
        screen.move_to(point);
        screen.wheel(100.0);
        assert!(in_list(&mut screen, "folder0").is_some(), "{look:?}");
    }
}

#[test]
fn completions_do_not_cover_dialogs_and_menus() {
    let mut screen = Screen::new();
    screen.key("ctrl+l");
    screen.write("~/");
    assert!(in_list(&mut screen, "Documents").is_some());
    screen.send(Message::Command(Command::ConnectServer));
    assert!(!screen.app.dialogs.is_empty());
    assert!(!screen.is_shown(&ids::completions()));
}

#[test]
fn special_places_show_their_name() {
    let mut screen = Screen::new();
    for (location, title) in [
        (Location::Trash, "Trash"),
        (Location::Recent, "Recent"),
        (Location::Network, "Network"),
        (Location::Tag("urgent\nnow".into()), "urgent now"),
    ] {
        screen.send(Message::Go(OpenIn::Here, location.clone()));
        let place = in_bar(&mut screen, title).expect(title);
        let symbol = Rectangle {
            x: place.x - 22.0,
            width: 20.0,
            ..place
        };
        let muted = screen.app.style.muted;
        assert!(
            has_colour(&mut screen, symbol, muted),
            "{title} has a symbol"
        );
        let point = free_space(&mut screen);
        screen.click_at(point, Button::Right);
        assert_eq!(labels(&screen), ["Edit location"]);
        screen.choose("Edit location");
        assert!(screen.app.pane().location_edit.is_some());
        screen.key("escape");
    }
}

fn git(folder: &Path, arguments: &[&str]) {
    let output = std::process::Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .arg("-C")
        .arg(folder)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.org"])
        .args(arguments)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {arguments:?}: {output:?}");
}

#[test]
fn the_git_branch_is_shown_with_a_mark_for_changes() {
    let mut config = plain();
    config.view.git_status = true;
    let mut screen = Screen::with(config, |home| {
        sample(home);
        git(&home.join("Documents"), &["init", "-b", "feature"]);
        git(&home.join("Documents"), &["add", "."]);
        git(&home.join("Documents"), &["commit", "-m", "first"]);
    });
    assert!(!screen.is_shown(&ids::branch()));
    screen.go(screen.path("Documents"));
    screen.wait("the branch", |app| app.pane().repository.is_some());
    let place = screen.bounds(ids::branch());
    assert!(within(screen.text_at("feature"), place));
    let bar = screen.bounds(ids::path_bar());
    assert!(within(place, bar));
    assert!(
        place.x + place.width > bar.x + bar.width - 12.0,
        "at the end"
    );
    let warning = screen.app.style.warning;
    assert!(!has_colour(&mut screen, place, warning));

    write(screen.path("Documents/letter.txt"), "changed");
    screen.key("f5");
    screen.wait("the change", |app| {
        app.pane()
            .repository
            .as_ref()
            .is_some_and(|repository| !repository.statuses.is_empty())
    });
    let place = screen.bounds(ids::branch());
    assert!(has_colour(&mut screen, place, warning));

    git(
        &screen.path("Documents"),
        &[
            "checkout",
            "-b",
            "very/long/".repeat(12).trim_end_matches('/'),
        ],
    );
    screen.key("f5");
    screen.wait("the new branch", |app| {
        app.pane()
            .repository
            .as_ref()
            .is_some_and(|repository| repository.branch.starts_with("very"))
    });
    let place = screen.bounds(ids::branch());
    assert!(within(place, screen.bounds(ids::path_bar())));
    let folder = in_bar(&mut screen, "Documents").expect("the folder");
    assert!(folder.x + folder.width < place.x);

    screen.resize(420.0, 300.0);
    assert!(!screen.is_shown(&ids::branch()), "no room");
    assert!(in_bar(&mut screen, "Documents").is_some());
}

fn odd_names() -> Vec<Vec<u8>> {
    vec![
        "long ".repeat(40).into_bytes(),
        b"two\nlines\tand \"quotes\" 'here'".to_vec(),
        "🦀 Ünïcödé 日本語".as_bytes().to_vec(),
        b"broken \xff\xfe name".to_vec(),
        "W".repeat(200).into_bytes(),
    ]
}

#[test]
fn odd_folder_names_stay_on_one_line_inside_the_bar() {
    for look in looks() {
        for name in odd_names() {
            let mut screen = dressed(plain(), look, sample);
            let folder = screen.home().join(OsStr::from_bytes(&name));
            let inner = folder.join("inside");
            std::fs::create_dir_all(&inner).unwrap();
            for place in [folder.clone(), inner] {
                screen.go(&place);
                let bar = screen.bounds(ids::path_bar());
                let ids: Vec<iced::widget::Id> =
                    zestfiles_core::nav::crumbs(&place, &screen.home())
                        .into_iter()
                        .map(|step| crumb(step.path))
                        .collect();
                let mut steps: Vec<Rectangle> = screen
                    .find_all(shell::zone_bounds)
                    .into_iter()
                    .filter(|(id, bounds)| ids.contains(id) && bounds.y < TOOLBAR_HEIGHT)
                    .map(|(_, bounds)| bounds)
                    .collect();
                steps.sort_by(|a, b| a.x.total_cmp(&b.x));
                assert!(!steps.is_empty());
                assert!(apart(&steps), "{look:?} {steps:?}");
                for step in &steps {
                    assert!(within(*step, bar), "{look:?} {step:?} {bar:?}");
                    assert!(step.x + step.width < bar.x + bar.width - 20.0, "free space");
                }
                for (text, bounds) in screen.texts() {
                    if bounds.y > TOOLBAR_HEIGHT {
                        continue;
                    }
                    assert!(bounds.height <= look.1 * 1.5, "{text:?} has lines");
                }
                let point = free_space(&mut screen);
                screen.click_at(point, Button::Left);
                assert!(screen.app.pane().location_edit.is_some());
                screen.key("enter");
                assert_eq!(here(&screen), place, "the address leads back");
            }
        }
    }
}

fn tab_places(screen: &mut Screen) -> Vec<Rectangle> {
    (0..screen.app.tabs.len())
        .filter_map(|index| {
            let id = ids::zone(&DropZone::Tab(index));
            screen.is_shown(&id).then(|| screen.bounds(id))
        })
        .collect()
}

fn titles(screen: &Screen) -> Vec<String> {
    screen
        .app
        .tabs
        .iter()
        .map(|tab| tab.pane().location().title(&screen.app.env.home))
        .collect()
}

fn with_tabs(names: &[&str]) -> Screen {
    let mut screen = Screen::new();
    for (index, name) in names.iter().enumerate() {
        if index > 0 {
            screen.key("ctrl+t");
        }
        screen.go(screen.path(name));
    }
    screen
}

#[test]
fn one_tab_needs_no_tab_bar_unless_it_is_wanted() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    assert!(tab_places(&mut screen).is_empty());
    assert_eq!(screen.zone(&DropZone::Pane(id)).y, TOOLBAR_HEIGHT);

    let mut config = plain();
    config.interface.always_show_tabs = true;
    let mut screen = Screen::with(config, sample);
    let id = screen.app.pane().id;
    assert_eq!(tab_places(&mut screen).len(), 1);
    assert_eq!(
        screen.zone(&DropZone::Pane(id)).y,
        TOOLBAR_HEIGHT + TABS_HEIGHT
    );
    screen.click_id(ids::close_tab(0));
    assert!(screen.exited);
}

#[test]
fn tabs_are_opened_chosen_and_closed_with_the_mouse() {
    let mut screen = with_tabs(&["Documents", "Music"]);
    screen.click_id(ids::new_tab());
    assert_eq!(titles(&screen), ["Documents", "Music", "Music"]);
    assert_eq!(screen.app.active, 2);
    let first = screen.zone(&DropZone::Tab(0)).center();
    screen.click_at(first, Button::Left);
    assert_eq!(screen.app.active, 0);
    assert_eq!(here(&screen), screen.path("Documents"));
    screen.click_id(ids::close_tab(1));
    assert_eq!(titles(&screen), ["Documents", "Music"]);
    assert_eq!(screen.app.active, 0, "closing does not choose");
    let second = screen.zone(&DropZone::Tab(1)).center();
    screen.click_at(second, Button::Middle);
    assert_eq!(titles(&screen), ["Documents"]);
    assert!(tab_places(&mut screen).is_empty());
}

#[test]
fn closing_other_tabs_keeps_the_shown_one() {
    let mut screen = with_tabs(&["Documents", "Music", "Pictures"]);
    let second = screen.zone(&DropZone::Tab(1)).center();
    screen.click_at(second, Button::Left);
    screen.click_id(ids::close_tab(0));
    assert_eq!(titles(&screen), ["Music", "Pictures"]);
    assert_eq!(here(&screen), screen.path("Music"));
    screen.click_id(ids::close_tab(1));
    assert_eq!(here(&screen), screen.path("Music"));

    for keep in 0..3 {
        let names = ["Documents", "Music", "Pictures"];
        let mut screen = with_tabs(&names);
        let point = screen.zone(&DropZone::Tab(keep)).center();
        screen.click_at(point, Button::Right);
        screen.choose("Close other tabs");
        assert_eq!(titles(&screen), [names[keep]]);
    }
}

#[test]
fn a_click_at_the_edge_of_a_tab_does_not_move_it() {
    let mut screen = with_tabs(&["Documents", "Music", "Pictures"]);
    let first = screen.zone(&DropZone::Tab(0));
    let edge = Point::new(first.x + first.width - 1.0, first.center_y());
    screen.move_to(edge);
    screen.press(Button::Left);
    screen.move_to(Point::new(edge.x + 4.0, edge.y));
    screen.release(Button::Left);
    assert_eq!(titles(&screen), ["Documents", "Music", "Pictures"]);
}

#[test]
fn the_chosen_tab_stands_out() {
    for theme in ["dark", "light"] {
        let look = (theme, 14.0, 1200.0, 800.0);
        let mut screen = dressed(plain(), look, sample);
        screen.key("ctrl+t");
        screen.move_to(Point::new(5.0, 700.0));
        let raised = screen.app.style.raised;
        let toolbar = screen.app.style.toolbar;
        let places = tab_places(&mut screen);
        assert!(filled_with(&mut screen, places[0], toolbar), "{theme}");
        assert!(filled_with(&mut screen, places[1], raised), "{theme}");
        screen.move_to(places[0].center());
        assert!(!filled_with(&mut screen, places[0], toolbar), "{theme}");
        assert!(filled_with(&mut screen, places[1], raised), "{theme}");
    }
}

#[test]
fn a_right_click_on_a_tab_opens_its_menu() {
    let mut screen = with_tabs(&["Documents", "Music", "Pictures"]);
    let point = screen.zone(&DropZone::Tab(1)).center();
    screen.click_at(point, Button::Right);
    assert_eq!(screen.app.menu.as_ref().unwrap().position, point);
    screen.choose("Close other tabs");
    assert_eq!(titles(&screen), ["Music"]);
}

#[test]
fn a_closed_tab_comes_back_at_its_place() {
    for index in 0..3 {
        let names = ["Documents", "Music", "Pictures"];
        let mut screen = with_tabs(&names);
        screen.send(Message::Tab(TabMessage::Close(index)));
        assert_eq!(screen.app.tabs.len(), 2);
        screen.command(Command::ReopenTab);
        assert_eq!(titles(&screen), names, "{index}");
        assert_eq!(here(&screen), screen.path(names[index]));
    }
}

#[test]
fn the_active_tab_stays_when_others_are_closed_or_moved() {
    let mut screen = with_tabs(&["Documents", "Music", "Pictures"]);
    screen.send(Message::Tab(TabMessage::Select(1)));
    screen.send(Message::Tab(TabMessage::Move { from: 0, to: 2 }));
    assert_eq!(titles(&screen), ["Music", "Pictures", "Documents"]);
    assert_eq!(here(&screen), screen.path("Music"));
    screen.send(Message::Tab(TabMessage::Move { from: 2, to: 0 }));
    assert_eq!(here(&screen), screen.path("Music"));
    screen.send(Message::Tab(TabMessage::Close(0)));
    assert_eq!(titles(&screen), ["Music", "Pictures"]);
    assert_eq!(here(&screen), screen.path("Music"));
    screen.send(Message::Tab(TabMessage::Close(1)));
    assert_eq!(here(&screen), screen.path("Music"));
}

#[test]
fn tabs_are_moved_by_dragging() {
    let mut screen = with_tabs(&["Documents", "Music", "Pictures"]);
    let first = screen.zone(&DropZone::Tab(0)).center();
    let last = screen.zone(&DropZone::Tab(2)).center();
    screen.move_to(first);
    screen.press(Button::Left);
    screen.move_to(Point::new(first.x + 3.0, first.y));
    assert_eq!(titles(&screen), ["Documents", "Music", "Pictures"]);
    let middle = screen.zone(&DropZone::Tab(1)).center();
    screen.move_to(middle);
    assert_eq!(titles(&screen), ["Music", "Documents", "Pictures"]);
    screen.move_to(Point::new(last.x + 900.0, last.y + 200.0));
    assert_eq!(titles(&screen), ["Music", "Pictures", "Documents"]);
    assert_eq!(screen.app.active, 2);
    screen.release(Button::Left);
    screen.move_to(first);
    assert_eq!(titles(&screen), ["Music", "Pictures", "Documents"]);
    assert_eq!(here(&screen), screen.path("Documents"));
}

#[test]
fn many_tabs_shrink_and_then_scroll() {
    for look in looks() {
        let mut screen = dressed(plain(), look, sample);
        screen.key("ctrl+t");
        let wide = tab_places(&mut screen)[0].width;
        for _ in 0..28 {
            screen.key("ctrl+t");
        }
        assert_eq!(screen.app.tabs.len(), 30);
        let window = Rectangle {
            x: 0.0,
            y: TOOLBAR_HEIGHT,
            width: look.2,
            height: TABS_HEIGHT,
        };
        let places = tab_places(&mut screen);
        assert!(places.len() < 30, "{look:?} some are out of sight");
        assert!(places.iter().all(|one| within(*one, window)), "{look:?}");
        assert!(apart(&places), "{look:?} {places:?}");
        let active = screen.zone(&DropZone::Tab(29));
        assert!(active.width <= wide, "{look:?}");
        assert!(active.width >= look.1 * 6.0, "{look:?} {active:?}");
        let add = screen.bounds(ids::new_tab());
        assert!(within(add, window), "{look:?} {add:?}");
        assert!(active.x + active.width <= add.x + 0.51, "{look:?}");

        screen.key("ctrl+tab");
        assert_eq!(screen.app.active, 0);
        let first = screen.zone(&DropZone::Tab(0));
        assert_eq!(first.width, active.width, "{look:?} wholly in sight");
        assert!(!screen.is_shown(&ids::zone(&DropZone::Tab(29))));

        screen.move_to(first.center());
        screen.wheel(-100.0);
        assert!(!screen.is_shown(&ids::zone(&DropZone::Tab(0))), "{look:?}");
        let last = screen.zone(&DropZone::Tab(29)).center();
        screen.click_at(last, Button::Left);
        assert_eq!(screen.app.active, 29, "{look:?}");
        screen.move_to(last);
        screen.wheel(100.0);
        assert!(screen.is_shown(&ids::zone(&DropZone::Tab(0))), "{look:?}");
    }
}

#[test]
fn tab_titles_are_shortened_and_leave_the_close_button_free() {
    for look in looks() {
        for name in odd_names() {
            let mut screen = dressed(plain(), look, sample);
            let folder = screen.home().join(OsStr::from_bytes(&name));
            std::fs::create_dir(&folder).unwrap();
            screen.key("ctrl+t");
            screen.go(&folder);
            let tab = screen.zone(&DropZone::Tab(1));
            let close = screen.bounds(ids::close_tab(1));
            assert!(within(close, tab), "{look:?} {close:?} {tab:?}");
            let title = screen
                .texts()
                .into_iter()
                .map(|(_, bounds)| bounds)
                .find(|bounds| within(*bounds, tab))
                .expect("a title");
            assert!(title.x + title.width <= close.x + 0.51, "{look:?}");
            assert!(title.height <= look.1 * 1.5);
            assert!(tab.y + tab.height <= TOOLBAR_HEIGHT + TABS_HEIGHT);
        }
    }
}

#[test]
fn files_dragged_over_a_tab_open_it_and_can_be_dropped() {
    let mut screen = with_tabs(&["Documents", "Music"]);
    let place = screen.zone(&DropZone::Tab(0));
    screen.go(screen.home());
    drag_file(&mut screen, place.center());
    assert_eq!(screen.app.active, 0);
    let accent = screen.app.style.accent;
    assert!(has_colour(&mut screen, place, accent));
    let file = screen.path("alpha.txt");
    drop_file(&mut screen, place.center(), file.clone());
    assert!(!file.exists());
    assert!(screen.path("Documents/alpha.txt").exists());
}

fn searching(look: (&str, f32, f32, f32)) -> Screen {
    let mut screen = dressed(plain(), look, |home| {
        sample(home);
        write(home.join("Documents/Alpha two.TXT"), "ALPHA\n");
        write(home.join("Documents/.secret alpha"), "x\n");
        write(home.join("Pictures/alpha.png"), vec![0; 5000]);
        write(home.join("old alpha.txt"), "old\n");
        let old = SystemTime::now() - std::time::Duration::from_secs(400 * 86_400);
        std::fs::File::options()
            .write(true)
            .open(home.join("old alpha.txt"))
            .unwrap()
            .set_modified(old)
            .unwrap();
    });
    screen.key("ctrl+f");
    screen
}

fn wide() -> Screen {
    searching(("dark", 14.0, 1200.0, 800.0))
}

fn found(screen: &Screen) -> Vec<String> {
    let mut names = screen.names();
    names.sort();
    names
}

fn pick(screen: &mut Screen, id: iced::widget::Id, index: usize) {
    let list = screen.bounds(id.clone());
    screen.click_id(id);
    let row = screen.app.style.size * 1.3 + 12.0;
    screen.click_at(
        Point::new(
            list.center().x,
            list.y + list.height + (index as f32 + 0.5) * row,
        ),
        Button::Left,
    );
}

#[test]
fn the_search_bar_finds_counts_and_closes() {
    let mut screen = Screen::new();
    let id = screen.app.pane().id;
    assert!(!screen.is_shown(&ids::search(id)));
    press_tool(&mut screen, Command::Search);
    assert!(screen.has_focus(&ids::search(id)));
    screen.write("letter");
    assert_eq!(screen.names(), ["letter.txt"]);
    assert!(screen.shows("1 found"));
    assert!(screen.has_focus(&ids::search(id)), "results keep the focus");
    screen.write("zzz");
    assert!(screen.shows("Nothing found"));
    screen.click_id(ids::close_search(id));
    assert!(screen.app.pane().search.is_none());
    assert!(!screen.is_shown(&ids::search(id)));
    assert_eq!(screen.names().len(), 6);

    press_tool(&mut screen, Command::Search);
    assert!(screen.app.pane().search.is_some());
    press_tool(&mut screen, Command::Search);
    assert!(screen.app.pane().search.is_none(), "the button closes too");
    screen.key("ctrl+f");
    screen.key("escape");
    assert!(screen.app.pane().search.is_none());
}

#[test]
fn an_emptied_search_shows_the_folder_again() {
    let mut screen = wide();
    screen.write("zz");
    assert!(screen.names().is_empty());
    screen.key("backspace");
    screen.key("backspace");
    assert_eq!(screen.names().len(), 7);
    assert!(!screen.shows_part("found"));
}

#[test]
fn a_result_can_be_opened_from_the_search_field() {
    let mut screen = wide();
    screen.write("letter");
    screen.key("down");
    screen.key("enter");
    let path = screen.path("Documents/letter.txt");
    assert!(
        screen.did(|effect| matches!(effect, Effect::Open(paths, ..) if paths.iter().any(|(opened, _)| *opened == path)))
    );
}

#[test]
fn a_running_search_is_marked() {
    let mut screen = wide();
    screen.write("letter");
    let id = screen.app.pane().id;
    let input = screen.bounds(ids::search(id));
    let beside = Rectangle {
        x: input.x + input.width + 2.0,
        width: 40.0,
        ..input
    };
    let accent = screen.app.style.accent;
    assert!(!has_colour(&mut screen, beside, accent));
    let search = screen.app.pane_mut().search.as_mut().unwrap();
    search.running = true;
    search.found = 0;
    assert!(screen.shows("Searching"));
    let input = screen.bounds(ids::search(id));
    let beside = Rectangle {
        x: input.x + input.width + 2.0,
        width: 40.0,
        ..input
    };
    let seen = screen.colours(beside);
    assert!(seen.iter().any(|seen| close_to(*seen, accent, 0.15)));
}

#[test]
fn contents_and_subfolders_are_switched_beside_the_text() {
    let mut screen = wide();
    screen.write("reader");
    assert!(screen.names().is_empty());
    screen.click("Contents");
    assert_eq!(screen.names(), ["letter.txt"]);
    screen.click("Contents");
    assert!(screen.names().is_empty());

    let mut screen = wide();
    screen.write("alpha");
    assert_eq!(
        found(&screen),
        ["Alpha two.TXT", "alpha.png", "alpha.txt", "old alpha.txt"]
    );
    screen.click("Subfolders");
    assert_eq!(found(&screen), ["alpha.txt", "old alpha.txt"]);
    screen.click("Subfolders");
    assert_eq!(found(&screen).len(), 4);
}

#[test]
fn escape_closes_an_open_list_before_the_search() {
    let mut screen = wide();
    screen.write("alpha");
    screen.click("Filters");
    let id = screen.app.pane().id;
    screen.click_id(ids::kind(id));
    screen.key("escape");
    assert!(screen.shows("Match case"), "the search stays open");
    screen.key("escape");
    assert!(!screen.shows("Match case"));
    assert!(screen.app.pane().search.is_none());
}

#[test]
fn undo_leaves_files_alone_while_text_is_typed() {
    let mut screen = Screen::new();
    screen.select(&["alpha.txt"]);
    screen.key("delete");
    let file = screen.path("alpha.txt");
    assert!(!file.exists());
    screen.command(Command::Search);
    screen.write("beta");
    screen.key("ctrl+z");
    assert!(!file.exists());
    screen.key("escape");
    screen.key("ctrl+z");
    assert!(file.exists());
    screen.command(Command::EditLocation);
    screen.key("ctrl+y");
    assert!(file.exists());
    screen.key("escape");
    screen.key("ctrl+y");
    assert!(!file.exists());
}

#[test]
fn less_common_options_are_behind_a_button() {
    let mut screen = wide();
    let options = [
        "Match case",
        "Regular expression",
        "Hidden files",
        "Kind",
        "Changed",
        "Size",
    ];
    for option in options {
        assert!(!screen.shows(option), "{option}");
    }
    screen.click("Filters");
    for option in options {
        assert!(screen.shows(option), "{option}");
    }
    screen.write("");
    let id = screen.app.pane().id;
    screen.click_id(ids::search(id));
    screen.write("alpha");
    assert!(screen.shows("Match case"), "typing keeps the filters open");
    screen.click("Filters");
    assert!(!screen.shows("Match case"));
}

#[test]
fn case_expressions_and_hidden_files() {
    let mut screen = wide();
    screen.write("Alpha");
    assert_eq!(found(&screen).len(), 4);
    screen.click("Filters");
    screen.click("Match case");
    assert_eq!(found(&screen), ["Alpha two.TXT"]);
    screen.click("Match case");
    screen.click("Hidden files");
    assert!(found(&screen).contains(&".secret alpha".to_string()));
    screen.click("Reset filters");
    assert_eq!(found(&screen).len(), 4);

    let id = screen.app.pane().id;
    screen.click_id(ids::search(id));
    screen.key("ctrl+a");
    screen.write("^a.*t$");
    assert!(screen.names().is_empty());
    screen.click("Regular expression");
    assert_eq!(found(&screen), ["Alpha two.TXT", "alpha.txt"]);
}

#[test]
fn a_bad_expression_is_explained() {
    let mut screen = wide();
    screen.click("Filters");
    screen.click("Regular expression");
    let id = screen.app.pane().id;
    screen.click_id(ids::search(id));
    screen.write("a(");
    assert!(screen.shows_part("The pattern is not valid"));
    assert!(!screen.shows("Nothing found"));
    let danger = screen.app.style.danger;
    let place = screen
        .texts()
        .into_iter()
        .find(|(text, _)| text.contains("not valid"))
        .unwrap()
        .1;
    assert!(has_colour(&mut screen, place, danger));
    screen.write("l)");
    assert!(!screen.shows_part("The pattern is not valid"));
    assert_eq!(found(&screen).len(), 4);
}

#[test]
fn the_kind_of_file_limits_the_search() {
    let mut screen = wide();
    screen.write("a");
    screen.click("Filters");
    let id = screen.app.pane().id;
    pick(&mut screen, ids::kind(id), 1);
    let query = |screen: &Screen| screen.app.pane().search.as_ref().unwrap().query.clone();
    assert_eq!(query(&screen).kind, TypeFilter::Folders);
    assert!(found(&screen).is_empty());
    pick(&mut screen, ids::kind(id), 4);
    assert_eq!(query(&screen).kind, TypeFilter::Images);
    assert_eq!(found(&screen), ["alpha.png"]);
    let accent = screen.app.style.accent;
    screen.move_to(Point::new(5.0, 700.0));
    let filters = screen.text_at("Filters");
    assert!(
        has_colour(&mut screen, filters, accent),
        "filters are in use"
    );
    screen.click("Reset filters");
    assert_eq!(query(&screen).kind, TypeFilter::Any);
    assert!(found(&screen).len() > 4);
    screen.move_to(Point::new(5.0, 700.0));
    assert!(!has_colour(&mut screen, filters, accent));
}

#[test]
fn sizes_limit_the_search_and_mistakes_are_explained() {
    let mut screen = wide();
    screen.write("alpha");
    screen.click("Filters");
    let id = screen.app.pane().id;
    screen.click_id(ids::least_size(id));
    screen.write("4 kb");
    assert!(screen.has_focus(&ids::least_size(id)));
    assert_eq!(found(&screen), ["alpha.png"]);
    screen.click_id(ids::most_size(id));
    screen.write("4.5 kb");
    assert!(found(&screen).is_empty());
    let query = &screen.app.pane().search.as_ref().unwrap().query;
    assert_eq!((query.min_size, query.max_size), (Some(4000), Some(4500)));
    screen.write("x");
    assert!(screen.shows_part("Sizes are written like"));
    assert!(screen.shows("4.5 kbx"));
    let query = &screen.app.pane().search.as_ref().unwrap().query;
    assert_eq!(query.max_size, None);
    screen.click("Reset filters");
    assert!(!screen.shows_part("Sizes are written like"));
    assert!(!screen.shows("4 kb"));
    assert_eq!(found(&screen).len(), 4);
}

#[test]
fn the_time_of_change_limits_the_search() {
    let mut screen = wide();
    screen.write("alpha");
    screen.click("Filters");
    let id = screen.app.pane().id;
    pick(&mut screen, ids::changed(id), 2);
    assert_eq!(found(&screen), ["Alpha two.TXT", "alpha.png", "alpha.txt"]);
    pick(&mut screen, ids::changed(id), 7);
    assert_eq!(found(&screen), ["old alpha.txt"]);
    pick(&mut screen, ids::changed(id), 0);
    assert_eq!(found(&screen).len(), 4);
}

#[test]
fn a_filter_without_text_searches_too() {
    let mut screen = wide();
    screen.click("Filters");
    let id = screen.app.pane().id;
    pick(&mut screen, ids::kind(id), 4);
    assert_eq!(found(&screen), ["alpha.png"]);
    assert!(screen.shows("1 found"));
}

#[test]
fn the_search_bar_fits_everywhere() {
    for look in looks() {
        let mut screen = searching(look);
        let id = screen.app.pane().id;
        screen.write("alpha");
        screen.click("Filters");
        let pane = screen.zone(&DropZone::Pane(id));
        let input = screen.bounds(ids::search(id));
        let close = screen.bounds(ids::close_search(id));
        assert!(input.x >= pane.x, "{look:?} {input:?} {pane:?}");
        assert!(input.width > look.1 * 2.0, "{look:?} {input:?}");
        assert!(input.x + input.width <= close.x, "{look:?}");
        assert!(close.x + close.width <= look.2, "{look:?} {close:?}");
        assert!(screen.shows("4 found"), "{look:?}");
        for (text, bounds) in screen.texts() {
            assert!(bounds.x + bounds.width <= look.2 + 0.51, "{look:?} {text}");
        }
        assert!(
            pane.y < look.3,
            "{look:?} the files keep some room {pane:?}"
        );
        screen.click_id(ids::close_search(id));
        assert!(screen.app.pane().search.is_none());
    }
}

#[test]
fn the_filter_bar_filters_counts_and_closes() {
    for look in looks() {
        let mut screen = dressed(plain(), look, sample);
        let id = screen.app.pane().id;
        screen.key("ctrl+i");
        assert!(screen.has_focus(&ids::filter(id)));
        let few = look.2 < 500.0;
        let expect = |screen: &mut Screen, long: &str, short: &str| {
            assert!(
                screen.shows(long) || few && screen.shows(short),
                "{look:?} {long}"
            );
        };
        expect(&mut screen, "6 items", "6");
        screen.write("be");
        assert_eq!(screen.names(), ["beta.txt"]);
        expect(&mut screen, "1 item", "1");
        screen.write("zz");
        expect(&mut screen, "No items", "0");
        let input = screen.bounds(ids::filter(id));
        let close = screen.bounds(ids::close_filter(id));
        assert!(input.width > look.1 * 2.0, "{look:?} {input:?}");
        assert!(input.x + input.width <= close.x, "{look:?}");
        assert!(close.x + close.width <= look.2, "{look:?}");
        screen.click_id(ids::close_filter(id));
        assert!(screen.app.pane().filter.is_none());
        assert_eq!(screen.names().len(), 6);
        assert!(!screen.is_shown(&ids::filter(id)));
    }
}

#[test]
fn search_and_filter_work_together() {
    let mut screen = wide();
    let id = screen.app.pane().id;
    screen.write("alpha");
    screen.command(Command::Filter);
    assert!(screen.has_focus(&ids::filter(id)));
    screen.write("old");
    assert_eq!(screen.names(), ["old alpha.txt"]);
    assert!(screen.shows("4 found") && screen.shows("1 item"));
    let search = screen.bounds(ids::search(id));
    let filter = screen.bounds(ids::filter(id));
    assert!(search.y + search.height <= filter.y);
    screen.key("escape");
    assert!(screen.app.pane().filter.is_none());
    assert!(screen.app.pane().search.is_some());
}

#[test]
fn a_click_in_the_search_bar_of_the_other_pane_goes_there() {
    let mut screen = wide();
    let left = screen.app.pane().id;
    screen.key("f3");
    let right = screen.app.pane().id;
    assert_ne!(left, right);
    let place = screen.bounds(ids::search(left));
    assert!(place.x < 600.0);
    screen.click_id(ids::search(left));
    assert_eq!(screen.app.pane().id, left);
    screen.write("letter");
    assert_eq!(screen.names(), ["letter.txt"]);
    screen.key("escape");
    assert!(screen.app.find_pane(left).unwrap().search.is_none());
}

#[test]
fn search_and_filter_stay_usable_in_two_narrow_panes() {
    for size in [11.0, 14.0, 20.0] {
        let mut screen = dressed(plain(), ("dark", size, 420.0, 300.0), sample);
        screen.key("f3");
        for id in screen
            .app
            .tab()
            .panes
            .iter()
            .map(|pane| pane.id)
            .collect::<Vec<_>>()
        {
            screen.send(Message::Pane(id, PaneMessage::Focus));
            screen.key("ctrl+f");
            screen.write("a");
            screen.command(Command::Filter);
            let place = screen.zone(&DropZone::Pane(id));
            for (input, close) in [
                (ids::search(id), ids::close_search(id)),
                (ids::filter(id), ids::close_filter(id)),
            ] {
                let input = screen.bounds(input);
                let close = screen.bounds(close);
                assert!(input.x >= place.x, "{size} {input:?} {place:?}");
                assert!(input.width > size, "{size} {input:?}");
                assert!(input.x + input.width <= close.x, "{size}");
                assert!(close.x + close.width <= place.x + place.width, "{size}");
            }
            for title in ["Contents", "Subfolders", "Filters"] {
                let start = &title[..2];
                let (text, bounds) = screen
                    .texts()
                    .into_iter()
                    .find(|(text, bounds)| {
                        text.starts_with(start) && bounds.x >= place.x && bounds.y > 48.0
                    })
                    .unwrap_or_else(|| panic!("{title} is missing at {size}"));
                assert!(
                    bounds.x + bounds.width <= place.x + place.width - 8.0,
                    "{size} {text} {bounds:?} {place:?}"
                );
            }
        }
    }
}

#[test]
fn the_menu_key_opens_the_menu_below_the_tabs() {
    let open = |tabs: bool| {
        let mut config = plain();
        config.interface.always_show_tabs = tabs;
        let mut screen = Screen::with(config, sample);
        screen.key("menu");
        screen.app.menu.as_ref().expect("the menu").position
    };
    let without = open(false);
    let with = open(true);
    assert_eq!(with.x, without.x);
    assert_eq!(with.y, without.y + TABS_HEIGHT);
}
