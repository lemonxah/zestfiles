use crate::actions::shell;
use crate::process::{find_program, spawn_detached};
use crate::{Error, IoContext, Result, mime};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::io::Read;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use walkdir::WalkDir;

mod associations;
mod desktop;
pub(crate) mod paths;
pub(crate) mod terminal;

use associations::{Associations, ids};
use desktop::Desktop;
use paths::{Environment, absolute, require_folder, uri};

const LONGEST_LIST: usize = 1_000_000;
const LONGEST_SCRIPT: usize = 60_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub comment: String,
    pub exec: String,
    pub icon: Option<String>,
    pub terminal: bool,
    pub no_display: bool,
    pub mimes: Vec<String>,
    pub categories: Vec<String>,
    pub file: PathBuf,
}

#[derive(Clone, Debug, Default)]
pub struct Apps {
    pub all: Vec<App>,
    pub defaults: Vec<(String, Vec<String>)>,
    pub added: Vec<(String, Vec<String>)>,
    pub removed: Vec<(String, Vec<String>)>,
}

impl Apps {
    pub fn system() -> Self {
        let environment = Environment::current();
        Self::load_for(
            &environment.data_folders(),
            &environment.mimeapps(),
            &environment.desktops(),
        )
    }

    pub fn load(data_dirs: &[PathBuf], mimeapps: &[PathBuf]) -> Self {
        Self::load_for(data_dirs, mimeapps, &[])
    }

    pub fn load_for(data_dirs: &[PathBuf], mimeapps: &[PathBuf], desktops: &[String]) -> Self {
        let associations = Associations::read(mimeapps);
        Self {
            all: read_apps(data_dirs, desktops),
            defaults: associations.defaults,
            added: associations.added,
            removed: associations.removed,
        }
    }

    pub fn get(&self, id: &str) -> Option<&App> {
        self.all.iter().find(|app| app.id == id)
    }

    pub fn default_for(&self, mime: &str) -> Option<&App> {
        let levels = levels(mime);
        let chosen = |names: &Vec<String>| {
            names
                .iter()
                .flat_map(|name| ids(&self.defaults, name))
                .find_map(|id| self.get(id))
        };
        let mut blocked = HashSet::new();
        let supported: Vec<Option<&App>> = levels
            .iter()
            .map(|names| self.supporting(names, &mut blocked).into_iter().next())
            .collect();
        let own = levels
            .first()
            .and_then(chosen)
            .or_else(|| supported.first().copied().flatten());
        own.or_else(|| levels.iter().skip(1).find_map(chosen))
            .or_else(|| supported.into_iter().flatten().next())
    }

    pub fn for_mime(&self, mime: &str) -> Vec<&App> {
        let mut found: Vec<&App> = self.default_for(mime).into_iter().collect();
        let mut blocked = HashSet::new();
        for names in levels(mime) {
            for app in self.supporting(&names, &mut blocked) {
                if !found.iter().any(|known| known.id == app.id) {
                    found.push(app);
                }
            }
        }
        found
    }

    fn supporting<'a>(&'a self, names: &[String], blocked: &mut HashSet<&'a str>) -> Vec<&'a App> {
        for name in names {
            blocked.extend(ids(&self.removed, name).iter().map(String::as_str));
        }
        let added = names
            .iter()
            .flat_map(|name| ids(&self.added, name))
            .filter_map(|id| self.get(id));
        let mut declared: Vec<&App> = self
            .all
            .iter()
            .filter(|app| app.mimes.iter().any(|mime| names.contains(mime)))
            .collect();
        let purpose = names.first().and_then(|name| purpose(name));
        declared.sort_by_key(|app| {
            let fits =
                purpose.is_some_and(|purpose| app.categories.iter().any(|own| own == purpose));
            (app.no_display, !fits, app.terminal)
        });
        let mut found: Vec<&App> = Vec::new();
        for app in added.chain(declared) {
            if !blocked.contains(app.id.as_str()) && !found.iter().any(|known| known.id == app.id) {
                found.push(app);
            }
        }
        found
    }

    pub fn visible(&self) -> Vec<&App> {
        let mut apps: Vec<&App> = self.all.iter().filter(|app| !app.no_display).collect();
        apps.sort_by_cached_key(|app| (app.name.to_lowercase(), app.id.clone()));
        apps
    }
}

fn purpose(mime: &str) -> Option<&'static str> {
    match mime.split_once('/')? {
        ("text", "html") => Some("WebBrowser"),
        ("text", _) => Some("TextEditor"),
        ("image", _) | ("application", "pdf") => Some("Viewer"),
        ("audio" | "video", _) => Some("Player"),
        ("inode", "directory") => Some("FileManager"),
        _ => None,
    }
}

fn levels(mime: &str) -> Vec<Vec<String>> {
    let database = mime::database();
    let own = database.names(mime);
    let ancestors = database.ancestors(mime);
    let ancestors = ancestors.iter().map(|ancestor| database.names(ancestor));
    [own].into_iter().chain(ancestors).collect()
}

