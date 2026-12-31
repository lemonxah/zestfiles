use crate::config::ViewMode;
use crate::instance::uris;
use crate::nav::{History, Location};
use crate::places::{path_to_uri, uri_to_path};
use crate::search::SavedSearch;
use crate::view::{GroupKey, Sort};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::channel;
use std::thread;
use std::time::Duration;

pub const OPTION: &str = "--take-tab";

const TAKEN: &[u8] = b"taken";
const SIZE_LIMIT: u64 = 256 << 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Place {
    Path(String),
    Trash,
    Recent,
    Network,
    Search { root: String, query: String },
    Tag(String),
    Archive { file: String, inside: String },
    Largest(String),
    Duplicates(String),
}

impl From<&Location> for Place {
    fn from(location: &Location) -> Self {
        match location {
            Location::Path(path) => Self::Path(path_to_uri(path)),
            Location::Trash => Self::Trash,
            Location::Recent => Self::Recent,
            Location::Network => Self::Network,
            Location::Search { root, query } => Self::Search {
                root: path_to_uri(root),
                query: query.clone(),
            },
            Location::Tag(name) => Self::Tag(name.clone()),
            Location::Largest(folder) => Self::Largest(path_to_uri(folder)),
            Location::Duplicates(folder) => Self::Duplicates(path_to_uri(folder)),
            Location::Archive { file, inside } => Self::Archive {
                file: path_to_uri(file),
                inside: path_to_uri(&Path::new("/").join(inside)),
            },
        }
    }
}

