use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};
use zbus::{fdo, interface};
use zestfiles::secrets::cipher::{self, Exchange, Key};
use zestfiles::secrets::{ROOT, SCHEMA, SERVICE, SecretService, Vault};
use zestfiles_core::network::Credentials;
use zestfiles_core::process::find_program;
use zestfiles_core::{Control, Error};

const LOGIN: &str = "/org/freedesktop/secrets/collection/login";
const PROMPT: &str = "/org/freedesktop/secrets/prompt/one";
const SESSION: &str = "/org/freedesktop/secrets/session/one";

type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Person {
    #[default]
    Agrees,
    Refuses,
    Leaves,
}

#[derive(Clone, Debug)]
struct Stored {
    label: String,
    attributes: HashMap<String, String>,
    password: Vec<u8>,
}

#[derive(Clone, Debug)]
enum Asked {
    Unlock,
    Create,
}

#[derive(Debug, Default)]
struct State {
    plain_only: bool,
    broken: bool,
    silent: bool,
    locked: bool,
    empty: bool,
    person: Person,
    key: Option<Key>,
    items: HashMap<String, Stored>,
    next: usize,
    asked: Option<Asked>,
    prompts: usize,
    dismissed: usize,
    algorithms: Vec<String>,
    on_the_wire: Vec<Vec<u8>>,
}

type Shared = Arc<Mutex<State>>;

fn lock(state: &Shared) -> MutexGuard<'_, State> {
    state.lock().unwrap()
}

fn path(text: &str) -> OwnedObjectPath {
    ObjectPath::try_from(text.to_string()).unwrap().into()
}

struct Service(Shared);
struct Collection(Shared);
struct Item(Shared, String);
struct Prompt(Shared);

#[interface(name = "org.freedesktop.Secret.Service")]
impl Service {
    async fn open_session(
        &self,
        algorithm: &str,
        input: Value<'_>,
    ) -> fdo::Result<(OwnedValue, OwnedObjectPath)> {
        if lock(&self.0).silent {
            std::future::pending::<()>().await;
        }
        let mut state = lock(&self.0);
        state.algorithms.push(algorithm.into());
        let output = match algorithm {
            _ if state.broken => return Err(fdo::Error::Failed("hunter2".into())),
            "plain" => Value::from(""),
            cipher::NAME if !state.plain_only => {
                let exchange = Exchange::new().unwrap();
                state.key = exchange.key(&Vec::<u8>::try_from(input).unwrap());
                Value::from(exchange.public().to_vec())
            }
            _ => return Err(fdo::Error::NotSupported("no".into())),
        };
        Ok((output.try_into().unwrap(), path(SESSION)))
    }

    fn search_items(
        &self,
        attributes: HashMap<String, String>,
    ) -> (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) {
        let state = lock(&self.0);
        let found = state
            .items
            .iter()
            .filter(|(_, item)| {
                attributes
                    .iter()
                    .all(|(key, value)| item.attributes.get(key) == Some(value))
            })
            .map(|(name, _)| path(name))
            .collect();
        if state.locked {
            (Vec::new(), found)
        } else {
            (found, Vec::new())
        }
    }

    fn unlock(&self, objects: Vec<OwnedObjectPath>) -> (Vec<OwnedObjectPath>, OwnedObjectPath) {
        let mut state = lock(&self.0);
        if state.locked {
            state.asked = Some(Asked::Unlock);
            (Vec::new(), path(PROMPT))
        } else {
            (objects, path("/"))
        }
    }

    fn get_secrets(
        &self,
        items: Vec<OwnedObjectPath>,
        session: OwnedObjectPath,
    ) -> fdo::Result<HashMap<OwnedObjectPath, Secret>> {
        let mut state = lock(&self.0);
        if state.locked {
            return Err(fdo::Error::Failed("locked".into()));
        }
        let mut secrets = HashMap::new();
        for name in items {
            let password = state.items[name.as_str()].password.clone();
            let (start, secret) = match &state.key {
                Some(key) => key.encrypt(&password).unwrap(),
                None => (Vec::new(), password),
            };
            state.on_the_wire.push(secret.clone());
            secrets.insert(name, (session.clone(), start, secret, "text/plain".into()));
        }
        Ok(secrets)
    }

    fn read_alias(&self, name: &str) -> OwnedObjectPath {
        let known = name == "default" && !lock(&self.0).empty;
        path(if known { LOGIN } else { "/" })
    }

    fn create_collection(
        &self,
        properties: HashMap<String, OwnedValue>,
        alias: &str,
    ) -> (OwnedObjectPath, OwnedObjectPath) {
        assert!(properties.contains_key("org.freedesktop.Secret.Collection.Label"));
        assert_eq!(alias, "default");
        lock(&self.0).asked = Some(Asked::Create);
        (path("/"), path(PROMPT))
    }
}