fn read_apps(data_dirs: &[PathBuf], desktops: &[String]) -> Vec<App> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut programs: HashMap<String, bool> = HashMap::new();
    let mut can_run = |program: &str| {
        *programs
            .entry(program.to_string())
            .or_insert_with(|| find_program(program).is_some())
    };
    let mut apps = Vec::new();
    for data in data_dirs {
        let root = data.join("applications");
        let files = WalkDir::new(&root)
            .follow_links(true)
            .sort_by_file_name()
            .into_iter()
            .flatten()
            .filter(|item| item.file_type().is_file());
        for file in files {
            let path = file.path();
            let Some(id) = id_of(&root, path) else {
                continue;
            };
            if seen.contains(&id) {
                continue;
            }
            let Some(desktop) = Desktop::read(path) else {
                continue;
            };
            seen.insert(id.clone());
            let kind_fits = desktop.kind.is_empty() || desktop.kind == "Application";
            if desktop.hidden || !kind_fits {
                continue;
            }
            let program = shell::split(&desktop.exec).and_then(|words| words.into_iter().next());
            let Some(program) = program else {
                continue;
            };
            if desktop
                .try_exec
                .as_deref()
                .is_some_and(|name| !can_run(name))
                || !can_run(&program)
            {
                continue;
            }
            let no_display = desktop.no_display || !desktop.shown_in(desktops);
            apps.push(App {
                name: if desktop.name.trim().is_empty() {
                    id.trim_end_matches(".desktop").to_string()
                } else {
                    desktop.name
                },
                id,
                comment: desktop.comment,
                exec: desktop.exec,
                icon: desktop.icon,
                terminal: desktop.terminal,
                no_display,
                mimes: desktop.mimes,
                categories: desktop.categories,
                file: path.to_path_buf(),
            });
        }
    }
    apps
}

fn id_of(root: &Path, path: &Path) -> Option<String> {
    let id = path.strip_prefix(root).ok()?.to_str()?.replace('/', "-");
    id.ends_with(".desktop").then_some(id)
}

pub fn set_default(mimeapps: &Path, mime: &str, id: &str) -> Result<()> {
    associations::set_default(mimeapps, mime, id)
}

pub fn user_mimeapps() -> PathBuf {
    Environment::current().config_home().join("mimeapps.list")
}

pub fn command_lines(
    app: &App,
    files: &[PathBuf],
    terminal: &[String],
) -> Result<Vec<Vec<String>>> {
    command_args(app, files, terminal)?
        .into_iter()
        .map(|argv| {
            argv.into_iter()
                .map(|word| {
                    word.into_string().map_err(|word| {
                        Error::Invalid(format!(
                            "{} has a name that is not valid text",
                            word.to_string_lossy()
                        ))
                    })
                })
                .collect()
        })
        .collect()
}

pub fn command_args(
    app: &App,
    files: &[PathBuf],
    terminal: &[String],
) -> Result<Vec<Vec<OsString>>> {
    let words = shell::split(&app.exec)
        .filter(|words| words.first().is_some_and(|word| !word.is_empty()))
        .ok_or_else(|| Error::Invalid(format!("The start command of {} is not valid", app.name)))?;
    if app.terminal && terminal.is_empty() {
        return Err(terminal::no_terminal());
    }
    let words: Vec<(String, bool)> = words
        .iter()
        .enumerate()
        .map(|(index, word)| (word.clone(), shell::takes_script(&words[..index])))
        .collect();
    let files: Vec<PathBuf> = files.iter().map(|file| absolute(file)).collect();
    batches(&words, &files)
        .into_iter()
        .map(|batch| {
            let mut argv: Vec<OsString> = if app.terminal {
                terminal.iter().map(OsString::from).collect()
            } else {
                Vec::new()
            };
            argv.extend(arguments(app, &words, batch)?);
            Ok(argv)
        })
        .collect()
}

fn codes(word: &str) -> Vec<char> {
    let mut codes = Vec::new();
    let mut letters = word.chars();
    while let Some(letter) = letters.next() {
        if letter == '%' {
            codes.extend(letters.next());
        }
    }
    codes
}

fn takes_file(code: char) -> bool {
    matches!(code, 'f' | 'F' | 'u' | 'U')
}

fn batches<'a>(words: &[(String, bool)], files: &'a [PathBuf]) -> Vec<&'a [PathBuf]> {
    if files.is_empty() {
        return vec![files];
    }
    let in_script = words
        .iter()
        .any(|(word, script)| *script && codes(word).iter().any(|code| "FU".contains(*code)));
    let alone = words.iter().any(|(word, _)| word == "%F" || word == "%U");
    let limit = match (in_script, alone) {
        (true, _) => LONGEST_SCRIPT,
        (false, true) => LONGEST_LIST,
        (false, false) => return files.chunks(1).collect(),
    };
    let mut batches = Vec::new();
    let mut start = 0;
    let mut size = 0;
    for (index, file) in files.iter().enumerate() {
        let length = file.as_os_str().len() * 3 + 16;
        if size + length > limit && index > start {
            batches.push(&files[start..index]);
            start = index;
            size = 0;
        }
        size += length;
    }
    batches.push(&files[start..]);
    batches
}

