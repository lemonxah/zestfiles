use super::ownership;
use super::sheet::{EDGE, one_line, room, sheet, shorten, slots, small_button, tool};
use super::shorten::shortened;
use crate::app::dialog::{DialogMessage, Facts, Properties, PropertiesPage};
use crate::app::message::Message;
use crate::app::{App, Thumb, ids};
use crate::ui::keyed::press;
use crate::ui::kit::{self, Element, GAP, Look, nothing};
use crate::ui::measure;
use crate::ui::style::Style;
use iced::border::{Border, Radius};
use iced::widget::{button, column, container, image, row, space};
use iced::{Alignment, Background, ContentFit, Length};
use std::collections::HashSet;
use std::path::Path;
use std::time::SystemTime;
use zestfiles_core::config::Config;
use zestfiles_core::devices::Usage;
use zestfiles_core::format::{self, DateStyle, Units, count};
use zestfiles_core::{Entry, Kind, mime};

const WIDTH: f32 = 37.0;
const HEIGHT: f32 = 42.0;
const LABEL: f32 = 8.0;
const NAME_LIMIT: usize = 160;

#[derive(Clone, PartialEq)]
struct Application {
    id: String,
    name: String,
}

impl std::fmt::Display for Application {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&shorten(&self.name, 36))
    }
}

fn say(message: DialogMessage) -> Message {
    Message::Dialog(message)
}

pub fn view<'a>(app: &'a App, state: &'a Properties) -> Element<'a> {
    let style = app.style;
    let page = match state.page {
        PropertiesPage::General => general(app, state),
        PropertiesPage::Permissions => permissions(app, state),
        PropertiesPage::Checksums => checksums(app, state),
    };
    let pending = !state.mode_changes().is_empty()
        || state.group_change().is_some()
        || state.owner_change().is_some();
    let foot = if state.locked.is_none() && (pending || state.page == PropertiesPage::Permissions) {
        column![
            kit::line(style),
            container(kit::text_button(
                style,
                "Apply",
                Look::Primary,
                pending.then(|| say(DialogMessage::Submit)),
            ))
            .align_right(Length::Fill)
            .padding([GAP, EDGE]),
        ]
        .into()
    } else {
        nothing()
    };
    let body = column![
        container(tabs(app, state)).padding(iced::Padding {
            top: GAP,
            right: EDGE,
            bottom: 0.0,
            left: EDGE,
        }),
        slots(
            state.page as usize,
            3,
            kit::scroll(
                style,
                container(page).width(Length::Fill).padding([12.0, EDGE])
            )
            .id(ids::setting("properties"))
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        ),
        foot,
    ];
    sheet(app, "Properties", body.into(), room(app, WIDTH, HEIGHT))
}

fn tabs<'a>(app: &'a App, state: &'a Properties) -> Element<'a> {
    let titles = ["General", "Permissions", "Checksums"];
    let text: f32 = titles
        .iter()
        .map(|title| measure::width(app.style, title, app.style.size).ceil())
        .sum();
    let spare = room(app, WIDTH, HEIGHT).width - 2.0 * EDGE - 8.0 - text;
    let tab = |page: PropertiesPage, title: &'static str| {
        kit::text_button(
            app.style,
            title,
            if state.page == page {
                Look::Selected
            } else {
                Look::Flat
            },
            Some(say(DialogMessage::PropertiesPage(page))),
        )
        .padding([6.0, (spare / 6.0).clamp(1.0, 12.0)])
    };
    let single_file = matches!(state.entries.as_slice(), [entry] if entry.kind == Kind::File);
    row![
        tab(PropertiesPage::General, "General"),
        tab(PropertiesPage::Permissions, "Permissions"),
        if single_file {
            tab(PropertiesPage::Checksums, "Checksums").into()
        } else {
            nothing()
        },
    ]
    .spacing(4)
    .wrap()
    .into()
}

fn line<'a>(style: Style, title: impl Into<String>, value: impl Into<Element<'a>>) -> Element<'a> {
    row![
        container(kit::wrapped(style, title.into()).color(style.muted)).width(style.size * LABEL),
        container(value).width(Length::Fill),
    ]
    .spacing(12)
    .padding([4, 0])
    .into()
}