#[interface(name = "org.freedesktop.Secret.Collection")]
impl Collection {
    #[zbus(property)]
    fn locked(&self) -> bool {
        lock(&self.0).locked
    }

    async fn create_item(
        &self,
        properties: HashMap<String, OwnedValue>,
        secret: Secret,
        replace: bool,
        #[zbus(object_server)] server: &zbus::ObjectServer,
    ) -> fdo::Result<(OwnedObjectPath, OwnedObjectPath)> {
        let get = |name: &str| {
            properties[&format!("org.freedesktop.Secret.Item.{name}")]
                .try_clone()
                .unwrap()
        };
        let name = {
            let mut state = lock(&self.0);
            if state.locked {
                return Err(fdo::Error::Failed("locked".into()));
            }
            let (session, start, sent, _) = secret;
            assert_eq!(session.as_str(), SESSION);
            state.on_the_wire.push(sent.clone());
            let password = match &state.key {
                Some(key) => key.decrypt(&start, &sent).unwrap(),
                None => sent,
            };
            let stored = Stored {
                label: get("Label").try_into().unwrap(),
                attributes: get("Attributes").try_into().unwrap(),
                password,
            };
            let same = state
                .items
                .iter()
                .find(|(_, item)| replace && item.attributes == stored.attributes)
                .map(|(name, _)| name.clone());
            state.next += 1;
            let name = same.unwrap_or_else(|| format!("{LOGIN}/{}", state.next));
            state.items.insert(name.clone(), stored);
            name
        };
        let _ = server
            .at(name.clone(), Item(self.0.clone(), name.clone()))
            .await;
        Ok((path(&name), path("/")))
    }
}

#[interface(name = "org.freedesktop.Secret.Item")]
impl Item {
    #[zbus(property)]
    fn attributes(&self) -> HashMap<String, String> {
        lock(&self.0).items[&self.1].attributes.clone()
    }

    fn delete(&self) -> OwnedObjectPath {
        lock(&self.0).items.remove(&self.1);
        path("/")
    }
}

#[interface(name = "org.freedesktop.Secret.Prompt")]
impl Prompt {
    async fn prompt(
        &self,
        _window: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let (person, value) = {
            let mut state = lock(&self.0);
            state.prompts += 1;
            let asked = state.asked.take();
            let agrees = state.person == Person::Agrees;
            let value = match asked {
                Some(Asked::Unlock) => {
                    state.locked &= !agrees;
                    Value::from(vec![path(LOGIN)])
                }
                Some(Asked::Create) => {
                    state.empty &= !agrees;
                    Value::from(path(LOGIN))
                }
                None => Value::from(""),
            };
            (state.person, value)
        };
        if person != Person::Leaves {
            Self::completed(&emitter, person == Person::Refuses, value).await?;
        }
        Ok(())
    }

