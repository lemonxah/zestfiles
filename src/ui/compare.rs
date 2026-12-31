use crate::app::compare::{CompareMessage, Comparing};
use crate::app::message::Message;
use crate::app::{App, Tab, ids};
use crate::ui::kit::{self, Element, Look, SMALL, nothing};
use crate::ui::spinner::spinner;
use crate::ui::style::Style;
use crate::ui::{area, shorten};
use iced::widget::{column, container, row, tooltip};
use iced::{Alignment, Color, Length};
use zestfiles_core::compare::{Counts, Mark, Side};
use zestfiles_core::format::{count, size};
use zestfiles_core::keymap::Command;

const WIDE: f32 = 62.0;

pub fn sign(mark: Mark) -> &'static str {
    match mark {
        Mark::Only => "+",
        Mark::Newer => "N",
        Mark::Older => "O",
        Mark::Unlike => "≠",
        Mark::Inside(_) => "…",
    }
}

pub fn colour(style: Style, mark: Mark) -> Color {
    match mark {
        Mark::Only => style.success,
        Mark::Newer | Mark::Inside(_) => style.accent,
        Mark::Older => style.muted,
        Mark::Unlike => style.warning,
    }
}

pub fn words(mark: Mark) -> String {
    match mark {
        Mark::Only => "only on this side".into(),
        Mark::Newer => "newer than on the other side".into(),
        Mark::Older => "older than on the other side".into(),
        Mark::Unlike => "different on the other side".into(),
        Mark::Inside(inside) => {
            let differences = count(inside, "difference", "differences");
            format!("{differences} inside")
        }
    }
}

fn summary(app: &App, comparing: &Comparing, counts: Option<Counts>) -> (String, Color) {
    let style = app.style;
    let units = app.config.view.units;
    if comparing.is_running() && comparing.result.is_none() {
        let progress = comparing.progress;
        let text = if progress.all > 0 {
            format!(
                "Comparing the contents, {} of {}",
                size(progress.read.min(progress.all), units),
                size(progress.all, units)
            )
        } else {
            let items = count(progress.items as usize, "item", "items");
            format!("Comparing {items}")
        };
        return (text, style.muted);
    }
    if let Some(problem) = &comparing.problem {
        return (problem.clone(), style.danger);
    }
    let (Some(counts), Some(result)) = (counts, &comparing.result) else {
        return (String::new(), style.muted);
    };
    let mut parts = Vec::new();
    let mut part = |number: usize, text: &str| {
        if number > 0 {
            parts.push(format!("{} {text}", count(number, "", "").trim()));
        }
    };
    part(counts.only[0], "only left");
    part(counts.only[1], "only right");
    part(counts.newer[0], "newer left");
    part(counts.newer[1], "newer right");
    part(counts.unlike, "different");
    part(result.unread as usize, "not read");
    if counts.is_empty() {
        parts.insert(0, "No differences".into());
    }
    (parts.join(", "), style.muted)
}

pub fn bar<'a>(app: &'a App, tab: &'a Tab, width: f32) -> Element<'a> {
    let Some(comparing) = tab.comparison.as_deref() else {
        return nothing();
    };
    let style = app.style;
    let tell = |message| Message::Compare(tab.id, message);
    let hinted = |text: &str, command| match app.shortcut_text(command) {
        keys if keys.is_empty() => text.to_string(),
        keys => format!("{text} ({keys})"),
    };
    let counts = tab.compared_counts();
    let (text, colour) = summary(app, comparing, counts);
    let copies = |from: Side| {
        let counts = counts.unwrap_or_default();
        let side = from as usize;
        counts.only[side] > 0 || comparing.newer && counts.newer[side] > 0
    };
    let copy = |label: &'static str, hint: &str, command, from| {
        let message = copies(from).then(|| tell(CompareMessage::CopyFrom(from)));
        let button = kit::text_button(style, label, Look::Flat, message).padding([4, 10]);
        let hint = hinted(hint, command);
        kit::hint(style, button, hint, tooltip::Position::Bottom)
    };
    let button = |name, hint: String, message| {
        let button = kit::symbol_button(style, name, style.size, false, Some(tell(message)));
        kit::hint(style, button, hint, tooltip::Position::Bottom)
    };
    let id = tab.id;
    let toggle =
        move |change: fn(bool) -> CompareMessage| move |on| Message::Compare(id, change(on));
    let busy: Element<'a> = if comparing.is_running() {
        spinner(style.size, style.accent)
    } else {
        nothing()
    };
    let text = container(
        shorten::line(style, text)
            .size(style.size * SMALL)
            .colour(colour),
    )
    .id(ids::comparison())
    .padding([0, 6])
    .width(Length::Fill);
    let choices = row![
        kit::check(
            style,
            "Only differences",
            comparing.only,
            toggle(CompareMessage::Only)
        ),
        kit::check(
            style,
            "Replace older files",
            comparing.newer,
            toggle(CompareMessage::Newer)
        ),
    ]
    .spacing(12)
    .align_y(Alignment::Center);
    let copying = row![
        copy(
            "Copy to left",
            "Copy what is missing on the left side from the right side",
            Command::CopyMissingLeft,
            Side::Right
        ),
        copy(
            "Copy to right",
            "Copy what is missing on the right side from the left side",
            Command::CopyMissingRight,
            Side::Left
        ),
    ]
    .spacing(4);
    let controls = row![
        container(busy).width(style.size).height(style.size),
        button(
            "view-refresh",
            hinted("Compare again", Command::Reload),
            CompareMessage::Again
        ),
        button(
            "window-close",
            hinted("Stop comparing", Command::CompareSides),
            CompareMessage::Close
        ),
    ]
    .spacing(4)
    .align_y(Alignment::Center);
    let content: Element<'a> = if width >= style.size * WIDE {
        row![text, choices, copying, controls]
            .spacing(12)
            .align_y(Alignment::Center)
            .into()
    } else {
        column![
            row![text, controls].spacing(4).align_y(Alignment::Center),
            row![copying, choices]
                .spacing(12)
                .align_y(Alignment::Center)
                .wrap()
        ]
        .spacing(2)
        .into()
    };
    column![
        area::comparison(app, container(content).padding([4, 8])),
        kit::line(style)
    ]
    .into()
}