fn arguments(app: &App, words: &[(String, bool)], files: &[PathBuf]) -> Result<Vec<OsString>> {
    let mut argv: Vec<OsString> = Vec::new();
    let mut passed = false;
    for (word, script) in words {
        let used = codes(word);
        let has_file = used.iter().any(|code| takes_file(*code));
        passed |= has_file;
        if *script && !used.is_empty() {
            argv.push(script_argument(app, word, files)?.into());
            continue;
        }
        match word.as_str() {
            "%F" => argv.extend(files.iter().map(OsString::from)),
            "%U" => argv.extend(files.iter().map(|file| uri(file).into())),
            "%i" => {
                if let Some(icon) = &app.icon {
                    argv.extend(["--icon".into(), icon.into()]);
                }
            }
            _ if has_file && files.is_empty() => {}
            _ => {
                let value = fill(app, word, files);
                if used.is_empty() || !value.is_empty() {
                    argv.push(value);
                }
            }
        }
    }
    if !passed {
        argv.extend(files.iter().map(OsString::from));
    }
    Ok(argv)
}

fn fill(app: &App, word: &str, files: &[PathBuf]) -> OsString {
    let mut value: Vec<u8> = Vec::new();
    let mut letters = word.chars();
    let push = |value: &mut Vec<u8>, letter: char| {
        value.extend(letter.encode_utf8(&mut [0; 4]).bytes());
    };
    while let Some(letter) = letters.next() {
        if letter != '%' {
            push(&mut value, letter);
            continue;
        }
        match letters.next() {
            Some('f' | 'F') => value.extend(
                files
                    .first()
                    .map_or(&b""[..], |file| file.as_os_str().as_bytes()),
            ),
            Some('u' | 'U') => value.extend(
                files
                    .first()
                    .map(|file| uri(file))
                    .iter()
                    .flat_map(|uri| uri.bytes()),
            ),
            Some('i') => value.extend(app.icon.as_deref().unwrap_or_default().bytes()),
            Some('c') => value.extend(app.name.bytes()),
            Some('k') => value.extend(app.file.as_os_str().as_bytes()),
            Some('%') | None => value.push(b'%'),
            Some('d' | 'D' | 'n' | 'N' | 'v' | 'm') => {}
            Some(other) => {
                value.push(b'%');
                push(&mut value, other);
            }
        }
    }
    OsString::from_vec(value)
}

fn script_argument(app: &App, word: &str, files: &[PathBuf]) -> Result<String> {
    let path = |file: &PathBuf| file.as_os_str().as_bytes().to_vec();
    let address = |file: &PathBuf| uri(file).into_bytes();
    shell::expand(word, &|code| match code {
        'f' => Some(files.iter().take(1).map(path).collect()),
        'F' => Some(files.iter().map(path).collect()),
        'u' => Some(files.iter().take(1).map(address).collect()),
        'U' => Some(files.iter().map(address).collect()),
        'c' => Some(vec![app.name.clone().into_bytes()]),
        'k' => Some(vec![path(&app.file)]),
        'i' => Some(match &app.icon {
            Some(icon) => vec![b"--icon".to_vec(), icon.clone().into_bytes()],
            None => Vec::new(),
        }),
        'd' | 'D' | 'n' | 'N' | 'v' | 'm' => Some(Vec::new()),
        _ => None,
    })
}

pub fn address_args(app: &App, address: &str, terminal: &[String]) -> Result<Vec<OsString>> {
    let words = shell::split(&app.exec)
        .filter(|words| words.first().is_some_and(|word| !word.is_empty()))
        .ok_or_else(|| Error::Invalid(format!("The start command of {} is not valid", app.name)))?;
    let mut argv: Vec<OsString> = Vec::new();
    if app.terminal {
        if terminal.is_empty() {
            return Err(terminal::no_terminal());
        }
        argv.extend(terminal.iter().map(OsString::from));
    }
    let mut passed = false;
    for (index, word) in words.iter().enumerate() {
        let script = shell::takes_script(&words[..index]);
        let place = ["%u", "%U", "%f", "%F"]
            .iter()
            .find_map(|code| word.split_once(code));
        match place {
            Some(_) if script => {
                return Err(Error::Invalid(format!(
                    "{} cannot open an address",
                    app.name
                )));
            }
            Some((before, after)) => {
                argv.push(format!("{before}{address}{after}").into());
                passed = true;
            }
            None => argv.extend(arguments(app, &[(word.clone(), script)], &[])?),
        }
    }
    if !passed {
        argv.push(address.into());
    }
    Ok(argv)
}

pub fn launch_address(app: &App, address: &str, terminal: &[String]) -> Result<()> {
    start(app, vec![address_args(app, address, terminal)?])
}

