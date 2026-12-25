use crate::{Control, Error, IoContext, Result};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Resource, Rlimit, Signal, kill_process_group, prlimit};
use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const OUTPUT_LIMIT: usize = 256 << 20;
const MESSAGE_LIMIT: usize = 16 << 20;
const LAST_WORDS: Duration = Duration::from_secs(1);
const LONGEST_REST: Duration = Duration::from_secs(5);

#[derive(Clone, Debug, Default)]
pub struct Output {
    pub success: bool,
    pub code: Option<i32>,
    pub cut: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub output: usize,
    pub memory: Option<u64>,
    pub data: Option<u64>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            output: OUTPUT_LIMIT,
            memory: None,
            data: None,
        }
    }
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

fn wait_for(pipe: &impl AsFd, flags: PollFlags) -> bool {
    let tick = Timespec {
        tv_sec: 0,
        tv_nsec: 100_000_000,
    };
    match poll(&mut [PollFd::new(pipe, flags)], Some(&tick)) {
        Ok(ready) => ready > 0,
        Err(error) => error != rustix::io::Errno::INTR,
    }
}

fn feed(mut pipe: impl Write + AsFd, mut input: &[u8], ended: &OnceLock<Instant>) {
    while !input.is_empty() && ended.get().is_none() {
        if !wait_for(&pipe, PollFlags::OUT) {
            continue;
        }
        match pipe.write(&input[..input.len().min(4096)]) {
            Ok(count) => input = &input[count..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return,
        }
    }
}

fn collect(
    mut pipe: impl Read + AsFd,
    limit: usize,
    ended: &OnceLock<Instant>,
    control: &Control,
    full: Option<&AtomicBool>,
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut chunk = vec![0; 64 << 10];
    let mut last = Instant::now();
    loop {
        let ready = wait_for(&pipe, PollFlags::IN);
        if let Some(ended) = ended.get()
            && (ended.elapsed() >= LONGEST_REST
                || (!ready && (control.is_cancelled() || last.max(*ended).elapsed() >= LAST_WORDS)))
        {
            break;
        }
        if !ready {
            continue;
        }
        match pipe.read(&mut chunk) {
            Ok(0) => break,
            Ok(count) => {
                last = Instant::now();
                let fitting = count.min(limit - bytes.len());
                bytes.extend_from_slice(&chunk[..fitting]);
                if let Some(full) = full.filter(|_| fitting < count) {
                    full.store(true, Ordering::Relaxed);
                    break;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    bytes
}

pub fn own_program() -> Result<PathBuf> {
    std::env::current_exe()
        .map(present)
        .map_err(|error| Error::Invalid(format!("The program cannot be found: {error}")))
}

pub fn lasting_program() -> Result<PathBuf> {
    let variable = |name| std::env::var_os(name).map(PathBuf::from);
    own_program().map(|program| packed(program, variable("APPIMAGE"), variable("APPDIR")))
}

fn packed(program: PathBuf, image: Option<PathBuf>, folder: Option<PathBuf>) -> PathBuf {
    let inside = folder.is_some_and(|folder| folder.is_absolute() && program.starts_with(folder));
    match image {
        Some(image) if inside && image.is_absolute() => image,
        _ => program,
    }
}

fn present(program: PathBuf) -> PathBuf {
    let replaced = program
        .as_os_str()
        .as_bytes()
        .strip_suffix(b" (deleted)")
        .map(|path| PathBuf::from(OsStr::from_bytes(path)));
    match replaced {
        Some(path) if !program.exists() => path,
        _ => program,
    }
}

pub fn capture(command: &mut Command, input: Option<&[u8]>, control: &Control) -> Result<Output> {
    capture_within(command, input, control, Limits::default())
}

pub fn capture_within(
    command: &mut Command,
    input: Option<&[u8]>,
    control: &Control,
    limits: Limits,
) -> Result<Output> {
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
    for (most, resource) in [(limits.memory, Resource::As), (limits.data, Resource::Data)] {
        if most.is_some() {
            let limit = Rlimit {
                current: most,
                maximum: most,
            };
            let _ = prlimit(Some(group), resource, limit);
        }
    }
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let program = label(command);
    let ended = OnceLock::new();
    let full = AtomicBool::new(false);
    let (status, stdout, stderr, cancelled) = thread::scope(|scope| {
        let (ended, full) = (&ended, &full);
        scope.spawn(move || {
            if let (Some(pipe), Some(input)) = (stdin, input) {
                feed(pipe, input, ended);
            }
        });
        let out = scope.spawn(move || {
            stdout.map_or_else(Vec::new, |pipe| {
                collect(pipe, limits.output, ended, control, Some(full))
            })
        });
        let err = scope.spawn(move || {
            stderr.map_or_else(Vec::new, |pipe| {
                collect(pipe, MESSAGE_LIMIT, ended, control, None)
            })
        });
        let mut cancelled = false;
        let mut killed = false;
        let mut stopped = false;
        let mut wait = 1;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => {}
                Err(source) => break Err(source),
            }
            cancelled |= control.is_cancelled();
            if (cancelled || full.load(Ordering::Relaxed)) && !killed {
                killed = true;
                let _ = kill_process_group(group, Signal::KILL);
            }
            if control.is_paused() != stopped && !killed {
                stopped = !stopped;
                let signal = if stopped { Signal::STOP } else { Signal::CONT };
                let _ = kill_process_group(group, signal);
            }
            thread::sleep(Duration::from_millis(wait));
            wait = (wait * 2).min(40);
        };
        let _ = ended.set(Instant::now());
        (
            status,
            out.join().unwrap_or_default(),
            err.join().unwrap_or_default(),
            cancelled,
        )
    });
    if cancelled {
        return Err(Error::Cancelled);
    }
    let status = status.at(&program)?;
    let cut = full.into_inner();
    Ok(Output {
        success: status.success() && !cut,
        code: status.code().filter(|_| !cut),
        cut,
        stdout,
        stderr,
    })
}

pub fn run(command: &mut Command, control: &Control) -> Result<Output> {
    run_limited(command, control, Limits::default())
}

pub fn run_limited(command: &mut Command, control: &Control, limits: Limits) -> Result<Output> {
    let output = capture_within(command, None, control, limits)?;
    if output.success {
        return Ok(output);
    }
    let mut message = output.stderr_text();
    if message.is_empty() {
        message = match output.code {
            Some(code) => format!("stopped with code {code}"),
            None if output.cut => "printed too much".into(),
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
    fn an_updated_program_is_found_again() {
        assert_eq!(own_program().unwrap(), std::env::current_exe().unwrap());
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("zestfiles");
        std::fs::copy(find_program("sleep").unwrap(), &program).unwrap();
        let since = Instant::now();
        let mut running = loop {
            match Command::new(&program).arg("30").spawn() {
                Err(error) if error.kind() == std::io::ErrorKind::ExecutableFileBusy => {
                    assert!(since.elapsed() < Duration::from_secs(10));
                    thread::sleep(Duration::from_millis(5));
                }
                started => break started.unwrap(),
            }
        };
        let link = PathBuf::from(format!("/proc/{}/exe", running.id()));
        while std::fs::read_link(&link).unwrap() != program {
            assert!(since.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(5));
        }
        std::fs::remove_file(&program).unwrap();
        std::fs::write(&program, "new").unwrap();
        let shown = std::fs::read_link(&link).unwrap();
        running.kill().unwrap();
        running.wait().unwrap();
        assert_ne!(shown, program);
        assert_eq!(present(shown), program);
        let odd = folder.path().join("a (deleted)");
        std::fs::write(&odd, "").unwrap();
        assert_eq!(present(odd.clone()), odd);
    }

    #[test]
    fn a_program_in_an_image_is_started_from_the_image() {
        let path = |name: &str| Some(PathBuf::from(name));
        let program = || PathBuf::from("/tmp/.mount/usr/bin/zestfiles");
        let image = || path("/apps/zestfiles.AppImage");
        assert_eq!(
            packed(program(), image(), path("/tmp/.mount")),
            image().unwrap()
        );
        for (image, folder) in [
            (image(), path("/tmp/.other")),
            (image(), path("")),
            (image(), None),
            (path("zestfiles.AppImage"), path("/tmp/.mount")),
            (None, path("/tmp/.mount")),
        ] {
            assert_eq!(packed(program(), image, folder), program());
        }
    }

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
    fn cancelling_ends_the_wait_for_a_program_in_the_background() {
        let (reader, mut writer) = io::pipe().unwrap();
        writer.write_all(b"done").unwrap();
        let later = Instant::now() + Duration::from_secs(20);
        let ended = OnceLock::from(later);
        let control = Control::default();
        control.cancel();
        assert_eq!(collect(reader, 100, &ended, &control, None), b"done");
        assert!(Instant::now() < later);
        drop(writer);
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

    #[test]
    fn programs_left_in_the_background_do_not_hold_up_the_answer() {
        let started = Instant::now();
        let output = capture(
            Command::new("sh").args(["-c", "sleep 60 & echo done"]),
            Some(&[b'x'; 200_000]),
            &Control::default(),
        )
        .unwrap();
        assert!(output.success);
        assert_eq!(output.stdout, b"done\n");
        assert!(started.elapsed() < Duration::from_secs(40));
    }

    #[test]
    fn background_programs_that_never_stop_printing_are_left_alone() {
        let started = Instant::now();
        let output = capture(
            Command::new("sh").args([
                "-c",
                "{ i=0; while [ $i -lt 600 ]; do echo x; sleep 0.1; i=$((i+1)); done; } & echo y",
            ]),
            None,
            &Control::default(),
        )
        .unwrap();
        assert!(output.success);
        assert!(started.elapsed() < Duration::from_secs(40));
    }

    #[test]
    fn what_a_program_wrote_before_it_ended_is_complete() {
        let script = "i=0; while [ $i -lt 9000 ]; do echo 0123456789; i=$((i+1)); done";
        let output = capture(
            Command::new("sh").args(["-c", script]),
            None,
            &Control::default(),
        )
        .unwrap();
        assert_eq!(output.stdout.len(), 99_000);
        let input: Vec<u8> = (0..300_000u32).map(|value| value as u8).collect();
        let output = capture(&mut Command::new("cat"), Some(&input), &Control::default());
        assert_eq!(output.unwrap().stdout, input);
    }

    #[test]
    fn endless_output_is_stopped() {
        let limits = Limits {
            output: 1 << 20,
            ..Limits::default()
        };
        let endless = |script: &str| {
            capture_within(
                Command::new("sh").args(["-c", script]),
                None,
                &Control::default(),
                limits,
            )
            .unwrap()
        };
        let output = endless("while :; do echo 0123456789; done");
        assert!(output.cut && !output.success);
        assert_eq!(output.stdout.len(), 1 << 20);
        let output = endless("echo short");
        assert!(output.success && !output.cut);
    }

    #[test]
    fn a_program_gets_no_more_memory_than_allowed() {
        let read = |memory| {
            capture_within(
                Command::new("sh").args(["-c", "read line; ulimit -v"]),
                Some(b"go\n"),
                &Control::default(),
                Limits {
                    memory,
                    ..Limits::default()
                },
            )
            .unwrap()
            .stdout_text()
        };
        assert_eq!(read(Some(512 << 20)).trim(), "524288");
        assert_ne!(read(None).trim(), "524288");
    }

    #[test]
    fn a_program_that_fills_the_memory_fails() {
        let script = "sleep 0.3; head -c 200000000 /dev/zero | tail -n 1 > /dev/null";
        let run = |data| {
            run_limited(
                Command::new("sh").args(["-c", script]),
                &Control::default(),
                Limits {
                    data,
                    ..Limits::default()
                },
            )
        };
        assert!(run(None).is_ok());
        assert!(run(Some(64 << 20)).is_err());
    }
}