fn fact<'a>(style: Style, title: impl Into<String>, value: impl Into<String>) -> Element<'a> {
    line(style, title, kit::wrapped(style, value.into()))
}

fn sizes(bytes: u64, units: Units) -> String {
    let short = format::size(bytes, units);
    let exact = format::size(bytes, Units::Bytes);
    if short == exact {
        short
    } else {
        format!("{short} ({exact})")
    }
}

fn date(time: Option<SystemTime>, config: &Config) -> String {
    let style = match &config.view.date_style {
        DateStyle::Relative => &DateStyle::Long,
        style => style,
    };
    time.map_or_else(
        || "Unknown".into(),
        |time| format::date(time, style, SystemTime::now()),
    )
}

fn path_text(path: &Path) -> String {
    one_line(&path.to_string_lossy())
}

fn picture<'a>(app: &'a App, state: &'a Properties, size: f32) -> Element<'a> {
    let [entry] = state.entries.as_slice() else {
        return kit::symbol("templates", size, app.style.accent);
    };
    if let Some(Thumb::Ready(_, handle)) = app.thumbs.get(&entry.path) {
        return image(handle.clone())
            .width(size)
            .height(size)
            .content_fit(ContentFit::Contain)
            .into();
    }
    let kind = state.mime.as_deref().unwrap_or(&entry.mime);
    let (names, fallback) = if entry.is_dir() {
        (app.folder_names(&entry.path), "folder")
    } else {
        let fallback = match kind.split('/').next() {
            Some("image") => "image",
            Some("audio") => "audio",
            Some("video") => "video",
            Some("text") => "text-x-generic",
            _ => "file",
        };
        (mime::icon_names(kind), fallback)
    };
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    kit::themed(app, &names, fallback, size)
}

fn general<'a>(app: &'a App, state: &'a Properties) -> Element<'a> {
    let style = app.style;
    let config = &app.config;
    let units = config.view.units;
    let entry = match state.entries.as_slice() {
        [entry] => Some(entry),
        _ => None,
    };
    let title = match entry {
        Some(entry) => shorten(&entry.name, NAME_LIMIT),
        None => count(state.entries.len(), "item", "items"),
    };
    let kind = state
        .mime
        .as_deref()
        .map_or_else(|| "Different types".to_string(), mime::description);
    let head = row![
        picture(app, state, style.size * 3.4),
        column![
            kit::wrapped(style, title)
                .font(kit::strong(style))
                .size(style.size * 1.1),
            kit::wrapped(style, kind).color(style.muted),
        ]
        .spacing(2)
        .width(Length::Fill),
    ]
    .spacing(EDGE)
    .align_y(Alignment::Center);

    let time = |title: &str, time: fn(&Entry) -> Option<SystemTime>| {
        entry.map_or_else(nothing, |entry| {
            fact(style, title, date(time(entry), config))
        })
    };
    let owned = |title: &str, name: fn(&Facts) -> Option<String>| {
        state.facts.as_ref().map_or_else(nothing, |facts| {
            fact(
                style,
                title,
                name(facts).unwrap_or_else(|| "Different".into()),
            )
        })
    };
    column![
        head,
        space().height(12),
        state
            .mime
            .as_ref()
            .map_or_else(nothing, |kind| fact(style, "Type", kind.clone())),
        location(app, state),
        contents(style, state),
        size(style, state, units),
        if state.totals.disk_bytes > 0 {
            fact(style, "Size on disk", sizes(state.totals.disk_bytes, units))
        } else {
            nothing()
        },
        entry.map_or_else(nothing, |entry| target(style, entry)),
        opens_with(style, state),
        column(state.details.iter().map(|(name, value)| fact(
            style,
            name.clone(),
            one_line(value)
        ))),
        time("Modified", |entry| entry.modified),
        time("Created", |entry| entry.created),
        time("Accessed", |entry| entry.accessed),
        owned("Owner", |facts| facts.owner.clone()),
        owned("Group", |facts| facts.group.clone()),
        state
            .facts
            .as_ref()
            .and_then(|facts| facts.usage)
            .filter(|usage| usage.total > 0)
            .map_or_else(nothing, |usage| free(style, usage, units)),
    ]
    .into()
}

