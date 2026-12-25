pub mod cipher;

use cipher::{Exchange, Key};
use std::collections::HashMap;
use std::fmt;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::{Duration, Instant};
use zbus::blocking::connection::Builder;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zestfiles_core::network::{Credentials, login_place};
use zestfiles_core::{Control, Error, Result};

pub const SERVICE: &str = "org.freedesktop.secrets";
pub const ROOT: &str = "/org/freedesktop/secrets";
pub const SCHEMA: &str = "org.zestfiles.ServerPassword";

const CALL: Duration = Duration::from_secs(15);
const PROMPT: Duration = Duration::from_secs(300);
const STEP: Duration = Duration::from_millis(100);

pub trait Vault: Send + Sync + fmt::Debug {
    fn answers(&self) -> bool;
    fn find(&self, uri: &str, control: &Control) -> Result<Option<Credentials>>;
    fn save(&self, uri: &str, credentials: &Credentials, control: &Control) -> Result<()>;
    fn forget(&self, uri: &str, control: &Control) -> Result<usize>;
}

#[derive(Clone, Debug, Default)]
pub struct SecretService {
    pub address: Option<String>,
    pub patience: Option<Duration>,
}

type Attributes<'a> = HashMap<&'a str, &'a str>;
type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

struct Session<'a> {
    bus: Connection,
    path: OwnedObjectPath,
    key: Option<Key>,
    control: &'a Control,
}

fn invalid(text: impl Into<String>) -> Error {
    Error::Invalid(text.into())
}

fn failed(error: zbus::Error) -> Error {
    let name = match &error {
        zbus::Error::MethodError(name, ..) => name.as_str().to_string(),
        zbus::Error::InputOutput(_) => {
            return invalid("The program that stores passwords does not answer");
        }
        _ => return invalid("The program that stores passwords cannot be used"),
    };
    let last = name.rsplit('.').next().unwrap_or_default();
    invalid(match last {
        "ServiceUnknown" | "NameHasNoOwner" => {
            "No program that stores passwords is running".to_string()
        }
        "IsLocked" => "The password store is locked".to_string(),
        "NoReply" | "Timeout" | "TimedOut" => {
            "The program that stores passwords does not answer".to_string()
        }
        last => format!("The program that stores passwords reported {last}"),
    })
}

fn nowhere(path: &ObjectPath<'_>) -> bool {
    path.as_str() == "/"
}

impl SecretService {
    fn open<'a>(&self, control: &'a Control) -> Result<Session<'a>> {
        control.check()?;
        let builder = match &self.address {
            Some(address) => Builder::address(address.as_str()),
            None => Builder::session(),
        };
        let bus = builder
            .map(|builder| builder.method_timeout(self.patience.unwrap_or(CALL)))
            .and_then(Builder::build)
            .map_err(failed)?;
        let service =
            Proxy::new(&bus, SERVICE, ROOT, "org.freedesktop.Secret.Service").map_err(failed)?;
        let exchange = Exchange::new()?;
        let input = Value::from(exchange.public().to_vec());
        let encrypted: zbus::Result<(OwnedValue, OwnedObjectPath)> =
            service.call("OpenSession", &(cipher::NAME, input));
        let (path, key) = match encrypted {
            Ok((output, path)) => {
                let key = Vec::<u8>::try_from(output)
                    .ok()
                    .and_then(|public| exchange.key(&public))
                    .ok_or_else(|| {
                        invalid("The program that stores passwords cannot encrypt them")
                    })?;
                (path, Some(key))
            }
            Err(zbus::Error::MethodError(name, ..)) if name.ends_with(".NotSupported") => {
                let (_, path): (OwnedValue, OwnedObjectPath) = service
                    .call("OpenSession", &("plain", Value::from("")))
                    .map_err(failed)?;
                (path, None)
            }
            Err(error) => return Err(failed(error)),
        };
        drop(service);
        Ok(Session {
            bus,
            path,
            key,
            control,
        })
    }
}

