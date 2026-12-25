mod bookmarks;
mod far;
mod groups;
mod hidden;
mod removal;
pub mod server;

use crate::support::{Screen, plain, sample, write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use zestfiles::app::dialog::Dialog;
use zestfiles::app::drives::{Arrival, DriveMessage, DriveTask};
use zestfiles::app::effect::Effect;
use zestfiles::app::message::{Failure, FailureKind, Loaded, Message};
use zestfiles::app::outside::Outside;
use zestfiles::secrets::Vault;
use zestfiles_core::config::OnConnect;
use zestfiles_core::devices::{Device, DeviceKind};
use zestfiles_core::network::{Attempt, Credentials, Server, login_place};
use zestfiles_core::{Control, Error, Result};

pub fn stick(disk: &str, part: u32, label: &str) -> Device {
    Device {
        node: format!("/dev/{disk}{part}").into(),
        parent: Some(Path::new("/dev").join(disk)),
        label: label.into(),
        file_system: "vfat".into(),
        size: 32_000_000_000,
        mount: None,
        kind: DeviceKind::Removable,
        ejectable: true,
        locked: false,
        system: false,
        uuid: format!("{disk}-{part}"),
    }
}

pub fn internal() -> Device {
    Device {
        kind: DeviceKind::Internal,
        ejectable: false,
        ..stick("sdz", 9, "Data")
    }
}

fn attach(screen: &Screen, disk: &str, number: u32, properties: &str) {
    let arrivals = &screen.app.env.arrivals;
    for part in ["", "1", "2"] {
        let block = arrivals.blocks.join(format!("{disk}{part}"));
        let device = format!("8:{number}{part}");
        write(block.join("dev"), &device);
        write(block.join("diskseq"), number.to_string());
        write(arrivals.udev.join(format!("b{device}")), properties);
    }
}

pub fn devices(screen: &mut Screen, devices: &[Device]) {
    screen.send(Message::Loaded(Loaded::Devices(
        devices
            .iter()
            .map(|device| (device.clone(), None))
            .collect(),
    )));
}

fn screen(on_connect: OnConnect) -> Screen {
    let mut config = plain();
    config.behaviour.on_connect = on_connect;
    let mut screen = Screen::with(config, sample);
    devices(&mut screen, &[internal()]);
    screen
}

fn mounts(screen: &Screen) -> Vec<(Vec<String>, bool)> {
    screen
        .performed
        .iter()
        .filter_map(|effect| match effect {
            Effect::Drives(DriveTask::Mount(volumes, open)) => Some((
                volumes.iter().map(|volume| volume.label.clone()).collect(),
                *open,
            )),
            _ => None,
        })
        .collect()
}

fn finish_mount(screen: &mut Screen, device: &Device, path: &Path, open: bool) {
    screen.send(Message::Drives(DriveMessage::Mounted {
        open,
        results: vec![(device.clone(), Ok(path.to_path_buf()))],
    }));
}

#[test]
fn a_missing_program_for_drives_is_told_once() {
    let mut screen = screen(OnConnect::Show);
    let missing = || Message::Loaded(Loaded::NoDevices("lsblk is not installed".into()));
    let told = "Drives cannot be listed: lsblk is not installed";
    screen.send(missing());
    assert_eq!(screen.toasts(), [told]);
    screen.app.toasts.clear();
    screen.send(missing());
    assert!(screen.toasts().is_empty());
    devices(&mut screen, &[internal()]);
    screen.send(missing());
    assert_eq!(screen.toasts(), [told]);
}

#[test]
fn a_new_drive_is_offered_once_with_buttons() {
    let mut screen = screen(OnConnect::Show);
    attach(&screen, "sdq", 41, "");
    let photos = stick("sdq", 1, "Photos");
    let plugged = [internal(), photos.clone()];
    devices(&mut screen, &plugged);
    assert_eq!(screen.toasts(), ["Photos is connected"]);
    assert!(mounts(&screen).is_empty());
    screen.click("Mount");
    assert_eq!(mounts(&screen), [(vec!["Photos".to_string()], false)]);
    assert!(screen.toasts().is_empty());
    assert!(screen.app.sidebar.busy.contains(&photos.node));

    let folder = screen.path("Pictures");
    finish_mount(&mut screen, &photos, &folder, false);
    assert!(screen.app.sidebar.busy.is_empty());
    assert_eq!(screen.toasts(), ["Photos is mounted"]);
    screen.click("Open");
    assert_eq!(screen.app.pane().folder(), Some(folder.as_path()));
    assert_eq!(screen.app.tabs.len(), 1);

    devices(&mut screen, &plugged);
    assert!(screen.toasts().is_empty());
    devices(&mut screen, &[internal()]);
    devices(&mut screen, &plugged);
    assert!(screen.toasts().is_empty());
    devices(&mut screen, &[internal()]);
    attach(&screen, "sdq", 42, "");
    devices(&mut screen, &plugged);
    assert_eq!(screen.toasts(), ["Photos is connected"]);
}

#[test]
fn the_open_button_mounts_and_opens() {
    let mut screen = screen(OnConnect::Show);
    let photos = stick("sdq", 1, "Photos");
    devices(&mut screen, &[internal(), photos.clone()]);
    screen.click("Open");
    let mounts = |effect: &Effect| matches!(effect, Effect::Mount(device, _) if **device == photos);
    assert!(screen.did(mounts));
}

#[test]
fn drives_that_were_there_at_the_start_are_not_announced() {
    let mut screen = Screen::with(plain(), sample);
    let first = [internal(), stick("sdq", 1, "Photos")];
    devices(&mut screen, &first);
    devices(&mut screen, &first);
    let disk = Device {
        ejectable: false,
        kind: DeviceKind::Internal,
        ..stick("sdr", 1, "Archive")
    };
    let image = stick("loop4", 1, "Disc image");
    let mut later = first.to_vec();
    later.extend([disk, image]);
    devices(&mut screen, &later);
    assert!(screen.toasts().is_empty());
}

#[test]
fn a_drive_that_udisks_ignores_is_left_alone() {
    for on_connect in [OnConnect::Show, OnConnect::Mount, OnConnect::Open] {
        let mut screen = screen(on_connect);
        attach(&screen, "sdq", 41, "E:UDISKS_IGNORE=1\n");
        devices(&mut screen, &[internal(), stick("sdq", 1, "Photos")]);
        assert!(screen.toasts().is_empty());
        assert!(mounts(&screen).is_empty());
        let claims = screen.app.env.arrivals.claims.clone().unwrap();
        assert!(!claims.exists());
    }
}

#[test]
fn a_drive_is_handled_by_one_of_several_windows() {
    let mut first = screen(OnConnect::Mount);
    let mut second = {
        let mut config = plain();
        config.behaviour.on_connect = OnConnect::Mount;
        let shared = first.app.env.arrivals.clone();
        let mut screen = Screen::with_env(config, sample, |env| env.arrivals = shared);
        devices(&mut screen, &[internal()]);
        screen
    };
    attach(&first, "sdq", 41, "");
    let plugged = [internal(), stick("sdq", 1, "Photos")];
    devices(&mut first, &plugged);
    devices(&mut second, &plugged);
    assert_eq!(mounts(&first), [(vec!["Photos".to_string()], false)]);
    assert!(mounts(&second).is_empty());
    assert!(second.toasts().is_empty());
}

#[test]
fn every_volume_of_a_drive_is_mounted_also_when_it_appears_later() {
    let mut screen = screen(OnConnect::Mount);
    attach(&screen, "sdq", 41, "");
    let one = stick("sdq", 1, "One");
    let two = stick("sdq", 2, "Two");
    let opened = Device {
        node: "/dev/mapper/luks-1".into(),
        ..stick("sdq", 3, "Inside")
    };
    devices(&mut screen, &[internal(), one.clone()]);
    devices(&mut screen, &[internal(), one.clone(), two.clone()]);
    assert_eq!(
        mounts(&screen),
        [
            (vec!["One".to_string()], false),
            (vec!["Two".to_string()], false)
        ]
    );
    devices(&mut screen, &[internal(), one, two, opened]);
    assert_eq!(mounts(&screen).len(), 2);
}

#[test]
fn a_drive_is_opened_in_a_new_tab() {
    let mut screen = screen(OnConnect::Open);
    let photos = stick("sdq", 1, "Photos");
    devices(&mut screen, &[internal(), photos.clone()]);
    assert_eq!(mounts(&screen), [(vec!["Photos".to_string()], true)]);
    let folder = screen.path("Pictures");
    finish_mount(&mut screen, &photos, &folder, true);
    assert_eq!(screen.app.tabs.len(), 2);
    assert_eq!(screen.app.active, 1);
    assert_eq!(screen.app.pane().folder(), Some(folder.as_path()));

    screen.key("ctrl+shift+n");
    assert_eq!(screen.app.dialogs.len(), 1);
    finish_mount(&mut screen, &photos, &folder, true);
    assert_eq!(screen.app.tabs.len(), 3);
    assert_eq!(screen.app.active, 1);
}

#[test]
fn a_locked_or_manual_drive_is_only_offered() {
    let mut screen = screen(OnConnect::Open);
    let vault = Device {
        locked: true,
        kind: DeviceKind::Encrypted,
        ..stick("sdq", 1, "Vault")
    };
    devices(&mut screen, &[internal(), vault.clone()]);
    assert_eq!(screen.toasts(), ["Vault is connected"]);
    assert!(!screen.shows("Mount"));
    screen.click("Unlock");
    assert_eq!(screen.app.dialogs.len(), 1);
    screen.key("escape");

    attach(&screen, "sdr", 42, "E:UDISKS_AUTO=0\n");
    devices(&mut screen, &[internal(), vault, stick("sdr", 1, "Camera")]);
    assert_eq!(screen.toasts(), ["Camera is connected"]);
    assert!(mounts(&screen).is_empty());
}

#[test]
fn only_volumes_that_can_be_mounted_are_mounted() {
    let mut screen = screen(OnConnect::Mount);
    let locked = Device {
        locked: true,
        kind: DeviceKind::Encrypted,
        ..stick("sdq", 1, "Vault")
    };
    let mounted = Device {
        mount: Some(screen.path("Pictures")),
        ..stick("sdq", 2, "Pictures")
    };
    let system = Device {
        system: true,
        ..stick("sdq", 3, "Recovery")
    };
    let photos = stick("sdq", 4, "Photos");
    devices(&mut screen, &[internal(), locked, mounted, system, photos]);
    assert_eq!(mounts(&screen), [(vec!["Photos".to_string()], false)]);

    let system = Device {
        system: true,
        ..stick("sdr", 1, "Recovery")
    };
    devices(&mut screen, &[internal(), system]);
    assert_eq!(mounts(&screen).len(), 1);
}

#[test]
fn a_drive_that_is_gone_when_its_turn_comes_is_left_alone() {
    for on_connect in [OnConnect::Show, OnConnect::Mount, OnConnect::Open] {
        let mut screen = screen(on_connect);
        screen.send(Message::Drives(DriveMessage::Connected(vec![Arrival {
            disk: "/dev/sdq".into(),
            volumes: vec![stick("sdq", 1, "Photos")],
            late: false,
            manual: false,
        }])));
        assert!(screen.toasts().is_empty());
        assert!(mounts(&screen).is_empty());
    }
}

#[test]
fn nothing_happens_when_new_drives_are_not_wanted() {
    let mut screen = screen(OnConnect::Nothing);
    devices(&mut screen, &[internal(), stick("sdq", 1, "Photos")]);
    assert!(screen.toasts().is_empty());
    assert!(!screen.did(|effect| matches!(effect, Effect::Drives(_))));
    let mut config = screen.app.config.clone();
    config.behaviour.on_connect = OnConnect::Show;
    screen.app.configure(config, false);
    devices(
        &mut screen,
        &[
            internal(),
            stick("sdq", 1, "Photos"),
            stick("sdr", 1, "Music"),
        ],
    );
    assert_eq!(screen.toasts(), ["Music is connected"]);
}

#[test]
fn the_offer_goes_away_with_the_drive_and_after_a_while() {
    let mut screen = screen(OnConnect::Show);
    let photos = stick("sdq", 1, "Photos");
    devices(&mut screen, &[internal(), photos.clone()]);
    assert_eq!(screen.toasts().len(), 1);
    devices(&mut screen, &[internal()]);
    assert!(screen.toasts().is_empty());
    attach(&screen, "sdq", 43, "");
    devices(&mut screen, &[internal(), photos]);
    assert_eq!(screen.toasts().len(), 1);
    screen.later(Duration::from_secs(15));
    assert_eq!(screen.toasts().len(), 1);
    screen.later(Duration::from_secs(21));
    assert!(screen.toasts().is_empty());
}

#[test]
fn a_failed_mount_is_reported_and_the_rest_can_be_opened() {
    let mut screen = screen(OnConnect::Mount);
    let (one, two) = (stick("sdq", 1, "One"), stick("sdq", 2, "Two"));
    devices(&mut screen, &[internal(), one.clone(), two.clone()]);
    let folder = screen.path("Music");
    let failure = |kind, text: &str| Failure {
        kind,
        text: text.into(),
    };
    screen.send(Message::Drives(DriveMessage::Mounted {
        open: false,
        results: vec![
            (
                one.clone(),
                Err(failure(FailureKind::Other, "One could not be mounted")),
            ),
            (two.clone(), Ok(folder.clone())),
        ],
    }));
    assert_eq!(
        screen.toasts(),
        ["One could not be mounted", "Two is mounted"]
    );
    screen.app.toasts.clear();
    screen.send(Message::Drives(DriveMessage::Mounted {
        open: true,
        results: vec![(one, Err(failure(FailureKind::Cancelled, "Cancelled")))],
    }));
    assert!(screen.toasts().is_empty());
    assert_eq!(screen.app.tabs.len(), 1);
}

#[test]
fn both_buttons_fit_into_a_small_window_with_large_text() {
    for (width, size) in [(1200.0, 11.0), (700.0, 14.0), (420.0, 14.0), (420.0, 24.0)] {
        let mut config = plain();
        config.appearance.font_size = size;
        config.behaviour.on_connect = OnConnect::Show;
        let mut screen = Screen::with(config, sample);
        screen.resize(width, 600.0);
        devices(&mut screen, &[]);
        devices(
            &mut screen,
            &[stick(
                "sdq",
                1,
                "Pictures and films of the whole family from 2019 to 2026",
            )],
        );
        let open = screen.text_at("Open");
        let mount = screen.text_at("Mount");
        for bounds in [open, mount] {
            assert!(bounds.x > 0.0 && bounds.x + bounds.width < width, "{width}");
            assert!(bounds.height < size * 2.0, "{width} {size}: {bounds:?}");
        }
        assert!(open.x + open.width < mount.x);
    }
}

#[derive(Debug, Default)]
struct World {
    password: String,
    saved: Option<(String, Credentials)>,
    closed: bool,
    connected: bool,
    tries: Vec<Option<String>>,
}

#[derive(Clone, Debug)]
struct Pretend {
    world: Arc<Mutex<World>>,
    folder: PathBuf,
}

impl Pretend {
    fn world(&self) -> MutexGuard<'_, World> {
        self.world.lock().unwrap()
    }
}

