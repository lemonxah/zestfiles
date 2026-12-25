use crate::app::message::{Message, PaneMessage};
use crate::app::pane::{Pane, Period, SearchForm, SearchState};
use crate::app::{App, ids, pane_message, panes};
use crate::ui::anchor::anchor;
use crate::ui::fit::{line_height, shorten};
use crate::ui::keyed::press;
use crate::ui::kit::{
    Element, GAP, Look, SMALL, button_style, check, choice, fade, filled, hint, input, input_style,
    label, muted, nothing, scroll, symbol, symbol_button, text_button, wrapped,
};
use crate::ui::spinner::spinner;
use crate::ui::style::Style;
use crate::ui::toolbar::symbol_size;
use iced::widget::{Id, button, column, container, responsive, row, space, text, tooltip};
use iced::{Alignment, Background, Length, Padding};
use std::fmt;
use zestfiles_core::format::{count, parse_size};
use zestfiles_core::keymap::Command;
use zestfiles_core::search::{Query, TypeFilter};

const EDGE: f32 = 8.0;
const MOST: f32 = 0.7;
const MOST_OPEN: f32 = 0.85;

const KINDS: [(TypeFilter, &str); 9] = [
    (TypeFilter::Any, "Anything"),
    (TypeFilter::Folders, "Folders"),
    (TypeFilter::Files, "Files"),
    (TypeFilter::Documents, "Documents"),
    (TypeFilter::Images, "Images"),
    (TypeFilter::Audio, "Audio"),
    (TypeFilter::Video, "Video"),
    (TypeFilter::Archives, "Archives"),
    (TypeFilter::Code, "Code"),
];

pub fn period_name(period: Period) -> &'static str {
    match period {
        Period::Any => "Any time",
        Period::Hour => "Within an hour",
        Period::Day => "Within a day",
        Period::Week => "Within a week",
        Period::Month => "Within 30 days",
        Period::Year => "Within a year",
        Period::BeforeMonth => "Over 30 days ago",
        Period::BeforeYear => "Over a year ago",
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Named<T>(T, &'static str);

impl<T> fmt::Display for Named<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.1)
    }
}

pub fn view<'a>(app: &'a App, pane: &'a Pane) -> Element<'a> {
    let search = match &pane.search {
        Some(search) => frame(
            app,
            pane,
            responsive(move |size| search_bar(app, pane, search, size))
                .height(Length::Shrink)
                .into(),
        ),
        None => nothing(),
    };
    let filter = match &pane.filter {
        Some(filter) => frame(
            app,
            pane,
            responsive(move |size| filter_bar(app, pane, filter, size.width))
                .height(Length::Shrink)
                .into(),
        ),
        None => nothing(),
    };
    column![search, filter].width(Length::Fill).into()
}

fn frame<'a>(app: &'a App, pane: &'a Pane, content: Element<'a>) -> Element<'a> {
    let style = app.style;
    let elsewhere = app.pane().id != pane.id;
    anchor(
        container(content)
            .padding([6.0, EDGE])
            .width(Length::Fill)
            .style(move |_| filled(style.toolbar)),
    )
    .on_touch(elsewhere.then(|| pane_message(pane.id, PaneMessage::Focus)))
    .into()
}

fn is_tight(style: Style, width: f32) -> bool {
    width < style.size * 9.0
}

fn lead<'a>(style: Style, name: &str, width: f32) -> Element<'a> {
    if is_tight(style, width) {
        return nothing();
    }
    container(symbol(name, symbol_size(style), style.muted))
        .padding(Padding {
            left: 2.0,
            ..Padding::ZERO
        })
        .into()
}

fn close<'a>(app: &App, id: Id, message: Message) -> Element<'a> {
    let style = app.style;
    let shortcut = app.shortcut_text(Command::Cancel);
    let title = if shortcut.is_empty() {
        "Close".to_string()
    } else {
        format!("Close ({shortcut})")
    };
    container(hint(
        style,
        symbol_button(
            style,
            "window-close",
            symbol_size(style),
            false,
            Some(message),
        ),
        title,
        tooltip::Position::Bottom,
    ))
    .id(id)
    .into()
}

fn filter_bar<'a>(app: &'a App, pane: &'a Pane, filter: &'a str, width: f32) -> Element<'a> {
    let style = app.style;
    let id = pane.id;
    let shown = if is_tight(style, width) {
        String::new()
    } else if width < style.size * 18.0 {
        count(pane.len(), "", "").trim_end().to_string()
    } else if pane.is_empty() {
        "No items".to_string()
    } else {
        count(pane.len(), "item", "items")
    };
    row![
        lead(style, "view-filter", width),
        input(
            style,
            ids::filter(id),
            "Filter this folder",
            filter,
            move |text| { pane_message(id, PaneMessage::FilterChanged(text)) }
        ),
        muted(style, shown),
        close(
            app,
            ids::close_filter(id),
            pane_message(id, PaneMessage::FilterClosed)
        ),
    ]
    .spacing(GAP)
    .align_y(Alignment::Center)
    .into()
}

