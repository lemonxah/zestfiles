use crate::drives::Drives;
use crate::entry::hidden_names;
use crate::properties::is_virtual;
use crate::space::borders::Borders;
use crate::thumbs::open_regular;
use crate::{Control, Entry, Error, IoContext, Result, entry};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

const START: u64 = 64 * 1024;
const CHUNK: usize = 512 * 1024;
const WALKERS: usize = 8;
const READERS: usize = 4;
const EVERY: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub files: u64,
    pub read: u64,
    pub all: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copy {
    pub path: PathBuf,
    pub modified: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Set {
    pub bytes: u64,
    pub copies: Vec<Copy>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub sets: Vec<Set>,
    pub unread: u64,
}

impl Found {
    pub fn still_there(&self, control: &Control) -> Vec<Entry> {
        let mut entries = Vec::new();
        for set in &self.sets {
            if control.is_cancelled() {
                break;
            }
            let copies = set.copies.iter().filter_map(|copy| {
                let entry = entry::read(&copy.path).ok()?;
                let same = entry.kind == entry::Kind::File
                    && entry.size == set.bytes
                    && entry.modified == copy.modified;
                same.then_some(entry)
            });
            let copies: Vec<Entry> = copies.collect();
            if copies.len() > 1 {
                entries.extend(copies);
            }
        }
        entries
    }
}

pub struct Task<'a> {
    pub root: &'a Path,
    pub hidden: bool,
    pub without: &'a [PathBuf],
    pub drives: &'a Drives,
}

struct File {
    path: PathBuf,
    modified: Option<SystemTime>,
    size: u64,
    node: (u64, u64),
}

struct Teller<'a> {
    files: AtomicU64,
    read: AtomicU64,
    all: AtomicU64,
    unread: AtomicU64,
    told: Mutex<Instant>,
    tell: &'a (dyn Fn(Progress) + Sync),
}

