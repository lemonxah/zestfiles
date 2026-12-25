use crate::drives::Drives;
use crate::ops::{self, Observer, names};
use crate::undo::Change;
use crate::{Control, Error, Progress, Result};
use percent_encoding::percent_decode_str;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::process::{Pid, Signal, kill_process_group};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

pub const CURL: &str = "curl";
const LONGEST_ADDRESS: usize = 16 * 1024;
const LONGEST_NAME: usize = 200;
const CHUNK: usize = 128 * 1024;
const STALLED: Duration = Duration::from_secs(60);
const HEADERS: Duration = Duration::from_millis(500);
const GLANCE: Duration = Duration::from_millis(2);
const TICK: Timespec = Timespec {
    tv_sec: 0,
    tv_nsec: 50_000_000,
};
const REPORT_EVERY: Duration = Duration::from_millis(100);
const FINAL_ADDRESS: &str = "zestfiles-address: ";
const ARGUMENTS: [&str; 20] = [
    "--disable",
    "--silent",
    "--show-error",
    "--fail",
    "--location",
    "--globoff",
    "--max-redirs",
    "10",
    "--proto",
    "=http,https",
    "--proto-redir",
    "=http,https",
    "--connect-timeout",
    "30",
    "--dump-header",
    "/dev/stderr",
    "--write-out",
    "%{stderr}zestfiles-address: %{url_effective}\\n",
    "--config",
    "-",
];
const PAGES: [&str; 7] = ["asp", "aspx", "cgi", "do", "jsp", "php", "pl"];
const EXTENSIONS: [(&str, &str); 24] = [
    ("application/epub+zip", "epub"),
    ("application/gzip", "gz"),
    ("application/json", "json"),
    ("application/pdf", "pdf"),
    ("application/x-7z-compressed", "7z"),
    ("application/xhtml+xml", "xhtml"),
    ("application/zip", "zip"),
    ("audio/flac", "flac"),
    ("audio/mpeg", "mp3"),
    ("audio/ogg", "ogg"),
    ("image/avif", "avif"),
    ("image/bmp", "bmp"),
    ("image/gif", "gif"),
    ("image/jpeg", "jpg"),
    ("image/png", "png"),
    ("image/svg+xml", "svg"),
    ("image/tiff", "tiff"),
    ("image/webp", "webp"),
    ("text/css", "css"),
    ("text/csv", "csv"),
    ("text/html", "html"),
    ("text/plain", "txt"),
    ("video/mp4", "mp4"),
    ("video/webm", "webm"),
];

pub fn address(text: &str) -> Option<String> {
    let text = text.trim();
    let rest = ["http://", "https://"].iter().find_map(|scheme| {
        let start = text.get(..scheme.len())?;
        start
            .eq_ignore_ascii_case(scheme)
            .then(|| &text[scheme.len()..])
    })?;
    let named = rest
        .chars()
        .next()
        .is_some_and(|letter| !matches!(letter, '/' | '?' | '#' | '\\'));
    let usable = named && text.len() <= LONGEST_ADDRESS && !text.chars().any(char::is_control);
    usable.then(|| text.replace(' ', "%20"))
}

pub fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or(rest);
    authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host)
}

fn last_part(address: &str) -> Option<String> {
    let rest = address.split_once("://")?.1;
    let path = rest.split(['?', '#']).next()?;
    let (_, path) = path.split_once('/')?;
    let part = path.rsplit('/').find(|part| !part.is_empty())?;
    safe_name(&percent_decode_str(part).decode_utf8_lossy())
}

pub fn name(address: &str) -> String {
    last_part(address)
        .or_else(|| safe_name(host(address)))
        .unwrap_or_else(|| "Download".into())
}

fn is_hidden_mark(letter: char) -> bool {
    matches!(
        letter,
        '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'
    )
}

pub fn safe_name(text: &str) -> Option<String> {
    let plain: String = text
        .chars()
        .filter(|letter| !is_hidden_mark(*letter))
        .map(|letter| match letter {
            '/' | '\\' => '-',
            letter if letter.is_control() || letter.is_whitespace() => ' ',
            letter => letter,
        })
        .collect();
    let words: Vec<&str> = plain.split_whitespace().collect();
    let name = words.join(" ");
    let name = name
        .trim_start_matches(['.', '-', ' '])
        .trim_end_matches(['.', ' ']);
    let fitted = names::fit(OsStr::new(name), false, LONGEST_NAME);
    let name = fitted.to_string_lossy().into_owned();
    (!name.is_empty()).then_some(name)
}

