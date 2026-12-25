use crate::actions::shell;
use crate::process::find_program;
use crate::{Error, IoContext, Result};
use serde_json::Value;
use std::ffi::OsString;
use std::io::{Read, Seek};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::symlink;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub const PLACEHOLDER: &str = "{file}";
const MARK: char = '\u{e000}';

const PATIENCE: Duration = Duration::from_secs(20);
const MESSAGE_LIMIT: u64 = 4096;

pub fn set(configured: &str, file: &Path) -> Result<()> {
    set_with(configured, file, &|name| find_program(name), PATIENCE)
}

type Find<'a> = &'a dyn Fn(&str) -> Option<PathBuf>;

fn set_with(configured: &str, file: &Path, find: Find, patience: Duration) -> Result<()> {
    let file = std::path::absolute(file).at(file)?;
    std::fs::metadata(&file).at(&file)?;
    if !configured.trim().is_empty() {
        let mut command = own_command(configured, &file)?;
        return run(&mut command, patience).map(|_| ());
    }
    let mut failure = None;
    for (name, arguments) in [
        ("zesthue", &["set"][..]),
        ("swww", &["img"]),
        ("awww", &["img"]),
        ("hyprctl", &["hyprpaper", "wallpaper"]),
    ] {
        let Some(program) = find(name) else {
            continue;
        };
        let result = if name == "hyprctl" {
            hyprpaper(&program, arguments, &file, patience)
        } else {
            run(Command::new(program).args(arguments).arg(&file), patience).map(|_| ())
        };
        match result {
            Ok(()) => return Ok(()),
            Err(error) => {
                failure.get_or_insert(error);
            }
        }
    }
    Err(failure.unwrap_or_else(|| {
        Error::Invalid(
            "No program to set the wallpaper was found. Install zesthue, swww, awww or hyprpaper, or set wallpaper-command"
                .into(),
        )
    }))
}

fn own_command(configured: &str, file: &Path) -> Result<Command> {
    let words = shell::split(configured)
        .filter(|words| words.first().is_some_and(|word| !word.is_empty()))
        .ok_or_else(|| {
            Error::Invalid(format!(
                "The wallpaper command has an open quote: {configured}"
            ))
        })?;
    let mut command = Command::new(fill(words.first().map_or("", String::as_str), file));
    for (index, word) in words.iter().enumerate().skip(1) {
        if word.contains(PLACEHOLDER) && shell::takes_script(&words[..index]) {
            if shell::takes_other_quotes(&words[..index]) {
                return Err(unsafe_place());
            }
            command.arg(script(word, file)?);
        } else {
            command.arg(fill(word, file));
        }
    }
    if !words.iter().any(|word| word.contains(PLACEHOLDER)) {
        command.arg(file);
    }
    Ok(command)
}

fn script(word: &str, file: &Path) -> Result<String> {
    let template = word.replace(PLACEHOLDER, &format!("%{MARK}"));
    shell::expand(&template, &|code| match code {
        MARK => Some(vec![file.as_os_str().as_bytes().to_vec()]),
        '%' => Some(Vec::new()),
        _ => None,
    })
    .map_err(|_| unsafe_place())
}

fn unsafe_place() -> Error {
    Error::Invalid(format!(
        "The wallpaper command uses {PLACEHOLDER} in a place where file names are not safe"
    ))
}

fn fill(word: &str, file: &Path) -> OsString {
    let mut filled = OsString::new();
    for (index, part) in word.split(PLACEHOLDER).enumerate() {
        if index > 0 {
            filled.push(file);
        }
        filled.push(part);
    }
    filled
}

fn hyprpaper(program: &Path, arguments: &[&str], file: &Path, patience: Duration) -> Result<()> {
    let listed = run(Command::new(program).args(["monitors", "-j"]), patience)?;
    let monitors: Vec<String> = serde_json::from_str::<Value>(&listed)
        .ok()
        .and_then(|value| {
            let names = value.as_array()?.iter();
            Some(
                names
                    .filter_map(|monitor| Some(monitor.get("name")?.as_str()?.to_string()))
                    .collect(),
            )
        })
        .unwrap_or_default();
    if monitors.is_empty() {
        return Err(Error::Command {
            program: "hyprctl".into(),
            message: "lists no monitors".into(),
        });
    }
    let bytes = file.as_os_str().as_bytes();
    let plain = !bytes.contains(&b',') && *bytes == *bytes.trim_ascii();
    let folder = tempfile::tempdir().at(std::env::temp_dir())?;
    let shown = if plain {
        file.to_path_buf()
    } else {
        let link = folder.path().join("wallpaper");
        symlink(file, &link).at(&link)?;
        link
    };
    for monitor in monitors {
        let mut request = monitor.into_bytes();
        request.push(b',');
        request.extend(shown.as_os_str().as_bytes());
        request.extend(b",cover");
        run(
            Command::new(program)
                .args(arguments)
                .arg(OsString::from_vec(request)),
            patience,
        )?;
    }
    Ok(())
}

