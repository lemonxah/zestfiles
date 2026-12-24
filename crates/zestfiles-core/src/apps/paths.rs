use crate::{Error, IoContext, Result};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_encode};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

const ENCODED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

pub(crate) fn uri(path: &Path) -> String {
    let path = absolute(path);
    format!(
        "file://{}",
        percent_encode(path.as_os_str().as_bytes(), ENCODED)
    )
}

pub(crate) fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

pub(crate) fn require_folder(path: &Path) -> Result<()> {
    if std::fs::metadata(path).at(path)?.is_dir() {
        return Ok(());
    }
    Err(Error::Invalid(format!(
        "{} is not a folder",
        path.display()
    )))
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Environment {
    pub(crate) home: Option<OsString>,
    pub(crate) config_home: Option<OsString>,
    pub(crate) config_dirs: Option<OsString>,
    pub(crate) data_home: Option<OsString>,
    pub(crate) data_dirs: Option<OsString>,
    pub(crate) desktop: Option<OsString>,
}

impl Environment {
    pub(crate) fn current() -> Self {
        Self {
            home: std::env::home_dir().map(PathBuf::into_os_string),
            config_home: std::env::var_os("XDG_CONFIG_HOME"),
            config_dirs: std::env::var_os("XDG_CONFIG_DIRS"),
            data_home: std::env::var_os("XDG_DATA_HOME"),
            data_dirs: std::env::var_os("XDG_DATA_DIRS"),
            desktop: std::env::var_os("XDG_CURRENT_DESKTOP"),
        }
    }

    pub(crate) fn config_home(&self) -> PathBuf {
        self.own_folder(self.config_home.as_deref(), ".config")
    }

    fn own_folder(&self, value: Option<&OsStr>, fallback: &str) -> PathBuf {
        match value.map(Path::new).filter(|path| path.is_absolute()) {
            Some(path) => path.to_path_buf(),
            None => Path::new(self.home.as_deref().unwrap_or(OsStr::new("/"))).join(fallback),
        }
    }

    pub(crate) fn data_folders(&self) -> Vec<PathBuf> {
        let own = self.own_folder(self.data_home.as_deref(), ".local/share");
        with_shared(
            own,
            self.data_dirs.as_deref(),
            "/usr/local/share:/usr/share",
        )
    }

    pub(crate) fn config_folders(&self) -> Vec<PathBuf> {
        with_shared(self.config_home(), self.config_dirs.as_deref(), "/etc/xdg")
    }

    pub(crate) fn desktops(&self) -> Vec<String> {
        self.desktop
            .as_deref()
            .unwrap_or_default()
            .to_string_lossy()
            .split(':')
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect()
    }

    pub(crate) fn mimeapps(&self) -> Vec<PathBuf> {
        let data = self
            .data_folders()
            .into_iter()
            .map(|folder| folder.join("applications"));
        let desktops = self.desktops();
        self.config_folders()
            .into_iter()
            .chain(data)
            .flat_map(|folder| {
                let named = desktops
                    .iter()
                    .filter(|name| !name.contains('/'))
                    .map(|name| folder.join(format!("{}-mimeapps.list", name.to_lowercase())))
                    .collect::<Vec<_>>();
                named.into_iter().chain([folder.join("mimeapps.list")])
            })
            .collect()
    }
}

fn with_shared(own: PathBuf, value: Option<&OsStr>, fallback: &str) -> Vec<PathBuf> {
    let value = value
        .filter(|value| !value.is_empty())
        .unwrap_or(OsStr::new(fallback));
    let mut folders = vec![own];
    for folder in std::env::split_paths(value).filter(|path| path.is_absolute()) {
        let folder: PathBuf = folder.components().collect();
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    folders
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn uris_encode_every_unusual_byte() {
        assert_eq!(
            uri(Path::new("/a b/c#%?.txt")),
            "file:///a%20b/c%23%25%3F.txt"
        );
        assert_eq!(uri(Path::new("/\u{e9}\n")), "file:///%C3%A9%0A");
        let raw = Path::new(OsStr::from_bytes(b"/\xff-_.~"));
        assert_eq!(uri(raw), "file:///%FF-_.~");
        assert!(uri(Path::new("relative")).starts_with("file:///"));
    }

    #[test]
    fn folders_are_required_where_needed() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("file");
        std::fs::write(&file, "").unwrap();
        assert!(require_folder(root.path()).is_ok());
        assert!(
            require_folder(&file)
                .unwrap_err()
                .to_string()
                .ends_with("is not a folder")
        );
        assert!(
            require_folder(&root.path().join("missing"))
                .unwrap_err()
                .to_string()
                .ends_with("no such file or folder")
        );
    }

    #[test]
    fn defaults_apply_when_nothing_is_set() {
        let environment = Environment {
            home: Some("/home/me".into()),
            ..Environment::default()
        };
        assert_eq!(
            environment.data_folders(),
            paths(&["/home/me/.local/share", "/usr/local/share", "/usr/share"])
        );
        assert_eq!(
            environment.config_folders(),
            paths(&["/home/me/.config", "/etc/xdg"])
        );
        assert!(environment.desktops().is_empty());
    }

    #[test]
    fn relative_and_repeated_folders_are_ignored() {
        let environment = Environment {
            home: Some("/home/me".into()),
            config_home: Some("relative".into()),
            data_home: Some("/data".into()),
            data_dirs: Some("/data/:one:/usr/share/:/usr/share".into()),
            config_dirs: Some("".into()),
            ..Environment::default()
        };
        assert_eq!(environment.data_folders(), paths(&["/data", "/usr/share"]));
        assert_eq!(environment.config_home(), Path::new("/home/me/.config"));
        assert_eq!(
            environment.config_folders(),
            paths(&["/home/me/.config", "/etc/xdg"])
        );
    }

    #[test]
    fn mimeapps_files_are_listed_in_the_order_of_the_specification() {
        let environment = Environment {
            home: Some("/h".into()),
            config_dirs: Some("/etc/xdg".into()),
            data_dirs: Some("/usr/share".into()),
            desktop: Some("Hyprland:wlroots:a/b".into()),
            ..Environment::default()
        };
        assert_eq!(
            environment.mimeapps(),
            paths(&[
                "/h/.config/hyprland-mimeapps.list",
                "/h/.config/wlroots-mimeapps.list",
                "/h/.config/mimeapps.list",
                "/etc/xdg/hyprland-mimeapps.list",
                "/etc/xdg/wlroots-mimeapps.list",
                "/etc/xdg/mimeapps.list",
                "/h/.local/share/applications/hyprland-mimeapps.list",
                "/h/.local/share/applications/wlroots-mimeapps.list",
                "/h/.local/share/applications/mimeapps.list",
                "/usr/share/applications/hyprland-mimeapps.list",
                "/usr/share/applications/wlroots-mimeapps.list",
                "/usr/share/applications/mimeapps.list",
            ])
        );
    }
}
