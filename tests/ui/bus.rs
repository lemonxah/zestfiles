use std::collections::HashMap;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::os::fd::OwnedFd as Descriptor;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use tempfile::TempDir;
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::{OwnedFd, OwnedValue};
use zestfiles::bus::Address;
use zestfiles_core::process::find_program;

pub struct Lock {
    pub what: String,
    pub mode: String,
    pub who: String,
    end: UnixStream,
}

impl Lock {
    pub fn is_held(&mut self) -> bool {
        match self.end.read(&mut [0]) {
            Ok(0) => false,
            Ok(_) => true,
            Err(error) => error.kind() == ErrorKind::WouldBlock,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub title: String,
    pub text: String,
}

type Locks = Arc<Mutex<Vec<Lock>>>;
type Notes = Arc<Mutex<Vec<Note>>>;

struct Login(Locks);

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Login {
    fn inhibit(&self, what: String, who: String, _why: String, mode: String) -> OwnedFd {
        let (mine, theirs) = UnixStream::pair().unwrap();
        mine.set_nonblocking(true).unwrap();
        self.0.lock().unwrap().push(Lock {
            what,
            mode,
            who,
            end: mine,
        });
        Descriptor::from(theirs).into()
    }
}

struct Notifications(Notes, Vec<String>);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    fn get_capabilities(&self) -> Vec<String> {
        self.1.clone()
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app: String,
        _replaces: u32,
        _icon: String,
        title: String,
        text: String,
        _actions: Vec<String>,
        _hints: HashMap<String, OwnedValue>,
        _expires: i32,
    ) -> u32 {
        assert_eq!(app, "zestfiles");
        let mut notes = self.0.lock().unwrap();
        notes.push(Note { title, text });
        notes.len() as u32
    }
}

pub struct Bus {
    daemon: Child,
    address: String,
    services: Vec<Connection>,
    pub locks: Locks,
    pub notes: Notes,
    _folder: TempDir,
}

impl Drop for Bus {
    fn drop(&mut self) {
        self.services.clear();
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

impl Bus {
    pub fn start(abilities: &[&str]) -> Option<Self> {
        let Some(program) = find_program("dbus-daemon") else {
            eprintln!("skipped, dbus-daemon is not installed");
            return None;
        };
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("bus.conf");
        std::fs::write(
            &config,
            format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={}</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
                folder.path().display()
            ),
        )
        .unwrap();
        let mut daemon = Command::new(program)
            .args(["--nofork", "--print-address"])
            .arg(format!("--config-file={}", config.display()))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let mut bus = Self {
            daemon,
            address: address.trim().to_string(),
            services: Vec::new(),
            locks: Arc::default(),
            notes: Arc::default(),
            _folder: folder,
        };
        let abilities = abilities.iter().map(ToString::to_string).collect();
        let login = Builder::address(bus.address.as_str())
            .unwrap()
            .serve_at("/org/freedesktop/login1", Login(bus.locks.clone()))
            .unwrap()
            .name("org.freedesktop.login1")
            .unwrap()
            .build()
            .unwrap();
        let notifications = Builder::address(bus.address.as_str())
            .unwrap()
            .serve_at(
                "/org/freedesktop/Notifications",
                Notifications(bus.notes.clone(), abilities),
            )
            .unwrap()
            .name("org.freedesktop.Notifications")
            .unwrap()
            .build()
            .unwrap();
        bus.services = vec![login, notifications];
        Some(bus)
    }

    pub fn address(&self) -> Address {
        Address::At(self.address.clone())
    }

    pub fn held(&self) -> Vec<(String, String)> {
        self.locks
            .lock()
            .unwrap()
            .iter_mut()
            .filter_map(|lock| {
                let held = lock.is_held();
                assert_eq!(lock.who, "zestfiles");
                held.then(|| (lock.what.clone(), lock.mode.clone()))
            })
            .collect()
    }

    pub fn notes(&self) -> Vec<Note> {
        self.notes.lock().unwrap().clone()
    }
}
