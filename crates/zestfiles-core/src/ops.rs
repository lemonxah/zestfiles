#[cfg(test)]
mod drive_tests;
mod engine;
mod files;
mod leftovers;
#[cfg(test)]
mod loss_tests;
pub(crate) mod names;
mod question;
#[cfg(test)]
mod resume_tests;
mod windows;

pub(crate) use engine::{Engine, remove_tree, transfer_exact};
#[cfg(test)]
pub(crate) use files::relocate;
pub(crate) use files::{
    Method, RENAMED, copy_data, explain, found, is_crossing, is_mount_root, lstat, names_in,
    protect, relocated, rename_entry, status, unmovable,
};
pub use leftovers::{Leftover, clear_leftovers, is_leftover_name, leftover, put_back};
pub(crate) use leftovers::{hold, is_being_written, reserve};
pub use question::{Answered, Question, Reply};

pub(crate) use names::{Numbered, exists, fit, free, free_among, hidden, label, name_of, tidy};

use crate::drives::{Drives, Names};
use crate::trash::{Trash, TrashItem};
use crate::undo::Change;
use crate::{Control, Entry, Error, IoContext, Kind, Progress, Result};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

pub const PART_SUFFIX: &str = files::PART;
pub const OLD_SUFFIX: &str = files::OLD;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    Copy,
    Move,
    Link,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolution {
    Skip,
    Overwrite,
    OverwriteOlder,
    Merge,
    KeepBoth,
    Rename(String),
    Cancel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub resolution: Resolution,
    pub for_all: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub source: Entry,
    pub target: Entry,
    pub suggested_name: String,
    pub own: bool,
    pub kept: bool,
}

impl Conflict {
    pub fn can_merge(&self) -> bool {
        self.source.kind == Kind::Directory
            && !self.source.is_symlink()
            && self.target.kind == Kind::Directory
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnFailure {
    Skip,
    SkipAll,
    Retry,
    Cancel,
}

pub trait Observer {
    fn progress(&self, progress: &Progress);
    fn conflict(&self, conflict: &Conflict) -> Decision;
    fn failure(&self, path: &Path, error: &Error) -> OnFailure;

    fn question(&self, _: &Question) -> Answered {
        Answered::default()
    }
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub changes: Vec<Change>,
    pub targets: Vec<PathBuf>,
    pub skipped: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, Error)>,
    pub cancelled: bool,
    pub unwritten: bool,
    pub again: Vec<Again>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Again {
    pub source: PathBuf,
    pub target: Option<PathBuf>,
}

fn folder_at(path: &Path) -> Result<PathBuf> {
    let folder = tidy(path)?;
    if !fs::metadata(&folder).at(&folder)?.is_dir() {
        return Err(Error::Invalid(format!(
            "{} is not a folder",
            folder.display()
        )));
    }
    Ok(folder)
}

fn tidy_all(paths: &[PathBuf]) -> Result<Vec<PathBuf>> {
    paths.iter().map(|path| tidy(path)).collect()
}

pub fn transfer(
    kind: Transfer,
    sources: &[PathBuf],
    folder: &Path,
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    transfer_on(
        &Drives::system(),
        None,
        kind,
        sources,
        folder,
        control,
        observer,
    )
}

pub fn transfer_on(
    drives: &Drives,
    replaced: Option<&Trash>,
    kind: Transfer,
    sources: &[PathBuf],
    folder: &Path,
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    let engine = Engine::new(kind, control, observer)
        .on(drives)
        .keeping(replaced);
    transfer_with(engine, kind, sources, folder)
}

fn transfer_with(
    mut engine: Engine<'_>,
    kind: Transfer,
    sources: &[PathBuf],
    folder: &Path,
) -> Result<Outcome> {
    let folder = folder_at(folder)?;
    let mut sources = tidy_all(sources)?;
    if kind == Transfer::Move {
        sources = names::outermost(&sources);
    } else {
        let mut seen = HashSet::new();
        sources.retain(|source| seen.insert(source.clone()));
    }
    engine.transfer(&sources, &folder)?;
    Ok(engine.outcome)
}

pub fn go_on(
    drives: &Drives,
    replaced: Option<&Trash>,
    kind: Transfer,
    items: &[Again],
    folder: &Path,
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    let mut engine = Engine::new(kind, control, observer)
        .on(drives)
        .keeping(replaced);
    engine.go_on(items, &folder_at(folder)?)?;
    Ok(engine.outcome)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Missing {
    pub source: PathBuf,
    pub folder: PathBuf,
}

pub fn fill_in(
    drives: &Drives,
    replaced: Option<&Trash>,
    items: &[Missing],
    root: &Path,
    newer: bool,
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    let mut engine = Engine::new(Transfer::Copy, control, observer)
        .on(drives)
        .keeping(replaced);
    engine.fill_in(items, &folder_at(root)?, newer)?;
    Ok(engine.outcome)
}

pub(crate) fn check_largest(drives: &Drives, folder: &Path, file: &Path, size: u64) -> Result<()> {
    let limit = drives
        .place(folder)
        .and_then(|place| Some((place.largest_file()?, place.title()?)));
    match limit {
        Some((limit, title)) if size > limit => Err(Error::Invalid(format!(
            "{} is too large for {title}, a file there can have 4 GiB at most",
            label(file)
        ))),
        _ => Ok(()),
    }
}

pub fn allowed_name(drives: &Drives, folder: &Path, name: &str) -> String {
    let free = drives
        .place(folder)
        .is_none_or(|place| place.names() == Names::Free);
    if free || name_problem(name).is_none() {
        return name.to_string();
    }
    windows::replacement(OsStr::new(name))
        .to_string_lossy()
        .into_owned()
}

pub(crate) fn check_room(
    drives: &Drives,
    folder: &Path,
    needed: u64,
    control: &Control,
    observer: &dyn Observer,
) -> Result<()> {
    let mut engine = Engine::new(Transfer::Copy, control, observer).on(drives);
    engine.check_room(folder, needed)
}

pub fn write_out(
    drives: &Drives,
    folder: &Path,
    shown: Progress,
    control: &Control,
    observer: &dyn Observer,
) -> Result<bool> {
    let mut engine = Engine::new(Transfer::Copy, control, observer).on(drives);
    engine.write_out(folder, shown)
}

pub fn duplicate(
    sources: &[PathBuf],
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    duplicate_on(&Drives::system(), sources, control, observer)
}

pub fn duplicate_on(
    drives: &Drives,
    sources: &[PathBuf],
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    let mut engine = Engine::new(Transfer::Copy, control, observer).on(drives);
    engine.duplicate(&tidy_all(sources)?)?;
    Ok(engine.outcome)
}

pub fn delete(paths: &[PathBuf], control: &Control, observer: &dyn Observer) -> Result<Outcome> {
    delete_with(paths, std::env::home_dir().as_deref(), control, observer)
}

fn delete_with(
    paths: &[PathBuf],
    home: Option<&Path>,
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    let mut engine = Engine::new(Transfer::Copy, control, observer);
    engine.delete(&names::outermost(&tidy_all(paths)?), home)?;
    Ok(engine.outcome)
}

pub fn trash(paths: &[PathBuf], control: &Control, observer: &dyn Observer) -> Result<Outcome> {
    trash_with(&Trash::system(), paths, control, observer)
}

pub fn trash_with(
    trash: &Trash,
    paths: &[PathBuf],
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    let mut engine = Engine::new(Transfer::Move, control, observer);
    engine.trash(trash, &names::outermost(&tidy_all(paths)?))?;
    Ok(engine.outcome)
}

pub fn restore(items: &[TrashItem], control: &Control, observer: &dyn Observer) -> Result<Outcome> {
    restore_with(&Trash::system(), items, control, observer)
}

pub fn restore_with(
    trash: &Trash,
    items: &[TrashItem],
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    let mut engine = Engine::new(Transfer::Move, control, observer);
    engine.restore(trash, items)?;
    Ok(engine.outcome)
}

fn new_path(parent: &Path, name: &str) -> Result<PathBuf> {
    check_name(name)?;
    Ok(folder_at(parent)?.join(name))
}

fn creation(path: &Path, error: io::Error) -> Error {
    if error.kind() == io::ErrorKind::AlreadyExists {
        return Error::Exists(path.to_path_buf());
    }
    files::explain_new(path.parent().unwrap_or(path), &label(path), error)
}

pub fn create_folder(parent: &Path, name: &str) -> Result<(PathBuf, Change)> {
    let path = new_path(parent, name)?;
    fs::create_dir(&path).map_err(|error| creation(&path, error))?;
    Ok((path.clone(), Change::Created(path)))
}

pub fn create_file(
    parent: &Path,
    name: &str,
    template: Option<&Path>,
) -> Result<(PathBuf, Change)> {
    let path = new_path(parent, name)?;
    if exists(&path) {
        return Err(Error::Exists(path));
    }
    let Some(template) = template else {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|error| creation(&path, error))?;
        return Ok((path.clone(), Change::Created(path)));
    };
    let template = template.canonicalize().at(template)?;
    let (input, metadata) = files::open_source(&template)?;
    let part = write_part(&path, metadata.mode() & 0o777 | 0o600, |output| {
        files::copy_data(
            &input,
            output,
            &template,
            files::Method::Clone,
            &Control::new(),
            &mut |_| {},
        )
    })?;
    relocated(&part.path, &path)?;
    part.keep();
    Ok((path.clone(), Change::Created(path)))
}

fn write_part(
    path: &Path,
    mode: u32,
    fill: impl FnOnce(&mut fs::File) -> Result<()>,
) -> Result<files::Part> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    let hidden = names::hidden(folder, name_of(path)?, files::PART);
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&hidden)
        .map_err(|error| creation(path, error))?;
    let part = files::Part::claimed(hidden);
    fill(&mut output)?;
    Ok(part)
}

pub fn write_new_file(parent: &Path, name: &str, contents: &[u8]) -> Result<(PathBuf, Change)> {
    receive(parent, name, |output, wanted| {
        output
            .write_all(contents)
            .map_err(|error| explain(wanted, error))?;
        Ok(name.to_string())
    })
}

pub(crate) fn receive(
    parent: &Path,
    name: &str,
    fill: impl FnOnce(&mut fs::File, &Path) -> Result<String>,
) -> Result<(PathBuf, Change)> {
    let wanted = new_path(parent, name)?;
    let folder = wanted.parent().unwrap_or(Path::new("/"));
    let mut name = String::new();
    let part = write_part(&wanted, 0o666, |output| {
        name = fill(output, &wanted)?;
        check_name(&name)
    })?;
    loop {
        let path = folder.join(free(folder, OsStr::new(&name), false));
        match relocated(&part.path, &path) {
            Err(Error::Exists(_)) => {}
            Err(error) => return Err(error),
            Ok(()) => {
                part.keep();
                return Ok((path.clone(), Change::Created(path)));
            }
        }
    }
}

