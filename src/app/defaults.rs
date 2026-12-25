use super::App;
use super::dialog::{Dialog, DialogMessage};
use super::effect::{Effect, Emit, Env};
use super::message::{Loaded, Message};
use crate::service;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use zbus::blocking::connection::Builder;
use zbus::blocking::fdo::DBusProxy;
use zestfiles_core::apps::browser::{FOLDER, FileBrowser, OWN};
use zestfiles_core::apps::roles::{self, Role};
use zestfiles_core::apps::{self, Apps};
use zestfiles_core::process::capture;
use zestfiles_core::{Control, Error};

const PATIENCE: Duration = Duration::from_secs(5);
const PORTAL: &str = "xdg-desktop-portal.service";
const DELETED: &[u8] = b" (deleted)";

fn executable(process: u32) -> Option<PathBuf> {
    let folder = PathBuf::from(format!("/proc/{process}"));
    if let Ok(file) = fs::read_link(folder.join("exe")) {
        let bytes = file.into_os_string().into_vec();
        let kept = bytes.strip_suffix(DELETED).unwrap_or(&bytes);
        return Some(OsStr::from_bytes(kept).into());
    }
    let name = fs::read(folder.join("comm")).ok()?;
    let name = name.trim_ascii_end();
    (!name.is_empty()).then(|| OsStr::from_bytes(name).into())
}

pub fn running() -> Option<PathBuf> {
    let proxy = session().ok()?;
    let owner = proxy.get_name_owner(service::NAME.try_into().ok()?).ok()?;
    let process = proxy
        .get_connection_unix_process_id(owner.into_inner().into())
        .ok()?;
    executable(process)
}

pub(super) fn work(set: bool, env: &Env, emit: &Emit) {
    if set {
        let result = apps::set_default(&env.mimeapps_file, FOLDER, OWN);
        emit(Message::Loaded(Loaded::Saved(result.map_err(Into::into))));
    }
    let apps: Apps = env.programs.apps();
    let running = if env.system { running() } else { None };
    let browser = FileBrowser::read(&env.programs, &apps, &env.mimeapps_file, running.as_deref());
    if set {
        emit(Message::Loaded(Loaded::Apps(Arc::new(apps))));
    }
    emit(Message::Dialog(DialogMessage::FileBrowser(Box::new(
        browser,
    ))));
}

fn session() -> zbus::Result<DBusProxy<'static>> {
    let bus = Builder::session()?.method_timeout(PATIENCE).build()?;
    DBusProxy::new(&bus)
}

fn restart_portal() -> bool {
    let mut restart = Command::new("systemctl");
    restart.args(["--user", "try-restart", PORTAL]);
    capture(&mut restart, None, &Control::default()).is_ok_and(|output| output.success)
}

fn reload(role: Role) -> Result<(), Error> {
    let known = session().is_ok_and(|bus| bus.reload_config().is_ok());
    if known && (role == Role::ShowInFolder || restart_portal()) {
        return Ok(());
    }
    Err(Error::Invalid(
        "The setting is saved and is used after the next login".into(),
    ))
}

pub(super) fn assign(role: Role, own: bool, env: &Env, emit: &Emit) {
    let change = if own { roles::give } else { roles::take_back };
    let result =
        change(&env.programs, role).and_then(|()| if env.system { reload(role) } else { Ok(()) });
    emit(Message::Loaded(Loaded::Saved(result.map_err(Into::into))));
    work(false, env, emit);
}

impl App {
    pub(super) fn read_defaults(&mut self) {
        let open = self
            .dialogs
            .iter()
            .any(|dialog| matches!(dialog, Dialog::Preferences(_)));
        if open {
            self.effects.push(Effect::Defaults { set: false });
        }
    }
}
