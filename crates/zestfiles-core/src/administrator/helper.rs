use super::hands::Hands;
use super::steps::{Report, Step};
use crate::{Control, Error, Result};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::thread;

pub(super) const PAUSE: u8 = b'p';
pub(super) const RESUME: u8 = b'r';
const LONGEST: u64 = 64 << 20;

fn homes(passwd: &str, user: u32) -> Vec<PathBuf> {
    let mut homes = vec![PathBuf::from("/root")];
    homes.extend(passwd.lines().filter_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        let same = fields.get(2)?.parse::<u32>().ok()? == user;
        let home = PathBuf::from(*fields.get(5)?);
        (same && home.is_absolute() && home.parent().is_some()).then_some(home)
    }));
    homes
}

pub fn serve_as_root() -> Result<()> {
    let refused = || {
        Error::Invalid(
            "This option is for zestfiles itself, which starts it through pkexec".to_string(),
        )
    };
    let user = std::env::var("PKEXEC_UID")
        .ok()
        .and_then(|user| user.parse().ok())
        .filter(|_| rustix::process::geteuid().is_root())
        .ok_or_else(refused)?;
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o022));
    let _ = std::env::set_current_dir("/");
    let passwd = fs::read_to_string("/etc/passwd").unwrap_or_default();
    let mut homes = homes(&passwd, user);
    let real: Vec<PathBuf> = homes
        .iter()
        .filter_map(|home| home.canonicalize().ok())
        .collect();
    homes.extend(real);
    serve(std::io::stdin(), std::io::stdout(), homes)
}

fn steer(orders: impl BufRead, control: &Control) {
    for order in orders.bytes() {
        match order {
            Ok(PAUSE) => control.pause(),
            Ok(RESUME) => control.resume(),
            _ => break,
        }
    }
    control.cancel();
}

pub fn serve(
    input: impl Read + Send + 'static,
    mut output: impl Write,
    homes: Vec<PathBuf>,
) -> Result<()> {
    let broken = |error: &dyn std::fmt::Display| Error::Invalid(error.to_string());
    let control = Control::new();
    let mut say = |report: Report| {
        let sent = serde_json::to_string(&report)
            .map_err(std::io::Error::from)
            .and_then(|line| writeln!(output, "{line}"))
            .and_then(|()| output.flush());
        if sent.is_err() {
            control.cancel();
        }
    };
    say(Report::Ready);
    let mut input = BufReader::new(input);
    let mut line = String::new();
    input
        .by_ref()
        .take(LONGEST)
        .read_line(&mut line)
        .map_err(|error| broken(&error))?;
    let steps: Vec<Step> = serde_json::from_str(&line).map_err(|error| broken(&error))?;
    let steered = control.clone();
    thread::spawn(move || steer(input, &steered));
    let cancelled = Hands::new(homes, &control, &mut say).work(&steps);
    say(Report::End { cancelled });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    #[test]
    fn the_homes_of_root_and_the_user_are_known() {
        let passwd = "root:x:0:0::/root:/bin/sh\nada:x:1000:1000:Ada:/data/ada:/bin/sh\n\
                      odd:x:1000:1000::relative:/bin/sh\nbob:x:1001:1001::/home/bob:/bin/sh\nx\n";
        let paths = |found: &[&str]| found.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(homes(passwd, 1000), paths(&["/root", "/data/ada"]));
        assert_eq!(homes(passwd, 7), paths(&["/root"]));
    }

    #[test]
    fn nothing_runs_without_pkexec() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        let error = serve_as_root().unwrap_err().to_string();
        assert!(error.contains("pkexec"), "{error}");
    }

    #[test]
    fn the_work_is_paused_resumed_and_stopped_from_outside() {
        let (mut ours, theirs) = UnixStream::pair().unwrap();
        let control = Control::new();
        let steered = control.clone();
        let steering = thread::spawn(move || steer(BufReader::new(theirs), &steered));
        let wait = |reached: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !reached() {
                assert!(start.elapsed() < Duration::from_secs(20));
                thread::sleep(Duration::from_millis(1));
            }
        };
        ours.write_all(&[PAUSE]).unwrap();
        wait(&|| control.is_paused());
        ours.write_all(&[RESUME]).unwrap();
        wait(&|| !control.is_paused());
        assert!(!control.is_cancelled());
        drop(ours);
        steering.join().unwrap();
        assert!(control.is_cancelled());
        let other = Control::new();
        steer(&b"x"[..], &other);
        assert!(other.is_cancelled());
    }

    #[test]
    fn a_broken_request_changes_nothing() {
        for text in [
            "",
            "{}\n",
            "[{\"Delete\":{}}]\n",
            "[{\"Run\":{\"path\":\"/x\"}}]\n",
        ] {
            let mut said = Vec::new();
            assert!(serve(text.as_bytes(), &mut said, Vec::new()).is_err());
            assert_eq!(said, b"\"Ready\"\n");
        }
    }
}
