use super::item::{Row, icon_size};
use crate::app::App;
use crate::app::dialog::DialogMessage;
use crate::app::message::{Message, SidebarItem};
use crate::app::tags::TagMessage;
use crate::ui::kit::Element;
use crate::ui::tags::{paint, small_dot};
use zestfiles_core::tags::label;

pub fn tags(app: &App) -> Vec<Element<'_>> {
    if app.config.tags.is_empty() {
        let new = Message::Dialog(DialogMessage::Tag(TagMessage::New {
            for_selection: false,
        }));
        return vec![
            Row::plain(app, "New tag", new)
                .icon(Vec::new(), "plus")
                .view(),
        ];
    }
    app.config
        .tags
        .iter()
        .map(|tag| {
            Row::new(app, label(&tag.name), SidebarItem::Tag(tag.name.clone()))
                .mark(small_dot(paint(app.style, tag.colour), icon_size(app)))
                .view()
        })
        .collect()
}