impl Place {
    fn location(self) -> Option<Location> {
        Some(match self {
            Self::Path(uri) => Location::Path(uri_to_path(&uri)?),
            Self::Trash => Location::Trash,
            Self::Recent => Location::Recent,
            Self::Network => Location::Network,
            Self::Search { root, query } => Location::Search {
                root: uri_to_path(&root)?,
                query,
            },
            Self::Tag(name) => Location::Tag(name),
            Self::Largest(uri) => Location::Largest(uri_to_path(&uri)?),
            Self::Duplicates(uri) => Location::Duplicates(uri_to_path(&uri)?),
            Self::Archive { file, inside } => Location::Archive {
                file: uri_to_path(&file)?,
                inside: uri_to_path(&inside)?.strip_prefix("/").ok()?.into(),
            },
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct MovedSearch {
    pub search: SavedSearch,
    pub saved: Option<String>,
    pub returns: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct MovedPane {
    pub past: Vec<Place>,
    pub current: Place,
    pub future: Vec<Place>,
    pub mode: ViewMode,
    pub sort: Sort,
    pub group: GroupKey,
    pub zoom: u32,
    #[serde(default)]
    pub disk_usage: bool,
    pub offset: f32,
    pub filter: Option<String>,
    pub search: Option<MovedSearch>,
    #[serde(with = "uris")]
    pub open: Vec<PathBuf>,
    #[serde(with = "uris")]
    pub selection: Vec<PathBuf>,
}

impl MovedPane {
    pub fn history(&self) -> Option<History> {
        let places = |places: &[Place]| -> Vec<Location> {
            places
                .iter()
                .filter_map(|place| place.clone().location())
                .collect()
        };
        Some(History::with(
            places(&self.past),
            self.current.clone().location()?,
            places(&self.future),
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct MovedTab {
    pub panes: Vec<MovedPane>,
    pub focused: usize,
    pub ratio: f32,
}

pub fn send(program: &Path, tab: &MovedTab, patience: Duration) -> Result<()> {
    let failure = |message: String| Error::Command {
        program: "zestfiles".into(),
        message,
    };
    let bytes = serde_json::to_vec(tab).map_err(|error| failure(error.to_string()))?;
    let mut child = Command::new(program)
        .arg(OPTION)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .map_err(|error| failure(format!("a new window cannot be started: {error}")))?;
    let (answered, answer) = channel();
    if let (Some(mut input), Some(mut output)) = (child.stdin.take(), child.stdout.take()) {
        thread::spawn(move || {
            let _ = input.write_all(&bytes);
            drop(input);
            let mut taken = [0; TAKEN.len()];
            let _ = answered.send(output.read_exact(&mut taken).is_ok() && taken == *TAKEN);
        });
    }
    let taken = answer.recv_timeout(patience).unwrap_or(false);
    if !taken {
        let _ = child.kill();
    }
    thread::spawn(move || child.wait());
    if taken {
        Ok(())
    } else {
        Err(failure("the new window did not start".into()))
    }
}

pub fn receive(input: impl Read, mut output: impl Write) -> Result<MovedTab> {
    let mut bytes = Vec::new();
    let read = input.take(SIZE_LIMIT).read_to_end(&mut bytes);
    let tab: MovedTab = read
        .map_err(|error| error.to_string())
        .and_then(|_| serde_json::from_slice(&bytes).map_err(|error| error.to_string()))
        .map_err(|error| Error::Invalid(format!("No tab was handed over: {error}")))?;
    output
        .write_all(TAKEN)
        .and_then(|()| output.flush())
        .map_err(|_| Error::Invalid("The window with the tab is gone".into()))?;
    Ok(tab)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::Scope;
    use crate::view::SortKey;
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::ffi::OsStrExt;
    use std::time::Instant;

    const LONG: Duration = Duration::from_secs(20);

    fn odd() -> PathBuf {
        OsStr::from_bytes(b"/tmp/a b\n\xff%20#?").into()
    }

    fn tab() -> MovedTab {
        let search = Location::Search {
            root: odd(),
            query: "x".into(),
        };
        let inside = Location::Archive {
            file: odd().join("a.zip"),
            inside: "b/c d".into(),
        };
        let top = Location::Archive {
            file: odd().join("a.zip"),
            inside: PathBuf::new(),
        };
        MovedTab {
            panes: vec![MovedPane {
                past: vec![Place::from(&Location::Trash), Place::from(&search)],
                current: Place::from(&Location::Path(odd())),
                future: vec![
                    Place::from(&Location::Tag("red one".into())),
                    Place::from(&Location::Largest(odd())),
                    Place::from(&inside),
                    Place::from(&top),
                ],
                mode: ViewMode::Details,
                sort: Sort {
                    key: SortKey::Size,
                    descending: true,
                    ..Sort::default()
                },
                group: GroupKey::Type,
                zoom: 48,
                disk_usage: true,
                offset: 12.5,
                filter: Some("*.txt".into()),
                search: Some(MovedSearch {
                    search: SavedSearch {
                        name: "Mine".into(),
                        scope: Scope::Home,
                        text: "report".into(),
                        ..SavedSearch::default()
                    },
                    saved: Some("Mine".into()),
                    returns: true,
                }),
                open: vec![odd().join("one"), odd().join("one/two")],
                selection: vec![odd().join("x"), odd().join("y")],
            }],
            focused: 0,
            ratio: 0.4,
        }
    }

    fn program(folder: &Path, script: &str) -> PathBuf {
        let path = folder.join("window");
        let written = Command::new("sh")
            .args([
                "-c",
                "printf '#!/bin/sh\n%s\n' \"$1\" > \"$0\" && chmod 755 \"$0\"",
            ])
            .arg(&path)
            .arg(script)
            .status();
        assert!(written.unwrap().success());
        path
    }

    #[test]
    fn a_tab_arrives_unchanged() {
        let folder = tempfile::tempdir().unwrap();
        let seen = folder.path().join("seen");
        let script = format!(
            "test \"$*\" = {OPTION} || exit 1\ncat > '{0}.new' && mv '{0}.new' '{0}'\nprintf taken",
            seen.display()
        );
        send(&program(folder.path(), &script), &tab(), LONG).unwrap();
        let mut answer = Vec::new();
        let received = receive(fs::File::open(&seen).unwrap(), &mut answer).unwrap();
        assert_eq!(received, tab());
        assert_eq!(answer, TAKEN);
        let history = received.panes[0].history().unwrap();
        assert_eq!(history.current(), &Location::Path(odd()));
        assert_eq!(history.past()[0], Location::Trash);
        assert_eq!(
            history.past()[1],
            Location::Search {
                root: odd(),
                query: "x".into()
            }
        );
        assert_eq!(history.future()[0], Location::Tag("red one".into()));
        assert_eq!(history.future()[1], Location::Largest(odd()));
        for (at, inside) in [(2, "b/c d"), (3, "")] {
            assert_eq!(
                history.future()[at],
                Location::Archive {
                    file: odd().join("a.zip"),
                    inside: inside.into()
                }
            );
        }
    }

    #[test]
    fn a_window_that_does_not_take_the_tab_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        for script in ["exit 0", "cat > /dev/null; echo no", "exit 3"] {
            let error = send(&program(folder.path(), script), &tab(), LONG).unwrap_err();
            assert_eq!(error.to_string(), "zestfiles: the new window did not start");
        }
        let error = send(&folder.path().join("missing"), &tab(), LONG).unwrap_err();
        assert!(error.to_string().contains("cannot be started"), "{error}");
        let started = Instant::now();
        let silent = program(folder.path(), "exec sleep 20");
        assert!(send(&silent, &tab(), Duration::from_millis(100)).is_err());
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_window_that_answers_too_late_does_not_stay_open() {
        let folder = tempfile::tempdir().unwrap();
        let fifo = folder.path().join("fifo");
        rustix::fs::mkfifoat(
            rustix::fs::CWD,
            &fifo,
            rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        )
        .unwrap();
        let mut held = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&fifo)
            .unwrap();
        let script = format!("exec 3<> '{0}'\nread line <&3", fifo.display());
        let window = program(folder.path(), &script);
        assert!(send(&window, &tab(), Duration::from_millis(100)).is_err());
        let started = Instant::now();
        let running = || {
            fs::read_dir("/proc")
                .unwrap()
                .flatten()
                .filter_map(|entry| fs::read(entry.path().join("cmdline")).ok())
                .any(|line| {
                    line.windows(window.as_os_str().len())
                        .any(|part| part == window.as_os_str().as_bytes())
                })
        };
        while running() {
            assert!(started.elapsed() < LONG, "the window is still there");
            thread::sleep(Duration::from_millis(5));
        }
        held.write_all(b"end\n").unwrap();
    }

    #[test]
    fn nothing_is_confirmed_without_a_tab() {
        for bytes in ["", "{}", "rubbish"] {
            let mut answer = Vec::new();
            assert!(receive(bytes.as_bytes(), &mut answer).is_err());
            assert!(answer.is_empty());
        }
    }
}
