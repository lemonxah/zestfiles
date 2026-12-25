use super::{Format, Skipped, names};
use crate::{Control, Error, Result, process, process::Output};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, SystemTime};

const TICK: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, Default)]
pub(super) struct Tools {
    pub(super) bsdtar: Option<PathBuf>,
    pub(super) seven_zip: Option<PathBuf>,
    pub(super) unrar: Option<PathBuf>,
}

impl Tools {
    pub(super) fn find() -> Self {
        Self {
            bsdtar: process::find_program("bsdtar"),
            seven_zip: ["7z", "7zz"].iter().find_map(process::find_program),
            unrar: process::find_program("unrar"),
        }
    }

    pub(super) fn bsdtar(&self) -> Result<&Path> {
        self.bsdtar
            .as_deref()
            .ok_or_else(|| Error::MissingProgram("bsdtar".into()))
    }

    pub(super) fn seven_zip(&self) -> Result<&Path> {
        self.seven_zip
            .as_deref()
            .ok_or_else(|| Error::MissingProgram("7z".into()))
    }

    pub(super) fn unrar(&self) -> Result<&Path> {
        self.unrar
            .as_deref()
            .ok_or_else(|| Error::MissingProgram("unrar".into()))
    }
}

pub(super) fn literal_pattern(name: &str) -> String {
    let mut pattern = String::with_capacity(name.len());
    for letter in name.chars() {
        if "*?[]\\^$".contains(letter) {
            pattern.push('\\');
        }
        pattern.push(letter);
    }
    pattern
}

pub(super) fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .env("LC_ALL", "C.UTF-8")
        .env("LANG", "C.UTF-8")
        .env_remove("LANGUAGE")
        .env_remove("TAR_READER_OPTIONS")
        .env_remove("TAR_WRITER_OPTIONS")
        .env_remove("RARINISWITCHES");
    command
}

pub(super) fn stream_program(format: Format) -> Option<(&'static str, &'static [&'static str])> {
    match format {
        Format::Gz => Some(("gzip", &["-dc"])),
        Format::Bz2 => Some(("bzip2", &["-dc"])),
        Format::Xz => Some(("xz", &["-dc"])),
        Format::Zst => Some(("zstd", &["-dc", "--long=31"])),
        Format::Lz4 => Some(("lz4", &["-dc"])),
        _ => None,
    }
}

pub(super) fn stream_command(format: Format, script: &str, path: &Path) -> Result<Command> {
    let (name, arguments) = stream_program(format)
        .ok_or_else(|| Error::Invalid("This is not a compressed file".into()))?;
    let program =
        process::find_program(name).ok_or_else(|| Error::MissingProgram(name.to_string()))?;
    let mut command = command(Path::new("sh"));
    command
        .args(["-c", script, "sh"])
        .arg(program)
        .args(arguments)
        .arg("--")
        .arg(path);
    Ok(command)
}

pub(super) fn holds_tar(format: Format, path: &Path, control: &Control) -> Result<bool> {
    let mut command = stream_command(format, "\"$@\" 2>/dev/null | head -c 512", path)?;
    Ok(names::is_tar(
        &process::capture(&mut command, None, control)?.stdout,
    ))
}

pub(super) fn unix_time(seconds: i64, nanoseconds: u32) -> Option<SystemTime> {
    let distance = Duration::from_secs(seconds.unsigned_abs());
    let base = if seconds < 0 {
        SystemTime::UNIX_EPOCH.checked_sub(distance)
    } else {
        SystemTime::UNIX_EPOCH.checked_add(distance)
    }?;
    base.checked_add(Duration::from_nanos(u64::from(nanoseconds)))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Usage {
    pub(super) read: u64,
    pub(super) written: u64,
    pub(super) files: Vec<PathBuf>,
}

fn parse_io(text: &str) -> (u64, u64) {
    let value = |key: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(key)?.trim().parse().ok())
            .unwrap_or(0)
    };
    (value("rchar:"), value("wchar:"))
}

