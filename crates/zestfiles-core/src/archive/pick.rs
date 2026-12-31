use super::extract::{Means, Meter, Work, keep_stream_details, means, survey};
use super::stage::{self, Cleaning, Contents, Staging};
use super::tool::{OUTSIDE, Tools};
use super::{Catalog, Item, Skipped, Task, names, room};
use crate::drives::Drives;
use crate::entry::display_name;
use crate::ops::{
    self, Answered, Conflict, Decision, Observer, OnFailure, Outcome, Question, Transfer,
};
use crate::undo::Change;
use crate::{Control, Error, IoContext, Progress, Result};
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

const ARGUMENT_LIMIT: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    pub archive: PathBuf,
    pub inside: PathBuf,
    pub names: Vec<String>,
    pub bytes: u64,
}

impl Choice {
    pub fn paths(&self) -> Vec<PathBuf> {
        let folder = self.archive.join(&self.inside);
        self.names.iter().map(|name| folder.join(name)).collect()
    }

    fn wanted(&self) -> Vec<String> {
        self.names
            .iter()
            .map(|name| self.inside.join(name).to_string_lossy().into_owned())
            .collect()
    }
}

#[derive(Debug)]
pub struct Unpacked {
    pub outcome: Outcome,
    pub skipped: Vec<Skipped>,
}

struct Relay<'a> {
    inner: &'a dyn Observer,
    root: &'a Path,
    shown: PathBuf,
}

impl Relay<'_> {
    fn translate(&self, path: &Path) -> PathBuf {
        path.strip_prefix(self.root)
            .map_or_else(|_| path.to_path_buf(), |rest| self.shown.join(rest))
    }

    fn explain(&self, error: Error) -> Error {
        match error {
            Error::Io { path, source } => Error::Io {
                path: self.translate(&path),
                source,
            },
            other => other,
        }
    }
}

impl Observer for Relay<'_> {
    fn progress(&self, progress: &Progress) {
        if progress.writing {
            self.inner.progress(progress);
        }
    }

    fn conflict(&self, conflict: &Conflict) -> Decision {
        let mut conflict = conflict.clone();
        conflict.source.path = self.translate(&conflict.source.path);
        self.inner.conflict(&conflict)
    }

    fn failure(&self, path: &Path, error: &Error) -> OnFailure {
        self.inner.failure(&self.translate(path), error)
    }

    fn question(&self, question: &Question) -> Answered {
        self.inner.question(question)
    }
}

fn locate(root: &Path, relative: &Path) -> Option<PathBuf> {
    let mut place = root.to_path_buf();
    let count = relative.iter().count();
    for (index, name) in relative.iter().enumerate() {
        let exact = place.join(name);
        place = if fs::symlink_metadata(&exact).is_ok() {
            exact
        } else {
            fs::read_dir(&place)
                .ok()?
                .flatten()
                .find(|entry| entry.file_name().to_string_lossy() == name.to_string_lossy())?
                .path()
        };
        let metadata = fs::symlink_metadata(&place).ok()?;
        if index + 1 < count && !metadata.is_dir() {
            return None;
        }
    }
    Some(place)
}