fn sent_name(text: &str) -> Option<String> {
    safe_name(text.rsplit(['/', '\\']).next()?)
}

fn extension(name: &str) -> Option<&str> {
    let (stem, extension) = name.rsplit_once('.')?;
    let usual = !stem.is_empty()
        && (1..=10).contains(&extension.len())
        && extension.bytes().all(|byte| byte.is_ascii_alphanumeric())
        && extension.bytes().any(|byte| byte.is_ascii_alphabetic());
    usual.then_some(extension)
}

fn extension_for(mime: &str) -> Option<&'static str> {
    EXTENSIONS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(mime))
        .map(|(_, extension)| *extension)
}

fn with_extension(name: String, mime: &str) -> String {
    let Some(wanted) = extension_for(mime) else {
        return name;
    };
    let page = |found: &str| PAGES.iter().any(|page| page.eq_ignore_ascii_case(found));
    match extension(&name) {
        Some(found) if !page(found) => name,
        _ => format!("{name}.{wanted}"),
    }
}

pub fn picture_name(mime: &str, name: Option<&str>) -> String {
    let name = name
        .and_then(sent_name)
        .unwrap_or_else(|| "Dropped picture".into());
    with_extension(name, mime)
}

pub fn link_name(address: &str, title: Option<&str>) -> String {
    let name = title.and_then(safe_name).unwrap_or_else(|| name(address));
    format!("{name}.url")
}

pub fn link_contents(address: &str) -> Vec<u8> {
    format!("[InternetShortcut]\r\nURL={address}\r\n").into_bytes()
}

#[derive(Default)]
struct Answer {
    length: u64,
    mime: String,
    disposition: Option<String>,
    address: Option<String>,
    problem: Option<String>,
    complete: bool,
}

impl Answer {
    fn line(&mut self, line: &str) {
        self.complete |= line.is_empty();
        if let Some(address) = line.strip_prefix(FINAL_ADDRESS) {
            self.address = self::address(address);
        } else if line.starts_with("HTTP/") {
            *self = Self::default();
        } else if let Some(problem) = line.strip_prefix("curl: ") {
            let text = match problem.split_once(") ") {
                Some((code, text)) if code.starts_with('(') => text,
                _ => problem,
            };
            self.problem = Some(text.to_string());
        } else if let Some((key, value)) = line.split_once(':') {
            let value = value.trim();
            match key.to_ascii_lowercase().as_str() {
                "content-length" => self.length = value.parse().unwrap_or(0),
                "content-type" => {
                    self.mime = value.split(';').next().unwrap_or(value).trim().to_string();
                }
                "content-disposition" => self.disposition = Some(value.to_string()),
                _ => {}
            }
        }
    }

    fn name(&self, asked: &str) -> String {
        let last = self.address.as_deref().unwrap_or(asked);
        let named = |address: &str| last_part(address).filter(|name| extension(name).is_some());
        let found = self
            .disposition
            .as_deref()
            .and_then(disposition_name)
            .or_else(|| named(last))
            .or_else(|| named(asked))
            .or_else(|| last_part(last));
        match (found, extension_for(&self.mime)) {
            (Some(name), _) => with_extension(name, &self.mime),
            (None, Some(extension)) => format!("{}.{extension}", name(last)),
            (None, None) => name(last),
        }
    }
}