impl Session<'_> {
    fn proxy<'p>(&'p self, path: &'p str, interface: &'p str) -> Result<Proxy<'p>> {
        self.control.check()?;
        Proxy::new(&self.bus, SERVICE, path, interface).map_err(failed)
    }

    fn service(&self) -> Result<Proxy<'_>> {
        self.proxy(ROOT, "org.freedesktop.Secret.Service")
    }

    fn collection<'p>(&'p self, path: &'p OwnedObjectPath) -> Result<Proxy<'p>> {
        self.proxy(path.as_str(), "org.freedesktop.Secret.Collection")
    }

    fn item<'p>(&'p self, path: &'p OwnedObjectPath) -> Result<Proxy<'p>> {
        self.proxy(path.as_str(), "org.freedesktop.Secret.Item")
    }

    fn ask(&self, path: &OwnedObjectPath) -> Result<OwnedValue> {
        let prompt = self.proxy(path.as_str(), "org.freedesktop.Secret.Prompt")?;
        let mut answers = prompt.receive_signal("Completed").map_err(failed)?;
        let (sender, receiver) = channel();
        prompt.call::<_, _, ()>("Prompt", &("",)).map_err(failed)?;
        thread::spawn(move || {
            if let Some(answer) = answers.next() {
                let _ = sender.send(answer);
            }
        });
        let started = Instant::now();
        let answer = loop {
            match receiver.recv_timeout(STEP) {
                Ok(answer) => break answer,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(failed(zbus::Error::InterfaceNotFound));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.control.is_cancelled() || started.elapsed() > PROMPT {
                        let _ = prompt.call::<_, _, ()>("Dismiss", &());
                        let _ = self.bus.clone().close();
                        return Err(Error::Cancelled);
                    }
                }
            }
        };
        let (dismissed, value): (bool, OwnedValue) = answer.body().deserialize().map_err(failed)?;
        if dismissed {
            return Err(Error::Cancelled);
        }
        Ok(value)
    }

    fn finish(&self, prompt: &OwnedObjectPath) -> Result<()> {
        if nowhere(prompt) {
            return Ok(());
        }
        self.ask(prompt).map(|_| ())
    }

    fn made(&self, path: OwnedObjectPath, prompt: &OwnedObjectPath) -> Result<OwnedObjectPath> {
        if !nowhere(&path) || nowhere(prompt) {
            return Ok(path);
        }
        OwnedObjectPath::try_from(self.ask(prompt)?)
            .map_err(|_| invalid("The program that stores passwords gave a wrong answer"))
    }

    fn unlock(&self, paths: &[OwnedObjectPath]) -> Result<()> {
        let (unlocked, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
            self.service()?.call("Unlock", &(paths,)).map_err(failed)?;
        if paths.iter().all(|path| unlocked.contains(path)) {
            return Ok(());
        }
        self.finish(&prompt)
    }

    fn search(&self, attributes: &[(&str, &str)]) -> Result<Vec<OwnedObjectPath>> {
        let mut wanted: Attributes<'_> = attributes.iter().copied().collect();
        wanted.insert("xdg:schema", SCHEMA);
        let (mut found, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = self
            .service()?
            .call("SearchItems", &(wanted,))
            .map_err(failed)?;
        if !locked.is_empty() {
            self.unlock(&locked)?;
            found.extend(locked);
        }
        Ok(found)
    }

    fn search_login(&self, server: &str, account: &str) -> Result<Vec<OwnedObjectPath>> {
        let found = self.search(&[("server", server), ("account", account)])?;
        if !found.is_empty() || account.is_empty() {
            return Ok(found);
        }
        self.search(&[("server", server), ("user", account)])
    }

    fn read(&self, path: &OwnedObjectPath) -> Result<Option<Credentials>> {
        let mut secrets: HashMap<OwnedObjectPath, Secret> = self
            .service()?
            .call("GetSecrets", &(&[path][..], &self.path))
            .map_err(failed)?;
        let Some((_, start, secret, _)) = secrets.remove(path) else {
            return Ok(None);
        };
        let bytes = match &self.key {
            Some(key) => key.decrypt(&start, &secret),
            None => Some(secret),
        };
        let password = bytes
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .ok_or_else(|| invalid("The saved password cannot be read"))?;
        let mut attributes: HashMap<String, String> = self
            .item(path)?
            .get_property("Attributes")
            .map_err(failed)?;
        let mut take = |name: &str| attributes.remove(name).unwrap_or_default();
        Ok(Some(Credentials {
            user: take("user"),
            domain: take("domain"),
            password,
            anonymous: false,
        }))
    }

    fn default_collection(&self) -> Result<OwnedObjectPath> {
        let path: OwnedObjectPath = self
            .service()?
            .call("ReadAlias", &("default",))
            .map_err(failed)?;
        if nowhere(&path) {
            let label = Value::from("Passwords");
            let properties = HashMap::from([("org.freedesktop.Secret.Collection.Label", label)]);
            let (path, prompt): (OwnedObjectPath, OwnedObjectPath) = self
                .service()?
                .call("CreateCollection", &(properties, "default"))
                .map_err(failed)?;
            return self.made(path, &prompt);
        }
        let locked: bool = self
            .collection(&path)?
            .get_property("Locked")
            .map_err(failed)?;
        if locked {
            self.unlock(std::slice::from_ref(&path))?;
        }
        Ok(path)
    }

    fn delete(&self, path: &OwnedObjectPath) -> Result<()> {
        let prompt: OwnedObjectPath = self.item(path)?.call("Delete", &()).map_err(failed)?;
        self.finish(&prompt)
    }
}

impl Vault for SecretService {
    fn answers(&self) -> bool {
        self.open(&Control::default()).is_ok()
    }

    fn find(&self, uri: &str, control: &Control) -> Result<Option<Credentials>> {
        let Some((server, account)) = login_place(uri) else {
            return Ok(None);
        };
        let session = self.open(control)?;
        match session.search_login(&server, &account)?.first() {
            Some(path) => session.read(path),
            None => Ok(None),
        }
    }

    fn save(&self, uri: &str, credentials: &Credentials, control: &Control) -> Result<()> {
        let Some((server, account)) = login_place(uri) else {
            return Err(invalid("This address has no password"));
        };
        let session = self.open(control)?;
        let collection = session.default_collection()?;
        let attributes: Attributes<'_> = HashMap::from([
            ("xdg:schema", SCHEMA),
            ("server", server.as_str()),
            ("account", account.as_str()),
            ("user", credentials.user.as_str()),
            ("domain", credentials.domain.as_str()),
        ]);
        let properties = HashMap::from([
            (
                "org.freedesktop.Secret.Item.Label",
                Value::from(format!("zestfiles: {server}")),
            ),
            (
                "org.freedesktop.Secret.Item.Attributes",
                Value::from(attributes),
            ),
        ]);
        let text = credentials.password.as_bytes();
        let (start, secret) = match &session.key {
            Some(key) => key.encrypt(text)?,
            None => (Vec::new(), text.to_vec()),
        };
        let secret = (&session.path, start, secret, "text/plain");
        let (item, prompt): (OwnedObjectPath, OwnedObjectPath) = session
            .collection(&collection)?
            .call("CreateItem", &(properties, secret, true))
            .map_err(failed)?;
        let item = session.made(item, &prompt)?;
        let known = session.search(&[("server", &server), ("account", &account)])?;
        for old in known.iter().filter(|known| **known != item) {
            session.delete(old)?;
        }
        Ok(())
    }

    fn forget(&self, uri: &str, control: &Control) -> Result<usize> {
        let Some((server, account)) = login_place(uri) else {
            return Ok(0);
        };
        let session = self.open(control)?;
        let found = session.search_login(&server, &account)?;
        for path in &found {
            session.delete(path)?;
        }
        Ok(found.len())
    }
}
