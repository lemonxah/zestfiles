use super::OPTION;
use super::helper::{PAUSE, RESUME};
use super::steps::{Report, Step};
use crate::process::{self, find_program};
use crate::{Control, Error, Result};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::ffi::OsString;
use std::fmt;
use std::io::{ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

const DISMISSED: i32 = 126;
const REFUSED: i32 = 127;
const LONGEST: usize = 1 << 20;

type Work = Arc<dyn Fn(UnixStream) + Send + Sync>;

#[derive(Clone)]
pub enum Caller {
    Command(Vec<OsString>),
    Within(Work),
}

impl fmt::Debug for Caller {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command(command) => formatter.debug_tuple("Command").field(command).finish(),
            Self::Within(_) => formatter.write_str("Within"),
        }
    }
}

enum Helper {
    Program(Child),
    Thread(JoinHandle<()>),
}

impl Helper {
    fn give_up(&mut self) {
        if let Self::Program(child) = self {
            let _ = child.kill();
        }
    }

    fn end(self) -> Option<i32> {
        match self {
            Self::Program(mut child) => child.wait().ok()?.code(),
            Self::Thread(thread) => thread.join().ok().map(|()| 0),
        }
    }
}

fn belongs_to_root(program: &Path) -> bool {
    program.ancestors().all(|path| {
        path.symlink_metadata().is_ok_and(|found| {
            let others_write = found.mode() & 0o022 != 0;
            let shared = found.is_dir() && found.mode() & 0o1000 != 0;
            found.uid() == 0 && !found.is_symlink() && (!others_write || shared)
        })
    })
}

impl Caller {
    pub fn system() -> Result<Self> {
        Self::of(process::own_program()?)
    }

    pub fn of(program: PathBuf) -> Result<Self> {
        if !belongs_to_root(&program) {
            return Err(Error::Invalid(format!(
                "Administrator mode needs zestfiles to be installed by a package. {} can be \
                 changed without the password of the administrator",
                program.display()
            )));
        }
        let pkexec = find_program("pkexec").ok_or(Error::MissingProgram("pkexec".into()))?;
        Ok(Self::with([
            pkexec.into(),
            "--disable-internal-agent".into(),
            program.into(),
            OPTION.into(),
        ]))
    }

    pub fn with(command: impl IntoIterator<Item = OsString>) -> Self {
        Self::Command(command.into_iter().collect())
    }

    fn start(&self) -> Result<(Helper, UnixStream)> {
        let failed = |error: std::io::Error| Error::Invalid(error.to_string());
        let (ours, theirs) = UnixStream::pair().map_err(failed)?;
        let command = match self {
            Self::Command(command) => command,
            Self::Within(work) => {
                let work = work.clone();
                return Ok((Helper::Thread(thread::spawn(move || work(theirs))), ours));
            }
        };
        let (input, output) = (OwnedFd::from(theirs.try_clone().map_err(failed)?), theirs);
        let (program, arguments) = command
            .split_first()
            .ok_or_else(|| Error::MissingProgram("pkexec".into()))?;
        let mut command = Command::new(program);
        command
            .args(arguments)
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
            .env("LC_ALL", "C.UTF-8")
            .stdin(Stdio::from(input))
            .stdout(Stdio::from(OwnedFd::from(output)))
            .stderr(Stdio::piped());
        let child = command.spawn().map_err(|error| Error::Command {
            program: PathBuf::from(program).display().to_string(),
            message: error.to_string(),
        })?;
        Ok((Helper::Program(child), ours))
    }
}

fn refusal(code: Option<i32>, said: &str) -> Error {
    let said = said.trim();
    if code == Some(DISMISSED) {
        return Error::Cancelled;
    }
    if said.contains("No authentication agent") {
        return Error::Invalid(
            "No program that asks for the password of the administrator is running, for example \
             hyprpolkitagent"
                .into(),
        );
    }
    if code == Some(REFUSED) && (said.is_empty() || said.contains("Not authorized")) {
        return Error::Invalid("The administrator rights were not given".into());
    }
    let last = said.lines().last().unwrap_or("it ended without an answer");
    Error::Invalid(format!("Administrator mode failed: {last}"))
}

