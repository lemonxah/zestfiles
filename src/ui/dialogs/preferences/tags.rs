use super::page::Page;
use crate::app::dialog::DialogMessage;
use crate::app::ids;
use crate::app::message::Message;
use crate::app::tags::TagMessage;
use crate::ui::dialogs::sheet::{small_button, tool};
use crate::ui::kit::{self, Element, GAP};
use crate::ui::shorten;
use crate::ui::tags::{paint, small_dot};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row};
use iced::{Alignment, Length};
use zestfiles_core::tags::label;

fn say(message: TagMessage) -> Message {
    Message::Dialog(DialogMessage::Tag(message))
}

pub fn list<'a>(page: Page<'a>) -> Element<'a> {
    let style = page.style();
    let app = page.app;
    let tags = &page.config().tags;
    let rows = tags.iter().enumerate().map(|(index, tag)| {
        let part = |part: &str, content: Element<'a>| {
            container(content).id(ids::setting(&format!("tags:{index}:{part}")))
        };
        let swap = |to: Option<usize>| {
            to.filter(|to| *to < tags.len())
                .map(|to| page.change(|config| config.tags.swap(index, to)))
        };
        row![
            small_dot(paint(style, tag.colour), style.size * 1.2),
            shorten::line(style, label(&tag.name)).width(Length::Fill),
            row![
                part(
                    "up",
                    tool(app, "go-up", "Move up", swap(index.checked_sub(1)))
                ),
                part(
                    "down",
                    tool(app, "go-down", "Move down", swap(Some(index + 1)))
                ),
                part(
                    "edit",
                    tool(
                        app,
                        "document-edit",
                        "Edit",
                        Some(say(TagMessage::Edit(tag.name.clone()))),
                    )
                ),
                part(
                    "remove",
                    tool(
                        app,
                        "edit-delete",
                        "Remove",
                        Some(say(TagMessage::Remove(tag.name.clone()))),
                    )
                ),
            ],
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .into()
    });
    container(
        column![
            kit::small(
                style,
                "Tags in the menu of files and in the sidebar. Files can also have tags from other programs."
            )
            .wrapping(Wrapping::Word),
            column(rows).width(Length::Fill),
            container(small_button(
                app,
                "plus",
                "Add a tag",
                Some(say(TagMessage::New {
                    for_selection: false,
                })),
            ))
            .id(ids::setting("tags:add")),
        ]
        .spacing(GAP),
    )
    .id(ids::setting("tags"))
    .into()
}
