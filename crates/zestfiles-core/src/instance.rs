use crate::places::{path_to_uri, uri_to_path};
use crate::{IoContext, Result};
use rustix::fs::{AtFlags, CWD, Timespec, Timestamps, UTIME_OMIT, utimensat};
use serde::{Deserialize, Serialize};
use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const REQUEST_LIMIT: u64 = 64 << 20;
const PATIENCE: Duration = Duration::from_secs(2);
const ENDING: &str = "sock";
const ACCEPTED: &[u8] = b"accepted";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Request {
    pub locations: Vec<String>,
    #[serde(with = "uris")]
    pub select: Vec<PathBuf>,
    pub properties: bool,
    pub token: Option<String>,
}

pub mod uris {
    use super::{path_to_uri, uri_to_path};
    use serde::{Deserialize, Deserializer, Serializer};
    use std::path::PathBuf;

    pub fn serialize<S: Serializer>(paths: &[PathBuf], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(paths.iter().map(|path| path_to_uri(path)))
    }

    pub fn deserialize<'a, D: Deserializer<'a>>(source: D) -> Result<Vec<PathBuf>, D::Error> {
        let texts = Vec::<String>::deserialize(source)?;
        Ok(texts.iter().filter_map(|text| uri_to_path(text)).collect())
    }
}

pub fn folder() -> Option<PathBuf> {
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    let display = ["WAYLAND_DISPLAY", "DISPLAY"]
        .iter()
        .filter_map(std::env::var_os)
        .find(|display| !display.is_empty())?;
    runtime.is_absolute().then(|| folder_in(&runtime, &display))
}

pub fn folder_in(runtime: &Path, display: &OsStr) -> PathBuf {
    let plain = |letter: char| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_' | ':');
    let name = match display.to_str() {
        Some(text) if (1..=24).contains(&text.len()) && text.chars().all(plain) => text.to_string(),
        _ => blake3::hash(display.as_bytes()).to_hex()[..24].to_string(),
    };
    runtime.join("zestfiles").join(name)
}

pub struct Instance {
    path: PathBuf,
    ended: Arc<AtomicBool>,
}

impl Instance {
    pub fn listen(folder: &Path, receive: impl Fn(Request) + Send + 'static) -> Result<Self> {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)
            .at(folder)?;
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        let name = format!(
            "{}-{started:x}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        );
        let hidden = folder.join(format!(".{name}"));
        let path = folder.join(format!("{name}.{ENDING}"));
        let listener = UnixListener::bind(&hidden).at(&hidden)?;
        if let Err(error) = fs::rename(&hidden, &path) {
            let _ = fs::remove_file(&hidden);
            return Err(error).at(&path);
        }
        let ended = Arc::new(AtomicBool::new(false));
        let instance = Self {
            path,
            ended: ended.clone(),
        };
        instance.touch();
        thread::Builder::new()
            .name("zestfiles-instance".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    if ended.load(Ordering::SeqCst) {
                        break;
                    }
                    match stream {
                        Ok(stream) => {
                            if let Some(request) = accept(stream) {
                                receive(request);
                            }
                        }
                        Err(_) => thread::sleep(Duration::from_millis(100)),
                    }
                }
            })
            .at(&instance.path)?;
        Ok(instance)
    }

    pub fn touch(&self) {
        mark_used(&self.path, SystemTime::now());
    }
}

fn mark_used(path: &Path, time: SystemTime) {
    let time = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let times = Timestamps {
        last_access: Timespec {
            tv_sec: 0,
            tv_nsec: UTIME_OMIT,
        },
        last_modification: Timespec {
            tv_sec: time.as_secs() as i64,
            tv_nsec: time.subsec_nanos().into(),
        },
    };
    let _ = utimensat(CWD, path, &times, AtFlags::SYMLINK_NOFOLLOW);
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::SeqCst);
        let _ = UnixStream::connect(&self.path);
        let _ = fs::remove_file(&self.path);
    }
}

