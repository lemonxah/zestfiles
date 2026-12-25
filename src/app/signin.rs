use super::dialog::Connect;
use super::effect::{Effect, Emit, Env};
use super::menu::MenuEntry;
use super::menus::item;
use super::message::{Failure, FailureKind, Loaded, Message, OpenIn};
use super::{App, ToastKind, ids};
use zestfiles_core::network::{Credentials, login_place, uri_label};
use zestfiles_core::{Control, Error};

#[derive(Clone, Debug)]
pub enum SecretTask {
    Look,
    Save(String, Credentials),
    Forget { uri: String, quiet: bool },
}

#[derive(Clone, Debug)]
pub enum SecretMessage {
    Available(bool),
    Refused {
        uri: String,
        open: OpenIn,
        user: String,
        domain: String,
    },
    Failed(Failure),
    Forget(String),
    Forgotten {
        server: String,
        count: usize,
    },
}

pub(super) fn work(task: SecretTask, env: &Env, emit: &Emit) {
    let say = |message| emit(Message::Secrets(message));
    let Some(vault) = env.outside.vault() else {
        return say(SecretMessage::Available(false));
    };
    let control = Control::default();
    match task {
        SecretTask::Look => say(SecretMessage::Available(vault.answers())),
        SecretTask::Save(uri, credentials) => {
            if let Err(error) = vault.save(&uri, &credentials, &control) {
                say(SecretMessage::Failed(Failure {
                    text: match &error {
                        Error::Cancelled => "The password was not saved".into(),
                        error => format!("The password was not saved. {error}"),
                    },
                    ..Failure::from(error)
                }));
            }
        }
        SecretTask::Forget { uri, quiet } => match vault.forget(&uri, &control) {
            _ if quiet => {}
            Ok(count) => say(SecretMessage::Forgotten {
                server: uri_label(login_place(&uri).map_or(uri, |(server, _)| server).as_str()),
                count,
            }),
            Err(error) => say(SecretMessage::Failed(error.into())),
        },
    }
}

pub(super) fn connect(
    env: &Env,
    uri: &str,
    credentials: Option<&Credentials>,
    control: &Control,
    attempt: impl Fn(Option<&Credentials>) -> Option<Loaded>,
) -> Option<Message> {
    let asks = credentials.is_none() && login_place(uri).is_some();
    let saved = env
        .outside
        .vault()
        .filter(|_| asks && !env.outside.is_connected(uri))
        .and_then(|vault| vault.find(uri, control).ok().flatten());
    let result = attempt(saved.as_ref().or(credentials))?;
    Some(match (saved, result) {
        (Some(saved), Loaded::ConnectFailed { uri, open, failure })
            if matches!(
                failure.kind,
                FailureKind::PasswordNeeded | FailureKind::WrongPassword
            ) =>
        {
            Message::Secrets(SecretMessage::Refused {
                uri,
                open,
                user: saved.user,
                domain: saved.domain,
            })
        }
        (_, loaded) => Message::Loaded(loaded),
    })
}

impl App {
    pub(super) fn look_for_vault(&mut self) {
        self.effects.push(Effect::Secrets(SecretTask::Look));
    }

    pub(super) fn secret_message(&mut self, message: SecretMessage) {
        match message {
            SecretMessage::Available(available) => self.sidebar.vault = Some(available),
            SecretMessage::Refused {
                uri,
                open,
                user,
                domain,
            } => {
                self.look_for_vault();
                let connect = self.connect_dialog(uri, open);
                connect.ask_credentials = true;
                connect.saved = true;
                connect.save_password = true;
                connect.credentials = Credentials {
                    user,
                    domain,
                    ..Credentials::default()
                };
                connect.problem = Some("The saved password was not accepted".into());
                self.effects.push(Effect::Focus(ids::dialog_secret()));
            }
            SecretMessage::Failed(failure) => self.toast(ToastKind::Error, failure.text),
            SecretMessage::Forget(uri) => {
                self.menu = None;
                self.effects
                    .push(Effect::Secrets(SecretTask::Forget { uri, quiet: false }));
            }
            SecretMessage::Forgotten { server, count: 0 } => {
                self.toast(
                    ToastKind::Info,
                    format!("No password is saved for {server}"),
                );
            }
            SecretMessage::Forgotten { server, .. } => {
                self.toast(
                    ToastKind::Success,
                    format!("The password for {server} was removed"),
                );
            }
        }
    }

    pub(super) fn keep_password(&mut self, connect: &Connect) {
        let credentials = &connect.credentials;
        if !connect.ask_credentials || credentials.anonymous || self.sidebar.vault != Some(true) {
            return;
        }
        let uri = connect.uri.clone();
        if connect.save_password && !credentials.password.is_empty() {
            self.effects
                .push(Effect::Secrets(SecretTask::Save(uri, credentials.clone())));
        } else if connect.saved && !connect.save_password {
            self.effects
                .push(Effect::Secrets(SecretTask::Forget { uri, quiet: true }));
        }
    }

    pub(super) fn forget_entry(&self, uri: &str) -> Option<MenuEntry> {
        (self.sidebar.vault != Some(false) && login_place(uri).is_some()).then(|| {
            item(
                "Forget the password",
                "",
                Message::Secrets(SecretMessage::Forget(uri.to_string())),
            )
        })
    }
}
