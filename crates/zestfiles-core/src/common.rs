use crate::entry::display_name;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{}: {}", path.display(), describe(source))]
    Io { path: PathBuf, source: io::Error },
    #[error("{program}: {message}")]
    Command { program: String, message: String },
    #[error("{0} is not installed")]
    MissingProgram(String),
    #[error("{} already exists", .0.display())]
    Exists(PathBuf),
    #[error("A password is needed")]
    PasswordNeeded,
    #[error("The password is wrong")]
    WrongPassword,
    #[error("Cancelled")]
    Cancelled,
    #[error("{0}")]
    Invalid(String),
    #[error(
        "{} cannot be moved to the trash because its drive has no usable trash folder. \
         It can be deleted permanently instead",
        display_name(.0)
    )]
    NoTrash(PathBuf),
    #[error("The name {} is not allowed on the target file system, {reason}", name.display())]
    ForbiddenName {
        path: PathBuf,
        name: OsString,
        reason: String,
    },
}

pub type Result<T> = std::result::Result<T, Error>;

fn describe(source: &io::Error) -> String {
    match source.kind() {
        io::ErrorKind::NotFound => "no such file or folder".into(),
        io::ErrorKind::PermissionDenied => "permission denied".into(),
        io::ErrorKind::AlreadyExists => "already exists".into(),
        io::ErrorKind::StorageFull => "the disk is full".into(),
        io::ErrorKind::ReadOnlyFilesystem => "the file system is read-only".into(),
        _ => source.to_string(),
    }
}

pub trait IoContext<T> {
    fn at(self, path: impl AsRef<Path>) -> Result<T>;
}

impl<T> IoContext<T> for io::Result<T> {
    fn at(self, path: impl AsRef<Path>) -> Result<T> {
        self.map_err(|source| Error::Io {
            path: path.as_ref().to_path_buf(),
            source,
        })
    }
}

impl<T> IoContext<T> for rustix::io::Result<T> {
    fn at(self, path: impl AsRef<Path>) -> Result<T> {
        self.map_err(io::Error::from).at(path)
    }
}

pub fn is_writable(path: impl AsRef<Path>) -> bool {
    use rustix::fs::{Access, access};
    access(path.as_ref(), Access::WRITE_OK).is_ok()
}

pub fn is_read_only_drive(path: impl AsRef<Path>) -> bool {
    use rustix::fs::{StatVfsMountFlags, statvfs};
    statvfs(path.as_ref()).is_ok_and(|found| found.f_flag.contains(StatVfsMountFlags::RDONLY))
}

const SETTINGS_LIMIT: u64 = 4 << 20;

pub(crate) fn read_settings(file: &Path) -> Result<Option<Vec<u8>>> {
    let mut options = OpenOptions::new();
    let input = match options.read(true).custom_flags(libc::O_NONBLOCK).open(file) {
        Ok(input) => input,
        Err(source) if source.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(source).at(file),
    };
    if !input.metadata().at(file)?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file")).at(file);
    }
    let mut bytes = Vec::new();
    input
        .take(SETTINGS_LIMIT + 1)
        .read_to_end(&mut bytes)
        .at(file)?;
    if bytes.len() as u64 > SETTINGS_LIMIT {
        return Err(Error::Invalid(format!(
            "{} is larger than {} MiB",
            file.display(),
            SETTINGS_LIMIT >> 20
        )));
    }
    Ok(Some(bytes))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Running,
    Paused,
    Cancelled,
}

#[derive(Clone, Debug, Default)]
pub struct Control(Arc<(Mutex<State>, Condvar)>);

impl Control {
    pub fn new() -> Self {
        Self::default()
    }

    fn set(&self, change: impl FnOnce(State) -> State) {
        let mut state = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        *state = change(*state);
        self.0.1.notify_all();
    }

    fn state(&self) -> State {
        *self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn cancel(&self) {
        self.set(|_| State::Cancelled);
    }

    pub fn pause(&self) {
        self.set(|state| match state {
            State::Running => State::Paused,
            other => other,
        });
    }

    pub fn resume(&self) {
        self.set(|state| match state {
            State::Paused => State::Running,
            other => other,
        });
    }

    pub fn is_cancelled(&self) -> bool {
        self.state() == State::Cancelled
    }

    pub fn is_paused(&self) -> bool {
        self.state() == State::Paused
    }

    pub fn check(&self) -> Result<()> {
        let mut state = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
        while *state == State::Paused {
            state = self.0.1.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
        match *state {
            State::Cancelled => Err(Error::Cancelled),
            _ => Ok(()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_items: u64,
    pub total_items: u64,
    pub current: String,
    pub writing: bool,
}

impl Progress {
    pub fn fraction(&self) -> f32 {
        if self.total_bytes > 0 {
            (self.done_bytes as f64 / self.total_bytes as f64).min(1.0) as f32
        } else if self.total_items > 0 {
            (self.done_items as f64 / self.total_items as f64).min(1.0) as f32
        } else {
            0.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::Duration;

    #[test]
    fn paused_control_blocks_until_resumed() {
        let control = Control::new();
        control.pause();
        assert!(control.is_paused());
        let other = control.clone();
        let worker = thread::spawn(move || other.check().is_ok());
        thread::sleep(Duration::from_millis(30));
        assert!(!worker.is_finished());
        control.resume();
        assert!(worker.join().unwrap());
    }

    #[test]
    fn cancel_wakes_a_paused_worker_and_sticks() {
        let control = Control::new();
        control.pause();
        let other = control.clone();
        let worker = thread::spawn(move || matches!(other.check(), Err(Error::Cancelled)));
        control.cancel();
        assert!(worker.join().unwrap());
        control.resume();
        control.pause();
        assert!(control.is_cancelled());
    }

    #[test]
    fn fraction_prefers_bytes_and_never_exceeds_one() {
        let mut progress = Progress::default();
        assert_eq!(progress.fraction(), 0.0);
        progress.done_items = 1;
        progress.total_items = 4;
        assert_eq!(progress.fraction(), 0.25);
        progress.done_bytes = 30;
        progress.total_bytes = 20;
        assert_eq!(progress.fraction(), 1.0);
    }

    #[test]
    fn io_errors_name_the_path() {
        let error = std::fs::read("/definitely/missing")
            .at("/definitely/missing")
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "/definitely/missing: no such file or folder"
        );
    }
}
