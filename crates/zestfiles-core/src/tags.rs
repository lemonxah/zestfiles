use crate::network::Reach;
use crate::properties::is_virtual;
use crate::theme::Rgba;
use crate::{Control, Entry, Error, IoContext, Progress, Result, entry, undo};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs;
use std::io;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};

pub const LONGEST: usize = 255;

const ATTRIBUTE: &str = "user.xdg.tags";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Colour {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    #[default]
    Grey,
    Accent,
    Own(Rgba),
}

impl Colour {
    pub const HUES: [Self; 7] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
        Self::Grey,
    ];

    pub const NAMED: [Self; 8] = [
        Self::Red,
        Self::Orange,
        Self::Yellow,
        Self::Green,
        Self::Blue,
        Self::Purple,
        Self::Grey,
        Self::Accent,
    ];

    pub fn parse(text: &str) -> Option<Self> {
        Self::NAMED
            .into_iter()
            .find(|colour| colour.name() == Some(text))
            .or_else(|| {
                Rgba::parse(text)
                    .filter(|colour| colour.0[3] == 255)
                    .map(Self::Own)
            })
    }

    pub fn name(self) -> Option<&'static str> {
        Some(match self {
            Self::Red => "red",
            Self::Orange => "orange",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Purple => "purple",
            Self::Grey => "grey",
            Self::Accent => "accent",
            Self::Own(_) => return None,
        })
    }
}

impl fmt::Display for Colour {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Own(colour) => write!(formatter, "{colour}"),
            named => formatter.write_str(named.name().unwrap_or_default()),
        }
    }
}

impl From<Colour> for String {
    fn from(colour: Colour) -> Self {
        colour.to_string()
    }
}

impl TryFrom<String> for Colour {
    type Error = String;

