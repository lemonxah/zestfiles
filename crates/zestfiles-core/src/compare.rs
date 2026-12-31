use crate::drives::Drives;
use crate::entry::hidden_names;
use crate::properties::is_virtual;
use crate::thumbs::open_regular;
use crate::{Control, Error, IoContext, Result};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, Metadata};
use std::io::{ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_millis(100);
const CHUNK: usize = 256 * 1024;
const READERS: usize = 4;
const SECOND: i128 = 1_000_000_000;
const GRAIN: i128 = 2 * SECOND;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    Only(Side),
    Newer(Side),
    Unlike,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Only,
    Newer,
    Older,
    Unlike,
    Inside(usize),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub only: [usize; 2],
    pub newer: [usize; 2],
    pub unlike: usize,
}

impl Counts {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub items: u64,
    pub read: u64,
    pub all: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    size: u64,
    modified: i128,
    node: (u64, u64),
}

impl Stamp {
    fn of(metadata: &Metadata) -> Self {
        Self {
            size: metadata.len(),
            modified: i128::from(metadata.mtime()) * SECOND + i128::from(metadata.mtime_nsec()),
            node: (metadata.dev(), metadata.ino()),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Comparison {
    differences: BTreeMap<PathBuf, What>,
    inside: HashMap<PathBuf, usize>,
    read: HashMap<PathBuf, ([Stamp; 2], bool)>,
    pub items: u64,
    pub unread: u64,
}

impl Comparison {
    pub fn is_same(&self) -> bool {
        self.differences.is_empty()
    }

    fn above<'a>(&self, path: &'a Path) -> Option<(&'a Path, What)> {
        path.ancestors()
            .find_map(|above| Some((above, *self.differences.get(above)?)))
    }

    pub fn is_missing(&self, path: &Path, side: Side) -> bool {
        self.above(path)
            .is_some_and(|(_, what)| what == What::Only(side.other()))
    }

    pub fn mark(&self, path: &Path, side: Side) -> Option<Mark> {
        if let Some((above, what)) = self.above(path) {
            return match what {
                What::Only(here) => (here == side).then_some(Mark::Only),
                _ if above != path => None,
                What::Newer(here) if here == side => Some(Mark::Newer),
                What::Newer(_) => Some(Mark::Older),
                What::Unlike => Some(Mark::Unlike),
            };
        }
        self.inside.get(path).copied().map(Mark::Inside)
    }

    fn within(&self, folder: &Path) -> impl Iterator<Item = (&Path, What)> {
        self.differences
            .range(folder.to_path_buf()..)
            .map(|(path, what)| (path.as_path(), *what))
            .take_while(move |(path, _)| path.starts_with(folder))
    }

    pub fn counts(&self, folder: &Path) -> Counts {
        let mut counts = Counts::default();
        for (_, what) in self.within(folder) {
            match what {
                What::Only(side) => counts.only[side as usize] += 1,
                What::Newer(side) => counts.newer[side as usize] += 1,
                What::Unlike => counts.unlike += 1,
            }
        }
        counts
    }

    pub fn wanted(&self, folder: &Path, from: Side, newer: bool) -> Vec<PathBuf> {
        self.within(folder)
            .filter(|(_, what)| *what == What::Only(from) || newer && *what == What::Newer(from))
            .map(|(path, _)| path.to_path_buf())
            .collect()
    }

    fn note(&mut self, path: PathBuf, what: What) {
        for above in path.ancestors().skip(1) {
            *self.inside.entry(above.to_path_buf()).or_default() += 1;
        }
        self.differences.insert(path, what);
    }
}

pub struct Task<'a> {
    pub folders: [&'a Path; 2],
    pub hidden: bool,
    pub drives: &'a Drives,
    pub known: Option<&'a Comparison>,
}

struct Teller<'a> {
    items: AtomicU64,
    read: AtomicU64,
    all: AtomicU64,
    told: Mutex<Instant>,
    tell: &'a (dyn Fn(Progress) + Sync),
}

impl Teller<'_> {
    fn now(&self) {
        (self.tell)(Progress {
            items: self.items.load(Ordering::Relaxed),
            read: self.read.load(Ordering::Relaxed),
            all: self.all.load(Ordering::Relaxed),
        });
    }