impl Vault for Pretend {
    fn answers(&self) -> bool {
        !self.world().closed
    }

    fn find(&self, uri: &str, _control: &Control) -> Result<Option<Credentials>> {
        let place = login_place(uri).map(|(server, _)| server);
        let world = self.world();
        let saved = world.saved.as_ref();
        Ok(saved
            .filter(|(server, _)| Some(server) == place.as_ref())
            .map(|(_, credentials)| credentials.clone()))
    }

    fn save(&self, uri: &str, credentials: &Credentials, _control: &Control) -> Result<()> {
        let mut world = self.world();
        if world.closed {
            return Err(Error::Cancelled);
        }
        let place = login_place(uri).map(|(server, _)| server);
        world.saved = place.map(|server| (server, credentials.clone()));
        Ok(())
    }

    fn forget(&self, _uri: &str, _control: &Control) -> Result<usize> {
        Ok(usize::from(self.world().saved.take().is_some()))
    }
}

impl Outside for Pretend {
    fn is_connected(&self, _uri: &str) -> bool {
        self.world().connected
    }

    fn attempt(
        &self,
        _uri: &str,
        credentials: Option<&Credentials>,
        _accept_host: bool,
        _control: &Control,
    ) -> Option<Result<Attempt>> {
        let mut world = self.world();
        let given = credentials.map(|credentials| credentials.password.clone());
        world.tries.push(given.clone());
        Some(match given {
            None => Err(Error::PasswordNeeded),
            Some(given) if given == world.password => Ok(Attempt::Mounted(self.folder.clone())),
            Some(_) => Err(Error::WrongPassword),
        })
    }

