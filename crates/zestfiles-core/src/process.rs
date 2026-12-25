use crate::{Control, Error, IoContext, Result};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, ScopedJoinHandle};
use std::time::Duration;

#[derive(Clone, Debug, Default)]
pub struct Output {
    pub success: bool,
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl Output {
    pub fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    pub fn stderr_text(&self) -> String {
        String::from_utf8_lossy(&self.stderr).trim().to_string()
    }
}

pub fn find_program(name: impl AsRef<OsStr>) -> Option<PathBuf> {
    let name = Path::new(name.as_ref());
    if name.components().count() > 1 {
        return is_executable(name).then(|| name.to_path_buf());
    }
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|folder| folder.join(name))
        .find(|path| is_executable(path))
}

fn is_executable(path: &Path) -> bool {
    path.is_file() && rustix::fs::access(path, rustix::fs::Access::EXEC_OK).is_ok()
}

fn label(command: &Command) -> String {
    Path::new(command.get_program())
        .file_name()
        .unwrap_or(command.get_program())
        .to_string_lossy()
        .into_owned()
}

fn spawn_error(command: &Command, source: std::io::Error) -> Error {
    match source.kind() {
        std::io::ErrorKind::NotFound => Error::MissingProgram(label(command)),
        _ => Error::Command {
            program: label(command),
            message: source.to_string(),
        },
    }
}

fn read_pipe(mut pipe: impl Read + AsFd, ended: &AtomicBool, control: &Control) -> Vec<u8> {
    let quiet = Timespec {
        tv_sec: 0,
        tv_nsec: 100_000_000,
    };
    let mut bytes = Vec::new();
    let mut part = [0; 16 * 1024];
    loop {
        let over = ended.load(Ordering::SeqCst);
        if over && control.is_cancelled() {
            break;
        }
        match poll(&mut [PollFd::new(&pipe, PollFlags::IN)], Some(&quiet)) {
            Ok(0) if over => break,
            Ok(0) | Err(Errno::INTR) => {}
            Err(_) => break,
            Ok(_) => match pipe.read(&mut part) {
                Ok(0) => break,
                Ok(length) => bytes.extend_from_slice(&part[..length]),
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            },
        }
    }
    bytes
}

pub fn capture(command: &mut Command, input: Option<&[u8]>, control: &Control) -> Result<Output> {
    control.check()?;
    command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = command
        .spawn()
        .map_err(|source| spawn_error(command, source))?;
    let group = rustix::process::Pid::from_child(&child);
    let mut stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let program = label(command);
    let ended = AtomicBool::new(false);
    let ended = &ended;
    let (status, stdout, stderr, cancelled) = thread::scope(|scope| {
        scope.spawn(move || {
            if let (Some(pipe), Some(input)) = (stdin.as_mut(), input) {
                let _ = pipe.write_all(input);
            }
            drop(stdin);
        });
        let out = scope.spawn(move || stdout.map(|pipe| read_pipe(pipe, ended, control)));
        let err = scope.spawn(move || stderr.map(|pipe| read_pipe(pipe, ended, control)));
        let mut cancelled = false;
        let mut stopped = false;
        let mut wait = 1;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {}
                Err(source) => break Err(source),
            }
            if control.is_cancelled() && !cancelled {
                cancelled = true;
                let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            }
            if control.is_paused() != stopped && !cancelled {
                stopped = !stopped;
                let signal = if stopped {
                    rustix::process::Signal::STOP
                } else {
                    rustix::process::Signal::CONT
                };
                let _ = rustix::process::kill_process_group(group, signal);
            }
            thread::sleep(Duration::from_millis(wait));
            wait = (wait * 2).min(40);
        };
        ended.store(true, Ordering::SeqCst);
        let text = |reader: ScopedJoinHandle<Option<Vec<u8>>>| {
            reader.join().ok().flatten().unwrap_or_default()
        };
        (status, text(out), text(err), cancelled)
    });
    if cancelled {
        return Err(Error::Cancelled);
    }
    let status = status.at(&program)?;
    Ok(Output {
        success: status.success(),
        code: status.code(),
        stdout,
        stderr,
    })
}

pub fn run(command: &mut Command, control: &Control) -> Result<Output> {
    let output = capture(command, None, control)?;
    if output.success {
        return Ok(output);
    }
    let mut message = output.stderr_text();
    if message.is_empty() {
        message = match output.code {
            Some(code) => format!("stopped with code {code}"),
            None => "was killed".into(),
        };
    }
    Err(Error::Command {
        program: label(command),
        message,
    })
}

pub fn spawn_detached(command: &mut Command) -> Result<()> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    let mut child = command
        .spawn()
        .map_err(|source| spawn_error(command, source))?;
    thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn captures_output_and_feeds_input() {
        let output = capture(
            &mut Command::new("cat"),
            Some(b"hello"),
            &Control::default(),
        )
        .unwrap();
        assert!(output.success);
        assert_eq!(output.stdout, b"hello");
    }

    #[test]
    fn a_program_left_in_the_background_is_not_waited_for() {
        let folder = tempfile::tempdir().unwrap();
        let go = folder.path().join("go");
        assert!(Command::new("mkfifo").arg(&go).status().unwrap().success());
        let script = "(read line <\"$1\"; echo late) & echo done; echo wrong >&2";
        let output = capture(
            Command::new("sh").args(["-c", script, "sh"]).arg(&go),
            None,
            &Control::default(),
        )
        .unwrap();
        std::fs::write(&go, "x\n").unwrap();
        assert_eq!(output.stdout_text(), "done\n");
        assert_eq!(output.stderr_text(), "wrong");
    }

    #[test]
    fn long_output_is_read_to_the_end() {
        let script = "head -c 3000000 /dev/zero; head -c 200000 /dev/zero >&2";
        let output = capture(
            Command::new("sh").args(["-c", script]),
            None,
            &Control::default(),
        )
        .unwrap();
        assert_eq!(output.stdout.len(), 3_000_000);
        assert_eq!(output.stderr.len(), 200_000);
    }

    #[test]
    fn failing_commands_report_stderr() {
        let error = run(
            Command::new("sh").args(["-c", "echo broken >&2; exit 3"]),
            &Control::default(),
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "sh: broken");
    }

    #[test]
    fn missing_programs_are_named() {
        let error = run(
            &mut Command::new("zestfiles-no-such-program"),
            &Control::default(),
        )
        .unwrap_err();
        assert!(
            matches!(error, Error::MissingProgram(name) if name == "zestfiles-no-such-program")
        );
        assert!(find_program("zestfiles-no-such-program").is_none());
        assert!(find_program("sh").is_some());
    }

    #[test]
    fn cancelling_kills_the_whole_process_group() {
        let control = Control::default();
        let other = control.clone();
        let started = Instant::now();
        let worker =
            thread::spawn(move || run(Command::new("sh").args(["-c", "sleep 20 | cat"]), &other));
        thread::sleep(Duration::from_millis(80));
        control.cancel();
        assert!(matches!(worker.join().unwrap(), Err(Error::Cancelled)));
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
