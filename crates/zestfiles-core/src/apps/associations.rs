use super::desktop;
use crate::{Error, IoContext, Result, mime};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};

pub(super) type Table = Vec<(String, Vec<String>)>;

const DEFAULTS: &str = "Default Applications";
const ADDED: &str = "Added Associations";
const REMOVED: &str = "Removed Associations";

static WRITING: Mutex<()> = Mutex::new(());
static COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
pub(super) struct Associations {
    pub(super) defaults: Table,
    pub(super) added: Table,
    pub(super) removed: Table,
}

pub(super) fn ids<'a>(table: &'a Table, mime: &str) -> &'a [String] {
    table
        .iter()
        .find(|(known, _)| known == mime)
        .map_or(&[], |(_, ids)| ids)
}

fn insert(table: &mut Table, mime: &str, id: &str) {
    let at = match table.iter().position(|(known, _)| known == mime) {
        Some(at) => at,
        None => {
            table.push((mime.to_string(), Vec::new()));
            table.len() - 1
        }
    };
    let ids = &mut table[at].1;
    if !ids.iter().any(|known| known == id) {
        ids.push(id.to_string());
    }
}

impl Associations {
    pub(super) fn read(files: &[PathBuf]) -> Self {
        let mut all = Self::default();
        for file in files {
            let Ok(bytes) = fs::read(file) else {
                continue;
            };
            let only_defaults = file
                .file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with("-mimeapps.list"));
            all.merge(&String::from_utf8_lossy(&bytes), only_defaults);
        }
        all
    }

    fn merge(&mut self, text: &str, only_defaults: bool) {
        let groups = desktop::parse(text);
        let entries = |wanted: &str| {
            groups
                .iter()
                .filter(|(group, _)| group == wanted)
                .flat_map(|(_, keys)| keys)
                .flat_map(|(mime, value)| {
                    desktop::list(value)
                        .into_iter()
                        .map(move |id| (mime.clone(), id))
                })
                .collect::<Vec<_>>()
        };
        for (mime, id) in entries(DEFAULTS) {
            insert(&mut self.defaults, &mime, &id);
        }
        if only_defaults {
            return;
        }
        for (mime, id) in entries(ADDED) {
            if !ids(&self.removed, &mime).contains(&id) {
                insert(&mut self.added, &mime, &id);
            }
        }
        for (mime, id) in entries(REMOVED) {
            if !ids(&self.added, &mime).contains(&id) {
                insert(&mut self.removed, &mime, &id);
            }
        }
    }
}

pub(super) fn set_default(file: &Path, mime: &str, id: &str) -> Result<()> {
    let mime = mime::database().canonical(mime);
    let breaks = |letter: char| letter.is_control() || letter.is_whitespace();
    if !mime.contains('/') || mime.contains(['=', '[', ']', '#', '\\']) || mime.contains(breaks) {
        return Err(Error::Invalid("The file type is not valid".into()));
    }
    if id.is_empty() || id.trim() != id || id.contains(';') || id.contains(char::is_control) {
        return Err(Error::Invalid("The application is not valid".into()));
    }
    let _writing = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
    let target = resolve(file)?;
    let old = match fs::read(&target) {
        Ok(bytes) => Some(bytes),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error).at(&target),
    };
    let text = old.as_deref().unwrap_or_default();
    let new = edit(text, DEFAULTS, mime, |ids| {
        ids.retain(|known| known != id);
        ids.insert(0, id.to_string());
    });
    let new = edit(&new, ADDED, mime, |ids| {
        if !ids.iter().any(|known| known == id) {
            ids.insert(0, id.to_string());
        }
    });
    if old.as_deref() == Some(new.as_slice()) {
        return Ok(());
    }
    replace(&target, &new)
}

fn resolve(file: &Path) -> Result<PathBuf> {
    let mut path = file.to_path_buf();
    for _ in 0..40 {
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_symlink() => {
                let target = fs::read_link(&path).at(&path)?;
                path = match path.parent() {
                    Some(folder) => folder.join(target),
                    None => target,
                };
            }
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(path),
            Err(error) => return Err(error).at(&path),
        }
    }
    Err(Error::Invalid(format!(
        "{} is a link that points to itself",
        file.display()
    )))
}

