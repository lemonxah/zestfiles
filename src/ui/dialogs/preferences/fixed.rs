use super::page::Page;
use crate::app::ids;
use crate::ui::kit::{self, Element};
use iced::widget::text::Wrapping;
use iced::widget::{column, container, row};
use iced::{Alignment, Length, Padding};

pub const KEYS: [(&str, &str); 17] = [
    (
        "Move the selection",
        "Arrow keys, Home, End, PageUp, PageDown",
    ),
    (
        "Extend the selection",
        "Shift with the keys that move the selection",
    ),
    (
        "Move the current item without the selection",
        "Ctrl with the arrow keys, Home and End",
    ),
    ("Select or unselect the current item", "Ctrl+Space"),
    ("Show or hide the preview", "Space"),
    ("Go to a name", "Letters and digits"),
    (
        "Open a folder in the details view and go into it, close it and go out of it",
        "Right, Left",
    ),
    (
        "Go from the filter or search field to the files",
        "Down, Enter",
    ),
    (
        "Rename the next or previous file",
        "Tab, Shift+Tab in the name field",
    ),
    (
        "Move inside an area of the window",
        "Arrow keys, Home, End, Tab, Shift+Tab",
    ),
    ("Go back to the files", "Escape in another area"),
    (
        "Open or close a folder of the tree or a section of the sidebar",
        "Right, Left",
    ),
    (
        "Move the column with the ring in the headers of the details view",
        "Shift+Left, Shift+Right",
    ),
    (
        "Change the width of the column with the ring",
        "Ctrl+Left, Ctrl+Right",
    ),
    (
        "Go to the next or previous control of a dialog",
        "Tab, Shift+Tab",
    ),
    ("Press the control with the ring", "Space, Enter"),
    (
        "Change a list or a slider with the ring",
        "Arrow keys, Home, End, PageUp, PageDown",
    ),
];

pub fn view<'a>(page: Page<'a>, filter: &str) -> Option<Element<'a>> {
    let style = page.style();
    let rows: Vec<Element<'a>> = KEYS
        .iter()
        .filter(|(title, keys)| {
            title.to_lowercase().contains(filter) || keys.to_lowercase().contains(filter)
        })
        .map(|(title, keys)| {
            let title = kit::wrapped(style, *title);
            let keys = kit::wrapped(style, *keys).color(style.muted);
            let line: Element<'a> = if page.stacked {
                column![title, keys].spacing(2).into()
            } else {
                row![
                    title.width(Length::FillPortion(2)),
                    keys.width(Length::FillPortion(3)),
                ]
                .spacing(12)
                .align_y(Alignment::Center)
                .into()
            };
            container(line).padding([6, 0]).into()
        })
        .collect();
    if rows.is_empty() {
        return None;
    }
    Some(
        container(column![
            kit::small(style, "These keys cannot be changed")
                .font(kit::strong(style))
                .wrapping(Wrapping::Word),
            column(rows),
        ])
        .id(ids::setting("fixed-keys"))
        .padding(Padding::ZERO.top(16))
        .into(),
    )
}
