use crate::support::{PATIENCE, Screen, plain, sample, test_env, write};
use iced::mouse::Button;
use iced::{Point, Rectangle};
use iced_test::selector::Candidate;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use zestfiles::app::dialog::{Dialog, DialogMessage, Preferences, PreferencesPage, Properties};
use zestfiles::app::effect::{Edited, Effect, Emit, Runtime};
use zestfiles::app::ids;
use zestfiles::app::menus::{GROUPS, SORTS};
use zestfiles::app::message::{Loaded, Message};
use zestfiles_core::actions::Action;
use zestfiles_core::config::{
    self, Appearance, Behaviour, Column, Config, Executables, Interface, Section, StartIn,
    ToolbarItem, View, ViewMode,
};
use zestfiles_core::format::{DateStyle, Units};
use zestfiles_core::keymap::Command;
use zestfiles_core::network::{Host, Protocol, Server};
use zestfiles_core::tags::{Colour, Tag};
use zestfiles_core::theme::Theme;
use zestfiles_core::view::Sort;

fn saved(screen: &Screen) -> Config {
    let (config, warnings) = config::load(&screen.app.env.config_file).unwrap();
    assert_eq!(warnings, Vec::<String>::new());
    config
}

fn assert_saved(screen: &Screen) {
    assert_eq!(saved(screen), screen.app.config);
}

fn preferences(config: Config, page: PreferencesPage) -> Screen {
    let mut screen = Screen::with(config, sample);
    screen.command(Command::Preferences);
    open_page(&mut screen, page);
    screen
}

fn open_page(screen: &mut Screen, page: PreferencesPage) {
    let entry = format!("open:{}", page.title());
    let list = places(screen, "pages").and_then(|(_, shown)| shown);
    let over = list.expect("the list of pages").center();
    let bounds = scroll_to(screen, over, &entry);
    screen.click_at(bounds.center(), Button::Left);
    assert_eq!(state(screen).page, page);
}

fn state(screen: &Screen) -> &Preferences {
    screen
        .app
        .dialogs
        .iter()
        .find_map(|dialog| match dialog {
            Dialog::Preferences(preferences) => Some(preferences),
            _ => None,
        })
        .expect("the preferences are open")
}

fn places(screen: &mut Screen, name: &str) -> Option<(Rectangle, Option<Rectangle>)> {
    let id = ids::setting(name);
    screen
        .find_all(move |candidate| {
            (candidate.id() == Some(&id)).then(|| (candidate.bounds(), candidate.visible_bounds()))
        })
        .first()
        .copied()
}

fn has(screen: &mut Screen, name: &str) -> bool {
    places(screen, name).is_some()
}

fn frame(screen: &mut Screen) -> Rectangle {
    let names: Vec<String> = PreferencesPage::ALL
        .iter()
        .map(|page| format!("page:{}", page.title()))
        .chain(["properties".to_string()])
        .collect();
    names
        .iter()
        .find_map(|name| places(screen, name)?.1)
        .expect("a page of a dialog")
}

pub fn reveal(screen: &mut Screen, name: &str) -> Rectangle {
    let frame = frame(screen);
    let over = Point::new(frame.x + 4.0, frame.center_y());
    scroll_to(screen, over, name)
}

fn offset(screen: &mut Screen, over: Point) -> f32 {
    screen
        .find_all(move |candidate| match candidate {
            Candidate::Scrollable {
                visible_bounds: Some(bounds),
                translation,
                ..
            } => bounds.contains(over).then_some(translation.y),
            _ => None,
        })
        .last()
        .copied()
        .expect("something that scrolls")
}

fn scroll_to(screen: &mut Screen, over: Point, name: &str) -> Rectangle {
    let mut last = f32::NAN;
    for _ in 0..400 {
        let (bounds, visible) =
            places(screen, name).unwrap_or_else(|| panic!("{name} is not on the page"));
        if let Some(visible) = visible
            && visible.height >= bounds.height.min(100.0) - 0.5
        {
            return visible;
        }
        let y = bounds.y - offset(screen, over);
        assert!(y != last, "{name} cannot be scrolled into view");
        last = y;
        screen.move_to(over);
        screen.wheel(if y > over.y { -0.5 } else { 0.5 });
    }
    panic!("{name} is never visible");
}

fn click(screen: &mut Screen, name: &str) {
    let (bounds, visible) =
        places(screen, name).unwrap_or_else(|| panic!("{name} is not on the page"));
    let bounds = match visible {
        Some(visible) if visible.height >= bounds.height - 0.5 => visible,
        _ => reveal(screen, name),
    };
    screen.click_at(bounds.center(), Button::Left);
}

fn pick(screen: &mut Screen, name: &str, option: usize, options: usize) {
    let bounds = reveal(screen, name);
    screen.click_at(bounds.center(), Button::Left);
    let row = screen.app.style.size * 1.3 + 12.0;
    let end = bounds.y + bounds.height;
    let first = if screen.app.window.height - end > bounds.y {
        end
    } else {
        bounds.y - row * options as f32
    };
    screen.click_at(
        Point::new(bounds.center_x(), first + row * (option as f32 + 0.5)),
        Button::Left,
    );
}

fn slide(screen: &mut Screen, name: &str, part: f32) {
    let bounds = reveal(screen, &format!("{name}:slider"));
    screen.click_at(
        Point::new(bounds.x + bounds.width * part, bounds.center_y()),
        Button::Left,
    );
}

fn input(screen: &mut Screen, name: &str, text: &str) {
    click(screen, name);
    screen.key("ctrl+a");
    screen.key("backspace");
    screen.write(text);
}

macro_rules! fields {
    ($list:ident, $part:literal, $value:expr, $kind:ident { $($field:ident),* $(; $($inner:ident),*)? }) => {{
        let $kind { $($field,)* $($($inner: _,)*)? } = $value;
        $($list.push((
            format!("{}{}", $part, stringify!($field).replace('_', "-")),
            format!("{:?}", $field),
        ));)*
    }};
}

fn fields(config: &Config) -> Vec<(String, String)> {
    let mut list = Vec::new();
    fields!(list, "", config, Config { keys, servers, actions, tags; appearance, behaviour, view, interface });
    fields!(
        list,
        "appearance.",
        &config.appearance,
        Appearance {
            theme,
            icon_theme,
            font,
            font_size,
            scale,
            radius,
            opacity,
            compact_rows
        }
    );
    fields!(
        list,
        "behaviour.",
        &config.behaviour,
        Behaviour {
            start_in,
            single_click,
            confirm_trash,
            confirm_delete,
            trash_replaced,
            executables,
            archives,
            terminal,
            remember_folders,
            middle_click_opens_tab,
            open_extracted,
            ask_on_drop,
            one_at_a_time,
            keep_awake,
            notify_after_seconds,
            trash_days,
            on_connect,
            start_folder,
            open_folders_in,
            confirm_close_tabs,
            wallpaper_command
        }
    );
    fields!(list, "view.", &config.view, View {
        mode, show_hidden, group, icon_size, compact_icon_size, details_icon_size, columns,
        trash_columns, thumbnails, remote_thumbnails, thumbnail_limit_mb, folder_previews,
        format_markdown, git_status, folder_sizes, date_style, units, show_extensions; sort
    });
    fields!(
        list,
        "view.sort.",
        &config.view.sort,
        Sort {
            key,
            descending,
            folders_first,
            natural,
            case_sensitive
        }
    );
    fields!(
        list,
        "interface.",
        &config.interface,
        Interface {
            sidebar,
            sidebar_width,
            sidebar_icon_size,
            sections,
            hidden_places,
            hidden_devices,
            toolbar,
            toolbar_labels,
            tree,
            preview,
            preview_width,
            status_bar,
            always_show_tabs
        }
    );
    list
}

type Use = fn(&mut Screen, &str);

fn toggle(screen: &mut Screen, name: &str) {
    click(screen, name);
}

fn second(screen: &mut Screen, name: &str) {
    let options = match name {
        "view.sort.key" => SORTS.len() - 1,
        "view.group" => GROUPS.len(),
        "view.thumbnail-limit-mb" => 8,
        "behaviour.notify-after-seconds" | "behaviour.trash-days" => 7,
        "view.date-style" | "behaviour.on-connect" => 4,
        "behaviour.open-folders-in" => 2,
        _ => 3,
    };
    pick(screen, name, 1, options);
}

fn high(screen: &mut Screen, name: &str) {
    slide(screen, name, 0.8);
}

fn more(screen: &mut Screen, name: &str) {
    click(screen, &format!("{name}:more"));
}