fn accept(mut stream: UnixStream) -> Option<Request> {
    stream.set_read_timeout(Some(PATIENCE)).ok()?;
    stream.set_write_timeout(Some(PATIENCE)).ok()?;
    let mut bytes = Vec::new();
    (&stream).take(REQUEST_LIMIT).read_to_end(&mut bytes).ok()?;
    let request = serde_json::from_slice(&bytes).ok()?;
    stream.write_all(ACCEPTED).ok()?;
    Some(request)
}

pub fn hand_over(folder: &Path, request: &Request) -> bool {
    hand_over_within(folder, request, PATIENCE)
}

fn hand_over_within(folder: &Path, request: &Request, patience: Duration) -> bool {
    let Ok(bytes) = serde_json::to_vec(request) else {
        return false;
    };
    let mut known: Vec<(SystemTime, PathBuf)> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|item| {
            Path::new(&item.file_name())
                .extension()
                .is_some_and(|ending| ending == ENDING)
        })
        .filter_map(|item| Some((item.metadata().ok()?.modified().ok()?, item.path())))
        .collect();
    known.sort();
    known.into_iter().rev().any(|(_, path)| {
        let stream = match UnixStream::connect(&path) {
            Ok(stream) => stream,
            Err(error) => {
                if error.kind() == io::ErrorKind::ConnectionRefused {
                    let _ = fs::remove_file(&path);
                }
                return false;
            }
        };
        send(stream, &bytes, patience).unwrap_or(false)
    })
}

