use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tempfile::TempDir;
use zbus::blocking::{Connection, Proxy, fdo::DBusProxy};
use zbus::zvariant::{ObjectPath, OwnedValue, Value};
use zestfiles::cli::{Run, parse};
use zestfiles::portal::{CANCELLED, CHOSEN, ENDED, INTERFACE, NAME, PATH, serve};
use zestfiles_core::Result;
use zestfiles_core::chooser::{Filter, Mode, Request, Rule};
use zestfiles_core::process::find_program;

const INSIDE: &str = "ZESTFILES_TEST_BUS";
const FOLDER: &str = "ZESTFILES_TEST_FOLDER";
const PATIENCE: Duration = Duration::from_secs(20);
const PORTAL: &str = include_str!("../data/zestfiles.portal");
const SERVICE: &str = include_str!("../data/org.freedesktop.impl.portal.desktop.zestfiles.service");
const PROGRAM: &str = r#"#!/bin/sh
folder=$(dirname "$0")
printf '%s\0' "$@" > "$folder/$$.new"
mv "$folder/$$.new" "$folder/$$.seen"
case "$*" in
    *--title=cancel*) exit 1 ;;
    *--title=fail*) exit 2 ;;
    *--title=rubbish*) echo nonsense ;;
    *--title=empty*) echo '{"uris":[],"choices":[],"filter":null}' ;;
    *--title=wait*) cat > "$folder/$$.open"; touch "$folder/$$.ended"; exit 1 ;;
    *--title=deaf*) exec sleep 1000 ;;
    *) echo '{"uris":["file:///a%20b","file:///%FF"],"choices":[["again","true"]],"filter":2}' ;;
esac
"#;

type Results = HashMap<String, OwnedValue>;
type Options<'a> = HashMap<&'a str, Value<'a>>;