const CONTROLS: &[(PreferencesPage, &str, Use)] = &[
    (
        PreferencesPage::Appearance,
        "appearance.theme",
        |screen, name| {
            click(screen, &format!("{name}:light"));
        },
    ),
    (PreferencesPage::Appearance, "appearance.icon-theme", second),
    (PreferencesPage::Appearance, "appearance.font", second),
    (PreferencesPage::Appearance, "appearance.font-size", more),
    (PreferencesPage::Appearance, "appearance.scale", more),
    (PreferencesPage::Appearance, "appearance.radius", high),
    (PreferencesPage::Appearance, "appearance.opacity", high),
    (
        PreferencesPage::Appearance,
        "appearance.compact-rows",
        toggle,
    ),
    (PreferencesPage::View, "view.mode", second),
    (PreferencesPage::View, "view.sort.key", second),
    (PreferencesPage::View, "view.group", second),
    (PreferencesPage::View, "view.sort.descending", toggle),
    (PreferencesPage::View, "view.sort.folders-first", toggle),
    (PreferencesPage::View, "view.sort.natural", toggle),
    (PreferencesPage::View, "view.sort.case-sensitive", toggle),
    (PreferencesPage::View, "view.show-hidden", toggle),
    (PreferencesPage::View, "view.show-extensions", toggle),
    (PreferencesPage::View, "view.folder-sizes", second),
    (PreferencesPage::View, "view.git-status", toggle),
    (PreferencesPage::View, "view.units", second),
    (PreferencesPage::View, "view.date-style", second),
    (PreferencesPage::View, "view.icon-size", high),
    (PreferencesPage::View, "view.compact-icon-size", high),
    (PreferencesPage::View, "view.details-icon-size", high),
    (PreferencesPage::View, "view.thumbnails", toggle),
    (PreferencesPage::View, "view.remote-thumbnails", toggle),
    (PreferencesPage::View, "view.folder-previews", toggle),
    (PreferencesPage::View, "view.format-markdown", toggle),
    (PreferencesPage::View, "view.thumbnail-limit-mb", second),
    (PreferencesPage::View, "view.columns", |screen, name| {
        click(screen, &format!("{name}:Owner:on"));
    }),
    (
        PreferencesPage::View,
        "view.trash-columns",
        |screen, name| {
            click(screen, &format!("{name}:Type:on"));
        },
    ),
    (PreferencesPage::View, "interface.always-show-tabs", toggle),
    (PreferencesPage::View, "interface.status-bar", toggle),
    (PreferencesPage::View, "interface.preview", toggle),
    (PreferencesPage::View, "interface.preview-width", high),
    (PreferencesPage::Behaviour, "behaviour.start-in", second),
    (
        PreferencesPage::Behaviour,
        "behaviour.start-folder",
        |screen, name| {
            input(screen, &format!("{name}:input"), "/tmp");
        },
    ),
    (
        PreferencesPage::Behaviour,
        "behaviour.open-folders-in",
        second,
    ),
    (
        PreferencesPage::Behaviour,
        "behaviour.confirm-close-tabs",
        toggle,
    ),
    (
        PreferencesPage::Behaviour,
        "behaviour.wallpaper-command",
        |screen, name| {
            input(screen, &format!("{name}:input"), "feh {file}");
        },
    ),
    (PreferencesPage::Behaviour, "behaviour.single-click", toggle),
    (
        PreferencesPage::Behaviour,
        "behaviour.middle-click-opens-tab",
        toggle,
    ),
    (
        PreferencesPage::Behaviour,
        "behaviour.remember-folders",
        toggle,
    ),
    (PreferencesPage::Behaviour, "behaviour.executables", second),
    (PreferencesPage::Behaviour, "behaviour.archives", second),
    (
        PreferencesPage::Behaviour,
        "behaviour.one-at-a-time",
        second,
    ),
    (PreferencesPage::Behaviour, "behaviour.keep-awake", second),
    (
        PreferencesPage::Behaviour,
        "behaviour.terminal",
        |screen, name| {
            input(screen, &format!("{name}:input"), "foot");
        },
    ),
    (
        PreferencesPage::Behaviour,
        "behaviour.confirm-trash",
        toggle,
    ),
    (
        PreferencesPage::Behaviour,
        "behaviour.confirm-delete",
        toggle,
    ),
    (
        PreferencesPage::Behaviour,
        "behaviour.trash-replaced",
        toggle,
    ),
    (PreferencesPage::Behaviour, "behaviour.trash-days", second),
    (PreferencesPage::Behaviour, "behaviour.ask-on-drop", toggle),
    (
        PreferencesPage::Behaviour,
        "behaviour.open-extracted",
        toggle,
    ),
    (PreferencesPage::Behaviour, "behaviour.on-connect", second),
    (
        PreferencesPage::Behaviour,
        "behaviour.notify-after-seconds",
        second,
    ),
    (PreferencesPage::Sidebar, "interface.sidebar", toggle),
    (PreferencesPage::Sidebar, "interface.tree", toggle),
    (PreferencesPage::Sidebar, "interface.sidebar-width", high),
    (
        PreferencesPage::Sidebar,
        "interface.sidebar-icon-size",
        high,
    ),
    (
        PreferencesPage::Sidebar,
        "interface.sections",
        |screen, name| {
            click(screen, &format!("{name}:Places:down"));
        },
    ),
    (
        PreferencesPage::Sidebar,
        "interface.hidden-places",
        |screen, _| {
            let row = reveal(screen, "interface.hidden-places:Trash");
            screen.click_at(Point::new(row.x + 16.0, row.center_y()), Button::Left);
        },
    ),
    (
        PreferencesPage::Sidebar,
        "interface.hidden-devices",
        |screen, _| {
            let nas = Host {
                name: "nas".into(),
                uri: "smb://nas".into(),
                protocol: Protocol::Smb,
            };
            screen.send(Message::Loaded(Loaded::Hosts(vec![nas])));
            let row = reveal(screen, "interface.hidden-devices:nas");
            screen.click_at(Point::new(row.x + 16.0, row.center_y()), Button::Left);
        },
    ),
    (PreferencesPage::Sidebar, "servers", |screen, name| {
        click(screen, &format!("{name}:add"));
        screen.write("Files");
        input(screen, "servers:address", "smb://server/files");
        screen.click("Add server");
    }),
    (PreferencesPage::Sidebar, "tags", |screen, name| {
        click(screen, &format!("{name}:0:down"));
    }),
    (PreferencesPage::Toolbar, "interface.toolbar-labels", toggle),
    (
        PreferencesPage::Toolbar,
        "interface.toolbar",
        |screen, name| {
            click(screen, &format!("{name}:Home:on"));
        },
    ),
    (PreferencesPage::Shortcuts, "keys", |screen, _| {
        press_chip(screen, "open");
        screen.key("ctrl+alt+j");
    }),
    (PreferencesPage::Actions, "actions", |screen, _| {
        click(screen, "actions:add");
        screen.write("Count");
        input(screen, "action:command", "wc %F");
        reveal_text(screen, "Add action");
        screen.click("Add action");
    }),
];

fn press_chip(screen: &mut Screen, command: &str) {
    let keys = reveal(screen, &format!("keys.{command}:keys"));
    screen.click_at(Point::new(keys.x + 16.0, keys.y + 10.0), Button::Left);
}

fn reveal_text(screen: &mut Screen, text: &str) {
    let frame = frame(screen);
    screen.move_to(Point::new(frame.x + 4.0, frame.center_y()));
    for _ in 0..100 {
        if screen.shows(text) {
            screen.wheel(-3.0);
            return;
        }
        screen.wheel(-3.0);
    }
    panic!("“{text}” is not on the page");
}

fn lists(screen: &mut Screen) {
    let known = state(screen).clone();
    screen.send(Message::Dialog(DialogMessage::PreferencesLists {
        themes: known.themes,
        icon_themes: vec!["Papirus".into(), "breeze".into()],
        fonts: vec!["Fira Sans".into(), "Inter".into()],
    }));
}

#[test]
fn every_preference_changes_the_window_and_the_file() {
    let start = plain();
    let mut screen = preferences(start.clone(), PreferencesPage::Appearance);
    lists(&mut screen);
    for (page, name, act) in CONTROLS {
        screen.app.configure(start.clone(), true);
        screen.send(Message::Nothing);
        open_page(&mut screen, *page);
        assert!(has(&mut screen, name), "{name} has no control");
        let before = fields(&screen.app.config);
        act(&mut screen, name);
        let after = fields(&screen.app.config);
        let changed: Vec<&str> = before
            .iter()
            .zip(&after)
            .filter(|(before, after)| before.1 != after.1)
            .map(|(before, _)| before.0.as_str())
            .collect();
        assert_eq!(changed, [*name], "the control of {name}");
        assert_saved(&screen);
    }
}

#[test]
fn every_field_of_the_configuration_has_a_control() {
    let mut names: Vec<String> = fields(&Config::default())
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let mut controls: Vec<String> = CONTROLS
        .iter()
        .map(|(_, name, _)| name.to_string())
        .collect();
    names.sort();
    controls.sort();
    assert_eq!(names, controls);
}

