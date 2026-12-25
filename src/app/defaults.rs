use super::App;
use super::dialog::{Dialog, DialogMessage};
use super::effect::{Effect, Emit, Env};
use super::message::{Loaded, Message};
use crate::service;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use zbus::blocking::connection::Builder;
use zbus::blocking::fdo::DBusProxy;
use zestfiles_core::apps::browser::{FOLDER, FileBrowser, OWN};
use zestfiles_core::apps::{self, Apps};

const PATIENCE: Duration = Duration::from_secs(5);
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
    let bus = Builder::session()
        .ok()?
        .method_timeout(PATIENCE)
        .build()
        .ok()?;
    let proxy = DBusProxy::new(&bus).ok()?;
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
