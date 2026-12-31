pub mod chart;

use crate::app::message::Message;
use crate::app::pane::Pane;
use crate::app::space::{Map, SpaceMessage, Spot, SpotKind};
use crate::app::{App, ids};
use crate::ui::files::names::{plain, short_path};
use crate::ui::kit::{self, Element, Look, SMALL, fade, mix, nothing, solid};
use crate::ui::spinner::spinner;
use crate::ui::style::Style;
use crate::ui::{area, fit, shorten};
use chart::{Chart, Rings};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, responsive, row, space, text, tooltip};
use iced::{Alignment, Color, Length, Size};
use zestfiles_core::Entry;
use zestfiles_core::entry::Kind;
use zestfiles_core::format::{count, size};
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::space::State;

const WIDE: f32 = 50.0;
const LIST: f32 = 27.0;
const PADDING: f32 = 12.0;
const TITLE: f32 = 1.2;
const MARKED: usize = 100;

const LIGHT: [u32; 8] = [
    0x257de0, 0xf47230, 0x00b894, 0xf2a600, 0xee7fac, 0x008a17, 0x6a4ce2, 0xec4647,
];
const DARK: [u32; 8] = [
    0x338ced, 0xe76624, 0x00a888, 0xd28e05, 0xe24d8b, 0x0aac23, 0x9887ef, 0xeb6263,
];

pub struct Grounds {
    pub other: Color,
    pub rest: Color,
}

pub fn grounds(style: Style) -> Grounds {
    let ground = solid(style.background);
    Grounds {
        other: mix(ground, style.text, 0.42),
        rest: mix(ground, style.text, 0.16),
    }
}

pub fn colour(style: Style, dark: bool, hue: Option<usize>, file: bool, ring: usize) -> Color {
    let hues = if dark { &DARK } else { &LIGHT };
    let base = hue
        .and_then(|hue| hues.get(hue))
        .map_or(grounds(style).other, |hue| {
            let [_, red, green, blue] = hue.to_be_bytes();
            Color::from_rgb8(red, green, blue)
        });
    let faint = 0.12 * ring as f32 + if file && ring > 0 { 0.26 } else { 0.0 };
    mix(base, solid(style.background), faint)
}

pub fn percent(part: u64, whole: u64) -> String {
    let share = part as f64 * 100.0 / whole.max(1) as f64;
    if part > 0 && share < 0.1 {
        "less than 0.1%".into()
    } else if share < 9.95 && share.fract() > 0.0 {
        format!("{share:.1}%")
    } else {
        format!("{share:.0}%")
    }
}

pub fn taken(app: &App, pane: &Pane, entry: &Entry) -> String {
    let units = app.config.view.units;
    match pane.share(&entry.path) {
        Some(share) => match share.state {
            State::Counted => size(share.bytes, units),
            State::Closed => "No access".into(),
            State::Apart => "Not counted".into(),
        },
        None if entry.kind == Kind::File => size(entry.size, units),
        None if entry.is_dir() && pane.map.as_ref().is_some_and(|map| map.is_looking()) => {
            "…".into()
        }
        None => String::new(),
    }
}

pub fn size_cell<'a>(app: &App, pane: &Pane, entry: &Entry, text: Element<'a>) -> Element<'a> {
    let style = app.style;
    let bar = match (&pane.map, pane.taken(entry)) {
        (Some(map), Some(bytes)) if map.most > 0 => {
            let hue = map.hue_of(&entry.path);
            let colour = colour(style, app.theme.is_dark(), hue, !entry.is_dir(), 0);
            kit::bar(style, bytes as f32 / map.most as f32, colour, 5.0)
        }
        _ => nothing(),
    };
    row![
        container(bar).width(Length::Fill),
        container(text).width(style.size * 6.5)
    ]
    .spacing(style.size * 0.6)
    .align_y(Alignment::Center)
    .into()
}

