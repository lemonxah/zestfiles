use super::frame::{frame, labelled, problem, problem_maybe, unit};
use super::pieces::{Secret, choice_button, secret, unless, veil};
use super::shorten::shortened;
use crate::app::App;
use crate::app::dialog::{Connect, DialogMessage, PROTOCOLS, list_row};
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::area::group;
use crate::ui::kit::{self, Element, GAP, Look};
use crate::ui::style::Style;
use iced::widget::{Column, column, container, row};
use iced::{Alignment, Length, Padding};
use std::fmt;
use zestfiles_core::network::{Host, Protocol};

#[derive(Clone, PartialEq)]
struct Offer {
    protocol: Protocol,
    title: &'static str,
    available: bool,
}

impl fmt::Display for Offer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.title)?;
        if self.available {
            Ok(())
        } else {
            formatter.write_str(", not installed")
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum SignIn {
    Ask,
    Guest,
    Password,
}

impl fmt::Display for SignIn {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Ask => "Ask when needed",
            Self::Guest => "As a guest",
            Self::Password => "With a password",
        })
    }
}

fn publish(connect: Connect) -> Message {
    Message::Dialog(DialogMessage::ConnectEdited(Box::new(connect)))
}

fn example(protocol: Option<Protocol>) -> &'static str {
    match protocol {
        Some(Protocol::Sftp) => "sftp://user@server/folder",
        Some(Protocol::Nfs) => "nfs://server/folder",
        Some(Protocol::Ftp) => "ftp://server/folder",
        Some(Protocol::Ftps) => "ftps://server/folder",
        Some(Protocol::Dav) => "dav://server/folder",
        Some(Protocol::Davs) => "davs://server/folder",
        Some(Protocol::Afp) => "afp://server/volume",
        _ => "smb://server/share",
    }
}

fn field<'a>(
    style: Style,
    connect: &'a Connect,
    id: iced::widget::Id,
    label: &'static str,
    hint: &str,
    value: &'a str,
    change: impl Fn(&mut Connect, String) + 'a,
) -> Element<'a> {
    let input = kit::input(style, id, hint, value, move |text| {
        let mut connect = connect.clone();
        change(&mut connect, text);
        publish(connect)
    });
    labelled(style, label, unless(connect.busy, input))
}

fn missing<'a>(app: &App, protocol: Option<Protocol>) -> Option<Element<'a>> {
    let style = app.style;
    let support = app
        .sidebar
        .support
        .iter()
        .find(|support| Some(support.protocol) == protocol && !support.available)?;
    let text = if support.package.is_empty() {
        "The installed version of gvfs cannot open this address".to_string()
    } else {
        format!("The package {} is not installed", support.package)
    };
    Some(
        row![
            kit::symbol("warning", style.size * 1.2, style.warning),
            kit::wrapped(style, text).width(Length::Fill),
        ]
        .spacing(GAP)
        .align_y(Alignment::Center)
        .into(),
    )
}

fn login<'a>(
    style: Style,
    connect: &'a Connect,
    protocol: Option<Protocol>,
    vault: bool,
) -> Element<'a> {
    let credentials = &connect.credentials;
    let password = labelled(
        style,
        "Password",
        secret(
            style,
            Secret {
                id: ids::dialog_secret(),
                button: ids::dialog_show(),
                hint: "Password",
                text: &credentials.password,
                shown: connect.shown,
                busy: connect.busy,
            },
            move |text| {
                let mut connect = connect.clone();
                connect.credentials.password = text;
                publish(connect)
            },
        ),
    );
    let domain = if protocol == Some(Protocol::Smb) {
        container(field(
            style,
            connect,
            ids::dialog_part("domain"),
            "Domain",
            "Optional",
            &credentials.domain,
            |connect, text| connect.credentials.domain = text,
        ))
        .width(Length::Fill)
        .padding(Padding::ZERO.left(GAP))
    } else {
        container(kit::nothing())
    };
    column![
        row![
            container(field(
                style,
                connect,
                ids::dialog_part("user"),
                "User name",
                "User name",
                &credentials.user,
                |connect, text| connect.credentials.user = text,
            ))
            .width(Length::Fill),
            domain,
        ],
        password,
        if vault {
            let save = kit::check(style, "Save the password", connect.save_password, |on| {
                publish(Connect {
                    save_password: on,
                    ..connect.clone()
                })
            });
            veil(style, connect.busy, save)
        } else {
            kit::small(style, "The password is not saved").into()
        },
    ]
    .spacing(GAP)
    .into()
}