fn parameters(value: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut parts = vec![String::new()];
    let mut quoted = false;
    let mut letters = value.chars();
    while let Some(letter) = letters.next() {
        let part = parts.last_mut();
        match (letter, part) {
            ('"', _) => quoted = !quoted,
            ('\\', Some(part)) if quoted => part.extend(letters.next()),
            (';', _) if !quoted => parts.push(String::new()),
            (letter, Some(part)) => part.push(letter),
            (_, None) => {}
        }
    }
    for part in &parts {
        if let Some((key, value)) = part.split_once('=') {
            found.push((key.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    found
}

fn disposition_name(value: &str) -> Option<String> {
    let parameters = parameters(value);
    let get = |wanted: &str| {
        let (_, value) = parameters.iter().find(|(key, _)| key == wanted)?;
        Some(value.as_str())
    };
    let extended = get("filename*").and_then(|value| {
        let mut parts = value.splitn(3, '\'');
        let (charset, _, encoded) = (parts.next()?, parts.next()?, parts.next()?);
        let bytes: Vec<u8> = percent_decode_str(encoded).collect();
        let text = if charset.eq_ignore_ascii_case("iso-8859-1") {
            bytes.into_iter().map(char::from).collect()
        } else {
            String::from_utf8_lossy(&bytes).into_owned()
        };
        sent_name(&text)
    });
    extended.or_else(|| sent_name(get("filename")?))
}

struct Program {
    child: Child,
    group: Pid,
}

impl Program {
    fn start(curl: &Path, address: &str) -> Result<Self> {
        let mut child = Command::new(curl)
            .args(ARGUMENTS)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound => Error::MissingProgram(CURL.into()),
                _ => problem(error),
            })?;
        let quoted = address.replace('\\', "\\\\").replace('"', "\\\"");
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(format!("url = \"{quoted}\"\n").as_bytes());
        }
        let group = Pid::from_child(&child);
        Ok(Self { child, group })
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = kill_process_group(self.group, Signal::KILL);
            let _ = self.child.wait();
        }
    }
}

fn problem(error: impl ToString) -> Error {
    Error::Command {
        program: CURL.into(),
        message: error.to_string(),
    }
}

fn read_answer(output: impl Read, answer: &Mutex<Answer>) {
    let mut output = BufReader::new(output);
    let mut line = Vec::new();
    while matches!(output.read_until(b'\n', &mut line), Ok(count) if count > 0) {
        answer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .line(String::from_utf8_lossy(&line).trim_end());
        line.clear();
    }
    answer
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .complete = true;
}

pub struct Task<'a> {
    pub drives: &'a Drives,
    pub control: &'a Control,
    pub observer: &'a dyn Observer,
}

struct Receiver<'a> {
    task: &'a Task<'a>,
    label: &'a str,
    file: &'a Path,
    answer: &'a Mutex<Answer>,
    stalled: Duration,
}

impl Receiver<'_> {
    fn answer(&self) -> MutexGuard<'_, Answer> {
        self.answer.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn length(&self) -> u64 {
        self.answer().length
    }

    fn wait_for_headers(&self) {
        let since = Instant::now();
        while !self.answer().complete && since.elapsed() < HEADERS {
            thread::sleep(GLANCE);
        }
    }

    fn report(&self, done: u64) {
        self.task.observer.progress(&Progress {
            done_bytes: done,
            total_bytes: self.length(),
            current: self.label.to_string(),
            ..Progress::default()
        });
    }

    fn check(&self, length: u64, done: u64) -> Result<()> {
        let Task {
            drives,
            control,
            observer,
        } = self.task;
        let folder = self.file.parent().unwrap_or(Path::new("/"));
        ops::check_largest(drives, folder, self.file, length)?;
        ops::check_room(
            drives,
            folder,
            length.saturating_sub(done),
            control,
            *observer,
        )
    }

    fn receive(&self, mut from: ChildStdout, output: &mut File) -> Result<()> {
        let mut chunk = vec![0; CHUNK];
        let mut done = 0;
        let mut heard = Instant::now();
        let mut reported: Option<Instant> = None;
        let mut checked = 0;
        loop {
            if self.task.control.is_paused() {
                self.task.control.check()?;
                heard = Instant::now();
            }
            self.task.control.check()?;
            let ready = match poll(&mut [PollFd::new(&from, PollFlags::IN)], Some(&TICK)) {
                Ok(ready) => ready > 0,
                Err(rustix::io::Errno::INTR) => false,
                Err(error) => return Err(problem(io::Error::from(error))),
            };
            if !ready {
                if heard.elapsed() > self.stalled {
                    return Err(problem("The server sends nothing any more"));
                }
                continue;
            }
            if done == 0 {
                self.wait_for_headers();
            }
            let length = self.length();
            if length != checked {
                checked = length;
                self.check(length, done)?;
                heard = Instant::now();
            }
            match from.read(&mut chunk) {
                Ok(0) => break,
                Ok(count) => {
                    output
                        .write_all(&chunk[..count])
                        .map_err(|error| ops::explain(self.file, error))?;
                    done += count as u64;
                    heard = Instant::now();
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(problem(error)),
            }
            if reported.is_none_or(|at| at.elapsed() >= REPORT_EVERY) {
                reported = Some(Instant::now());
                self.report(done);
            }
        }
        self.report(done);
        Ok(())
    }
}

