use super::browser::{SERVICE, SERVICES, Sources, starter};
use super::desktop::{list, parse};
use crate::actions::shell;
use crate::config::write_atomic;
use crate::{Error, IoContext, Result};
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

const OWN_SERVICE: &str = "zestfiles.FileManager1.service";
const OWN_PORTAL: &str = "org.freedesktop.impl.portal.desktop.zestfiles.service";
const PORTAL_NAME: &str = "org.freedesktop.impl.portal.desktop.zestfiles";
const PORTAL_SERVICE: &str = "org.freedesktop.portal.Desktop.service";
const FOLDER: &str = "xdg-desktop-portal";
const CONFIG: &str = "portals.conf";
const GROUP: &str = "preferred";
const CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";
const DEFAULT: &str = "default";
const NOTHING: &str = "none";
const ANY: &str = "*";
const PLACEHOLDER: &str = "@program@";

pub const BACKEND: &str = "zestfiles";

const SERVICE_FILE: &str = include_str!("../../../../data/org.freedesktop.FileManager1.service");
const PORTAL_SERVICE_FILE: &str =
    include_str!("../../../../data/org.freedesktop.impl.portal.desktop.zestfiles.service");
const PORTAL_FILE: &str = include_str!("../../../../data/zestfiles.portal");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    ShowInFolder,
    FileDialogs,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dialogs {
    pub portal: bool,
    pub shown_by: Option<String>,
    pub given: bool,
}

impl Dialogs {
    pub fn read(sources: &Sources) -> Self {
        let file = configured(sources);
        let text = file.as_deref().and_then(|file| read(file).ok());
        let names = text.map(|text| wanted(&text)).unwrap_or_default();
        let shown_by = names.iter().find_map(|name| offering(sources, name));
        let own = shown_by.as_deref() == Some(BACKEND);
        Self {
            portal: sources
                .data
                .iter()
                .any(|folder| folder.join(SERVICES).join(PORTAL_SERVICE).is_file()),
            given: own && file.is_some_and(|file| is_ours(sources, &file)),
            shown_by,
        }
    }

    pub fn own(&self) -> bool {
        self.shown_by.as_deref() == Some(BACKEND)
    }
}

pub fn give(sources: &Sources, role: Role) -> Result<()> {
    match role {
        Role::ShowInFolder => give_service(sources),
        Role::FileDialogs => {
            offer_dialogs(sources)?;
            choose_dialogs(sources)
        }
    }
}

pub fn take_back(sources: &Sources, role: Role) -> Result<()> {
    match role {
        Role::ShowInFolder => remove(&services(sources)?.join(OWN_SERVICE)),
        Role::FileDialogs => {
            leave_dialogs(sources)?;
            remove(&backends(own_data(sources)?).join(portal_file(BACKEND)))?;
            remove(&services(sources)?.join(OWN_PORTAL))
        }
    }
}

pub(super) fn has_service(sources: &Sources) -> bool {
    let file = services(sources).map(|folder| folder.join(OWN_SERVICE));
    file.is_ok_and(|file| works(&file, SERVICE))
}

fn give_service(sources: &Sources) -> Result<()> {
    let own = services(sources)?.join(OWN_SERVICE);
    let packaged = sources
        .data
        .iter()
        .skip(1)
        .map(|folder| folder.join(SERVICES).join(OWN_SERVICE))
        .find(|file| starter(file, SERVICE).as_deref() == Some(sources.program.as_path()));
    remove(&own)?;
    match packaged {
        Some(file) => {
            let folder = services(sources)?;
            fs::create_dir_all(&folder).at(&folder)?;
            symlink(&file, &own).at(&own)
        }
        None => write_atomic(&own, service(sources, SERVICE_FILE)?.as_bytes()),
    }
}

fn offer_dialogs(sources: &Sources) -> Result<()> {
    if offering(sources, BACKEND).is_none() {
        let file = backends(own_data(sources)?).join(portal_file(BACKEND));
        write_atomic(&file, PORTAL_FILE.as_bytes())?;
    }
    let works = sources
        .data
        .iter()
        .map(|folder| folder.join(SERVICES).join(OWN_PORTAL))
        .find(|file| file.is_file())
        .is_some_and(|file| works(&file, PORTAL_NAME));
    if works {
        return Ok(());
    }
    let file = services(sources)?.join(OWN_PORTAL);
    remove(&file)?;
    write_atomic(&file, service(sources, PORTAL_SERVICE_FILE)?.as_bytes())
}

