use super::associations::{Associations, ids};
use super::desktop::{parse, unescape};
use super::paths::Environment;
use super::{App, Apps};
use crate::actions::shell;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

pub const FOLDER: &str = "inode/directory";
pub const OWN: &str = "zestfiles.desktop";
pub const SERVICE: &str = "org.freedesktop.FileManager1";

const INSTALL: &str = "just install-service";
const UNINSTALL: &str = "just uninstall-service";
const SERVICES: &str = "dbus-1/services";
const PACKAGED: &str = "zestfiles/zestfiles.FileManager1.service";
const PROGRAM: &str = "zestfiles";
const LARGEST: u64 = 64 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sources {
    pub data: Vec<PathBuf>,
    pub mimeapps: Vec<PathBuf>,
    pub desktops: Vec<String>,
    pub runtime: Option<PathBuf>,
}

impl Sources {
    pub fn system() -> Self {
        let environment = Environment::current();
        Self {
            data: environment.data_folders(),
            mimeapps: environment.mimeapps(),
            desktops: environment.desktops(),
            runtime: std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|folder| folder.is_absolute()),
        }
    }

    pub fn apps(&self) -> Apps {
        Apps::load_for(&self.data, &self.mimeapps, &self.desktops)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub name: String,
    pub own: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packaged {
    file: PathBuf,
    services: PathBuf,
}

impl Packaged {
    fn find(sources: &Sources) -> Option<Self> {
        let services = sources.data.first()?.join(SERVICES);
        let mut files = sources.data.iter().map(|folder| folder.join(PACKAGED));
        let file = files.find(|file| file.is_file())?;
        Some(Self { file, services })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileBrowser {
    pub opens: Option<Program>,
    pub chosen: bool,
    pub installed: bool,
    pub overruled: Option<PathBuf>,
    pub running: Option<Program>,
    pub starts: Vec<Program>,
    pub packaged: Option<Packaged>,
}

impl FileBrowser {
    pub fn read(sources: &Sources, apps: &Apps, list: &Path, running: Option<&Path>) -> Self {
        let opens = apps.default_for(FOLDER).map(|app| Program {
            name: app.name.clone(),
            own: app.id == OWN,
        });
        let own = opens.as_ref().is_some_and(|program| program.own);
        Self {
            chosen: sources.mimeapps.iter().any(|file| decides(apps, file)),
            installed: apps.get(OWN).is_some(),
            overruled: if own {
                None
            } else {
                overruling(sources, apps, list)
            },
            opens,
            running: running.and_then(|file| program(apps, file)),
            starts: starts(sources)
                .iter()
                .filter_map(|file| program(apps, file))
                .fold(Vec::new(), |mut known, program| {
                    if !known.contains(&program) {
                        known.push(program);
                    }
                    known
                }),
            packaged: Packaged::find(sources),
        }
    }

    pub fn is_default(&self) -> bool {
        self.chosen && self.opens.as_ref().is_some_and(|program| program.own)
    }

    pub fn answers(&self) -> bool {
        self.starts.iter().any(|program| program.own)
    }

    pub fn command(&self) -> String {
        let word = |path: &Path| shell::word(&path.to_string_lossy());
        match (&self.packaged, self.answers()) {
            (None, false) => INSTALL.into(),
            (None, true) => UNINSTALL.into(),
            (Some(Packaged { file, services }), false) => {
                let folder = word(services);
                format!("mkdir -p {folder} && ln -sf {} {folder}", word(file))
            }
            (Some(Packaged { file, services }), true) => {
                let link = services.join(file.file_name().unwrap_or_default());
                format!("rm {}", word(&link))
            }
        }
    }
}

fn overruling(sources: &Sources, apps: &Apps, list: &Path) -> Option<PathBuf> {
    sources
        .mimeapps
        .iter()
        .take_while(|file| *file != list)
        .find(|file| decides(apps, file))
        .cloned()
}

fn decides(apps: &Apps, file: &PathBuf) -> bool {
    let named = Associations::read(std::slice::from_ref(file)).defaults;
    ids(&named, FOLDER).iter().any(|id| apps.get(id).is_some())
}

fn runs(app: &App, file: &OsStr) -> bool {
    shell::split(&app.exec)
        .and_then(|words| words.into_iter().next())
        .and_then(|word| Some(Path::new(&word).file_name()?.eq_ignore_ascii_case(file)))
        .unwrap_or_default()
}

pub fn is_own(app: &App) -> bool {
    app.id == OWN || runs(app, OsStr::new(PROGRAM))
}

fn program(apps: &Apps, file: &Path) -> Option<Program> {
    let file = file.file_name()?;
    let known = apps
        .all
        .iter()
        .filter(|app| runs(app, file))
        .min_by_key(|app| (!app.mimes.iter().any(|mime| mime == FOLDER), app.no_display));
    Some(Program {
        own: file == OsStr::new(PROGRAM),
        name: known.map_or_else(
            || file.to_string_lossy().into_owned(),
            |app| app.name.clone(),
        ),
    })
}

fn starts(sources: &Sources) -> Vec<PathBuf> {
    let place = |folder: &PathBuf| folder.join(SERVICES);
    let transient = sources
        .runtime
        .as_ref()
        .and_then(|folder| starter(&place(folder).join(format!("{SERVICE}.service"))));
    if let Some(program) = transient {
        return vec![program];
    }
    sources
        .data
        .iter()
        .map(|folder| starters(&place(folder)))
        .find(|programs| !programs.is_empty())
        .unwrap_or_default()
}

fn starters(folder: &Path) -> Vec<PathBuf> {
    let Ok(items) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = items
        .flatten()
        .map(|item| item.path())
        .filter(|file| file.extension() == Some(OsStr::new("service")))
        .collect();
    files.sort();
    files.iter().filter_map(|file| starter(file)).collect()
}

fn starter(file: &Path) -> Option<PathBuf> {
    if !fs::metadata(file).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(file)
        .ok()?
        .take(LARGEST)
        .read_to_end(&mut bytes)
        .ok()?;
    let groups = parse(&String::from_utf8_lossy(&bytes));
    let (_, keys) = groups.iter().find(|(group, _)| group == "D-BUS Service")?;
    let value = |name: &str| {
        keys.iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| unescape(value))
    };
    if value("Name")?.trim() != SERVICE {
        return None;
    }
    let program = value("Exec")
        .and_then(|exec| shell::split(&exec))
        .and_then(|words| words.into_iter().next())
        .map(PathBuf::from)
        .filter(|program| program.file_name().is_some_and(|name| name != "false"));
    program.or_else(|| {
        let unit = value("SystemdService")?;
        Some(unit.trim().trim_end_matches(".service").into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use std::process::Command;
    use tempfile::TempDir;

    struct Desk {
        root: TempDir,
        sources: Sources,
    }

    impl Desk {
        fn new() -> Self {
            let root = tempfile::Builder::new().prefix("a b'").tempdir().unwrap();
            let at = |name: &str| root.path().join(name);
            let sources = Sources {
                data: vec![at("home"), at("local"), at("usr")],
                mimeapps: vec![at("config/sway-mimeapps.list"), at("config/mimeapps.list")],
                desktops: Vec::new(),
                runtime: Some(at("run")),
            };
            let desk = Self { root, sources };
            desk.app("usr", "dolphin", "Dolphin", "sh %u");
            desk.app("usr", "thunar", "Thunar", "cat %U");
            desk
        }

        fn write(&self, name: &str, text: &str) {
            let file = self.root.path().join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }

        fn app(&self, data: &str, id: &str, name: &str, exec: &str) {
            self.write(
                &format!("{data}/applications/{id}.desktop"),
                &format!(
                    "[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n\
                     MimeType=inode/directory;\n"
                ),
            );
        }

        fn service(&self, folder: &str, file: &str, keys: &str) {
            self.write(
                &format!("{folder}/dbus-1/services/{file}"),
                &format!("[D-BUS Service]\nName={SERVICE}\n{keys}\n"),
            );
        }

        fn list(&self, name: &str, id: &str) {
            self.write(
                &format!("config/{name}"),
                &format!("[Default Applications]\ninode/directory={id};\n"),
            );
        }

        fn read(&self) -> FileBrowser {
            self.read_with(None)
        }

        fn read_with(&self, running: Option<&Path>) -> FileBrowser {
            let list = self.root.path().join("config/mimeapps.list");
            FileBrowser::read(&self.sources, &self.sources.apps(), &list, running)
        }

        fn started(&self) -> Vec<String> {
            names(&self.read().starts)
        }
    }

    fn names(programs: &[Program]) -> Vec<String> {
        programs
            .iter()
            .map(|program| program.name.clone())
            .collect()
    }

    #[test]
    fn the_default_program_is_named_and_ours_is_known() {
        let desk = Desk::new();
        let found = desk.read();
        assert_eq!(found.opens.as_ref().unwrap().name, "Dolphin");
        assert!(!found.is_default() && !found.installed && !found.chosen);
        desk.list("mimeapps.list", "thunar.desktop");
        assert_eq!(desk.read().opens.unwrap().name, "Thunar");
        desk.app("home", "zestfiles", "Zestfiles", "true %U");
        let found = desk.read();
        assert!(found.installed && found.chosen && !found.is_default());
        fs::remove_file(desk.root.path().join("config/mimeapps.list")).unwrap();
        let found = desk.read();
        assert!(found.opens.as_ref().unwrap().own && !found.is_default());
        desk.list("mimeapps.list", "zestfiles.desktop");
        assert!(desk.read().is_default());
        let empty = FileBrowser::read(
            &Sources::default(),
            &Apps::default(),
            Path::new("/none"),
            None,
        );
        assert_eq!(empty, FileBrowser::default());
    }

    #[test]
    fn setting_the_default_changes_what_is_read() {
        let desk = Desk::new();
        desk.app("home", "zestfiles", "Zestfiles", "true %U");
        desk.list("mimeapps.list", "thunar.desktop");
        let list = desk.root.path().join("config/mimeapps.list");
        super::super::set_default(&list, FOLDER, OWN).unwrap();
        assert!(desk.read().is_default());
        let text = fs::read_to_string(&list).unwrap();
        assert!(text.contains("inode/directory=zestfiles.desktop;thunar.desktop;"));
    }

    #[test]
    fn a_list_that_comes_first_is_named() {
        let desk = Desk::new();
        desk.app("home", "zestfiles", "Zestfiles", "true %U");
        desk.list("mimeapps.list", "zestfiles.desktop");
        desk.list("sway-mimeapps.list", "gone.desktop");
        assert_eq!(desk.read().overruled, None);
        desk.list("sway-mimeapps.list", "dolphin.desktop");
        let found = desk.read();
        assert_eq!(found.opens.as_ref().unwrap().name, "Dolphin");
        assert_eq!(
            found.overruled,
            Some(desk.root.path().join("config/sway-mimeapps.list"))
        );
        desk.list("sway-mimeapps.list", "zestfiles.desktop");
        assert_eq!(desk.read().overruled, None);
    }

    #[test]
    fn the_first_folder_with_a_service_decides() {
        let desk = Desk::new();
        assert_eq!(desk.started(), [""; 0]);
        desk.service("usr", "dolphin.service", "Exec=/usr/bin/sh --daemon");
        desk.service("usr", "thunar.service", "Exec=\"/usr/bin/Cat\" --daemon");
        desk.service("usr", "unknown.service", "Exec=/opt/other/browse");
        desk.service("usr", "again.service", "Exec=/usr/bin/sh");
        assert_eq!(desk.started(), ["Dolphin", "Thunar", "browse"]);
        assert!(!desk.read().answers());
        desk.service(
            "home",
            "zestfiles.FileManager1.service",
            "Exec=/home/a b/zestfiles --service",
        );
        assert!(!desk.read().answers());
        desk.service(
            "home",
            "zestfiles.FileManager1.service",
            "Exec='/home/a b/zestfiles' --service",
        );
        assert_eq!(desk.started(), ["zestfiles"]);
        assert!(desk.read().answers());
    }

    #[test]
    fn the_command_fits_how_it_was_installed() {
        let desk = Desk::new();
        assert_eq!(desk.read().command(), "just install-service");
        desk.service("home", "zestfiles.service", "Exec=/opt/zestfiles --service");
        assert_eq!(desk.read().command(), "just uninstall-service");
        fs::remove_file(
            desk.root
                .path()
                .join("home/dbus-1/services/zestfiles.service"),
        )
        .unwrap();
        desk.write(
            &format!("usr/{PACKAGED}"),
            &format!("[D-BUS Service]\nName={SERVICE}\nExec=/usr/bin/zestfiles --service\n"),
        );
        desk.service("usr", "dolphin.service", "Exec=/usr/bin/sh");
        assert_eq!(desk.started(), ["Dolphin"]);
        let run = |command: String| {
            let done = Command::new("sh").args(["-c", &command]).status().unwrap();
            assert!(done.success(), "{command}");
        };
        for _ in 0..2 {
            fs::remove_dir_all(desk.root.path().join("home/dbus-1")).unwrap_or_default();
            run(desk.read().command());
            assert_eq!(desk.started(), ["zestfiles"]);
            run(desk.read().command());
            assert_eq!(desk.started(), ["Dolphin"]);
        }
        run(desk.read().command());
        fs::remove_file(desk.root.path().join("usr").join(PACKAGED)).unwrap();
        assert_eq!(desk.started(), ["Dolphin"]);
    }

    #[test]
    fn transient_services_need_their_exact_name() {
        let desk = Desk::new();
        desk.service("usr", "dolphin.service", "Exec=/usr/bin/sh");
        desk.service("run", "other.service", "Exec=/usr/bin/cat");
        assert_eq!(desk.started(), ["Dolphin"]);
        desk.service("run", &format!("{SERVICE}.service"), "Exec=/usr/bin/cat");
        assert_eq!(desk.started(), ["Thunar"]);
    }

    #[test]
    fn units_are_named_and_broken_files_are_left_out() {
        let desk = Desk::new();
        desk.service("usr", "a.txt", "Exec=/usr/bin/sh");
        desk.service("usr", "b.service", "");
        desk.write("usr/dbus-1/services/c.service", "[D-BUS Service]\nName=x\n");
        desk.write("usr/dbus-1/services/d.service", "\u{0}\u{1}");
        fs::create_dir(desk.root.path().join("usr/dbus-1/services/e.service")).unwrap();
        symlink(
            "/none",
            desk.root.path().join("usr/dbus-1/services/f.service"),
        )
        .unwrap();
        assert_eq!(desk.started(), [""; 0]);
        desk.service(
            "usr",
            "g.service",
            "Exec=/bin/false\nSystemdService=nemo.service",
        );
        assert_eq!(desk.started(), ["nemo"]);
    }

    #[test]
    fn entries_that_start_zestfiles_are_known_by_id_or_program() {
        let desk = Desk::new();
        desk.app("usr", "zestfiles", "Own", "sh %U");
        desk.app("usr", "folders", "Folders", "sh %U");
        let mut apps = desk.sources.apps();
        let own = |apps: &Apps, id: &str| is_own(apps.get(id).unwrap());
        assert!(own(&apps, "zestfiles.desktop"));
        assert!(!own(&apps, "folders.desktop"));
        let mut run = |exec: &str| {
            let app = apps.all.iter_mut().find(|app| app.id == "folders.desktop");
            app.unwrap().exec = exec.into();
            own(&apps, "folders.desktop")
        };
        assert!(run("\"/home/a b/zestfiles\" %U"));
        assert!(!run("dolphin zestfiles"));
        assert!(!run(""));
    }

    #[test]
    fn the_running_program_is_named() {
        let desk = Desk::new();
        let found = desk.read_with(Some(Path::new("/usr/bin/cat")));
        assert_eq!(found.running.unwrap().name, "Thunar");
        let found = desk.read_with(Some(Path::new("/opt/zestfiles")));
        assert!(found.running.unwrap().own);
    }
}
