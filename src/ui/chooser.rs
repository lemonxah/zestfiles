use crate::app::chooser::{Chooser, ChooserMessage};
use crate::app::message::Message;
use crate::app::{App, TOOLBAR_HEIGHT, ids};
use crate::ui::kit::{self, Element, GAP, Look, filled, nothing};
use crate::ui::style::Style;
use crate::ui::{fit, shorten};
use iced::widget::{Column, Row, column, container, row};
use iced::{Alignment, Length, Padding};
use zestfiles_core::chooser::{Choice, Mode};
use zestfiles_core::entry::display_name;

const EDGE: f32 = 12.0;

#[derive(Clone, PartialEq)]
struct Pick {
    value: String,
    label: String,
}

impl std::fmt::Display for Pick {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.label)
    }
}

fn say(message: ChooserMessage) -> Message {
    Message::Chooser(message)
}

fn list<'a>(
    style: Style,
    entries: impl Iterator<Item = (String, String)>,
    chosen: &str,
    widest: f32,
    wide: bool,
    change: impl Fn(String) -> Message + 'a,
) -> Element<'a> {
    let picks: Vec<Pick> = entries
        .map(|(value, label)| Pick {
            value,
            label: fit::shorten(style, &label, widest - style.size * 1.5 - 28.0).0,
        })
        .collect();
    let current = picks.iter().find(|pick| pick.value == chosen).cloned();
    let change = move |pick: Pick| change(pick.value);
    if wide {
        kit::wide_choice(style, picks, current, change)
    } else {
        kit::choice(style, picks, current, change)
    }
}

fn name<'a>(app: &'a App, chooser: &'a Chooser) -> Element<'a> {
    let style = app.style;
    row![
        kit::label(style, "Name"),
        kit::input(
            style,
            ids::chooser("name"),
            "Name of the file",
            &chooser.name,
            |text| say(ChooserMessage::Name(text)),
        )
        .on_submit(say(ChooserMessage::Accept)),
    ]
    .spacing(GAP)
    .align_y(Alignment::Center)
    .into()
}

fn files<'a>(style: Style, chooser: &Chooser) -> Element<'a> {
    let names: Vec<String> = chooser
        .request
        .files
        .iter()
        .map(|name| display_name(name.as_ref()))
        .collect();
    shorten::line(style, format!("Files: {}", names.join(", ")))
        .lines(2)
        .width(Length::Fill)
        .into()
}

fn choice<'a>(style: Style, index: usize, choice: &Choice, value: &str, room: f32) -> Element<'a> {
    let change = move |value| say(ChooserMessage::Choice(index, value));
    let content = if choice.options.is_empty() {
        let label = fit::shorten(style, &choice.label, room - style.size * 1.2 - GAP).0;
        kit::check(style, label, value == "true", move |on| {
            change(on.to_string())
        })
    } else {
        let label = fit::shorten(style, &choice.label, room * 0.45).0;
        row![
            kit::label(style, label),
            list(
                style,
                choice.options.iter().cloned(),
                value,
                room * 0.5,
                false,
                change,
            ),
        ]
        .spacing(GAP)
        .align_y(Alignment::Center)
        .into()
    };
    container(content)
        .id(ids::chooser(&format!("choice:{}", choice.id)))
        .into()
}

fn choices<'a>(app: &App, chooser: &Chooser, room: f32) -> Element<'a> {
    let style = app.style;
    let line = fit::line_height(style) + 12.0;
    let around = TOOLBAR_HEIGHT + 2.0 * line + 5.0 * GAP;
    let choices = chooser
        .request
        .choices
        .iter()
        .zip(&chooser.values)
        .enumerate()
        .map(|(index, (shown, value))| choice(style, index, shown, value, room - EDGE));
    let all = Row::with_children(choices)
        .spacing(EDGE * 1.5)
        .align_y(Alignment::Center)
        .wrap()
        .vertical_spacing(GAP);
    container(kit::scroll(
        style,
        container(all)
            .width(Length::Fill)
            .padding(Padding::ZERO.right(EDGE)),
    ))
    .max_height(((app.window.height - around) * 0.35).max(line))
    .into()
}

pub fn is_short(app: &App) -> bool {
    app.chooser.is_some() && app.window.height < app.style.size * 22.0
}

pub fn view(app: &App) -> Element<'_> {
    let Some(chooser) = &app.chooser else {
        return nothing();
    };
    let style = app.style;
    let request = &chooser.request;
    let room = (app.window.width - EDGE * 2.0).max(1.0);
    let narrow = room < style.size * 48.0;
    let (accept, width) = fit::shorten(style, request.accept(), room * 0.35);
    let buttons = width + fit::width(style, "Cancel") + 4.0 * EDGE + 2.0 * GAP;
    let problem = chooser.problem.as_ref().map(|problem| {
        let text: Element<'_> = if shorten::is_sentence(problem) {
            kit::wrapped(style, shorten::tidy(problem.as_str().into()))
                .color(style.danger)
                .width(Length::Fill)
                .into()
        } else {
            shorten::name(style, problem.as_str())
                .colour(style.danger)
                .lines(3)
                .width(Length::Fill)
                .into()
        };
        Element::from(container(text).id(ids::chooser("problem")))
    });
    let title = || {
        shorten::line(style, request.title())
            .colour(style.muted)
            .width(Length::Fill)
            .into()
    };
    let filter = (!request.filters.is_empty()).then(|| {
        let beside = room - buttons - 2.0;
        let widest = if narrow {
            beside
        } else {
            beside.min(room * 0.4)
        };
        let picker = list(
            style,
            request
                .filters
                .iter()
                .enumerate()
                .map(|(index, filter)| (index.to_string(), filter.name.clone())),
            &chooser.filter.to_string(),
            widest,
            narrow,
            |index| say(ChooserMessage::Filter(index.parse().unwrap_or_default())),
        );
        Element::from(container(picker).id(ids::chooser("filter")))
    });
    let (above, first, second) = match filter {
        Some(filter) if narrow => (problem, filter, None),
        None if narrow => (problem, title(), None),
        filter => (None, problem.unwrap_or_else(title), filter),
    };
    let last = Row::new()
        .push(container(first).width(Length::Fill))
        .push(second)
        .push(
            container(kit::text_button(
                style,
                "Cancel",
                Look::Outlined,
                Some(say(ChooserMessage::Cancel)),
            ))
            .id(ids::chooser("cancel")),
        )
        .push(
            container(kit::text_button(
                style,
                accept,
                Look::Primary,
                app.can_accept().then(|| say(ChooserMessage::Accept)),
            ))
            .id(ids::chooser("accept")),
        )
        .spacing(GAP)
        .align_y(Alignment::Center);
    let body = Column::new()
        .push(match request.mode {
            Mode::Save => Some(name(app, chooser)),
            Mode::SaveFiles => Some(files(style, chooser)),
            Mode::Open | Mode::Folder => None,
        })
        .push((!request.choices.is_empty()).then(|| choices(app, chooser, room)))
        .push(above)
        .push(last)
        .spacing(GAP);
    column![
        kit::line(style),
        container(body)
            .id(ids::chooser("bar"))
            .width(Length::Fill)
            .padding([GAP + 2.0, EDGE])
            .style(move |_| filled(style.toolbar)),
    ]
    .into()
}
