use super::confirm::items;
use super::frame::{frame, labelled, problem_maybe, unit};
use super::pieces::{Secret, secret};
use super::shorten::brief;
use crate::app::App;
use crate::app::dialog::{Compress, DialogMessage};
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::kit::{self, Element, GAP};
use iced::widget::{column, container, row};
use iced::{Alignment, Length};
use std::fmt;
use zestfiles_core::archive::Format;
use zestfiles_core::nav::Location;

#[derive(Clone, Copy, PartialEq)]
struct Ending(Format);

impl fmt::Display for Ending {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self.0 {
            Format::Zip => ".zip",
            Format::SevenZip => ".7z",
            Format::Tar => ".tar",
            Format::TarGz => ".tar.gz",
            Format::TarBz2 => ".tar.bz2",
            Format::TarXz => ".tar.xz",
            Format::TarZst => ".tar.zst",
            Format::TarLz4 => ".tar.lz4",
            _ => "Other",
        })
    }
}

fn has_level(format: Format) -> bool {
    !matches!(format, Format::Tar)
}

pub fn view<'a>(app: &'a App, compress: &'a Compress) -> Element<'a> {
    let style = app.style;
    let folder = Location::Path(compress.folder.clone()).title(&app.env.home);
    let endings = Format::creatable().iter().copied().map(Ending).collect();
    let name = row![
        kit::input(style, ids::dialog(), "Name", &compress.name, |text| {
            Message::Dialog(DialogMessage::Text(text))
        }),
        kit::choice(style, endings, Some(Ending(compress.format)), |ending| {
            Message::Dialog(DialogMessage::CompressFormat(ending.0))
        }),
    ]
    .spacing(GAP);
    let level = has_level(compress.format).then(|| {
        column![
            kit::small(style, format!("Compression level {}", compress.level)),
            row![
                kit::label(style, "Fast"),
                container(kit::range(
                    style,
                    1.0..=9.0,
                    compress.level as f32,
                    1.0,
                    |level| Message::Dialog(DialogMessage::CompressLevel(level.round() as u32)),
                ))
                .width(Length::Fill),
                kit::label(style, "Small"),
            ]
            .spacing(12)
            .align_y(Alignment::Center),
        ]
        .spacing(4)
        .into()
    });
    let password = compress.format.supports_password().then(|| {
        let field = |label, id, button, text: &'a str, message: fn(String) -> DialogMessage| {
            let secret = secret(
                style,
                Secret {
                    id,
                    button,
                    hint: "None",
                    text,
                    shown: compress.shown,
                    busy: false,
                },
                move |text| Message::Dialog(message(text)),
            );
            container(labelled(style, label, secret)).width(Length::Fill)
        };
        row![
            field(
                "Password",
                ids::dialog_secret(),
                ids::dialog_show(),
                &compress.password,
                DialogMessage::CompressPassword,
            ),
            field(
                "Repeat password",
                ids::dialog_repeat(),
                ids::dialog_show_repeat(),
                &compress.repeated,
                DialogMessage::CompressRepeated,
            ),
        ]
        .spacing(GAP)
        .into()
    });
    let differ = (compress.passwords_differ() && !compress.repeated.is_empty())
        .then_some("The passwords are not the same");
    frame(
        format!("Compress {}", items(app, &compress.sources)),
        420.0 * unit(style),
    )
    .part(labelled(
        style,
        format!("Archive name, in {}", brief(&folder, 40)),
        name,
    ))
    .close_part_maybe(problem_maybe(style, compress.problem.as_deref()))
    .part_maybe(level)
    .part_maybe(password)
    .close_part_maybe(problem_maybe(style, differ))
    .cancel(app)
    .submit(
        app,
        "Compress",
        compress.problem.is_none() && !compress.name.is_empty() && !compress.passwords_differ(),
    )
    .view(app)
}