#[test]
fn a_page_opens_at_its_start() {
    let mut config = plain();
    for name in 0..40 {
        config.actions.push(Action {
            name: format!("Action {name}"),
            command: "true".into(),
            ..Action::default()
        });
    }
    let mut screen = preferences(config, PreferencesPage::View);
    let frame = frame(&mut screen);
    let start = |screen: &mut Screen| offset(screen, frame.center());
    reveal(&mut screen, "interface.preview-width");
    assert!(start(&mut screen) > 100.0);
    open_page(&mut screen, PreferencesPage::Shortcuts);
    assert_eq!(start(&mut screen), 0.0);
    open_page(&mut screen, PreferencesPage::Actions);
    click(&mut screen, "actions:39:edit");
    assert!(screen.shows("Action 39"));
    assert_eq!(start(&mut screen), 0.0);
    screen.key("escape");
    screen.key("escape");
    screen.resize(420.0, 300.0);
    screen.select(&["alpha.txt"]);
    screen.key("alt+enter");
    show_text(&mut screen, "Free space");
    let center = places(&mut screen, "properties").unwrap().0.center();
    assert!(offset(&mut screen, center) > 0.0);
    screen.click("Permissions");
    assert_eq!(offset(&mut screen, center), 0.0);
}

#[test]
fn the_tabs_of_the_properties_fit_the_smallest_window() {
    let mut config = plain();
    config.appearance.font_size = 20.0;
    let mut screen = Screen::with(config, sample);
    screen.select(&["alpha.txt"]);
    screen.key("alt+enter");
    let titles = ["General", "Permissions", "Checksums"];
    let wide = titles.map(|title| screen.text_at(title).width);
    screen.resize(420.0, 300.0);
    for (title, wide) in titles.into_iter().zip(wide) {
        let width = screen.text_at(title).width;
        assert!((width - wide).abs() < 0.1, "{title}: {width} of {wide}");
    }
}

#[test]
fn the_window_follows_the_preferences() {
    let mut screen = preferences(plain(), PreferencesPage::Appearance);
    let dark = screen.app.style.background;
    let height = screen.text_at("Theme").height;
    click(&mut screen, "appearance.theme:light");
    assert_eq!(screen.app.theme.name, "light");
    assert_ne!(screen.app.style.background, dark);
    for _ in 0..4 {
        click(&mut screen, "appearance.font-size:more");
    }
    assert_eq!(screen.app.style.size, 18.0);
    assert!(screen.text_at("Theme").height > height);
    open_page(&mut screen, PreferencesPage::View);
    click(&mut screen, "view.show-hidden");
    assert!(screen.names().contains(&".hidden".to_string()));
    click(&mut screen, "view.sort.descending");
    assert_eq!(screen.names().first().unwrap(), "Pictures");
}

#[test]
fn steppers_stop_at_their_limits() {
    let mut screen = preferences(plain(), PreferencesPage::Appearance);
    for _ in 0..30 {
        click(&mut screen, "appearance.font-size:less");
    }
    assert_eq!(screen.app.config.appearance.font_size, 8.0);
    for _ in 0..3 {
        click(&mut screen, "appearance.scale:less");
    }
    assert_eq!(screen.app.config.appearance.scale, 0.85);
    assert!(screen.shows("85 %"));
    assert_saved(&screen);
}

#[test]
fn the_radius_returns_to_the_theme() {
    let mut screen = preferences(plain(), PreferencesPage::Appearance);
    assert!(!has(&mut screen, "appearance.radius:reset"));
    slide(&mut screen, "appearance.radius", 0.99);
    assert_eq!(screen.app.config.appearance.radius, Some(32.0));
    assert_eq!(screen.app.style.radius, 32.0);
    click(&mut screen, "appearance.radius:reset");
    let text = reveal(&mut screen, "appearance.radius:slider");
    assert!(text.width > 0.0);
    assert_eq!(screen.app.config.appearance.radius, None);
    assert_eq!(screen.app.style.radius, screen.app.theme.radius);
    assert_saved(&screen);
}

#[test]
fn themes_of_the_user_are_offered() {
    let mut screen = Screen::with(plain(), |home| {
        sample(home);
        let themes = home.join("../config/zestfiles/themes");
        write(
            themes.join("ocean.toml"),
            Theme {
                radius: 3.0,
                ..Theme::light()
            }
            .to_toml(),
        );
        write(themes.join("broken.toml"), "= =");
    });
    screen.command(Command::Preferences);
    for name in ["zesthue", "dark", "light", "ocean", "broken"] {
        assert!(
            has(&mut screen, &format!("appearance.theme:{name}")),
            "{name}"
        );
    }
    click(&mut screen, "appearance.theme:ocean");
    assert_eq!(screen.app.style.radius, 3.0);
    assert!(screen.app.toasts.is_empty());
    click(&mut screen, "appearance.theme:broken");
    assert_eq!(screen.app.toasts.len(), 1);
    click(&mut screen, "appearance.theme:zesthue");
    assert_eq!(screen.app.config.appearance.theme, "zesthue");
    assert_eq!(screen.app.toasts.len(), 1);
}

#[test]
fn an_unknown_font_and_icon_theme_stay_selected() {
    let mut config = plain();
    config.appearance.font = "A font that is gone".into();
    config.appearance.icon_theme = String::new();
    let mut screen = preferences(config, PreferencesPage::Appearance);
    lists(&mut screen);
    pick(&mut screen, "appearance.font", 3, 4);
    assert_eq!(screen.app.config.appearance.font, "A font that is gone");
    pick(&mut screen, "appearance.font", 0, 4);
    assert_eq!(screen.app.config.appearance.font, "auto");
    assert_saved(&screen);
}

#[test]
fn choices_store_the_option_that_was_clicked() {
    let mut screen = preferences(plain(), PreferencesPage::View);
    pick(&mut screen, "view.mode", 2, 3);
    assert_eq!(screen.app.config.view.mode, ViewMode::Details);
    assert_eq!(screen.app.pane().mode, ViewMode::Details);
    pick(&mut screen, "view.sort.key", 1, SORTS.len() - 1);
    assert_eq!(screen.app.config.view.sort.key, SORTS[1].0);
    pick(&mut screen, "view.group", 1, GROUPS.len());
    assert_eq!(screen.app.config.view.group, GROUPS[1].0);
    pick(&mut screen, "view.units", 2, 3);
    assert_eq!(screen.app.config.view.units, Units::Bytes);
    pick(&mut screen, "view.date-style", 1, 4);
    assert_eq!(screen.app.config.view.date_style, DateStyle::Iso);
    open_page(&mut screen, PreferencesPage::Behaviour);
    pick(&mut screen, "behaviour.start-in", 1, 3);
    assert_eq!(screen.app.config.behaviour.start_in, StartIn::LastSession);
    pick(&mut screen, "behaviour.executables", 2, 3);
    assert_eq!(screen.app.config.behaviour.executables, Executables::Open);
    pick(&mut screen, "behaviour.notify-after-seconds", 0, 7);
    assert_eq!(screen.app.config.behaviour.notify_after_seconds, 0);
    assert_saved(&screen);
}

#[test]
fn own_date_formats_are_checked() {
    let mut screen = preferences(plain(), PreferencesPage::View);
    assert!(!has(&mut screen, "view.date-style:format"));
    pick(&mut screen, "view.date-style", 3, 4);
    assert_eq!(
        screen.app.config.view.date_style,
        DateStyle::Custom("%Y-%m-%d %H:%M".into())
    );
    input(&mut screen, "view.date-style:input", "%d/%m");
    let custom = DateStyle::Custom("%d/%m".into());
    assert_eq!(screen.app.config.view.date_style, custom);
    screen.write("%");
    assert!(screen.shows("%d/%m%"));
    assert!(screen.shows("This is not a date format"));
    assert_eq!(screen.app.config.view.date_style, custom);
    screen.write("y");
    assert!(!screen.shows("This is not a date format"));
    assert_eq!(
        screen.app.config.view.date_style,
        DateStyle::Custom("%d/%m%y".into())
    );
    assert_saved(&screen);
}

#[test]
fn an_empty_terminal_is_automatic() {
    let mut screen = preferences(plain(), PreferencesPage::Behaviour);
    input(&mut screen, "behaviour.terminal:input", "kitty -1");
    assert_eq!(screen.app.config.behaviour.terminal, "kitty -1");
    input(&mut screen, "behaviour.terminal:input", "");
    assert_eq!(screen.app.config.behaviour.terminal, "auto");
    assert_saved(&screen);
}