fn change(pane: &Pane, query: &Query, edit: impl FnOnce(&mut Query)) -> Message {
    let mut query = query.clone();
    edit(&mut query);
    pane_message(pane.id, PaneMessage::SearchEdited(Box::new(query)))
}

fn change_form(pane: &Pane, form: &SearchForm, edit: impl FnOnce(&mut SearchForm)) -> Message {
    let mut form = form.clone();
    edit(&mut form);
    pane_message(pane.id, PaneMessage::SearchForm(Box::new(form)))
}

fn has_status(search: &SearchState) -> bool {
    let asked = !search.query.text.is_empty() || panes::filters(&search.query);
    search.running || (asked && search.problem.is_none())
}

fn status<'a>(style: Style, search: &SearchState) -> Element<'a> {
    let text = match (search.found, search.running) {
        _ if !has_status(search) => String::new(),
        (0, true) => "Searching".into(),
        (0, false) => "Nothing found".into(),
        (found, _) => count(found, "found", "found"),
    };
    let mark = if search.running {
        spinner(style.size, style.accent)
    } else {
        space().width(0).height(style.size).into()
    };
    row![mark, muted(style, text)]
        .spacing(6)
        .align_y(Alignment::Center)
        .into()
}

fn toggle<'a>(
    style: Style,
    title: &'static str,
    about: &'static str,
    on: bool,
    open: bool,
    room: f32,
    message: Message,
) -> Element<'a> {
    let (title, _) = shorten(style, title, room - 32.0);
    let face = text(title)
        .size(style.size)
        .font(style.font)
        .wrapping(text::Wrapping::None);
    let content = press(style, face, Some(message))
        .padding([6, 10])
        .style(move |_, status| {
            let mut look = button_style(style, Look::Flat, status);
            if on {
                look.background = Some(Background::Color(fade(style.accent, 0.16)));
                look.text_color = style.accent;
            } else if open {
                look.background = Some(Background::Color(fade(style.text, 0.08)));
            } else if status == button::Status::Active {
                look.text_color = style.muted;
            }
            look
        });
    hint(style, content, about, tooltip::Position::Bottom).into()
}

fn has_filters(app: &App, search: &SearchState) -> bool {
    let query = &search.query;
    query.case_sensitive
        || query.regex
        || query.hidden != app.config.view.show_hidden
        || panes::filters(query)
}

fn toggles<'a>(app: &App, pane: &'a Pane, search: &'a SearchState, room: f32) -> [Element<'a>; 3] {
    let style = app.style;
    let SearchState { query, form, .. } = search;
    let behind = has_filters(app, search);
    [
        toggle(
            style,
            "Contents",
            "Search inside files",
            query.contents,
            false,
            room,
            change(pane, query, |query| query.contents = !query.contents),
        ),
        toggle(
            style,
            "Subfolders",
            "Search in subfolders",
            query.recursive,
            false,
            room,
            change(pane, query, |query| query.recursive = !query.recursive),
        ),
        toggle(
            style,
            "Filters",
            if form.open {
                "Hide filters"
            } else {
                "Show filters"
            },
            behind,
            form.open,
            room,
            change_form(pane, form, |form| form.open = !form.open),
        ),
    ]
}

