use std::path::Path;
use std::process::{Command, Output};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use tempfile::TempDir;
use zestfiles_core::instance::{Instance, Request, folder_in};

const PATIENCE: Duration = Duration::from_secs(20);

struct Place {
    root: TempDir,
}

impl Place {
    fn new(setting: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let config = root.path().join("config/zestfiles");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::create_dir_all(root.path().join("home/a b")).unwrap();
        std::fs::write(
            config.join("config.toml"),
            format!("[behaviour]\nopen-folders-in = \"{setting}\"\n"),
        )
        .unwrap();
        Self { root }
    }

    fn window(&self) -> (Instance, Receiver<Request>) {
        let (sender, receiver) = channel();
        let folder = folder_in(self.root.path(), "nowhere".as_ref());
        let instance = Instance::listen(&folder, move |request| {
            let _ = sender.send(request);
        });
        (instance.unwrap(), receiver)
    }

    fn run(&self, arguments: &[&str]) -> Output {
        self.command(arguments).output().unwrap()
    }

    fn command(&self, arguments: &[&str]) -> Command {
        let path = |name: &str| self.root.path().join(name);
        let mut command = Command::new(env!("CARGO_BIN_EXE_zestfiles"));
        command
            .args(arguments)
            .current_dir(path("home"))
            .env_clear()
            .env("HOME", path("home"))
            .env("XDG_CONFIG_HOME", path("config"))
            .env("XDG_DATA_HOME", path("data"))
            .env("XDG_CACHE_HOME", path("cache"))
            .env("XDG_STATE_HOME", path("state"))
            .env("XDG_RUNTIME_DIR", self.root.path())
            .env("WAYLAND_DISPLAY", "nowhere")
            .env("XDG_ACTIVATION_TOKEN", "token-1");
        command
    }
}

#[test]
fn a_start_without_a_display_says_so() {
    let place = Place::new("window");
    let start = |variables: &[(&str, &str)], argument: &str| {
        let output = place
            .command(&[argument])
            .env_remove("WAYLAND_DISPLAY")
            .envs(variables.iter().copied())
            .output()
            .unwrap();
        assert!(!output.status.success());
        String::from_utf8(output.stderr).unwrap()
    };
    let none = "zestfiles: There is no display. WAYLAND_DISPLAY is not set\n";
    for argument in ["a b", "--choose"] {
        assert_eq!(start(&[], argument), none);
        assert_eq!(start(&[("WAYLAND_DISPLAY", "")], argument), none);
        let text = start(&[("WAYLAND_DISPLAY", "nowhere")], argument);
        let known = "zestfiles: The display nowhere cannot be used: ";
        assert!(text.starts_with(known), "{text}");
    }
}

#[test]
fn a_service_without_a_session_bus_says_so() {
    let place = Place::new("service");
    for argument in ["--service", "--portal"] {
        let output = place
            .command(&[argument])
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        let text = String::from_utf8(output.stderr).unwrap();
        let known = "zestfiles: The session bus cannot be used: ";
        assert!(text.starts_with(known), "{text}");
    }
}

#[test]
fn a_second_start_hands_its_folder_to_the_open_window() {
    let place = Place::new("tab");
    let (_window, received) = place.window();
    let output = place.run(&["a b", "--select", "a b/gone"]);
    assert!(output.status.success(), "{output:?}");
    let home = place.root.path().join("home").canonicalize().unwrap();
    let request = received.recv_timeout(PATIENCE).unwrap();
    assert_eq!(
        request,
        Request {
            locations: vec![format!("file://{}/a%20b", home.display())],
            select: vec![home.join("a b/gone")],
            properties: false,
            token: Some("token-1".into()),
        }
    );
}

#[test]
fn other_starts_open_their_own_window() {
    for (setting, arguments) in [
        ("window", vec!["a b"]),
        ("tab", vec![]),
        ("tab", vec!["--new-window", "a b"]),
    ] {
        let place = Place::new(setting);
        let (_window, received) = place.window();
        let output = place.run(&arguments);
        assert!(!output.status.success(), "{arguments:?} {output:?}");
        assert!(received.try_recv().is_err(), "{arguments:?}");
    }
}

#[test]
fn a_crashed_window_does_not_stop_the_next_start() {
    let place = Place::new("tab");
    let folder = folder_in(place.root.path(), "nowhere".as_ref());
    std::fs::create_dir_all(&folder).unwrap();
    let crashed = folder.join("1-1.sock");
    drop(std::os::unix::net::UnixListener::bind(&crashed).unwrap());
    let output = place.run(&["a b"]);
    assert!(!output.status.success());
    assert!(!Path::new(&crashed).exists());
}