fn choose_dialogs(sources: &Sources) -> Result<()> {
    let current = configured(sources);
    let text = current.as_deref().map(read).transpose()?;
    let text = text.unwrap_or_default();
    let others = wanted(&text)
        .into_iter()
        .filter(|name| name != BACKEND && name != NOTHING);
    let names: Vec<String> = std::iter::once(BACKEND.to_string()).chain(others).collect();
    let file = match current {
        Some(file) if is_ours(sources, &file) => file,
        Some(file) => own_config(sources)?.join(file.file_name().unwrap_or(OsStr::new(CONFIG))),
        None => own_config(sources)?.join(CONFIG),
    };
    let text = with_key(&text, CHOOSER, Some(&names.join(";")));
    write_atomic(&file, text.as_bytes())
}

fn leave_dialogs(sources: &Sources) -> Result<()> {
    let Some(file) = configured(sources).filter(|file| is_ours(sources, file)) else {
        return Ok(());
    };
    let before = read(&file)?;
    let mut text = before.clone();
    for key in [DEFAULT, CHOOSER] {
        let Some(names) = value(&text, key) else {
            continue;
        };
        if !names.iter().any(|name| name == BACKEND) {
            continue;
        }
        let kept: Vec<String> = names.into_iter().filter(|name| name != BACKEND).collect();
        let usual = key == CHOOSER && value(&text, DEFAULT).is_some_and(|default| default == kept);
        let kept = (!kept.is_empty() && !usual).then(|| kept.join(";"));
        text = with_key(&text, key, kept.as_deref());
    }
    if text == before {
        return Ok(());
    }
    if !file.is_symlink() && is_needless(sources, &file, &text) {
        return remove(&file);
    }
    write_atomic(&file, text.as_bytes())
}

fn is_needless(sources: &Sources, file: &Path, text: &str) -> bool {
    let same = |other: &Path| {
        other.file_name() == file.file_name()
            && read(other).is_ok_and(|other| other.trim_end() == text.trim_end())
    };
    match configs(sources)
        .filter(|other| other != file)
        .find(|other| other.is_file())
    {
        Some(other) => same(&other),
        None => text.trim() == format!("[{GROUP}]"),
    }
}

fn own_data(sources: &Sources) -> Result<&Path> {
    first(&sources.data)
}

fn own_config(sources: &Sources) -> Result<PathBuf> {
    Ok(first(&sources.config)?.join(FOLDER))
}

fn first(folders: &[PathBuf]) -> Result<&Path> {
    folders
        .first()
        .map(PathBuf::as_path)
        .ok_or_else(|| Error::Invalid("The home folder is not known".into()))
}

fn services(sources: &Sources) -> Result<PathBuf> {
    Ok(own_data(sources)?.join(SERVICES))
}

fn backends(data: &Path) -> PathBuf {
    data.join(FOLDER).join("portals")
}

fn portal_file(name: &str) -> String {
    format!("{name}.portal")
}

fn is_ours(sources: &Sources, file: &Path) -> bool {
    own_config(sources).is_ok_and(|folder| file.starts_with(folder))
}

fn works(file: &Path, name: &str) -> bool {
    starter(file, name).is_some_and(|program| program.is_file())
}

fn service(sources: &Sources, template: &str) -> Result<String> {
    let program = sources
        .program
        .to_str()
        .filter(|program| program.starts_with('/') && !program.contains(['\n', '\r', '\\']))
        .ok_or_else(|| {
            Error::Invalid(format!(
                "{} cannot be used in a service file",
                sources.program.display()
            ))
        })?;
    Ok(template.replace(PLACEHOLDER, &shell::word(program)))
}

fn remove(file: &Path) -> Result<()> {
    match fs::remove_file(file) {
        Err(source) if source.kind() != io::ErrorKind::NotFound => Err(source).at(file),
        _ => Ok(()),
    }
}