fn location<'a>(app: &'a App, state: &'a Properties) -> Element<'a> {
    let style = app.style;
    let folder = state.entries.first().and_then(|entry| entry.path.parent());
    let same = state
        .entries
        .iter()
        .all(|entry| entry.path.parent() == folder);
    let text = match folder {
        Some(folder) if same => path_text(folder),
        Some(_) => "Different folders".into(),
        None => "None".into(),
    };
    let paths: Vec<String> = state
        .entries
        .iter()
        .map(|entry| entry.path.to_string_lossy().into_owned())
        .collect();
    line(
        style,
        "Location",
        row![
            kit::wrapped(style, text).width(Length::Fill),
            container(tool(
                app,
                "edit-copy",
                "Copy path",
                Some(Message::CopyText(paths.join("\n"))),
            ))
            .height(style.size * 1.3)
            .align_y(Alignment::Center)
            .id(ids::setting("copy-path")),
        ]
        .spacing(GAP),
    )
}

fn contents<'a>(style: Style, state: &'a Properties) -> Element<'a> {
    let folders: HashSet<&Path> = state
        .entries
        .iter()
        .filter(|entry| entry.is_dir() && !entry.is_symlink())
        .map(|entry| entry.path.as_path())
        .collect();
    let chosen = match state.entries.len() {
        1 if folders.is_empty() => return nothing(),
        1 => 0,
        _ => folders
            .iter()
            .filter(|path| {
                path.ancestors()
                    .skip(1)
                    .all(|parent| !folders.contains(parent))
            })
            .count(),
    };
    let inside = format!(
        "{}, {}",
        count(state.totals.files as usize, "file", "files"),
        count(state.totals.folders as usize + chosen, "folder", "folders"),
    );
    line(
        style,
        "Contents",
        column![
            kit::wrapped(style, inside),
            if state.counting {
                kit::small(style, "Still counting").into()
            } else {
                nothing()
            },
        ],
    )
}

fn size<'a>(style: Style, state: &'a Properties, units: Units) -> Element<'a> {
    let bytes = match state.entries.as_slice() {
        [entry] if entry.is_dir() && entry.is_symlink() => return nothing(),
        [entry] if !entry.is_dir() => entry.size,
        _ => state.totals.bytes,
    };
    fact(style, "Size", sizes(bytes, units))
}

fn target<'a>(style: Style, entry: &'a Entry) -> Element<'a> {
    let Some(target) = &entry.link_target else {
        return nothing();
    };
    line(
        style,
        "Link target",
        column![
            kit::wrapped(style, path_text(target)),
            if entry.kind == Kind::BrokenLink {
                kit::small(style, "The target does not exist")
                    .color(style.danger)
                    .into()
            } else {
                nothing()
            },
        ],
    )
}

fn opens_with<'a>(style: Style, state: &'a Properties) -> Element<'a> {
    if state.applications.is_empty() {
        return nothing();
    }
    let options: Vec<Application> = state
        .applications
        .iter()
        .map(|(id, name)| Application {
            id: id.clone(),
            name: name.clone(),
        })
        .collect();
    let current = options
        .iter()
        .find(|app| Some(&app.id) == state.opens_with.as_ref())
        .cloned();
    row![
        container(kit::wrapped(style, "Opens with").color(style.muted)).width(style.size * LABEL),
        container(kit::wide_choice(style, options, current, |app| {
            say(DialogMessage::OpensWith(app.id))
        }))
        .width(Length::Fill)
        .id(ids::setting("opens-with")),
    ]
    .spacing(12)
    .padding([4, 0])
    .align_y(Alignment::Center)
    .into()
}

fn free<'a>(style: Style, usage: Usage, units: Units) -> Element<'a> {
    line(
        style,
        "Free space",
        column![
            kit::wrapped(
                style,
                format!(
                    "{} of {}",
                    format::size(usage.available, units),
                    format::size(usage.total, units)
                )
            ),
            kit::bar(style, usage.fraction(), style.accent, 4.0),
        ]
        .spacing(6),
    )
}