fn run(command: &mut Command, patience: Duration) -> Result<String> {
    let program = Path::new(command.get_program())
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let failed = |message: String| Error::Command {
        program: program.clone(),
        message,
    };
    let output = tempfile::tempfile().map_err(|error| failed(error.to_string()))?;
    let copy = |file: &std::fs::File| file.try_clone().map_err(|error| failed(error.to_string()));
    let mut child = command
        .stdin(Stdio::null())
        .stdout(copy(&output)?)
        .stderr(copy(&output)?)
        .process_group(0)
        .spawn()
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => Error::MissingProgram(program.clone()),
            _ => failed(error.to_string()),
        })?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() >= patience => {
                thread::spawn(move || child.wait());
                return Ok(String::new());
            }
            Ok(None) => thread::sleep(Duration::from_millis(10)),
            Err(error) => return Err(failed(error.to_string())),
        }
    };
    let mut output = output;
    let mut bytes = Vec::new();
    let limit = if status.success() {
        u64::MAX
    } else {
        MESSAGE_LIMIT
    };
    let _ = output.rewind();
    let _ = output.take(limit).read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes).trim().to_string();
    if status.success() {
        return Ok(text);
    }
    Err(failed(if text.is_empty() {
        match status.code() {
            Some(code) => format!("stopped with code {code}"),
            None => "was killed".into(),
        }
    } else {
        text.lines().last().unwrap_or_default().to_string()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::fs;
    use tempfile::{TempDir, tempdir};

    const LONG: Duration = Duration::from_secs(20);

    struct Desk {
        folder: TempDir,
    }

    impl Desk {
        fn new() -> Self {
            Self {
                folder: tempdir().unwrap(),
            }
        }

        fn program(&self, name: &str, script: &str) {
            let log = self.folder.path().join("log");
            let written = Command::new("sh")
                .args([
                    "-c",
                    "printf '#!/bin/sh\n%s\n' \"$1\" > \"$0\" && chmod 755 \"$0\"",
                ])
                .arg(self.folder.path().join(name))
                .arg(format!(
                    "printf '%s|' '{name}' \"$@\" >> '{0}'; echo >> '{0}'\n{script}",
                    log.display()
                ))
                .status();
            assert!(written.unwrap().success());
        }

        fn picture(&self, name: impl AsRef<OsStr>) -> PathBuf {
            let path = self.folder.path().join(name.as_ref());
            fs::write(&path, "").unwrap();
            path
        }

        fn set(&self, configured: &str, file: &Path) -> Result<()> {
            let find = |name: &str| {
                let path = self.folder.path().join(name);
                path.exists().then_some(path)
            };
            set_with(configured, file, &find, LONG)
        }

        fn calls(&self) -> Vec<u8> {
            fs::read(self.folder.path().join("log")).unwrap_or_default()
        }
    }

    fn joined(parts: &[&OsStr]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for part in parts {
            bytes.extend(part.as_bytes());
            bytes.push(b'|');
        }
        bytes.push(b'\n');
        bytes
    }

    #[test]
    fn the_first_program_that_works_is_used() {
        let desk = Desk::new();
        let file = desk.picture("a b.png");
        let missing = desk.set("", &file).unwrap_err().to_string();
        assert!(missing.contains("wallpaper-command"), "{missing}");
        desk.program("awww", "exit 0");
        desk.set("", &file).unwrap();
        desk.program("swww", "echo no daemon >&2; exit 1");
        desk.set("", &file).unwrap();
        desk.program("zesthue", "exit 0");
        desk.set("", &file).unwrap();
        let call = |name: &str, command: &str| {
            joined(&[name.as_ref(), command.as_ref(), file.as_os_str()])
        };
        assert_eq!(
            desk.calls(),
            [
                call("awww", "img"),
                call("swww", "img"),
                call("awww", "img"),
                call("zesthue", "set")
            ]
            .concat()
        );
    }

    #[test]
    fn hyprpaper_is_told_about_every_monitor() {
        let desk = Desk::new();
        desk.program(
            "hyprctl",
            "test \"$1\" = monitors && echo '[{\"name\": \"DP-1\"}, {\"name\": \"eDP-1\"}]'\nexit 0",
        );
        let file = desk.picture("sky.png");
        desk.set("", &file).unwrap();
        let expected = |monitor: &str| {
            format!(
                "hyprctl|hyprpaper|wallpaper|{monitor},{},cover|\n",
                file.display()
            )
        };
        assert_eq!(
            String::from_utf8(desk.calls()).unwrap(),
            format!(
                "hyprctl|monitors|-j|\n{}{}",
                expected("DP-1"),
                expected("eDP-1")
            )
        );
    }

    #[test]
    fn hyprpaper_gets_names_with_commas_through_a_link() {
        let desk = Desk::new();
        let seen = desk.folder.path().join("seen");
        desk.program(
            "hyprctl",
            &format!(
                "test \"$1\" = monitors && echo '[{{\"name\": \"DP-1\"}}]' && exit 0\n\
                 path=${{3#*,}}\nreadlink \"${{path%,*}}\" > '{}'",
                seen.display()
            ),
        );
        let file = desk.picture("sea, sky.png");
        desk.set("", &file).unwrap();
        assert_eq!(
            fs::read_to_string(seen).unwrap().trim_end(),
            file.to_str().unwrap()
        );
    }

    #[test]
    fn an_own_command_gets_the_file() {
        let desk = Desk::new();
        desk.program("zesthue", "exit 0");
        desk.program("own", "exit 0");
        let own = desk.folder.path().join("own");
        let own = own.display();
        let file = desk.picture(OsStr::from_bytes(b"$(x) \"q\" \xff.png"));
        desk.set(
            &format!("{own} --fill 'path={{file}}' {{file}} last"),
            &file,
        )
        .unwrap();
        desk.set(&format!("{own} --fill"), &file).unwrap();
        let mut path = OsString::from("path=");
        path.push(&file);
        assert_eq!(
            desk.calls(),
            [
                joined(&[
                    "own".as_ref(),
                    "--fill".as_ref(),
                    &path,
                    file.as_os_str(),
                    "last".as_ref()
                ]),
                joined(&["own".as_ref(), "--fill".as_ref(), file.as_os_str()]),
            ]
            .concat()
        );
    }

    #[test]
    fn failures_are_reported() {
        let desk = Desk::new();
        let file = desk.picture("sky.png");
        desk.program("own", "echo first; echo not a picture >&2; exit 3");
        let own = desk.folder.path().join("own");
        let error = desk.set(own.to_str().unwrap(), &file).unwrap_err();
        assert_eq!(error.to_string(), "own: not a picture");
        let error = desk.set("no-such-program {file}", &file).unwrap_err();
        assert_eq!(error.to_string(), "no-such-program is not installed");
        assert!(desk.set("own 'open", &file).is_err());
        let gone = desk.folder.path().join("gone.png");
        assert!(desk.set(own.to_str().unwrap(), &gone).is_err());
    }

    #[test]
    fn a_program_that_keeps_running_is_left_alone() {
        let desk = Desk::new();
        let file = desk.picture("sky.png");
        let started = Instant::now();
        let find = |_: &str| None;
        set_with(
            "sh -c 'sleep 3' {file}",
            &file,
            &find,
            Duration::from_millis(50),
        )
        .unwrap();
        assert!(started.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn a_name_in_a_shell_command_is_not_run() {
        let desk = Desk::new();
        desk.program("show", "exit 0");
        let marker = desk.folder.path().join("pwned");
        let show = desk.folder.path().join("show");
        for name in ["a'; touch pwned; '.png", "$(touch pwned).png", "a \" b.png"] {
            let file = desk.picture(name);
            for script in [
                format!(
                    "sh -c \"cd {}; {} {{file}} 100%% a%%b\"",
                    desk.folder.path().display(),
                    show.display()
                ),
                format!(
                    "sh -c 'cd {}; {} \"{{file}}\" 100%% a%%b'",
                    desk.folder.path().display(),
                    show.display()
                ),
                format!(
                    "sh -c 'cd {}; x=a%%b; {} \"$1\" 100%% $x' name {{file}}",
                    desk.folder.path().display(),
                    show.display()
                ),
            ] {
                desk.set(&script, &file).unwrap();
                let calls = desk.calls();
                let expected = joined(&[
                    "show".as_ref(),
                    file.as_os_str(),
                    "100%%".as_ref(),
                    "a%%b".as_ref(),
                ]);
                assert!(
                    calls.ends_with(&expected),
                    "{script}: {}",
                    String::from_utf8_lossy(&calls)
                );
                assert!(!marker.exists(), "{script}");
            }
        }
        for command in ["sh -c 'show $(({file}))'", "fish -c 'show {file}'"] {
            let error = desk.set(command, &desk.picture("x.png")).unwrap_err();
            assert_eq!(
                error.to_string(),
                "The wallpaper command uses {file} in a place where file names are not safe",
                "{command}"
            );
        }
    }
}