fn read(file: &Path) -> Result<String> {
    fs::read_to_string(file).at(file)
}

fn configs(sources: &Sources) -> impl Iterator<Item = PathBuf> {
    let mut names: Vec<String> = sources
        .desktops
        .iter()
        .filter(|name| !name.contains('/'))
        .map(|name| format!("{}-{CONFIG}", name.to_ascii_lowercase()))
        .collect();
    names.push(CONFIG.into());
    sources
        .config
        .iter()
        .chain(&sources.data)
        .flat_map(move |folder| {
            let folder = folder.join(FOLDER);
            let files: Vec<PathBuf> = names.iter().map(|name| folder.join(name)).collect();
            files
        })
}

fn configured(sources: &Sources) -> Option<PathBuf> {
    configs(sources).find(|file| file.is_file())
}

fn value(text: &str, key: &str) -> Option<Vec<String>> {
    parse(text)
        .iter()
        .filter(|(group, _)| group == GROUP)
        .flat_map(|(_, keys)| keys)
        .rfind(|(name, _)| name == key)
        .map(|(_, value)| list(value))
}

fn wanted(text: &str) -> Vec<String> {
    value(text, CHOOSER)
        .or_else(|| value(text, DEFAULT))
        .unwrap_or_default()
}

fn offers(file: &Path) -> bool {
    let text = read(file).unwrap_or_default();
    parse(&text)
        .iter()
        .filter(|(group, _)| group == "portal")
        .flat_map(|(_, keys)| keys)
        .any(|(key, value)| key == "Interfaces" && list(value).iter().any(|name| name == CHOOSER))
}

fn offering(sources: &Sources, name: &str) -> Option<String> {
    let mut folders = sources.data.iter().map(|folder| backends(folder));
    if name != ANY {
        let file = portal_file(name);
        return folders
            .any(|folder| offers(&folder.join(&file)))
            .then(|| name.to_string());
    }
    folders
        .filter_map(|folder| fs::read_dir(folder).ok())
        .flat_map(|items| items.flatten())
        .map(|item| item.path())
        .filter(|file| file.extension() == Some(OsStr::new("portal")) && offers(file))
        .filter_map(|file| Some(file.file_stem()?.to_string_lossy().into_owned()))
        .min()
}