    fn try_from(text: String) -> std::result::Result<Self, String> {
        Self::parse(&text).ok_or_else(|| {
            let names: Vec<&str> = Self::NAMED.into_iter().filter_map(Self::name).collect();
            format!(
                "expected one of {}, or a colour such as #3daee9",
                names.join(", ")
            )
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "kebab-case")]
pub struct Tag {
    pub name: String,
    pub colour: Colour,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Tags(pub Vec<Tag>);

impl Default for Tags {
    fn default() -> Self {
        Self(
            Colour::HUES
                .into_iter()
                .map(|colour| Tag {
                    name: colour.to_string(),
                    colour,
                })
                .collect(),
        )
    }
}

impl Deref for Tags {
    type Target = Vec<Tag>;

    fn deref(&self) -> &Vec<Tag> {
        &self.0
    }
}

impl DerefMut for Tags {
    fn deref_mut(&mut self) -> &mut Vec<Tag> {
        &mut self.0
    }
}

impl Tags {
    pub fn get(&self, name: &str) -> Option<&Tag> {
        self.0.iter().find(|tag| tag.name == name)
    }

    pub fn normalise(&mut self) {
        let mut known: Vec<String> = Vec::new();
        self.0.retain_mut(|tag| {
            let Ok(name) = check_name(&tag.name).map(str::to_string) else {
                return false;
            };
            let label = label(&name);
            tag.name = name;
            let new = !known.contains(&label);
            known.push(label);
            new
        });
    }

    pub fn check_new(&self, name: &str, instead_of: Option<&str>) -> Result<()> {
        let label = label(check_name(name)?);
        let taken = self
            .0
            .iter()
            .any(|tag| Some(tag.name.as_str()) != instead_of && self::label(&tag.name) == label);
        if taken {
            return Err(Error::Invalid(format!(
                "There is already a tag named “{label}”"
            )));
        }
        Ok(())
    }

    pub fn next_colour(&self) -> Colour {
        let used = |colour: &Colour| self.0.iter().filter(|tag| tag.colour == *colour).count();
        Colour::NAMED
            .into_iter()
            .min_by_key(used)
            .unwrap_or_default()
    }
}

pub fn label(name: &str) -> String {
    let standard = Colour::HUES
        .into_iter()
        .any(|colour| colour.name() == Some(name));
    let mut letters = name.chars();
    match letters.next() {
        Some(first) if standard => first.to_uppercase().chain(letters).collect(),
        _ => name.to_string(),
    }
}

pub fn check_name(name: &str) -> Result<&str> {
    let name = name.trim();
    let problem = if name.is_empty() {
        "A tag needs a name".to_string()
    } else if name.contains(',') {
        "A tag cannot contain a comma, because commas separate the tags of a file".into()
    } else if name.contains(char::is_control) {
        "A tag cannot contain line breaks or other control characters".into()
    } else if name.len() > LONGEST {
        format!(
            "This name is too long: it needs {} bytes and {LONGEST} can be stored",
            name.len()
        )
    } else {
        return Ok(name);
    };
    Err(Error::Invalid(problem))
}

fn name_of(part: &[u8]) -> String {
    String::from_utf8_lossy(part).trim().to_string()
}

pub fn split(value: &[u8]) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for part in value.split(|byte| *byte == b',') {
        let tag = name_of(part);
        if !tag.is_empty() && !tags.contains(&tag) {
            tags.push(tag);
        }
    }
    tags
}

fn is_unsupported(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::Unsupported
        || matches!(
            error.raw_os_error(),
            Some(libc::ENOTSUP | libc::ENOSYS | libc::ENOTTY)
        )
}

fn load(path: &Path) -> Result<Vec<u8>> {
    match xattr::get_deref(path, ATTRIBUTE) {
        Ok(value) => Ok(value.unwrap_or_default()),
        Err(error) if is_unsupported(&error) => Ok(Vec::new()),
        Err(error) => Err(error).at(path),
    }
}

fn failure(path: &Path, error: io::Error) -> Error {
    let because = |reason: &str| Error::Invalid(format!("{}: {reason}", path.display()));
    if is_unsupported(&error) {
        return because("this file system does not support tags");
    }
    let special =
        || fs::metadata(path).is_ok_and(|metadata| !(metadata.is_file() || metadata.is_dir()));
    match error.raw_os_error() {
        Some(libc::ENOSPC | libc::E2BIG | libc::ERANGE) => because("there is no room for the tags"),
        Some(libc::EPERM) if special() => because("only files and folders can have tags"),
        _ => Error::Io {
            path: path.to_path_buf(),
            source: error,
        },
    }
}

fn store(path: &Path, value: &[u8]) -> Result<()> {
    if value.is_empty() {
        xattr::remove_deref(path, ATTRIBUTE)
    } else {
        xattr::set_deref(path, ATTRIBUTE, value)
    }
    .map_err(|error| failure(path, error))
}

pub fn read(path: &Path) -> Vec<String> {
    load(path).map(|value| split(&value)).unwrap_or_default()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Change {
    Add(String),
    Remove(String),
    Rename { from: String, to: String },
}

impl Change {
    fn check(&self) -> Result<()> {
        match self {
            Self::Add(name) | Self::Rename { to: name, .. } => check_name(name).map(drop),
            Self::Remove(_) => Ok(()),
        }
    }

    fn apply(&self, value: &[u8]) -> Option<Vec<u8>> {
        let parts: Vec<&[u8]> = value
            .split(|byte| *byte == b',')
            .filter(|part| !part.trim_ascii().is_empty())
            .collect();
        let has = |name: &str| parts.iter().any(|part| name_of(part) == name.trim());
        let without = |name: &str| -> Vec<&[u8]> {
            parts
                .iter()
                .copied()
                .filter(|part| name_of(part) != name.trim())
                .collect()
        };
        let new = match self {
            Self::Add(name) if !has(name) => {
                let mut parts = parts.clone();
                parts.push(name.trim().as_bytes());
                parts
            }
            Self::Remove(name) if has(name) => without(name),
            Self::Rename { from, to } if has(from) && from.trim() != to.trim() => {
                if has(to) {
                    without(from)
                } else {
                    let mut added = false;
                    parts
                        .iter()
                        .filter_map(|part| {
                            if name_of(part) != from.trim() {
                                Some(*part)
                            } else if std::mem::replace(&mut added, true) {
                                None
                            } else {
                                Some(to.trim().as_bytes())
                            }
                        })
                        .collect()
                }
            }
            _ => return None,
        };
        Some(new.join(&b','))
    }
}

fn alter(path: &Path, change: &Change) -> Result<Option<undo::Change>> {
    let old = load(path)?;
    let Some(new) = change.apply(&old) else {
        return Ok(None);
    };
    store(path, &new)?;
    Ok(Some(undo::Change::Tagged {
        path: path.to_path_buf(),
        old,
        new,
    }))
}

pub fn change(path: &Path, change: &Change) -> Result<Option<undo::Change>> {
    change.check()?;
    alter(path, change)
}

pub(crate) fn exchange(path: &Path, expected: &[u8], wanted: &[u8]) -> Result<()> {
    let current = load(path)?;
    if current == wanted {
        return Ok(());
    }
    if current != expected {
        return Err(Error::Invalid(format!(
            "The tags of {} have been changed since",
            path.display()
        )));
    }
    store(path, wanted)
}

fn walk(
    root: &Path,
    left_out: &dyn Fn(&Path, bool) -> bool,
    control: &Control,
    visit: &mut dyn FnMut(&Path),
) -> Result<()> {
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        control.check()?;
        let Ok(items) = fs::read_dir(&folder) else {
            continue;
        };
        for item in items.flatten() {
            control.check()?;
            let Ok(kind) = item.file_type() else {
                continue;
            };
            let path = item.path();
            if !(kind.is_dir() || kind.is_file())
                || is_virtual(&path)
                || left_out(&path, kind.is_dir())
            {
                continue;
            }
            visit(&path);
            if kind.is_dir() {
                folders.push(path);
            }
        }
    }
    Ok(())
}

pub fn look(path: &Path, tag: &str) -> Option<Entry> {
    let kind = fs::symlink_metadata(path).ok()?.file_type();
    let known = (kind.is_dir() || kind.is_file())
        && !is_virtual(path)
        && read(path).iter().any(|known| known == tag.trim());
    known.then(|| entry::read(path).ok())?
}

pub fn find(root: &Path, skip: &[PathBuf], tag: &str, control: &Control) -> Result<Vec<Entry>> {
    let tag = tag.trim();
    let reach = Reach::now();
    let left_out = |path: &Path, is_folder: bool| {
        skip.iter().any(|skipped| skipped == path) || is_folder && reach.place(path).is_some()
    };
    let mut found = Vec::new();
    walk(root, &left_out, control, &mut |path| {
        if read(path).iter().any(|known| known == tag)
            && let Ok(entry) = entry::read(path)
        {
            found.push(entry);
        }
    })?;
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

#[derive(Debug, Default)]
pub struct Changed {
    pub changes: Vec<undo::Change>,
    pub failed: Vec<(PathBuf, Error)>,
    pub cancelled: bool,
}

pub fn change_everywhere(
    root: &Path,
    others: &[PathBuf],
    change: &Change,
    control: &Control,
    report: &dyn Fn(&Progress),
) -> Result<Changed> {
    change.check()?;
    let mut changed = Changed::default();
    let mut folder = PathBuf::new();
    let mut visit = |path: &Path| {
        if let Some(parent) = path.parent()
            && parent != folder
        {
            folder = parent.to_path_buf();
            report(&Progress {
                done_items: changed.changes.len() as u64,
                current: folder.to_string_lossy().into_owned(),
                ..Progress::default()
            });
        }
        if load(path).is_err() || changed.failed.iter().any(|(known, _)| known == path) {
            return;
        }
        match alter(path, change) {
            Ok(done) => changed.changes.extend(done),
            Err(error) => changed.failed.push((path.to_path_buf(), error)),
        }
    };
    let known = others.iter().try_for_each(|path| {
        control.check()?;
        visit(path);
        Ok(())
    });
    let result = known.and_then(|()| walk(root, &|_, _| false, control, &mut visit));
    changed.cancelled = match result {
        Ok(()) => false,
        Err(Error::Cancelled) => true,
        Err(error) => return Err(error),
    };
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::PathBuf;
    use tempfile::{TempDir, tempdir};

    fn supported() -> Option<TempDir> {
        let folder = tempdir().unwrap();
        match xattr::set(folder.path(), "user.zestfiles", b"1") {
            Ok(()) => Some(folder),
            Err(_) => None,
        }
    }

    fn file(folder: &TempDir, name: &str) -> PathBuf {
        let path = folder.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "content").unwrap();
        path
    }

    fn put(path: &Path, value: impl AsRef<[u8]>) {
        xattr::set_deref(path, ATTRIBUTE, value.as_ref()).unwrap();
    }

    fn paths(changed: &Changed) -> Vec<PathBuf> {
        changed
            .changes
            .iter()
            .filter_map(|change| match change {
                undo::Change::Tagged { path, .. } => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    fn stored(path: &Path) -> Option<Vec<u8>> {
        xattr::get_deref(path, ATTRIBUTE).unwrap()
    }

    fn add(name: &str) -> Change {
        Change::Add(name.into())
    }

    fn remove(name: &str) -> Change {
        Change::Remove(name.into())
    }

    fn rename(from: &str, to: &str) -> Change {
        Change::Rename {
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn values_are_split_at_commas() {
        assert_eq!(split(b"red,to do,x"), ["red", "to do", "x"]);
        assert_eq!(split(b" red , ,blue,,red"), ["red", "blue"]);
        assert_eq!(split("größe,日本".as_bytes()), ["größe", "日本"]);
        assert!(split(b"").is_empty());
        assert_eq!(split(b"\xff"), ["\u{fffd}"]);
    }

    #[test]
    fn tags_are_stored_like_other_programs_store_them() {
        let Some(folder) = supported() else { return };
        let path = file(&folder, "a");
        assert!(read(&path).is_empty());
        for name in ["red", " to do ", "größe", "日本", "a/b", "-x"] {
            assert!(change(&path, &add(name)).unwrap().is_some());
            assert!(change(&path, &add(name)).unwrap().is_none());
        }
        assert_eq!(
            stored(&path).unwrap(),
            "red,to do,größe,日本,a/b,-x".as_bytes()
        );
        assert_eq!(read(&path), ["red", "to do", "größe", "日本", "a/b", "-x"]);
        assert_eq!(fs::read(&path).unwrap(), b"content");
        for name in read(&path) {
            assert!(change(&path, &remove(&name)).unwrap().is_some());
        }
        assert_eq!(stored(&path), None);
        assert!(change(&path, &remove("red")).unwrap().is_none());
    }

    #[test]
    fn other_tags_of_a_file_keep_every_byte() {
        let cases: [(&[u8], Change, &[u8]); 9] = [
            (b" a b ,\xff\xfe,x", add("new"), b" a b ,\xff\xfe,x,new"),
            (b" a b ,\xff\xfe,x", remove("x"), b" a b ,\xff\xfe"),
            (b"\xff, x ,y,x", remove("x"), b"\xff,y"),
            (b"line\nbreak,x", remove("x"), b"line\nbreak"),
            (b"line\nbreak,x", remove("line\nbreak"), b"x"),
            (b"a,,b,", add("c"), b"a,b,c"),
            (b"\xff,x, z ", rename("x", "y"), b"\xff,y, z "),
            (b"x,\xff,y", rename("x", "y"), b"\xff,y"),
            (b"x,\xff,x", rename("x", "y"), b"y,\xff"),
        ];
        for (before, change, after) in cases {
            let new = change.apply(before).unwrap();
            assert_eq!(new, after, "{change:?} on {before:?}");
        }
        for change in [add("x"), remove("y"), rename("y", "z"), rename("x", "x")] {
            assert_eq!(change.apply(b"a, x ,,b"), None, "{change:?}");
        }
        let Some(folder) = supported() else { return };
        let path = file(&folder, "a");
        put(&path, b"\xff, Project ,red");
        change(&path, &add("blue")).unwrap();
        change(&path, &remove("red")).unwrap();
        assert_eq!(stored(&path).unwrap(), b"\xff, Project ,blue");
        change(&path, &remove("\u{fffd}")).unwrap();
        assert_eq!(stored(&path).unwrap(), b" Project ,blue");
    }

    #[test]
    fn folders_and_links_can_be_tagged() {
        let Some(folder) = supported() else { return };
        change(folder.path(), &add("blue")).unwrap();
        assert_eq!(read(folder.path()), ["blue"]);
        let path = file(&folder, "a");
        let link = folder.path().join("link");
        symlink("a", &link).unwrap();
        change(&link, &add("green")).unwrap();
        assert_eq!(read(&path), ["green"]);
        let odd = folder.path().join(OsStr::from_bytes(b"-\xff\n"));
        fs::write(&odd, "").unwrap();
        change(&odd, &add("x")).unwrap();
        assert_eq!(read(&odd), ["x"]);
    }

    #[test]
    fn names_that_cannot_be_stored_are_refused_with_a_reason() {
        let long = "ß".repeat(128);
        let cases = [
            ("", "needs a name"),
            ("  ", "needs a name"),
            ("a,b", "comma"),
            ("a\0b", "control characters"),
            ("a\nb", "control characters"),
            (long.as_str(), "needs 256 bytes and 255"),
        ];
        let folder = supported();
        for (name, reason) in cases {
            let error = check_name(name).unwrap_err().to_string();
            assert!(error.contains(reason), "{error}");
            let Some(folder) = &folder else { continue };
            let path = file(folder, "a");
            put(&path, "keep");
            for change in [add(name), rename("keep", name)] {
                assert!(matches!(
                    super::change(&path, &change),
                    Err(Error::Invalid(_))
                ));
                let everywhere =
                    change_everywhere(folder.path(), &[], &change, &Control::default(), &|_| {});
                assert!(everywhere.is_err());
            }
            assert_eq!(read(&path), ["keep"]);
        }
        for name in [
            " to do ",
            "größe",
            "日本語",
            "عربي",
            "a/b",
            "“x”",
            "🙂",
            &long[2..],
        ] {
            assert_eq!(check_name(name).unwrap(), name.trim());
        }
    }

    #[test]
    fn a_missing_file_is_an_error() {
        let Some(folder) = supported() else { return };
        let missing = folder.path().join("missing");
        for change in [add("red"), remove("red")] {
            let error = super::change(&missing, &change).unwrap_err();
            assert!(matches!(error, Error::Io { path, .. } if path == missing));
        }
        assert!(read(&missing).is_empty());
    }

    #[test]
    fn unsupported_and_full_places_are_explained() {
        let path = Path::new("/mnt/usb/a");
        let message = |code| failure(path, io::Error::from_raw_os_error(code)).to_string();
        assert_eq!(
            message(libc::EOPNOTSUPP),
            "/mnt/usb/a: this file system does not support tags"
        );
        assert_eq!(
            message(libc::ENOSPC),
            "/mnt/usb/a: there is no room for the tags"
        );
        assert_eq!(message(libc::EACCES), "/mnt/usb/a: permission denied");
        assert_eq!(
            failure(
                Path::new("/dev/null"),
                io::Error::from_raw_os_error(libc::EPERM)
            )
            .to_string(),
            "/dev/null: only files and folders can have tags"
        );
    }

    #[test]
    fn a_file_system_without_attributes_is_named() {
        let path = Path::new("/proc/self/comm");
        assert!(read(path).is_empty());
        assert_eq!(
            change(path, &add("red")).unwrap_err().to_string(),
            "/proc/self/comm: this file system does not support tags"
        );
        assert!(change(path, &remove("red")).unwrap().is_none());
    }

    #[test]
    fn a_tag_is_changed_on_every_file_that_is_found() {
        let Some(folder) = supported() else { return };
        let Some(elsewhere) = supported() else { return };
        let deep = file(&folder, "x/y/deep");
        let near = file(&folder, "near");
        let other = file(&folder, "other");
        let known = file(&elsewhere, "known");
        let unknown = file(&elsewhere, "unknown");
        put(&deep, b"old,\xff");
        put(&near, "new,old");
        put(&other, "older,Old");
        put(&known, "old");
        put(&unknown, "old");
        let reports = std::cell::Cell::new(0);
        let run = |change: &Change| {
            let changed = change_everywhere(
                folder.path(),
                std::slice::from_ref(&known),
                change,
                &Control::default(),
                &|_| reports.set(reports.get() + 1),
            )
            .unwrap();
            assert!(changed.failed.is_empty() && !changed.cancelled);
            let mut paths = paths(&changed);
            paths.sort();
            paths
        };
        let mut all = vec![deep.clone(), near.clone(), known.clone()];
        all.sort();
        assert_eq!(run(&rename("old", "new")), all);
        assert!(reports.get() > 2);
        assert_eq!(stored(&deep).unwrap(), b"new,\xff");
        assert_eq!(read(&near), ["new"]);
        assert_eq!(read(&other), ["older", "Old"]);
        assert_eq!(read(&unknown), ["old"]);
        assert_eq!(run(&remove("new")), all);
        assert_eq!(stored(&deep).unwrap(), b"\xff");
        assert_eq!(stored(&near), None);
        assert!(run(&remove("new")).is_empty());
        let control = Control::default();
        control.cancel();
        let changed =
            change_everywhere(folder.path(), &[], &remove("Old"), &control, &|_| {}).unwrap();
        assert!(changed.cancelled && changed.changes.is_empty());
        assert_eq!(read(&other), ["older", "Old"]);
    }

    #[test]
    fn changes_can_be_undone_and_done_again() {
        let Some(folder) = supported() else { return };
        let (one, two) = (file(&folder, "one"), file(&folder, "two"));
        put(&one, b"\xff, a ,red");
        put(&two, "red");
        let control = Control::default();
        let changed = change_everywhere(folder.path(), &[], &remove("red"), &control, &|_| {});
        let record = undo::Record {
            label: "remove".into(),
            changes: changed.unwrap().changes,
        };
        assert_eq!(record.changes.len(), 2);
        let undone = undo::undo(record, &control).unwrap();
        assert!(undone.failed.is_empty());
        assert_eq!(stored(&one).unwrap(), b"\xff, a ,red");
        assert_eq!(stored(&two).unwrap(), b"red");
        put(&one, "other");
        let redone = undo::redo(undone.record, &control).unwrap();
        assert_eq!(
            redone.failed,
            [format!(
                "The tags of {} have been changed since",
                one.display()
            )]
        );
        assert_eq!(stored(&one).unwrap(), b"other");
        assert_eq!(stored(&two), None);
        assert_eq!(redone.touched, [two]);
    }

    #[test]
    fn files_that_cannot_be_changed_are_listed_once() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        let Some(folder) = supported() else { return };
        let locked = file(&folder, "locked");
        let open = file(&folder, "open");
        put(&locked, "red");
        put(&open, "red");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o444)).unwrap();
        let changed = change_everywhere(
            folder.path(),
            &[locked.clone(), open.clone()],
            &remove("red"),
            &Control::default(),
            &|_| {},
        )
        .unwrap();
        assert_eq!(paths(&changed), [open]);
        assert_eq!(changed.failed.len(), 1);
        assert_eq!(changed.failed[0].0, locked);
        assert_eq!(read(&locked), ["red"]);
    }

    #[test]
    fn colours_are_names_or_hex_values() {
        for colour in Colour::NAMED {
            assert_eq!(Colour::parse(&colour.to_string()), Some(colour));
        }
        assert_eq!(
            Colour::parse("#3daee9"),
            Some(Colour::Own(Rgba::hex(0x003d_aee9)))
        );
        assert_eq!(Colour::parse("#abc").unwrap().to_string(), "#aabbcc");
        for text in ["", "Red", "3daee9", "#3daee980", "#12345", "pink"] {
            assert_eq!(Colour::parse(text), None, "{text}");
            let error = Colour::try_from(text.to_string()).unwrap_err();
            assert!(error.contains("accent") && error.contains("#3daee9"));
        }
    }

    #[test]
    fn the_standard_tags_are_the_seven_colours() {
        let tags = Tags::default();
        let names: Vec<&str> = tags.iter().map(|tag| tag.name.as_str()).collect();
        assert_eq!(
            names,
            ["red", "orange", "yellow", "green", "blue", "purple", "grey"]
        );
        for tag in tags.iter() {
            assert_eq!(tag.colour.to_string(), tag.name);
            assert_ne!(label(&tag.name), tag.name);
        }
        assert_eq!(label("red"), "Red");
        assert_eq!(label("accent"), "accent");
        assert_eq!(label("to do"), "to do");
        assert_eq!(tags.next_colour(), Colour::Accent);
        assert_eq!(Tags(Vec::new()).next_colour(), Colour::Red);
    }

    #[test]
    fn a_name_can_be_used_once() {
        let mut tags = Tags::default();
        tags.push(Tag {
            name: "work".into(),
            colour: Colour::Blue,
        });
        for (name, instead_of, free) in [
            ("home", None, true),
            ("Work", None, true),
            ("work", None, false),
            (" work ", None, false),
            ("work", Some("work"), true),
            ("work", Some("red"), false),
            ("red", None, false),
            ("Red", None, false),
            ("Red", Some("red"), true),
            ("a,b", None, false),
        ] {
            assert_eq!(tags.check_new(name, instead_of).is_ok(), free, "{name}");
        }
        let tag = |name: &str| Tag {
            name: name.into(),
            colour: Colour::Grey,
        };
        let mut tags = Tags(vec![tag(" a "), tag("a"), tag(""), tag("x,y"), tag("b")]);
        tags.normalise();
        assert_eq!(tags, Tags(vec![tag("a"), tag("b")]));
    }

    #[test]
    fn tagged_files_are_found_at_any_depth() {
        let Some(folder) = supported() else { return };
        let deep = file(&folder, "x/y/deep");
        let near = file(&folder, "near");
        let other = file(&folder, "other");
        put(&deep, "blue,red");
        put(&near, "red");
        put(&other, "reddish,Red");
        put(&folder.path().join("x"), "red");
        symlink("near", folder.path().join("link")).unwrap();
        symlink("..", folder.path().join("x/loop")).unwrap();
        let control = Control::default();
        let paths = |tag: &str| -> Vec<PathBuf> {
            find(folder.path(), &[], tag, &control)
                .unwrap()
                .into_iter()
                .map(|entry| entry.path)
                .collect()
        };
        assert_eq!(paths("red"), [near, folder.path().join("x"), deep.clone()]);
        assert_eq!(paths("blue"), [deep]);
        let skip = [folder.path().join("x")];
        let found = find(folder.path(), &skip, "red", &control).unwrap();
        assert_eq!(found.len(), 1);
        assert!(paths("absent").is_empty());
        assert!(paths("").is_empty());
        assert!(
            find(Path::new("/no/such"), &[], "red", &control)
                .unwrap()
                .is_empty()
        );
        control.cancel();
        assert!(matches!(
            find(folder.path(), &[], "red", &control),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn unreadable_folders_are_skipped_while_searching() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        let Some(folder) = supported() else { return };
        let path = file(&folder, "open/a");
        put(&path, "red");
        let locked = folder.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let found = find(folder.path(), &[], "red", &Control::default());
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(found.unwrap().len(), 1);
    }
}
