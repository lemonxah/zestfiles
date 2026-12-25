use super::frame::{frame, labelled, problem_maybe, unit};
use super::pieces::{Secret, secret};
use super::shorten::brief;
use crate::app::App;
use crate::app::dialog::{DialogMessage, Password, PasswordFor};
use crate::app::ids;
use crate::app::message::Message;
use crate::ui::kit::{self, Element};
use zestfiles_core::entry::display_name;
use zestfiles_core::format;

pub fn view<'a>(app: &'a App, password: &'a Password) -> Element<'a> {
    let style = app.style;
    let (title, text, action, busy) = match &password.purpose {
        PasswordFor::Extract { archive, .. } => (
            "Password needed".to_string(),
            format!("“{}” is encrypted.", brief(&display_name(archive), 80)),
            "Extract",
            "Extracting",
        ),
        PasswordFor::Archive { file, waiting } => (
            "Password needed".to_string(),
            format!("“{}” is encrypted.", brief(&display_name(file), 80)),
            if waiting.is_some() { "Extract" } else { "Open" },
            "Opening",
        ),
        PasswordFor::Unlock(device) => (
            "Unlock drive".to_string(),
            format!(
                "“{}”, {}, is encrypted.",
                brief(&device.label, 80),
                format::size(device.size, app.config.view.units)
            ),
            "Unlock",
            "Unlocking",
        ),
    };
    let input = secret(
        style,
        Secret {
            id: ids::dialog(),
            button: ids::dialog_show(),
            hint: "Password",
            text: &password.password,
            shown: password.shown,
            busy: password.busy,
        },
        |text| Message::Dialog(DialogMessage::Text(text)),
    );
    let wrong = password.wrong.then_some("The password is wrong");
    frame(title, 400.0 * unit(style))
        .mark("lock", style.muted)
        .part(kit::wrapped(style, text))
        .part(labelled(style, "Password", input))
        .close_part_maybe(problem_maybe(style, wrong))
        .cancel(app)
        .submit(
            app,
            if password.busy { busy } else { action },
            !password.busy && !password.password.is_empty(),
        )
        .view(app)
}
