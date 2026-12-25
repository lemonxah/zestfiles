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
use crate::ui::searchnotes;
use crate::ui::spinner::spinner;
use crate::ui::style::Style;
use crate::ui::toolbar::symbol_size;
use iced::widget::{Id, button, column, container, responsive, row, space, text, tooltip};
use iced::{Alignment, Background, Length, Padding};
use std::fmt;
use zestfiles_core::format::count;
use zestfiles_core::keymap::Command;
use zestfiles_core::search::{Query, Scope, TypeFilter, is_bad_date, is_bad_size};

const EDGE: f32 = 8.0;
const MOST: f32 = 0.7;
const MOST_OPEN: f32 = 0.85;

const KINDS: [(TypeFilter, &str); 10] = [
    (TypeFilter::Any, "Anything"),
    (TypeFilter::Folders, "Folders"),
    (TypeFilter::Files, "Files"),
    (TypeFilter::Documents, "Documents"),
    (TypeFilter::Images, "Images"),
    (TypeFilter::Audio, "Audio"),
    (TypeFilter::Video, "Video"),
    (TypeFilter::Archives, "Archives"),
    (TypeFilter::Code, "Code"),
    (TypeFilter::Endings, "Name endings"),
];

pub fn kind_name(kind: TypeFilter) -> &'static str {
    KINDS
        .iter()
        .find(|(known, _)| *known == kind)
        .map_or("", |(_, name)| name)
}

pub fn scope_name(scope: Scope) -> &'static str {
    match scope {
        Scope::Folder => "This folder",
        Scope::Home => "Home",
        Scope::Everywhere => "Everywhere",
    }
}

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
        Period::Between => "Between dates",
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
    let asked = search.is_asking();
    search.running || (asked && search.problem.is_none())
}

fn status<'a>(style: Style, pane: &Pane, search: &SearchState) -> Element<'a> {
    let text = match (pane.found(search), search.running) {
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

fn places<'a>(style: Style, pane: &'a Pane, search: &SearchState) -> Element<'a> {
    let scopes: Vec<_> = Scope::ALL
        .iter()
        .map(|scope| Named(*scope, scope_name(*scope)))
        .collect();
    let shown = Named(search.scope, scope_name(search.scope));
    container(choice(style, scopes, Some(shown), move |named| {
        searchnotes::switch(pane, named.0)
    }))
    .id(ids::scope(pane.id))
    .into()
}