    fn sometimes(&self) {
        if let Ok(mut told) = self.told.try_lock()
            && told.elapsed() >= EVERY
        {
            *told = Instant::now();
            self.now();
        }
    }
}

type Items = BTreeMap<OsString, Metadata>;

fn items(folder: &Path, hidden: bool, control: &Control) -> Result<(Items, HashSet<OsString>)> {
    let mut found = Items::new();
    let mut left_out = HashSet::new();
    let unseen = if hidden {
        HashSet::new()
    } else {
        hidden_names(folder)
    };
    for item in fs::read_dir(folder).at(folder)? {
        control.check()?;
        let item = item.at(folder)?;
        let name = item.file_name();
        if !hidden && (name.as_bytes().starts_with(b".") || unseen.contains(&name)) {
            left_out.insert(name);
        } else if let Ok(metadata) = item.metadata() {
            found.insert(name, metadata);
        }
    }
    Ok((found, left_out))
}

struct Pair {
    path: PathBuf,
    stamps: [Stamp; 2],
}

fn newer(stamps: &[Stamp; 2]) -> What {
    let ahead = stamps[0].modified - stamps[1].modified;
    if ahead.abs() < GRAIN {
        What::Unlike
    } else if ahead > 0 {
        What::Newer(Side::Left)
    } else {
        What::Newer(Side::Right)
    }
}