fn is_within(path: &str, wanted: &str) -> bool {
    path.strip_prefix(wanted)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

struct Picked {
    root: PathBuf,
    contents: Contents,
    skipped: Vec<Skipped>,
}

fn attempt(
    work: &Work,
    chain: &[Means],
    choice: &Choice,
    meter: &mut Meter,
) -> Result<Option<Picked>> {
    let (means, refused) = work.unpack(chain, meter)?;
    let selective = !work.wanted.is_empty();
    if selective && !refused.is_empty() {
        return Ok(None);
    }
    let files = &work.staging.files;
    if let Means::Stream(_) = means {
        keep_stream_details(work.archive, &files.join(names::stem(work.archive)));
    }
    let by_seven_zip = means == Means::SevenZip;
    let cleaning = Cleaning {
        placeholders: if by_seven_zip { &refused } else { &[] },
        charset: work.details.charset.filter(|_| by_seven_zip),
        writable: work.format == super::Format::Iso,
    };
    let mut contents = stage::clean(files, &cleaning, work.control)?;
    let mut skipped = refused;
    skipped.append(&mut contents.skipped);

    let root = work.staging.path("picked");
    stage::remove_all(&root).at(&root)?;
    fs::create_dir(&root).at(&root)?;
    let mut parent = None;
    let mut chosen: HashSet<OsString> = HashSet::new();
    let mut missing = Vec::new();
    for wanted in choice.wanted() {
        let Some(found) = locate(files, Path::new(&wanted)) else {
            missing.push(wanted);
            continue;
        };
        let (Some(folder), Some(name)) = (found.parent(), found.file_name()) else {
            continue;
        };
        let target = root.join(name);
        fs::rename(&found, &target).at(&found)?;
        chosen.insert(name.to_os_string());
        parent.get_or_insert_with(|| folder.strip_prefix(files).unwrap_or(folder).to_path_buf());
    }
    if selective && !missing.is_empty() {
        return Ok(None);
    }
    contents.keep_only(&parent.unwrap_or_default(), &chosen);
    while stage::drop_escaping_links(&root, &mut contents, false)? > 0 {}
    let inside = choice.inside.to_string_lossy();
    skipped.extend(contents.skipped.drain(..).map(|item| Skipped {
        path: if inside.is_empty() {
            item.path
        } else {
            format!("{inside}/{}", item.path)
        },
        reason: if item.reason == OUTSIDE {
            "is a link to something that was not extracted".into()
        } else {
            item.reason
        },
    }));
    let wanted = choice.wanted();
    skipped.retain(|item| wanted.iter().any(|wanted| is_within(&item.path, wanted)));
    for path in missing {
        if !skipped.iter().any(|item| item.path == path) {
            skipped.push(Skipped {
                reason: "could not be read from the archive".into(),
                path,
            });
        }
    }
    Ok(Some(Picked {
        root,
        contents,
        skipped,
    }))
}

fn pick<'a>(
    work: &mut Work<'a>,
    choice: &Choice,
    wanted: &'a [String],
    meter: &mut Meter,
) -> Result<Picked> {
    let chain = means(
        work.format,
        names::is_split(work.archive),
        work.details,
        work.tools,
    )?;
    let length: usize = wanted.iter().map(String::len).sum();
    let exact = !wanted.iter().any(|name| name.contains('\u{fffd}'));
    let nothing: &'a [String] = &[];
    let selections = [
        (exact && length <= ARGUMENT_LIMIT).then_some(wanted),
        Some(nothing),
    ];
    for selection in selections.into_iter().flatten() {
        work.control.check()?;
        work.staging.clear()?;
        work.wanted = selection;
        match attempt(work, &chain, choice, meter) {
            Ok(Some(picked)) => return Ok(picked),
            Ok(None) => {}
            Err(Error::Invalid(_) | Error::Command { .. }) if !selection.is_empty() => {}
            Err(error) => return Err(error),
        }
    }
    Err(Error::Invalid(format!(
        "{} could not be read",
        display_name(work.archive)
    )))
}

fn nothing_left(choice: &Choice, skipped: &[Skipped]) -> Error {
    let archive = display_name(&choice.archive);
    match skipped {
        [only] => Error::Invalid(format!("{} in {archive} {}", only.path, only.reason)),
        _ => Error::Invalid(format!(
            "{archive} contains nothing here that can be extracted safely"
        )),
    }
}

pub fn take_out(
    choice: &Choice,
    folder: &Path,
    password: Option<&str>,
    control: &Control,
    observer: &dyn Observer,
) -> Result<Unpacked> {
    let task = Task {
        drives: &Drives::system(),
        replaced: None,
        control,
        observer,
    };
    take_out_on(&task, choice, folder, password, None)
}