fn toggles<'a>(app: &App, pane: &'a Pane, search: &'a SearchState, room: f32) -> [Element<'a>; 4] {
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
        if search.scope == Scope::Everywhere {
            nothing()
        } else {
            toggle(
                style,
                "Subfolders",
                "Search in subfolders",
                query.recursive,
                false,
                room,
                change(pane, query, |query| query.recursive = !query.recursive),
            )
        },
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
        places(style, pane, search),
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
    let wide = size.width > style.size * 58.0;
    let roomy = size.width > style.size * 74.0;
    let place = match (query.contents, query.regex) {
        (true, false) => "Text in files",
        (false, false) => "Name",
        (_, true) => "Regular expression",
    };
    let line =
        |children: Vec<Element<'a>>| row(children).spacing(4).align_y(Alignment::Center).into();
    let (beside, below): (Option<Element<'a>>, Element<'a>) = if wide {
        let [contents, subfolders, filters, scope] = toggles(app, pane, search, size.width);
        (
            Some(line(vec![
                status(style, pane, search),
                space().width(4).into(),
                contents,
                subfolders,
                filters,
                scope,
            ])),
            nothing(),
        )
    } else {
        let [contents, subfolders, filters, scope] = toggles(app, pane, search, size.width);
        let found = if has_status(search) {
            container(status(style, pane, search))
                .padding([0.0, 4.0])
                .into()
        } else {
            nothing()
        };
        let parts = vec![contents, subfolders, filters, found, scope];
        (
            None,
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
    let (name_beside, name_below) = match query.contents.then(|| name_input(style, pane, query)) {
        Some(name) if roomy => (Some(name), nothing()),
        Some(name) => (
            None,
            container(name)
                .padding(Padding {
                    top: 6.0,
                    left: if is_tight(style, size.width) {
                        0.0
                    } else {
                        2.0 + symbol_size(style) + GAP
                    },
                    ..Padding::ZERO
                })
                .into(),
        ),
        None => (None, nothing()),
    };
    let notes = match searchnotes::view(app, pane, search) {
        Some(notes) => container(notes)
            .padding(Padding {
                top: 6.0,
                left: 4.0,
                ..Padding::ZERO
            })
            .into(),
        None => nothing(),
    };
    let save = (size.width >= style.size * 18.0).then(|| save_button(app, pane, search));
    let mut bar = vec![lead(style, "edit-find", size.width), field.into()];
    bar.extend(name_beside.into_iter().chain(beside).chain(save));
    bar.push(close(
        app,
        ids::close_search(pane.id),
        pane_message(pane.id, PaneMessage::SearchClosed),
    ));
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
    let problem = problem
        .clone()
        .or_else(|| form.problem(query.kind).map(str::to_string));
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
        row(bar).spacing(GAP).align_y(Alignment::Center),
        container(scroll(style, column![name_below, below, problem, notes, filters]).spacing(0))
            .max_height(room),
    ]
    .width(Length::Fill)
    .into()
}

fn name_input<'a>(style: Style, pane: &'a Pane, query: &'a Query) -> Element<'a> {
    input(
        style,
        ids::file_name(pane.id),
        if query.regex {
            "Regular expression for the name"
        } else {
            "Name of the file"
        },
        &query.name,
        move |text| change(pane, query, |query| query.name = text),
    )
    .into()
}

fn save_button<'a>(app: &App, pane: &Pane, search: &SearchState) -> Element<'a> {
    let style = app.style;
    let message = search
        .is_asking()
        .then_some(Message::Command(Command::SaveSearch));
    container(hint(
        style,
        symbol_button(style, "bookmark-new", symbol_size(style), false, message),
        Command::SaveSearch.title(),
        tooltip::Position::Bottom,
    ))
    .id(ids::save_search(pane.id))
    .into()
}

fn form_input<'a>(
    style: Style,
    id: Id,
    (hint, width): (&str, f32),
    value: &str,
    bad: bool,
    edited: impl Fn(String) -> Message + 'a,
) -> Element<'a> {
    input(style, id, hint, value, edited)
        .width(style.size * width)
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
    let used = has_filters(app, search)
        || *form
            != SearchForm {
                open: form.open,
                ..SearchForm::default()
            };
    let id = pane.id;
    let endings = if query.kind == TypeFilter::Endings {
        form_input(
            style,
            ids::endings(id),
            ("jpg, png, tar.gz", 11.0),
            &form.endings,
            false,
            move |text| change_form(pane, form, |form| form.endings = text),
        )
    } else {
        nothing()
    };
    let dates = if form.period == Period::Between {
        row![
            form_input(
                style,
                ids::first_date(id),
                ("2026-01-31", 7.5),
                &form.from,
                is_bad_date(&form.from),
                move |text| change_form(pane, form, |form| form.from = text),
            ),
            label(style, "–").color(style.muted),
            form_input(
                style,
                ids::last_date(id),
                ("2026-12-31", 7.5),
                &form.to,
                is_bad_date(&form.to),
                move |text| change_form(pane, form, |form| form.to = text),
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .into()
    } else {
        nothing()
    };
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
            row![
                container(choice(style, kinds, kind, move |named| {
                    change(pane, query, |query| query.kind = named.0)
                }))
                .id(ids::kind(id)),
                endings
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        ),
        group(
            "Changed",
            row![
                container(choice(style, periods, Some(period), move |named| {
                    change_form(pane, form, |form| form.period = named.0)
                }))
                .id(ids::changed(id)),
                dates
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .into()
        ),
        group(
            "Size",
            row![
                form_input(
                    style,
                    ids::least_size(id),
                    ("At least", 6.5),
                    &form.least,
                    is_bad_size(&form.least),
                    move |text| change_form(pane, form, |form| form.least = text)
                ),
                label(style, "–").color(style.muted),
                form_input(
                    style,
                    ids::most_size(id),
                    ("At most", 6.5),
                    &form.most,
                    is_bad_size(&form.most),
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