pub fn rename(path: &Path, name: &str) -> Result<(PathBuf, Change)> {
    check_name(name)?;
    let from = tidy(path)?;
    let Some(folder) = from.parent() else {
        return Err(Error::Invalid("The root folder cannot be renamed".into()));
    };
    let to = folder.join(name);
    lstat(&from).at(&from)?;
    rename_entry(&from, &to).map_err(|error| match error {
        Error::Io { source, .. } if source.kind() == io::ErrorKind::InvalidInput => {
            files::explain_new(folder, name, source)
        }
        error => error,
    })?;
    let change = Change::Moved {
        from,
        to: to.clone(),
    };
    Ok((to, change))
}

pub fn folder_from_selection(
    parent: &Path,
    name: &str,
    sources: &[PathBuf],
    control: &Control,
    observer: &dyn Observer,
) -> Result<Outcome> {
    let (folder, created) = create_folder(parent, name)?;
    let result = transfer(Transfer::Move, sources, &folder, control, observer);
    let used = sources.is_empty()
        || matches!(&result, Ok(outcome) if !outcome.changes.is_empty())
        || fs::remove_dir(&folder).is_err();
    let mut outcome = result?;
    outcome.targets.clear();
    if used {
        outcome.changes.insert(0, created);
        outcome.targets.push(folder);
    }
    Ok(outcome)
}

pub fn check_name(name: &str) -> Result<()> {
    names::check(name)
}

pub fn name_problem(name: &str) -> Option<String> {
    windows::problem(std::ffi::OsStr::new(name))
}

pub fn free_name(folder: &Path, name: &str) -> String {
    names::free_text(folder, name)
}

pub fn free_name_among(name: &str, entries: &[crate::entry::Entry]) -> String {
    let find = |name: &OsStr| {
        entries
            .iter()
            .find(|entry| entry.path.file_name() == Some(name))
    };
    let is_folder = find(OsStr::new(name)).is_some_and(|entry| entry.is_dir());
    names::free_among(OsStr::new(name), is_folder, &|name| find(name).is_some())
        .to_string_lossy()
        .into_owned()
}

#[cfg(test)]
mod tests {
    use super::files::Method;
    use super::*;