    async fn dismiss(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> fdo::Result<()> {
        lock(&self.0).dismissed += 1;
        Self::completed(&emitter, true, Value::from("")).await?;
        Ok(())
    }

    #[zbus(signal)]
    async fn completed(
        emitter: &SignalEmitter<'_>,
        dismissed: bool,
        result: Value<'_>,
    ) -> zbus::Result<()>;
}

struct Bus {
    daemon: Child,
    address: String,
    _folder: TempDir,
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

fn bus() -> Option<Bus> {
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
        .args(["--nofork", "--nopidfile", "--nosyslog", "--print-address"])
        .arg("--config-file")
        .arg(&config)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut address = String::new();
    BufReader::new(daemon.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    Some(Bus {
        daemon,
        address: address.trim().to_string(),
        _folder: folder,
    })
}

struct Keyring {
    vault: SecretService,
    state: Shared,
    _service: Connection,
    bus: Bus,
}

fn keyring(change: impl FnOnce(&mut State)) -> Option<Keyring> {
    let bus = bus()?;
    let mut state = State::default();
    change(&mut state);
    let state: Shared = Arc::new(Mutex::new(state));
    let service = Builder::address(bus.address.as_str())
        .unwrap()
        .serve_at(ROOT, Service(state.clone()))
        .unwrap()
        .serve_at(LOGIN, Collection(state.clone()))
        .unwrap()
        .serve_at(PROMPT, Prompt(state.clone()))
        .unwrap()
        .name(SERVICE)
        .unwrap()
        .build()
        .unwrap();
    Some(Keyring {
        vault: SecretService {
            address: Some(bus.address.clone()),
            patience: None,
        },
        state,
        _service: service,
        bus,
    })
}

fn login(user: &str, password: &str) -> Credentials {
    Credentials {
        user: user.into(),
        domain: "HOME".into(),
        password: password.into(),
        anonymous: false,
    }
}

impl Keyring {
    fn save(&self, uri: &str, credentials: &Credentials) {
        self.vault
            .save(uri, credentials, &Control::default())
            .unwrap();
    }

    fn find(&self, uri: &str) -> Option<Credentials> {
        self.vault.find(uri, &Control::default()).unwrap()
    }

    fn forget(&self, uri: &str) -> usize {
        self.vault.forget(uri, &Control::default()).unwrap()
    }

    fn count(&self) -> usize {
        lock(&self.state).items.len()
    }
}

#[test]
fn a_password_is_kept_encrypted_on_the_bus_and_found_again() {
    let Some(keyring) = keyring(|_| {}) else {
        return;
    };
    assert!(keyring.vault.answers());
    let mine = login("me", "hunter2 ü\u{1f511}");
    assert_eq!(keyring.find("smb://nas/media"), None);
    keyring.save("smb://nas/media", &mine);
    assert_eq!(keyring.find("smb://nas/media"), Some(mine.clone()));
    assert_eq!(keyring.find("smb://NAS./other"), Some(mine.clone()));
    assert_eq!(keyring.find("smb://nas:4450/media"), None);
    assert_eq!(keyring.find("sftp://nas/media"), None);
    assert_eq!(keyring.find("nfs://nas/media"), None);

    let state = lock(&keyring.state);
    assert!(state.algorithms.iter().all(|name| name == cipher::NAME));
    assert!(state.on_the_wire.len() >= 2);
    for sent in &state.on_the_wire {
        assert_ne!(*sent, mine.password.as_bytes());
        assert_eq!(sent.len() % 16, 0);
    }
    let stored = state.items.values().next().unwrap();
    assert_eq!(stored.password, mine.password.as_bytes());
    assert_eq!(stored.label, "zestfiles: smb://nas");
    assert_eq!(stored.attributes["xdg:schema"], SCHEMA);
    assert!(!format!("{:?}", stored.attributes).contains("hunter2"));
}

#[test]
fn a_service_without_encryption_is_used_too() {
    let Some(keyring) = keyring(|state| state.plain_only = true) else {
        return;
    };
    let mine = login("me", "hunter2");
    keyring.save("sftp://box", &mine);
    assert_eq!(keyring.find("sftp://box/srv"), Some(mine));
    let state = lock(&keyring.state);
    assert_eq!(state.algorithms[..2], [cipher::NAME, "plain"]);
}

#[test]
fn a_new_password_replaces_the_old_one_also_with_another_user() {
    let Some(keyring) = keyring(|_| {}) else {
        return;
    };
    keyring.save("smb://nas", &login("me", "one"));
    keyring.save("smb://nas", &login("me", "two"));
    assert_eq!(keyring.count(), 1);
    keyring.save("smb://nas/media", &login("you", "three"));
    assert_eq!(keyring.count(), 1);
    assert_eq!(keyring.find("smb://nas"), Some(login("you", "three")));
    keyring.save("smb://me@nas", &login("me", "four"));
    assert_eq!(keyring.count(), 2);
    assert_eq!(keyring.find("smb://nas"), Some(login("you", "three")));
    assert_eq!(keyring.find("smb://me@nas"), Some(login("me", "four")));
    assert_eq!(keyring.find("smb://you@nas"), Some(login("you", "three")));
    assert_eq!(keyring.find("smb://they@nas"), None);
}

#[test]
fn only_the_password_of_that_server_is_forgotten() {
    let Some(keyring) = keyring(|state| {
        state.items.insert(
            format!("{LOGIN}/other"),
            Stored {
                label: "Network password".into(),
                attributes: HashMap::from([
                    (
                        "xdg:schema".into(),
                        "org.gnome.keyring.NetworkPassword".into(),
                    ),
                    ("server".into(), "smb://nas".into()),
                    ("account".into(), String::new()),
                ]),
                password: b"foreign".to_vec(),
            },
        );
    }) else {
        return;
    };
    assert_eq!(keyring.find("smb://nas"), None);
    keyring.save("smb://nas", &login("me", "one"));
    keyring.save("smb://other", &login("me", "two"));
    assert_eq!(keyring.forget("smb://nas/media"), 1);
    assert_eq!(keyring.forget("smb://nas/media"), 0);
    assert_eq!(keyring.find("smb://nas"), None);
    assert_eq!(keyring.find("smb://other"), Some(login("me", "two")));
    assert_eq!(keyring.count(), 2);
}

#[test]
fn a_locked_keyring_asks_only_when_it_has_the_password() {
    let Some(keyring) = keyring(|_| {}) else {
        return;
    };
    let mine = login("me", "one");
    keyring.save("smb://nas", &mine);
    lock(&keyring.state).locked = true;
    assert_eq!(keyring.find("smb://elsewhere"), None);
    assert_eq!(lock(&keyring.state).prompts, 0);

    lock(&keyring.state).person = Person::Refuses;
    let refused = keyring.vault.find("smb://nas", &Control::default());
    assert!(matches!(refused, Err(Error::Cancelled)));
    let refused = keyring.vault.save("smb://new", &mine, &Control::default());
    assert!(matches!(refused, Err(Error::Cancelled)));
    assert_eq!(keyring.count(), 1);

    lock(&keyring.state).person = Person::Agrees;
    assert_eq!(keyring.find("smb://nas"), Some(mine.clone()));
    assert_eq!(lock(&keyring.state).prompts, 3);
    lock(&keyring.state).locked = true;
    keyring.save("smb://new", &mine);
    assert_eq!(keyring.count(), 2);
}

#[test]
fn the_first_keyring_is_created() {
    let Some(keyring) = keyring(|state| state.empty = true) else {
        return;
    };
    lock(&keyring.state).person = Person::Refuses;
    let refused = keyring
        .vault
        .save("smb://nas", &login("me", "one"), &Control::default());
    assert!(matches!(refused, Err(Error::Cancelled)));
    lock(&keyring.state).person = Person::Agrees;
    keyring.save("smb://nas", &login("me", "one"));
    assert_eq!(keyring.find("smb://nas"), Some(login("me", "one")));
}

#[test]
fn waiting_for_the_keyring_can_be_cancelled() {
    let Some(keyring) = keyring(|_| {}) else {
        return;
    };
    keyring.save("smb://nas", &login("me", "one"));
    {
        let mut state = lock(&keyring.state);
        state.locked = true;
        state.person = Person::Leaves;
    }
    let control = Control::default();
    let started = Instant::now();
    let result = thread::scope(|scope| {
        let waiting = scope.spawn(|| keyring.vault.find("smb://nas", &control));
        while lock(&keyring.state).prompts == 0 {
            assert!(!waiting.is_finished(), "nothing was asked");
            thread::sleep(Duration::from_millis(2));
        }
        control.cancel();
        waiting.join().unwrap()
    });
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(started.elapsed() < Duration::from_secs(60));
    assert_eq!(lock(&keyring.state).dismissed, 1);
}

#[test]
fn problems_are_told_without_the_password() {
    let Some(bus) = bus() else {
        return;
    };
    let vault = SecretService {
        address: Some(bus.address.clone()),
        patience: None,
    };
    assert!(!vault.answers());
    let secret = login("me", "hunter2");
    let nobody = vault.save("smb://nas", &secret, &Control::default());
    assert_eq!(
        nobody.unwrap_err().to_string(),
        "No program that stores passwords is running"
    );
    let nowhere = SecretService {
        address: Some("unix:path=/nonexistent/bus".into()),
        patience: None,
    };
    assert!(!nowhere.answers());

    let Some(keyring) = keyring(|state| state.broken = true) else {
        return;
    };
    assert!(!keyring.vault.answers());
    let failed = keyring
        .vault
        .save("smb://nas", &secret, &Control::default());
    let text = failed.unwrap_err().to_string();
    assert_eq!(text, "The program that stores passwords reported Failed");
    let state = lock(&keyring.state);
    assert!(state.algorithms.iter().all(|name| name == cipher::NAME));
    assert!(!format!("{secret:?}").contains("hunter2"));
}

#[test]
fn a_silent_service_is_not_waited_for() {
    let Some(mut keyring) = keyring(|state| state.silent = true) else {
        return;
    };
    keyring.vault.patience = Some(Duration::from_millis(50));
    let vault = keyring.vault.clone();
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let _ = sender.send(vault.find("smb://nas", &Control::default()));
    });
    let answer = receiver.recv_timeout(Duration::from_secs(20)).unwrap();
    assert_eq!(
        answer.unwrap_err().to_string(),
        "The program that stores passwords does not answer"
    );
}

#[test]
fn programs_with_libsecret_read_the_same_password() {
    let Some(tool) = find_program("secret-tool") else {
        eprintln!("skipped, secret-tool is not installed");
        return;
    };
    let Some(keyring) = keyring(|_| {}) else {
        return;
    };
    keyring.save("smb://nas/media", &login("me", "hunter2 ü"));
    let output = Command::new(tool)
        .args(["lookup", "xdg:schema", SCHEMA, "server", "smb://nas"])
        .env_clear()
        .env("DBUS_SESSION_BUS_ADDRESS", &keyring.bus.address)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim_end(),
        "hunter2 ü",
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let state = lock(&keyring.state);
    let algorithms = &state.algorithms;
    assert_eq!(algorithms.last().map(String::as_str), Some(cipher::NAME));
}