fn search_bar<'a>(
    app: &'a App,
    pane: &'a Pane,
    search: &'a SearchState,
    size: iced::Size,
) -> Element<'a> {
    let style = app.style;
    let SearchState {
        query,
        form,
        problem,
        ..
    } = search;
    let wide = size.width > style.size * 46.0;
    let place = match (query.contents, query.regex) {
        (true, false) => "Text in files",
        (false, false) => "Name",
        (_, true) => "Regular expression",
    };
    let line =
        |children: Vec<Element<'a>>| row(children).spacing(4).align_y(Alignment::Center).into();
    let (beside, below): (Element<'a>, Element<'a>) = if wide {
        let [contents, subfolders, filters] = toggles(app, pane, search, size.width);
        (
            line(vec![
                status(style, search),
                space().width(4).into(),
                contents,
                subfolders,
                filters,
            ]),
            nothing(),
        )
    } else {
        let mut parts = Vec::from(toggles(app, pane, search, size.width));
        parts.push(if has_status(search) {
            container(status(style, search)).padding([0.0, 4.0]).into()
        } else {
            nothing()
        });
        (
            nothing(),
            container(
                row(parts)
                    .spacing(4)
                    .align_y(Alignment::Center)
                    .wrap()
                    .vertical_spacing(4),
            )
            .padding(Padding {
                top: 6.0,
                ..Padding::ZERO
            })
            .into(),
        )
    };
    let field = input(
        style,
        ids::search(pane.id),
        place,
        &query.text,
        move |text| change(pane, query, |query| query.text = text),
    );
    let filters = if form.open {
        container(options(app, pane, search))
            .padding(Padding {
                top: 8.0,
                bottom: 4.0,
                left: 4.0,
                ..Padding::ZERO
            })
            .width(Length::Fill)
            .into()
    } else {
        nothing()
    };
    let bad_size = [&form.least, &form.most]
        .iter()
        .any(|text| is_bad_size(text));
    let problem = match problem {
        Some(problem) => Some(problem.clone()),
        None if bad_size => Some("Sizes are written like 500 KB or 1.5 GB".into()),
        None => None,
    };
    let problem = match problem {
        Some(problem) => container(
            wrapped(style, problem)
                .size(style.size * SMALL)
                .color(style.danger),
        )
        .padding(Padding {
            top: 6.0,
            left: 4.0,
            ..Padding::ZERO
        })
        .into(),
        None => nothing(),
    };
    let most = if form.open { MOST_OPEN } else { MOST };
    let room = (size.height * most - line_height(style) - 14.0).max(0.0);
    column![
        row![
            lead(style, "edit-find", size.width),
            field,
            beside,
            close(
                app,
                ids::close_search(pane.id),
                pane_message(pane.id, PaneMessage::SearchClosed)
            ),
        ]
        .spacing(GAP)
        .align_y(Alignment::Center),
        container(scroll(style, column![below, problem, filters]).spacing(0)).max_height(room),
    ]
    .width(Length::Fill)
    .into()
}

fn is_bad_size(text: &str) -> bool {
    !text.trim().is_empty() && parse_size(text).is_none()
}

fn size_input<'a>(
    style: Style,
    id: Id,
    hint: &str,
    value: &str,
    edited: impl Fn(String) -> Message + 'a,
) -> Element<'a> {
    let bad = is_bad_size(value);
    input(style, id, hint, value, edited)
        .width(style.size * 6.5)
        .style(move |_, status| {
            let mut look = input_style(style, status);
            if bad {
                look.border.color = style.danger;
            }
            look
        })
        .into()
}

fn options<'a>(app: &'a App, pane: &'a Pane, search: &'a SearchState) -> Element<'a> {
    let style = app.style;
    let SearchState { query, form, .. } = search;
    let kinds: Vec<_> = KINDS
        .iter()
        .map(|(kind, name)| Named(*kind, name))
        .collect();
    let kind = kinds.iter().find(|named| named.0 == query.kind).copied();
    let periods: Vec<_> = Period::ALL
        .iter()
        .map(|period| Named(*period, period_name(*period)))
        .collect();
    let period = Named(form.period, period_name(form.period));
    let group = |name: &'static str, content: Element<'a>| -> Element<'a> {
        row![muted(style, name), content]
            .spacing(GAP)
            .align_y(Alignment::Center)
            .into()
    };
    let used = has_filters(app, search) || !form.least.is_empty() || !form.most.is_empty();
    let id = pane.id;
    let reset = text_button(
        style,
        "Reset filters",
        Look::Flat,
        used.then_some(Message::Pane(id, PaneMessage::SearchReset)),
    );
    row![
        check(style, "Match case", query.case_sensitive, move |on| {
            change(pane, query, |query| query.case_sensitive = on)
        }),
        check(style, "Regular expression", query.regex, move |on| {
            change(pane, query, |query| query.regex = on)
        }),
        check(style, "Hidden files", query.hidden, move |on| {
            change(pane, query, |query| query.hidden = on)
        }),
        group(
            "Kind",
            container(choice(style, kinds, kind, move |named| {
                change(pane, query, |query| query.kind = named.0)
            }))
            .id(ids::kind(id))
            .into()
        ),
        group(
            "Changed",
            container(choice(style, periods, Some(period), move |named| {
                change_form(pane, form, |form| form.period = named.0)
            }))
            .id(ids::changed(id))
            .into()
        ),
        group(
            "Size",
            row![
                size_input(
                    style,
                    ids::least_size(id),
                    "At least",
                    &form.least,
                    move |text| change_form(pane, form, |form| form.least = text)
                ),
                label(style, "–").color(style.muted),
                size_input(
                    style,
                    ids::most_size(id),
                    "At most",
                    &form.most,
                    move |text| change_form(pane, form, |form| form.most = text)
                ),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        ),
        reset,
    ]
    .spacing(16)
    .align_y(Alignment::Center)
    .wrap()
    .vertical_spacing(8)
    .into()
}