fn usage(process: u32) -> Option<Usage> {
    let folder = PathBuf::from(format!("/proc/{process}"));
    let (read, written) = parse_io(&fs::read_to_string(folder.join("io")).ok()?);
    let files = fs::read_dir(folder.join("fd"))
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| fs::read_link(entry.path()).ok())
                .filter(|target| target.is_absolute())
                .collect()
        })
        .unwrap_or_default();
    Some(Usage {
        read,
        written,
        files,
    })
}

fn child_of(thread: i32) -> Option<u32> {
    fs::read_to_string(format!("/proc/self/task/{thread}/children"))
        .ok()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

enum Event {
    Started(i32),
    Finished,
}

pub(super) fn supervise(
    command: &mut Command,
    input: Option<&[u8]>,
    control: &Control,
    tick: &mut dyn FnMut(&Usage),
) -> Result<Output> {
    let (sender, receiver) = mpsc::channel();
    thread::scope(|scope| {
        let worker = scope.spawn(move || {
            let _ = sender.send(Event::Started(
                rustix::thread::gettid().as_raw_nonzero().get(),
            ));
            let result = process::capture(command, input, control);
            let _ = sender.send(Event::Finished);
            result
        });
        let mut thread = None;
        let mut process = None;
        loop {
            match receiver.recv_timeout(TICK) {
                Ok(Event::Started(id)) => thread = Some(id),
                Ok(Event::Finished) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    process = process.or_else(|| thread.and_then(child_of));
                    if let Some(usage) = process.and_then(usage) {
                        tick(&usage);
                    }
                }
            }
        }
        worker
            .join()
            .unwrap_or_else(|_| Err(Error::Invalid("The archive program could not run".into())))
    })
}

const DAMAGED: &[&str] = &[
    "Truncated",
    "truncated",
    "Unrecognized archive format",
    "Damaged",
    "damaged",
    "ecompression failed",
    "CRC",
    "Checksum error",
    "checksum",
    "orrupt",
    "Data Error",
    "Headers Error",
    "nexpected end",
    "Unexpected EOF",
    "premature end",
    "Unconfirmed start",
    "Is not archive",
    "as archive",
    "file as [",
    "not in gzip format",
    "not a bzip2 file",
    "not RAR archive",
    "File format not recognized",
    "ends unexpectedly",
    "unsupported format",
    "Unrecognized header",
    "could not complete",
    "Seek error",
    "Missing volume",
    "Cannot find volume",
    "Bad archive",
];

fn contains(text: &str, needles: &[&str]) -> bool {
    needles.iter().any(|needle| text.contains(needle))
}

fn summary(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .map(|line| {
            line.trim_start_matches("bsdtar: ")
                .trim_start_matches("ERROR: ")
                .trim_start_matches("WARNING: ")
        })
        .find(|line| {
            !line.is_empty()
                && !line.starts_with("Error exit delayed")
                && !line.starts_with("Removing leading")
                && !matches!(*line, "ERROR:" | "ERRORS:" | "WARNINGS:" | "System ERROR:")
        })
        .unwrap_or_default()
        .to_string()
}

pub(super) struct Failure<'a> {
    pub(super) program: &'a str,
    pub(super) archive: &'a str,
    pub(super) folder: &'a Path,
    pub(super) has_password: bool,
    pub(super) creating: bool,
}

impl Failure<'_> {
    pub(super) fn describe(&self, output: &Output) -> Error {
        let text = output.stderr_text();
        let io_error = |kind: io::ErrorKind| Error::Io {
            path: self.folder.to_path_buf(),
            source: kind.into(),
        };
        if contains(&text, &["No space left on device"]) {
            return io_error(io::ErrorKind::StorageFull);
        }
        if contains(&text, &["Disk quota exceeded"]) {
            return io_error(io::ErrorKind::QuotaExceeded);
        }
        if contains(&text, &["Read-only file system"]) {
            return io_error(io::ErrorKind::ReadOnlyFilesystem);
        }
        let refused = contains(
            &text,
            &[
                "Wrong password",
                "Incorrect password",
                "Incorrect passphrase",
                "Passphrase required",
            ],
        );
        if refused || (!self.has_password && contains(&text, &["Break signaled"])) {
            return if self.has_password {
                Error::WrongPassword
            } else {
                Error::PasswordNeeded
            };
        }
        if self.creating || contains(&text, &["Permission denied", "Input/output error"]) {
            return self.verbatim(&text, output.code);
        }
        if contains(&text, &["File name too long"]) {
            return Error::Invalid(format!(
                "{} contains a file name that is too long for this file system",
                self.archive
            ));
        }
        if contains(
            &text,
            &["Unsupported Method", "Unsupported ZIP compression method"],
        ) || text
            .lines()
            .any(|line| line.contains("not supported") && !line.contains("Operation not supported"))
        {
            return Error::Invalid(format!(
                "{} uses a compression method that is not supported",
                self.archive
            ));
        }
        if contains(&text, DAMAGED) {
            return Error::Invalid(format!("{} is damaged or incomplete", self.archive));
        }
        self.verbatim(&text, output.code)
    }

    fn verbatim(&self, text: &str, code: Option<i32>) -> Error {
        let message = match (summary(text), code) {
            (line, _) if !line.is_empty() => line,
            (_, Some(code)) => format!("stopped with code {code}"),
            _ => "was killed".into(),
        };
        Error::Command {
            program: self.program.into(),
            message,
        }
    }
}

