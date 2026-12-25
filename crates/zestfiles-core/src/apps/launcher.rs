use super::desktop::{self, Desktop};
use super::{App, Apps, arguments, codes, takes_file, terminal};
use crate::actions::shell;
use crate::process::{find_program, spawn_detached};
use crate::{Error, IoContext, Kind, Result, mime};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const LARGEST: u64 = 256 * 1024;
const LARGEST_ICON: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub app: App,
    pub folder: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launcher {
    Program(Box<Program>),
    Address(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    pub name: Option<String>,
    pub icon: Option<String>,
}

pub fn is_launcher(name: &str) -> bool {
    let ending = name.rsplit_once('.').map(|(_, ending)| ending);
    ending.is_some_and(|ending| {
        ending.eq_ignore_ascii_case("desktop") || ending.eq_ignore_ascii_case("url")
    })
}

fn is_shortcut(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ending| ending.eq_ignore_ascii_case("url"))
}

fn text_of(path: &Path) -> Result<String> {
    let metadata = fs::metadata(path).at(path)?;
    if !metadata.is_file() || metadata.len() > LARGEST {
        return Err(not_valid(path));
    }
    let bytes = fs::read(path).at(path)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(text.trim_start_matches('\u{feff}').to_string())
}

fn not_valid(path: &Path) -> Error {
    Error::Invalid(format!(
        "{} is not a valid launcher",
        crate::entry::display_name(path)
    ))
}

fn value(text: &str, group: &str, key: &str) -> Option<String> {
    desktop::parse(text)
        .into_iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(group))?
        .1
        .into_iter()
        .rev()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(_, value)| value)
}

fn hides_text(letter: char) -> bool {
    letter.is_control()
        || matches!(
            letter,
            '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'
        )
}

pub fn web_address(text: &str) -> Option<String> {
    let text = text.trim();
    let (scheme, rest) = text.split_once("://")?;
    let web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let clean = !text
        .chars()
        .any(|letter| letter.is_whitespace() || hides_text(letter));
    (web && clean && !host.is_empty()).then(|| text.to_string())
}

fn program(path: &Path, text: &str) -> Option<Program> {
    let desktop = Desktop::parse(text)?;
    let starts = shell::split(&desktop.exec)?
        .first()
        .is_some_and(|program| !program.is_empty());
    if desktop.kind != "Application" || desktop.name.trim().is_empty() || !starts {
        return None;
    }
    Some(Program {
        folder: desktop.folder.filter(|folder| folder.is_absolute()),
        app: App {
            id: crate::entry::display_name(path),
            name: desktop.name.trim().to_string(),
            comment: desktop.comment,
            exec: desktop.exec,
            icon: desktop.icon,
            terminal: desktop.terminal,
            no_display: desktop.no_display,
            mimes: desktop.mimes,
            categories: desktop.categories,
            file: path.to_path_buf(),
        },
    })
}

pub fn read(path: &Path) -> Result<Launcher> {
    let text = text_of(path)?;
    let link = |group, key| match value(&text, group, key) {
        Some(address) => web_address(&address).map(Launcher::Address).ok_or_else(|| {
            Error::Invalid(format!(
                "{} points to {}. Only http and https addresses are opened",
                crate::entry::display_name(path),
                desktop::unescape(&address)
            ))
        }),
        None => Err(not_valid(path)),
    };
    if is_shortcut(path) {
        return link("InternetShortcut", "URL");
    }
    if value(&text, "Desktop Entry", "Type").as_deref() == Some("Link") {
        return link("Desktop Entry", "URL");
    }
    program(path, &text)
        .map(|program| Launcher::Program(Box::new(program)))
        .ok_or_else(|| not_valid(path))
}

fn fitting(name: &str) -> bool {
    let known = mime::for_name(name, Kind::File);
    let unknown = mime::for_name("", Kind::File);
    !name.contains('/') && !name.chars().any(hides_text) && known == unknown
}

fn icon_folders() -> Vec<PathBuf> {
    ["/usr", "/opt", "/var/lib", "/nix", "/snap"]
        .into_iter()
        .map(PathBuf::from)
        .chain([crate::places::data_dir()])
        .collect()
}

fn usable_icon(icon: &str, folders: &[PathBuf]) -> bool {
    if !icon.contains('/') {
        return true;
    }
    let path = Path::new(icon);
    let picture = path.extension().is_some_and(|ending| {
        ["png", "svg", "svgz"]
            .iter()
            .any(|known| ending.eq_ignore_ascii_case(known))
    });
    path.is_absolute()
        && picture
        && fs::canonicalize(path).is_ok_and(|path| {
            folders.iter().any(|folder| path.starts_with(folder))
                && fs::metadata(path).is_ok_and(|file| file.is_file() && file.len() <= LARGEST_ICON)
        })
}

