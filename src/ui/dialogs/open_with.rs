use super::confirm::items;
use super::frame::{frame, labelled, list_height, unit};
use super::pieces::{choice_button, list};
use super::shorten::shortened;
use crate::app::App;
use crate::app::dialog::{DialogMessage, OpenWithDialog, list_row};
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::kit::{self, Element, GAP, nothing};
use iced::widget::{Column, container, row};
use iced::{Alignment, Length};
use zestfiles_core::apps::App as Program;

const ROWS: usize = 9;

fn program<'a>(app: &App, program: &Program, selected: bool, default: bool) -> Element<'a> {
    let style = app.style;
    let size = (style.size * 1.6).round();
    let icon = program.icon.as_deref().unwrap_or_default();
    let (text, muted) = if selected {
        (style.selection_text, style.selection_text)
    } else {
        (style.text, style.muted)
    };
    let mark: Element<'a> = if default {
        kit::label(style, "Default")
            .size(style.size * kit::SMALL)
            .color(muted)
            .into()
    } else {
        nothing()
    };
    choice_button(
        style,
        row![
            kit::themed(
                app,
                &[icon, "application-x-executable"],
                "application-x-executable",
                size
            ),
            shortened(style, &program.name, style.size, text, Length::Fill),
            mark,
        ]
        .spacing(GAP)
        .align_y(Alignment::Center),
        selected,
        list_row(style.size),
        Some(Message::Dialog(DialogMessage::OpenWithSelect(
            program.id.clone(),
        ))),
    )
    .pointer_only()
    .into()
}

pub fn view<'a>(app: &'a App, open: &'a OpenWithDialog) -> Element<'a> {
    let style = app.style;
    let (known, others) = app.offered_apps(open);
    let default = app.apps.default_for(&open.mime).map(|app| app.id.as_str());
    let custom = !open.command.trim().is_empty();
    let mut rows: Vec<Element<'a>> = Vec::new();
    for (title, programs) in [("Recommended", &known), ("Other applications", &others)] {
        if programs.is_empty() {
            continue;
        }
        rows.push(
            container(kit::small(style, title))
                .padding([0.0, GAP])
                .center_y(list_row(style.size))
                .into(),
        );
        rows.extend(programs.iter().map(|found| {
            let selected = !custom && open.selected.as_deref() == Some(found.id.as_str());
            program(app, found, selected, default == Some(found.id.as_str()))
        }));
    }
    if rows.is_empty() {
        rows.push(
            container(kit::muted(
                style,
                if open.filter.trim().is_empty() {
                    "No applications were found"
                } else {
                    "No application matches"
                },
            ))
            .padding([0.0, GAP])
            .center_y(list_row(style.size))
            .into(),
        );
    }
    let others_height = style.size * 6.0 + 100.0;
    let height = list_height(app, others_height, ROWS) + GAP;
    let ready = custom
        || open
            .selected
            .as_ref()
            .is_some_and(|id| known.iter().chain(&others).any(|app| app.id == *id));
    let kind = zestfiles_core::mime::description(&open.mime);
    let always: Element<'a> = if custom {
        let added = if open.for_folders() {
            "The folders are added after the command"
        } else {
            "The files are added after the command"
        };
        kit::muted(style, added).into()
    } else if open.for_folders() {
        nothing()
    } else {
        kit::check(
            style,
            format!("Always use for this type of file ({kind})"),
            open.make_default,
            |on| Message::Dialog(DialogMessage::OpenWithDefault(on)),
        )
    };
    frame(
        format!("Open {} with", items(app, &open.paths)),
        460.0 * unit(style),
    )
    .part(kit::input(
        style,
        ids::dialog(),
        "Filter applications",
        &open.filter,
        |text| Message::Dialog(DialogMessage::OpenWithFilter(text)),
    ))
    .part(list(
        style,
        Column::with_children(rows).width(Length::Fill),
        height,
    ))
    .part(labelled(
        style,
        "Or run a command",
        kit::input(
            style,
            ids::dialog_part("command"),
            "Command",
            &open.command,
            |text| Message::Dialog(DialogMessage::OpenWithCommand(text)),
        ),
    ))
    .part(always)
    .cancel(app)
    .submit(app, "Open", ready)
    .view(app)
}