impl Teller<'_> {
    fn now(&self) {
        (self.tell)(Progress {
            files: self.files.load(Ordering::Relaxed),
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

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Line {
    waiting: Vec<(PathBuf, u64)>,
    working: usize,
    files: Vec<File>,
}

struct Walk<'a> {
    task: &'a Task<'a>,
    borders: Borders,
    control: &'a Control,
    teller: &'a Teller<'a>,
}

impl Walk<'_> {
    fn read(&self, folder: &Path, device: u64) -> std::io::Result<Line> {
        let mut line = Line {
            waiting: Vec::new(),
            working: 0,
            files: Vec::new(),
        };
        let closed = self.borders.closed_in(folder);
        let unseen: HashSet<OsString> = if self.task.hidden {
            HashSet::new()
        } else {
            hidden_names(folder)
        };
        for item in fs::read_dir(folder)? {
            if self.control.is_cancelled() {
                break;
            }
            let Ok(item) = item else {
                continue;
            };
            let name = item.file_name();
            let is_hidden = name.as_bytes().starts_with(b".") || unseen.contains(&name);
            if (is_hidden && !self.task.hidden) || closed.is_some_and(|names| names.contains(&name))
            {
                continue;
            }
            let Ok(metadata) = item.metadata() else {
                self.teller.unread.fetch_add(1, Ordering::Relaxed);
                continue;
            };
            let near = metadata.dev() == device;
            if metadata.is_dir() {
                let path = item.path();
                if (near || self.borders.opens(folder, &name)) && !self.task.without.contains(&path)
                {
                    line.waiting.push((path, metadata.dev()));
                }
            } else if metadata.is_file() && near {
                self.teller.files.fetch_add(1, Ordering::Relaxed);
                if metadata.len() > 0 {
                    line.files.push(File {
                        path: item.path(),
                        modified: metadata.modified().ok(),
                        size: metadata.len(),
                        node: (metadata.dev(), metadata.ino()),
                    });
                }
            }
        }
        self.teller.sometimes();
        Ok(line)
    }

    fn work(&self, line: &Mutex<Line>, more: &Condvar) {
        let mut held = lock(line);
        loop {
            let Some((path, device)) = held.waiting.pop() else {
                if held.working == 0 {
                    more.notify_all();
                    return;
                }
                held = more.wait(held).unwrap_or_else(PoisonError::into_inner);
                continue;
            };
            held.working += 1;
            drop(held);
            let found = if self.control.is_cancelled() {
                None
            } else {
                let found = self.read(&path, device).ok();
                if found.is_none() {
                    self.teller.unread.fetch_add(1, Ordering::Relaxed);
                }
                found
            };
            held = lock(line);
            held.working -= 1;
            if let Some(found) = found {
                held.waiting.extend(found.waiting);
                held.files.extend(found.files);
            }
            more.notify_all();
        }
    }
}

fn same_size(files: Vec<File>) -> Vec<Vec<File>> {
    let mut sizes: HashMap<u64, Vec<File>> = HashMap::new();
    for file in files {
        sizes.entry(file.size).or_default().push(file);
    }
    sizes
        .into_values()
        .filter(|files| files.len() > 1)
        .filter_map(|mut files| {
            files.sort_by(|one, other| one.path.cmp(&other.path));
            let mut nodes = HashSet::new();
            files.retain(|file| nodes.insert(file.node));
            (files.len() > 1).then_some(files)
        })
        .collect()
}

fn hash(file: &File, most: u64, teller: &Teller, control: &Control) -> Result<blake3::Hash> {
    let mut source = open_regular(&file.path)?;
    let wanted = file.size.min(most);
    let mut hasher = blake3::Hasher::new();
    let mut chunk = vec![0; CHUNK.min(usize::try_from(wanted).unwrap_or(CHUNK)).max(1)];
    let mut done = 0;
    while done < wanted {
        control.check()?;
        let room = usize::try_from(wanted - done).unwrap_or(CHUNK).min(CHUNK);
        let read = match source.read(&mut chunk[..room]) {
            Ok(0) => {
                return Err(Error::Invalid(format!(
                    "{} changed while it was read",
                    file.path.display()
                )));
            }
            Ok(read) => read,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return Err(error).at(&file.path),
        };
        hasher.update(&chunk[..read]);
        done += read as u64;
        if most == u64::MAX {
            teller.read.fetch_add(read as u64, Ordering::Relaxed);
        }
        teller.sometimes();
    }
    Ok(hasher.finalize())
}

fn same_contents(
    groups: Vec<Vec<File>>,
    most: u64,
    readers: usize,
    teller: &Teller,
    control: &Control,
) -> Result<Vec<Vec<File>>> {
    let files: Vec<(usize, File)> = groups
        .into_iter()
        .enumerate()
        .flat_map(|(at, files)| files.into_iter().map(move |file| (at, file)))
        .collect();
    let next = AtomicUsize::new(0);
    let hashes: Mutex<Vec<(usize, blake3::Hash)>> = Mutex::default();
    std::thread::scope(|scope| {
        for _ in 0..readers.min(files.len()) {
            scope.spawn(|| {
                while !control.is_cancelled()
                    && let at = next.fetch_add(1, Ordering::Relaxed)
                    && let Some((_, file)) = files.get(at)
                {
                    match hash(file, most, teller, control) {
                        Ok(found) => lock(&hashes).push((at, found)),
                        Err(Error::Cancelled) => {}
                        Err(_) => {
                            teller.unread.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            });
        }
    });
    control.check()?;
    let mut hashes = hashes.into_inner().unwrap_or_else(PoisonError::into_inner);
    hashes.sort_by_key(|(at, _)| *at);
    let mut files: Vec<Option<(usize, File)>> = files.into_iter().map(Some).collect();
    let mut same: HashMap<(usize, blake3::Hash), Vec<File>> = HashMap::new();
    for (at, hash) in hashes {
        if let Some((group, file)) = files[at].take() {
            same.entry((group, hash)).or_default().push(file);
        }
    }
    Ok(same.into_values().filter(|files| files.len() > 1).collect())
}

pub fn find(task: &Task, control: &Control, tell: &(dyn Fn(Progress) + Sync)) -> Result<Found> {
    control.check()?;
    if fs::canonicalize(task.root).is_ok_and(|real| is_virtual(&real)) {
        return Err(Error::Invalid(format!(
            "The files in {} are not on a disk",
            task.root.display()
        )));
    }
    let top = fs::metadata(task.root).at(task.root)?;
    let teller = Teller {
        files: AtomicU64::new(0),
        read: AtomicU64::new(0),
        all: AtomicU64::new(0),
        unread: AtomicU64::new(0),
        told: Mutex::new(Instant::now()),
        tell,
    };
    let walk = Walk {
        task,
        borders: Borders::around(task.root),
        control,
        teller: &teller,
    };
    let first = walk.read(task.root, top.dev()).at(task.root)?;
    let (line, more) = (Mutex::new(first), Condvar::new());
    let cores = std::thread::available_parallelism().map_or(2, std::num::NonZero::get);
    std::thread::scope(|scope| {
        for _ in 0..cores.min(WALKERS) {
            scope.spawn(|| walk.work(&line, &more));
        }
    });
    control.check()?;
    let files = line
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .files;
    teller.now();
    let slow = task
        .drives
        .place(task.root)
        .is_some_and(|place| place.rotational);
    let readers = if slow { 1 } else { cores.min(READERS) };
    let groups = same_size(files);
    let alike = same_contents(groups, START, readers, &teller, control)?;
    let (short, long): (Vec<_>, Vec<_>) = alike
        .into_iter()
        .partition(|files| files.iter().all(|file| file.size <= START));
    let all = long.iter().flatten().map(|file| file.size).sum();
    teller.all.store(all, Ordering::Relaxed);
    teller.now();
    let mut same = same_contents(long, u64::MAX, readers, &teller, control)?;
    same.extend(short);
    let mut sets: Vec<Set> = same
        .into_iter()
        .map(|files| Set {
            bytes: files[0].size,
            copies: files
                .into_iter()
                .map(|file| Copy {
                    path: file.path,
                    modified: file.modified,
                })
                .collect(),
        })
        .collect();
    sets.sort_by(|one, other| {
        other
            .bytes
            .cmp(&one.bytes)
            .then_with(|| one.copies[0].path.cmp(&other.copies[0].path))
    });
    Ok(Found {
        sets,
        unread: teller.unread.into_inner(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    fn write(path: PathBuf, contents: impl AsRef<[u8]>) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn search(root: &Path, hidden: bool) -> Found {
        search_without(root, hidden, &[])
    }

    fn search_without(root: &Path, hidden: bool, without: &[PathBuf]) -> Found {
        let task = Task {
            root,
            hidden,
            without,
            drives: &Drives::none(),
        };
        find(&task, &Control::default(), &|_| {}).unwrap()
    }

    fn names(root: &Path, found: &Found) -> Vec<Vec<String>> {
        let name = |copy: &Copy| {
            let path = copy.path.strip_prefix(root).unwrap();
            path.to_string_lossy().into_owned()
        };
        found
            .sets
            .iter()
            .map(|set| set.copies.iter().map(name).collect())
            .collect()
    }

    #[test]
    fn files_with_the_same_contents_are_found_in_all_folders() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        write(root.join("one.txt"), "same");
        write(root.join("deep/er/two.txt"), "same");
        write(root.join("three.txt"), "text");
        write(root.join("empty"), "");
        write(root.join("deep/empty"), "");
        write(root.join("alone"), "nothing like it");
        let large = vec![7; 300_000];
        write(root.join("large"), &large);
        write(root.join("deep/large"), &large);
        write(root.join("large copy"), &large);
        let found = search(root, false);
        assert_eq!(
            names(root, &found),
            [
                vec!["deep/large", "large", "large copy"],
                vec!["deep/er/two.txt", "one.txt"]
            ]
        );
        assert_eq!((found.sets[0].bytes, found.sets[1].bytes), (300_000, 4));
        assert_eq!(found.unread, 0);
        assert_eq!(found.still_there(&Control::default()).len(), 5);
    }

    #[test]
    fn a_difference_at_the_end_is_noticed() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let mut large = vec![7; 300_000];
        write(root.join("a"), &large);
        write(root.join("b"), &large);
        large[299_999] = 8;
        write(root.join("c"), &large);
        assert_eq!(names(root, &search(root, false)), [vec!["a", "b"]]);
    }

    #[test]
    fn links_are_no_copies() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        write(root.join("a"), "same");
        fs::hard_link(root.join("a"), root.join("b")).unwrap();
        symlink(root.join("a"), root.join("c")).unwrap();
        symlink(root, root.join("again")).unwrap();
        assert!(search(root, false).sets.is_empty());
        write(root.join("d"), "same");
        assert_eq!(names(root, &search(root, false)), [vec!["a", "d"]]);
    }

    #[test]
    fn hidden_files_count_only_when_they_are_wanted() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        write(root.join("a"), "same");
        write(root.join(".b"), "same");
        write(root.join(".cache/c"), "same");
        write(root.join("listed/d"), "same");
        write(root.join(".hidden"), "listed\n");
        assert!(search(root, false).sets.is_empty());
        assert_eq!(
            names(root, &search(root, true)),
            [vec![".b", ".cache/c", "a", "listed/d"]]
        );
        let without = [root.join(".cache")];
        assert_eq!(
            names(root, &search_without(root, true, &without)),
            [vec![".b", "a", "listed/d"]]
        );
    }

    #[test]
    fn unreadable_files_are_counted_and_left_out() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for name in ["a", "b", "c"] {
            write(root.join(name), "same");
        }
        write(root.join("closed/d"), "same");
        fs::set_permissions(root.join("c"), fs::Permissions::from_mode(0o0)).unwrap();
        fs::set_permissions(root.join("closed"), fs::Permissions::from_mode(0o0)).unwrap();
        let found = search(root, false);
        fs::set_permissions(root.join("closed"), fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(names(root, &found), [vec!["a", "b"]]);
        assert_eq!(found.unread, 2);
    }

    #[test]
    fn files_that_are_gone_or_changed_leave_the_list_and_come_back() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        for name in ["a", "b", "c"] {
            write(root.join(name), "same");
        }
        let found = search(root, false);
        let there = || {
            let entries = found.still_there(&Control::default());
            entries
                .into_iter()
                .map(|entry| entry.name)
                .collect::<Vec<_>>()
        };
        fs::rename(root.join("a"), root.join("away")).unwrap();
        assert_eq!(there(), ["b", "c"]);
        write(root.join("b"), "other text");
        assert!(there().is_empty());
        fs::rename(root.join("away"), root.join("a")).unwrap();
        assert_eq!(there(), ["a", "c"]);
    }

    #[test]
    fn the_search_tells_how_far_it_is_and_can_be_stopped() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        write(root.join("a"), vec![1; 200_000]);
        write(root.join("b"), vec![1; 200_000]);
        let task = Task {
            root,
            hidden: false,
            without: &[],
            drives: &Drives::none(),
        };
        let told = Mutex::new(Vec::new());
        find(&task, &Control::default(), &|progress| {
            lock(&told).push(progress);
        })
        .unwrap();
        let told = told.into_inner().unwrap();
        let last = told.last().unwrap();
        assert_eq!((last.files, last.all), (2, 400_000));
        let control = Control::default();
        let stopped = find(&task, &control, &|_| control.cancel());
        assert!(matches!(stopped, Err(Error::Cancelled)));
        let missing = Task {
            root: &root.join("none"),
            ..task
        };
        assert!(find(&missing, &Control::default(), &|_| {}).is_err());
    }

    #[test]
    fn files_that_only_the_system_makes_up_are_refused() {
        let task = Task {
            root: Path::new("/proc"),
            hidden: true,
            without: &[],
            drives: &Drives::none(),
        };
        assert!(find(&task, &Control::default(), &|_| {}).is_err());
    }
}