pub fn launch(app: &App, files: &[PathBuf], terminal: &[String]) -> Result<()> {
    start(app, command_args(app, files, terminal)?)
}

fn start(app: &App, commands: Vec<Vec<OsString>>) -> Result<()> {
    let folder = working_folder(app);
    for argv in commands {
        let Some((program, arguments)) = argv.split_first() else {
            continue;
        };
        let mut command = Command::new(program);
        command.args(arguments);
        if let Some(folder) = &folder {
            command.current_dir(folder);
        }
        spawn_detached(&mut command)?;
    }
    Ok(())
}

fn working_folder(app: &App) -> Option<PathBuf> {
    Desktop::read(&app.file)?
        .folder
        .filter(|folder| folder.is_absolute() && folder.is_dir())
}

pub fn detect_terminal(configured: &str) -> Vec<String> {
    let variable = std::env::var("TERMINAL").ok();
    terminal::detect(configured, variable.as_deref(), |program| {
        find_program(program).is_some()
    })
}

pub fn open_terminal(folder: &Path, configured: &str) -> Result<()> {
    let folder = absolute(folder);
    require_folder(&folder)?;
    let prefix = detect_terminal(configured);
    let argv = terminal::window(&prefix, &folder);
    let Some((program, arguments)) = argv.split_first() else {
        return Err(terminal::no_terminal());
    };
    spawn_detached(
        Command::new(program)
            .args(arguments)
            .current_dir(&folder)
            .env("PWD", &folder),
    )
}

