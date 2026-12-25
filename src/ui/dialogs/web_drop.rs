use super::frame::{frame, title_letters, unit};
use super::shorten::{brief, shortened};
use crate::app::App;
use crate::app::message::Message;
use crate::app::web_drop::{WebDrop, WebDropMessage};
use crate::ui::kit::{self, Element, Look};
use iced::Length;
use zestfiles_core::nav::Location;
use zestfiles_core::web;

pub fn view<'a>(app: &'a App, state: &'a WebDrop) -> Element<'a> {
    let style = app.style;
    let name = state
        .title
        .clone()
        .unwrap_or_else(|| web::name(&state.address));
    let link = Message::WebDrop(WebDropMessage::SaveLink);
    let folder = Location::Path(state.folder.clone()).title(&app.env.home);
    let dialog = frame(
        format!("Save “{}”?", brief(&name, title_letters(app))),
        460.0 * unit(style),
    )
    .part(shortened(
        style,
        &state.address,
        style.size,
        style.muted,
        Length::Fill,
    ))
    .part(kit::wrapped(
        style,
        format!(
            "From {} to “{}”.",
            brief(web::host(&state.address), title_letters(app)),
            brief(&folder, title_letters(app))
        ),
    ))
    .part_maybe(state.curl.is_none().then(|| {
        kit::wrapped(
            style,
            "The file cannot be saved, because curl is not installed.",
        )
        .into()
    }))
    .cancel(app);
    if state.curl.is_some() {
        dialog
            .button(app, "Save a link", Look::Outlined, Some(link))
            .submit(app, "Save the file", true)
    } else {
        dialog.submit(app, "Save a link", true)
    }
    .view(app)
}