fn skipped(path: &str, reason: &str) -> Skipped {
    Skipped {
        path: path.trim_start_matches("./").to_string(),
        reason: reason.to_string(),
    }
}

pub(super) const OUTSIDE: &str = "points outside the archive";
pub(super) const CANNOT_CREATE: &str = "cannot be created here";

pub(super) fn judge_bsdtar(output: &Output) -> Option<Vec<Skipped>> {
    if output.success {
        return Some(Vec::new());
    }
    let text = output.stderr_text();
    let mut finished = false;
    let mut result = Vec::new();
    for line in text.lines().filter(|line| !line.is_empty()) {
        if line.starts_with("bsdtar: Error exit delayed") {
            finished = true;
        } else if line.starts_with("bsdtar: Removing leading") {
            continue;
        } else if let Some((path, _)) = line
            .rsplit_once(": Path contains '..'")
            .or_else(|| line.split_once(": Cannot extract through symlink "))
            .or_else(|| line.split_once(": Hard-link target "))
        {
            result.push(skipped(path, OUTSIDE));
        } else if let Some((path, _)) = line
            .split_once(": Can't create '")
            .filter(|_| line.ends_with(": Operation not permitted"))
        {
            result.push(skipped(path, CANNOT_CREATE));
        } else {
            return None;
        }
    }
    (finished && !result.is_empty()).then_some(result)
}

pub(super) fn judge_seven_zip(output: &Output) -> Option<Vec<Skipped>> {
    let text = output.stderr_text();
    let errors: Vec<&str> = text
        .lines()
        .filter_map(|line| line.strip_prefix("ERROR: "))
        .collect();
    if output.success {
        return Some(Vec::new());
    }
    if errors.is_empty() {
        return (output.code == Some(1)).then(Vec::new);
    }
    if text.contains("ERRORS:") || text.contains("System ERROR") {
        return None;
    }
    errors
        .into_iter()
        .map(|line| {
            let mut parts = line.split(" : ");
            match parts.next()? {
                "Dangerous link path was ignored" => Some(skipped(parts.next()?, OUTSIDE)),
                "Cannot create hard link" => Some(skipped(parts.nth(2)?, OUTSIDE)),
                "Cannot open output file" if parts.next()? == "errno=20" => {
                    Some(skipped(parts.nth(1)?, OUTSIDE))
                }
                "Cannot create symbolic link" if parts.next()? == "errno=1" => {
                    Some(skipped(parts.nth(1)?, CANNOT_CREATE))
                }
                _ => None,
            }
        })
        .collect()
}

