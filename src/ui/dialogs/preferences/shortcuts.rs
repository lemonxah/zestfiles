use super::fixed;
use super::page::Page;
use crate::app::dialog::DialogMessage;
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::dialogs::sheet::{EDGE, shorten, tool};
use crate::ui::kit::{self, Element, GAP, Look, nothing};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row};
use iced::{Alignment, Length};
use zestfiles_core::keymap::{Command, Shortcut};

fn say(message: DialogMessage) -> Message {
    Message::Dialog(message)
}

fn wanted(page: Page<'_>, command: Command) -> Vec<Shortcut> {
    match page.config().keys.get(command.name()) {
        Some(keys) => keys.iter().filter_map(|key| Shortcut::parse(key)).collect(),
        None => command
            .default_keys()
            .iter()
            .filter_map(|key| Shortcut::parse(key))
            .collect(),
    }
}

fn conflicts(
    page: Page<'_>,
    all: &[(Command, Vec<Shortcut>)],
    command: Command,
    wanted: &[Shortcut],
) -> Vec<String> {
    let mut found = Vec::new();
    for shortcut in wanted {
        if let Some(other) = page.app.keymap.command(shortcut)
            && other != command
        {
            found.push(format!("{shortcut} is used by “{}”", other.title()));
            continue;
        }
        for (other, keys) in all {
            if *other != command && keys.contains(shortcut) {
                found.push(format!("{shortcut} does not work for “{}”", other.title()));
            }
        }
        let action = page
            .config()
            .actions
            .iter()
            .find(|action| Shortcut::parse(&action.shortcut).as_ref() == Some(shortcut));
        if let Some(action) = action {
            found.push(format!(
                "{shortcut} is also set for the action “{}”",
                shorten(&action.name, 40)
            ));
        }
    }
    found
}

pub fn top<'a>(page: Page<'a>) -> Element<'a> {
    let style = page.style();
    container(kit::input(
        style,
        ids::setting("filter"),
        "Filter by name or key",
        &page.state.filter,
        |text| say(DialogMessage::PreferencesFilter(text)),
    ))
    .padding(iced::Padding {
        top: 12.0,
        right: EDGE,
        bottom: 0.0,
        left: EDGE,
    })
    .into()
}

pub fn view<'a>(page: Page<'a>) -> Element<'a> {
    let style = page.style();
    let filter = page.state.filter.trim().to_lowercase();
    let all: Vec<(Command, Vec<Shortcut>)> = Command::ALL
        .iter()
        .map(|command| (*command, wanted(page, *command)))
        .collect();
    let rows: Vec<Element<'a>> = all
        .iter()
        .filter_map(|(command, wanted)| {
            let found = filter.is_empty()
                || command.title().to_lowercase().contains(&filter)
                || command.name().contains(&filter)
                || wanted
                    .iter()
                    .any(|key| key.to_string().to_lowercase().contains(&filter));
            found.then(|| entry(page, &all, *command, wanted))
        })
        .collect();
    let fixed = fixed::view(page, &filter);
    let empty = rows.is_empty() && fixed.is_none();
    container(column![
        column(rows),
        if empty {
            kit::wrapped(style, "No command matches")
                .color(style.muted)
                .into()
        } else {
            nothing()
        },
        fixed.unwrap_or_else(nothing),
    ])
    .id(ids::setting("keys"))
    .into()
}

fn entry<'a>(
    page: Page<'a>,
    all: &[(Command, Vec<Shortcut>)],
    command: Command,
    wanted: &[Shortcut],
) -> Element<'a> {
    let style = page.style();
    let name = command.name();
    let recording = page.state.recording == Some(command);
    let changed = page.config().keys.contains_key(name);
    let part = |part: &str, content: Element<'a>| {
        container(content).id(ids::setting(&format!("keys.{name}:{part}")))
    };
    let chip = |text: String, look: Look, message: DialogMessage| {
        kit::push(style, kit::wrapped(style, text), look, Some(say(message))).padding([3, 8])
    };
    let chips: Vec<Element<'a>> = if recording {
        vec![
            chip(
                "Press the new shortcut".into(),
                Look::Selected,
                DialogMessage::Record(None),
            )
            .into(),
        ]
    } else if wanted.is_empty() {
        vec![
            chip(
                "None".into(),
                Look::Flat,
                DialogMessage::Record(Some(command)),
            )
            .into(),
        ]
    } else {
        wanted
            .iter()
            .map(|shortcut| {
                chip(
                    shortcut.to_string(),
                    Look::Outlined,
                    DialogMessage::Record(Some(command)),
                )
                .into()
            })
            .collect()
    };
    let keys = row(chips).spacing(4).wrap().vertical_spacing(4).into();
    let tools = row![
        part(
            "more",
            tool(
                page.app,
                "plus",
                "Add another shortcut",
                Some(say(DialogMessage::RecordAnother(command))),
            )
        ),
        part(
            "reset",
            tool(
                page.app,
                "edit-undo",
                "Use the default",
                changed.then(|| say(DialogMessage::ResetShortcut(command))),
            )
        ),
        part(
            "clear",
            tool(
                page.app,
                "edit-delete",
                "Remove the shortcut",
                (!wanted.is_empty()).then(|| say(DialogMessage::Unbind(command))),
            )
        ),
    ];
    let title = kit::wrapped(style, command.title());
    let line: Element<'a> = if page.stacked {
        column![
            row![title.width(Length::Fill), tools]
                .spacing(GAP)
                .align_y(Alignment::Center),
            part("keys", keys).width(Length::Fill),
        ]
        .spacing(2)
        .into()
    } else {
        row![
            title.width(Length::FillPortion(2)),
            part("keys", keys).width(Length::FillPortion(3)),
            tools,
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .into()
    };
    let conflicts = conflicts(page, all, command, wanted);
    column![
        line,
        if conflicts.is_empty() {
            nothing()
        } else {
            row![
                kit::symbol("warning", style.size * 0.86, style.warning),
                kit::small(style, conflicts.join(". "))
                    .color(style.warning)
                    .wrapping(Wrapping::Word),
            ]
            .spacing(6)
            .into()
        },
    ]
    .padding([4, 0])
    .into()
}