    fn vault(&self) -> Option<&dyn Vault> {
        Some(self)
    }
}

fn server(closed: bool) -> (Screen, Pretend) {
    let mut config = plain();
    config.servers = vec![Server {
        name: "Film server".into(),
        uri: "smb://nas/films".into(),
    }];
    let mut pretend = None;
    let screen = Screen::with_env(config, sample, |env| {
        let fresh = Pretend {
            world: Arc::new(Mutex::new(World {
                password: "hunter2".into(),
                closed,
                ..World::default()
            })),
            folder: env.home.join("Music"),
        };
        env.outside = Arc::new(fresh.clone());
        pretend = Some(fresh);
    });
    (screen, pretend.unwrap())
}

#[test]
fn a_saved_password_is_used_without_asking_and_can_be_forgotten() {
    let (mut screen, pretend) = server(false);
    let music = screen.path("Music");
    screen.click("Film server");
    assert!(screen.shows("Save the password"));
    assert!(!screen.shows("The password is not saved"));
    screen.write("hunter2");
    screen.click("Save the password");
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(screen.app.pane().folder(), Some(music.as_path()));
    let saved = pretend.world().saved.clone().unwrap();
    assert_eq!(saved.0, "smb://nas");
    assert_eq!(saved.1.password, "hunter2");

    let home = screen.home();
    screen.go(home);
    screen.click("Film server");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(screen.app.pane().folder(), Some(music.as_path()));
    assert_eq!(
        pretend.world().tries,
        [None, Some("hunter2".into()), Some("hunter2".into())]
    );

    screen.right_click("Film server");
    screen.choose("Forget the password");
    assert_eq!(pretend.world().saved, None);
    assert!(
        screen
            .toasts()
            .contains(&"The password for nas was removed".to_string())
    );
    screen.right_click("Film server");
    screen.choose("Forget the password");
    assert!(
        screen
            .toasts()
            .contains(&"No password is saved for nas".to_string())
    );
    let state = screen.app.env.config_file.parent().unwrap();
    for file in [
        state.join("config.toml"),
        screen.app.env.session_file.clone(),
    ] {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        assert!(!text.contains("hunter2"));
    }
    assert!(!format!("{:?}", screen.performed).contains("hunter2"));
}