pub(super) fn judge_unrar(output: &Output) -> Option<Vec<Skipped>> {
    let text = format!("{}\n{}", output.stdout_text(), output.stderr_text());
    let result: Vec<Skipped> = text
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("Skipping the potentially unsafe ")?
                .split_once(" -> ")
        })
        .map(|(path, _)| skipped(path, OUTSIDE))
        .collect();
    let harmless = output.code == Some(1)
        && !result.is_empty()
        && !contains(&text, DAMAGED)
        && !contains(&text, &["ERROR", "Cannot", "annot create"]);
    (output.success || harmless).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(code: i32, stderr: &str) -> Output {
        Output {
            cut: false,
            success: code == 0,
            code: Some(code),
            stdout: Vec::new(),
            stderr: stderr.as_bytes().to_vec(),
        }
    }

    fn describe(code: i32, stderr: &str, has_password: bool) -> Error {
        Failure {
            program: "tool",
            archive: "a.zip",
            folder: Path::new("/target"),
            has_password,
            creating: false,
        }
        .describe(&output(code, stderr))
    }

    #[test]
    fn tool_messages_become_plain_errors() {
        let damaged = [
            "bsdtar: Error opening archive: Unrecognized archive format",
            "src/big: Truncated tar archive detected while reading data: Unknown error -1",
            "ERROR: Data Error : src/big",
            "ERROR: CRC Failed : a",
            "ERRORS:\nUnexpected end of archive",
            "gzip: x: unexpected end of file",
            "gzip: x: not in gzip format",
            "xz: x: File format not recognized",
            "zstd: x: unsupported format",
            "bzip2: Compressed file ends unexpectedly;",
            "Error 44 : Unrecognized header : file cannot be decoded",
        ];
        for text in damaged {
            assert_eq!(
                describe(2, text, false).to_string(),
                "a.zip is damaged or incomplete",
                "{text}"
            );
        }
        assert_eq!(
            describe(1, "gzip: stdout: No space left on device", false).to_string(),
            "/target: the disk is full"
        );
        assert_eq!(
            describe(1, "a/b: Can't restore time: Operation not supported", false).to_string(),
            "tool: a/b: Can't restore time: Operation not supported"
        );
        assert_eq!(
            describe(2, "ERROR: Unsupported Method : a", false).to_string(),
            "a.zip uses a compression method that is not supported"
        );
        assert_eq!(
            describe(7, "bsdtar: strange thing", false).to_string(),
            "tool: strange thing"
        );
        assert_eq!(
            describe(7, "", false).to_string(),
            "tool: stopped with code 7"
        );
    }

    #[test]
    fn password_messages_depend_on_whether_one_was_given() {
        for text in [
            "ERROR: Wrong password : a",
            "ERROR: Data Error in encrypted file. Wrong password? : a",
            "Incorrect password for a",
            "bsdtar: Incorrect passphrase",
        ] {
            assert!(matches!(describe(2, text, true), Error::WrongPassword));
            assert!(matches!(describe(2, text, false), Error::PasswordNeeded));
        }
        assert!(matches!(
            describe(255, "Break signaled", false),
            Error::PasswordNeeded
        ));
    }

    #[test]
    fn bsdtar_skips_are_told_apart_from_failures() {
        let text = "../a: Path contains '..': Unknown error -1\n\
                    d/b: Cannot extract through symlink d/b: Too many levels of symbolic links\n\
                    h: Hard-link target 'x' does not exist: No such file or directory\n\
                    null: Can't create 'null': Operation not permitted\n\
                    bsdtar: Error exit delayed from previous errors";
        let skipped = judge_bsdtar(&output(1, text)).unwrap();
        let paths: Vec<&str> = skipped.iter().map(|item| item.path.as_str()).collect();
        assert_eq!(paths, ["../a", "d/b", "h", "null"]);
        assert_eq!(skipped[0].reason, OUTSIDE);
        assert_eq!(skipped[3].reason, CANNOT_CREATE);
        assert_eq!(judge_bsdtar(&output(0, "warning")), Some(Vec::new()));
        for text in [
            "../a: Path contains '..': Unknown error -1",
            "a: Write failed\nbsdtar: Error exit delayed from previous errors",
            "a: Can't create 'a': No space left on device\nbsdtar: Error exit delayed from previous errors",
            "bsdtar: Error exit delayed from previous errors",
            "",
        ] {
            assert_eq!(judge_bsdtar(&output(1, text)), None, "{text}");
        }
    }

    #[test]
    fn seven_zip_skips_are_told_apart_from_failures() {
        let text = "ERROR: Dangerous link path was ignored : r : ../../victim\n\
                    ERROR: Cannot open output file : errno=20 : Not a directory : ./d/x\n\
                    ERROR: Cannot create hard link : errno=2 : No such file or directory : ./h : /x\n\
                    ERROR: Cannot create symbolic link : errno=1 : Operation not permitted : ./s";
        let skipped = judge_seven_zip(&output(2, text)).unwrap();
        let paths: Vec<&str> = skipped.iter().map(|item| item.path.as_str()).collect();
        assert_eq!(paths, ["r", "d/x", "h", "s"]);
        assert_eq!(judge_seven_zip(&output(0, "")), Some(Vec::new()));
        assert_eq!(judge_seven_zip(&output(1, "WARNING: x")), Some(Vec::new()));
        for text in [
            "ERROR: CRC Failed : a",
            "ERROR: Dangerous link path was ignored : r : x\nERROR: Data Error : a",
            "ERROR: Dangerous link path was ignored : r : x\nERRORS:\nUnexpected end of archive",
            "ERROR: Cannot open output file : errno=28 : No space left on device : ./a",
            "",
        ] {
            assert_eq!(judge_seven_zip(&output(2, text)), None, "{text}");
        }
    }

    #[test]
    fn unrar_codes_are_judged() {
        let text = "Skipping the potentially unsafe l -> ../../x link. For archives";
        assert_eq!(
            judge_unrar(&output(1, text)),
            Some(vec![skipped("l", OUTSIDE)])
        );
        assert_eq!(judge_unrar(&output(0, "")), Some(Vec::new()));
        assert_eq!(judge_unrar(&output(1, "")), None);
        let mixed = format!("{text}\nUnexpected end of archive");
        assert_eq!(judge_unrar(&output(1, &mixed)), None);
        assert_eq!(judge_unrar(&output(3, "")), None);
        assert_eq!(judge_unrar(&output(11, "")), None);
    }

    #[test]
    fn supervising_reports_bytes_and_open_files() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path().canonicalize().unwrap();
        let (file, enough) = (root.join("out"), root.join("enough"));
        let mut command = command(Path::new("sh"));
        command
            .args([
                "-c",
                "exec 5>\"$1\"; head -c 50000 /dev/zero >&5; printf 12345 >&5; tries=0; \
                 while [ ! -e \"$2\" ] && [ $tries -lt 600 ]; do \
                 tries=$((tries + 1)); sleep 0.05; done; exit 4",
                "sh",
            ])
            .args([&file, &enough]);
        let mut seen: Vec<Usage> = Vec::new();
        let writes = |seen: &[Usage]| {
            seen.iter()
                .any(|usage| usage.written >= 5 && usage.files.contains(&file))
        };
        let output = supervise(&mut command, None, &Control::default(), &mut |usage| {
            seen.push(usage.clone());
            if seen.len() >= 2 && writes(&seen) {
                std::fs::write(&enough, "").unwrap();
            }
        })
        .unwrap();
        assert_eq!(output.code, Some(4));
        assert!(seen.len() >= 2);
        assert!(writes(&seen), "{seen:?}");
    }

    #[test]
    fn supervising_can_be_cancelled_from_the_tick() {
        let control = Control::default();
        let result = supervise(
            command(Path::new("sh")).args(["-c", "sleep 20"]),
            None,
            &control,
            &mut |_| control.cancel(),
        );
        assert!(matches!(result, Err(Error::Cancelled)));
    }

    #[test]
    fn io_counters_are_parsed() {
        assert_eq!(parse_io("rchar: 12\nwchar: 34\nsyscr: 5\n"), (12, 34));
        assert_eq!(parse_io(""), (0, 0));
    }

    #[test]
    fn times_before_1970_are_valid() {
        assert!(unix_time(-5, 0).unwrap() < SystemTime::UNIX_EPOCH);
        assert_eq!(unix_time(0, 0), Some(SystemTime::UNIX_EPOCH));
    }

    #[test]
    fn missing_tools_are_named() {
        let none = Tools::default();
        assert!(matches!(none.bsdtar(), Err(Error::MissingProgram(name)) if name == "bsdtar"));
        assert!(matches!(none.seven_zip(), Err(Error::MissingProgram(name)) if name == "7z"));
        assert!(matches!(none.unrar(), Err(Error::MissingProgram(name)) if name == "unrar"));
        assert!(stream_command(Format::Zip, "", Path::new("/x")).is_err());
    }
}