pub fn save(
    task: &Task<'_>,
    curl: &Path,
    address: &str,
    folder: &Path,
) -> Result<(PathBuf, Change)> {
    save_within(task, curl, address, folder, STALLED)
}

fn save_within(
    task: &Task<'_>,
    curl: &Path,
    address: &str,
    folder: &Path,
    stalled: Duration,
) -> Result<(PathBuf, Change)> {
    let address = self::address(address)
        .ok_or_else(|| Error::Invalid("Only http and https addresses can be saved".into()))?;
    let label = ops::allowed_name(task.drives, folder, &name(&address));
    ops::receive(folder, &label, |output, file| {
        let answer = Mutex::new(Answer::default());
        let mut program = Program::start(curl, &address)?;
        let (Some(data), Some(notes)) = (program.child.stdout.take(), program.child.stderr.take())
        else {
            return Err(problem("It could not be started"));
        };
        let status = thread::scope(|scope| {
            scope.spawn(|| read_answer(notes, &answer));
            let receiver = Receiver {
                task,
                label: &label,
                file,
                answer: &answer,
                stalled,
            };
            let received = receiver.receive(data, output);
            if received.is_err() {
                let _ = kill_process_group(program.group, Signal::KILL);
            }
            let status = program.child.wait();
            received.and(status.map_err(problem))
        })?;
        let answer = answer.into_inner().unwrap_or_else(PoisonError::into_inner);
        if !status.success() {
            return Err(problem(
                answer
                    .problem
                    .unwrap_or_else(|| format!("It stopped with {status}")),
            ));
        }
        Ok(ops::allowed_name(
            task.drives,
            folder,
            &answer.name(&address),
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::launcher::{self, Launcher};
    use crate::drives::Place;
    use crate::ops::{Answered, Conflict, Decision, OnFailure, Question, Reply};
    use std::cell::RefCell;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::{TempDir, tempdir};

    struct Desk {
        folder: TempDir,
    }

    struct Watcher<'a> {
        progress: &'a dyn Fn(&Progress),
        questions: RefCell<Vec<Question>>,
        reply: Reply,
    }

    impl<'a> Watcher<'a> {
        fn new(progress: &'a dyn Fn(&Progress)) -> Self {
            Self {
                progress,
                questions: RefCell::default(),
                reply: Reply::Cancel,
            }
        }
    }

    impl Observer for Watcher<'_> {
        fn progress(&self, progress: &Progress) {
            (self.progress)(progress);
        }

        fn conflict(&self, conflict: &Conflict) -> Decision {
            panic!("{conflict:?}")
        }

        fn failure(&self, path: &Path, error: &Error) -> OnFailure {
            panic!("{} {error}", path.display())
        }

        fn question(&self, question: &Question) -> Answered {
            self.questions.borrow_mut().push(question.clone());
            Answered {
                reply: self.reply.clone(),
                for_all: false,
            }
        }
    }

    fn mounted(kind: &'static str, free: u64) -> Drives {
        Drives::with(move |_| {
            Some(Place {
                file_system: kind.into(),
                usage: Some(crate::devices::Usage {
                    total: 1 << 40,
                    free,
                    available: free,
                }),
                ..Place::default()
            })
        })
    }

    impl Desk {
        fn new(script: &str) -> Self {
            let folder = tempdir().unwrap();
            fs::create_dir(folder.path().join("files")).unwrap();
            let written = Command::new("sh")
                .args([
                    "-c",
                    "printf '#!/bin/sh\n%s\n' \"$1\" > \"$0\" && chmod 755 \"$0\"",
                ])
                .arg(folder.path().join("curl"))
                .arg(format!("cd \"${{0%/*}}\"\n{script}"))
                .status();
            assert!(written.unwrap().success());
            Self { folder }
        }

        fn answering(headers: &str, body: &str) -> Self {
            Self::new(&format!(
                "cat > input; printf '%s|' \"$@\" > arguments\nprintf '{headers}' >&2\nprintf '{body}'"
            ))
        }

        fn files(&self) -> PathBuf {
            self.folder.path().join("files")
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.folder.path().join(name)).unwrap()
        }

        fn save(&self, address: &str) -> Result<String> {
            self.save_with(address, &Control::new(), &|_| {})
        }

        fn save_with(
            &self,
            address: &str,
            control: &Control,
            progress: &dyn Fn(&Progress),
        ) -> Result<String> {
            self.save_on(&Drives::none(), address, control, &Watcher::new(progress))
        }

        fn save_on(
            &self,
            drives: &Drives,
            address: &str,
            control: &Control,
            observer: &Watcher<'_>,
        ) -> Result<String> {
            let task = Task {
                drives,
                control,
                observer,
            };
            let curl = self.folder.path().join("curl");
            let (path, change) = save(&task, &curl, address, &self.files())?;
            assert_eq!(change, Change::Created(path.clone()));
            assert_eq!(path.parent(), Some(self.files().as_path()));
            Ok(path.file_name().unwrap().to_str().unwrap().to_string())
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(self.files())
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }
    }

    #[test]
    fn only_web_addresses_are_taken() {
        for text in [
            "file:///etc/passwd",
            "ftp://a.example/b",
            "javascript:alert(1)",
            "https://",
            "https:///etc/passwd",
            "https://?a",
            "http://a.example/\nurl = \"file:///etc/passwd\"",
            "--output",
            "",
            "\u{e9}",
        ] {
            assert_eq!(address(text), None, "{text}");
        }
        assert_eq!(address(&format!("https://a/{}", "b".repeat(20_000))), None);
        assert_eq!(
            address(" HTTPS://a.example/b c?d#e ").as_deref(),
            Some("HTTPS://a.example/b%20c?d#e")
        );
        assert_eq!(host("https://me:secret@a.example:80/b@c"), "a.example:80");
    }

    #[test]
    fn names_come_from_the_address() {
        for (from, expected) in [
            ("https://a.example/one/two.zip?x=/y.png#/z", "two.zip"),
            ("https://a.example/one/", "one"),
            ("https://a.example/a%20b%2Fc.txt", "a b-c.txt"),
            ("https://a.example/%2e%2e", "a.example"),
            ("https://a.example/%2ebashrc", "bashrc"),
            ("https://a.example/-rf", "rf"),
            ("https://a.example/%ff%0a.txt", "\u{fffd} .txt"),
            ("https://a.example", "a.example"),
            ("https://a.example?b", "a.example"),
        ] {
            assert_eq!(name(from), expected, "{from}");
        }
    }

    #[test]
    fn unsafe_names_are_changed() {
        for (from, expected) in [
            ("../../.config/autostart/x", Some("config-autostart-x")),
            ("photo\u{202e}gnp.exe", Some("photognp.exe")),
            (" a \t\r\n b. ", Some("a b")),
            ("a\0b", Some("a b")),
            ("...", None),
            ("", None),
            ("\u{e4}.txt", Some("\u{e4}.txt")),
        ] {
            assert_eq!(safe_name(from).as_deref(), expected, "{from:?}");
        }
        let long = safe_name(&format!("{}.jpeg", "\u{e4}".repeat(300))).unwrap();
        assert!(long.len() <= LONGEST_NAME && long.ends_with("\u{e4}.jpeg"));
    }

    #[test]
    fn names_come_from_the_disposition() {
        for (value, expected) in [
            ("attachment; filename=plain.txt", Some("plain.txt")),
            (
                "attachment; filename=\"a; b\\\"c\\\".txt\"; size=3",
                Some("a; b\"c\".txt"),
            ),
            (
                "attachment; filename=\"x.txt\"; filename*=UTF-8''%e2%82%ac%20rates.txt",
                Some("\u{20ac} rates.txt"),
            ),
            (
                "attachment; FileName*=ISO-8859-1'en'%A3.txt",
                Some("\u{a3}.txt"),
            ),
            (
                "attachment; filename=\"../../.ssh/authorized_keys\"",
                Some("authorized_keys"),
            ),
            (
                "attachment; filename=\"C:\\\\Users\\\\me\\\\a.txt\"",
                Some("a.txt"),
            ),
            (
                "attachment; filename*=UTF-8''%2e%2e%2f.profile",
                Some("profile"),
            ),
            ("inline", None),
            ("attachment; filename=\"\"", None),
        ] {
            assert_eq!(disposition_name(value).as_deref(), expected, "{value}");
        }
    }

    #[test]
    fn pictures_and_links_get_names() {
        assert_eq!(picture_name("image/png", None), "Dropped picture.png");
        assert_eq!(picture_name("image/x-new", None), "Dropped picture");
        assert_eq!(
            picture_name("application/octet-stream", Some("/tmp/a.webp")),
            "a.webp"
        );
        assert_eq!(
            picture_name("image/jpeg", Some("..")),
            "Dropped picture.jpg"
        );
        assert_eq!(
            link_name("https://a.example/b", Some("One / two: 1.5")),
            "One - two: 1.5.url"
        );
        assert_eq!(link_name("https://a.example/b", None), "b.url");
    }

    #[test]
    fn a_link_file_is_read_as_a_launcher() {
        let folder = tempdir().unwrap();
        for address in ["https://a.example/b?c=d&e=f", "HTTP://a.example/%F0%9F#x"] {
            let file = folder.path().join(link_name(address, Some("a: b")));
            fs::write(&file, link_contents(address)).unwrap();
            assert_eq!(
                launcher::read(&file).unwrap(),
                Launcher::Address(address.into())
            );
        }
    }

    #[test]
    fn a_file_is_saved_under_a_free_name() {
        let desk = Desk::answering(
            "HTTP/1.1 302 Found\\r\\nContent-Length: 9000\\r\\n\\r\\nHTTP/2 200\\r\\ncontent-length: 5\\r\\n\\r\\n",
            "hello",
        );
        let seen = RefCell::new(Vec::new());
        let progress = |progress: &Progress| seen.borrow_mut().push(progress.clone());
        let address = "https://a.example/b.txt?q=\"\\";
        let save = || desk.save_with(address, &Control::new(), &progress);
        assert_eq!(save().unwrap(), "b.txt");
        assert_eq!(save().unwrap(), "b (2).txt");
        assert_eq!(desk.names(), ["b (2).txt", "b.txt"]);
        let file = desk.files().join("b (2).txt");
        assert_eq!(fs::read_to_string(&file).unwrap(), "hello");
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o111, 0);
        let last = seen.borrow().last().cloned().unwrap();
        assert_eq!((last.done_bytes, last.total_bytes), (5, 5));
        assert_eq!(last.current, "b.txt");
        assert_eq!(
            desk.read("input"),
            "url = \"https://a.example/b.txt?q=\\\"\\\\\"\n"
        );
        let arguments = desk.read("arguments");
        assert!(arguments.starts_with("--disable|"), "{arguments}");
        for wanted in [
            "--proto|=http,https|",
            "--proto-redir|=http,https|",
            "--fail|",
            "--globoff|",
            "--max-redirs|10|",
        ] {
            assert!(arguments.contains(wanted), "{arguments}");
        }
        assert!(!arguments.contains("a.example"), "{arguments}");
    }

    #[test]
    fn the_answer_decides_the_name() {
        for (headers, address, expected) in [
            (
                "HTTP/2 200\\r\\nContent-Type: text/html; charset=utf-8\\r\\n",
                "https://a.example/article",
                "article.html",
            ),
            (
                "HTTP/2 200\\r\\nContent-Type: text/html\\r\\n",
                "https://a.example/",
                "a.example.html",
            ),
            (
                "HTTP/2 200\\r\\nContent-Type: image/jpeg\\r\\n",
                "https://a.example/show.php?id=3",
                "show.php.jpg",
            ),
            (
                "HTTP/2 200\\r\\nContent-Type: text/plain\\r\\n",
                "https://a.example/a.sh",
                "a.sh",
            ),
            (
                "HTTP/2 200\\r\\nContent-Disposition: attachment; filename=\"../.bashrc\"\\r\\n",
                "https://a.example/a.sh",
                "bashrc",
            ),
            (
                "HTTP/2 200\\r\\nzestfiles-address: https://b.example/file.iso?key=1\\n",
                "https://a.example/latest",
                "file.iso",
            ),
            (
                "HTTP/2 200\\r\\nzestfiles-address: https://b.example/8f3a\\n",
                "https://a.example/file.iso",
                "file.iso",
            ),
        ] {
            let desk = Desk::answering(&headers.replace('%', "%%"), "x");
            assert_eq!(desk.save(address).unwrap(), expected, "{headers}");
        }
    }

    #[test]
    fn a_failure_leaves_nothing_behind() {
        let desk =
            Desk::new("printf 'half'; echo 'curl: (22) It returned error: 404' >&2; exit 22");
        let error = desk.save("https://a.example/b").unwrap_err();
        assert_eq!(error.to_string(), "curl: It returned error: 404");
        assert!(desk.names().is_empty());
        fs::remove_file(desk.folder.path().join("curl")).unwrap();
        let error = desk.save("https://a.example/b").unwrap_err();
        assert!(matches!(error, Error::MissingProgram(_)), "{error}");
        let error = desk.save("ftp://a.example/b").unwrap_err();
        assert!(matches!(error, Error::Invalid(_)), "{error}");
        assert!(desk.names().is_empty());
    }

    #[test]
    fn cancelling_stops_the_program_and_removes_the_part() {
        let started = Instant::now();
        let desk = Desk::new("echo $$ > pid; printf 'half'; exec sleep 40");
        let control = Control::new();
        let cancel = |progress: &Progress| {
            assert_eq!(progress.done_bytes, 4);
            assert_eq!(desk.names().len(), 1);
            control.cancel();
        };
        let result = desk.save_with("https://a.example/b", &control, &cancel);
        assert!(matches!(result, Err(Error::Cancelled)));
        assert!(desk.names().is_empty());
        let pid = desk.read("pid");
        assert!(!Path::new("/proc").join(pid.trim()).exists());
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    #[test]
    fn a_silent_server_is_given_up() {
        let desk = Desk::new("printf 'half'; exec sleep 40");
        let task = Task {
            drives: &Drives::none(),
            control: &Control::new(),
            observer: &Watcher::new(&|_| {}),
        };
        let error = save_within(
            &task,
            &desk.folder.path().join("curl"),
            "https://a.example/b",
            &desk.files(),
            Duration::from_millis(100),
        )
        .unwrap_err();
        assert!(error.to_string().contains("nothing any more"), "{error}");
        assert!(desk.names().is_empty());
    }

    #[test]
    fn the_size_is_compared_with_the_drive() {
        let desk = Desk::answering("HTTP/2 200\\r\\ncontent-length: 5\\r\\n\\r\\n", "hello");
        let address = "https://a.example/b.txt";
        let quiet = |_: &Progress| {};
        let save = |drives: &Drives, observer: &Watcher<'_>| {
            desk.save_on(drives, address, &Control::new(), observer)
        };
        let full = mounted("ext4", 1);
        let mut observer = Watcher::new(&quiet);
        let result = save(&full, &observer);
        assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        assert!(desk.names().is_empty());
        let asked = observer.questions.borrow().clone();
        let [Question::Room { needed, free, .. }] = asked.as_slice() else {
            panic!("{asked:?}");
        };
        assert!((1..=5).contains(needed) && *free == 1, "{asked:?}");
        observer.reply = Reply::Proceed;
        assert_eq!(save(&full, &observer).unwrap(), "b.txt");
        let observer = Watcher::new(&quiet);
        assert_eq!(save(&mounted("ext4", 5), &observer).unwrap(), "b (2).txt");
        assert!(observer.questions.borrow().is_empty());
    }

    #[test]
    fn a_file_that_is_too_large_for_the_drive_is_refused() {
        let desk = Desk::answering(
            "HTTP/2 200\\r\\ncontent-length: 5000000000\\r\\n\\r\\n",
            "hello",
        );
        let observer = Watcher::new(&|_| {});
        let save = |kind| {
            let drives = mounted(kind, u64::MAX);
            desk.save_on(
                &drives,
                "https://a.example/b.iso",
                &Control::new(),
                &observer,
            )
        };
        assert_eq!(
            save("vfat").unwrap_err().to_string(),
            "b.iso is too large for FAT32, a file there can have 4 GiB at most"
        );
        assert!(desk.names().is_empty());
        assert_eq!(save("exfat").unwrap(), "b.iso");
    }

    #[test]
    fn names_fit_the_drive() {
        let headers =
            "HTTP/2 200\\r\\nContent-Disposition: attachment; filename=\"12:30 what?.txt\"\\r\\n";
        let desk = Desk::answering(headers, "x");
        let observer = Watcher::new(&|_| {});
        for (kind, expected) in [
            ("vfat", "12_30 what_.txt"),
            ("ntfs3", "12_30 what_ (2).txt"),
            ("ext4", "12:30 what?.txt"),
        ] {
            let drives = mounted(kind, u64::MAX);
            let name = desk.save_on(&drives, "https://a.example/a:b", &Control::new(), &observer);
            assert_eq!(name.unwrap(), expected);
        }
    }

    #[test]
    #[ignore = "runs the installed curl against a server on this computer"]
    fn the_installed_curl_saves_a_file() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let serve = thread::spawn(move || {
            let answers = [
                "HTTP/1.1 302 Found\r\nLocation: /real%20name\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: 4\r\nConnection: close\r\n\r\nabcd",
                "HTTP/1.1 404 Not Found\r\nContent-Length: 4\r\nConnection: close\r\n\r\noops",
                "HTTP/1.1 302 Found\r\nLocation: file:///etc/hostname\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                "HTTP/1.1 200 OK\r\nContent-Length: 400\r\nConnection: close\r\n\r\nabcd",
            ];
            for answer in answers {
                let (mut stream, _) = server.accept().unwrap();
                let mut request = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while request.read_line(&mut line).unwrap() > 2 {
                    line.clear();
                }
                stream.write_all(answer.as_bytes()).unwrap();
            }
        });
        let folder = tempdir().unwrap();
        let address = format!("http://127.0.0.1:{port}/start");
        let task = Task {
            drives: &Drives::none(),
            control: &Control::new(),
            observer: &Watcher::new(&|_| {}),
        };
        let curl = crate::process::find_program(CURL).unwrap();
        let save = || save(&task, &curl, &address, folder.path());
        let (path, _) = save().unwrap();
        assert_eq!(path, folder.path().join("real name.png"));
        assert_eq!(fs::read(&path).unwrap(), b"abcd");
        for expected in ["404", "file", "18|end|bytes|closed"] {
            let error = save().unwrap_err().to_string();
            println!("{error}");
            assert!(
                expected.split('|').any(|word| error.contains(word)),
                "{error}"
            );
        }
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        serve.join().unwrap();
    }

    #[test]
    fn whatever_a_server_sends_becomes_a_usable_name() {
        let samples = [
            "attachment; filename=\"a b.png\"; filename*=UTF-8''%e2%82%ac.png",
            "attachment; filename*=iso-8859-1'en'%A3.txt; filename=\\\"x",
            "https://user@host.example:80/a/b%20c.png?x=1#y",
            "HTTP/1.1 200 OK",
            "Content-Type: image/png; charset=x",
            "Content-Length: 12",
            "curl: (6) Could not resolve host",
            "../../.bashrc",
            "\u{202e}gnp.exe",
        ];
        crate::damage::damaged_text(&samples, 8000, |text| {
            let mut answer = Answer::default();
            answer.line("Content-Type: image/png");
            answer.line(&format!("Content-Disposition: {text}"));
            answer.line(text);
            let address = address(text).unwrap_or_else(|| "https://a.example/x".into());
            let named = [
                answer.name(&address),
                name(&address),
                picture_name("image/png", Some(text)),
                link_name(&address, Some(text)),
            ];
            for name in named {
                let plain = !name.is_empty()
                    && name.len() <= 255
                    && !name.starts_with(['.', '-', ' '])
                    && !name.contains(['/', '\\'])
                    && !name
                        .chars()
                        .any(|letter| letter.is_control() || is_hidden_mark(letter));
                assert!(plain, "{text:?} -> {name:?}");
            }
            let link = String::from_utf8(link_contents(&address)).unwrap();
            assert_eq!(link.lines().count(), 2, "{link:?}");
            host(text);
        });
    }
}