#[test]
fn the_keyring_is_not_asked_for_a_server_that_is_connected() {
    for connected in [true, false] {
        let (mut screen, pretend) = server(false);
        let saved = Credentials {
            password: "hunter2".into(),
            ..Credentials::default()
        };
        pretend.world().saved = Some(("smb://nas".into(), saved));
        pretend.world().connected = connected;
        screen.click("Film server");
        let given = (!connected).then(|| "hunter2".to_string());
        assert_eq!(pretend.world().tries, [given]);
    }
}

#[test]
fn a_password_is_saved_only_with_the_tick() {
    let (mut screen, pretend) = server(false);
    screen.click("Film server");
    screen.write("hunter2");
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(pretend.world().saved, None);
}

#[test]
fn a_password_that_is_refused_is_not_saved() {
    let (mut screen, pretend) = server(false);
    screen.click("Film server");
    screen.write("wrong");
    screen.click("Save the password");
    screen.key("enter");
    assert!(screen.shows("The user name or password is wrong"));
    assert_eq!(pretend.world().saved, None);
    screen.key("escape");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(pretend.world().saved, None);
}

#[test]
fn a_saved_password_that_is_wrong_is_asked_again_and_replaced() {
    let (mut screen, pretend) = server(false);
    let old = Credentials {
        user: "ada".into(),
        domain: "HOME".into(),
        password: "old".into(),
        anonymous: false,
    };
    pretend.world().saved = Some(("smb://nas".into(), old.clone()));
    screen.click("Film server");
    assert!(screen.shows("The saved password was not accepted"));
    assert_eq!(pretend.world().tries, [Some("old".into())]);
    {
        let Some(Dialog::Connect(connect)) = screen.app.dialogs.last() else {
            panic!("no connect dialog");
        };
        assert_eq!(connect.credentials.user, "ada");
        assert_eq!(connect.credentials.domain, "HOME");
        assert_eq!(connect.credentials.password, "");
    }
    screen.write("hunter2");
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    let saved = pretend.world().saved.clone().unwrap().1;
    assert_eq!(
        (saved.user.as_str(), saved.password.as_str()),
        ("ada", "hunter2")
    );

    pretend.world().saved = Some(("smb://nas".into(), old));
    screen.click("Film server");
    screen.write("hunter2");
    screen.click("Save the password");
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(pretend.world().saved, None);
}

#[test]
fn the_tick_is_hidden_without_a_password_service() {
    let (mut screen, pretend) = server(true);
    screen.click("Film server");
    assert!(screen.shows("The password is not saved"));
    assert!(!screen.shows("Save the password"));
    screen.write("hunter2");
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(pretend.world().saved, None);
    screen.right_click("Film server");
    assert!(screen.shows("Copy address"));
    assert!(!screen.shows("Forget the password"));
}

#[test]
fn a_password_that_cannot_be_saved_is_reported() {
    let (mut screen, pretend) = server(false);
    screen.click("Film server");
    screen.write("hunter2");
    screen.click("Save the password");
    pretend.world().closed = true;
    screen.key("enter");
    assert!(screen.app.dialogs.is_empty());
    assert_eq!(screen.toasts(), ["The password was not saved"]);
}