fn header(line: &[u8]) -> Option<&[u8]> {
    line.trim_ascii()
        .strip_prefix(b"[")
        .and_then(|line| line.strip_suffix(b"]"))
}

fn edit(text: &[u8], group: &str, mime: &str, change: impl Fn(&mut Vec<String>)) -> Vec<u8> {
    let mut lines: Vec<Vec<u8>> = text
        .split_inclusive(|byte| *byte == b'\n')
        .map(<[u8]>::to_vec)
        .collect();
    let crlf = lines.first().is_some_and(|line| line.ends_with(b"\r\n"));
    let ending = if crlf { "\r\n" } else { "\n" };
    let mut inside = false;
    let mut end = None;
    let mut found = false;
    for (index, line) in lines.iter_mut().enumerate() {
        if let Some(name) = header(line) {
            inside = name == group.as_bytes();
            if inside && end.is_none() {
                end = Some(index + 1);
            }
            continue;
        }
        if !inside {
            continue;
        }
        let trimmed = line.trim_ascii();
        if trimmed.is_empty() {
            continue;
        }
        if end.is_some_and(|end| !found && end <= index) {
            end = Some(index + 1);
        }
        let Some(at) = trimmed.iter().position(|byte| *byte == b'=') else {
            continue;
        };
        if trimmed.starts_with(b"#") || trimmed[..at].trim_ascii() != mime.as_bytes() {
            continue;
        }
        found = true;
        let mut ids = desktop::list(&String::from_utf8_lossy(&trimmed[at + 1..]));
        let before = ids.clone();
        change(&mut ids);
        if ids != before {
            *line = entry(mime, &ids, ending);
        }
    }
    if found {
        return lines.concat();
    }
    let mut ids = Vec::new();
    change(&mut ids);
    let mut added = vec![entry(mime, &ids, ending)];
    let at = match end {
        Some(at) => at,
        None => {
            added.insert(0, format!("[{group}]{ending}").into_bytes());
            if lines
                .last()
                .is_some_and(|line| !line.trim_ascii().is_empty())
            {
                added.insert(0, ending.as_bytes().to_vec());
            }
            lines.len()
        }
    };
    if let Some(last) = at.checked_sub(1).and_then(|last| lines.get_mut(last))
        && !last.ends_with(b"\n")
    {
        last.extend(ending.bytes());
    }
    lines.splice(at..at, added);
    lines.concat()
}

fn entry(mime: &str, ids: &[String], ending: &str) -> Vec<u8> {
    let ids: String = ids
        .iter()
        .map(|id| format!("{};", id.replace('\\', "\\\\").replace(';', "\\;")))
        .collect();
    format!("{mime}={ids}{ending}").into_bytes()
}