fn is_readable(link: &UnixStream) -> bool {
    let wait = Timespec {
        tv_sec: 0,
        tv_nsec: 100_000_000,
    };
    let mut waited = [PollFd::new(link, PollFlags::IN)];
    poll(&mut waited, Some(&wait)).is_ok_and(|ready| ready > 0)
}

fn listen(
    link: &mut UnixStream,
    helper: &mut Helper,
    steps: &[Step],
    control: &Control,
    report: &mut dyn FnMut(Report),
) -> Result<Option<bool>> {
    let broken = |error: &dyn std::fmt::Display| Error::Invalid(error.to_string());
    let mut request = serde_json::to_string(steps).map_err(|error| broken(&error))?;
    request.push('\n');
    let (mut buffer, mut chunk) = (Vec::new(), [0; 16 << 10]);
    let (mut ready, mut stopped, mut paused) = (false, false, false);
    loop {
        if control.is_cancelled() && !stopped {
            stopped = true;
            let _ = link.shutdown(Shutdown::Write);
            if !ready {
                helper.give_up();
                return Err(Error::Cancelled);
            }
        }
        if ready && !stopped && control.is_paused() != paused {
            paused = !paused;
            let _ = link.write_all(&[if paused { PAUSE } else { RESUME }]);
        }
        if !is_readable(link) {
            continue;
        }
        let count = match link.read(&mut chunk) {
            Ok(0) => return Ok(None),
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == ErrorKind::ConnectionReset => return Ok(None),
            Err(error) => return Err(broken(&error)),
        };
        buffer.extend_from_slice(&chunk[..count]);
        while let Some(end) = buffer.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            match serde_json::from_slice(&line).map_err(|error| broken(&error))? {
                Report::Ready if !ready => {
                    ready = true;
                    link.write_all(request.as_bytes())
                        .map_err(|error| broken(&error))?;
                }
                Report::End { cancelled } => return Ok(Some(cancelled)),
                told => report(told),
            }
        }
        if buffer.len() > LONGEST {
            return Err(Error::Invalid(
                "Administrator mode sent a wrong answer".into(),
            ));
        }
    }
}