fn on_a_private_bus(work: impl FnOnce(&Path)) {
    if std::env::var_os(INSIDE).is_some() {
        return work(&PathBuf::from(std::env::var_os(FOLDER).unwrap()));
    }
    let Some(program) = find_program("dbus-run-session") else {
        eprintln!("skipped, dbus-run-session is not installed");
        return;
    };
    let folder = TempDir::with_prefix("zestfiles-portal-").unwrap();
    let path = folder.path();
    let stand_in = path.join("stand-in");
    std::fs::write(&stand_in, PROGRAM).unwrap();
    std::fs::set_permissions(&stand_in, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        path.join("bus.conf"),
        format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={0}</listen>
  <servicedir>{0}</servicedir>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
            path.display()
        ),
    )
    .unwrap();
    let recorder = path.join("recorder");
    std::fs::write(&recorder, "#!/bin/sh\necho \"$@\" > \"$0.said\"\nexit 1\n").unwrap();
    std::fs::set_permissions(&recorder, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(
        path.join("zestfiles.service"),
        SERVICE.replace("@program@", recorder.to_str().unwrap()),
    )
    .unwrap();
    let test = thread::current().name().expect("a test name").to_string();
    let output = Command::new(program)
        .arg("--config-file")
        .arg(path.join("bus.conf"))
        .arg("--")
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", &test, "--nocapture"])
        .env(INSIDE, "1")
        .env(FOLDER, path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn until(what: &str, check: impl Fn() -> bool) {
    let started = Instant::now();
    while !check() {
        assert!(started.elapsed() < PATIENCE, "waited for {what}");
        thread::sleep(Duration::from_millis(5));
    }
}

struct Portal {
    bus: Connection,
    folder: PathBuf,
    done: Receiver<Result<()>>,
}

impl Portal {
    fn start(folder: &Path, idle: Duration, patience: Duration) -> Self {
        let bus = Connection::session().unwrap();
        let proxy = DBusProxy::new(&bus).unwrap();
        let mut owners = proxy.receive_name_owner_changed().unwrap();
        let (ended, done) = channel();
        let program = folder.join("stand-in");
        thread::spawn(move || ended.send(serve(idle, patience, program)));
        owners
            .find(|signal| {
                let change = signal.args().unwrap();
                change.name == NAME && change.new_owner.is_some()
            })
            .expect("the name is taken");
        Self {
            bus,
            folder: folder.into(),
            done,
        }
    }

    fn call(&self, method: &str, title: &str, options: Options<'_>) -> (u32, Results) {
        ask(&self.bus, method, "one", title, options).unwrap()
    }

    fn later(&self, handle: &'static str, title: &'static str) -> JoinHandle<(u32, Results)> {
        let bus = self.bus.clone();
        thread::spawn(move || ask(&bus, "OpenFile", handle, title, Options::new()).unwrap())
    }

    fn close(&self, handle: &str) -> zbus::Result<()> {
        let path = place(handle);
        Proxy::new(
            &self.bus,
            NAME,
            path.as_str(),
            "org.freedesktop.impl.portal.Request",
        )?
        .call("Close", &())
    }

    fn files(&self, ending: &str) -> Vec<PathBuf> {
        std::fs::read_dir(&self.folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|found| found == ending))
            .collect()
    }

    fn request(&self) -> Request {
        let seen = self.files("seen");
        let [file] = seen.as_slice() else {
            panic!("{} requests", seen.len());
        };
        let text = std::fs::read_to_string(file).unwrap();
        std::fs::remove_file(file).unwrap();
        let arguments = text.split_terminator('\0').map(str::to_string);
        match parse(arguments, Path::new("/nowhere")) {
            Run::Choose(request) => *request,
            other => panic!("{other:?}"),
        }
    }

    fn is_running(&self) -> bool {
        matches!(self.done.try_recv(), Err(TryRecvError::Empty))
    }
}

fn place(handle: &str) -> String {
    format!("{PATH}/request/1_2/{handle}")
}

fn ask(
    bus: &Connection,
    method: &str,
    handle: &str,
    title: &str,
    options: Options<'_>,
) -> zbus::Result<(u32, Results)> {
    let path = place(handle);
    let path = ObjectPath::try_from(path.as_str()).unwrap();
    Proxy::new(bus, NAME, PATH, INTERFACE)?.call(
        method,
        &(path, "org.some.App", "wayland:some-handle", title, options),
    )
}

#[test]
fn opening_passes_the_options_on_and_the_result_back() {
    on_a_private_bus(|folder| {
        let portal = Portal::start(folder, PATIENCE, PATIENCE);
        let text = ("Text", vec![(0u32, "*.txt")]);
        let pictures = ("Pictures", vec![(1u32, "image/*")]);
        let options = Options::from([
            ("multiple", true.into()),
            ("accept_label", "_Attach".into()),
            ("filters", vec![text, pictures.clone()].into()),
            ("current_folder", b"/tmp/a b\0".to_vec().into()),
        ]);
        let (response, results) = portal.call("OpenFile", "it's $(a) \"title\"", options);
        assert_eq!(response, CHOSEN);
        assert_eq!(
            Vec::<String>::try_from(results["uris"].try_clone().unwrap()).unwrap(),
            ["file:///a%20b", "file:///%FF"]
        );
        assert_eq!(*results["current_filter"], Value::from(pictures));
        assert_eq!(*results["choices"], Value::from(vec![("again", "true")]));
        assert_eq!(*results["writable"], Value::from(true));
        let request = portal.request();
        assert_eq!(request.mode, Mode::Open);
        assert_eq!(request.title, "it's $(a) \"title\"");
        assert_eq!(request.accept, "Attach");
        assert_eq!(request.folder, Some("/tmp/a b".into()));
        assert!(request.multiple && request.attached);
        assert_eq!(
            request.filters[1],
            Filter {
                name: "Pictures".into(),
                rules: vec![Rule::Mime("image/*".into())],
            }
        );
    });
}

#[test]
fn saving_has_its_own_methods() {
    on_a_private_bus(|folder| {
        let portal = Portal::start(folder, PATIENCE, PATIENCE);
        let options = Options::from([
            ("current_name", "a.txt".into()),
            ("current_file", b"/tmp/b.txt\0".to_vec().into()),
        ]);
        let (response, results) = portal.call("SaveFile", "", options);
        assert_eq!(response, CHOSEN);
        assert!(!results.contains_key("writable"));
        let request = portal.request();
        assert_eq!(request.mode, Mode::Save);
        assert_eq!(request.name, Some("a.txt".into()));
        assert_eq!(request.file, Some("/tmp/b.txt".into()));

        let files = vec![b"a\0".to_vec(), b"b\0".to_vec()];
        let options = Options::from([("files", files.into())]);
        assert_eq!(portal.call("SaveFiles", "", options).0, CHOSEN);
        let request = portal.request();
        assert_eq!(request.mode, Mode::SaveFiles);
        assert_eq!(request.files, ["a", "b"]);

        assert_eq!(portal.call("SaveFiles", "", Options::new()).0, ENDED);
        assert!(portal.files("seen").is_empty());
    });
}

#[test]
fn every_end_of_the_window_has_its_response() {
    on_a_private_bus(|folder| {
        let portal = Portal::start(folder, PATIENCE, PATIENCE);
        for (title, expected) in [
            ("cancel", CANCELLED),
            ("fail", ENDED),
            ("rubbish", ENDED),
            ("empty", ENDED),
        ] {
            let (response, results) = portal.call("OpenFile", title, Options::new());
            assert_eq!(response, expected, "{title}");
            assert!(results.is_empty(), "{title}");
        }
        std::fs::remove_file(portal.folder.join("stand-in")).unwrap();
        assert_eq!(portal.call("OpenFile", "", Options::new()).0, ENDED);
    });
}

#[test]
fn requests_run_side_by_side_and_close_one_by_one() {
    on_a_private_bus(|folder| {
        let portal = Portal::start(folder, PATIENCE, PATIENCE);
        let first = portal.later("first", "wait");
        let second = portal.later("second", "wait");
        until("two windows", || portal.files("open").len() == 2);
        assert_eq!(portal.call("OpenFile", "", Options::new()).0, CHOSEN);

        portal.close("second").unwrap();
        let (response, results) = second.join().unwrap();
        assert_eq!((response, results.len()), (ENDED, 0));
        assert!(!first.is_finished());
        assert_eq!(portal.files("ended").len(), 1, "it ends by itself");
        portal.close("first").unwrap();
        assert_eq!(first.join().unwrap().0, ENDED);
        assert!(portal.close("first").is_err(), "the request is gone");
    });
}

#[test]
fn a_window_that_does_not_close_is_ended() {
    on_a_private_bus(|folder| {
        let portal = Portal::start(folder, PATIENCE, Duration::from_millis(50));
        let call = portal.later("first", "deaf");
        until("the window", || portal.files("seen").len() == 1);
        portal.close("first").unwrap();
        assert_eq!(call.join().unwrap().0, ENDED);
        let seen = portal.files("seen");
        let process = Path::new("/proc").join(seen[0].file_stem().unwrap());
        assert!(!process.exists());
    });
}

#[test]
fn the_service_stays_while_a_window_is_open() {
    on_a_private_bus(|folder| {
        let idle = Duration::from_millis(200);
        let portal = Portal::start(folder, idle, PATIENCE);
        let call = portal.later("first", "wait");
        until("the window", || portal.files("open").len() == 1);
        thread::sleep(idle * 3);
        assert!(portal.is_running());
        portal.close("first").unwrap();
        assert_eq!(call.join().unwrap().0, ENDED);
        portal.done.recv_timeout(PATIENCE).unwrap().unwrap();
        let proxy = DBusProxy::new(&portal.bus).unwrap();
        assert!(!proxy.name_has_owner(NAME.try_into().unwrap()).unwrap());
    });
}

#[test]
fn a_second_service_does_not_take_over() {
    on_a_private_bus(|folder| {
        let _portal = Portal::start(folder, PATIENCE, PATIENCE);
        let error = serve(Duration::ZERO, Duration::ZERO, "/nowhere".into()).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("Another program already answers {NAME}")
        );
    });
}