fn with_key(text: &str, key: &str, value: Option<&str>) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut new = value.map(|value| format!("{key}={value}"));
    let mut inside = false;
    let mut end = None;
    for line in text.lines() {
        let bare = line.trim();
        if bare.starts_with('[') {
            inside = bare == format!("[{GROUP}]");
        }
        let named = bare
            .split_once('=')
            .is_some_and(|(name, _)| name.trim_end() == key);
        if inside && named {
            lines.extend(new.take());
            continue;
        }
        lines.push(line.to_string());
        if inside && !bare.is_empty() && end.is_none_or(|(group, _)| group) {
            end = Some((true, lines.len()));
        } else if !inside {
            end = end.map(|(_, at)| (false, at));
        }
    }
    if let Some(new) = new {
        match end {
            Some((_, at)) => lines.insert(at, new),
            None => lines.extend([format!("[{GROUP}]"), new]),
        }
    }
    lines.push(String::new());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    const GTK: &str = "[portal]\nInterfaces=org.freedesktop.impl.portal.FileChooser;x;\n";
    const HYPRLAND: &str = "[portal]\nInterfaces=org.freedesktop.impl.portal.ScreenCast;\n";

    struct Desk {
        root: TempDir,
        sources: Sources,
    }

    impl Desk {
        fn new() -> Self {
            let root = tempfile::Builder::new().prefix("a b'").tempdir().unwrap();
            let at = |name: &str| root.path().join(name);
            let sources = Sources {
                data: vec![at("home/data"), at("usr")],
                config: vec![at("home/config"), at("etc")],
                desktops: vec!["Hyprland".into(), "a/b".into()],
                program: at("bin/zestfiles"),
                ..Sources::default()
            };
            let desk = Self { root, sources };
            desk.write("bin/zestfiles", "");
            desk.write("bin/other", "");
            desk.write("usr/xdg-desktop-portal/portals/gtk.portal", GTK);
            desk.write("usr/xdg-desktop-portal/portals/hyprland.portal", HYPRLAND);
            desk
        }

        fn at(&self, name: &str) -> PathBuf {
            self.root.path().join(name)
        }

        fn write(&self, name: &str, text: &str) {
            let file = self.at(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }

        fn text(&self, name: &str) -> String {
            fs::read_to_string(self.at(name)).unwrap()
        }

        fn service(&self, name: &str, bus: &str, program: &Path) {
            let program = shell::word(program.to_str().unwrap());
            self.write(
                name,
                &format!("[D-BUS Service]\nName={bus}\nExec={program} --x\n"),
            );
        }

        fn hyprland(&self) {
            self.write(
                "usr/xdg-desktop-portal/hyprland-portals.conf",
                "[preferred]\ndefault=hyprland;gtk",
            );
        }

        fn files(&self, folder: &str) -> Vec<String> {
            let mut found: Vec<String> = walkdir::WalkDir::new(self.at(folder))
                .into_iter()
                .flatten()
                .filter(|item| !item.file_type().is_dir())
                .map(|item| item.file_name().to_string_lossy().into_owned())
                .collect();
            found.sort();
            found
        }

        fn dialogs(&self) -> Dialogs {
            Dialogs::read(&self.sources)
        }

        fn shown_by(&self) -> Option<String> {
            self.dialogs().shown_by
        }
    }

    const HOME_SERVICE: &str = "home/data/dbus-1/services/zestfiles.FileManager1.service";
    const HOME_CONFIG: &str = "home/config/xdg-desktop-portal/hyprland-portals.conf";

    #[test]
    fn the_service_starts_the_running_program() {
        let desk = Desk::new();
        assert!(!has_service(&desk.sources));
        give(&desk.sources, Role::ShowInFolder).unwrap();
        assert!(has_service(&desk.sources));
        let file = desk.at(HOME_SERVICE);
        assert_eq!(starter(&file, SERVICE), Some(desk.at("bin/zestfiles")));
        assert!(desk.text(HOME_SERVICE).trim_end().ends_with(" --service"));
        give(&desk.sources, Role::ShowInFolder).unwrap();
        take_back(&desk.sources, Role::ShowInFolder).unwrap();
        assert!(!has_service(&desk.sources) && desk.files("home").is_empty());
        take_back(&desk.sources, Role::ShowInFolder).unwrap();
    }

    #[test]
    fn a_package_is_linked_and_never_written() {
        let desk = Desk::new();
        let packaged = "usr/dbus-1/services/zestfiles.FileManager1.service";
        desk.service(packaged, SERVICE, &desk.at("bin/zestfiles"));
        let before = desk.text(packaged);
        for _ in 0..2 {
            give(&desk.sources, Role::ShowInFolder).unwrap();
            let link = fs::read_link(desk.at(HOME_SERVICE)).unwrap();
            assert_eq!(link, desk.at(packaged));
        }
        assert!(has_service(&desk.sources));
        desk.service(packaged, SERVICE, &desk.at("bin/other"));
        give(&desk.sources, Role::ShowInFolder).unwrap();
        assert!(!desk.at(HOME_SERVICE).is_symlink());
        desk.service(packaged, SERVICE, &desk.at("bin/zestfiles"));
        assert_eq!(desk.text(packaged), before);
        give(&desk.sources, Role::ShowInFolder).unwrap();
        fs::remove_file(desk.at(packaged)).unwrap();
        assert!(!has_service(&desk.sources));
        give(&desk.sources, Role::ShowInFolder).unwrap();
        assert!(has_service(&desk.sources));
        assert!(!desk.at(packaged).exists());
    }

    #[test]
    fn a_service_of_a_program_that_is_gone_is_replaced() {
        let desk = Desk::new();
        desk.service(HOME_SERVICE, SERVICE, &desk.at("bin/moved"));
        assert!(!has_service(&desk.sources));
        give(&desk.sources, Role::ShowInFolder).unwrap();
        assert!(has_service(&desk.sources));
    }

    #[test]
    fn programs_that_cannot_be_named_are_refused() {
        for program in ["relative", "", "/a\nExec=b", "/a\\b"] {
            let mut desk = Desk::new();
            desk.sources.program = program.into();
            for role in [Role::ShowInFolder, Role::FileDialogs] {
                give(&desk.sources, role).unwrap_err();
            }
            assert!(!has_service(&desk.sources), "{program}");
            assert_eq!(desk.shown_by(), None);
        }
        give(&Sources::default(), Role::ShowInFolder).unwrap_err();
        take_back(&Sources::default(), Role::FileDialogs).unwrap_err();
    }

    #[test]
    fn dialogs_are_given_and_the_other_portals_stay() {
        let desk = Desk::new();
        desk.hyprland();
        assert_eq!(desk.shown_by().as_deref(), Some("gtk"));
        give(&desk.sources, Role::FileDialogs).unwrap();
        assert_eq!(
            desk.text(HOME_CONFIG),
            format!("[preferred]\ndefault=hyprland;gtk\n{CHOOSER}=zestfiles;hyprland;gtk\n")
        );
        let found = desk.dialogs();
        assert!(found.own() && found.given && !found.portal);
        let service = desk.at(&format!("home/data/dbus-1/services/{OWN_PORTAL}"));
        assert_eq!(
            starter(&service, PORTAL_NAME),
            Some(desk.at("bin/zestfiles"))
        );
        let before = desk.text(HOME_CONFIG);
        give(&desk.sources, Role::FileDialogs).unwrap();
        assert_eq!(desk.text(HOME_CONFIG), before);
        take_back(&desk.sources, Role::FileDialogs).unwrap();
        assert!(desk.files("home").is_empty());
        assert_eq!(desk.shown_by().as_deref(), Some("gtk"));
        desk.write(
            "usr/dbus-1/services/org.freedesktop.portal.Desktop.service",
            "",
        );
        assert!(desk.dialogs().portal);
    }

    #[test]
    fn a_package_offers_the_dialogs_itself() {
        let desk = Desk::new();
        desk.hyprland();
        desk.write(
            "usr/xdg-desktop-portal/portals/zestfiles.portal",
            PORTAL_FILE,
        );
        let service = format!("usr/dbus-1/services/{OWN_PORTAL}");
        desk.service(&service, PORTAL_NAME, &desk.at("bin/zestfiles"));
        give(&desk.sources, Role::FileDialogs).unwrap();
        assert_eq!(desk.files("home"), ["hyprland-portals.conf"]);
        assert!(desk.dialogs().given);
        take_back(&desk.sources, Role::FileDialogs).unwrap();
        assert!(desk.files("home").is_empty());
        desk.service(&service, PORTAL_NAME, &desk.at("bin/gone"));
        give(&desk.sources, Role::FileDialogs).unwrap();
        assert_eq!(desk.files("home"), ["hyprland-portals.conf", OWN_PORTAL]);
    }

    #[test]
    fn own_portal_settings_are_kept() {
        let desk = Desk::new();
        desk.hyprland();
        let text = "# mine\n[preferred]\ndefault = kde\n\
                    org.freedesktop.impl.portal.FileChooser=gtk\n\n[other]\nx=1\n";
        desk.write(HOME_CONFIG, text);
        give(&desk.sources, Role::FileDialogs).unwrap();
        assert_eq!(
            desk.text(HOME_CONFIG),
            text.replace("FileChooser=gtk", "FileChooser=zestfiles;gtk")
        );
        take_back(&desk.sources, Role::FileDialogs).unwrap();
        assert_eq!(desk.text(HOME_CONFIG), text);
        let only = format!("[preferred]\n{CHOOSER}=gtk\n");
        desk.write(HOME_CONFIG, &only);
        give(&desk.sources, Role::FileDialogs).unwrap();
        take_back(&desk.sources, Role::FileDialogs).unwrap();
        assert_eq!(desk.text(HOME_CONFIG), only);
        desk.write(HOME_CONFIG, "[preferred]\ndefault=zestfiles;kde\n");
        take_back(&desk.sources, Role::FileDialogs).unwrap();
        assert_eq!(desk.text(HOME_CONFIG), "[preferred]\ndefault=kde\n");
    }

    #[test]
    fn a_linked_settings_file_stays_a_link() {
        let desk = Desk::new();
        desk.write("dots/portals", "[preferred]\ndefault=gtk\n");
        let folder = desk.at("home/config/xdg-desktop-portal");
        fs::create_dir_all(&folder).unwrap();
        symlink(desk.at("dots/portals"), folder.join(CONFIG)).unwrap();
        give(&desk.sources, Role::FileDialogs).unwrap();
        assert!(desk.text("dots/portals").contains("=zestfiles;gtk\n"));
        desk.write(
            "etc/xdg-desktop-portal/portals.conf",
            "[preferred]\ndefault=gtk\n",
        );
        take_back(&desk.sources, Role::FileDialogs).unwrap();
        assert!(folder.join(CONFIG).is_symlink());
        assert_eq!(desk.text("dots/portals"), "[preferred]\ndefault=gtk\n");
    }

    #[test]
    fn dialogs_without_any_settings_get_a_file_of_their_own() {
        let desk = Desk::new();
        assert_eq!(desk.shown_by(), None);
        give(&desk.sources, Role::FileDialogs).unwrap();
        assert_eq!(
            desk.text("home/config/xdg-desktop-portal/portals.conf"),
            format!("[preferred]\n{CHOOSER}=zestfiles\n")
        );
        take_back(&desk.sources, Role::FileDialogs).unwrap();
        assert!(desk.files("home").is_empty());
    }

    #[test]
    fn settings_of_the_system_are_not_changed() {
        let desk = Desk::new();
        let system = "etc/xdg-desktop-portal/portals.conf";
        let text = "[preferred]\ndefault=zestfiles;gtk\n";
        desk.write(system, text);
        desk.write(
            "usr/xdg-desktop-portal/portals/zestfiles.portal",
            PORTAL_FILE,
        );
        let found = desk.dialogs();
        assert!(found.own() && !found.given);
        take_back(&desk.sources, Role::FileDialogs).unwrap();
        assert_eq!(desk.text(system), text);
        assert!(desk.files("home").is_empty());
    }

    #[test]
    fn the_portal_is_chosen_like_the_desktop_portal_does() {
        let desk = Desk::new();
        let home = |name: &str| format!("home/config/xdg-desktop-portal/{name}");
        let cases = [
            ("default=*", Some("gtk")),
            ("default=none", None),
            ("default=missing;hyprland", None),
            ("default=missing;gtk;", Some("gtk")),
            (
                "default=gtk\norg.freedesktop.impl.portal.FileChooser=none",
                None,
            ),
            ("default=hyprland\ndefault=gtk", Some("gtk")),
        ];
        for (keys, expected) in cases {
            desk.write(&home("portals.conf"), &format!("[preferred]\n{keys}\n"));
            assert_eq!(desk.shown_by().as_deref(), expected, "{keys}");
        }
        desk.write(&home("portals.conf"), "[other]\ndefault=gtk\n");
        assert_eq!(desk.shown_by(), None);
        desk.write(&home("hyprland-portals.conf"), "[preferred]\ndefault=gtk\n");
        assert_eq!(desk.shown_by().as_deref(), Some("gtk"));
    }

    #[test]
    fn keys_are_set_in_their_group() {
        let set = |text: &str| with_key(text, "k", Some("v"));
        assert_eq!(set(""), "[preferred]\nk=v\n");
        assert_eq!(set("[preferred]"), "[preferred]\nk=v\n");
        assert_eq!(set("[a]\nk=1"), "[a]\nk=1\n[preferred]\nk=v\n");
        assert_eq!(
            set("[preferred]\nx=1\n\n[a]\nk=1\n"),
            "[preferred]\nx=1\nk=v\n\n[a]\nk=1\n"
        );
        assert_eq!(
            set("[preferred]\nk = 1\nkk=2\nk=3\n"),
            "[preferred]\nk=v\nkk=2\n"
        );
        assert_eq!(
            with_key("[preferred]\nk=1\nx=2\n[a]\nk=3\n", "k", None),
            "[preferred]\nx=2\n[a]\nk=3\n"
        );
    }
}