pub fn shown(path: &Path) -> Option<Shown> {
    if is_shortcut(path) {
        return None;
    }
    let program = program(path, &text_of(path).ok()?)?;
    Some(Shown {
        name: Some(program.app.name).filter(|name| fitting(name)),
        icon: program
            .app
            .icon
            .filter(|icon| usable_icon(icon, &icon_folders())),
    })
}

impl Program {
    fn command_line(&self) -> Result<Vec<String>> {
        let app = App {
            terminal: false,
            ..self.app.clone()
        };
        let mut lines = super::command_lines(&app, &[], &[])?;
        lines.pop().ok_or_else(|| not_valid(&self.app.file))
    }

    pub fn command_text(&self) -> String {
        self.command_line().map_or_else(
            |error| error.to_string(),
            |words| {
                words
                    .iter()
                    .map(|word| quoted(word))
                    .collect::<Vec<_>>()
                    .join(" ")
            },
        )
    }

    pub fn run(&self, prefix: &[String]) -> Result<()> {
        let words = self.command_line()?;
        if self.app.terminal && prefix.is_empty() {
            return Err(terminal::no_terminal());
        }
        let before = if self.app.terminal { prefix } else { &[] };
        let mut words = before.iter().chain(&words);
        let program = words.next().ok_or_else(|| not_valid(&self.app.file))?;
        let mut command = Command::new(program);
        command.args(words);
        if let Some(folder) = self.folder.as_ref().filter(|folder| folder.is_dir()) {
            command.current_dir(folder);
        }
        spawn_detached(&mut command)
    }
}

fn quoted(word: &str) -> String {
    let safe = |letter: char| letter.is_alphanumeric() || "-_./:=@%+,".contains(letter);
    if !word.is_empty() && word.chars().all(safe) {
        word.to_string()
    } else {
        shell::quote(word.as_bytes())
    }
}

fn with_address(word: &str, address: &str) -> String {
    ["%u", "%U", "%f", "%F"]
        .iter()
        .filter_map(|code| word.split_once(code))
        .min_by_key(|(before, _)| before.len())
        .map_or_else(
            || word.to_string(),
            |(before, after)| format!("{before}{address}{}", with_address(after, address)),
        )
}

fn address_line(apps: &Apps, address: &str, prefix: &[String]) -> Option<Vec<OsString>> {
    let (scheme, _) = address.split_once("://")?;
    let handler = format!("x-scheme-handler/{}", scheme.to_lowercase());
    let app = apps.default_for(&handler)?;
    let mut line: Vec<OsString> = Vec::new();
    if app.terminal {
        if prefix.is_empty() {
            return None;
        }
        line.extend(prefix.iter().map(OsString::from));
    }
    let words = shell::split(&app.exec)?;
    let mut passed = false;
    for (index, word) in words.iter().enumerate() {
        if codes(word).iter().any(|code| takes_file(*code)) {
            if shell::takes_script(&words[..index]) {
                return None;
            }
            passed = true;
            line.push(with_address(word, address).into());
        } else {
            line.extend(arguments(app, &[(word.clone(), false)], &[]).ok()?);
        }
    }
    if !passed {
        line.push(address.into());
    }
    Some(line)
}