#[test]
fn the_bus_starts_the_service_from_its_file() {
    on_a_private_bus(|folder| {
        let bus = Connection::session().unwrap();
        assert!(ask(&bus, "OpenFile", "one", "", Options::new()).is_err());
        let said = std::fs::read_to_string(folder.join("recorder.said")).unwrap();
        assert_eq!(said, "--portal\n");
        let words = said.split_whitespace().map(str::to_string);
        assert_eq!(parse(words, Path::new("/")), Run::Portal);
    });
}

#[test]
fn the_portal_file_names_the_service_and_the_interface() {
    let value = |name: &str| {
        let found = PORTAL.lines().find_map(|line| line.strip_prefix(name));
        found.unwrap_or_else(|| panic!("no {name}"))
    };
    assert_eq!(PORTAL.lines().next(), Some("[portal]"));
    assert_eq!(value("DBusName="), NAME);
    assert_eq!(value("Interfaces="), format!("{INTERFACE};"));
    assert!(SERVICE.contains(&format!("\nName={NAME}\n")));
}

#[test]
fn installing_puts_two_files_in_place_and_prints_the_setting() {
    if find_program("just").is_none() {
        eprintln!("skipped, just is not installed");
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    let just = |recipe: &str| {
        let output = Command::new("just")
            .arg(format!("destdir={}", folder.path().display()))
            .args(["prefix=/usr", recipe])
            .env("HOME", folder.path())
            .env("XDG_CONFIG_HOME", folder.path().join("config"))
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nowhere")
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let text = just("install-portal");
    assert!(text.contains(
        "\n[preferred]\ndefault=hyprland;gtk\norg.freedesktop.impl.portal.FileChooser=zestfiles\n"
    ));
    let share = folder.path().join("usr/share");
    let portal = share.join("xdg-desktop-portal/portals/zestfiles.portal");
    let service = share.join(format!("dbus-1/services/{NAME}.service"));
    assert_eq!(std::fs::read_to_string(&portal).unwrap(), PORTAL);
    assert_eq!(
        std::fs::read_to_string(&service).unwrap(),
        SERVICE.replace("@program@", "/usr/bin/zestfiles")
    );
    assert!(!folder.path().join("config").exists());
    just("uninstall-portal");
    assert!(!portal.exists() && !service.exists());
}