fn send(mut stream: UnixStream, bytes: &[u8], patience: Duration) -> io::Result<bool> {
    stream.set_read_timeout(Some(patience))?;
    stream.set_write_timeout(Some(patience))?;
    stream.write_all(bytes)?;
    stream.shutdown(Shutdown::Write)?;
    let mut answer = [0; ACCEPTED.len()];
    stream.read_exact(&mut answer)?;
    Ok(answer == ACCEPTED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Instant;
    use tempfile::{TempDir, tempdir};

    const LONG: Duration = Duration::from_secs(20);

    fn place() -> (TempDir, PathBuf) {
        let root = tempdir().unwrap();
        let folder = folder_in(root.path(), OsStr::new("wayland-1"));
        (root, folder)
    }

    fn window(folder: &Path) -> (Instance, Receiver<Request>) {
        let (sender, receiver) = channel();
        let instance = Instance::listen(folder, move |request| {
            let _ = sender.send(request);
        });
        (instance.unwrap(), receiver)
    }

    fn asks(location: &str) -> Request {
        Request {
            locations: vec![location.into()],
            ..Request::default()
        }
    }

    fn newest(folder: &Path) -> (PathBuf, UnixListener) {
        let path = folder.join(format!("1-1.{ENDING}"));
        let listener = UnixListener::bind(&path).unwrap();
        mark_used(&path, SystemTime::now() + LONG);
        (path, listener)
    }

    fn sockets(folder: &Path) -> usize {
        fs::read_dir(folder).unwrap().count()
    }

    #[test]
    fn a_request_arrives_unchanged() {
        let (_root, folder) = place();
        assert!(!hand_over(&folder, &asks("/tmp")));
        let (_window, received) = window(&folder);
        let request = Request {
            locations: vec!["file:///tmp/a%20b".into(), "smb://nas/x".into()],
            select: vec![
                "/tmp/a\nb".into(),
                OsStr::from_bytes(b"/tmp/\xff #?%").into(),
            ],
            properties: true,
            token: Some("token".into()),
        };
        assert!(hand_over(&folder, &request));
        assert_eq!(received.recv_timeout(LONG).unwrap(), request);
        let names: Vec<String> = (0..20_000)
            .map(|index| format!("/folder/{index}"))
            .collect();
        let large = Request {
            select: names.iter().map(PathBuf::from).collect(),
            ..Request::default()
        };
        assert!(hand_over(&folder, &large));
        assert_eq!(received.recv_timeout(LONG).unwrap(), large);
    }

    #[test]
    fn the_window_used_last_is_asked() {
        let (_root, folder) = place();
        let (first, one) = window(&folder);
        let (second, two) = window(&folder);
        assert!(hand_over(&folder, &asks("newest")));
        assert_eq!(two.recv_timeout(LONG).unwrap(), asks("newest"));
        first.touch();
        assert!(hand_over(&folder, &asks("touched")));
        assert_eq!(one.recv_timeout(LONG).unwrap(), asks("touched"));
        drop(first);
        assert!(hand_over(&folder, &asks("left")));
        assert_eq!(two.recv_timeout(LONG).unwrap(), asks("left"));
        drop(second);
        assert!(!hand_over(&folder, &asks("nobody")));
        assert_eq!(sockets(&folder), 0);
    }

    #[test]
    fn a_crashed_window_is_skipped_and_cleaned_up() {
        let (_root, folder) = place();
        let (_window, received) = window(&folder);
        let (crashed, listener) = newest(&folder);
        drop(listener);
        assert!(hand_over(&folder, &asks("/tmp")));
        assert_eq!(received.recv_timeout(LONG).unwrap(), asks("/tmp"));
        let started = Instant::now();
        while crashed.exists() && started.elapsed() < LONG {
            assert!(hand_over(&folder, &asks("/tmp")));
        }
        assert!(!crashed.exists());
    }

    #[test]
    fn a_window_that_does_not_answer_is_skipped() {
        let (_root, folder) = place();
        let (_window, received) = window(&folder);
        let (stuck, listener) = newest(&folder);
        let patience = Duration::from_millis(150);
        assert!(hand_over_within(&folder, &asks("/tmp"), patience));
        assert_eq!(received.recv_timeout(LONG).unwrap(), asks("/tmp"));
        assert!(stuck.exists());
        assert!(listener.accept().is_ok());
    }

    #[test]
    fn rubbish_does_not_stop_a_window_from_listening() {
        let (_root, folder) = place();
        let (window, received) = window(&folder);
        let mut stream = UnixStream::connect(&window.path).unwrap();
        stream.write_all(b"{\"locations\": 4").unwrap();
        stream.shutdown(Shutdown::Write).unwrap();
        let mut answer = Vec::new();
        stream.read_to_end(&mut answer).unwrap();
        assert!(answer.is_empty());
        drop(UnixStream::connect(&window.path).unwrap());
        assert!(hand_over(&folder, &asks("/tmp")));
        assert_eq!(received.recv_timeout(LONG).unwrap(), asks("/tmp"));
        assert!(received.try_recv().is_err());
    }

    #[test]
    fn a_request_nobody_waits_for_is_dropped() {
        let (_root, folder) = place();
        let (window, received) = window(&folder);
        let hasty = UnixStream::connect(&window.path).unwrap();
        (&hasty)
            .write_all(&serde_json::to_vec(&asks("gone")).unwrap())
            .unwrap();
        drop(hasty);
        assert!(hand_over(&folder, &asks("/tmp")));
        assert_eq!(received.recv_timeout(LONG).unwrap(), asks("/tmp"));
    }

    #[test]
    fn other_users_cannot_reach_the_folder() {
        let (root, folder) = place();
        let _window = window(&folder);
        for folder in [root.path().join("zestfiles"), folder] {
            let mode = fs::metadata(folder).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn displays_have_their_own_folder() {
        let root = Path::new("/run/user/1000");
        let name = |display: &[u8]| {
            let folder = folder_in(root, OsStr::from_bytes(display));
            assert_eq!(folder.parent(), Some(Path::new("/run/user/1000/zestfiles")));
            folder.file_name().unwrap().to_str().unwrap().to_string()
        };
        assert_eq!(name(b"wayland-1"), "wayland-1");
        assert_eq!(name(b":0"), ":0");
        let odd = [
            "/run/other/wayland-1",
            "..",
            "",
            "a very long name of a display",
        ];
        let mut names: Vec<String> = odd.iter().map(|odd| name(odd.as_bytes())).collect();
        names.push(name(b"\xff"));
        assert!(names.iter().all(|name| name.len() == 24));
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 5);
    }

    #[test]
    fn a_request_without_end_is_given_up() {
        let (client, server) = UnixStream::pair().unwrap();
        let accepting = thread::spawn(move || accept(server));
        let chunk = vec![b' '; 1 << 20];
        let mut client = client;
        let sent = (0..80).take_while(|_| client.write_all(&chunk).is_ok());
        assert!(sent.count() < 80);
        assert_eq!(accepting.join().unwrap(), None);
    }
}