    #[test]
    fn a_free_name_among_known_entries_is_the_one_on_the_disk() {
        let folder = tempdir().unwrap();
        for name in ["New folder", "New folder (2)", "b"] {
            fs::create_dir(folder.path().join(name)).unwrap();
        }
        fs::write(folder.path().join("New file.txt"), "").unwrap();
        let entries = crate::entry::list(folder.path(), &Control::default()).unwrap();
        for name in ["New folder", "New file.txt", "c", "b"] {
            assert_eq!(
                free_name_among(name, &entries),
                free_name(folder.path(), name)
            );
        }
        assert_eq!(free_name_among("New folder", &entries), "New folder (3)");
        assert_eq!(free_name_among("New folder", &[]), "New folder");
    }
    use rustix::fs::{AtFlags, CWD, Timespec, Timestamps};
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt, symlink};
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};
    use tempfile::{TempDir, tempdir};

    type Watch = Box<dyn Fn(&Progress)>;
    type Handler = Box<dyn Fn(&Path, &Error) -> OnFailure>;

    #[derive(Default)]
    struct Script {
        decisions: RefCell<VecDeque<Decision>>,
        conflicts: RefCell<Vec<Conflict>>,
        failures: RefCell<Vec<(PathBuf, String)>>,
        progress: RefCell<Vec<Progress>>,
        on_failure: Option<Handler>,
        on_progress: Option<Watch>,
    }

    impl Script {
        fn answers(answers: impl IntoIterator<Item = (Resolution, bool)>) -> Self {
            Self {
                decisions: RefCell::new(
                    answers
                        .into_iter()
                        .map(|(resolution, for_all)| Decision {
                            resolution,
                            for_all,
                        })
                        .collect(),
                ),
                ..Self::default()
            }
        }

        fn one(resolution: Resolution) -> Self {
            Self::answers([(resolution, false)])
        }

        fn failing(handler: impl Fn(&Path, &Error) -> OnFailure + 'static) -> Self {
            Self {
                on_failure: Some(Box::new(handler)),
                ..Self::default()
            }
        }

        fn watching(watch: impl Fn(&Progress) + 'static) -> Self {
            Self {
                on_progress: Some(Box::new(watch)),
                ..Self::default()
            }
        }

        fn asked(&self) -> usize {
            self.conflicts.borrow().len()
        }
    }

    impl Observer for Script {
        fn progress(&self, progress: &Progress) {
            self.progress.borrow_mut().push(progress.clone());
            if let Some(watch) = &self.on_progress {
                watch(progress);
            }
        }

        fn conflict(&self, conflict: &Conflict) -> Decision {
            self.conflicts.borrow_mut().push(conflict.clone());
            self.decisions
                .borrow_mut()
                .pop_front()
                .unwrap_or_else(|| panic!("unexpected conflict: {conflict:?}"))
        }

        fn failure(&self, path: &Path, error: &Error) -> OnFailure {
            self.failures
                .borrow_mut()
                .push((path.to_path_buf(), error.to_string()));
            match &self.on_failure {
                Some(handler) => handler(path, error),
                None => panic!("unexpected failure: {}: {error}", path.display()),
            }
        }
    }

    struct Place {
        _root: TempDir,
        from: PathBuf,
        to: PathBuf,
    }

    fn place() -> Place {
        let root = tempdir().unwrap();
        let base = root.path().canonicalize().unwrap();
        let (from, to) = (base.join("from"), base.join("to"));
        fs::create_dir(&from).unwrap();
        fs::create_dir(&to).unwrap();
        Place {
            _root: root,
            from,
            to,
        }
    }

    fn write(path: impl AsRef<Path>, text: &str) -> PathBuf {
        let path = path.as_ref();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
        path.to_path_buf()
    }

    fn text(path: impl AsRef<Path>) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn names(folder: impl AsRef<Path>) -> Vec<String> {
        names_in(folder.as_ref())
            .unwrap()
            .into_iter()
            .map(|name| name.to_string_lossy().into_owned())
            .collect()
    }

    fn mode(path: impl AsRef<Path>) -> u32 {
        lstat(path.as_ref()).unwrap().mode() & 0o7777
    }

    fn chmod(path: impl AsRef<Path>, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn at(tv_sec: i64, tv_nsec: i64) -> Timespec {
        Timespec { tv_sec, tv_nsec }
    }

    fn set_file_times(
        path: impl AsRef<Path>,
        last_access: Timespec,
        last_modification: Timespec,
    ) -> rustix::io::Result<()> {
        let times = Timestamps {
            last_access,
            last_modification,
        };
        rustix::fs::utimensat(CWD, path.as_ref(), &times, AtFlags::SYMLINK_NOFOLLOW)
    }

    fn is_root() -> bool {
        rustix::process::geteuid().is_root()
    }

    fn run(kind: Transfer, sources: &[&Path], folder: &Path, observer: &dyn Observer) -> Outcome {
        let sources: Vec<PathBuf> = sources.iter().map(|path| path.to_path_buf()).collect();
        transfer(kind, &sources, folder, &Control::new(), observer).unwrap()
    }

    fn carry(sources: &[&Path], folder: &Path, observer: &dyn Observer) -> Outcome {
        carry_under(&Control::new(), sources, folder, observer)
    }

    fn carry_under(
        control: &Control,
        sources: &[&Path],
        folder: &Path,
        observer: &dyn Observer,
    ) -> Outcome {
        let sources: Vec<PathBuf> = sources.iter().map(|path| path.to_path_buf()).collect();
        let engine = Engine::new(Transfer::Move, control, observer)
            .without_renames()
            .reporting_always();
        transfer_with(engine, Transfer::Move, &sources, folder).unwrap()
    }

    fn copied(from: impl Into<PathBuf>, to: impl Into<PathBuf>) -> Change {
        Change::Copied {
            from: from.into(),
            to: to.into(),
        }
    }

    fn moved(from: impl Into<PathBuf>, to: impl Into<PathBuf>) -> Change {
        Change::Moved {
            from: from.into(),
            to: to.into(),
        }
    }

    fn assert_clean(outcome: &Outcome) {
        assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
        assert!(outcome.skipped.is_empty(), "{:?}", outcome.skipped);
        assert!(!outcome.cancelled);
    }

    fn odd_names() -> Vec<OsString> {
        vec![
            OsString::from_vec(b"bad \xff\xfe name.txt".to_vec()),
            "two\nlines".into(),
            "-rf".into(),
            "it's \"quoted\" $HOME `x`".into(),
            "  spaces  ".into(),
            "\u{1F980} \u{e9}.txt".into(),
        ]
    }

    #[test]
    fn names_are_checked() {
        for good in ["a", ".hidden", "a b", "-x", "...", "\n", &"x".repeat(255)] {
            assert!(check_name(good).is_ok(), "{good:?}");
        }
        for (bad, message) in [
            ("", "The name is empty"),
            (".", "The names . and .. are reserved"),
            ("..", "The names . and .. are reserved"),
            ("a/b", "A name cannot contain /"),
            ("/", "A name cannot contain /"),
            ("a\0b", "A name cannot contain a NUL character"),
            (&"\u{e9}".repeat(128), "The name is longer than 255 bytes"),
        ] {
            assert_eq!(check_name(bad).unwrap_err().to_string(), message);
        }
    }

    #[test]
    fn free_names_count_up_and_keep_extensions() {
        for (name, next) in [
            ("photo.jpg", "photo (2).jpg"),
            ("archive.tar.gz", "archive (2).tar.gz"),
            ("Archive.TAR.ZST", "Archive (2).TAR.ZST"),
            (".tar.gz", ".tar (2).gz"),
            (".bashrc", ".bashrc (2)"),
            (".config.json", ".config (2).json"),
            ("..odd", "..odd (2)"),
            ("README", "README (2)"),
            ("ends.", "ends. (2)"),
            ("a.b.c", "a.b (2).c"),
            ("Mr. Smith notes", "Mr. Smith notes (2)"),
            ("photo (2).jpg", "photo (3).jpg"),
            ("photo (9).jpg", "photo (10).jpg"),
            ("photo (1).jpg", "photo (2).jpg"),
            ("photo (0).jpg", "photo (0) (2).jpg"),
            ("Report (2024).pdf", "Report (2024) (2).pdf"),
            ("photo (x).jpg", "photo (x) (2).jpg"),
            (" (2)", " (2) (2)"),
            ("()", "() (2)"),
        ] {
            let folder = tempdir().unwrap();
            assert_eq!(free_name(folder.path(), name), name);
            write(folder.path().join(name), "");
            assert_eq!(free_name(folder.path(), name), next);
        }
    }

    #[test]
    fn free_names_skip_taken_numbers_and_broken_links() {
        let folder = tempdir().unwrap();
        let folder = folder.path();
        write(folder.join("a.txt"), "");
        write(folder.join("a (2).txt"), "");
        symlink("/nowhere", folder.join("a (3).txt")).unwrap();
        assert_eq!(free_name(folder, "a.txt"), "a (4).txt");
        assert_eq!(free_name(&folder.join("missing"), "a.txt"), "a.txt");
    }

    #[test]
    fn free_names_treat_folders_without_extensions() {
        let folder = tempdir().unwrap();
        fs::create_dir(folder.path().join("v1.2")).unwrap();
        assert_eq!(free_name(folder.path(), "v1.2"), "v1.2 (2)");
    }

    #[test]
    fn free_names_stay_within_the_limit_on_character_borders() {
        let folder = tempdir().unwrap();
        let long = format!("{}.txt", "\u{e9}".repeat(125));
        assert_eq!(long.len(), 254);
        write(folder.path().join(&long), "");
        let next = free_name(folder.path(), &long);
        assert!(next.len() <= 255 && next.len() >= 252, "{}", next.len());
        assert!(next.ends_with("\u{e9} (2).txt"));
        write(folder.path().join(&next), "");
        assert!(free_name(folder.path(), &long).ends_with("\u{e9} (3).txt"));
        let huge = format!("{}.txt", "x".repeat(400));
        assert_eq!(free_name(folder.path(), &huge).len(), 255);
    }

    #[test]
    fn free_names_keep_bytes_that_are_not_text() {
        let folder = tempdir().unwrap();
        let name = OsString::from_vec(b"\xff.txt".to_vec());
        fs::write(folder.path().join(&name), "").unwrap();
        assert_eq!(
            free(folder.path(), &name, false),
            OsString::from_vec(b"\xff (2).txt".to_vec())
        );
    }

    #[test]
    fn hidden_part_names_are_free_and_fit() {
        let folder = tempdir().unwrap();
        let folder = folder.path();
        let first = names::hidden(folder, OsStr::new("a.txt"), PART_SUFFIX);
        assert_eq!(first, folder.join(".a.txt.zestfiles-part"));
        fs::write(&first, "").unwrap();
        assert_eq!(
            names::hidden(folder, OsStr::new("a.txt"), PART_SUFFIX),
            folder.join(".a.txt.2.zestfiles-part")
        );
        let long = names::hidden(folder, OsStr::new(&"x".repeat(255)), OLD_SUFFIX);
        assert_eq!(long.file_name().unwrap().len(), 255);
        fs::write(long, "").unwrap();
    }

    #[test]
    fn copies_a_file_with_its_attributes() {
        let place = place();
        let source = write(place.from.join("a.txt"), "hello");
        let has_xattr = xattr::set(&source, "user.origin", b"here").is_ok();
        chmod(&source, 0o440);
        let (read, modified) = (at(1_000_000, 123), at(2_000_000, 456_789_012));
        set_file_times(&source, read, modified).unwrap();
        let observer = Script::default();
        let outcome = run(Transfer::Copy, &[&source], &place.to, &observer);
        let target = place.to.join("a.txt");
        assert_clean(&outcome);
        assert_eq!(outcome.changes, [copied(&source, &target)]);
        assert_eq!(outcome.targets, std::slice::from_ref(&target));
        let metadata = lstat(&target).unwrap();
        assert_eq!(text(&target), "hello");
        assert_eq!(mode(&target), 0o440);
        assert_eq!(at(metadata.mtime(), metadata.mtime_nsec()), modified);
        assert_eq!(at(metadata.atime(), metadata.atime_nsec()), read);
        if has_xattr {
            assert_eq!(
                xattr::get(&target, "user.origin").unwrap().as_deref(),
                Some(&b"here"[..])
            );
        }
        assert_eq!(names(&place.to), ["a.txt"]);
        assert_eq!(text(&source), "hello");
    }

    #[test]
    fn copies_a_tree_with_links_fifos_and_locked_folders() {
        let place = place();
        let tree = place.from.join("tree");
        write(tree.join("sub/deep/file"), "deep");
        write(tree.join("empty"), "");
        fs::create_dir(tree.join("nothing")).unwrap();
        symlink("sub/deep", tree.join("inner")).unwrap();
        symlink("/no/such/place", tree.join("broken")).unwrap();
        set_file_times(tree.join("broken"), at(5, 0), at(7, 0)).unwrap();
        rustix::fs::mknodat(
            rustix::fs::CWD,
            tree.join("pipe"),
            rustix::fs::FileType::Fifo,
            rustix::fs::Mode::from_raw_mode(0o640),
            0,
        )
        .unwrap();
        let old = at(1_234_567, 0);
        set_file_times(tree.join("sub/deep"), old, old).unwrap();
        chmod(tree.join("sub/deep"), 0o555);
        chmod(tree.join("sub"), 0o500);
        let outcome = run(Transfer::Copy, &[&tree], &place.to, &Script::default());
        assert_clean(&outcome);
        let copy = place.to.join("tree");
        assert_eq!(outcome.changes, [copied(&tree, &copy)]);
        assert_eq!(names(&copy), names(&tree));
        assert_eq!(text(copy.join("sub/deep/file")), "deep");
        assert_eq!(
            fs::read_link(copy.join("inner")).unwrap(),
            Path::new("sub/deep")
        );
        assert_eq!(
            fs::read_link(copy.join("broken")).unwrap(),
            Path::new("/no/such/place")
        );
        assert_eq!(lstat(&copy.join("broken")).unwrap().mtime(), 7);
        assert!(lstat(&copy.join("pipe")).unwrap().file_type().is_fifo());
        assert_eq!(mode(copy.join("pipe")), 0o640);
        assert_eq!(mode(copy.join("sub/deep")), 0o555);
        assert_eq!(mode(copy.join("sub")), 0o500);
        assert_eq!(lstat(&copy.join("sub/deep")).unwrap().mtime(), 1_234_567);
        for base in [&tree, &copy] {
            chmod(base.join("sub"), 0o700);
            chmod(base.join("sub/deep"), 0o700);
        }
    }

    #[test]
    fn copies_and_moves_names_that_are_not_plain_text() {
        let place = place();
        for name in odd_names() {
            fs::write(place.from.join(&name), name.as_encoded_bytes()).unwrap();
        }
        let sources: Vec<PathBuf> = odd_names()
            .iter()
            .map(|name| place.from.join(name))
            .collect();
        let control = Control::new();
        let outcome = transfer(
            Transfer::Copy,
            &sources,
            &place.to,
            &control,
            &Script::default(),
        )
        .unwrap();
        assert_clean(&outcome);
        for name in odd_names() {
            assert_eq!(
                fs::read(place.to.join(&name)).unwrap(),
                name.as_encoded_bytes()
            );
        }
        let outcome = transfer(
            Transfer::Move,
            &sources,
            &place.to,
            &control,
            &Script::answers([(Resolution::KeepBoth, true)]),
        )
        .unwrap();
        assert_clean(&outcome);
        assert!(names(&place.from).is_empty());
        assert_eq!(names(&place.to).len(), odd_names().len() * 2);
        let bad = OsString::from_vec(b"bad \xff\xfe name (2).txt".to_vec());
        assert!(exists(&place.to.join(bad)));
    }

    #[test]
    fn sockets_are_reported_and_the_rest_is_copied() {
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("a"), "a");
        let _listener = UnixListener::bind(tree.join("s")).unwrap();
        let observer = Script::failing(|_, _| OnFailure::Skip);
        let outcome = run(Transfer::Copy, &[&tree], &place.to, &observer);
        assert_eq!(outcome.failed.len(), 1);
        assert_eq!(outcome.failed[0].0, tree.join("s"));
        assert_eq!(
            outcome.failed[0].1.to_string(),
            "s is a socket and cannot be copied"
        );
        assert_eq!(outcome.changes, [copied(&tree, place.to.join("t"))]);
        assert_eq!(names(place.to.join("t")), ["a"]);
    }

    #[test]
    fn devices_are_refused() {
        let place = place();
        let observer = Script::failing(|_, _| OnFailure::Skip);
        let outcome = run(
            Transfer::Copy,
            &[Path::new("/dev/null")],
            &place.to,
            &observer,
        );
        assert_eq!(
            outcome.failed[0].1.to_string(),
            "null is a device and cannot be copied"
        );
        assert!(names(&place.to).is_empty());
    }

    #[test]
    fn every_copy_method_gives_the_same_bytes() {
        let folder = tempdir().unwrap();
        for size in [0usize, 1, 4095, 4096, 1_048_576, 1_048_577, 2_500_000] {
            let bytes: Vec<u8> = (0..size).map(|at| (at * 31 % 251) as u8).collect();
            let source = folder.path().join("source");
            fs::write(&source, &bytes).unwrap();
            for method in [Method::Clone, Method::Range, Method::Plain] {
                let target = folder.path().join("target");
                let input = fs::File::open(&source).unwrap();
                let output = fs::File::create(&target).unwrap();
                let mut total = 0;
                files::copy_data(
                    &input,
                    &output,
                    &source,
                    method,
                    &Control::new(),
                    &mut |bytes| total += bytes,
                )
                .unwrap();
                assert_eq!(fs::read(&target).unwrap(), bytes);
                assert_eq!(total, size as u64);
            }
        }
    }

    #[test]
    fn holes_stay_holes() {
        let folder = tempdir().unwrap();
        let source = folder.path().join("source");
        let size = 64 * 1024 * 1024;
        {
            use std::os::unix::fs::FileExt;
            let file = fs::File::create(&source).unwrap();
            file.set_len(size).unwrap();
            file.write_all_at(b"middle", 20 * 1024 * 1024).unwrap();
        }
        if lstat(&source).unwrap().blocks() * 512 >= size {
            return;
        }
        for method in [Method::Range, Method::Plain] {
            let target = folder.path().join("target");
            let input = fs::File::open(&source).unwrap();
            let output = fs::File::create(&target).unwrap();
            let mut total = 0;
            files::copy_data(
                &input,
                &output,
                &source,
                method,
                &Control::new(),
                &mut |bytes| total += bytes,
            )
            .unwrap();
            let metadata = lstat(&target).unwrap();
            assert_eq!((metadata.len(), total), (size, size));
            assert!(metadata.blocks() * 512 < 8 * 1024 * 1024);
            use std::os::unix::fs::FileExt;
            let mut found = [0; 8];
            fs::File::open(&target)
                .unwrap()
                .read_exact_at(&mut found, 20 * 1024 * 1024)
                .unwrap();
            assert_eq!(&found, b"middle\0\0");
        }
    }

    #[test]
    fn files_that_report_no_size_are_read_to_the_end() {
        let place = place();
        let outcome = run(
            Transfer::Copy,
            &[Path::new("/proc/version")],
            &place.to,
            &Script::default(),
        );
        assert_clean(&outcome);
        assert_eq!(text(place.to.join("version")), text("/proc/version"));
    }

    #[test]
    fn cancelling_stops_within_one_chunk() {
        let folder = tempdir().unwrap();
        let source = folder.path().join("source");
        let size = 12 * 1024 * 1024;
        fs::write(&source, vec![7u8; size]).unwrap();
        for method in [Method::Range, Method::Plain] {
            let control = Control::new();
            let input = fs::File::open(&source).unwrap();
            let output = fs::File::create(folder.path().join("target")).unwrap();
            let mut total = 0;
            let result =
                files::copy_data(&input, &output, &source, method, &control, &mut |bytes| {
                    total += bytes;
                    control.cancel();
                });
            assert!(matches!(result, Err(Error::Cancelled)));
            assert!(total > 0 && total <= 8 * 1024 * 1024, "{total}");
        }
    }

    #[test]
    fn a_cancelled_copy_leaves_no_partial_items() {
        let place = place();
        let first = write(place.from.join("a"), "a");
        let tree = place.from.join("tree");
        for number in 0..20 {
            write(tree.join(format!("sub/{number}")), "x");
        }
        let control = Control::new();
        let other = control.clone();
        let observer = Script::watching(move |progress| {
            if progress.done_items == 8 {
                other.cancel();
            }
        });
        let engine = Engine::new(Transfer::Copy, &control, &observer).reporting_always();
        let sources = [first.clone(), tree.clone()];
        let outcome = transfer_with(engine, Transfer::Copy, &sources, &place.to).unwrap();
        assert!(outcome.cancelled);
        assert_eq!(outcome.changes, [copied(&first, place.to.join("a"))]);
        assert_eq!(outcome.targets, [place.to.join("a")]);
        assert_eq!(names(&place.to), ["a"]);
        assert_eq!(names(tree.join("sub")).len(), 20);
    }

    #[test]
    fn a_cancelled_overwrite_keeps_the_old_target() {
        let place = place();
        let source = write(place.from.join("a"), "new and longer");
        write(place.to.join("a"), "old");
        let control = Control::new();
        let other = control.clone();
        let mut observer = Script::one(Resolution::Overwrite);
        observer.on_progress = Some(Box::new(move |progress| {
            if progress.done_bytes > 0 {
                other.cancel();
            }
        }));
        let engine = Engine::new(Transfer::Copy, &control, &observer)
            .reporting_always()
            .with_method(Method::Plain);
        let outcome = transfer_with(engine, Transfer::Copy, &[source], &place.to).unwrap();
        assert!(outcome.cancelled);
        assert!(outcome.changes.is_empty());
        assert_eq!(names(&place.to), ["a"]);
        assert_eq!(text(place.to.join("a")), "old");
    }

    #[test]
    fn a_paused_copy_waits() {
        let place = place();
        let source = write(place.from.join("a"), "a");
        let control = Control::new();
        control.pause();
        let other = control.clone();
        let to = place.to.clone();
        let worker = std::thread::spawn(move || {
            transfer(Transfer::Copy, &[source], &to, &other, &Script::default())
                .unwrap()
                .changes
                .len()
        });
        std::thread::sleep(Duration::from_millis(40));
        assert!(!worker.is_finished());
        assert!(names(&place.to).is_empty());
        control.resume();
        assert_eq!(worker.join().unwrap(), 1);
        assert_eq!(names(&place.to), ["a"]);
    }

    #[test]
    fn progress_starts_at_zero_and_ends_complete() {
        let place = place();
        let tree = place.from.join("tree");
        write(tree.join("a"), "12345");
        write(tree.join("b/c"), "1234567");
        symlink("a", tree.join("l")).unwrap();
        let single = write(place.from.join("single"), "123");
        let observer = Script::default();
        run(Transfer::Copy, &[&tree, &single], &place.to, &observer);
        let seen = observer.progress.borrow();
        let (first, last) = (seen.first().unwrap(), seen.last().unwrap());
        assert_eq!((first.done_items, first.done_bytes), (0, 0));
        assert_eq!((first.total_items, first.total_bytes), (6, 15));
        assert_eq!((last.done_items, last.done_bytes), (6, 15));
        assert_eq!((last.total_items, last.total_bytes), (6, 15));
        assert_eq!(last.fraction(), 1.0);
    }

    #[test]
    fn progress_never_goes_back_or_over_the_total() {
        let place = place();
        let tree = place.from.join("tree");
        for number in 0..30 {
            write(tree.join(format!("{}/{number}", number % 4)), "data");
        }
        let observer = Script::default();
        let control = Control::new();
        let engine = Engine::new(Transfer::Copy, &control, &observer).reporting_always();
        transfer_with(engine, Transfer::Copy, &[tree], &place.to).unwrap();
        let seen = observer.progress.borrow();
        assert!(seen.len() > 30);
        let working: Vec<&Progress> = seen
            .iter()
            .skip_while(|progress| progress.total_items == 0)
            .collect();
        for pair in working.windows(2) {
            assert!(pair[0].done_items <= pair[1].done_items);
            assert!(pair[0].done_bytes <= pair[1].done_bytes);
            assert!(pair[1].done_items <= pair[1].total_items);
            assert!(pair[1].done_bytes <= pair[1].total_bytes);
        }
        assert!(seen.iter().any(|progress| progress.current == "17"));
    }

    #[test]
    fn progress_is_throttled() {
        let place = place();
        let tree = place.from.join("tree");
        for number in 0..400 {
            write(tree.join(number.to_string()), "");
        }
        let observer = Script::default();
        let started = Instant::now();
        run(Transfer::Copy, &[&tree], &place.to, &observer);
        let most = started.elapsed().as_millis() / 50 + 3;
        assert!(observer.progress.borrow().len() as u128 <= most);
    }

    #[test]
    fn nothing_to_do_is_fine() {
        let place = place();
        for kind in [Transfer::Copy, Transfer::Move, Transfer::Link] {
            let outcome = run(kind, &[], &place.to, &Script::default());
            assert_clean(&outcome);
            assert!(outcome.changes.is_empty() && outcome.targets.is_empty());
        }
    }

    #[test]
    fn the_target_must_be_a_folder() {
        let place = place();
        let file = write(place.from.join("a"), "a");
        let control = Control::new();
        let sources = [file.clone()];
        let result = transfer(
            Transfer::Copy,
            &sources,
            &file,
            &control,
            &Script::default(),
        );
        assert!(result.unwrap_err().to_string().ends_with("is not a folder"));
        let missing = place.to.join("missing");
        let result = transfer(
            Transfer::Copy,
            &sources,
            &missing,
            &control,
            &Script::default(),
        );
        assert!(matches!(result, Err(Error::Io { .. })));
    }

    #[test]
    fn skipping_a_file_conflict_keeps_both_sides() {
        for kind in [Transfer::Copy, Transfer::Move, Transfer::Link] {
            let place = place();
            let source = write(place.from.join("a.txt"), "new");
            let target = write(place.to.join("a.txt"), "old");
            let observer = Script::one(Resolution::Skip);
            let outcome = run(kind, &[&source], &place.to, &observer);
            assert_eq!(outcome.skipped, std::slice::from_ref(&source));
            assert!(outcome.changes.is_empty() && outcome.targets.is_empty());
            assert!(!outcome.cancelled);
            assert_eq!((text(&source), text(&target)), ("new".into(), "old".into()));
            let asked = observer.conflicts.borrow();
            assert_eq!(asked[0].source.path, source);
            assert_eq!(asked[0].target.path, target);
            assert_eq!(asked[0].suggested_name, "a (2).txt");
            assert!(!asked[0].can_merge());
        }
    }

    #[test]
    fn overwriting_a_file_replaces_it() {
        for kind in [Transfer::Copy, Transfer::Move] {
            let place = place();
            let source = write(place.from.join("a"), "new");
            let target = write(place.to.join("a"), "old");
            let outcome = run(
                kind,
                &[&source],
                &place.to,
                &Script::one(Resolution::Overwrite),
            );
            assert_clean(&outcome);
            assert_eq!(outcome.targets, std::slice::from_ref(&target));
            assert_eq!(text(&target), "new");
            assert_eq!(names(&place.to), ["a"]);
            assert_eq!(exists(&source), kind == Transfer::Copy);
        }
    }

    #[test]
    fn overwriting_a_link_replaces_the_link_and_not_what_it_points_to() {
        let place = place();
        let precious = write(place.from.join("precious"), "precious");
        let source = write(place.from.join("a"), "new");
        symlink(&precious, place.to.join("a")).unwrap();
        let outcome = run(
            Transfer::Copy,
            &[&source],
            &place.to,
            &Script::one(Resolution::Overwrite),
        );
        assert_clean(&outcome);
        assert_eq!(text(&precious), "precious");
        assert!(lstat(&place.to.join("a")).unwrap().is_file());
        assert_eq!(text(place.to.join("a")), "new");
    }

    #[test]
    fn overwriting_a_hard_link_of_the_source_is_safe() {
        for kind in [Transfer::Copy, Transfer::Move] {
            let place = place();
            let source = write(place.from.join("a"), "same");
            fs::hard_link(&source, place.to.join("a")).unwrap();
            let outcome = run(
                kind,
                &[&source],
                &place.to,
                &Script::one(Resolution::Overwrite),
            );
            assert_clean(&outcome);
            assert_eq!(text(place.to.join("a")), "same");
            assert_eq!(exists(&source), kind == Transfer::Copy);
        }
    }

    #[test]
    fn overwrite_older_compares_times() {
        let place = place();
        let (old, new) = (at(100, 0), at(200, 0));
        let fresh = write(place.from.join("fresh"), "source");
        let stale = write(place.from.join("stale"), "source");
        let equal = write(place.from.join("equal"), "source");
        for name in ["fresh", "stale", "equal"] {
            write(place.to.join(name), "target");
        }
        set_file_times(&fresh, new, new).unwrap();
        set_file_times(place.to.join("fresh"), old, old).unwrap();
        set_file_times(&stale, old, old).unwrap();
        set_file_times(place.to.join("stale"), new, new).unwrap();
        set_file_times(&equal, new, new).unwrap();
        set_file_times(place.to.join("equal"), new, new).unwrap();
        let observer = Script::answers([(Resolution::OverwriteOlder, true)]);
        let outcome = run(
            Transfer::Copy,
            &[&fresh, &stale, &equal],
            &place.to,
            &observer,
        );
        assert_eq!(observer.asked(), 1);
        assert_eq!(outcome.skipped, [stale, equal]);
        assert_eq!(text(place.to.join("fresh")), "source");
        assert_eq!(text(place.to.join("stale")), "target");
        assert_eq!(text(place.to.join("equal")), "target");
    }

    #[test]
    fn keep_both_picks_a_free_name() {
        for kind in [Transfer::Copy, Transfer::Move] {
            let place = place();
            let source = write(place.from.join("a.txt"), "new");
            write(place.to.join("a.txt"), "old");
            write(place.to.join("a (2).txt"), "older");
            let outcome = run(
                kind,
                &[&source],
                &place.to,
                &Script::one(Resolution::KeepBoth),
            );
            assert_clean(&outcome);
            assert_eq!(outcome.targets, [place.to.join("a (3).txt")]);
            assert_eq!(text(place.to.join("a (3).txt")), "new");
            assert_eq!(text(place.to.join("a.txt")), "old");
            assert_eq!(text(place.to.join("a (2).txt")), "older");
        }
    }

    #[test]
    fn renaming_asks_again_while_the_name_is_taken() {
        let place = place();
        let source = write(place.from.join("a"), "new");
        write(place.to.join("a"), "1");
        write(place.to.join("b"), "2");
        let observer = Script::answers([
            (Resolution::Rename("b".into()), true),
            (Resolution::Rename("c".into()), true),
        ]);
        let outcome = run(Transfer::Copy, &[&source], &place.to, &observer);
        assert_clean(&outcome);
        assert_eq!(observer.asked(), 2);
        assert_eq!(
            observer.conflicts.borrow()[1].target.path,
            place.to.join("b")
        );
        assert_eq!(outcome.changes, [copied(&source, place.to.join("c"))]);
        assert_eq!(text(place.to.join("c")), "new");
        assert_eq!(text(place.to.join("b")), "2");
    }

    #[test]
    fn renaming_to_a_bad_name_is_a_failure_that_can_be_retried() {
        let place = place();
        let source = write(place.from.join("a"), "new");
        write(place.to.join("a"), "old");
        let mut observer = Script::answers([
            (Resolution::Rename("x/y".into()), false),
            (Resolution::Rename("z".into()), false),
        ]);
        observer.on_failure = Some(Box::new(|_, _| OnFailure::Retry));
        let outcome = run(Transfer::Copy, &[&source], &place.to, &observer);
        assert_clean(&outcome);
        assert_eq!(observer.failures.borrow()[0].1, "A name cannot contain /");
        assert_eq!(outcome.targets, [place.to.join("z")]);
    }

    #[test]
    fn cancelling_a_conflict_ends_the_transfer() {
        let place = place();
        let first = write(place.from.join("1"), "");
        let second = write(place.from.join("2"), "");
        let third = write(place.from.join("3"), "");
        write(place.to.join("2"), "old");
        let outcome = run(
            Transfer::Move,
            &[&first, &second, &third],
            &place.to,
            &Script::one(Resolution::Cancel),
        );
        assert!(outcome.cancelled);
        assert_eq!(outcome.changes, [moved(&first, place.to.join("1"))]);
        assert_eq!(names(&place.from), ["2", "3"]);
    }

    #[test]
    fn merging_adds_to_a_folder_and_records_each_new_child() {
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("new"), "n");
        write(tree.join("newdir/x"), "x");
        write(tree.join("sub/inner"), "i");
        write(tree.join("sub/clash"), "source");
        let copy = place.to.join("t");
        write(copy.join("own"), "o");
        write(copy.join("sub/clash"), "target");
        let observer =
            Script::answers([(Resolution::Merge, false), (Resolution::Overwrite, false)]);
        let outcome = run(Transfer::Copy, &[&tree], &place.to, &observer);
        assert_clean(&outcome);
        assert!(observer.conflicts.borrow()[0].can_merge());
        assert_eq!(
            observer.conflicts.borrow()[1].source.path,
            tree.join("sub/clash")
        );
        assert_eq!(outcome.targets, std::slice::from_ref(&copy));
        assert_eq!(
            outcome.changes,
            [
                copied(tree.join("new"), copy.join("new")),
                copied(tree.join("newdir"), copy.join("newdir")),
                copied(tree.join("sub/clash"), copy.join("sub/clash")),
                copied(tree.join("sub/inner"), copy.join("sub/inner")),
            ]
        );
        assert_eq!(text(copy.join("own")), "o");
        assert_eq!(text(copy.join("sub/clash")), "source");
        assert_eq!(names(&copy), ["new", "newdir", "own", "sub"]);
        assert!(exists(&tree.join("sub/clash")));
    }

    #[test]
    fn a_merging_move_removes_emptied_folders_and_records_them() {
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("a"), "a");
        write(tree.join("sub/b"), "b");
        let target = place.to.join("t");
        write(target.join("sub/own"), "o");
        chmod(tree.join("sub"), 0o750);
        chmod(&tree, 0o755);
        let outcome = run(
            Transfer::Move,
            &[&tree],
            &place.to,
            &Script::one(Resolution::Merge),
        );
        assert_clean(&outcome);
        assert_eq!(
            outcome.changes,
            [
                moved(tree.join("a"), target.join("a")),
                moved(tree.join("sub/b"), target.join("sub/b")),
                Change::Removed {
                    path: tree.join("sub"),
                    mode: 0o750
                },
                Change::Removed {
                    path: tree.clone(),
                    mode: 0o755
                },
            ]
        );
        assert!(!exists(&tree));
        assert_eq!(names(target.join("sub")), ["b", "own"]);
    }

    #[test]
    fn a_merging_move_keeps_skipped_children_and_their_folders() {
        for renames in [true, false] {
            let place = place();
            let tree = place.from.join("t");
            write(tree.join("a"), "source");
            write(tree.join("b"), "b");
            write(tree.join("sub/c"), "c");
            let target = place.to.join("t");
            write(target.join("a"), "target");
            let observer = Script::answers([(Resolution::Merge, false), (Resolution::Skip, false)]);
            let outcome = if renames {
                run(Transfer::Move, &[&tree], &place.to, &observer)
            } else {
                carry(&[&tree], &place.to, &observer)
            };
            assert_eq!(outcome.skipped, [tree.join("a")]);
            assert_eq!(names(&tree), ["a"]);
            assert_eq!(text(tree.join("a")), "source");
            assert_eq!(text(target.join("a")), "target");
            assert_eq!(names(&target), ["a", "b", "sub"]);
            assert_eq!(
                outcome.changes,
                [
                    moved(tree.join("b"), target.join("b")),
                    moved(tree.join("sub"), target.join("sub")),
                ]
            );
        }
    }

    #[test]
    fn overwrite_older_on_folders_merges_and_compares_the_files() {
        let place = place();
        let tree = place.from.join("t");
        let target = place.to.join("t");
        let (old, new) = (at(100, 0), at(200, 0));
        for (name, source_time, target_time) in [("sub/up", new, old), ("down", old, new)] {
            set_file_times(write(tree.join(name), "source"), source_time, source_time).unwrap();
            set_file_times(write(target.join(name), "target"), target_time, target_time).unwrap();
        }
        write(target.join("own"), "own");
        let after = write(place.from.join("z"), "source");
        write(place.to.join("z"), "target");
        let observer = Script::answers([
            (Resolution::OverwriteOlder, false),
            (Resolution::Skip, false),
        ]);
        let outcome = run(Transfer::Copy, &[&tree, &after], &place.to, &observer);
        assert_eq!(observer.asked(), 2);
        assert_eq!(text(target.join("sub/up")), "source");
        assert_eq!(text(target.join("down")), "target");
        assert_eq!(text(target.join("own")), "own");
        assert_eq!(outcome.skipped, [tree.join("down"), after]);
    }

    #[test]
    fn overwriting_a_folder_replaces_it_completely() {
        for kind in [Transfer::Copy, Transfer::Move] {
            let place = place();
            let tree = place.from.join("t");
            write(tree.join("new"), "n");
            let target = place.to.join("t");
            write(target.join("old/deep"), "o");
            chmod(target.join("old"), 0o500);
            let outcome = run(
                kind,
                &[&tree],
                &place.to,
                &Script::one(Resolution::Overwrite),
            );
            assert_clean(&outcome);
            assert_eq!(names(&target), ["new"]);
            assert_eq!(names(&place.to), ["t"]);
            assert_eq!(exists(&tree), kind == Transfer::Copy);
        }
    }

    #[test]
    fn files_and_folders_can_replace_each_other_only_when_asked() {
        let place = place();
        let file = write(place.from.join("a"), "file");
        let folder = place.from.join("b");
        write(folder.join("x"), "x");
        write(place.to.join("a/inside"), "inside");
        write(place.to.join("b"), "file");
        let observer = Script::answers([(Resolution::Overwrite, true)]);
        let outcome = run(Transfer::Copy, &[&file, &folder], &place.to, &observer);
        assert_clean(&outcome);
        assert_eq!(observer.asked(), 1);
        assert_eq!(text(place.to.join("a")), "file");
        assert_eq!(text(place.to.join("b/x")), "x");
        assert_eq!(names(&place.to), ["a", "b"]);
    }

    #[test]
    fn each_class_of_conflict_has_its_own_standing_answer() {
        let place = place();
        let mut sources = Vec::new();
        for name in ["file1", "file2"] {
            sources.push(write(place.from.join(name), "new"));
            write(place.to.join(name), "old");
        }
        for name in ["folder1", "folder2"] {
            write(place.from.join(name).join("x"), "x");
            write(place.to.join(name).join("y"), "y");
            sources.push(place.from.join(name));
        }
        for name in ["mixed1", "mixed2"] {
            sources.push(write(place.from.join(name), "file"));
            write(place.to.join(name).join("keep"), "keep");
        }
        let observer = Script::answers([
            (Resolution::Overwrite, true),
            (Resolution::Merge, true),
            (Resolution::KeepBoth, true),
        ]);
        let outcome = transfer(
            Transfer::Copy,
            &sources,
            &place.to,
            &Control::new(),
            &observer,
        )
        .unwrap();
        assert_clean(&outcome);
        assert_eq!(observer.asked(), 3);
        assert_eq!(text(place.to.join("file2")), "new");
        assert_eq!(names(place.to.join("folder2")), ["x", "y"]);
        assert_eq!(text(place.to.join("mixed2/keep")), "keep");
        assert_eq!(text(place.to.join("mixed2 (2)")), "file");
    }

    #[test]
    fn merge_is_never_applied_to_files() {
        let place = place();
        let source = write(place.from.join("a"), "new");
        write(place.to.join("a"), "old");
        let outcome = run(
            Transfer::Copy,
            &[&source],
            &place.to,
            &Script::one(Resolution::Merge),
        );
        assert_eq!(outcome.skipped, [source]);
        assert_eq!(text(place.to.join("a")), "old");
    }

    #[test]
    fn a_link_to_a_folder_is_copied_as_a_link_and_never_merged() {
        let place = place();
        let real = place.from.join("real");
        write(real.join("x"), "x");
        let link = place.from.join("t");
        symlink(&real, &link).unwrap();
        write(place.to.join("t/own"), "own");
        let observer = Script::one(Resolution::KeepBoth);
        let outcome = run(Transfer::Copy, &[&link], &place.to, &observer);
        assert_clean(&outcome);
        assert!(!observer.conflicts.borrow()[0].can_merge());
        assert_eq!(fs::read_link(place.to.join("t (2)")).unwrap(), real);
        assert_eq!(names(place.to.join("t")), ["own"]);
    }

    #[test]
    fn merging_through_a_linked_target_folder_works() {
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("x"), "x");
        let elsewhere = place.from.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        symlink(&elsewhere, place.to.join("t")).unwrap();
        let outcome = run(
            Transfer::Copy,
            &[&tree],
            &place.to,
            &Script::one(Resolution::Merge),
        );
        assert_clean(&outcome);
        assert_eq!(names(&elsewhere), ["x"]);
        assert!(lstat(&place.to.join("t")).unwrap().is_symlink());
    }

    #[test]
    fn merging_a_folder_into_a_link_to_itself_is_refused() {
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("x"), "x");
        symlink(&tree, place.to.join("t")).unwrap();
        for kind in [Transfer::Copy, Transfer::Move] {
            let mut observer = Script::one(Resolution::Merge);
            observer.on_failure = Some(Box::new(|_, _| OnFailure::Skip));
            let outcome = run(kind, &[&tree], &place.to, &observer);
            assert_eq!(outcome.failed.len(), 1);
            assert_eq!(names(&tree), ["x"]);
        }
    }

    #[test]
    fn copying_onto_itself_makes_a_free_name() {
        let place = place();
        let file = write(place.from.join("a.txt"), "a");
        let folder = place.from.join("f.d");
        write(folder.join("x"), "x");
        let observer = Script::default();
        let outcome = run(Transfer::Copy, &[&file, &folder], &place.from, &observer);
        assert_clean(&outcome);
        assert_eq!(names(&place.from), ["a (2).txt", "a.txt", "f.d", "f.d (2)"]);
        assert_eq!(
            outcome.targets,
            [place.from.join("a (2).txt"), place.from.join("f.d (2)")]
        );
    }

    #[test]
    fn moving_onto_itself_does_nothing() {
        let place = place();
        let file = write(place.from.join("a"), "a");
        let through = place.to.join("link");
        symlink(&place.from, &through).unwrap();
        for folder in [&place.from, &through] {
            let outcome = run(Transfer::Move, &[&file], folder, &Script::default());
            assert_clean(&outcome);
            assert!(outcome.changes.is_empty());
            assert_eq!(outcome.targets, [folder.join("a")]);
            assert_eq!(names(&place.from), ["a"]);
        }
    }

    #[test]
    fn a_folder_cannot_go_into_itself() {
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("sub/x"), "x");
        let alias = place.to.join("alias");
        symlink(tree.join("sub"), &alias).unwrap();
        for kind in [Transfer::Copy, Transfer::Move] {
            for folder in [tree.clone(), tree.join("sub"), alias.clone()] {
                let observer = Script::failing(|_, _| OnFailure::Skip);
                let outcome = run(kind, &[&tree], &folder, &observer);
                assert!(outcome.changes.is_empty());
                let message = outcome.failed[0].1.to_string();
                assert!(message.ends_with("into itself"), "{message}");
                assert_eq!(names(&tree), ["sub"]);
                assert_eq!(names(tree.join("sub")), ["x"]);
            }
        }
    }

    #[test]
    fn a_folder_that_holds_the_source_is_never_replaced() {
        for kind in [Transfer::Copy, Transfer::Move] {
            let place = place();
            let inner = place.from.join("a/a");
            write(inner.join("x"), "x");
            let mut observer = Script::one(Resolution::Overwrite);
            observer.on_failure = Some(Box::new(|_, _| OnFailure::Skip));
            let outcome = run(kind, &[&inner], &place.from, &observer);
            assert_eq!(outcome.failed.len(), 1);
            assert_eq!(text(inner.join("x")), "x");
        }
    }

    #[test]
    fn unreadable_items_can_be_skipped() {
        if is_root() {
            return;
        }
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("a"), "a");
        chmod(write(tree.join("locked"), "x"), 0o000);
        write(tree.join("shut/y"), "y");
        chmod(tree.join("shut"), 0o000);
        let observer = Script::failing(|_, _| OnFailure::Skip);
        let outcome = run(Transfer::Copy, &[&tree], &place.to, &observer);
        assert_eq!(observer.failures.borrow().len(), 2);
        assert_eq!(outcome.failed.len(), 2);
        assert_eq!(outcome.failed[0].0, tree.join("locked"));
        assert!(
            outcome.failed[0]
                .1
                .to_string()
                .ends_with("permission denied")
        );
        assert_eq!(outcome.failed[1].0, tree.join("shut"));
        assert_eq!(names(place.to.join("t")), ["a"]);
        let last = observer.progress.borrow().last().cloned().unwrap();
        assert_eq!(last.done_items, last.total_items);
        chmod(tree.join("shut"), 0o700);
    }

    #[test]
    fn skip_all_asks_once() {
        let place = place();
        let missing: Vec<PathBuf> = (0..5)
            .map(|number| place.from.join(number.to_string()))
            .collect();
        let observer = Script::failing(|_, _| OnFailure::SkipAll);
        let outcome = transfer(
            Transfer::Copy,
            &missing,
            &place.to,
            &Control::new(),
            &observer,
        )
        .unwrap();
        assert_eq!(observer.failures.borrow().len(), 1);
        assert_eq!(outcome.failed.len(), 5);
        assert!(!outcome.cancelled);
    }

    #[test]
    fn retry_tries_the_item_again() {
        if is_root() {
            return;
        }
        let place = place();
        let tree = place.from.join("t");
        chmod(write(tree.join("locked"), "x"), 0o000);
        write(tree.join("other"), "o");
        let tries = Cell::new(0);
        let observer = Script::failing(move |path, _| {
            tries.set(tries.get() + 1);
            if tries.get() == 2 {
                chmod(path, 0o600);
            }
            OnFailure::Retry
        });
        let outcome = run(Transfer::Copy, &[&tree], &place.to, &observer);
        assert_clean(&outcome);
        assert_eq!(observer.failures.borrow().len(), 2);
        assert_eq!(text(place.to.join("t/locked")), "x");
        assert_eq!(names(&place.to), ["t"]);
    }

    #[test]
    fn cancelling_after_a_failure_keeps_what_was_done() {
        let place = place();
        let first = write(place.from.join("1"), "");
        let missing = place.from.join("2");
        let third = write(place.from.join("3"), "");
        let observer = Script::failing(|_, _| OnFailure::Cancel);
        let outcome = run(
            Transfer::Copy,
            &[&first, &missing, &third],
            &place.to,
            &observer,
        );
        assert!(outcome.cancelled);
        assert_eq!(outcome.failed.len(), 1);
        assert_eq!(outcome.changes, [copied(&first, place.to.join("1"))]);
        assert_eq!(names(&place.to), ["1"]);
    }

    #[test]
    fn a_target_folder_without_write_permission_fails() {
        if is_root() {
            return;
        }
        let place = place();
        let source = write(place.from.join("a"), "a");
        chmod(&place.to, 0o500);
        for kind in [Transfer::Copy, Transfer::Move, Transfer::Link] {
            let observer = Script::failing(|_, _| OnFailure::Skip);
            let outcome = run(kind, &[&source], &place.to, &observer);
            assert_eq!(outcome.failed.len(), 1);
            assert!(
                outcome.failed[0]
                    .1
                    .to_string()
                    .ends_with("permission denied")
            );
            assert_eq!(text(&source), "a");
        }
        chmod(&place.to, 0o700);
    }

    #[test]
    fn moves_by_renaming_even_read_only_folders() {
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("x"), "x");
        chmod(&tree, 0o555);
        let inode = lstat(&tree).unwrap().ino();
        let outcome = run(Transfer::Move, &[&tree], &place.to, &Script::default());
        assert_clean(&outcome);
        let target = place.to.join("t");
        assert_eq!(outcome.changes, [moved(&tree, &target)]);
        assert_eq!(lstat(&target).unwrap().ino(), inode);
        assert_eq!(mode(&target), 0o555);
        assert!(!exists(&tree));
        chmod(target, 0o755);
    }

    #[test]
    fn moving_nested_sources_moves_the_outer_one_once() {
        let place = place();
        let tree = place.from.join("t");
        let inner = write(tree.join("x"), "x");
        let outcome = run(
            Transfer::Move,
            &[&inner, &tree, &tree],
            &place.to,
            &Script::default(),
        );
        assert_clean(&outcome);
        assert_eq!(outcome.changes, [moved(&tree, place.to.join("t"))]);
    }

    #[test]
    fn repeated_sources_are_copied_once() {
        let place = place();
        let source = write(place.from.join("a"), "a");
        let outcome = run(
            Transfer::Copy,
            &[&source, &source],
            &place.to,
            &Script::default(),
        );
        assert_clean(&outcome);
        assert_eq!(names(&place.to), ["a"]);
    }

    #[test]
    fn moving_across_file_systems_copies_then_deletes() {
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("sub/x"), "x");
        write(tree.join("one"), "linked");
        fs::hard_link(tree.join("one"), tree.join("two")).unwrap();
        symlink("one", tree.join("link")).unwrap();
        chmod(tree.join("sub"), 0o500);
        let time = at(1_000, 5);
        set_file_times(tree.join("one"), time, time).unwrap();
        let single = write(place.from.join("single"), "s");
        let observer = Script::default();
        let outcome = carry(&[&tree, &single], &place.to, &observer);
        assert_clean(&outcome);
        let target = place.to.join("t");
        assert_eq!(
            outcome.changes,
            [
                moved(&tree, &target),
                moved(&single, place.to.join("single"))
            ]
        );
        assert!(names(&place.from).is_empty());
        assert_eq!(names(&place.to), ["single", "t"]);
        assert_eq!(names(&target), ["link", "one", "sub", "two"]);
        assert_eq!(text(target.join("sub/x")), "x");
        let (one, two) = (
            lstat(&target.join("one")).unwrap(),
            lstat(&target.join("two")).unwrap(),
        );
        assert_eq!(one.ino(), two.ino());
        assert_eq!(one.mtime(), 1_000);
        assert_eq!(mode(target.join("sub")), 0o500);
        let last = observer.progress.borrow().last().cloned().unwrap();
        assert_eq!(last.done_items, 7);
        assert_eq!(last.total_items, 7);
        chmod(target.join("sub"), 0o700);
    }

    #[test]
    fn a_move_by_copy_keeps_failed_children_at_the_source() {
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("a"), "a");
        write(tree.join("good/b"), "b");
        fs::create_dir(tree.join("bad")).unwrap();
        write(tree.join("bad/c"), "c");
        let _listener = UnixListener::bind(tree.join("bad/socket")).unwrap();
        let observer = Script::failing(|_, _| OnFailure::Skip);
        let outcome = carry(&[&tree], &place.to, &observer);
        let target = place.to.join("t");
        assert_eq!(outcome.failed.len(), 1);
        assert_eq!(outcome.failed[0].0, tree.join("bad/socket"));
        assert_eq!(names(&tree), ["bad"]);
        assert_eq!(names(tree.join("bad")), ["socket"]);
        assert_eq!(names(&target), ["a", "bad", "good"]);
        assert_eq!(text(target.join("bad/c")), "c");
        assert_eq!(
            outcome.changes,
            [
                Change::Created(target.clone()),
                moved(tree.join("a"), target.join("a")),
                Change::Created(target.join("bad")),
                moved(tree.join("bad/c"), target.join("bad/c")),
                moved(tree.join("good"), target.join("good")),
            ]
        );
    }

    #[test]
    fn a_cancelled_move_by_copy_keeps_the_source_whole() {
        let place = place();
        let tree = place.from.join("t");
        for number in 0..10 {
            write(tree.join(number.to_string()), "x");
        }
        let control = Control::new();
        let other = control.clone();
        let observer = Script::watching(move |progress| {
            if progress.done_items == 5 {
                other.cancel();
            }
        });
        let outcome = carry_under(&control, &[&tree], &place.to, &observer);
        assert!(outcome.cancelled);
        assert!(outcome.changes.is_empty());
        assert_eq!(names(&tree).len(), 10);
        assert!(names(&place.to).is_empty());
    }

    #[test]
    fn a_source_that_changes_during_a_move_by_copy_is_kept() {
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("a"), "before");
        write(tree.join("z"), "z");
        let (changed, added) = (tree.join("a"), tree.join("late"));
        let mut observer = Script::failing(|_, _| OnFailure::Skip);
        observer.on_progress = Some(Box::new(move |progress| {
            if progress.current == "z" {
                fs::write(&changed, "after the copy").unwrap();
                fs::write(&added, "late").unwrap();
            }
        }));
        let outcome = carry(&[&tree], &place.to, &observer);
        assert_eq!(outcome.failed.len(), 1);
        assert!(
            outcome.failed[0]
                .1
                .to_string()
                .contains("changed while it was being moved")
        );
        assert_eq!(text(tree.join("a")), "after the copy");
        assert_eq!(text(tree.join("late")), "late");
        assert_eq!(text(place.to.join("t/a")), "before");
        assert_eq!(names(&tree), ["a", "late"]);
        assert_eq!(
            outcome.changes[1],
            copied(tree.join("a"), place.to.join("t/a"))
        );
    }

    #[test]
    fn a_move_by_copy_overwrites_only_after_the_copy_is_complete() {
        let place = place();
        let source = write(place.from.join("a"), "new");
        write(place.to.join("a"), "old");
        let outcome = carry(&[&source], &place.to, &Script::one(Resolution::Overwrite));
        assert_clean(&outcome);
        assert_eq!(text(place.to.join("a")), "new");
        assert!(!exists(&source));
        assert_eq!(names(&place.to), ["a"]);
    }

    #[test]
    fn a_move_by_copy_from_a_locked_folder_fails_before_copying() {
        if is_root() {
            return;
        }
        let place = place();
        let source = write(place.from.join("a"), "a");
        chmod(&place.from, 0o500);
        let observer = Script::failing(|_, _| OnFailure::Skip);
        let outcome = carry(&[&source], &place.to, &observer);
        assert_eq!(outcome.failed.len(), 1);
        assert!(outcome.changes.is_empty());
        assert!(names(&place.to).is_empty());
        chmod(&place.from, 0o700);
        assert_eq!(text(&source), "a");
    }

    #[test]
    fn links_are_absolute_and_ask_before_replacing() {
        let place = place();
        let file = write(place.from.join("a.txt"), "a");
        let folder = place.from.join("f");
        fs::create_dir(&folder).unwrap();
        let outcome = run(
            Transfer::Link,
            &[&file, &folder],
            &place.to,
            &Script::default(),
        );
        assert_clean(&outcome);
        let link = place.to.join("a.txt");
        assert_eq!(fs::read_link(&link).unwrap(), file);
        assert_eq!(fs::read_link(place.to.join("f")).unwrap(), folder);
        assert_eq!(
            outcome.changes[0],
            Change::Linked {
                target: file.clone(),
                link: link.clone()
            }
        );
        fs::remove_file(&link).unwrap();
        write(&link, "old");
        let outcome = run(
            Transfer::Link,
            &[&file],
            &place.to,
            &Script::one(Resolution::Overwrite),
        );
        assert_clean(&outcome);
        assert_eq!(fs::read_link(&link).unwrap(), file);
        assert_eq!(names(&place.to), ["a.txt", "f"]);
    }

    #[test]
    fn linking_next_to_the_source_never_touches_the_source() {
        let place = place();
        let file = write(place.from.join("a.txt"), "a");
        let outcome = run(Transfer::Link, &[&file], &place.from, &Script::default());
        assert_clean(&outcome);
        assert_eq!(text(&file), "a");
        assert_eq!(fs::read_link(place.from.join("a (2).txt")).unwrap(), file);
    }

    #[test]
    fn duplicates_are_made_next_to_each_source() {
        let place = place();
        let file = write(place.from.join("a.tar.gz"), "a");
        let folder = place.to.join("d");
        write(folder.join("x"), "x");
        let outcome = duplicate(
            &[file.clone(), file.clone(), folder.clone()],
            &Control::new(),
            &Script::default(),
        )
        .unwrap();
        assert_clean(&outcome);
        assert_eq!(
            outcome.targets,
            [
                place.from.join("a (2).tar.gz"),
                place.from.join("a (3).tar.gz"),
                place.to.join("d (2)")
            ]
        );
        assert_eq!(text(place.to.join("d (2)/x")), "x");
        assert_eq!(outcome.changes.len(), 3);
    }

    #[test]
    fn deletes_trees_without_following_links() {
        let place = place();
        let precious = write(place.to.join("precious/x"), "x");
        let tree = place.from.join("t");
        write(tree.join("sub/deep/x"), "x");
        symlink(place.to.join("precious"), tree.join("link")).unwrap();
        for name in odd_names() {
            fs::write(tree.join(name), "").unwrap();
        }
        chmod(tree.join("sub/deep"), 0o000);
        chmod(tree.join("sub"), 0o500);
        let link = place.from.join("link");
        symlink(place.to.join("precious"), &link).unwrap();
        let slashed = PathBuf::from(format!("{}/", link.display()));
        let observer = Script::default();
        let outcome =
            delete_with(&[tree.clone(), slashed], None, &Control::new(), &observer).unwrap();
        assert_clean(&outcome);
        assert!(outcome.changes.is_empty() && outcome.targets.is_empty());
        assert!(names(&place.from).is_empty());
        assert_eq!(text(precious), "x");
        let last = observer.progress.borrow().last().cloned().unwrap();
        assert_eq!(last.done_items, last.total_items);
        assert_eq!(last.total_bytes, 0);
    }

    #[test]
    fn deleting_refuses_the_root_the_home_and_what_holds_it() {
        let place = place();
        let home = place.from.join("user");
        write(home.join("x"), "x");
        let alias = place.to.join("alias");
        symlink(&place.from, &alias).unwrap();
        let observer = Script::failing(|_, _| OnFailure::Skip);
        let paths = [home.clone(), alias.join("user")];
        let outcome = delete_with(&paths, Some(&home), &Control::new(), &observer).unwrap();
        assert_eq!(outcome.failed.len(), 2);
        assert_eq!(
            outcome.failed[0].1.to_string(),
            "The home folder cannot be deleted"
        );
        let paths = [place.from.clone()];
        let outcome = delete_with(&paths, Some(&home), &Control::new(), &observer).unwrap();
        assert_eq!(
            outcome.failed[0].1.to_string(),
            "from contains the home folder and cannot be deleted"
        );
        assert_eq!(text(home.join("x")), "x");
        assert_eq!(
            protect(Path::new("/"), None, "deleted")
                .unwrap_err()
                .to_string(),
            "The root folder cannot be deleted"
        );
        assert_eq!(
            protect(Path::new("/proc"), None, "deleted")
                .unwrap_err()
                .to_string(),
            "proc is a mount point and cannot be deleted"
        );
        assert!(protect(&alias, Some(&place.from), "deleted").is_ok());
    }

    #[test]
    fn deleting_reports_missing_items_and_goes_on() {
        let place = place();
        let last = write(place.from.join("z"), "z");
        let missing = place.from.join("a");
        let observer = Script::failing(|_, _| OnFailure::Skip);
        let outcome = delete_with(
            &[missing.clone(), last.clone()],
            None,
            &Control::new(),
            &observer,
        )
        .unwrap();
        assert_eq!(outcome.failed[0].0, missing);
        assert!(!exists(&last));
    }

    #[test]
    fn a_cancelled_delete_stops_and_locks_folders_again() {
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("a/x"), "x");
        write(tree.join("b"), "b");
        let control = Control::new();
        let other = control.clone();
        let observer = Script::watching(move |progress| {
            if progress.done_items == 1 {
                other.cancel();
            }
        });
        chmod(&tree, 0o500);
        let mut engine = Engine::new(Transfer::Copy, &control, &observer).reporting_always();
        engine.delete(std::slice::from_ref(&tree), None).unwrap();
        assert!(engine.outcome.cancelled);
        assert_eq!(names(&tree), ["b"]);
        assert_eq!(mode(&tree), 0o500);
        chmod(tree, 0o700);
    }

    #[test]
    fn deletes_deep_trees() {
        let place = place();
        let tree = place.from.join("t");
        let mut deep = tree.clone();
        for _ in 0..200 {
            deep.push("d");
        }
        fs::create_dir_all(&deep).unwrap();
        let outcome = delete_with(
            std::slice::from_ref(&tree),
            None,
            &Control::new(),
            &Script::default(),
        )
        .unwrap();
        assert_clean(&outcome);
        assert!(!exists(&tree));
    }

    #[test]
    fn trashing_and_restoring_give_changes() {
        let place = place();
        let trash = Trash::with(place.to.join("Trash"), Vec::new());
        let first = write(place.from.join("a"), "a");
        let second = place.from.join("d");
        write(second.join("x"), "x");
        let outcome = trash_with(
            &trash,
            &[first.clone(), second.clone(), second.join("x")],
            &Control::new(),
            &Script::default(),
        )
        .unwrap();
        assert_clean(&outcome);
        assert!(names(&place.from).is_empty());
        let items: Vec<TrashItem> = outcome
            .changes
            .iter()
            .map(|change| match change {
                Change::Trashed(item) => item.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(items[0].original, first);
        assert_eq!(items[1].original, second);
        write(&first, "new");
        let outcome = restore_with(&trash, &items, &Control::new(), &Script::default()).unwrap();
        assert_clean(&outcome);
        assert_eq!(outcome.targets, [place.from.join("a (2)"), second.clone()]);
        assert!(matches!(
            &outcome.changes[0],
            Change::Restored(item) if item.original == place.from.join("a (2)")
        ));
        assert_eq!(text(second.join("x")), "x");
        assert!(trash.is_empty());
    }

    #[test]
    fn trashing_reports_what_cannot_be_trashed() {
        let place = place();
        let trash = Trash::with(place.to.join("Trash"), Vec::new());
        let observer = Script::failing(|_, _| OnFailure::Skip);
        let good = write(place.from.join("b"), "b");
        let outcome = trash_with(
            &trash,
            &[place.from.join("a"), good],
            &Control::new(),
            &observer,
        )
        .unwrap();
        assert_eq!(outcome.failed.len(), 1);
        assert_eq!(outcome.changes.len(), 1);
    }

    #[test]
    fn creates_folders_and_files_without_replacing() {
        let place = place();
        let (path, change) = create_folder(&place.to, "New folder").unwrap();
        assert_eq!(path, place.to.join("New folder"));
        assert_eq!(change, Change::Created(path.clone()));
        assert!(path.is_dir());
        assert!(matches!(
            create_folder(&place.to, "New folder"),
            Err(Error::Exists(taken)) if taken == path
        ));
        let (path, change) = create_file(&place.to, "empty", None).unwrap();
        assert_eq!(change, Change::Created(path.clone()));
        assert_eq!(text(&path), "");
        fs::write(&path, "kept").unwrap();
        assert!(matches!(
            create_file(&place.to, "empty", None),
            Err(Error::Exists(_))
        ));
        assert_eq!(text(&path), "kept");
        for bad in ["", "..", "a/b"] {
            assert!(create_folder(&place.to, bad).is_err());
            assert!(create_file(&place.to, bad, None).is_err());
            assert!(write_new_file(&place.to, bad, b"").is_err());
        }
        assert!(create_folder(&place.to.join("missing"), "x").is_err());
    }

    #[test]
    fn creates_files_from_templates() {
        let place = place();
        let template = write(place.from.join("script.sh"), "#!/bin/sh\n");
        chmod(&template, 0o555);
        let link = place.from.join("link.sh");
        symlink("script.sh", &link).unwrap();
        for (name, template) in [("one", &template), ("two", &link)] {
            let (path, change) = create_file(&place.to, name, Some(template)).unwrap();
            assert_eq!(change, Change::Created(path.clone()));
            assert_eq!(text(&path), "#!/bin/sh\n");
            assert!(lstat(&path).unwrap().is_file());
            assert_eq!(mode(&path) & 0o700, 0o700);
        }
        assert!(matches!(
            create_file(&place.to, "one", Some(&template)),
            Err(Error::Exists(_))
        ));
        let error = create_file(&place.to, "three", Some(&place.from)).unwrap_err();
        assert_eq!(error.to_string(), "from is not a file");
        assert!(create_file(&place.to, "four", Some(&place.from.join("no"))).is_err());
        assert_eq!(names(&place.to), ["one", "two"]);
    }

    #[test]
    fn new_files_pick_a_free_name() {
        let place = place();
        let (first, _) = write_new_file(&place.to, "clip.png", b"1").unwrap();
        let (second, change) = write_new_file(&place.to, "clip.png", b"2").unwrap();
        assert_eq!(first, place.to.join("clip.png"));
        assert_eq!(second, place.to.join("clip (2).png"));
        assert_eq!(change, Change::Created(second.clone()));
        assert_eq!((text(first), text(second)), ("1".into(), "2".into()));
        assert_eq!(names(&place.to).len(), 2);
    }

    #[test]
    fn renames_without_replacing() {
        let place = place();
        let file = write(place.from.join("a"), "a");
        write(place.from.join("b"), "b");
        assert!(matches!(
            rename(&file, "b"),
            Err(Error::Exists(taken)) if taken == place.from.join("b")
        ));
        assert_eq!(text(place.from.join("b")), "b");
        for bad in ["", ".", "x/y"] {
            assert!(rename(&file, bad).is_err());
        }
        let (path, change) = rename(&file, "A").unwrap();
        assert_eq!(path, place.from.join("A"));
        assert_eq!(change, moved(&file, &path));
        assert_eq!(names(&place.from), ["A", "b"]);
        let (same, _) = rename(&path, "A").unwrap();
        assert_eq!(same, path);
        assert!(rename(&place.from.join("missing"), "x").is_err());
        assert!(rename(Path::new("/"), "x").is_err());
        let slashed = PathBuf::from(format!("{}/", place.from.display()));
        let (path, _) = rename(&slashed, "renamed").unwrap();
        assert_eq!(names(path), ["A", "b"]);
    }

    #[test]
    fn renaming_a_broken_link_renames_the_link() {
        let place = place();
        let link = place.from.join("l");
        symlink("/nowhere", &link).unwrap();
        let (path, _) = rename(&link, "m").unwrap();
        assert_eq!(fs::read_link(path).unwrap(), Path::new("/nowhere"));
    }

    #[test]
    fn hard_links_with_two_names_are_two_entries() {
        let place = place();
        let one = write(place.from.join("name"), "x");
        let two = place.from.join("NAME");
        fs::hard_link(&one, &two).unwrap();
        assert!(!files::is_one_entry(&one, &two));
        assert!(files::is_one_entry(&one, &one));
        assert!(matches!(rename(&one, "NAME"), Err(Error::Exists(_))));
        assert_eq!(names(&place.from), ["NAME", "name"]);
    }

    #[test]
    fn renaming_through_a_middle_name_is_reversible() {
        let place = place();
        let one = write(place.from.join("name"), "x");
        files::rename_through(&one, &place.from.join("Name")).unwrap();
        assert_eq!(names(&place.from), ["Name"]);
        write(place.from.join("taken"), "t");
        let result = files::rename_through(&place.from.join("Name"), &place.from.join("taken"));
        assert!(matches!(result, Err(Error::Exists(_))));
        assert_eq!(names(&place.from), ["Name", "taken"]);
        assert_eq!(text(place.from.join("taken")), "t");
    }

    #[test]
    fn the_rename_fallback_never_replaces() {
        let place = place();
        let file = write(place.from.join("a"), "a");
        let folder = place.from.join("d");
        fs::create_dir(&folder).unwrap();
        let link = place.from.join("l");
        symlink("/nowhere", &link).unwrap();
        write(place.to.join("taken"), "t");
        fs::create_dir(place.to.join("empty")).unwrap();
        for source in [&file, &folder, &link] {
            for name in ["taken", "empty"] {
                let error = files::rename_checked(source, &place.to.join(name)).unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
            }
            let target = place.to.join(source.file_name().unwrap());
            files::rename_checked(source, &target).unwrap();
            assert!(!exists(source) && exists(&target));
        }
        assert_eq!(text(place.to.join("a")), "a");
        assert_eq!(
            fs::read_link(place.to.join("l")).unwrap(),
            Path::new("/nowhere")
        );
        assert_eq!(text(place.to.join("taken")), "t");
        assert!(files::rename_checked(&file, &place.to.join("new")).is_err());
    }

    #[test]
    fn a_folder_from_a_selection_is_one_outcome() {
        let place = place();
        let first = write(place.from.join("a"), "a");
        let second = write(place.from.join("b"), "b");
        let outcome = folder_from_selection(
            &place.from,
            "Group",
            &[first.clone(), second.clone()],
            &Control::new(),
            &Script::default(),
        )
        .unwrap();
        assert_clean(&outcome);
        let folder = place.from.join("Group");
        assert_eq!(outcome.targets, std::slice::from_ref(&folder));
        assert_eq!(
            outcome.changes,
            [
                Change::Created(folder.clone()),
                moved(&first, folder.join("a")),
                moved(&second, folder.join("b")),
            ]
        );
        assert_eq!(names(&place.from), ["Group"]);
        let again = folder_from_selection(
            &place.from,
            "Group",
            &[],
            &Control::new(),
            &Script::default(),
        );
        assert!(matches!(again, Err(Error::Exists(_))));
    }

    #[test]
    fn a_folder_from_a_selection_disappears_when_nothing_was_moved() {
        let place = place();
        let control = Control::new();
        control.cancel();
        let file = write(place.from.join("a"), "a");
        let outcome = folder_from_selection(
            &place.from,
            "Group",
            std::slice::from_ref(&file),
            &control,
            &Script::default(),
        )
        .unwrap();
        assert!(outcome.cancelled);
        assert!(outcome.changes.is_empty() && outcome.targets.is_empty());
        assert_eq!(names(&place.from), ["a"]);
        let outcome = folder_from_selection(
            &place.from,
            "Empty",
            &[],
            &Control::new(),
            &Script::default(),
        )
        .unwrap();
        assert_eq!(outcome.changes, [Change::Created(place.from.join("Empty"))]);
    }

    #[test]
    fn a_folder_cannot_be_put_into_a_new_folder_inside_itself() {
        let place = place();
        let observer = Script::failing(|_, _| OnFailure::Skip);
        let outcome = folder_from_selection(
            &place.from,
            "Group",
            std::slice::from_ref(&place.from),
            &Control::new(),
            &observer,
        )
        .unwrap();
        assert_eq!(outcome.failed.len(), 1);
        assert!(names(&place.from).is_empty());
    }

    #[test]
    fn exact_transfers_are_all_or_nothing() {
        let place = place();
        let tree = place.from.join("t");
        write(tree.join("a"), "a");
        let _listener = UnixListener::bind(tree.join("s")).unwrap();
        let target = place.to.join("t");
        let control = Control::new();
        let mut engine = Engine::strict(Transfer::Copy, &control);
        assert!(transfer_exact(&mut engine, &tree, &target).is_err());
        let mut engine = Engine::strict(Transfer::Move, &control).without_renames();
        assert!(transfer_exact(&mut engine, &tree, &target).is_err());
        assert_eq!(names(&tree), ["a", "s"]);
        assert!(names(&place.to).is_empty());
        write(&target, "taken");
        let mut engine = Engine::strict(Transfer::Move, &control);
        assert!(matches!(
            transfer_exact(&mut engine, &tree, &target),
            Err(Error::Exists(_))
        ));
        assert_eq!(text(&target), "taken");
    }

    #[test]
    fn errors_are_explained() {
        let errno = |code: rustix::io::Errno| io::Error::from(code);
        let path = Path::new("/x/file");
        for (code, message) in [
            (rustix::io::Errno::BUSY, "file is in use by the system"),
            (
                rustix::io::Errno::FBIG,
                "file is too large for the target file system",
            ),
            (rustix::io::Errno::DQUOT, "file: the disk quota is used up"),
            (rustix::io::Errno::NOSPC, "/x/file: the disk is full"),
            (rustix::io::Errno::ACCESS, "/x/file: permission denied"),
        ] {
            assert_eq!(explain(path, errno(code)).to_string(), message);
        }
        assert_eq!(
            files::explain_new(Path::new("/x"), "a:b", errno(rustix::io::Errno::INVAL)).to_string(),
            "The name a:b is not allowed on the target file system"
        );
    }

    #[test]
    fn paths_are_tidied_without_following_links() {
        let place = place();
        let link = place.from.join("l");
        symlink(&place.to, &link).unwrap();
        let slashed = PathBuf::from(format!("{}/", link.display()));
        assert_eq!(tidy(&slashed).unwrap().as_os_str(), link.as_os_str());
        assert_eq!(
            tidy(&place.from.join("..").join("to")).unwrap().file_name(),
            place.to.file_name()
        );
        assert_eq!(tidy(&place.from.join("x/..")).ok(), None);
        assert_eq!(
            tidy(&place.to.join("..")).unwrap(),
            place.to.parent().unwrap()
        );
        assert_eq!(tidy(Path::new("/")).unwrap(), Path::new("/"));
        assert!(tidy(Path::new("")).is_err());
        assert!(tidy(Path::new("relative")).unwrap().is_absolute());
    }

    #[test]
    fn nested_and_repeated_paths_collapse() {
        let paths: Vec<PathBuf> = ["/b", "/a/x", "/a", "/a b", "/a/x/y", "/b"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(
            names::outermost(&paths),
            [Path::new("/b"), Path::new("/a"), Path::new("/a b")]
        );
    }
}