pub fn view<'a>(app: &'a App, pane: &'a Pane, list: Element<'a>, room: Size) -> Element<'a> {
    let style = app.style;
    let shown = pane.map.as_deref().filter(|_| pane.shows_map());
    let (Some(map), Some(folder)) = (shown, pane.mapped_folder()) else {
        let body = row![nothing(), nothing(), list];
        return column![nothing(), nothing(), body].into();
    };
    let wide = room.width >= style.size * WIDE;
    let figure = container(column![
        container(figure(app, pane, map, folder))
            .height(Length::Fill)
            .id(ids::map(pane.id)),
        caption(app, pane, map),
    ])
    .padding(PADDING);
    let body: Element<'a> = if wide {
        let width = (room.width * 0.5)
            .min(room.width - style.size * LIST)
            .round();
        row![figure.width(width), kit::upright(style), list].into()
    } else {
        let height = (room.height * 0.45).round();
        column![figure.height(height), kit::line(style), list].into()
    };
    column![
        area::space(app, pane, header(app, pane, map)),
        kit::line(style),
        body
    ]
    .into()
}

fn header<'a>(app: &App, pane: &Pane, map: &Map) -> Element<'a> {
    let style = app.style;
    let tell = |message| Message::Space(pane.id, message);
    let tab = |label: &'static str, largest: bool| {
        let look = if pane.is_largest() == largest {
            Look::Selected
        } else {
            Look::Flat
        };
        kit::text_button(style, label, look, Some(tell(SpaceMessage::List(largest))))
            .padding([4, 10])
    };
    let button = |name, hint: String, message| {
        let button = kit::symbol_button(style, name, style.size, false, Some(tell(message)));
        kit::hint(style, button, hint, tooltip::Position::Bottom)
    };
    let hinted = |text: &str, command| match app.shortcut_text(command) {
        keys if keys.is_empty() => text.to_string(),
        keys => format!("{text} ({keys})"),
    };
    let busy: Element<'a> = if map.is_counting() {
        spinner(style.size, style.accent)
    } else {
        nothing()
    };
    container(
        row![
            tab("Folders", false),
            tab("Largest files", true),
            space::horizontal(),
            busy,
            button(
                "duplicates",
                hinted("Find duplicate files", Command::FindDuplicates),
                SpaceMessage::Duplicates
            ),
            button(
                "view-refresh",
                hinted("Count again", Command::Reload),
                SpaceMessage::Again
            ),
            button(
                "window-close",
                hinted("Close disk usage", Command::DiskUsage),
                SpaceMessage::Close
            ),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .padding([4, 8])
    .into()
}

fn figure<'a>(
    app: &'a App,
    pane: &'a Pane,
    map: &'a Map,
    folder: &'a std::path::Path,
) -> Element<'a> {
    let style = app.style;
    if let Some(problem) = map.problem(folder) {
        return container(
            column![
                kit::symbol("error", style.size * 2.5, style.danger),
                text(problem.to_string())
                    .size(style.size)
                    .font(style.font)
                    .color(style.text)
                    .align_x(Alignment::Center),
            ]
            .spacing(PADDING)
            .align_x(Alignment::Center),
        )
        .center(Length::Fill)
        .into();
    }
    let units = app.config.view.units;
    let Some((scan, id)) = map.shown(folder) else {
        let progress = map.progress;
        return container(
            column![
                spinner(style.size * 2.0, style.accent),
                kit::heading(style, size(progress.bytes, units)),
                kit::small(style, count(progress.files as usize, "file", "files")),
            ]
            .spacing(6)
            .align_x(Alignment::Center),
        )
        .center(Length::Fill)
        .into();
    };
    let above = folder.parent().is_some();
    let total = size(scan.folder(id).total.bytes, units);
    let dark = app.theme.is_dark();
    responsive(move |room| {
        let selected = pane
            .every_selected()
            .iter()
            .take(MARKED)
            .filter_map(|path| scan.what(path))
            .collect();
        let picture = chart::chart(Chart {
            pane: pane.id,
            style,
            dark,
            map,
            scan,
            folder: id,
            selected,
            above,
        });
        let inside = Rings::within(room).hole * 1.7;
        let centre = if fit::width(style, &total) * TITLE > inside {
            nothing()
        } else {
            let title = text(total.clone())
                .size(style.size * TITLE)
                .font(style.strong)
                .color(style.text)
                .wrapping(Wrapping::None);
            let up = if above && inside > style.size * 4.5 {
                kit::symbol("go-up", style.size, style.muted)
            } else {
                nothing()
            };
            column![title, up]
                .spacing(4)
                .align_x(Alignment::Center)
                .into()
        };
        iced::widget::stack![picture, container(centre).center(Length::Fill)].into()
    })
    .into()
}