pub fn run_executable(path: &Path) -> Result<()> {
    let path = absolute(path);
    let metadata = std::fs::metadata(&path).at(&path)?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return Err(Error::Invalid(format!(
            "{} is not a program that can be run",
            path.display()
        )));
    }
    let mut start = [0; 256];
    let length = std::fs::File::open(&path)
        .and_then(|mut file| file.read(&mut start))
        .unwrap_or(0);
    let start = &start[..length];
    let mut command = if length > 0 && !start.starts_with(b"#!") && mime::is_text(start) {
        let mut command = Command::new("sh");
        command.arg(&path);
        command
    } else {
        Command::new(&path)
    };
    if let Some(folder) = path.parent() {
        command.current_dir(folder).env("PWD", folder);
    }
    spawn_detached(&mut command)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::fs;
    use std::time::{Duration, Instant};
    use tempfile::{TempDir, tempdir};

    fn app(exec: &str) -> App {
        App {
            id: "test.desktop".into(),
            name: "Test App".into(),
            comment: String::new(),
            exec: exec.into(),
            icon: Some("test-icon".into()),
            terminal: false,
            no_display: false,
            mimes: Vec::new(),
            categories: Vec::new(),
            file: "/usr/share/applications/test.desktop".into(),
        }
    }

    fn named(id: &str, mimes: &[&str]) -> App {
        App {
            id: format!("{id}.desktop"),
            name: id.into(),
            mimes: strings(mimes),
            ..app("true %f")
        }
    }

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(|text| text.to_string()).collect()
    }

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    fn table(list: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
        list.iter()
            .map(|(mime, ids)| {
                let ids = ids.iter().map(|id| format!("{id}.desktop")).collect();
                (mime.to_string(), ids)
            })
            .collect()
    }

    fn lines(exec: &str, files: &[&str]) -> Vec<Vec<String>> {
        command_lines(&app(exec), &paths(files), &[]).unwrap()
    }

    fn write(root: &TempDir, name: &str, keys: &str) -> PathBuf {
        let path = root.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("[Desktop Entry]\nType=Application\n{keys}")).unwrap();
        path
    }

    fn ids_of(apps: &[&App]) -> Vec<String> {
        apps.iter()
            .map(|app| app.id.trim_end_matches(".desktop").to_string())
            .collect()
    }

    fn wait_for(path: &Path) -> String {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(20) {
            if let Ok(text) = fs::read_to_string(path)
                && text.ends_with("end\n")
            {
                return text;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("{} was not written", path.display());
    }

    #[test]
    fn desktop_files_are_read() {
        let root = tempdir().unwrap();
        let file = write(
            &root,
            "applications/kde/editor.desktop",
            "Name=Editor\nName[de]=Schreiber\nComment=Edit\\stext\nExec=sh -c \"a\\\\sb\" %F\n\
             Icon=edit\nTerminal=true\nMimeType=text/plain;text/x-log;\nCategories=Utility;Text\n",
        );
        let apps = Apps::load(&[root.path().into()], &[]);
        assert_eq!(
            apps.all,
            [App {
                id: "kde-editor.desktop".into(),
                name: "Editor".into(),
                comment: "Edit text".into(),
                exec: "sh -c \"a\\sb\" %F".into(),
                icon: Some("edit".into()),
                terminal: true,
                no_display: false,
                mimes: strings(&["text/plain", "text/x-log"]),
                categories: strings(&["Utility", "Text"]),
                file,
            }]
        );
        assert_eq!(apps.get("kde-editor.desktop").unwrap().name, "Editor");
        assert!(apps.get("editor.desktop").is_none());
    }

    #[test]
    fn the_first_folder_wins_even_when_it_hides_the_application() {
        let (own, shared) = (tempdir().unwrap(), tempdir().unwrap());
        write(&own, "applications/a.desktop", "Name=Own\nExec=sh\n");
        write(&shared, "applications/a.desktop", "Name=Shared\nExec=sh\n");
        write(
            &own,
            "applications/b.desktop",
            "Name=B\nExec=sh\nHidden=true\n",
        );
        write(&shared, "applications/b.desktop", "Name=B\nExec=sh\n");
        write(&shared, "applications/x/c.desktop", "Name=C\nExec=sh\n");
        write(
            &shared,
            "applications/x-c.desktop",
            "Name=Other C\nExec=sh\n",
        );
        let apps = Apps::load(&[own.path().into(), shared.path().into()], &[]);
        let names: Vec<&str> = apps.all.iter().map(|app| app.name.as_str()).collect();
        assert_eq!(names, ["Own", "C"]);
    }

    #[test]
    fn applications_that_cannot_run_are_left_out() {
        let root = tempdir().unwrap();
        for (name, keys) in [
            ("good", "Name=Good\nExec=sh\nTryExec=sh\n"),
            ("nameless", "Exec=sh\n"),
            (
                "try",
                "Name=T\nExec=sh\nTryExec=zestfiles-no-such-program\n",
            ),
            ("missing", "Name=M\nExec=zestfiles-no-such-program %f\n"),
            ("empty", "Name=E\nExec=\n"),
            ("none", "Name=N\n"),
            ("quote", "Name=Q\nExec=sh \"open\n"),
            ("link", "Name=L\nType=Link\nExec=sh\n"),
        ] {
            write(&root, &format!("applications/{name}.desktop"), keys);
        }
        fs::write(root.path().join("applications/broken.desktop"), b"\xff\0").unwrap();
        fs::write(root.path().join("applications/note.txt"), "x").unwrap();
        std::os::unix::fs::symlink("missing", root.path().join("applications/l.desktop")).unwrap();
        std::os::unix::fs::symlink(".", root.path().join("applications/loop")).unwrap();
        let apps = Apps::load(&[root.path().into(), "/definitely/missing".into()], &[]);
        assert_eq!(
            ids_of(&apps.all.iter().collect::<Vec<_>>()),
            ["good", "nameless"]
        );
        assert_eq!(apps.get("nameless.desktop").unwrap().name, "nameless");
    }

    #[test]
    fn visible_applications_are_sorted_and_fit_the_desktop() {
        let root = tempdir().unwrap();
        for (name, keys) in [
            ("1", "Name=zoom\n"),
            ("2", "Name=Alpha\n"),
            ("3", "Name=beta\nOnlyShowIn=Hyprland;\n"),
            ("4", "Name=Kde\nOnlyShowIn=KDE;\n"),
            ("5", "Name=NotHere\nNotShowIn=Hyprland;\n"),
            ("6", "Name=Helper\nNoDisplay=true\n"),
        ] {
            let keys = format!("{keys}Exec=sh\n");
            write(&root, &format!("applications/{name}.desktop"), &keys);
        }
        let folders = [root.path().to_path_buf()];
        let names = |apps: &Apps| {
            apps.visible()
                .iter()
                .map(|app| app.name.clone())
                .collect::<Vec<_>>()
        };
        let here = Apps::load_for(&folders, &[], &strings(&["Hyprland"]));
        assert_eq!(names(&here), ["Alpha", "beta", "zoom"]);
        assert_eq!(here.all.len(), 6);
        let nowhere = Apps::load(&folders, &[]);
        assert_eq!(names(&nowhere), ["Alpha", "NotHere", "zoom"]);
    }

    #[test]
    fn the_chosen_default_comes_first() {
        let apps = Apps {
            all: vec![
                named("a", &["text/zest-a"]),
                named("b", &[]),
                named("c", &["text/zest-a"]),
            ],
            defaults: table(&[("text/zest-a", &["gone", "c", "a"])]),
            added: table(&[("text/zest-a", &["gone", "b", "c"])]),
            removed: Vec::new(),
        };
        assert_eq!(apps.default_for("text/zest-a").unwrap().name, "c");
        assert_eq!(ids_of(&apps.for_mime("text/zest-a")), ["c", "b", "a"]);
        assert!(apps.default_for("video/zest-b").is_none());
        assert!(apps.for_mime("video/zest-b").is_empty());
        assert!(apps.default_for("").is_none());
    }

    #[test]
    fn without_a_default_the_first_supporting_application_is_used() {
        let hidden = App {
            no_display: true,
            ..named("hidden", &["text/zest-a"])
        };
        let mut apps = Apps {
            all: vec![
                hidden,
                named("a", &["text/zest-a"]),
                named("b", &["text/zest-a"]),
            ],
            ..Apps::default()
        };
        assert_eq!(apps.default_for("text/zest-a").unwrap().name, "a");
        assert_eq!(ids_of(&apps.for_mime("text/zest-a")), ["a", "b", "hidden"]);
        apps.removed = table(&[("text/zest-a", &["a"])]);
        assert_eq!(apps.default_for("text/zest-a").unwrap().name, "b");
        assert_eq!(ids_of(&apps.for_mime("text/zest-a")), ["b", "hidden"]);
        apps.added = table(&[("text/zest-a", &["hidden"])]);
        assert_eq!(apps.default_for("text/zest-a").unwrap().name, "hidden");
        apps.defaults = table(&[("text/zest-a", &["a"])]);
        assert_eq!(ids_of(&apps.for_mime("text/zest-a")), ["a", "hidden", "b"]);
    }

    #[test]
    fn applications_made_for_the_type_come_first() {
        let with = |id: &str, category: &str, terminal: bool, mime: &str| App {
            categories: strings(&["Utility", category]),
            terminal,
            ..named(id, &[mime])
        };
        for (mime, category) in [
            ("text/zest", "TextEditor"),
            ("text/html", "WebBrowser"),
            ("image/zest", "Viewer"),
            ("application/pdf", "Viewer"),
            ("audio/zest", "Player"),
            ("video/zest", "Player"),
            ("inode/directory", "FileManager"),
        ] {
            let apps = Apps {
                all: vec![
                    with("tool", "Office", true, mime),
                    with("office", "Office", false, mime),
                    with("console", category, true, mime),
                    with("fitting", category, false, mime),
                ],
                ..Apps::default()
            };
            assert_eq!(
                ids_of(&apps.for_mime(mime)),
                ["fitting", "console", "office", "tool"],
                "{mime}"
            );
        }
        let apps = Apps {
            all: vec![
                with("one", "Office", false, "application/zest"),
                with("two", "Viewer", false, "application/zest"),
            ],
            ..Apps::default()
        };
        assert_eq!(ids_of(&apps.for_mime("application/zest")), ["one", "two"]);
    }

    #[test]
    fn general_types_help_when_the_exact_type_is_unknown() {
        let mut apps = Apps {
            all: vec![
                named("hex", &["application/octet-stream"]),
                named("editor", &["text/plain"]),
                named("other", &["text/plain"]),
            ],
            defaults: table(&[("text/plain", &["other"])]),
            ..Apps::default()
        };
        assert_eq!(apps.default_for("text/zest-a").unwrap().name, "other");
        assert_eq!(
            ids_of(&apps.for_mime("text/zest-a")),
            ["other", "editor", "hex"]
        );
        apps.removed = table(&[("text/zest-a", &["editor"])]);
        assert_eq!(ids_of(&apps.for_mime("text/zest-a")), ["other", "hex"]);
        apps.all.push(named("exact", &["text/zest-a"]));
        assert_eq!(apps.default_for("text/zest-a").unwrap().name, "exact");
        assert_eq!(
            ids_of(&apps.for_mime("text/zest-a")),
            ["exact", "other", "hex"]
        );
        apps.defaults.clear();
        assert_eq!(apps.default_for("video/zest").unwrap().name, "hex");
        assert!(apps.default_for("inode/zest").is_none());
    }

    #[test]
    fn files_on_disk_and_choices_work_together() {
        let root = tempdir().unwrap();
        for name in ["a", "b", "c"] {
            let keys = format!("Name={name}\nExec=sh\nMimeType=text/zest-a;\n");
            write(&root, &format!("applications/{name}.desktop"), &keys);
        }
        let list = root.path().join("config/mimeapps.list");
        let load = || Apps::load(&[root.path().into()], std::slice::from_ref(&list));
        assert_eq!(load().default_for("text/zest-a").unwrap().name, "a");
        set_default(&list, "text/zest-a", "c.desktop").unwrap();
        assert_eq!(load().default_for("text/zest-a").unwrap().name, "c");
        assert_eq!(ids_of(&load().for_mime("text/zest-a")), ["c", "a", "b"]);
        set_default(&list, "text/zest-a", "b.desktop").unwrap();
        assert_eq!(ids_of(&load().for_mime("text/zest-a")), ["b", "c", "a"]);
    }

    #[test]
    fn one_process_per_file_when_only_one_file_fits() {
        assert_eq!(
            lines("view %f", &["/a b", "/-c"]),
            [["view", "/a b"], ["view", "/-c"]]
        );
        assert_eq!(
            lines("view -u %u", &["/a b", "/c"]),
            [["view", "-u", "file:///a%20b"], ["view", "-u", "file:///c"]]
        );
        assert_eq!(
            lines("view --open=%f", &["/a", "/b"]),
            [["view", "--open=/a"], ["view", "--open=/b"]]
        );
        assert_eq!(
            lines("view x%F", &["/a", "/b"]),
            [["view", "x/a"], ["view", "x/b"]]
        );
    }

    #[test]
    fn all_files_go_to_applications_that_take_lists() {
        assert_eq!(
            lines("view -- %F end", &["/a b", "/c"]),
            [["view", "--", "/a b", "/c", "end"]]
        );
        assert_eq!(
            lines("view @@u %U @@", &["/a b", "/\u{e9}"]),
            [["view", "@@u", "file:///a%20b", "file:///%C3%A9", "@@"]]
        );
    }

    #[test]
    fn placeholders_vanish_without_files() {
        for exec in [
            "view %f",
            "view %F",
            "view %u",
            "view %U",
            "view --o=%f",
            "view",
        ] {
            assert_eq!(lines(exec, &[]), [["view"]], "{exec}");
        }
    }

    #[test]
    fn files_are_appended_when_no_placeholder_exists() {
        assert_eq!(
            lines("view -x", &["/a", "/b"]),
            [["view", "-x", "/a"], ["view", "-x", "/b"]]
        );
    }

    #[test]
    fn icon_name_location_and_old_codes() {
        assert_eq!(
            lines("view %i -t %c %k 5%% %d%D%n%N%v%m %z", &[]),
            [[
                "view",
                "--icon",
                "test-icon",
                "-t",
                "Test App",
                "/usr/share/applications/test.desktop",
                "5%",
                "%z"
            ]]
        );
        let plain = App {
            icon: None,
            ..app("view %i x%dy")
        };
        assert_eq!(command_lines(&plain, &[], &[]).unwrap(), [["view", "xy"]]);
    }

    #[test]
    fn quoting_rules_of_desktop_files() {
        let exec = desktop::unescape(r#""/opt/My App/run" --x="a \\"b\\" \\$c \\\\d" 'e f' "" %f"#);
        assert_eq!(
            lines(&exec, &["/$HOME `x`"]),
            [[
                "/opt/My App/run",
                "--x=a \"b\" $c \\d",
                "e f",
                "",
                "/$HOME `x`"
            ]]
        );
        let wine = desktop::unescape(r"wine C:\\\\windows\\\\start.exe /Unix");
        assert_eq!(
            lines(&wine, &[]),
            [["wine", r"C:\windows\start.exe", "/Unix"]]
        );
    }

    #[test]
    fn scripts_get_quoted_names() {
        assert_eq!(
            lines("sh -c \"view '%f' && rm %f\"", &["/a'; rm -rf ~; '"]),
            [[
                "sh",
                "-c",
                r"view '/a'\''; rm -rf ~; '\''' && rm '/a'\''; rm -rf ~; '\'''"
            ]]
        );
        assert_eq!(
            lines("sh -c \"view %F\"", &["/a", "/b c"]),
            [["sh", "-c", "view '/a' '/b c'"]]
        );
        assert_eq!(
            lines("sh -c \"view %U # %c\"", &["/a b"]),
            [["sh", "-c", "view 'file:///a%20b' # %c"]]
        );
        assert_eq!(
            lines("sh -c 'view \"$1\"' name %f", &["/a b"]),
            [["sh", "-c", "view \"$1\"", "name", "/a b"]]
        );
        assert_eq!(
            lines("sh -c 'echo %c %i %d%%'", &[]),
            [["sh", "-c", "echo 'Test App' '--icon' 'test-icon' %"]]
        );
        assert!(command_lines(&app("sh -c 'x $%f'"), &paths(&["/a"]), &[]).is_err());
    }

    #[test]
    fn terminal_applications_are_wrapped() {
        let shell = App {
            terminal: true,
            ..app("top %f")
        };
        assert_eq!(
            command_lines(&shell, &paths(&["/a"]), &strings(&["term", "-e"])).unwrap(),
            [["term", "-e", "top", "/a"]]
        );
        let error = command_lines(&shell, &[], &[]).unwrap_err();
        assert_eq!(error.to_string(), "No terminal was found");
        assert_eq!(
            command_lines(&app("top"), &[], &strings(&["term"])).unwrap(),
            [["top"]]
        );
    }

    #[test]
    fn broken_start_commands_fail() {
        for exec in ["", "  ", "view \"open", "'' x"] {
            let error = command_lines(&app(exec), &[], &[]).unwrap_err();
            assert_eq!(
                error.to_string(),
                "The start command of Test App is not valid"
            );
        }
    }

    #[test]
    fn names_that_are_not_text_are_never_changed() {
        let raw = PathBuf::from(OsStr::from_bytes(b"/a\xff"));
        let files = [raw.clone()];
        assert!(command_lines(&app("view %f"), &files, &[]).is_err());
        assert_eq!(
            command_args(&app("view %f"), &files, &[]).unwrap(),
            [[OsString::from("view"), raw.into_os_string()]]
        );
        assert_eq!(
            command_lines(&app("view %u"), &files, &[]).unwrap(),
            [["view", "file:///a%FF"]]
        );
    }

    #[test]
    fn an_address_is_passed_as_it_is() {
        let address = "https://a.example/%F0%u?b='c' d";
        let args = |exec: &str| address_args(&app(exec), address, &[]).unwrap();
        assert_eq!(
            args("browse --name %c %u"),
            ["browse", "--name", "Test App", address]
        );
        assert_eq!(args("browse %U"), ["browse", address]);
        assert_eq!(args("browse"), ["browse", address]);
        assert_eq!(
            args("browse --url=%u --new"),
            ["browse", &format!("--url={address}"), "--new"]
        );
        assert!(address_args(&app("sh -c 'browse %u'"), address, &[]).is_err());
        assert!(address_args(&app("  "), address, &[]).is_err());
        let text = App {
            terminal: true,
            ..app("browse %u")
        };
        assert!(address_args(&text, address, &[]).is_err());
        assert_eq!(
            address_args(&text, address, &["foot".into()]).unwrap(),
            ["foot", "browse", address]
        );
    }

    #[test]
    fn huge_lists_are_split_over_processes() {
        let files: Vec<PathBuf> = (0..5000)
            .map(|index| PathBuf::from(format!("/{}/{index}", "x".repeat(100))))
            .collect();
        let argvs = command_args(&app("view %F"), &files, &[]).unwrap();
        assert_eq!(argvs.len(), 2);
        let passed: Vec<PathBuf> = argvs
            .iter()
            .flat_map(|argv| argv.iter().skip(1).map(PathBuf::from))
            .collect();
        assert_eq!(passed, files);
        let scripts = command_args(&app("sh -c 'view %F'"), &files, &[]).unwrap();
        assert!(scripts.iter().flatten().all(|word| word.len() < 100_000));
        assert!(scripts.len() > 2);
    }

    #[test]
    fn launching_uses_the_working_folder_of_the_application() {
        let root = tempdir().unwrap();
        let work = root.path().join("work here");
        fs::create_dir(&work).unwrap();
        let out = root.path().join("out");
        let file = write(
            &root,
            "applications/a.desktop",
            &format!(
                "Name=A\nPath={}\nExec=sh -c '{{ pwd; echo \"$1\"; echo end; }} > \"{}\"' name %f\n",
                work.display(),
                out.display()
            ),
        );
        let apps = Apps::load(&[root.path().into()], &[]);
        assert_eq!(apps.all[0].file, file);
        launch(&apps.all[0], &paths(&["/x y"]), &[]).unwrap();
        assert_eq!(wait_for(&out), format!("{}\n/x y\nend\n", work.display()));
    }

    #[test]
    fn launching_a_missing_program_names_it() {
        let error = launch(&app("zestfiles-no-such-program"), &[], &[]).unwrap_err();
        assert_eq!(
            error.to_string(),
            "zestfiles-no-such-program is not installed"
        );
    }

    #[test]
    fn terminals_open_in_the_folder() {
        let root = tempdir().unwrap();
        let folder = root.path().join("a 'b'");
        fs::create_dir(&folder).unwrap();
        open_terminal(&folder, "sh -c '{ pwd; echo end; } > out'").unwrap();
        assert_eq!(
            wait_for(&folder.join("out")),
            format!("{}\nend\n", folder.display())
        );
        let missing = open_terminal(&root.path().join("missing"), "sh -c true").unwrap_err();
        assert!(missing.to_string().ends_with("no such file or folder"));
        let error = open_terminal(root.path(), "zestfiles-no-such-program").unwrap_err();
        assert_eq!(
            error.to_string(),
            "zestfiles-no-such-program is not installed"
        );
    }

    fn script(path: &Path, text: &str) {
        let made = Command::new("sh")
            .args(["-c", "printf '%s' \"$2\" > \"$1\" && chmod +x \"$1\"", "sh"])
            .arg(path)
            .arg(text)
            .status()
            .unwrap();
        assert!(made.success());
    }

    #[test]
    fn programs_run_in_their_own_folder() {
        let root = tempdir().unwrap();
        for (name, text) in [
            ("-with start", "#!/bin/sh\n{ pwd; echo end; } > out\n"),
            ("without", "{ pwd; echo end; } > out\n"),
        ] {
            let folder = root.path().join(name);
            fs::create_dir(&folder).unwrap();
            script(&folder.join(name), text);
            run_executable(&folder.join(name)).unwrap();
            assert_eq!(
                wait_for(&folder.join("out")),
                format!("{}\nend\n", folder.display())
            );
        }
    }

    #[test]
    fn only_programs_are_run() {
        let root = tempdir().unwrap();
        let plain = root.path().join("plain");
        fs::write(&plain, "#!/bin/sh\n").unwrap();
        for path in [plain.as_path(), root.path()] {
            let error = run_executable(path).unwrap_err();
            assert!(
                error
                    .to_string()
                    .ends_with("is not a program that can be run")
            );
        }
        let error = run_executable(&root.path().join("missing")).unwrap_err();
        assert!(error.to_string().ends_with("no such file or folder"));
    }
}