#[test]
fn values_outside_the_offered_ones_are_kept() {
    let mut config = plain();
    config.view.thumbnail_limit_mb = 77;
    config.behaviour.notify_after_seconds = 47;
    config.appearance.radius = Some(50.0);
    config.view.compact_icon_size = 200;
    let mut screen = preferences(config.clone(), PreferencesPage::View);
    pick(&mut screen, "view.thumbnail-limit-mb", 2, 9);
    assert_eq!(screen.app.config.view.thumbnail_limit_mb, 77);
    open_page(&mut screen, PreferencesPage::Behaviour);
    pick(&mut screen, "behaviour.notify-after-seconds", 4, 8);
    assert_eq!(screen.app.config.behaviour.notify_after_seconds, 47);
    open_page(&mut screen, PreferencesPage::Appearance);
    assert_eq!(screen.app.config, config);
}

#[test]
fn toolbar_items_are_ordered_and_switched() {
    let mut screen = preferences(plain(), PreferencesPage::Toolbar);
    let first = |screen: &Screen| screen.app.config.interface.toolbar[..3].to_vec();
    click(&mut screen, "interface.toolbar:Back:up");
    click(&mut screen, "interface.toolbar:Menu:down");
    click(&mut screen, "interface.toolbar:Terminal:up");
    assert_eq!(screen.app.config, plain());
    click(&mut screen, "interface.toolbar:Back:down");
    use ToolbarItem::{Back, Forward, Location, Terminal, Up};
    assert_eq!(first(&screen), [Forward, Back, Up]);
    click(&mut screen, "interface.toolbar:Parent folder:up");
    assert_eq!(first(&screen), [Forward, Up, Back]);
    click(&mut screen, "interface.toolbar:Parent folder:on");
    assert_eq!(first(&screen), [Forward, Back, Location]);
    click(&mut screen, "interface.toolbar:Terminal:on");
    assert_eq!(screen.app.config.interface.toolbar.last(), Some(&Terminal));
    let order = |screen: &mut Screen, name: &str| {
        places(screen, &format!("interface.toolbar:{name}"))
            .unwrap()
            .0
            .y
    };
    assert!(order(&mut screen, "Terminal") < order(&mut screen, "Parent folder"));
    assert_saved(&screen);
}

#[test]
fn every_toolbar_item_and_section_and_column_is_offered() {
    let mut screen = preferences(plain(), PreferencesPage::Toolbar);
    let rows = |screen: &mut Screen, name: &str| {
        let prefix = ids::setting(&format!("{name}:"));
        let prefix = format!("{prefix:?}");
        let prefix = prefix[..prefix.rfind(':').unwrap()].to_string();
        screen
            .find_all(move |candidate| {
                let id = format!("{:?}", candidate.id()?);
                (id.starts_with(&prefix) && id.ends_with(":on\"))")).then_some(())
            })
            .len()
    };
    let before = screen.app.config.interface.toolbar.len();
    assert_eq!(rows(&mut screen, "interface.toolbar"), 16);
    for name in [
        "Home",
        "Reload",
        "New folder",
        "Hidden files",
        "Undo",
        "Terminal",
        "Disk usage",
    ] {
        click(&mut screen, &format!("interface.toolbar:{name}:on"));
    }
    let mut toolbar = screen.app.config.interface.toolbar.clone();
    toolbar.dedup();
    assert_eq!(toolbar.len(), before + 7);
    assert_eq!(toolbar.len(), rows(&mut screen, "interface.toolbar"));
    open_page(&mut screen, PreferencesPage::View);
    assert_eq!(rows(&mut screen, "view.columns"), Column::ALL.len() - 1);
    assert_eq!(rows(&mut screen, "view.trash-columns"), Column::ALL.len());
}

#[test]
fn columns_keep_their_width_and_the_name() {
    let mut config = plain();
    config.view.columns[1].width = 133.0;
    let mut screen = preferences(config, PreferencesPage::View);
    click(&mut screen, "view.columns:Name:on");
    click(&mut screen, "view.columns:Size:down");
    click(&mut screen, "view.columns:Size:more");
    click(&mut screen, "view.columns:Type:on");
    click(&mut screen, "view.columns:Git status:on");
    let columns: Vec<(Column, f32)> = screen
        .app
        .config
        .view
        .columns
        .iter()
        .map(|entry| (entry.column, entry.width))
        .collect();
    assert_eq!(
        columns,
        [
            (Column::Name, plain().view.columns[0].width),
            (Column::Size, 143.0),
            (Column::Modified, Column::Modified.default_width()),
            (Column::GitStatus, Column::GitStatus.default_width()),
        ]
    );
    assert_saved(&screen);
}

#[test]
fn sections_can_all_be_switched_off() {
    let mut screen = preferences(plain(), PreferencesPage::Sidebar);
    for name in ["Places", "Bookmarks", "Devices", "Network", "Tags"] {
        click(&mut screen, &format!("interface.sections:{name}:on"));
    }
    assert_eq!(screen.app.config.interface.sections, []);
    assert_saved(&screen);
    click(&mut screen, "interface.sections:Tags:on");
    click(&mut screen, "interface.sections:Places:on");
    assert_eq!(
        screen.app.config.interface.sections,
        [Section::Tags, Section::Places]
    );
    assert_saved(&screen);
}

#[test]
fn hidden_places_come_back() {
    let mut config = plain();
    config.interface.hidden_places = vec!["trash:///".into(), "/gone/for/good".into()];
    let mut screen = preferences(config, PreferencesPage::Sidebar);
    for place in ["Trash", "/gone/for/good"] {
        let row = reveal(&mut screen, &format!("interface.hidden-places:{place}"));
        screen.click_at(Point::new(row.x + 16.0, row.center_y()), Button::Left);
    }
    assert_eq!(
        screen.app.config.interface.hidden_places,
        Vec::<String>::new()
    );
    assert!(!has(&mut screen, "interface.hidden-places:/gone/for/good"));
    assert_saved(&screen);
}

#[test]
fn servers_are_edited_and_removed() {
    let mut config = plain();
    config.servers = vec![
        Server {
            name: "One".into(),
            uri: "sftp://one/".into(),
        },
        Server {
            name: String::new(),
            uri: "smb://two/share".into(),
        },
    ];
    let mut screen = preferences(config.clone(), PreferencesPage::Sidebar);
    click(&mut screen, "servers:0:edit");
    assert!(screen.shows("Save server"));
    input(&mut screen, "servers:address", "not an address");
    screen.click("Save server");
    assert_eq!(screen.app.config, config);
    input(&mut screen, "servers:address", "sftp://three/home");
    screen.key("enter");
    assert_eq!(screen.app.config.servers[0].name, "One");
    assert_eq!(screen.app.config.servers[0].uri, "sftp://three/home");
    assert!(state(&screen).server.is_none());
    click(&mut screen, "servers:1:remove");
    assert_eq!(screen.app.config.servers.len(), 1);
    assert_saved(&screen);
    click(&mut screen, "servers:add");
    assert!(state(&screen).server.is_some());
    screen.key("escape");
    assert!(state(&screen).server.is_none());
    screen.key("escape");
    assert!(screen.app.dialogs.is_empty());
}

