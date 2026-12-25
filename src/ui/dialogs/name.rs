use super::frame::{frame, labelled, problem_maybe, unit};
use super::pieces::unless;
use super::shorten::{brief, shortened};
use crate::app::App;
use crate::app::dialog::{DialogMessage, FolderName, NewItem, NewKind};
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::kit::{self, Element};
use iced::Length;
use zestfiles_core::format::count;
use zestfiles_core::nav::Location;
use zestfiles_core::places::Bookmark;
use zestfiles_core::selection::Selection;

fn width(app: &App) -> f32 {
    400.0 * unit(app.style)
}

fn typed(text: String) -> Message {
    Message::Dialog(DialogMessage::Text(text))
}

pub fn new_item<'a>(app: &'a App, new: &'a NewItem) -> Element<'a> {
    let style = app.style;
    let folder = Location::Path(new.parent.clone()).title(&app.env.home);
    let title = match new.kind {
        NewKind::Folder => "New folder".to_string(),
        NewKind::File => "New file".to_string(),
        NewKind::FolderWithSelection => format!(
            "New folder with {}",
            count(new.sources.len(), "item", "items")
        ),
    };
    let ready = new.problem.is_none() && !new.name.is_empty() && !new.busy;
    frame(title, width(app))
        .part(labelled(
            style,
            format!("Name, in {}", brief(&folder, 40)),
            unless(
                new.busy,
                kit::input(style, ids::dialog(), "Name", &new.name, typed),
            ),
        ))
        .close_part_maybe(problem_maybe(style, new.problem.as_deref()))
        .cancel(app)
        .submit(app, "Create", ready)
        .view(app)
}

pub fn folder<'a>(app: &'a App, folder: &'a FolderName) -> Element<'a> {
    let style = app.style;
    let ready = folder.problem.is_none() && !folder.name.is_empty() && !folder.busy;
    frame("Rename folder", width(app))
        .part(labelled(
            style,
            "Name",
            unless(
                folder.busy,
                kit::input(style, ids::dialog(), "Name", &folder.name, typed),
            ),
        ))
        .close_part(shortened(
            style,
            &folder.path.to_string_lossy(),
            style.size * kit::SMALL,
            style.muted,
            Length::Fill,
        ))
        .close_part_maybe(problem_maybe(style, folder.problem.as_deref()))
        .cancel(app)
        .submit(app, "Rename", ready)
        .view(app)
}

pub fn pattern<'a>(app: &'a App, pattern: &'a str) -> Element<'a> {
    let style = app.style;
    let matching = Selection::default().select_pattern(&app.pane().order(), pattern);
    let found = if pattern.is_empty() {
        "Use * for any text and ? for one character, for example *.jpg".to_string()
    } else if matching == 0 {
        "Nothing matches".into()
    } else if matching == 1 {
        "1 item matches".into()
    } else {
        format!("{} match", count(matching, "item", "items"))
    };
    frame("Select by pattern", width(app))
        .part(labelled(
            style,
            "Pattern",
            kit::input(style, ids::dialog(), "*.jpg", pattern, typed),
        ))
        .close_part(kit::small(style, found).wrapping(iced::widget::text::Wrapping::WordOrGlyph))
        .cancel(app)
        .submit(app, "Select", matching > 0)
        .view(app)
}

pub fn bookmark<'a>(app: &'a App, uri: &'a str, name: &'a str) -> Element<'a> {
    let style = app.style;
    let bookmark = Bookmark {
        uri: uri.to_string(),
        label: None,
    };
    let place = bookmark.path().map_or_else(
        || uri.to_string(),
        |path| path.to_string_lossy().into_owned(),
    );
    frame("Rename bookmark", width(app))
        .part(labelled(
            style,
            "Name",
            kit::input(style, ids::dialog(), &bookmark.title(), name, typed),
        ))
        .close_part(shortened(
            style,
            &place,
            style.size * kit::SMALL,
            style.muted,
            Length::Fill,
        ))
        .cancel(app)
        .submit(app, "Rename", true)
        .view(app)
}
