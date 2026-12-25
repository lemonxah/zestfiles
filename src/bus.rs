use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::{OwnedFd, Value};
use zestfiles_core::config::KeepAwake;

const PATIENCE: Duration = Duration::from_secs(10);
const LOGIN: &str = "org.freedesktop.login1";
const NOTIFICATIONS: &str = "org.freedesktop.Notifications";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Address {
    #[default]
    Nowhere,
    Usual,
    At(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Buses {
    pub system: Address,
    pub session: Address,
}

impl Buses {
    pub fn usual() -> Self {
        Self {
            system: Address::Usual,
            session: Address::Usual,
        }
    }
}

fn connect(address: &Address, usual: fn() -> zbus::Result<Builder<'static>>) -> Option<Connection> {
    let builder = match address {
        Address::Nowhere => return None,
        Address::Usual => usual(),
        Address::At(address) => Builder::address(address.as_str()),
    };
    builder.ok()?.method_timeout(PATIENCE).build().ok()
}

fn kept(what: KeepAwake) -> Option<&'static str> {
    match what {
        KeepAwake::Computer => Some("sleep"),
        KeepAwake::Screen => Some("sleep:idle"),
        KeepAwake::No => None,
    }
}

fn inhibit(address: &Address, what: &str) -> Option<OwnedFd> {
    let bus = connect(address, Builder::system)?;
    let reply = bus
        .call_method(
            Some(LOGIN),
            "/org/freedesktop/login1",
            Some("org.freedesktop.login1.Manager"),
            "Inhibit",
            &(what, "zestfiles", "A file operation is running", "block"),
        )
        .ok()?;
    reply.body().deserialize().ok()
}

#[derive(Default)]
pub struct Awake {
    wanted: Mutex<Option<&'static str>>,
    held: Mutex<Option<(&'static str, Option<OwnedFd>)>>,
}

impl Awake {
    pub fn want(&self, what: KeepAwake) {
        *self.wanted.lock().unwrap_or_else(PoisonError::into_inner) = kept(what);
    }

    pub fn apply(&self, address: &Address) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let wanted = *self.wanted.lock().unwrap_or_else(PoisonError::into_inner);
        if held.as_ref().map(|(what, _)| *what) != wanted {
            *held = wanted.map(|what| (what, inhibit(address, what)));
        }
    }
}

fn plain(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub fn notify(address: &Address, title: &str, text: &str) -> Option<u32> {
    let bus = connect(address, Builder::session)?;
    let path = "/org/freedesktop/Notifications";
    let call =
        |method: &str| bus.call_method(Some(NOTIFICATIONS), path, Some(NOTIFICATIONS), method, &());
    let abilities: Vec<String> = call("GetCapabilities").ok()?.body().deserialize().ok()?;
    let text = if abilities.iter().any(|ability| ability == "body-markup") {
        plain(text)
    } else {
        text.to_string()
    };
    let hints = HashMap::from([
        ("desktop-entry", Value::from("zestfiles")),
        ("category", Value::from("transfer")),
    ]);
    let body = (
        "zestfiles",
        0_u32,
        "system-file-manager",
        title,
        text.as_str(),
        Vec::<&str>::new(),
        hints,
        -1_i32,
    );
    let reply = bus
        .call_method(
            Some(NOTIFICATIONS),
            path,
            Some(NOTIFICATIONS),
            "Notify",
            &body,
        )
        .ok()?;
    reply.body().deserialize().ok()
}