fn shares<'a>(style: Style, connect: &'a Connect) -> Element<'a> {
    let height = list_row(style.size);
    let button = |share: &'a Host| {
        choice_button(
            style,
            row![
                kit::symbol("folder-remote", style.size * 1.3, style.muted),
                shortened(style, &share.name, style.size, style.text, Length::Fill),
            ]
            .spacing(GAP)
            .align_y(Alignment::Center),
            connect.uri == share.uri,
            height,
            (!connect.busy).then(|| Message::Dialog(DialogMessage::ConnectShare(share.clone()))),
        )
        .into()
    };
    column![
        kit::small(style, "Shared folders"),
        group(Column::with_children(connect.shares.iter().map(button))),
    ]
    .spacing(4)
    .into()
}

pub fn view<'a>(app: &'a App, connect: &'a Connect) -> Element<'a> {
    let style = app.style;
    let protocol = connect.protocol();
    let offers: Vec<Offer> = PROTOCOLS
        .iter()
        .map(|(protocol, _, title)| Offer {
            protocol: *protocol,
            title,
            available: !app
                .sidebar
                .support
                .iter()
                .any(|support| support.protocol == *protocol && !support.available),
        })
        .collect();
    let offer = offers
        .iter()
        .find(|offer| Some(offer.protocol) == protocol)
        .or_else(|| offers.first().filter(|_| connect.uri.is_empty()))
        .cloned();
    let picker = kit::choice(style, offers, offer, |offer| {
        Message::Dialog(DialogMessage::ConnectProtocol(offer.protocol))
    });
    let address = field(
        style,
        connect,
        ids::dialog(),
        "Address",
        example(protocol),
        &connect.uri,
        |connect, text| connect.uri = text,
    );
    let sign_in = match (connect.ask_credentials, connect.credentials.anonymous) {
        (false, _) => SignIn::Ask,
        (true, true) => SignIn::Guest,
        (true, false) => SignIn::Password,
    };
    let sign_ins = vec![SignIn::Ask, SignIn::Guest, SignIn::Password];
    let signing = kit::choice(style, sign_ins, Some(sign_in), |choice| {
        let mut connect = connect.clone();
        connect.ask_credentials = choice != SignIn::Ask;
        connect.credentials.anonymous = choice == SignIn::Guest;
        publish(connect)
    });
    let remember = kit::check(style, "Remember this server", connect.remember, |on| {
        publish(Connect {
            remember: on,
            ..connect.clone()
        })
    });
    let name = connect.remember.then(|| {
        field(
            style,
            connect,
            ids::dialog_part("name"),
            "Name in the sidebar",
            "Address",
            &connect.name,
            |connect, text| connect.name = text,
        )
    });
    let asked = connect.question.is_some();
    frame("Connect to a server", 460.0 * unit(style))
        .part(labelled(
            style,
            "Protocol",
            veil(style, connect.busy, picker),
        ))
        .part_maybe(missing(app, protocol))
        .part(address)
        .part_maybe(problem_maybe(style, connect.problem.as_deref()))
        .part_maybe(connect.question.as_deref().map(|question| {
            column![
                kit::wrapped(style, question),
                problem(style, "Connect only if this is the server you expect."),
            ]
            .spacing(4)
            .into()
        }))
        .part_maybe((!connect.shares.is_empty()).then(|| shares(style, connect)))
        .part(labelled(
            style,
            "Sign in",
            veil(style, connect.busy, signing),
        ))
        .part_maybe(
            (sign_in == SignIn::Password)
                .then(|| login(style, connect, protocol, app.sidebar.vault == Some(true))),
        )
        .part_maybe(
            app.chooser
                .is_none()
                .then(|| veil(style, connect.busy, remember)),
        )
        .part_maybe(name)
        .cancel(app)
        .button(
            app,
            match (connect.busy, asked) {
                (true, _) => "Connecting",
                (false, true) => "Trust and connect",
                (false, false) => "Connect",
            },
            Look::Primary,
            (!connect.busy && !connect.uri.trim().is_empty()).then_some(Message::Dialog(
                if asked {
                    DialogMessage::TrustServer
                } else {
                    DialogMessage::Submit
                },
            )),
        )
        .view(app)
}