fn fill(source: &mut fs::File, chunk: &mut [u8]) -> std::io::Result<usize> {
    let mut filled = 0;
    while filled < chunk.len() {
        match source.read(&mut chunk[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

fn has_same_contents(
    paths: [&Path; 2],
    size: u64,
    teller: &Teller,
    control: &Control,
) -> Result<bool> {
    let mut sources = [open_regular(paths[0])?, open_regular(paths[1])?];
    let length = CHUNK.min(usize::try_from(size).unwrap_or(CHUNK)).max(1);
    let mut chunks = [vec![0; length], vec![0; length]];
    loop {
        control.check()?;
        let mut read = [0; 2];
        for side in 0..2 {
            read[side] = fill(&mut sources[side], &mut chunks[side]).at(paths[side])?;
        }
        teller.read.fetch_add(read[0] as u64, Ordering::Relaxed);
        teller.sometimes();
        if read[0] != read[1] || chunks[0][..read[0]] != chunks[1][..read[1]] {
            return Ok(false);
        }
        if read[0] < length {
            return Ok(true);
        }
    }
}

fn is_same_kind(one: &Metadata, other: &Metadata) -> bool {
    one.file_type() == other.file_type()
}

pub fn compare(
    task: &Task,
    control: &Control,
    tell: &(dyn Fn(Progress) + Sync),
) -> Result<Comparison> {
    control.check()?;
    let mut real = Vec::new();
    for folder in task.folders {
        let path = fs::canonicalize(folder).at(folder)?;
        if is_virtual(&path) {
            return Err(Error::Invalid(format!(
                "The files in {} are not on a disk",
                folder.display()
            )));
        }
        real.push(path);
    }
    if real[0].starts_with(&real[1]) || real[1].starts_with(&real[0]) {
        return Err(Error::Invalid(if real[0] == real[1] {
            "Both sides show the same folder".into()
        } else {
            "One of the folders is inside the other".into()
        }));
    }
    let teller = Teller {
        items: AtomicU64::new(0),
        read: AtomicU64::new(0),
        all: AtomicU64::new(0),
        told: Mutex::new(Instant::now()),
        tell,
    };
    let mut result = Comparison::default();
    let mut pairs: Vec<Pair> = Vec::new();
    let mut waiting = vec![PathBuf::new()];
    while let Some(folder) = waiting.pop() {
        control.check()?;
        let places = task.folders.map(|root| {
            if folder.as_os_str().is_empty() {
                root.to_path_buf()
            } else {
                root.join(&folder)
            }
        });
        let read = |side: usize| items(&places[side], task.hidden, control);
        let ((left, left_out), (mut right, right_out)) = match (read(0), read(1)) {
            (Ok(left), Ok(right)) => (left, right),
            (Err(Error::Cancelled), _) | (_, Err(Error::Cancelled)) => {
                return Err(Error::Cancelled);
            }
            (Err(error), _) | (_, Err(error)) if folder.as_os_str().is_empty() => {
                return Err(error);
            }
            _ => {
                result.unread += 1;
                continue;
            }
        };
        for (name, one) in left {
            teller.items.fetch_add(1, Ordering::Relaxed);
            let path = folder.join(&name);
            let Some(other) = right.remove(&name) else {
                if !right_out.contains(&name) {
                    result.note(path, What::Only(Side::Left));
                }
                continue;
            };
            if !is_same_kind(&one, &other) {
                result.note(path, What::Unlike);
            } else if one.is_dir() {
                waiting.push(path);
            } else if one.is_symlink() {
                let targets = places
                    .each_ref()
                    .map(|place| fs::read_link(place.join(&name)).ok());
                if targets[0] != targets[1] {
                    result.note(path, What::Unlike);
                }
            } else if one.is_file() {
                let stamps = [Stamp::of(&one), Stamp::of(&other)];
                let apart = (stamps[0].modified - stamps[1].modified).abs();
                if stamps[0].size != stamps[1].size {
                    result.note(path, newer(&stamps));
                } else if apart >= GRAIN && stamps[0].node != stamps[1].node && one.len() > 0 {
                    pairs.push(Pair { path, stamps });
                }
            }
        }
        for name in right.into_keys() {
            teller.items.fetch_add(1, Ordering::Relaxed);
            if !left_out.contains(&name) {
                result.note(folder.join(name), What::Only(Side::Right));
            }
        }
        teller.sometimes();
    }
    let known = |pair: &Pair| {
        let (stamps, same) = task.known?.read.get(&pair.path)?;
        (*stamps == pair.stamps).then_some(*same)
    };
    let (seen, unseen): (Vec<Pair>, Vec<Pair>) =
        pairs.into_iter().partition(|pair| known(pair).is_some());
    let mut answers: Vec<(Pair, Option<bool>)> = seen
        .into_iter()
        .map(|pair| {
            let same = known(&pair);
            (pair, same)
        })
        .collect();
    let all = unseen.iter().map(|pair| pair.stamps[0].size).sum();
    teller.all.store(all, Ordering::Relaxed);
    teller.now();
    let slow = task.folders.iter().any(|folder| {
        let place = task.drives.place(folder);
        place.is_some_and(|place| place.rotational)
    });
    let cores = std::thread::available_parallelism().map_or(2, std::num::NonZero::get);
    let readers = if slow { 1 } else { cores.min(READERS) };
    let next = AtomicUsize::new(0);
    let found: Mutex<Vec<(usize, Option<bool>)>> = Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..readers.min(unseen.len()) {
            scope.spawn(|| {
                while !control.is_cancelled() {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(pair) = unseen.get(at) else {
                        break;
                    };
                    let paths = task.folders.map(|root| root.join(&pair.path));
                    let paths = [paths[0].as_path(), paths[1].as_path()];
                    let size = pair.stamps[0].size;
                    let same = has_same_contents(paths, size, &teller, control).ok();
                    let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
                    found.push((at, same));
                }
            });
        }
    });
    control.check()?;
    let found: HashMap<usize, Option<bool>> = found
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .into_iter()
        .collect();
    answers.extend(unseen.into_iter().enumerate().map(|(at, pair)| {
        let same = found.get(&at).copied().flatten();
        (pair, same)
    }));
    for (pair, same) in answers {
        match same {
            Some(same) => {
                result.read.insert(pair.path.clone(), (pair.stamps, same));
                if !same {
                    result.note(pair.path, newer(&pair.stamps));
                }
            }
            None => {
                result.unread += 1;
                result.note(pair.path, What::Unlike);
            }
        }
    }
    result.items = teller.items.into_inner();
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::time::SystemTime;

    struct Place(tempfile::TempDir);

    impl Place {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            fs::create_dir(folder.path().join("left")).unwrap();
            fs::create_dir(folder.path().join("right")).unwrap();
            Self(folder)
        }

        fn at(&self, path: &str) -> PathBuf {
            self.0.path().join(path)
        }

        fn write(&self, path: &str, contents: impl AsRef<[u8]>, age: u64) {
            let path = self.at(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, contents).unwrap();
            let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 - age);
            let file = fs::File::options().write(true).open(path).unwrap();
            file.set_modified(time).unwrap();
        }

        fn run(&self, hidden: bool, known: Option<&Comparison>) -> (Comparison, Progress) {
            let task = Task {
                folders: [&self.at("left"), &self.at("right")],
                hidden,
                drives: &Drives::none(),
                known,
            };
            let last = Mutex::new(Progress::default());
            let result = compare(&task, &Control::default(), &|progress| {
                *last.lock().unwrap() = progress;
            });
            (result.unwrap(), last.into_inner().unwrap())
        }

        fn compared(&self) -> Comparison {
            self.run(false, None).0
        }
    }

    fn found(result: &Comparison) -> Vec<(&str, What)> {
        result
            .differences
            .iter()
            .map(|(path, what)| (path.to_str().unwrap(), *what))
            .collect()
    }

    #[test]
    fn differences_are_found_in_all_folders() {
        let place = Place::new();
        place.write("left/same.txt", "same", 5);
        place.write("right/same.txt", "same", 5);
        place.write("left/touched.txt", "same", 5);
        place.write("right/touched.txt", "same", 900);
        place.write("left/deep/newer.txt", "longer text", 5);
        place.write("right/deep/newer.txt", "text", 900);
        place.write("left/deep/older.txt", "one", 900);
        place.write("right/deep/older.txt", "two", 5);
        place.write("left/deep/unlike.txt", "one", 5);
        place.write("right/deep/unlike.txt", "other", 5);
        place.write("left/new/a/b.txt", "text", 5);
        place.write("right/deep/right.txt", "text", 5);
        place.write("left/kind", "text", 5);
        fs::create_dir(place.at("right/kind")).unwrap();
        let result = place.compared();
        assert_eq!(
            found(&result),
            [
                ("deep/newer.txt", What::Newer(Side::Left)),
                ("deep/older.txt", What::Newer(Side::Right)),
                ("deep/right.txt", What::Only(Side::Right)),
                ("deep/unlike.txt", What::Unlike),
                ("kind", What::Unlike),
                ("new", What::Only(Side::Left)),
            ]
        );
        assert!(!result.is_same());
        assert_eq!((result.items, result.unread), (9, 0));
        assert_eq!(
            result.counts(Path::new("")),
            Counts {
                only: [1, 1],
                newer: [1, 1],
                unlike: 2
            }
        );
        assert_eq!(
            result.counts(Path::new("deep")),
            Counts {
                only: [0, 1],
                newer: [1, 1],
                unlike: 1
            }
        );
        assert!(result.counts(Path::new("dee")).is_empty());
    }

    #[test]
    fn items_get_the_mark_of_their_side() {
        let place = Place::new();
        place.write("left/deep/newer.txt", "longer text", 5);
        place.write("right/deep/newer.txt", "text", 900);
        place.write("left/new/a/b.txt", "text", 5);
        place.write("left/same", "text", 5);
        place.write("right/same", "text", 5);
        let result = place.compared();
        let mark = |path: &str, side| result.mark(Path::new(path), side);
        assert_eq!(mark("deep/newer.txt", Side::Left), Some(Mark::Newer));
        assert_eq!(mark("deep/newer.txt", Side::Right), Some(Mark::Older));
        assert_eq!(mark("deep", Side::Right), Some(Mark::Inside(1)));
        assert_eq!(mark("new", Side::Left), Some(Mark::Only));
        assert_eq!(mark("new/a/b.txt", Side::Left), Some(Mark::Only));
        assert_eq!(mark("same", Side::Left), None);
        assert!(result.is_missing(Path::new("new/a"), Side::Right));
        assert!(!result.is_missing(Path::new("new/a"), Side::Left));
        assert!(!result.is_missing(Path::new("deep"), Side::Right));
        let wanted = |folder: &str, from, newer| result.wanted(Path::new(folder), from, newer);
        assert_eq!(wanted("", Side::Left, false), [Path::new("new")]);
        assert_eq!(
            wanted("", Side::Left, true),
            [Path::new("deep/newer.txt"), Path::new("new")]
        );
        assert!(wanted("", Side::Right, true).is_empty());
        assert!(wanted("deep", Side::Left, false).is_empty());
    }

    #[test]
    fn hidden_files_and_links_are_compared_when_they_are_wanted() {
        let place = Place::new();
        place.write("left/.secret", "text", 5);
        place.write("left/listed", "text", 5);
        place.write("left/.hidden", "listed\n", 5);
        place.write("right/listed", "other text", 5);
        symlink("one", place.at("left/link")).unwrap();
        symlink("two", place.at("right/link")).unwrap();
        symlink("one", place.at("left/again")).unwrap();
        symlink("one", place.at("right/again")).unwrap();
        assert_eq!(found(&place.compared()), [("link", What::Unlike)]);
        let (all, _) = place.run(true, None);
        assert_eq!(all.differences.len(), 4);
    }

    #[test]
    fn contents_are_read_again_only_after_a_change() {
        let place = Place::new();
        place.write("left/a", "same", 5);
        place.write("right/a", "same", 900);
        place.write("left/b", "one", 5);
        place.write("right/b", "two", 900);
        let (first, progress) = place.run(false, None);
        assert_eq!(progress.all, 7);
        assert_eq!(found(&first), [("b", What::Newer(Side::Left))]);
        let (second, progress) = place.run(false, Some(&first));
        assert_eq!(progress.all, 0);
        assert_eq!(second, first);
        place.write("right/a", "text", 800);
        let (third, progress) = place.run(false, Some(&second));
        assert_eq!(progress.all, 4);
        assert_eq!(third.differences.len(), 2);
    }

    #[test]
    fn unreadable_folders_and_files_are_counted() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        let place = Place::new();
        place.write("left/deep/a", "text", 5);
        place.write("right/deep/b", "text", 5);
        place.write("left/c", "text", 5);
        place.write("right/c", "text", 900);
        let closed = fs::Permissions::from_mode(0o0);
        fs::set_permissions(place.at("left/deep"), closed.clone()).unwrap();
        fs::set_permissions(place.at("right/c"), closed).unwrap();
        let result = place.compared();
        fs::set_permissions(place.at("left/deep"), fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(found(&result), [("c", What::Unlike)]);
        assert_eq!(result.unread, 2);
    }

    #[test]
    fn folders_that_cannot_be_compared_are_refused() {
        let place = Place::new();
        place.write("left/deep/a", "text", 5);
        let refused = |one: &Path, other: &Path, control: &Control| {
            let task = Task {
                folders: [one, other],
                hidden: false,
                drives: &Drives::none(),
                known: None,
            };
            compare(&task, control, &|_| {}).unwrap_err().to_string()
        };
        let control = Control::default();
        let left = place.at("left");
        assert!(refused(&left, &left, &control).contains("same folder"));
        assert!(refused(&left, &place.at("left/deep"), &control).contains("inside"));
        symlink(&left, place.at("link")).unwrap();
        assert!(refused(&left, &place.at("link"), &control).contains("same folder"));
        refused(&left, &place.at("none"), &control);
        refused(&left, Path::new("/proc"), &control);
        control.cancel();
        refused(&left, &place.at("right"), &control);
    }
}
