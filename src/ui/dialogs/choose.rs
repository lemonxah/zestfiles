use super::confirm::items;
use super::frame::{frame, is_narrow, list_height, problem_maybe, unit};
use super::pieces::{choice_button, folder_picture, list};
use super::shorten::shortened;
use crate::app::App;
use crate::app::dialog::{ChooseFolder, ChooseFor, DialogMessage, list_row};
use crate::app::ids;
use crate::app::message::{DropAction, Message};
use crate::ui::area::group;
use crate::ui::keyed::Press;
use crate::ui::kit::{self, Element, GAP};
use iced::widget::{Column, container, row, tooltip};
use iced::{Alignment, Length};
use std::path::{Path, PathBuf};
use zestfiles_core::nav::Location;

const ROWS: usize = 10;
const WIDTH: f32 = 580.0;

fn go(folder: &Path) -> Message {
    Message::Dialog(DialogMessage::ChooseFolder(folder.to_path_buf()))
}

fn folder<'a>(app: &App, path: &Path, title: &str, current: bool) -> Press<'a> {
    let style = app.style;
    let colour = if current {
        style.selection_text
    } else {
        style.text
    };
    choice_button(
        style,
        row![
            folder_picture(app, path, (style.size * 1.4).round()),
            shortened(style, title, style.size, colour, Length::Fill),
        ]
        .spacing(GAP)
        .align_y(Alignment::Center),
        current,
        list_row(style.size),
        Some(go(path)),
    )
}

fn inside(path: &Path) -> Message {
    Message::Dialog(DialogMessage::ChooseInside(path.to_path_buf()))
}

fn places(app: &App) -> Vec<(PathBuf, String)> {
    let mut places = vec![(app.env.home.clone(), "Home".to_string())];
    let named = app.sidebar.places.iter().map(|place| {
        (
            place.path.clone(),
            Location::Path(place.path.clone()).title(&app.env.home),
        )
    });
    let bookmarks = app
        .sidebar
        .bookmarks
        .iter()
        .filter_map(|bookmark| Some((bookmark.path()?, bookmark.title())));
    let drives = app
        .sidebar
        .devices
        .iter()
        .filter(|(device, _)| !device.system)
        .filter_map(|(device, _)| Some((device.mount.clone()?, device.label.clone())));
    for (path, title) in named.chain(bookmarks).chain(drives) {
        if places.iter().all(|(known, _)| *known != path) {
            places.push((path, title));
        }
    }
    let root = PathBuf::from("/");
    if places.iter().all(|(known, _)| *known != root) {
        places.push((root, "File system".into()));
    }
    places
}

pub fn view<'a>(app: &'a App, choose: &'a ChooseFolder) -> Element<'a> {
    let style = app.style;
    let (title, action) = match &choose.purpose {
        ChooseFor::Transfer { action, paths } => {
            let verb = match action {
                DropAction::Copy => "Copy",
                DropAction::Move => "Move",
                DropAction::Link => "Link",
            };
            (
                format!("{verb} {} to", items(app, paths)),
                format!("{verb} here"),
            )
        }
        ChooseFor::Extract(archives) => (
            format!("Extract {} to", items(app, archives)),
            "Extract here".to_string(),
        ),
    };
    let current = Location::Path(choose.folder.clone()).to_text();
    let address = choose.address.as_deref().unwrap_or(&current);
    let tool = |symbol: &'static str, text: &'static str, message: Option<Message>| {
        container(kit::hint(
            style,
            kit::symbol_button(style, symbol, style.size * 1.3, false, message),
            text,
            tooltip::Position::Bottom,
        ))
        .id(ids::dialog_part(symbol))
    };
    let top = row![
        tool("go-up", "Parent folder", choose.folder.parent().map(go)),
        tool("go-home", "Home", Some(go(&app.env.home))),
        kit::input(style, ids::dialog(), "Folder", address, |text| {
            Message::Dialog(DialogMessage::Text(text))
        }),
        tool(
            "folder-new",
            "New folder",
            choose
                .writable
                .then_some(Message::Dialog(DialogMessage::ChooseNewFolder)),
        ),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    let height = list_height(app, 44.0 + style.size * 2.0, ROWS) + GAP;
    let shortcuts = Column::with_children(
        places(app)
            .iter()
            .map(|(path, title)| folder(app, path, title, *path == choose.folder).into()),
    );
    let mut rows: Vec<Element<'a>> = choose
        .folders
        .iter()
        .enumerate()
        .map(|(index, (path, title))| {
            let row = folder(app, path, title, false).by_key(inside(path));
            if index == 0 {
                row.id(ids::dialog_part("first")).into()
            } else {
                row.into()
            }
        })
        .collect();
    if rows.is_empty() {
        rows.push(
            container(kit::muted(
                style,
                if choose.listing {
                    "Loading"
                } else {
                    "No folders"
                },
            ))
            .padding([0.0, GAP])
            .center_y(list_row(style.size))
            .into(),
        );
    }
    let share = if is_narrow(app, WIDTH) { 4 } else { 2 };
    let lists = row![
        container(group(
            kit::scroll(style, shortcuts).id(ids::dialog_part("places")),
        ))
        .width(Length::FillPortion(share))
        .height(height)
        .padding([4, 0]),
        container(group(list(
            style,
            Column::with_children(rows).width(Length::Fill),
            height
        )))
        .width(Length::FillPortion(5)),
    ]
    .spacing(GAP);
    let problem = choose.problem.as_deref().or_else(|| {
        (!choose.listing && !choose.writable && choose.address.is_none())
            .then_some("This folder is read-only")
    });
    frame(title, WIDTH * unit(style))
        .part(top)
        .close_part_maybe(problem_maybe(style, problem))
        .part(lists)
        .cancel(app)
        .submit(
            app,
            if choose.address.is_some() {
                "Open folder".to_string()
            } else {
                action
            },
            choose.ready(),
        )
        .view(app)
}