fn chosen(pane: &Pane) -> Option<Spot> {
    let selected = pane.selected();
    let [entry] = selected.as_slice() else {
        return None;
    };
    let (scan, _) = pane.map.as_ref()?.shown(pane.mapped_folder()?)?;
    let what = scan.what(&entry.path)?;
    Some(Spot::of(scan, what, pane.taken(entry)?))
}

fn caption<'a>(app: &App, pane: &Pane, map: &Map) -> Element<'a> {
    let style = app.style;
    let units = app.config.view.units;
    let Some(folder) = pane.mapped_folder() else {
        return nothing();
    };
    let Some((scan, id)) = map.shown(folder) else {
        let waits = if map.problem(folder).is_some() {
            ""
        } else {
            "Counting the files"
        };
        return lines(style, short_path(folder, &app.env.home), waits.into(), None);
    };
    let total = scan.folder(id).total;
    let below = |path: &std::path::Path| match path.strip_prefix(folder) {
        Ok(rest) if rest.as_os_str().is_empty() => {
            Location::Path(folder.to_path_buf()).title(&app.env.home)
        }
        Ok(rest) => plain(&rest.to_string_lossy()).into_owned(),
        Err(_) => short_path(path, &app.env.home),
    };
    let spot = map.hovered.clone().or_else(|| chosen(pane));
    let files = |files: u64| count(files as usize, "file", "files");
    let mut notes = Vec::new();
    if total.closed > 0 {
        let folders = count(total.closed as usize, "folder", "folders");
        notes.push(format!("{folders} without access"));
    }
    if total.apart > 0 {
        let drives = count(total.apart as usize, "other drive", "other drives");
        notes.push(format!("{drives} not counted"));
    }
    let notes = (!notes.is_empty()).then(|| notes.join(", "));
    match spot {
        Some(spot) => {
            let share = format!(
                "{}, {}",
                size(spot.bytes, units),
                percent(spot.bytes, total.bytes)
            );
            let (name, about) = match spot.kind {
                SpotKind::Folder => (below(&spot.path), format!("{share}, {}", files(spot.files))),
                SpotKind::File => (below(&spot.path), share),
                SpotKind::Rest => {
                    let items = count(spot.files as usize, "smaller item", "smaller items");
                    (format!("{items} in {}", below(&spot.path)), share)
                }
            };
            lines(style, name, about, notes)
        }
        None => lines(
            style,
            below(folder),
            format!("{}, {}", size(total.bytes, units), files(total.files)),
            notes,
        ),
    }
}

fn lines<'a>(style: Style, name: String, about: String, notes: Option<String>) -> Element<'a> {
    let line = |text: String, colour: Color| {
        container(
            shorten::line(style, text)
                .size(style.size * SMALL)
                .colour(colour),
        )
        .center_x(Length::Fill)
    };
    column![
        container(shorten::name(style, name).colour(style.text)).center_x(Length::Fill),
        line(about, style.muted),
        line(notes.unwrap_or_default(), fade(style.muted, 0.9)),
    ]
    .spacing(2)
    .padding(iced::Padding::ZERO.top(8))
    .into()
}
