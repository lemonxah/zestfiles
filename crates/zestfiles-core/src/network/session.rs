use crate::{Control, Error, Result};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

const KEPT: usize = 8 * 1024 * 1024;
const TICK: Duration = Duration::from_millis(20);
const GRACE: Duration = Duration::from_millis(500);
const FAREWELL: Duration = Duration::from_secs(5);

pub(super) enum Reply {
    Wait,
    Send(Vec<u8>),
    Close,
}

pub(super) type Responder<'a> = &'a mut dyn FnMut(&[u8]) -> Reply;

#[derive(Debug, Default)]
pub(super) struct Transcript {
    pub success: bool,
    pub timed_out: bool,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

enum Piece {
    Output(Vec<u8>),
    Error(Vec<u8>),
    End,
}

fn pump(
    pipe: Option<impl Read + Send + 'static>,
    sender: Sender<Piece>,
    wrap: fn(Vec<u8>) -> Piece,
) {
    thread::spawn(move || {
        if let Some(mut pipe) = pipe {
            let mut buffer = [0; 8192];
            loop {
                match pipe.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(count) => {
                        if sender.send(wrap(buffer[..count].to_vec())).is_err() {
                            return;
                        }
                    }
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        }
        let _ = sender.send(Piece::End);
    });
}

fn stop(child: &mut Child) {
    let group = rustix::process::Pid::from_child(child);
    let _ = rustix::process::kill_process_group(group, rustix::process::Signal::KILL);
    let _ = child.kill();
    let _ = child.wait();
}

fn keep(store: &mut Vec<u8>, bytes: &[u8]) {
    let room = KEPT.saturating_sub(store.len()).min(bytes.len());
    store.extend_from_slice(&bytes[..room]);
}

pub(super) fn converse(
    command: &mut Command,
    limit: Duration,
    control: &Control,
    mut respond: Option<Responder>,
) -> Result<Transcript> {
    control.check()?;
    let program = Path::new(command.get_program())
        .file_name()
        .unwrap_or(command.get_program())
        .to_string_lossy()
        .into_owned();
    let mut child = command
        .stdin(if respond.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|source| match source.kind() {
            ErrorKind::NotFound => Error::MissingProgram(program.clone()),
            _ => Error::Command {
                program: program.clone(),
                message: source.to_string(),
            },
        })?;
    let (sender, receiver) = mpsc::channel();
    pump(child.stdout.take(), sender.clone(), Piece::Output);
    pump(child.stderr.take(), sender, Piece::Error);
    let mut stdin = child.stdin.take();
    let started = Instant::now();
    let mut limit = limit;
    let mut transcript = Transcript::default();
    let mut answered = 0;
    let mut open_pipes = 2;
    let mut finished: Option<Instant> = None;
    loop {
        match receiver.recv_timeout(TICK) {
            Ok(Piece::Output(bytes)) => {
                keep(&mut transcript.stdout, &bytes);
                let reply = match respond.as_mut() {
                    Some(respond) => respond(&transcript.stdout[answered..]),
                    None => Reply::Wait,
                };
                match reply {
                    Reply::Wait => {}
                    Reply::Send(answer) => {
                        answered = transcript.stdout.len();
                        if let Some(pipe) = stdin.as_mut() {
                            let _ = pipe.write_all(&answer).and_then(|()| pipe.flush());
                        }
                    }
                    Reply::Close => {
                        answered = transcript.stdout.len();
                        stdin = None;
                        limit = limit.min(started.elapsed() + FAREWELL);
                    }
                }
            }
            Ok(Piece::Error(bytes)) => keep(&mut transcript.stderr, &bytes),
            Ok(Piece::End) => open_pipes -= 1,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                open_pipes = 0;
                thread::sleep(TICK);
            }
        }
        if finished.is_none() {
            match child.try_wait() {
                Ok(Some(status)) => {
                    transcript.success = status.success();
                    finished = Some(Instant::now());
                }
                Ok(None) => {}
                Err(source) => {
                    stop(&mut child);
                    return Err(Error::Command {
                        program,
                        message: source.to_string(),
                    });
                }
            }
        }
        if let Some(finished) = finished
            && (open_pipes == 0 || finished.elapsed() > GRACE)
        {
            return Ok(transcript);
        }
        if finished.is_none() && control.is_cancelled() {
            stop(&mut child);
            return Err(Error::Cancelled);
        }
        if finished.is_none() && started.elapsed() >= limit {
            stop(&mut child);
            transcript.timed_out = true;
            return Ok(transcript);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn answers_prompts_in_turn() {
        let mut prompts = Vec::new();
        let transcript = converse(
            &mut shell(
                "printf 'one: '; read a; printf 'two: '; read b; echo \"$a-$b\"; echo bad >&2",
            ),
            Duration::from_secs(10),
            &Control::default(),
            Some(&mut |tail| {
                if !tail.ends_with(b": ") {
                    return Reply::Wait;
                }
                prompts.push(String::from_utf8_lossy(tail).into_owned());
                Reply::Send(format!("{}\n", prompts.len()).into_bytes())
            }),
        )
        .unwrap();
        assert!(transcript.success);
        assert!(!transcript.timed_out);
        assert_eq!(transcript.stdout, b"one: two: 1-2\n");
        assert_eq!(transcript.stderr, b"bad\n");
        assert_eq!(prompts, ["one: ", "two: "]);
    }

    #[test]
    fn closing_the_input_ends_a_prompt() {
        let transcript = converse(
            &mut shell("printf 'name: '; read a || exit 3"),
            Duration::from_secs(10),
            &Control::default(),
            Some(&mut |_| Reply::Close),
        )
        .unwrap();
        assert!(!transcript.success);
        assert!(!transcript.timed_out);
    }

    #[test]
    fn a_slow_program_is_stopped_at_the_limit_and_keeps_its_output() {
        let started = Instant::now();
        let transcript = converse(
            &mut shell("echo partial; sleep 30 | cat"),
            Duration::from_millis(1500),
            &Control::default(),
            None,
        )
        .unwrap();
        assert!(transcript.timed_out);
        assert!(!transcript.success);
        assert_eq!(transcript.stdout, b"partial\n");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn cancelling_stops_the_program() {
        let control = Control::default();
        let other = control.clone();
        let started = Instant::now();
        let worker = thread::spawn(move || {
            converse(
                &mut shell("sleep 30"),
                Duration::from_secs(60),
                &other,
                None,
            )
        });
        thread::sleep(Duration::from_millis(60));
        control.cancel();
        assert!(matches!(worker.join().unwrap(), Err(Error::Cancelled)));
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(matches!(
            converse(&mut shell("true"), GRACE, &control, None),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn a_background_child_holding_the_pipes_does_not_block() {
        let started = Instant::now();
        let transcript = converse(
            &mut shell("sleep 20 & echo done"),
            Duration::from_secs(30),
            &Control::default(),
            None,
        )
        .unwrap();
        assert!(transcript.success);
        assert_eq!(transcript.stdout, b"done\n");
        assert!(started.elapsed() < Duration::from_secs(15));
    }

    #[test]
    fn missing_programs_are_named() {
        assert!(matches!(
            converse(
                &mut Command::new("/nowhere/zestfiles-missing"),
                GRACE,
                &Control::default(),
                None
            ),
            Err(Error::MissingProgram(name)) if name == "zestfiles-missing"
        ));
    }

    #[test]
    fn stored_output_is_capped() {
        let mut store = vec![0; KEPT - 2];
        keep(&mut store, b"abcdef");
        assert_eq!(store.len(), KEPT);
        assert!(store.ends_with(b"ab"));
    }
}