fn replace(target: &Path, bytes: &[u8]) -> Result<()> {
    let folder = match target.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    fs::create_dir_all(folder).at(folder)?;
    let mode = fs::metadata(target)
        .ok()
        .map(|metadata| metadata.permissions().mode() & 0o7777);
    let temporary = folder.join(format!(
        ".mimeapps.list.{}.{}.new",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let write = || {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(if mode.is_some() { 0o600 } else { 0o666 })
            .open(&temporary)?;
        file.write_all(bytes)?;
        if let Some(mode) = mode {
            file.set_permissions(fs::Permissions::from_mode(mode))?;
        }
        file.sync_all()?;
        fs::rename(&temporary, target)
    };
    let result = write();
    if result
        .as_ref()
        .is_err_and(|error| error.kind() != ErrorKind::AlreadyExists)
    {
        let _ = fs::remove_file(&temporary);
    }
    result.at(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use tempfile::tempdir;

    fn after(text: &str, mime: &str, id: &str) -> String {
        let folder = tempdir().unwrap();
        let file = folder.path().join("mimeapps.list");
        fs::write(&file, text).unwrap();
        set_default(&file, mime, id).unwrap();
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
        fs::read_to_string(&file).unwrap()
    }

    #[test]
    fn a_missing_file_is_created_with_its_folders() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("a/b/mimeapps.list");
        set_default(&file, "text/plain", "ed.desktop").unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "[Default Applications]\ntext/plain=ed.desktop;\n\n\
             [Added Associations]\ntext/plain=ed.desktop;\n"
        );
    }

    #[test]
    fn every_other_line_stays() {
        let text = "# mine\n[Added Associations]\nimage/png=a.desktop;b.desktop\n\n\
                    [Other]\nkeep = this\nbroken line\n\n\
                    [Default Applications]\n# note\ntext/plain = old.desktop\nimage/png=a.desktop\n\n\
                    [Removed Associations]\ntext/plain=bad.desktop;\n";
        assert_eq!(
            after(text, "text/plain", "new.desktop"),
            "# mine\n[Added Associations]\nimage/png=a.desktop;b.desktop\ntext/plain=new.desktop;\n\n\
             [Other]\nkeep = this\nbroken line\n\n\
             [Default Applications]\n# note\ntext/plain=new.desktop;old.desktop;\nimage/png=a.desktop\n\n\
             [Removed Associations]\ntext/plain=bad.desktop;\n"
        );
    }

    #[test]
    fn choosing_the_same_application_again_changes_nothing() {
        let text =
            "[Default Applications]\na/b=x.desktop\n[Added Associations]\na/b=y.desktop;x.desktop";
        assert_eq!(after(text, "a/b", "x.desktop"), text);
    }

    #[test]
    fn identifiers_may_hold_spaces() {
        let text = after("", "a/b", "wine-My App.desktop");
        assert!(text.contains("a/b=wine-My App.desktop;\n"));
        let mut all = Associations::default();
        all.merge(&text, false);
        assert_eq!(ids(&all.defaults, "a/b"), ["wine-My App.desktop"]);
    }

    #[test]
    fn an_older_choice_moves_to_the_front() {
        assert_eq!(
            after(
                "[Default Applications]\na/b=x.desktop;y.desktop;z.desktop;\n[Added Associations]\na/b=z.desktop;\n",
                "a/b",
                "z.desktop"
            ),
            "[Default Applications]\na/b=z.desktop;x.desktop;y.desktop;\n[Added Associations]\na/b=z.desktop;\n"
        );
    }

    #[test]
    fn repeated_keys_and_groups_are_all_updated() {
        let text = "[Default Applications]\na/b=x.desktop\na/b=y.desktop\n[Added Associations]\n\
                    a/b=n.desktop;\n[Default Applications]\na/b=z.desktop\n";
        assert_eq!(
            after(text, "a/b", "n.desktop"),
            "[Default Applications]\na/b=n.desktop;x.desktop;\na/b=n.desktop;y.desktop;\n\
             [Added Associations]\na/b=n.desktop;\n[Default Applications]\na/b=n.desktop;z.desktop;\n"
        );
    }

    #[test]
    fn missing_final_newlines_empty_groups_and_crlf_are_handled() {
        assert_eq!(
            after("[Default Applications]", "a/b", "n.desktop"),
            "[Default Applications]\na/b=n.desktop;\n\n[Added Associations]\na/b=n.desktop;\n"
        );
        assert_eq!(
            after(
                "[Default Applications]\r\nc/d=x.desktop\r\n[Added Associations]\r\n",
                "a/b",
                "n.desktop"
            ),
            "[Default Applications]\r\nc/d=x.desktop\r\na/b=n.desktop;\r\n[Added Associations]\r\na/b=n.desktop;\r\n"
        );
        assert_eq!(
            after("", "a/b", "n.desktop"),
            "[Default Applications]\na/b=n.desktop;\n\n[Added Associations]\na/b=n.desktop;\n"
        );
    }

    #[test]
    fn bytes_that_are_not_text_survive() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("mimeapps.list");
        fs::write(&file, b"# \xff\xfe\n[Default Applications]\n").unwrap();
        set_default(&file, "a/b", "n.desktop").unwrap();
        assert!(fs::read(&file).unwrap().starts_with(b"# \xff\xfe\n"));
    }

    #[test]
    fn links_are_followed_and_kept() {
        let folder = tempdir().unwrap();
        let real = folder.path().join("dotfiles/list");
        fs::create_dir(folder.path().join("dotfiles")).unwrap();
        fs::write(&real, "[Default Applications]\n").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
        let middle = folder.path().join("middle");
        symlink("dotfiles/list", &middle).unwrap();
        let link = folder.path().join("mimeapps.list");
        symlink(&middle, &link).unwrap();
        set_default(&link, "a/b", "n.desktop").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(fs::symlink_metadata(&middle).unwrap().is_symlink());
        assert!(
            fs::read_to_string(&real)
                .unwrap()
                .contains("a/b=n.desktop;")
        );
        assert_eq!(
            fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o640
        );
    }

    #[test]
    fn a_link_to_a_missing_file_creates_that_file() {
        let folder = tempdir().unwrap();
        let link = folder.path().join("mimeapps.list");
        symlink("later/list", &link).unwrap();
        set_default(&link, "a/b", "n.desktop").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert!(folder.path().join("later/list").is_file());
    }

    #[test]
    fn link_loops_fail() {
        let folder = tempdir().unwrap();
        let link = folder.path().join("mimeapps.list");
        symlink("mimeapps.list", &link).unwrap();
        assert!(set_default(&link, "a/b", "n.desktop").is_err());
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    }

    #[test]
    fn unreadable_files_are_never_replaced() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("mimeapps.list");
        fs::create_dir(&file).unwrap();
        assert!(set_default(&file, "a/b", "n.desktop").is_err());
        assert!(file.is_dir());
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
    }

    #[test]
    fn names_that_would_break_the_file_are_refused() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("mimeapps.list");
        for (mime, id) in [
            ("", "a.desktop"),
            ("plain", "a.desktop"),
            ("a/b\n[x]", "a.desktop"),
            ("a/b=c", "a.desktop"),
            ("a/b", ""),
            ("a/b", "a;b.desktop"),
            ("a/b", "a\nb.desktop"),
        ] {
            assert!(set_default(&file, mime, id).is_err(), "{mime:?} {id:?}");
        }
        assert!(!file.exists());
    }

    #[test]
    fn earlier_files_win_and_desktop_files_only_set_defaults() {
        let folder = tempdir().unwrap();
        let files: Vec<PathBuf> = [
            "hyprland-mimeapps.list",
            "mimeapps.list",
            "low/mimeapps.list",
        ]
        .iter()
        .map(|name| folder.path().join(name))
        .collect();
        fs::create_dir(folder.path().join("low")).unwrap();
        fs::write(
            &files[0],
            "[Default Applications]\na/b=h.desktop\n[Added Associations]\na/b=ignored.desktop\n",
        )
        .unwrap();
        fs::write(
            &files[1],
            "[Default Applications]\na/b=u.desktop;h.desktop\n[Added Associations]\na/b=one.desktop\n\
             [Removed Associations]\na/b=two.desktop\n",
        )
        .unwrap();
        fs::write(
            &files[2],
            "[Added Associations]\na/b=two.desktop;three.desktop\n[Removed Associations]\na/b=one.desktop;four.desktop\n",
        )
        .unwrap();
        let all = Associations::read(&files);
        assert_eq!(ids(&all.defaults, "a/b"), ["h.desktop", "u.desktop"]);
        assert_eq!(ids(&all.added, "a/b"), ["one.desktop", "three.desktop"]);
        assert_eq!(ids(&all.removed, "a/b"), ["two.desktop", "four.desktop"]);
        assert!(ids(&all.added, "c/d").is_empty());
    }

    #[test]
    fn a_damaged_list_keeps_its_other_lines() {
        let samples: Vec<&[u8]> = vec![
            b"[Default Applications]\ntext/plain=a.desktop;b.desktop;\n\n[Added Associations]\nimage/png=c.desktop\n",
            b"# note\r\n[Default Applications]\r\ntext/plain = a.desktop\r\n",
            b"[Other]\nkey=\xff\n[Default Applications]",
        ];
        crate::damage::damaged(&samples, 4000, |bytes| {
            let changed = edit(bytes, "Default Applications", "text/plain", |ids| {
                ids.insert(0, "new.desktop".into());
            });
            let text = String::from_utf8_lossy(&changed);
            assert!(text.contains("new.desktop"), "{text:?}");
            let kept = |bytes: &[u8]| {
                bytes
                    .split(|byte| *byte == b'\n')
                    .map(|line| line.trim_ascii().to_vec())
                    .filter(|line| !line.is_empty() && !line.starts_with(b"text/plain"))
                    .collect::<Vec<_>>()
            };
            let (before, after) = (kept(bytes), kept(&changed));
            assert!(before.iter().all(|line| after.contains(line)), "{text:?}");
        });
    }
}
