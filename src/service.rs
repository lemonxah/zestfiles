use std::path::Path;
use std::process::Command;
use std::sync::mpsc::{Sender, channel};
use std::time::Duration;
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::fdo;
use zestfiles_core::nav::{self, Input};
use zestfiles_core::places::{path_to_uri, uri_to_path};
use zestfiles_core::process::spawn_detached;
use zestfiles_core::{Error, Result};

pub const NAME: &str = "org.freedesktop.FileManager1";
pub const PATH: &str = "/org/freedesktop/FileManager1";
pub const TOKEN: &str = "XDG_ACTIVATION_TOKEN";
pub const IDLE: Duration = Duration::from_secs(60);

const FAREWELL: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    Folders,
    Items,
    Properties,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub arguments: Vec<String>,
    pub token: Option<String>,
}

fn file(uri: &str) -> Option<String> {
    uri_to_path(uri).map(|path| path_to_uri(&path))
}

fn folder(uri: &str) -> Option<String> {
    if let Some(uri) = file(uri) {
        return Some(uri);
    }
    let (scheme, _) = uri.split_once(':')?;
    let named = |letter: char| letter.is_ascii_alphanumeric() || matches!(letter, '+' | '-' | '.');
    if !scheme.chars().all(named) || uri.contains(char::is_control) {
        return None;
    }
    let root = Path::new("/");
    let opens = match nav::parse_input(uri, root, root) {
        Input::Remote(_) => true,
        Input::Location(location) => location.path().is_none(),
        Input::File(_) | Input::Missing(_) => false,
    };
    opens.then(|| uri.to_string())
}

pub fn launch(show: Show, uris: &[String], token: &str) -> Option<Launch> {
    let mut found: Vec<String> = Vec::new();
    for uri in uris {
        let known = match show {
            Show::Folders => folder(uri),
            Show::Items | Show::Properties => file(uri),
        };
        found.extend(known.filter(|uri| !found.contains(uri)));
    }
    if found.is_empty() {
        return None;
    }
    let option = match show {
        Show::Folders => None,
        Show::Items => Some("--select"),
        Show::Properties => Some("--properties"),
    };
    let mut arguments = vec!["--new-window".to_string()];
    arguments.extend(found.into_iter().map(|uri| match option {
        Some(option) => format!("{option}={uri}"),
        None => uri,
    }));
    Some(Launch {
        arguments,
        token: (!token.is_empty()).then(|| token.to_string()),
    })
}

pub fn command(program: &Path, launch: &Launch) -> Command {
    let mut command = Command::new(program);
    command.args(&launch.arguments).env_remove(TOKEN);
    if let Some(token) = &launch.token {
        command.env(TOKEN, token);
    }
    command
}

type Start = Box<dyn Fn(Launch) -> Result<()> + Send + Sync>;

struct FileManager {
    start: Start,
    calls: Sender<()>,
}

impl FileManager {
    fn show(&self, show: Show, uris: &[String], token: &str) -> fdo::Result<()> {
        let _ = self.calls.send(());
        launch(show, uris, token)
            .map_or(Ok(()), &self.start)
            .map_err(|error| fdo::Error::Failed(error.to_string()))
    }
}

#[zbus::interface(name = "org.freedesktop.FileManager1")]
impl FileManager {
    fn show_folders(&self, uris: Vec<String>, startup_id: &str) -> fdo::Result<()> {
        self.show(Show::Folders, &uris, startup_id)
    }

    fn show_items(&self, uris: Vec<String>, startup_id: &str) -> fdo::Result<()> {
        self.show(Show::Items, &uris, startup_id)
    }

    fn show_item_properties(&self, uris: Vec<String>, startup_id: &str) -> fdo::Result<()> {
        self.show(Show::Properties, &uris, startup_id)
    }
}

fn connect(manager: FileManager) -> zbus::Result<Connection> {
    Builder::session()?
        .serve_at(PATH, manager)?
        .name(NAME)?
        .replace_existing_names(false)
        .build()
}

pub fn serve(
    idle: Duration,
    start: impl Fn(Launch) -> Result<()> + Send + Sync + 'static,
) -> Result<()> {
    let (calls, called) = channel();
    let manager = FileManager {
        start: Box::new(start),
        calls,
    };
    let connection = connect(manager).map_err(|error| {
        Error::Invalid(match error {
            zbus::Error::NameTaken => format!("Another program already answers {NAME}"),
            error => format!("The session bus cannot be used: {error}"),
        })
    })?;
    while called.recv_timeout(idle).is_ok() {}
    let _ = connection.release_name(NAME);
    while called.recv_timeout(FAREWELL).is_ok() {}
    connection.graceful_shutdown();
    Ok(())
}

