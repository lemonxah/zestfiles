use super::frame::{frame, unit};
use crate::app::App;
use crate::app::dialog::{DialogMessage, WEBSITE};
use crate::app::message::Message;
use crate::ui::kit::{self, Element, Look};
use iced::widget::{column, container, row, svg};
use iced::{Alignment, Length};

const LOGO: &[u8] = include_bytes!("../../../data/icons/zestfiles.svg");
const FACTS: [(&str, &str); 4] = [
    ("Version", env!("CARGO_PKG_VERSION")),
    ("Licence", env!("CARGO_PKG_LICENSE")),
    ("Website", WEBSITE),
    ("Symbols", "Lucide, ISC and MIT licences"),
];

pub fn view(app: &App) -> Element<'_> {
    let style = app.style;
    let logo = style.size * 4.5;
    let facts = FACTS.map(|(title, value)| {
        row![
            container(kit::muted(style, title)).width(style.size * 5.0),
            kit::wrapped(style, value).width(Length::Fill),
        ]
        .spacing(12)
        .into()
    });
    frame("About Zestfiles", 420.0 * unit(style))
        .part(
            row![
                svg(svg::Handle::from_memory(LOGO)).width(logo).height(logo),
                column![
                    kit::heading(style, "Zestfiles"),
                    kit::wrapped(style, env!("CARGO_PKG_DESCRIPTION")),
                ]
                .spacing(4)
                .width(Length::Fill),
            ]
            .spacing(16)
            .align_y(Alignment::Center),
        )
        .part(column(facts).spacing(6))
        .button(
            app,
            "Open website",
            Look::Outlined,
            Some(Message::Dialog(DialogMessage::OpenWebsite)),
        )
        .submit(app, "Close", true)
        .view(app)
}