fn tick<'a>(style: Style, state: &'a Properties, bits: u32) -> Element<'a> {
    let set = state.has(bits);
    let locked = state.locked.is_some();
    let size = (style.size * 1.3).round();
    let filled = set != Some(false);
    let strength = if locked { 0.4 } else { 1.0 };
    container(
        press(
            style,
            container(kit::symbol(
                match set {
                    Some(true) => "check",
                    Some(false) => "",
                    None => "minus",
                },
                size - 6.0,
                style.accent_text,
            ))
            .center(Length::Fill),
            (!locked).then(|| say(DialogMessage::Permission(bits, set != Some(true)))),
        )
        .padding(0)
        .width(size)
        .height(size)
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(Background::Color(kit::fade(
                    if filled { style.accent } else { style.surface },
                    strength,
                ))),
                border: Border {
                    color: if filled {
                        kit::fade(style.accent, if locked { 0.0 } else { 1.0 })
                    } else if hovered {
                        style.accent
                    } else {
                        kit::fade(style.text, 0.3 * strength)
                    },
                    width: 1.0,
                    radius: Radius::from(style.radius.min(5.0)),
                },
                ..button::Style::default()
            }
        }),
    )
    .id(ids::setting(&format!("mode:{bits:04o}")))
    .into()
}

fn notice<'a>(style: Style, text: &'a str) -> Element<'a> {
    row![
        kit::symbol("lock", style.size, style.muted),
        kit::wrapped(style, text).color(style.muted),
    ]
    .spacing(GAP)
    .padding(iced::Padding::ZERO.bottom(12))
    .into()
}

fn permissions<'a>(app: &'a App, state: &'a Properties) -> Element<'a> {
    let style = app.style;
    let folders = state.entries.iter().filter(|entry| entry.is_dir()).count();
    let run = if folders == state.entries.len() {
        "Enter"
    } else if folders == 0 {
        "Execute"
    } else {
        "Execute or enter"
    };
    let cell = |content: Element<'a>| container(content).center_x(Length::FillPortion(2));
    let title = |text: &'static str| {
        cell(
            kit::small(style, text)
                .wrapping(iced::widget::text::Wrapping::Word)
                .align_x(Alignment::Center)
                .into(),
        )
    };
    let who = |title: &'static str, name: Option<String>, shift: u32| {
        row![
            column![
                kit::label(style, title),
                name.map_or_else(nothing, |name| shortened(
                    style,
                    &name,
                    style.size * kit::SMALL,
                    style.muted,
                    Length::Fill
                )),
            ]
            .width(Length::FillPortion(2)),
            cell(tick(style, state, 0o4 << shift)),
            cell(tick(style, state, 0o2 << shift)),
            cell(tick(style, state, 0o1 << shift)),
        ]
        .align_y(Alignment::Center)
        .height(style.size * 2.8)
    };
    let named = |name: fn(&Facts) -> Option<String>| state.facts.as_ref().and_then(name);
    let special = |bits: u32, title: &'static str, text: &'static str| {
        row![
            tick(style, state, bits),
            column![
                kit::wrapped(style, title),
                kit::small(style, text).wrapping(iced::widget::text::Wrapping::Word),
            ]
            .width(Length::Fill),
        ]
        .spacing(12)
        .padding([4, 0])
    };
    let octal = kit::input(
        style,
        ids::setting("octal"),
        "Mixed",
        &state.octal,
        |text| say(DialogMessage::Octal(text)),
    )
    .width(style.size * 6.0);
    let octal = if state.locked.is_some() {
        octal.on_input_maybe(None::<fn(String) -> Message>)
    } else {
        octal
    };
    column![
        state
            .locked
            .as_deref()
            .map_or_else(nothing, |text| notice(style, text)),
        row![
            space().width(Length::FillPortion(2)),
            title("Read"),
            title("Write"),
            title(run),
        ]
        .align_y(Alignment::End),
        who("Owner", named(|facts| facts.owner.clone()), 6),
        who("Group", named(|facts| facts.group.clone()), 3),
        who("Others", None, 0),
        space().height(GAP),
        kit::line(style),
        space().height(GAP),
        special(
            0o4000,
            "Set user",
            "A program runs with the rights of the owner",
        ),
        special(
            0o2000,
            "Set group",
            "A program runs with the rights of the group. New files in a folder belong to its group.",
        ),
        special(
            0o1000,
            "Sticky",
            "Only the owner of a file can delete it from the folder",
        ),
        row![
            container(kit::wrapped(style, "Octal value")).width(Length::Fill),
            octal,
        ]
        .spacing(12)
        .padding([GAP, 0.0])
        .align_y(Alignment::Center),
        if folders > 0 && state.locked.is_none() {
            column![
                kit::check(style, "Apply to everything inside", state.recursive, |on| {
                    say(DialogMessage::Recursive(on))
                }),
                container(
                    kit::small(style, "Files inside are set without execute.")
                        .wrapping(iced::widget::text::Wrapping::Word)
                )
                .padding(iced::Padding::ZERO.left(style.size * 1.2 + GAP)),
            ]
            .spacing(4)
            .into()
        } else {
            nothing()
        },
        ownership::owners(style, state),
    ]
    .into()
}

