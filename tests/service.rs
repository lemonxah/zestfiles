use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread;
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy, fdo::DBusProxy};
use zestfiles::app::defaults::running;
use zestfiles::service::{Launch, NAME, PATH, run, serve};
use zestfiles_core::process::find_program;
use zestfiles_core::{Error, Result};

const INSIDE: &str = "ZESTFILES_TEST_BUS";
const PATIENCE: Duration = Duration::from_secs(20);

fn again(program: &Path) -> Command {
    let test = thread::current().name().expect("a test name").to_string();
    let mut command = Command::new(program);
    let mine = std::env::current_exe().unwrap();
    if program != mine {
        command.arg("--").arg(mine);
    }
    command.args(["--exact", &test, "--nocapture"]);
    command.env(INSIDE, "1");
    command
}

fn check(command: &mut Command) {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn on_a_private_bus(services: Option<(&Path, &Path)>, work: impl FnOnce()) {
    if std::env::var_os(INSIDE).is_some() {
        return work();
    }
    let Some(program) = find_program("dbus-run-session") else {
        eprintln!("skipped, dbus-run-session is not installed");
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let config = folder.path().join("bus.conf");
    let mut command = Command::new(program);
    let services = services.map_or_else(String::new, |(folder, seen)| {
        command.env("ZESTFILES_TEST_SEEN", seen);
        format!("<servicedir>{}</servicedir>", folder.display())
    });
    std::fs::write(
        &config,
        format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={}</listen>
  {services}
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
    command.arg("--config-file").arg(&config);
    let inner = again(&std::env::current_exe().unwrap());
    command
        .arg("--")
        .arg(inner.get_program())
        .args(inner.get_args())
        .env(INSIDE, "1");
    check(&mut command);
}

struct Service {
    bus: Connection,
    launches: Receiver<Launch>,
    done: Receiver<Result<()>>,
}

impl Service {
    fn start(idle: Duration) -> Self {
        let (sender, launches) = channel();
        let work = move || {
            serve(idle, move |launch| {
                if launch.arguments.iter().any(|text| text.ends_with("broken")) {
                    return Err(Error::MissingProgram("zestfiles".into()));
                }
                sender
                    .send(launch)
                    .map_err(|error| Error::Invalid(error.to_string()))
            })
        };
        Self::with(work, launches)
    }

    fn with(
        work: impl FnOnce() -> Result<()> + Send + 'static,
        launches: Receiver<Launch>,
    ) -> Self {
        let bus = Connection::session().unwrap();
        let proxy = DBusProxy::new(&bus).unwrap();
        let mut owners = proxy.receive_name_owner_changed().unwrap();
        let (ended, done) = channel();
        thread::spawn(move || ended.send(work()));
        owners
            .find(|signal| {
                let change = signal.args().unwrap();
                change.name == NAME && change.new_owner.is_some()
            })
            .expect("the name is taken");
        Self {
            bus,
            launches,
            done,
        }
    }

    fn call(&self, method: &str, uris: &[&str], id: &str) -> zbus::Result<()> {
        Proxy::new(&self.bus, NAME, PATH, NAME)?.call(method, &(uris, id))
    }

    fn is_running(&self) -> bool {
        matches!(self.done.try_recv(), Err(TryRecvError::Empty))
    }

    fn launched(&self) -> (Vec<String>, Option<String>) {
        let launch = self.launches.recv_timeout(PATIENCE).unwrap();
        (launch.arguments, launch.token)
    }
}

#[test]
fn every_method_starts_the_browser() {
    on_a_private_bus(None, || {
        let service = Service::start(PATIENCE);
        for (method, argument, id) in [
            ("ShowFolders", "file:///tmp/a%20b", "id-1"),
            ("ShowItems", "--select=file:///tmp/a%20b", ""),
            ("ShowItemProperties", "--properties=file:///tmp/a%20b", "x"),
        ] {
            service.call(method, &["file:///tmp/a%20b"], id).unwrap();
            assert_eq!(
                service.launched(),
                (
                    vec!["--new-window".into(), argument.into()],
                    (!id.is_empty()).then(|| id.into())
                )
            );
        }
        service.call("ShowItems", &["rubbish", "/tmp"], "").unwrap();
        service.call("ShowFolders", &[], "").unwrap();
        let failure = service
            .call("ShowFolders", &["file:///broken"], "")
            .unwrap_err();
        assert!(
            failure.to_string().contains("zestfiles is not installed"),
            "{failure}"
        );
        assert!(service.launches.try_recv().is_err());
    });
}

#[test]
fn the_service_ends_when_nobody_calls() {
    on_a_private_bus(None, || {
        let idle = Duration::from_millis(1500);
        let service = Service::start(idle);
        let started = Instant::now();
        while started.elapsed() < idle * 2 {
            service.call("ShowFolders", &["file:///tmp"], "").unwrap();
        }
        let quiet = Instant::now();
        assert!(service.is_running());
        service.done.recv_timeout(PATIENCE).unwrap().unwrap();
        assert!(quiet.elapsed() >= idle - Duration::from_millis(100));
        let proxy = DBusProxy::new(&service.bus).unwrap();
        assert!(!proxy.name_has_owner(NAME.try_into().unwrap()).unwrap());
    });
}

#[test]
fn a_second_service_does_not_take_over() {
    on_a_private_bus(None, || {
        let service = Service::start(PATIENCE);
        let error = serve(Duration::ZERO, |_| Ok(())).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Another program already answers org.freedesktop.FileManager1"
        );
        service.call("ShowFolders", &["file:///tmp"], "").unwrap();
    });
}

#[test]
fn a_missing_bus_is_reported() {
    if std::env::var_os(INSIDE).is_none() {
        let mut command = again(&std::env::current_exe().unwrap());
        return check(command.env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nowhere/bus"));
    }
    let error = serve(Duration::ZERO, |_| Ok(())).unwrap_err().to_string();
    assert!(
        error.starts_with("The session bus cannot be used: "),
        "{error}"
    );
}

#[test]
fn the_real_service_answers_and_stays() {
    on_a_private_bus(None, || {
        let service = Service::with(run, channel().1);
        for method in ["ShowFolders", "ShowItems", "ShowItemProperties"] {
            service.call(method, &["rubbish"], "").unwrap();
        }
        assert!(service.is_running());
    });
}

#[test]
fn the_bus_starts_the_program_from_the_service_file() {
    let folder = tempfile::tempdir().unwrap();
    let seen = std::env::var_os("ZESTFILES_TEST_SEEN")
        .map_or_else(|| folder.path().join("seen"), std::path::PathBuf::from);
    if std::env::var_os(INSIDE).is_none() {
        let program = folder.path().join("fake");
        std::fs::write(
            &program,
            format!("#!/bin/sh\necho \"$@\" > '{}'\nexit 1\n", seen.display()),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let service = include_str!("../data/org.freedesktop.FileManager1.service")
            .replace("@program@", program.to_str().unwrap());
        std::fs::write(
            folder.path().join("zestfiles.FileManager1.service"),
            service,
        )
        .unwrap();
    }
    on_a_private_bus(Some((folder.path(), &seen)), || {
        let bus = Connection::session().unwrap();
        let proxy = Proxy::new(&bus, NAME, PATH, NAME).unwrap();
        let answer: zbus::Result<()> = proxy.call("ShowFolders", &(["file:///tmp"], ""));
        assert!(answer.is_err());
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), "--service\n");
    });
}

#[test]
fn the_program_that_answers_is_found_without_starting_one() {
    let folder = tempfile::tempdir().unwrap();
    let seen = folder.path().join("seen");
    let services = folder.path().join("services");
    std::fs::create_dir(&services).unwrap();
    std::fs::write(
        services.join("any.service"),
        format!(
            "[D-BUS Service]\nName={NAME}\nExec=/bin/sh -c \"touch {}\"\n",
            seen.display()
        ),
    )
    .unwrap();
    on_a_private_bus(Some((&services, &seen)), || {
        assert_eq!(running(), None);
        let service = Service::start(PATIENCE);
        assert_eq!(running(), std::env::current_exe().ok());
        assert!(service.is_running());
    });
    assert!(!seen.exists());
}