fn keys_of(screen: &Screen, command: Command) -> Vec<String> {
    screen
        .app
        .keymap
        .shortcuts(command)
        .into_iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn shortcuts_are_recorded_reset_and_removed() {
    let mut screen = preferences(plain(), PreferencesPage::Shortcuts);
    let tabs = screen.app.tabs.len();
    press_chip(&mut screen, "reload");
    assert!(screen.shows("Press the new shortcut"));
    screen.key("ctrl+t");
    assert_eq!(screen.app.tabs.len(), tabs);
    assert_eq!(keys_of(&screen, Command::Reload), ["Ctrl+T"]);
    assert!(!screen.shows("Press the new shortcut"));
    assert_eq!(keys_of(&screen, Command::NewTab), Vec::<String>::new());
    assert_eq!(
        screen.app.config.keys["new-tab"],
        Vec::<String>::new(),
        "the shortcut stays removed when the other command gets a new one"
    );
    input(&mut screen, "filter", "New tab");
    click(&mut screen, "keys.new-tab:reset");
    assert!(screen.shows("Ctrl+T is used by “Reload”"));
    input(&mut screen, "filter", "reload");
    assert!(screen.shows("Ctrl+T does not work for “New tab”"));
    click(&mut screen, "keys.reload:reset");
    assert_eq!(keys_of(&screen, Command::Reload), ["F5", "Ctrl+R"]);
    assert_eq!(screen.app.config, plain());
    click(&mut screen, "keys.reload:more");
    screen.key("alt+r");
    assert_eq!(screen.app.config.keys["reload"], ["F5", "Ctrl+R", "Alt+R"]);
    assert_eq!(keys_of(&screen, Command::Reload).len(), 3);
    click(&mut screen, "keys.reload:clear");
    assert_eq!(keys_of(&screen, Command::Reload), Vec::<String>::new());
    assert_saved(&screen);
}

#[test]
fn escape_leaves_the_recording() {
    let mut screen = preferences(plain(), PreferencesPage::Shortcuts);
    press_chip(&mut screen, "open");
    screen.key("escape");
    assert_eq!(state(&screen).recording, None);
    assert_eq!(screen.app.config, plain());
    press_chip(&mut screen, "open");
    press_chip(&mut screen, "open");
    assert_eq!(state(&screen).recording, None);
}

#[test]
fn shortcuts_are_filtered() {
    let mut screen = preferences(plain(), PreferencesPage::Shortcuts);
    let rows = |screen: &mut Screen| {
        Command::ALL
            .iter()
            .filter(|command| has(screen, &format!("keys.{}:keys", command.name())))
            .count()
    };
    assert_eq!(rows(&mut screen), Command::ALL.len());
    input(&mut screen, "filter", "RELOAD");
    assert!(has(&mut screen, "keys.reload:keys"));
    assert!(rows(&mut screen) < 4);
    input(&mut screen, "filter", "ctrl+shift+tab");
    assert_eq!(rows(&mut screen), 1);
    input(&mut screen, "filter", "nothing like this");
    assert_eq!(rows(&mut screen), 0);
    assert!(screen.shows("No command matches"));
}

#[test]
fn a_shortcut_of_an_action_is_a_conflict() {
    let mut config = plain();
    config.actions.push(Action {
        name: "Count".into(),
        command: "wc %F".into(),
        shortcut: "Ctrl+T".into(),
        ..Action::default()
    });
    let mut screen = preferences(config, PreferencesPage::Shortcuts);
    input(&mut screen, "filter", "New tab");
    assert!(screen.shows("Ctrl+T is also set for the action “Count”"));
    open_page(&mut screen, PreferencesPage::Actions);
    click(&mut screen, "actions:0:edit");
    reveal(&mut screen, "action:shortcut");
    screen.wheel(-3.0);
    assert!(screen.shows("Already used by “New tab”"));
    input(&mut screen, "action:shortcut", "Ctrl+");
    assert!(screen.shows("This is not a shortcut"));
    input(&mut screen, "action:shortcut", "Ctrl+Alt+J");
    assert!(!screen.shows("This is not a shortcut"));
}

#[test]
fn an_edited_row_keeps_its_place_when_the_file_changes() {
    let action = |name: &str| Action {
        name: name.into(),
        command: "true".into(),
        ..Action::default()
    };
    let server = |name: &str| Server {
        name: name.into(),
        uri: format!("sftp://{name}.example.org/"),
    };
    let mut config = plain();
    config.actions = vec![action("first"), action("second")];
    config.servers = vec![server("one"), server("two")];
    let mut screen = preferences(config.clone(), PreferencesPage::Actions);
    click(&mut screen, "actions:1:edit");
    input(&mut screen, "action:command", "false");
    config.actions = vec![action("second"), action("third")];
    screen.app.configure(config.clone(), false);
    screen.send(Message::Dialog(DialogMessage::ActionSaved));
    let actions = &screen.app.config.actions;
    let shown: Vec<_> = actions
        .iter()
        .map(|known| (&*known.name, &*known.command))
        .collect();
    assert_eq!(shown, [("second", "false"), ("third", "true")]);

    config.actions = actions.clone();
    screen.send(Message::Dialog(DialogMessage::EditServer(Some(0))));
    config.servers = vec![server("two")];
    screen.app.configure(config, false);
    screen.send(Message::Dialog(DialogMessage::ServerSaved));
    assert_eq!(screen.app.config.servers, [server("two"), server("one")]);
}

#[test]
fn every_field_of_an_action_is_edited() {
    let mut screen = preferences(plain(), PreferencesPage::Actions);
    assert!(screen.shows("No actions"));
    click(&mut screen, "actions:add");
    screen.write("Resize");
    input(&mut screen, "action:command", "convert %f -resize 50% %f");
    input(&mut screen, "action:icon", "image-x-generic");
    input(&mut screen, "action:patterns", "*.png; *.jpg;;");
    input(&mut screen, "action:mimes", "image/*");
    for text in ["Files", "Folders", "The folder itself, without a selection"] {
        show_text(&mut screen, text);
        screen.click(text);
    }
    click(&mut screen, "action:min:more");
    click(&mut screen, "action:max:more");
    click(&mut screen, "action:max:more");
    input(&mut screen, "action:submenu", "Images");
    input(&mut screen, "action:shortcut", "Ctrl+Alt+J");
    show_text(&mut screen, "Run in a terminal");
    screen.click("Run in a terminal");
    show_text(&mut screen, "Add action");
    screen.click("Add action");
    assert_eq!(
        screen.app.config.actions,
        [Action {
            name: "Resize".into(),
            command: "convert %f -resize 50% %f".into(),
            icon: "image-x-generic".into(),
            patterns: vec!["*.png".into(), "*.jpg".into()],
            mimes: vec!["image/*".into()],
            files: !Action::default().files,
            folders: !Action::default().folders,
            background: !Action::default().background,
            min: 2,
            max: Some(3),
            submenu: "Images".into(),
            shortcut: "Ctrl+Alt+J".into(),
            terminal: true,
        }]
    );
    assert_saved(&screen);
    assert!(screen.shows("Resize"));
}

fn show_text(screen: &mut Screen, text: &str) {
    let frame = frame(screen);
    let over = Point::new(frame.x + 4.0, frame.center_y());
    screen.move_to(over);
    for step in 0..120 {
        let inside = screen.texts().iter().any(|(shown, bounds)| {
            shown == text
                && bounds.y > frame.y + 8.0
                && bounds.y + bounds.height < frame.y + frame.height - 8.0
        });
        if inside {
            return;
        }
        screen.wheel(if step < 40 { -0.5 } else { 0.5 });
    }
    panic!("“{text}” is not on the page");
}

#[test]
fn an_action_needs_a_name_and_a_command() {
    let mut screen = preferences(plain(), PreferencesPage::Actions);
    click(&mut screen, "actions:add");
    screen.write("Only a name");
    show_text(&mut screen, "Add action");
    screen.click("Add action");
    assert_eq!(screen.app.config.actions, []);
    assert!(state(&screen).action.is_some());
    screen.send(Message::Dialog(DialogMessage::ActionSaved));
    assert_eq!(screen.app.config.actions, []);
    assert!(state(&screen).action.is_some());
    show_text(&mut screen, "Cancel");
    screen.click("Cancel");
    assert!(state(&screen).action.is_none());
    assert_eq!(screen.app.config, plain());
}

#[test]
fn actions_are_reordered_edited_and_removed() {
    let mut config = plain();
    for name in ["One", "Two", "Three"] {
        config.actions.push(Action {
            name: name.into(),
            command: "true".into(),
            max: Some(1),
            ..Action::default()
        });
    }
    let mut screen = preferences(config, PreferencesPage::Actions);
    let names = |screen: &Screen| {
        let actions = &screen.app.config.actions;
        actions
            .iter()
            .map(|action| action.name.clone())
            .collect::<Vec<_>>()
    };
    click(&mut screen, "actions:0:up");
    click(&mut screen, "actions:2:down");
    assert_eq!(names(&screen), ["One", "Two", "Three"]);
    click(&mut screen, "actions:0:down");
    assert_eq!(names(&screen), ["Two", "One", "Three"]);
    click(&mut screen, "actions:2:up");
    assert_eq!(names(&screen), ["Two", "Three", "One"]);
    click(&mut screen, "actions:1:remove");
    assert_eq!(names(&screen), ["Two", "One"]);
    click(&mut screen, "actions:1:edit");
    click(&mut screen, "action:max:less");
    assert!(screen.shows("No limit"));
    click(&mut screen, "action:command");
    screen.key("enter");
    assert_eq!(screen.app.config.actions[1].max, None);
    assert_eq!(names(&screen), ["Two", "One"]);
    assert_saved(&screen);
}

#[test]
fn thunar_actions_are_imported() {
    let mut screen = preferences(plain(), PreferencesPage::Actions);
    click(&mut screen, "actions:import");
    assert_eq!(screen.app.toasts.len(), 1);
    assert_eq!(screen.app.config.actions, []);
    write(
        &screen.app.env.thunar_file,
        "<?xml version=\"1.0\"?><actions><action><icon>terminal</icon><name>Open here</name>\
         <command>foot %f</command><patterns>*</patterns><directories/></action></actions>",
    );
    click(&mut screen, "actions:import");
    assert_eq!(screen.app.config.actions.len(), 1);
    assert_eq!(screen.app.config.actions[0].name, "Open here");
    assert!(screen.shows("Open here"));
    click(&mut screen, "actions:import");
    assert_eq!(screen.app.config.actions.len(), 1);
    assert_saved(&screen);
}

#[test]
fn the_configuration_folder_opens() {
    let mut screen = preferences(plain(), PreferencesPage::Appearance);
    click(&mut screen, "appearance.compact-rows");
    let list = places(&mut screen, "pages").unwrap().0;
    let bounds = scroll_to(&mut screen, list.center(), "open:Configuration folder");
    screen.click_at(bounds.center(), Button::Left);
    assert!(screen.app.dialogs.is_empty());
    let file = screen.app.env.config_file.clone();
    assert_eq!(screen.app.pane().location().path(), file.parent());
    assert_eq!(screen.selected(), ["config.toml"]);
}

#[test]
fn a_reload_does_not_undo_a_newer_change() {
    let mut screen = preferences(plain(), PreferencesPage::Appearance);
    let old = plain();
    screen.app.handle(Message::Configure(Box::new(Config {
        appearance: Appearance {
            compact_rows: true,
            ..old.appearance.clone()
        },
        ..old.clone()
    })));
    screen.app.handle(Message::Loaded(Loaded::Config(Ok((
        Box::new(old),
        Vec::new(),
    )))));
    assert!(screen.app.config.appearance.compact_rows);
    screen.send(Message::Nothing);
    assert!(saved(&screen).appearance.compact_rows);
    let mut other = plain();
    other.appearance.opacity = 0.5;
    screen.send(Message::Loaded(Loaded::Config(Ok((
        Box::new(other.clone()),
        Vec::new(),
    )))));
    assert_eq!(screen.app.config, other);
}

#[test]
fn many_changes_are_written_once() {
    let folder = tempfile::TempDir::with_prefix("zestfiles-ui-").unwrap();
    let env = Arc::new(test_env(folder.path()));
    let messages = Arc::new(Mutex::new(Vec::new()));
    let store = messages.clone();
    let emit: Emit = Arc::new(move |message| store.lock().unwrap().push(message));
    let mut runtime = Runtime::new(env.clone(), emit);
    runtime.save_delay = Duration::from_secs(3600);
    let mut config = Config::default();
    for size in 16..200 {
        let before = config.clone();
        config.view.icon_size = size;
        runtime.run(Effect::SaveConfig(Box::new(Edited {
            before,
            config: config.clone(),
        })));
    }
    assert!(!env.config_file.exists());
    runtime.finish();
    assert_eq!(config::load(&env.config_file).unwrap().0, config);
    let started = Instant::now();
    while runtime.pending() > 0 {
        assert!(started.elapsed() < PATIENCE);
        std::thread::yield_now();
    }
    let saves = messages
        .lock()
        .unwrap()
        .iter()
        .filter(|message| matches!(message, Message::Loaded(Loaded::ConfigSaved(..))))
        .count();
    assert_eq!(saves, 1);
}

#[test]
fn dragging_a_slider_changes_the_window_at_every_step() {
    let mut screen = preferences(plain(), PreferencesPage::Sidebar);
    let bounds = reveal(&mut screen, "interface.sidebar-width:slider");
    let mut widths = Vec::new();
    screen.move_to(bounds.center());
    screen.press(Button::Left);
    for step in 0..5 {
        let x = bounds.x + bounds.width * (0.5 + step as f32 / 10.0);
        screen.move_to(Point::new(x, bounds.center_y()));
        widths.push(screen.app.config.interface.sidebar_width);
    }
    screen.release(Button::Left);
    assert!(
        widths.windows(2).all(|pair| pair[0] < pair[1]),
        "{widths:?}"
    );
    assert_saved(&screen);
}

fn properties(screen: &Screen) -> &Properties {
    screen
        .app
        .dialogs
        .iter()
        .find_map(|dialog| match dialog {
            Dialog::Properties(properties) => Some(&**properties),
            _ => None,
        })
        .expect("the properties are open")
}

fn inspect(files: impl FnOnce(&Path), names: &[&str]) -> Screen {
    let mut config = plain();
    config.view.show_hidden = true;
    let mut screen = Screen::with(config, files);
    screen.select(names);
    screen.key("alt+enter");
    assert_eq!(properties(&screen).entries.len(), names.len());
    screen
}

fn value(screen: &mut Screen, title: &str) -> String {
    show_line(screen, title);
    let label = screen.text_at(title);
    let mut right: Vec<(String, Rectangle)> = screen
        .texts()
        .into_iter()
        .filter(|(_, bounds)| bounds.x > label.x + label.width)
        .filter(|(_, bounds)| (bounds.y - label.y).abs() < 4.0)
        .collect();
    right.sort_by(|first, second| first.1.x.total_cmp(&second.1.x));
    right
        .first()
        .unwrap_or_else(|| panic!("nothing next to {title}"))
        .0
        .clone()
}

fn show_line(screen: &mut Screen, title: &str) {
    if !screen.shows(title) {
        show_text(screen, title);
    }
}

fn mode_of(path: impl AsRef<Path>) -> u32 {
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o7777
}

fn set_mode(path: impl AsRef<Path>, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn a_file_shows_its_facts() {
    let mut screen = inspect(
        |home| {
            sample(home);
            write(home.join("photo.raw"), vec![7; 123_456]);
        },
        &["photo.raw"],
    );
    assert!(screen.shows("Properties"));
    let home = screen.home().to_string_lossy().into_owned();
    assert_eq!(value(&mut screen, "Location"), home);
    assert_eq!(value(&mut screen, "Size"), "121 KiB (123,456 B)");
    let disk = std::fs::metadata(screen.path("photo.raw"))
        .unwrap()
        .blocks()
        * 512;
    assert_eq!(properties(&screen).totals.disk_bytes, disk);
    if disk > 0 {
        assert!(value(&mut screen, "Size on disk").contains(" B"));
    }
    for title in ["Modified", "Accessed", "Type", "Owner", "Group"] {
        assert!(!value(&mut screen, title).is_empty());
    }
    let facts = properties(&screen).facts.clone().unwrap();
    assert_eq!(value(&mut screen, "Owner"), facts.owner.unwrap());
    assert!(value(&mut screen, "Free space").contains(" of "));
    assert!(!screen.shows("Contents"));
    assert!(!screen.shows("Link target"));
    click(&mut screen, "copy-path");
    let path = format!("{home}/photo.raw");
    assert!(
        screen
            .performed
            .iter()
            .any(|effect| matches!(effect, Effect::CopyText(text) if *text == path))
    );
    screen.key("escape");
    assert!(screen.app.dialogs.is_empty());
}

#[test]
fn a_folder_counts_everything_inside() {
    let mut screen = inspect(
        |home| {
            sample(home);
            write(home.join("Documents/deep/er/x.txt"), "12345");
        },
        &["Documents"],
    );
    assert_eq!(value(&mut screen, "Contents"), "3 files, 2 folders");
    let bytes = 5 + "Dear reader\n".len() + "# Notes\n".len();
    assert_eq!(value(&mut screen, "Size"), format!("{bytes} B"));
    assert!(!screen.shows("Checksums"));
    assert!(!screen.shows("Still counting"));
    let totals = properties(&screen).totals;
    let folder = screen.path("Documents");
    let other = screen.path("alpha.txt");
    screen.send(Message::Dialog(DialogMessage::Totals(other, totals, true)));
    assert!(!screen.shows("Still counting"));
    screen.send(Message::Dialog(DialogMessage::Totals(folder, totals, true)));
    assert!(screen.shows("Still counting"));
}

#[test]
fn several_files_are_summed_up() {
    let mut screen = inspect(sample, &["Documents", "alpha.txt", "beta.txt"]);
    assert!(screen.shows("3 items"));
    assert!(screen.shows("Different types"));
    assert!(!screen.shows("Modified"));
    assert_eq!(value(&mut screen, "Contents"), "4 files, 1 folder");
    assert!(!screen.shows("Checksums"));
    screen.key("escape");
    screen.select(&["alpha.txt", "beta.txt"]);
    screen.key("alt+enter");
    assert!(screen.shows("2 items"));
    assert!(screen.shows("text/plain"));
    assert_eq!(value(&mut screen, "Size"), "16 B");
}

#[test]
fn links_show_their_target() {
    let files = |home: &Path| {
        sample(home);
        symlink("alpha.txt", home.join("good")).unwrap();
        symlink("/no/such/file", home.join("bad")).unwrap();
        symlink("Documents", home.join("folder")).unwrap();
    };
    let mut screen = inspect(files, &["good"]);
    assert_eq!(value(&mut screen, "Link target"), "alpha.txt");
    assert!(!screen.shows("The target does not exist"));
    screen.click("Permissions");
    assert!(screen.shows_part("Links have no permissions of their own."));
    click(&mut screen, "mode:0200");
    assert_eq!(properties(&screen).touched, 0);
    assert!(!screen.shows("Apply"));
    for (name, broken) in [("bad", true), ("folder", false)] {
        let mut screen = inspect(files, &[name]);
        show_line(&mut screen, "Link target");
        assert_eq!(screen.shows("The target does not exist"), broken, "{name}");
    }
}

#[test]
fn odd_names_are_shown_in_one_piece() {
    let long = "a very long name ".repeat(14);
    let long = long.trim();
    let invalid = std::ffi::OsStr::from_bytes(b"bad\xff\xfename");
    let names = ["two\nlines", "quote\"'`$(x)", "\u{1f600} smile", long];
    for size in [(1200.0, 800.0), (420.0, 300.0)] {
        let mut screen = Screen::with(plain(), |home| {
            for name in names {
                write(home.join(name), name);
            }
            write(home.join(invalid), "x");
        });
        screen.resize(size.0, size.1);
        let shown = screen.names();
        assert_eq!(shown.len(), names.len() + 1);
        for name in &shown {
            screen.select(&[name.as_str()]);
            screen.key("alt+enter");
            let frame = frame(&mut screen);
            for (text, bounds) in screen.texts() {
                assert!(!text.contains('\n'), "{text:?}");
                if bounds.y > frame.y && bounds.y < frame.y + frame.height {
                    assert!(bounds.x + bounds.width <= frame.x + frame.width, "{text}");
                }
            }
            let start: String = name.chars().take(3).collect();
            assert!(screen.shows_part(&start), "{name}");
            screen.key("escape");
        }
    }
}

fn applications() -> Message {
    let app = |id: &str, name: &str, mimes: &[&str]| zestfiles_core::apps::App {
        id: id.into(),
        name: name.into(),
        comment: String::new(),
        exec: "true %f".into(),
        icon: None,
        terminal: false,
        no_display: false,
        mimes: mimes.iter().map(ToString::to_string).collect(),
        categories: Vec::new(),
        file: format!("/apps/{id}").into(),
    };
    Message::Loaded(Loaded::Apps(Arc::new(zestfiles_core::apps::Apps {
        all: vec![
            app("paint.desktop", "Paint", &["image/png"]),
            app("write.desktop", "Write", &["text/plain"]),
            app("edit.desktop", "Edit", &["text/plain"]),
        ],
        defaults: vec![("text/plain".into(), vec!["edit.desktop".into()])],
        ..zestfiles_core::apps::Apps::default()
    })))
}

#[test]
fn the_default_application_is_changed() {
    let mut screen = inspect(sample, &["alpha.txt"]);
    assert!(!has(&mut screen, "opens-with"));
    screen.send(applications());
    let known = properties(&screen).clone();
    assert_eq!(known.opens_with.as_deref(), Some("edit.desktop"));
    assert_eq!(known.applications.len(), 3);
    let at = known
        .applications
        .iter()
        .position(|(_, name)| name == "Write")
        .unwrap();
    pick(&mut screen, "opens-with", at, 3);
    assert_eq!(
        properties(&screen).opens_with.as_deref(),
        Some("write.desktop")
    );
    let text = std::fs::read_to_string(&screen.app.env.mimeapps_file).unwrap();
    assert!(text.contains("text/plain=write.desktop"), "{text}");
    screen.key("escape");
    screen.select(&["Documents"]);
    screen.key("alt+enter");
    assert!(!has(&mut screen, "opens-with"));
}

#[test]
fn permissions_are_changed_with_the_grid() {
    let mut screen = inspect(
        |home| {
            sample(home);
            set_mode(home.join("alpha.txt"), 0o644);
        },
        &["alpha.txt"],
    );
    screen.click("Permissions");
    for title in ["Owner", "Group", "Others", "Read", "Write", "Execute"] {
        assert!(screen.shows(title), "{title}");
    }
    assert!(screen.shows("0644"));
    for (bits, octal) in [
        (0o0400, "0244"),
        (0o0200, "0044"),
        (0o0100, "0144"),
        (0o0040, "0104"),
        (0o0020, "0124"),
        (0o0010, "0134"),
        (0o0004, "0130"),
        (0o0002, "0132"),
        (0o0001, "0133"),
        (0o4000, "4133"),
        (0o2000, "6133"),
        (0o1000, "7133"),
    ] {
        click(&mut screen, &format!("mode:{bits:04o}"));
        assert!(screen.shows(octal), "{octal}");
    }
    assert_eq!(mode_of(screen.path("alpha.txt")), 0o644);
    for bits in [0o0400, 0o0200, 0o4000, 0o2000, 0o1000] {
        click(&mut screen, &format!("mode:{bits:04o}"));
    }
    screen.click("Apply");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(mode_of(screen.path("alpha.txt")), 0o733);
}

#[test]
fn permissions_are_typed_as_a_number() {
    let mut screen = inspect(sample, &["alpha.txt"]);
    screen.click("Permissions");
    input(&mut screen, "octal", "9a64x0");
    assert!(screen.shows("640"));
    let known = properties(&screen);
    assert_eq!(known.has(0o040), Some(true));
    assert_eq!(known.has(0o004), Some(false));
    input(&mut screen, "octal", "7");
    assert!(properties(&screen).mode_changes().is_empty());
    input(&mut screen, "octal", "2600");
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(mode_of(screen.path("alpha.txt")), 0o2600);
}

#[test]
fn locked_permissions_are_not_changed() {
    let mut screen = inspect(sample, &["alpha.txt"]);
    let before = mode_of(screen.path("alpha.txt"));
    if let Some(Dialog::Properties(properties)) = screen.app.dialogs.last_mut() {
        properties.locked = Some("Only the owner can change this".into());
    }
    for message in [
        DialogMessage::PropertiesPage(zestfiles::app::dialog::PropertiesPage::Permissions),
        DialogMessage::Permission(0o002, true),
        DialogMessage::Submit,
    ] {
        screen.send(Message::Dialog(message));
    }
    assert!(!screen.did(|effect| matches!(effect, Effect::Job { .. })));
    assert_eq!(mode_of(screen.path("alpha.txt")), before);
}

#[test]
fn only_the_changed_permissions_of_several_files_are_set() {
    let files = |home: &Path| {
        sample(home);
        set_mode(home.join("alpha.txt"), 0o640);
        set_mode(home.join("beta.txt"), 0o755);
        set_mode(home.join("Documents"), 0o750);
    };
    let names = ["alpha.txt", "beta.txt", "Documents"];
    let mut screen = inspect(files, &names);
    screen.click("Permissions");
    assert_eq!(properties(&screen).has(0o004), None);
    assert_eq!(properties(&screen).octal, "");
    assert!(screen.shows("Execute or enter"));
    let modes = |screen: &Screen| names.map(|name| mode_of(screen.path(name)));
    screen.key("enter");
    assert_eq!(modes(&screen), [0o640, 0o755, 0o750]);
    screen.select(&names);
    screen.key("alt+enter");
    screen.click("Permissions");
    click(&mut screen, "mode:0020");
    click(&mut screen, "mode:0004");
    assert_eq!(properties(&screen).has(0o004), Some(true));
    screen.click("Apply");
    assert_eq!(modes(&screen), [0o664, 0o775, 0o774]);
}

#[test]
fn permissions_reach_everything_inside_a_folder() {
    let files = |home: &Path| {
        sample(home);
        write(home.join("Documents/deep/tool"), "x");
        set_mode(home.join("Documents/deep/tool"), 0o644);
        set_mode(home.join("Documents"), 0o755);
    };
    let mut screen = inspect(files, &["Documents"]);
    screen.click("Permissions");
    assert!(screen.shows("Enter"));
    input(&mut screen, "octal", "700");
    show_text(&mut screen, "Apply to everything inside");
    screen.click("Apply to everything inside");
    screen.click("Apply");
    screen.wait("the job", |app| app.jobs.is_empty());
    assert_eq!(mode_of(screen.path("Documents")), 0o700);
    assert_eq!(mode_of(screen.path("Documents/deep")), 0o700);
    assert_eq!(mode_of(screen.path("Documents/deep/tool")), 0o600);
    assert_eq!(mode_of(screen.path("Documents/letter.txt")), 0o600);
    screen.select(&["alpha.txt"]);
    screen.key("alt+enter");
    screen.click("Permissions");
    assert!(!screen.shows_part("everything inside"));
}

#[test]
fn files_of_others_are_read_only() {
    let me = std::fs::metadata("/proc/self").unwrap().uid();
    if me == std::fs::metadata("/etc/passwd").unwrap().uid() {
        return;
    }
    let mut screen = Screen::start(
        plain(),
        zestfiles_core::session::Session::default(),
        sample,
        |_| zestfiles::app::Start {
            locations: vec!["/etc".into()],
            ..zestfiles::app::Start::default()
        },
    );
    screen.select(&["passwd"]);
    screen.key("alt+enter");
    screen.click("Permissions");
    assert!(screen.shows_part("Only the owner can change the permissions."));
    let before = properties(&screen).clone();
    for bits in [0o200, 0o002, 0o4000] {
        click(&mut screen, &format!("mode:{bits:04o}"));
    }
    click(&mut screen, "octal");
    screen.write("7");
    assert_eq!(properties(&screen), &before);
    assert!(!screen.shows("Apply"));
}

const ALPHA: [(&str, &str); 4] = [
    ("MD5", "9f9f90dbe3e5ee1218c86b8839db1995"),
    ("SHA-1", "d046cd9b7ffb7661e449683313d41f6fc33e3130"),
    (
        "SHA-256",
        "b6a98d9ce9a2d9149288fa3df42d377c3e42737afdcdaf714e33c0a100b51060",
    ),
    (
        "BLAKE3",
        "ac678d92b3d739773d18cd952cfcea443fa4a5a98ffc9554b66795bb22d5532d",
    ),
];

#[test]
fn checksums_are_shown_copied_and_compared() {
    let mut screen = inspect(sample, &["alpha.txt"]);
    assert!(properties(&screen).checksums.is_none());
    screen.click("Checksums");
    for (name, sum) in ALPHA {
        assert!(screen.shows(name));
        assert!(screen.shows(sum), "{name}");
        click(&mut screen, &format!("copy:{name}"));
        assert!(matches!(
            screen.performed.last(),
            Some(Effect::CopyText(text)) if text == sum
        ));
    }
    for (name, sum) in ALPHA {
        input(&mut screen, "expected", &format!(" {}", sum.to_uppercase()));
        show_text(&mut screen, &format!("Matches the {name} checksum"));
    }
    input(&mut screen, "expected", "1234");
    show_text(&mut screen, "Matches none of them");
    screen.key("enter");
    assert_eq!(screen.app.dialogs.len(), 1);
    input(&mut screen, "expected", "");
    assert!(!screen.shows_part("Matches"));
}

#[test]
fn checksums_report_progress_and_problems() {
    let mut screen = inspect(sample, &["alpha.txt"]);
    let file = screen.path("alpha.txt");
    screen.click("Permissions");
    screen
        .app
        .handle(Message::Dialog(DialogMessage::PropertiesPage(
            zestfiles::app::dialog::PropertiesPage::Checksums,
        )));
    let text = std::fs::read(&file).unwrap();
    std::fs::remove_file(&file).unwrap();
    assert!(screen.shows("Reading the file, 0 %"));
    screen
        .app
        .handle(Message::Dialog(DialogMessage::ChecksumProgress(
            file.clone(),
            0.456,
        )));
    screen
        .app
        .handle(Message::Dialog(DialogMessage::ChecksumProgress(
            screen.path("beta.txt"),
            0.789,
        )));
    assert!(screen.shows("Reading the file, 45 %"));
    screen.send(Message::Nothing);
    assert!(properties(&screen).problem.is_some());
    assert!(!screen.shows_part("Reading"));
    write(&file, text);
    screen.click("Try again");
    assert!(properties(&screen).problem.is_none());
    assert!(screen.shows(ALPHA[0].1));
}

#[test]
fn checksums_of_another_file_are_not_shown() {
    let mut screen = inspect(sample, &["alpha.txt"]);
    screen.click("Checksums");
    let sums = properties(&screen).checksums.clone().unwrap();
    let file = screen.path("alpha.txt");
    screen.key("escape");
    screen.select(&["beta.txt"]);
    screen.command(Command::Properties);
    screen.send(Message::Dialog(DialogMessage::Checksums(file, Ok(sums))));
    assert!(properties(&screen).checksums.is_none());
    screen.click("Checksums");
    assert!(properties(&screen).checksums.is_some());
    assert!(!screen.shows(ALPHA[0].1));
}

#[test]
fn background_results_reach_a_dialog_below_another() {
    let mut screen = inspect(sample, &["alpha.txt"]);
    screen
        .app
        .handle(Message::Dialog(DialogMessage::PropertiesPage(
            zestfiles::app::dialog::PropertiesPage::Checksums,
        )));
    screen.app.dialogs.push(Dialog::Pattern(String::new()));
    screen.send(Message::Nothing);
    assert!(properties(&screen).checksums.is_some());
    let mut screen = Screen::new();
    screen.app.handle(Message::Command(Command::Preferences));
    screen.app.dialogs.push(Dialog::Pattern(String::new()));
    screen.send(Message::Nothing);
    assert!(state(&screen).themes.iter().any(|(name, _)| name == "dark"));
}

#[test]
fn a_general_page_without_changes_closes_with_enter() {
    let mut screen = inspect(sample, &["alpha.txt"]);
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert!(
        !screen
            .performed
            .iter()
            .any(|effect| matches!(effect, Effect::Job { .. }))
    );
}

fn crowded(theme: &str, font: f32) -> Config {
    let mut config = plain();
    config.appearance.theme = theme.into();
    config.appearance.font_size = font;
    config.appearance.radius = Some(12.0);
    config.view.date_style = DateStyle::Custom("%d.%m.%Y".into());
    config.interface.hidden_places = vec!["/gone/".repeat(60)];
    config.interface.hidden_devices = vec![format!("ab-CD {}", "Long name ".repeat(30))];
    config.servers.push(Server {
        name: String::new(),
        uri: format!("sftp://server/{}", "deep/".repeat(60)),
    });
    config.actions.push(Action {
        name: "Long name ".repeat(30),
        command: "sh -c \"echo %F\" ".repeat(30),
        ..Action::default()
    });
    config.tags.insert(
        0,
        Tag {
            name: "Long name ".repeat(25).trim().into(),
            colour: Colour::Accent,
        },
    );
    config
}

fn check_layout(screen: &mut Screen, what: &str) {
    let frame = frame(screen);
    let window = screen.app.window;
    assert!(frame.x >= 0.0 && frame.x + frame.width <= window.width);
    assert!(frame.y >= 0.0 && frame.y + frame.height <= window.height);
    assert!(frame.height > 60.0, "{what}: {frame:?}");
    let controls = screen.find_all(|candidate| {
        let id = format!("{:?}", candidate.id()?);
        let known = id.contains("setting:");
        let list = ["page:", "pages", "open:", "properties"]
            .iter()
            .any(|list| id.contains(&format!("setting:{list}")));
        (known && !list).then(|| (id, candidate.bounds()))
    });
    for (id, bounds) in &controls {
        assert!(
            bounds.x >= frame.x && bounds.x + bounds.width <= frame.x + frame.width - 8.0,
            "{what}: {id} {bounds:?} is not inside {frame:?}"
        );
        for (other, over) in &controls {
            let nested = other.contains(id.trim_end_matches("\"))"))
                || id.contains(other.trim_end_matches("\"))"));
            let same = bounds == over;
            let within = |inner: &Rectangle, outer: &Rectangle| {
                inner.x >= outer.x - 0.5
                    && inner.y >= outer.y - 0.5
                    && inner.x + inner.width <= outer.x + outer.width + 0.5
                    && inner.y + inner.height <= outer.y + outer.height + 0.5
            };
            let apart = bounds
                .intersection(over)
                .is_none_or(|common| common.width < 0.5 || common.height < 0.5);
            assert!(
                nested || same || apart || within(bounds, over) || within(over, bounds),
                "{what}: {id} {bounds:?} overlaps {other} {over:?}"
            );
        }
    }
}

#[test]
fn every_page_fits_every_window() {
    for (theme, font, width, height) in [
        ("dark", 14.0, 1200.0, 800.0),
        ("light", 11.0, 420.0, 300.0),
        ("dark", 14.0, 420.0, 300.0),
        ("light", 20.0, 420.0, 300.0),
        ("dark", 20.0, 900.0, 600.0),
        ("light", 14.0, 760.0, 420.0),
    ] {
        let mut screen = Screen::with(crowded(theme, font), sample);
        let picture = screen.folder.path().join("picture.png");
        screen.resize(width, height);
        screen.command(Command::Preferences);
        for page in PreferencesPage::ALL {
            open_page(&mut screen, page);
            let what = format!("{} {theme} {font} {width}", page.title());
            check_layout(&mut screen, &what);
            screen.picture(&picture);
        }
        click(&mut screen, "actions:0:edit");
        check_layout(&mut screen, &format!("action {theme} {font} {width}"));
        screen.key("escape");
        open_page(&mut screen, PreferencesPage::Sidebar);
        click(&mut screen, "servers:0:edit");
        check_layout(&mut screen, &format!("server {theme} {font} {width}"));
        screen.picture(&picture);
        screen.key("escape");
        screen.key("escape");
        for names in [&["alpha.txt"][..], &["Documents"], &["Music", "beta.txt"]] {
            screen.select(names);
            screen.key("alt+enter");
            screen.send(applications());
            for page in ["General", "Permissions", "Checksums"] {
                if !screen.shows(page) {
                    continue;
                }
                screen.click(page);
                check_layout(&mut screen, &format!("{page} {theme} {font} {width}"));
                screen.picture(&picture);
            }
            screen.key("escape");
        }
    }
}