pub fn run() -> Result<()> {
    let program = std::env::current_exe()
        .map_err(|error| Error::Invalid(format!("The program cannot be found: {error}")))?;
    serve(IDLE, move |launch| {
        spawn_detached(&mut command(&program, &launch))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Start;
    use crate::cli::{Run, parse};
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    fn started(show: Show, uris: &[&str]) -> Option<Start> {
        let uris: Vec<String> = uris.iter().map(ToString::to_string).collect();
        let launch = launch(show, &uris, "")?;
        match parse(launch.arguments, Path::new("/elsewhere")) {
            Run::Window(start) => Some(start),
            other => panic!("{other:?} is not a window"),
        }
    }

    fn paths(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn folders_open_in_one_new_window() {
        assert_eq!(
            started(
                Show::Folders,
                &["file:///home/me/Music", "file:///tmp/a%20b"]
            ),
            Some(Start {
                locations: vec!["file:///home/me/Music".into(), "file:///tmp/a%20b".into()],
                fresh: true,
                ..Start::default()
            })
        );
    }

    #[test]
    fn folders_can_be_network_addresses_and_special_places() {
        let uris = ["smb://nas/media", "sftp://me@web/srv", "trash:///"];
        let start = started(Show::Folders, &uris).unwrap();
        assert_eq!(start.locations, uris);
    }

    #[test]
    fn items_are_selected() {
        assert_eq!(
            started(
                Show::Items,
                &["file:///tmp/a%20b.txt", "file://localhost/tmp/-c=d"]
            ),
            Some(Start {
                select: paths(&["/tmp/a b.txt", "/tmp/-c=d"]),
                fresh: true,
                ..Start::default()
            })
        );
    }

    #[test]
    fn properties_are_shown_for_every_item() {
        assert_eq!(
            started(Show::Properties, &["file:///tmp/a", "file:///tmp/b"]),
            Some(Start {
                select: paths(&["/tmp/a", "/tmp/b"]),
                properties: true,
                fresh: true,
                ..Start::default()
            })
        );
    }

    #[test]
    fn odd_names_arrive_unchanged() {
        let name = OsStr::from_bytes(b"/tmp/\xff \n'\"\xf0\x9f\x8d\x8b;$(x)");
        let start = started(Show::Items, &["file:///tmp/%FF%20%0A'%22%F0%9F%8D%8B;$(x)"]).unwrap();
        assert_eq!(start.select, [PathBuf::from(name)]);
    }

    #[test]
    fn bad_addresses_are_left_out() {
        let bad = [
            "",
            "/tmp",
            "tmp",
            "--service",
            "file:relative",
            "file://other-computer/tmp/a",
            "file:///tmp/%zz",
            "file:///tmp/%00",
            "http://example.org/a",
            "//nas/share:x",
            "smb://nas/\nshare",
        ];
        for show in [Show::Folders, Show::Items, Show::Properties] {
            for uri in bad {
                assert_eq!(started(show, &[uri]), None, "{show:?} {uri:?}");
            }
            assert_eq!(started(show, &[]), None);
        }
        let mut mixed = bad.to_vec();
        mixed.push("file:///tmp/good");
        let start = started(Show::Items, &mixed).unwrap();
        assert_eq!(start.select, paths(&["/tmp/good"]));
        assert_eq!(started(Show::Items, &["smb://nas/share/a"]), None);
    }

    #[test]
    fn repeated_addresses_are_opened_once() {
        let start = started(Show::Folders, &["file:///tmp", "file:/tmp", "file:///tmp"]).unwrap();
        assert_eq!(start.locations, ["file:///tmp"]);
    }

    #[test]
    fn the_startup_id_becomes_the_activation_token() {
        let uris = ["file:///tmp".to_string()];
        for (id, expected) in [("", None), ("token-1", Some("token-1"))] {
            let launch = launch(Show::Folders, &uris, id).unwrap();
            assert_eq!(launch.token.as_deref(), expected);
            let command = command(Path::new("/opt/zestfiles"), &launch);
            assert_eq!(command.get_program(), "/opt/zestfiles");
            assert_eq!(
                command.get_args().collect::<Vec<_>>(),
                ["--new-window", "file:///tmp"]
            );
            assert_eq!(
                command.get_envs().collect::<Vec<_>>(),
                [(OsStr::new(TOKEN), expected.map(OsStr::new))]
            );
        }
    }
}
