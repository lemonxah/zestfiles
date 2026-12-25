use crate::{Control, Error, IoContext, Result};
use std::io::{ErrorKind, Read};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::thread;
use std::time::{Duration, Instant};

const PIECE: usize = 64 * 1024;
const WAIT: Duration = Duration::from_millis(40);
const MESSAGE_BYTES: u64 = 16 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum End {
    Finished { success: bool, message: String },
    Stopped,
    Late,
}

pub(super) fn is_missing(error: &Error) -> bool {
    matches!(error, Error::Io { source, .. } if source.kind() == ErrorKind::NotFound)
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let group = rustix::process::Pid::from_child(&self.0);
            let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
            let _ = self.0.wait();
        }
    }
}

pub(super) fn stream(
    command: &mut Command,
    limit: Duration,
    control: &Control,
    take: &mut dyn FnMut(&[u8]) -> Result<bool>,
) -> Result<End> {
    control.check()?;
    let program = command.get_program().to_owned();
    let mut running = Running(
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .at(&program)?,
    );
    let started = Instant::now();
    let (sender, pieces) = sync_channel::<Vec<u8>>(4);
    let stdout = running.0.stdout.take();
    let stderr = running.0.stderr.take();
    thread::Builder::new()
        .name("search output".into())
        .spawn(move || {
            let Some(mut stdout) = stdout else {
                return;
            };
            loop {
                let mut piece = vec![0; PIECE];
                match stdout.read(&mut piece) {
                    Ok(0) | Err(_) => return,
                    Ok(count) => piece.truncate(count),
                }
                if sender.send(piece).is_err() {
                    return;
                }
            }
        })
        .at(&program)?;
    let message = thread::Builder::new()
        .name("search messages".into())
        .spawn(move || {
            let mut text = Vec::new();
            if let Some(mut stderr) = stderr {
                let _ = stderr.by_ref().take(MESSAGE_BYTES).read_to_end(&mut text);
                let _ = std::io::copy(&mut stderr, &mut std::io::sink());
            }
            String::from_utf8_lossy(&text).trim().to_string()
        })
        .at(&program)?;
    loop {
        control.check()?;
        let left = limit.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Ok(End::Late);
        }
        match pieces.recv_timeout(left.min(WAIT)) {
            Ok(piece) => {
                if !take(&piece)? {
                    return Ok(End::Stopped);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    loop {
        control.check()?;
        if let Some(status) = running.0.try_wait().at(&program)? {
            return Ok(End::Finished {
                success: status.success(),
                message: message
                    .join()
                    .map_err(|_| Error::Invalid("The output could not be read".into()))?,
            });
        }
        if started.elapsed() >= limit {
            return Ok(End::Late);
        }
        thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::path::Path;

    pub(crate) fn script(file: &Path, text: &str) {
        let output = crate::process::capture(
            Command::new("sh")
                .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
                .arg(file),
            Some(text.as_bytes()),
            &Control::default(),
        )
        .unwrap();
        assert!(output.success);
    }

    fn sh(text: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", text]);
        command
    }

    const LONG: Duration = Duration::from_secs(60);

    #[test]
    fn everything_that_is_written_arrives() {
        let mut bytes = Vec::new();
        let end = stream(
            &mut sh("head -c 300000 /dev/zero; echo wrong >&2; exit 3"),
            LONG,
            &Control::default(),
            &mut |piece| {
                bytes.extend_from_slice(piece);
                Ok(true)
            },
        )
        .unwrap();
        assert_eq!(bytes, vec![0; 300_000]);
        assert_eq!(
            end,
            End::Finished {
                success: false,
                message: "wrong".into()
            }
        );
    }

    #[test]
    fn the_program_ends_early_when_told_when_late_and_when_cancelled() {
        let started = Instant::now();
        let end = stream(
            &mut sh("echo; sleep 60"),
            LONG,
            &Control::default(),
            &mut |_| Ok(false),
        );
        assert_eq!(end.unwrap(), End::Stopped);
        let end = stream(
            &mut sh("sleep 60 | cat"),
            Duration::from_millis(60),
            &Control::default(),
            &mut |_| Ok(true),
        );
        assert_eq!(end.unwrap(), End::Late);
        let end = stream(
            &mut sh("exec >&- 2>&-; sleep 60"),
            Duration::from_millis(60),
            &Control::default(),
            &mut |_| Ok(true),
        );
        assert_eq!(end.unwrap(), End::Late);
        let control = Control::default();
        let other = control.clone();
        let result = stream(&mut sh("echo; sleep 60"), LONG, &control, &mut |_| {
            other.cancel();
            Ok(true)
        });
        assert!(matches!(result, Err(Error::Cancelled)));
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn a_missing_program_is_an_error() {
        let result = stream(
            &mut Command::new("/zestfiles/no/such/program"),
            LONG,
            &Control::default(),
            &mut |_| Ok(true),
        );
        assert!(is_missing(&result.unwrap_err()));
    }
}