pub fn call(
    caller: &Caller,
    steps: &[Step],
    control: &Control,
    report: &mut dyn FnMut(Report),
) -> Result<bool> {
    let (mut helper, mut link) = caller.start()?;
    let errors = match &mut helper {
        Helper::Program(child) => child.stderr.take(),
        Helper::Thread(_) => None,
    };
    let errors = errors.map(|stderr| {
        thread::spawn(move || {
            let mut said = Vec::new();
            let _ = stderr.take(64 << 10).read_to_end(&mut said);
            String::from_utf8_lossy(&said).into_owned()
        })
    });
    let mut begun = false;
    let ended = listen(&mut link, &mut helper, steps, control, &mut |told| {
        begun = true;
        report(told);
    });
    drop(link);
    let code = helper.end();
    match ended {
        Ok(Some(cancelled)) => Ok(cancelled),
        Ok(None) if begun => Err(Error::Invalid(
            "Administrator mode ended before the task was finished".into(),
        )),
        Ok(None) => {
            let said = errors
                .and_then(|errors| errors.join().ok())
                .unwrap_or_default();
            Err(refusal(code, &said))
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::administrator::Existing;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;
    use tempfile::tempdir;

    fn script(text: &str) -> Caller {
        Caller::with(["sh", "-c", text].map(OsString::from))
    }

    fn steps() -> Vec<Step> {
        vec![Step::Copy {
            from: "/a b".into(),
            to: "/c".into(),
            existing: Existing::Refuse,
        }]
    }

    fn told(caller: &Caller) -> (Result<bool>, Vec<Report>) {
        let mut reports = Vec::new();
        let result = call(caller, &steps(), &Control::new(), &mut |report| {
            reports.push(report);
        });
        (result, reports)
    }

    #[test]
    fn the_steps_are_sent_once_the_helper_is_ready() {
        let folder = tempdir().unwrap();
        let sent = folder.path().join("sent");
        let caller = script(&format!(
            "echo '\"Ready\"'; read -r line; printf '%s' \"$line\" > '{}'; \
             echo '{{\"Done\":{{\"step\":0}}}}'; echo '{{\"End\":{{\"cancelled\":false}}}}'",
            sent.display()
        ));
        let (result, reports) = told(&caller);
        assert!(!result.unwrap());
        assert_eq!(reports, [Report::Done { step: 0 }]);
        let sent: Vec<Step> = serde_json::from_slice(&fs::read(sent).unwrap()).unwrap();
        assert_eq!(sent, steps());
    }

    #[test]
    fn a_refused_password_is_explained() {
        let text = |script_text: &str| {
            let (result, reports) = told(&script(script_text));
            assert!(reports.is_empty());
            result.unwrap_err()
        };
        assert!(matches!(text("exit 126"), Error::Cancelled));
        assert_eq!(
            text("echo 'Error executing command as another user: Not authorized' >&2; exit 127")
                .to_string(),
            "The administrator rights were not given"
        );
        let agent = "Error executing command: No authentication agent found.";
        assert!(
            text(&format!("echo '{agent}' >&2; exit 127"))
                .to_string()
                .contains("hyprpolkitagent")
        );
        assert!(text("echo odd >&2; exit 1").to_string().ends_with("odd"));
        assert!(matches!(
            told(&Caller::with(["/nowhere/pkexec".into()])).0,
            Err(Error::Command { .. })
        ));
    }

    #[test]
    fn an_early_end_and_a_wrong_answer_are_told() {
        let (result, _) = told(&script(
            "echo '\"Ready\"'; read -r line; echo '{\"Done\":{\"step\":0}}'",
        ));
        assert!(result.unwrap_err().to_string().contains("before the task"));
        assert!(told(&script("echo nonsense")).0.is_err());
    }

    #[test]
    fn cancelling_stops_the_question_and_the_work() {
        let control = Control::new();
        control.cancel();
        let waiting = script("exec sleep 60");
        let result = call(&waiting, &steps(), &control, &mut |_| {});
        assert!(matches!(result, Err(Error::Cancelled)));

        let control = Control::new();
        let working = script(
            "echo '\"Ready\"'; read -r line; echo '{\"Done\":{\"step\":0}}'; cat; \
             echo '{\"End\":{\"cancelled\":true}}'",
        );
        let stopper = control.clone();
        let result = call(&working, &steps(), &control, &mut |_| {
            let stopper = stopper.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(50));
                stopper.cancel();
            });
        });
        assert!(result.unwrap());
    }

    #[test]
    fn pausing_is_passed_on() {
        let folder = tempdir().unwrap();
        let orders = folder.path().join("orders");
        let caller = script(&format!(
            "echo '\"Ready\"'; read -r line; echo '{{\"Done\":{{\"step\":0}}}}'; \
             dd bs=1 count=1 2>/dev/null > '{0}'; echo '{{\"Done\":{{\"step\":1}}}}'; \
             dd bs=1 count=1 2>/dev/null >> '{0}'; echo '{{\"End\":{{\"cancelled\":false}}}}'",
            orders.display()
        ));
        let control = Control::new();
        let result = call(&caller, &steps(), &control, &mut |report| match report {
            Report::Done { step: 0 } => control.pause(),
            _ => control.resume(),
        });
        assert!(!result.unwrap());
        assert_eq!(fs::read(orders).unwrap(), [PAUSE, RESUME]);
    }

    #[test]
    fn only_a_program_that_belongs_to_root_is_started() {
        let folder = tempdir().unwrap();
        let program = folder.path().join("zestfiles");
        fs::write(&program, "").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let root = rustix::process::geteuid().is_root();
        assert_eq!(belongs_to_root(&program), root);
        assert!(!belongs_to_root(Path::new("/nowhere/zestfiles")));
        assert!(belongs_to_root(Path::new("/usr")));
        if !root {
            let error = Caller::of(program).unwrap_err().to_string();
            assert!(error.contains("installed by a package"), "{error}");
        }
    }
}
