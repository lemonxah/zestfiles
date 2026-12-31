use crate::app::duplicates::{Duplicates, DuplicatesMessage, Keep};
use crate::app::message::Message;
use crate::app::pane::Pane;
use crate::app::{App, ids};
use crate::ui::kit::{self, Element, Look, SMALL, nothing};
use crate::ui::spinner::spinner;
use crate::ui::{area, shorten};
use iced::widget::{column, container, row, tooltip};
use iced::{Alignment, Length, Size};
use zestfiles_core::format::{count, size};
use zestfiles_core::keymap::Command;

const WIDE: f32 = 46.0;

pub fn view<'a>(app: &'a App, pane: &'a Pane, list: Element<'a>, room: Size) -> Element<'a> {
    let state = pane.duplicates.as_deref().filter(|_| pane.is_duplicates());
    let Some(state) = state else {
        return column![nothing(), nothing(), list].into();
    };
    let style = app.style;
    column![
        area::space(app, pane, header(app, pane, state, room.width)),
        kit::line(style),
        list
    ]
    .into()
}

fn header<'a>(app: &App, pane: &Pane, state: &Duplicates, width: f32) -> Element<'a> {
    let style = app.style;
    let units = app.config.view.units;
    let tell = |message| Message::Duplicates(pane.id, message);
    let hinted = |text: &str, command| match app.shortcut_text(command) {
        keys if keys.is_empty() => text.to_string(),
        keys => format!("{text} ({keys})"),
    };
    let summary = pane.duplicates_summary();
    let (text, colour) = if state.is_searching() {
        let progress = state.progress;
        let text = if progress.all > 0 {
            format!(
                "Comparing the contents, {} of {}",
                size(progress.read.min(progress.all), units),
                size(progress.all, units)
            )
        } else {
            let files = count(progress.files as usize, "file", "files");
            format!("Looking at {files}")
        };
        (text, style.muted)
    } else if summary.whole > 0 {
        let files = count(summary.whole, "file", "files");
        (format!("Every copy of {files} is selected"), style.danger)
    } else if summary.sets > 0 {
        let files = count(summary.sets, "file", "files");
        let spare = size(summary.spare, units);
        let mut text = format!("{files} with copies, {spare} to free");
        if state.unread() > 0 {
            let unread = count(state.unread() as usize, "item", "items");
            text = format!("{text}, {unread} not read");
        }
        (text, style.muted)
    } else if state.unread() > 0 {
        let unread = count(state.unread() as usize, "item", "items");
        (format!("{unread} not read"), style.muted)
    } else {
        (String::new(), style.muted)
    };
    let select = |label: &'static str, hint: &str, command, keep| {
        let message = (summary.sets > 0).then(|| tell(DuplicatesMessage::Select(keep)));
        let button = kit::text_button(style, label, Look::Flat, message).padding([4, 10]);
        kit::hint(
            style,
            button,
            hinted(hint, command),
            tooltip::Position::Bottom,
        )
    };
    let button = |name, hint: String, message| {
        let button = kit::symbol_button(style, name, style.size, false, Some(tell(message)));
        kit::hint(style, button, hint, tooltip::Position::Bottom)
    };
    let busy: Element<'a> = if state.is_searching() {
        spinner(style.size, style.accent)
    } else {
        nothing()
    };
    let text = container(
        shorten::line(style, text)
            .size(style.size * SMALL)
            .colour(colour),
    )
    .id(ids::duplicates(pane.id))
    .padding([0, 6])
    .width(Length::Fill);
    let busy = container(busy).width(style.size).height(style.size);
    let choices = row![
        select(
            "Select older copies",
            "Select all but the newest file of each group",
            Command::SelectOlderCopies,
            Keep::Newest
        ),
        select(
            "Select newer copies",
            "Select all but the oldest file of each group",
            Command::SelectNewerCopies,
            Keep::Oldest
        ),
    ]
    .spacing(4);
    let controls = row![
        busy,
        button(
            "view-refresh",
            hinted("Search again", Command::Reload),
            DuplicatesMessage::Again
        ),
        button(
            "window-close",
            hinted("Close the list of duplicate files", Command::FindDuplicates),
            DuplicatesMessage::Close
        ),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    let bar: Element<'a> = if width >= style.size * WIDE {
        row![text, choices, controls]
            .spacing(4)
            .align_y(Alignment::Center)
            .into()
    } else {
        column![
            row![text, controls].spacing(4).align_y(Alignment::Center),
            container(choices).clip(true).width(Length::Fill)
        ]
        .spacing(2)
        .into()
    };
    container(bar).padding([4, 8]).into()
}