pub fn take_out_on(
    task: &Task<'_>,
    choice: &Choice,
    folder: &Path,
    password: Option<&str>,
    known: Option<&Catalog>,
) -> Result<Unpacked> {
    take_out_with(
        task,
        choice,
        folder,
        &Tools::find(),
        super::given(password),
        known,
    )
}

pub(super) fn take_out_with(
    task: &Task<'_>,
    choice: &Choice,
    folder: &Path,
    tools: &Tools,
    password: Option<&str>,
    known: Option<&Catalog>,
) -> Result<Unpacked> {
    let (control, observer) = (task.control, task.observer);
    control.check()?;
    let (path, format) = super::open(&choice.archive, control)?;
    let details = survey(&path, format, tools, password, control)?;
    let wanted = choice.wanted();
    let locked = details
        .encrypted
        .iter()
        .any(|(path, _)| wanted.iter().any(|wanted| is_within(path, wanted)));
    if locked && password.is_none() {
        return Err(Error::PasswordNeeded);
    }
    if !fs::metadata(folder).at(folder)?.is_dir() {
        return Err(Error::Invalid(format!(
            "{} is not a folder",
            folder.display()
        )));
    }
    let listed: Vec<&Item> = match (details.items.as_slice(), known) {
        ([], Some(catalog)) => catalog.items().collect(),
        (items, _) => items.iter().collect(),
    };
    let taken = listed
        .into_iter()
        .filter(|item| wanted.iter().any(|wanted| is_within(&item.path, wanted)));
    room::check(task, folder, taken, choice.bytes)?;
    let total = match details.total() {
        0 => fs::metadata(&*path).at(&*path)?.len(),
        _ => choice.bytes,
    };
    let progress = |progress: &Progress| observer.progress(progress);
    let mut meter = Meter::new(&progress, total, display_name(&path));
    let staging = Staging::new(folder)?;
    let mut work = Work {
        archive: &path,
        format,
        folder,
        password,
        details: &details,
        tools,
        staging: &staging,
        wanted: &[],
        control,
    };
    let picked = pick(&mut work, choice, &wanted, &mut meter)?;
    let ready: Vec<PathBuf> = stage::top_level(&picked.root)?
        .into_iter()
        .map(|(name, _)| picked.root.join(name))
        .collect();
    if ready.is_empty() {
        return Err(nothing_left(choice, &picked.skipped));
    }
    control.check()?;
    let relay = Relay {
        inner: observer,
        root: &picked.root,
        shown: choice.archive.join(&choice.inside),
    };
    let mut outcome = ops::transfer_on(
        task.drives,
        task.replaced,
        Transfer::Move,
        &ready,
        folder,
        control,
        &relay,
    )?;
    let moved: Vec<(PathBuf, PathBuf)> = outcome
        .changes
        .iter()
        .filter_map(|change| match change {
            Change::Moved { from, to } | Change::Copied { from, to } => {
                Some((from.clone(), to.clone()))
            }
            _ => None,
        })
        .collect();
    stage::restore_modes(&picked.contents, |path| {
        let source = picked.root.join(path);
        moved
            .iter()
            .find_map(|(from, to)| Some(to.join(source.strip_prefix(from).ok()?)))
    });
    outcome.changes = outcome
        .changes
        .into_iter()
        .filter_map(|change| match change {
            Change::Moved { to, .. } | Change::Copied { to, .. } | Change::Created(to) => {
                Some(Change::Created(to))
            }
            Change::Trashed(item) => Some(Change::Trashed(item)),
            _ => None,
        })
        .collect();
    outcome.skipped = outcome
        .skipped
        .iter()
        .map(|path| relay.translate(path))
        .collect();
    outcome.failed = std::mem::take(&mut outcome.failed)
        .into_iter()
        .map(|(path, error)| (relay.translate(&path), relay.explain(error)))
        .collect();
    meter.finish(ready.len() as u64);
    Ok(Unpacked {
        outcome,
        skipped: picked.skipped,
    })
}