pub fn open_address(apps: &Apps, address: &str, prefix: &[String]) -> Result<()> {
    let address = web_address(address)
        .ok_or_else(|| Error::Invalid("Only http and https addresses are opened".into()))?;
    let line = address_line(apps, &address, prefix)
        .or_else(|| Some(vec![find_program("xdg-open")?.into(), address.into()]))
        .ok_or_else(|| {
            Error::Invalid("No program for web addresses and no xdg-open was found".into())
        })?;
    let Some((program, words)) = line.split_first() else {
        return Ok(());
    };
    spawn_detached(Command::new(program).args(words))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use tempfile::{TempDir, tempdir};

    fn written(folder: &TempDir, name: &str, text: &str) -> PathBuf {
        let path = folder.path().join(name);
        fs::write(&path, text).unwrap();
        path
    }

    fn application(keys: &str) -> String {
        format!("[Desktop Entry]\nType=Application\n{keys}")
    }

    fn program_in(folder: &TempDir, keys: &str) -> Program {
        match read(&written(folder, "a.desktop", &application(keys))).unwrap() {
            Launcher::Program(program) => *program,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn launchers_are_known_by_their_ending() {
        for name in ["a.desktop", "a.URL", "b c.url", ".x.Desktop"] {
            assert!(is_launcher(name), "{name}");
        }
        for name in ["desktop", "a.desktop.txt", "url", "a.urls", ""] {
            assert!(!is_launcher(name), "{name}");
        }
    }

    #[test]
    fn only_applications_show_their_name() {
        let folder = tempdir().unwrap();
        let shown = |text: &str| shown(&written(&folder, "a.desktop", text));
        let full = shown(&application("Name=Paint\nExec=paint %F\nIcon=brush\n")).unwrap();
        assert_eq!(full.name.as_deref(), Some("Paint"));
        assert_eq!(full.icon.as_deref(), Some("brush"));
        assert_eq!(shown(&application("Name=Paint\n")), None);
        assert_eq!(shown(&application("Exec=paint\n")), None);
        assert_eq!(shown(&application("Name=Paint\nExec=paint \"\n")), None);
        assert_eq!(shown("[Desktop Entry]\nName=Paint\nExec=paint\n"), None);
        assert_eq!(
            shown("[Desktop Entry]\nType=Link\nName=Page\nURL=http://a/\n"),
            None
        );
        assert_eq!(shown("not a launcher"), None);
        assert_eq!(shown(""), None);
        let large = application(&format!(
            "Name=Paint\nExec=paint\nComment={}\n",
            "x".repeat(300_000)
        ));
        assert_eq!(shown(&large), None);
    }

    #[test]
    fn icons_are_names_or_small_pictures_of_installed_programs() {
        let folder = tempdir().unwrap();
        let downloads = tempdir().unwrap();
        let folders = [folder.path().canonicalize().unwrap()];
        let usable = |icon: &str| usable_icon(icon, &folders);
        let picture = written(&folder, "a.png", "x");
        assert!(usable("brush") && usable(picture.to_str().unwrap()));
        let large = written(&folder, "large.png", &"x".repeat(2_000_000));
        let text = written(&folder, "a.txt", "x");
        let elsewhere = written(&downloads, "b.png", "x");
        let link = folder.path().join("link.png");
        std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
        for bad in [
            large.as_path(),
            &text,
            &elsewhere,
            &link,
            Path::new("/no.png"),
        ] {
            assert!(!usable(bad.to_str().unwrap()), "{}", bad.display());
        }
        assert!(!usable("a/b.png"));
        let shown_icon = |icon: &Path| {
            let keys = format!("Name=N\nExec=x\nIcon={}\n", icon.display());
            shown(&written(&folder, "a.desktop", &application(&keys)))
                .unwrap()
                .icon
        };
        assert_eq!(shown_icon(Path::new("brush")).as_deref(), Some("brush"));
        assert_eq!(shown_icon(&elsewhere), None);
    }

    #[test]
    fn a_name_that_looks_like_another_file_is_not_shown() {
        let folder = tempdir().unwrap();
        let name = |name: &str| {
            let text = application(&format!("Name={name}\nExec=x\nIcon=i\n"));
            shown(&written(&folder, "a.desktop", &text)).unwrap().name
        };
        for bad in [
            "Invoice.pdf",
            "photo.JPG",
            "../etc",
            "a\\nb",
            "gpj.\u{202e}exe",
            "a\u{200b}",
        ] {
            assert_eq!(name(bad), None, "{bad}");
        }
        for good in ["Paint", "Draw 2.0", "Café & more"] {
            assert_eq!(name(good).as_deref(), Some(good));
        }
    }

    #[test]
    fn the_whole_command_line_is_shown() {
        let folder = tempdir().unwrap();
        let program = program_in(
            &folder,
            "Name=N\nExec=env A=1 sh -c \"echo one; echo 'x'\" %F\nPath=/tmp\nTerminal=true\n",
        );
        assert_eq!(
            program.command_text(),
            "env A=1 sh -c 'echo one; echo '\\''x'\\'''"
        );
        assert_eq!(program.folder.as_deref(), Some(Path::new("/tmp")));
        assert!(program.app.terminal);
        assert!(program.run(&[]).is_err());
    }

    #[test]
    fn a_program_runs_as_it_was_shown() {
        let folder = tempdir().unwrap();
        let place = folder.path().display();
        let keys = format!("Name=N\nExec=mkdir made\nPath={place}\n");
        let program = program_in(&folder, &keys);
        fs::write(&program.app.file, "[Desktop Entry]\nExec=false\n").unwrap();
        program.run(&[]).unwrap();
        let started = Instant::now();
        while !folder.path().join("made").is_dir() {
            assert!(started.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn addresses_come_from_both_kinds_of_files() {
        let folder = tempdir().unwrap();
        let read = |name: &str, text: &str| read(&written(&folder, name, text));
        let page = Launcher::Address("https://example.org/a?b=c#d".into());
        let shortcut =
            "\u{feff}[InternetShortcut]\r\nURL=https://example.org/a?b=c#d\r\nIconIndex=0\r\n";
        assert_eq!(read("a.url", shortcut).unwrap(), page);
        assert_eq!(read("A.URL", shortcut).unwrap(), page);
        let link = "[Desktop Entry]\nType=Link\nName=Page\nURL=https://example.org/a?b=c#d\n";
        assert_eq!(read("a.desktop", link).unwrap(), page);
        for bad in ["file:///etc/fstab", "javascript:x", "smb://a/b", "http://"] {
            let text = format!("[InternetShortcut]\nURL={bad}\n");
            let error = read("b.url", &text).unwrap_err().to_string();
            assert!(error.contains("Only http and https"), "{error}");
        }
        assert!(read("c.url", "[InternetShortcut]\n").is_err());
        assert!(read("c.url", "").is_err());
        assert!(read("c.desktop", "[Desktop Entry]\nType=Link\n").is_err());
        assert!(super::read(folder.path()).is_err());
        assert!(super::read(&folder.path().join("missing.url")).is_err());
    }

    #[test]
    fn only_plain_web_addresses_are_accepted() {
        for good in ["http://a", " HTTPS://a.b:80/ü ", "https://[::1]/"] {
            assert_eq!(web_address(good).as_deref(), Some(good.trim()));
        }
        for bad in [
            "",
            "a",
            "http:/a",
            "https://a b",
            "https://a/\u{202e}x",
            "ftp://a",
            "-x http://a",
            "https:///a",
        ] {
            assert_eq!(web_address(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_browser_gets_the_address_as_it_is() {
        let folder = tempdir().unwrap();
        let root = folder.path().join("applications");
        fs::create_dir(&root).unwrap();
        let line = |exec: &str, more: &str| {
            let keys = format!(
                "Name=Web\nExec={exec}\nMimeType=x-scheme-handler/https;\nIcon=web\n{more}"
            );
            fs::write(root.join("web.desktop"), application(&keys)).unwrap();
            let apps = Apps::load(&[folder.path().into()], &[]);
            let prefix = ["term".to_string(), "-e".to_string()];
            let address = "https://a/?b=%20&c=%F0%u";
            address_line(&apps, address, &prefix).map(|line| {
                line.into_iter()
                    .map(|word| word.into_string().unwrap())
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(
            line("env X=1 sh --new %u", "").unwrap(),
            ["env", "X=1", "sh", "--new", "https://a/?b=%20&c=%F0%u"]
        );
        assert_eq!(
            line("sh --url=%U %i", "").unwrap(),
            ["sh", "--url=https://a/?b=%20&c=%F0%u", "--icon", "web"]
        );
        assert_eq!(
            line("sh", "Terminal=true\n").unwrap(),
            ["term", "-e", "sh", "https://a/?b=%20&c=%F0%u"]
        );
        assert_eq!(line("sh -c \"x %u\"", ""), None);
        let apps = Apps::load(&[folder.path().into()], &[]);
        assert_eq!(address_line(&apps, "http://a", &[]), None);
        assert!(open_address(&apps, "file:///x", &[]).is_err());
    }

    #[test]
    fn damaged_launchers_are_read_without_a_crash() {
        let folder = tempdir().unwrap();
        let samples = [
            "[Desktop Entry]\nType=Application\nName=A\nExec=env A=1 sh -c 'x %f' --i=%i %c %%\nPath=/tmp\n",
            "[Desktop Entry]\nType=Link\nURL=https://a.example/?a=%20\n",
            "[InternetShortcut]\r\nURL=HTTP://a.example\r\n",
        ];
        for name in ["a.desktop", "a.url"] {
            let path = folder.path().join(name);
            crate::damage::damaged_text(&samples, 2000, |text| {
                fs::write(&path, text).unwrap();
                shown(&path);
                match read(&path) {
                    Ok(Launcher::Program(program)) => {
                        assert!(!program.command_text().is_empty());
                    }
                    Ok(Launcher::Address(address)) => {
                        let start = address.to_lowercase();
                        assert!(start.starts_with("http://") || start.starts_with("https://"));
                        assert!(!address.contains(char::is_whitespace));
                    }
                    Err(_) => {}
                }
            });
        }
    }
}