fn checksums<'a>(app: &'a App, state: &'a Properties) -> Element<'a> {
    let style = app.style;
    let progress = state.checksum_progress.map_or_else(nothing, |progress| {
        column![
            kit::wrapped(
                style,
                format!("Reading the file, {:.0} %", (progress * 100.0).floor())
            )
            .color(style.muted),
            kit::bar(style, progress, style.accent, 4.0),
        ]
        .spacing(GAP)
        .padding([GAP, 0.0])
        .into()
    });
    let problem = state
        .problem
        .as_deref()
        .filter(|_| state.checksums.is_none())
        .map_or_else(nothing, |problem| {
            column![
                kit::wrapped(style, one_line(problem)).color(style.danger),
                small_button(
                    app,
                    "view-refresh",
                    "Try again",
                    Some(say(DialogMessage::ComputeChecksums)),
                ),
            ]
            .spacing(GAP)
            .into()
        });
    let sums = state.checksums.as_ref().map_or_else(nothing, |sums| {
        let expected = state.expected.trim();
        let matching = sums.matching(expected);
        let sum = |title: &'static str, sum: &'a str| {
            let same = matching == Some(title);
            row![
                column![
                    kit::small(style, title).color(if same { style.success } else { style.muted }),
                    kit::wrapped(style, sum).width(Length::Fill),
                ]
                .spacing(2)
                .width(Length::Fill),
                container(tool(
                    app,
                    "edit-copy",
                    "Copy",
                    Some(Message::CopyText(sum.to_string())),
                ))
                .id(ids::setting(&format!("copy:{title}"))),
            ]
            .spacing(12)
            .align_y(Alignment::Center)
        };
        let (symbol, colour, text) = match matching {
            _ if expected.is_empty() => ("", style.muted, String::new()),
            Some(name) => (
                "success",
                style.success,
                format!("Matches the {name} checksum"),
            ),
            None => ("error", style.danger, "Matches none of them".to_string()),
        };
        column![
            sum("MD5", &sums.md5),
            sum("SHA-1", &sums.sha1),
            sum("SHA-256", &sums.sha256),
            sum("BLAKE3", &sums.blake3),
            kit::line(style),
            column![
                kit::wrapped(style, "Compare with"),
                kit::input(
                    style,
                    ids::setting("expected"),
                    "Expected checksum",
                    &state.expected,
                    |text| say(DialogMessage::Expected(text)),
                )
                .on_submit(Message::Nothing),
                row![
                    kit::symbol(symbol, style.size, colour),
                    kit::wrapped(style, text).color(colour),
                ]
                .spacing(GAP)
                .height(style.size * 1.5)
                .align_y(Alignment::Center),
            ]
            .spacing(GAP),
        ]
        .spacing(12)
        .into()
    });
    column![progress, problem, sums].into()
}
