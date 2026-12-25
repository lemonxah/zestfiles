use super::confirm::items;
use super::frame::{frame, list_height, unit};
use super::pieces::{choice_button, folder_picture, list};
use super::shorten::shortened;
use crate::app::App;
use crate::app::dialog::list_row;
use crate::app::folder_icon::{ChangeIcon, FolderIconMessage, MOST, Page};
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::kit::{self, Element, GAP, Look, nothing};
use iced::widget::{Column, Row, column, container, row, tooltip};
use iced::{Alignment, Length};
use zestfiles_core::nav::Location;

const WIDTH: f32 = 580.0;
const ROWS: usize = 11;

fn say(message: FolderIconMessage) -> Message {
    Message::FolderIcon(message)
}

fn note<'a>(app: &App, text: &'static str) -> Element<'a> {
    container(kit::muted(app.style, text))
        .padding([0.0, GAP])
        .center_y(list_row(app.style.size))
        .into()
}

fn choices<'a>(app: &App, state: &ChangeIcon, names: &[String]) -> Element<'a> {
    let style = app.style;
    let size = (style.size * 3.2).round();
    let current = match state.folders.as_slice() {
        [folder] => app.folder_icons.chosen.get(folder),
        _ => None,
    };
    Row::with_children(names.iter().map(|name| {
        let look = if current == Some(name) {
            Look::Primary
        } else {
            Look::Flat
        };
        let button = kit::push(
            style,
            kit::themed(app, &[name], "folder", size),
            look,
            Some(say(FolderIconMessage::Choose(name.clone()))),
        );
        container(kit::hint(
            style,
            button,
            name.clone(),
            tooltip::Position::Bottom,
        ))
        .id(ids::folder_icon(name))
        .into()
    }))
    .spacing(4)
    .wrap()
    .vertical_spacing(4)
    .into()
}

fn icons<'a>(app: &'a App, state: &'a ChangeIcon) -> Element<'a> {
    let style = app.style;
    let group = |title: &'static str, names: &[String]| -> Element<'a> {
        if names.is_empty() {
            return nothing();
        }
        column![kit::small(style, title), choices(app, state, names)]
            .spacing(4)
            .into()
    };
    let found: Element = match &state.offered {
        None => note(app, "Loading"),
        Some(_) if !state.filter.trim().is_empty() => {
            if state.matching.is_empty() {
                note(app, "No icon matches")
            } else {
                let title = if state.matching.len() == MOST {
                    "Icons of the theme, the first 300"
                } else {
                    "Icons of the theme"
                };
                group(title, &state.matching)
            }
        }
        Some(offered) if offered.all.is_empty() => note(app, "No icon theme was found"),
        Some(offered) => column![
            if offered.colours.is_empty() {
                note(app, "The icon theme has no coloured folders")
            } else {
                group("Colours", &offered.colours)
            },
            group("Folders", &offered.folders),
        ]
        .spacing(GAP * 1.5)
        .into(),
    };
    let height = list_height(app, 44.0 + style.size * 4.0, ROWS);
    column![
        kit::input(
            style,
            ids::dialog(),
            "Filter all icons of the theme",
            &state.filter,
            |text| say(FolderIconMessage::Filter(text)),
        ),
        list(
            style,
            Column::new().push(found).padding(GAP).width(Length::Fill),
            height,
        ),
    ]
    .spacing(GAP)
    .into()
}

fn pictures<'a>(app: &'a App, state: &'a ChangeIcon) -> Element<'a> {
    let style = app.style;
    let size = (style.size * 1.4).round();
    let line = |picture: Element<'a>, name: &'a str, message: FolderIconMessage| -> Element<'a> {
        choice_button(
            style,
            row![
                picture,
                shortened(style, name, style.size, style.text, Length::Fill),
            ]
            .spacing(GAP)
            .align_y(Alignment::Center),
            false,
            list_row(style.size),
            Some(say(message)),
        )
        .into()
    };
    let mut rows: Vec<Element<'a>> = Vec::new();
    match &state.shelf {
        None => rows.push(note(app, "Loading")),
        Some(Err(problem)) => rows.push(super::frame::problem(style, problem.as_str())),
        Some(Ok(shelf)) => {
            rows.extend(shelf.folders.iter().map(|(path, name)| {
                line(
                    folder_picture(app, path, size),
                    name,
                    FolderIconMessage::Browse(path.clone()),
                )
            }));
            rows.extend(shelf.pictures.iter().map(|(path, name)| {
                line(
                    kit::themed(app, &["image-x-generic"], "image", size),
                    name,
                    FolderIconMessage::Picture(path.clone()),
                )
            }));
            if shelf.pictures.is_empty() {
                rows.push(note(app, "No pictures in this folder"));
            }
        }
    }
    let tool = |symbol: &'static str, text: &'static str, to: Option<std::path::PathBuf>| {
        container(kit::hint(
            style,
            kit::symbol_button(
                style,
                symbol,
                style.size * 1.3,
                false,
                to.map(|to| say(FolderIconMessage::Browse(to))),
            ),
            text,
            tooltip::Position::Bottom,
        ))
        .id(ids::dialog_part(symbol))
    };
    let place = Location::Path(state.place.clone()).to_text();
    let height = list_height(app, 44.0 + style.size * 4.0, ROWS);
    column![
        row![
            tool(
                "go-up",
                "Parent folder",
                state.place.parent().map(std::path::Path::to_path_buf)
            ),
            tool("go-home", "Home", Some(app.env.home.clone())),
            shortened(style, &place, style.size, style.text, Length::Fill),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
        list(
            style,
            Column::with_children(rows).width(Length::Fill),
            height,
        ),
    ]
    .spacing(GAP)
    .into()
}

pub fn view<'a>(app: &'a App, state: &'a ChangeIcon) -> Element<'a> {
    let style = app.style;
    let tab = |page: Page, title: &'static str| {
        kit::text_button(
            style,
            title,
            if state.page == page {
                Look::Primary
            } else {
                Look::Flat
            },
            Some(say(FolderIconMessage::Page(page))),
        )
    };
    let chosen = state
        .folders
        .iter()
        .any(|folder| app.folder_icons.chosen.contains_key(folder));
    frame(
        format!("Icon of {}", items(app, &state.folders)),
        WIDTH * unit(style),
    )
    .part(
        row![
            tab(Page::Icons, "Colours and icons"),
            tab(Page::Picture, "Own picture"),
        ]
        .spacing(4)
        .wrap(),
    )
    .part(match state.page {
        Page::Icons => icons(app, state),
        Page::Picture => pictures(app, state),
    })
    .button(
        app,
        "Reset",
        Look::Outlined,
        chosen.then(|| say(FolderIconMessage::Reset)),
    )
    .cancel(app)
    .view(app)
}
