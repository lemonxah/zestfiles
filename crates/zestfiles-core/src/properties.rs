use crate::undo::Change;
use crate::view::natural_cmp;
use crate::{Control, Error, IoContext, Result, process};
use md5::{Digest, Md5};
use sha1::Sha1;
use sha2::Sha256;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, Metadata, OpenOptions, Permissions};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, chown};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

const REPORT_EVERY: Duration = Duration::from_millis(100);
const LOOKUP_LIMIT: Duration = Duration::from_secs(2);
const CHUNK: usize = 4 * 1024 * 1024;
const PARALLEL_FROM: usize = 256 * 1024;
pub(crate) const MODE_BITS: u32 = 0o7777;
const OWNER_CAN_LIST: u32 = 0o500;

struct Ticker(Instant);

impl Ticker {
    fn new() -> Self {
        Self(Instant::now())
    }

    fn is_due(&mut self) -> bool {
        let due = self.0.elapsed() >= REPORT_EVERY;
        if due {
            self.0 = Instant::now();
        }
        due
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub files: u64,
    pub folders: u64,
    pub bytes: u64,
    pub disk_bytes: u64,
}

#[derive(Default)]
struct Counter {
    totals: Totals,
    linked: HashSet<(u64, u64)>,
}

impl Counter {
    fn add_file(&mut self, metadata: &Metadata) {
        self.totals.files += 1;
        if metadata.nlink() > 1 && !self.linked.insert((metadata.dev(), metadata.ino())) {
            return;
        }
        self.totals.bytes += metadata.len();
        self.add_blocks(metadata);
    }

    fn add_blocks(&mut self, metadata: &Metadata) {
        self.totals.disk_bytes += metadata.blocks() * 512;
    }
}

pub(crate) fn is_virtual(path: &Path) -> bool {
    path.starts_with("/proc") || path.starts_with("/sys")
}

pub fn totals(paths: &[PathBuf], control: &Control, progress: &dyn Fn(Totals)) -> Result<Totals> {
    let chosen: HashSet<&Path> = paths.iter().map(PathBuf::as_path).collect();
    let mut counter = Counter::default();
    let mut ticker = Ticker::new();
    let mut folders = Vec::new();
    for path in &chosen {
        control.check()?;
        let covered = path
            .ancestors()
            .skip(1)
            .any(|folder| chosen.contains(folder));
        if covered || is_virtual(path) {
            continue;
        }
        match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.is_dir() => {
                counter.add_blocks(&metadata);
                folders.push(path.to_path_buf());
            }
            Ok(metadata) => counter.add_file(&metadata),
            Err(_) => {}
        }
    }
    while let Some(folder) = folders.pop() {
        control.check()?;
        let Ok(items) = fs::read_dir(&folder) else {
            continue;
        };
        for item in items.flatten() {
            control.check()?;
            let Ok(metadata) = item.metadata() else {
                continue;
            };
            if metadata.is_dir() {
                let path = item.path();
                if !is_virtual(&path) {
                    counter.totals.folders += 1;
                    counter.add_blocks(&metadata);
                    folders.push(path);
                }
            } else {
                counter.add_file(&metadata);
            }
            if ticker.is_due() {
                progress(counter.totals);
            }
        }
    }
    progress(counter.totals);
    Ok(counter.totals)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checksums {
    pub md5: String,
    pub sha1: String,
    pub sha256: String,
    pub blake3: String,
}

impl Checksums {
    pub fn matching(&self, expected: &str) -> Option<&'static str> {
        let texts = [
            Some(expected),
            expected.rsplit_once('=').map(|(_, sum)| sum),
            expected.split_once(':').map(|(_, sum)| sum),
        ];
        [
            ("MD5", &self.md5),
            ("SHA-1", &self.sha1),
            ("SHA-256", &self.sha256),
            ("BLAKE3", &self.blake3),
        ]
        .into_iter()
        .find(|(_, sum)| texts.iter().flatten().any(|text| starts_with(text, sum)))
        .map(|(name, _)| name)
    }
}

fn starts_with(text: &str, sum: &str) -> bool {
    let mut rest = text.trim_start_matches(['\\', '\u{feff}']).chars();
    let complete = sum.chars().all(|wanted| {
        rest.by_ref()
            .find(|character| !character.is_whitespace())
            .is_some_and(|character| character.eq_ignore_ascii_case(&wanted))
    });
    complete && !sum.is_empty() && rest.next().is_none_or(char::is_whitespace)
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|byte| [byte >> 4, byte & 15])
        .map(|digit| char::from(DIGITS[usize::from(digit)]))
        .collect()
}

pub fn checksums(path: &Path, control: &Control, progress: &dyn Fn(f32)) -> Result<Checksums> {
    control.check()?;
    if !fs::metadata(path).at(path)?.is_file() {
        return Err(Error::Invalid(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    let mut file = File::open(path).at(path)?;
    let length = file.metadata().at(path)?.len();
    let mut chunk = vec![0; CHUNK.min(usize::try_from(length).unwrap_or(CHUNK).max(1))];
    let mut md5 = Md5::new();
    let mut sha1 = Sha1::new();
    let mut sha256 = Sha256::new();
    let mut blake3 = blake3::Hasher::new();
    let mut ticker = Ticker::new();
    let mut done = 0_u64;
    loop {
        control.check()?;
        let read = fill(&mut file, &mut chunk).at(path)?;
        if read == 0 {
            break;
        }
        let data = &chunk[..read];
        if read < PARALLEL_FROM {
            md5.update(data);
            sha1.update(data);
            sha256.update(data);
            blake3.update(data);
        } else {
            thread::scope(|scope| {
                scope.spawn(|| md5.update(data));
                scope.spawn(|| sha1.update(data));
                scope.spawn(|| sha256.update(data));
                blake3.update(data);
            });
        }
        done += read as u64;
        if ticker.is_due() {
            progress((done as f64 / length.max(done) as f64) as f32);
        }
    }
    progress(1.0);
    Ok(Checksums {
        md5: hex(&md5.finalize()),
        sha1: hex(&sha1.finalize()),
        sha256: hex(&sha256.finalize()),
        blake3: blake3.finalize().to_hex().to_string(),
    })
}

fn fill(file: &mut File, chunk: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < chunk.len() {
        match file.read(&mut chunk[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

pub(crate) struct Handle<'a> {
    pub(crate) path: &'a Path,
    pub(crate) file: File,
    pub(crate) metadata: Metadata,
}

impl<'a> Handle<'a> {
    pub(crate) fn open(path: &'a Path) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_NOFOLLOW)
            .open(path)?;
        Ok(Self {
            path,
            metadata: file.metadata()?,
            file,
        })
    }

    pub(crate) fn direct(&self) -> PathBuf {
        PathBuf::from(format!("/proc/self/fd/{}", self.file.as_raw_fd()))
    }

    fn set_mode(&self, mode: Option<u32>) -> io::Result<Option<Change>> {
        let old = self.metadata.mode() & MODE_BITS;
        let Some(mode) = mode.map(|mode| mode & MODE_BITS) else {
            return Ok(None);
        };
        if old == mode || self.metadata.is_symlink() {
            return Ok(None);
        }
        fs::set_permissions(self.direct(), Permissions::from_mode(mode))?;
        let new = self.file.metadata()?.mode() & MODE_BITS;
        Ok((new != old).then(|| Change::Mode {
            path: self.path.to_path_buf(),
            old,
            new,
        }))
    }
}

pub fn set_mode(
    paths: &[PathBuf],
    files: Option<u32>,
    folders: Option<u32>,
    recursive: bool,
    control: &Control,
) -> Result<Vec<Change>> {
    let mut changes = Vec::new();
    match change_modes(paths, files, folders, recursive, control, &mut changes) {
        Ok(()) => Ok(changes),
        Err(error) => {
            for change in changes.iter().rev() {
                if let Change::Mode { path, old, .. } = change
                    && let Ok(handle) = Handle::open(path)
                {
                    let _ = handle.set_mode(Some(*old));
                }
            }
            Err(error)
        }
    }
}

enum Step {
    Chosen(PathBuf),
    Inside(PathBuf),
    Leave(PathBuf),
}

fn change_modes(
    paths: &[PathBuf],
    files: Option<u32>,
    folders: Option<u32>,
    recursive: bool,
    control: &Control,
    changes: &mut Vec<Change>,
) -> Result<()> {
    let folders_first = folders.is_none_or(|mode| mode & OWNER_CAN_LIST == OWNER_CAN_LIST);
    let mut steps: Vec<Step> = paths.iter().rev().cloned().map(Step::Chosen).collect();
    while let Some(step) = steps.pop() {
        control.check()?;
        let (Step::Chosen(path) | Step::Inside(path) | Step::Leave(path)) = &step;
        let handle = match Handle::open(path) {
            Ok(handle) => handle,
            Err(error)
                if error.kind() == io::ErrorKind::NotFound && !matches!(step, Step::Chosen(_)) =>
            {
                continue;
            }
            Err(error) => return Err(error).at(path),
        };
        if !handle.metadata.is_dir() {
            if !matches!(step, Step::Leave(_)) {
                changes.extend(handle.set_mode(files).at(path)?);
            }
            continue;
        }
        let leaving = matches!(step, Step::Leave(_));
        if leaving || !recursive || folders_first {
            changes.extend(handle.set_mode(folders).at(path)?);
        }
        if leaving || !recursive {
            continue;
        }
        let mut inside = Vec::new();
        for item in fs::read_dir(handle.direct()).at(path)? {
            inside.push(Step::Inside(path.join(item.at(path)?.file_name())));
        }
        if !folders_first {
            steps.push(Step::Leave(path.clone()));
        }
        steps.append(&mut inside);
    }
    Ok(())
}

pub fn set_owner(path: &Path, user: Option<&str>, group: Option<&str>) -> Result<()> {
    if user.is_none() && group.is_none() {
        return Ok(());
    }
    let user = user.map(|name| USERS.id(name)).transpose()?;
    let group = group.map(|name| GROUPS.id(name)).transpose()?;
    chown(path, user, group).at(path)
}

struct Names {
    database: &'static str,
    label: &'static str,
    file: &'static str,
    listed: OnceLock<HashMap<u32, String>>,
    asked: Mutex<BTreeMap<u32, String>>,
}

static USERS: Names = Names::new("passwd", "user", "/etc/passwd");
static GROUPS: Names = Names::new("group", "group", "/etc/group");

impl Names {
    const fn new(database: &'static str, label: &'static str, file: &'static str) -> Self {
        Self {
            database,
            label,
            file,
            listed: OnceLock::new(),
            asked: Mutex::new(BTreeMap::new()),
        }
    }

    fn read(&self) -> String {
        String::from_utf8_lossy(&fs::read(self.file).unwrap_or_default()).into_owned()
    }

    fn name(&self, id: u32) -> String {
        let listed = self.listed.get_or_init(|| names_by_id(&self.read()));
        if let Some(name) = listed.get(&id) {
            return name.clone();
        }
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked
            .entry(id)
            .or_insert_with(|| {
                getent(self.database, &id.to_string())
                    .and_then(|text| names_by_id(&text).remove(&id))
                    .unwrap_or_else(|| id.to_string())
            })
            .clone()
    }

    fn id(&self, name: &str) -> Result<u32> {
        id_by_name(&self.read(), name)
            .or_else(|| id_by_name(&getent(self.database, name)?, name))
            .or_else(|| name.parse().ok().filter(|id| *id != u32::MAX))
            .ok_or_else(|| Error::Invalid(format!("There is no {} named {name}", self.label)))
    }
}

fn accounts(text: &str) -> impl Iterator<Item = (u32, &str)> {
    text.lines().filter_map(|line| {
        let mut fields = line.split(':');
        let name = fields.next().filter(|name| !name.is_empty())?;
        Some((fields.nth(1)?.trim().parse().ok()?, name))
    })
}

fn names_by_id(text: &str) -> HashMap<u32, String> {
    let mut names = HashMap::new();
    for (id, name) in accounts(text) {
        names.entry(id).or_insert_with(|| name.to_string());
    }
    names
}

fn id_by_name(text: &str, wanted: &str) -> Option<u32> {
    accounts(text)
        .find(|(_, name)| *name == wanted)
        .map(|(id, _)| id)
}

fn getent(database: &str, key: &str) -> Option<String> {
    let control = Control::new();
    let limit = control.clone();
    thread::spawn(move || {
        thread::sleep(LOOKUP_LIMIT);
        limit.cancel();
    });
    let mut command = Command::new("getent");
    command.args(["--", database, key]);
    process::run(&mut command, &control)
        .ok()
        .map(|output| output.stdout_text())
}

type Listed = Vec<(u32, String)>;

pub(crate) fn accounts_of_the_system() -> (Listed, Listed) {
    let read = |names: &Names| {
        accounts(&names.read())
            .map(|(id, name)| (id, name.to_string()))
            .collect()
    };
    (read(&USERS), read(&GROUPS))
}

pub fn user_name(uid: u32) -> String {
    USERS.name(uid)
}

pub fn group_name(gid: u32) -> String {
    GROUPS.name(gid)
}

pub fn group_names() -> Vec<String> {
    let groups = rustix::process::getgroups().unwrap_or_default();
    let mut names: Vec<String> = groups
        .into_iter()
        .chain([rustix::process::getgid()])
        .map(|group| group_name(group.as_raw()))
        .collect();
    names.sort_by(|a, b| natural_cmp(a, b, false));
    names.dedup();
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::os::unix::fs::symlink;
    use tempfile::tempdir;

    fn count(paths: &[PathBuf]) -> Totals {
        totals(paths, &Control::default(), &|_| {}).unwrap()
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().mode() & MODE_BITS
    }

    fn chmod(path: &Path, mode: u32) {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    }

    fn is_root() -> bool {
        rustix::process::geteuid().is_root()
    }

    fn change(path: &Path, old: u32, new: u32) -> Change {
        Change::Mode {
            path: path.to_path_buf(),
            old,
            new,
        }
    }

    #[test]
    fn totals_count_the_contents_of_folders() {
        let folder = tempdir().unwrap();
        let root = folder.path();
        fs::create_dir_all(root.join("a/b/c")).unwrap();
        fs::write(root.join("a/one"), "12345").unwrap();
        fs::write(root.join("a/b/two"), "123").unwrap();
        fs::write(root.join("a/b/.hidden"), "1").unwrap();
        fs::write(root.join("alone"), "12").unwrap();
        let inside = count(&[root.join("a")]);
        assert_eq!((inside.files, inside.folders, inside.bytes), (3, 2, 9));
        let both = count(&[root.join("a"), root.join("alone")]);
        assert_eq!((both.files, both.folders, both.bytes), (4, 2, 11));
        let one = count(&[root.join("alone")]);
        assert_eq!((one.files, one.folders, one.bytes), (1, 0, 2));
        assert_eq!(count(&[]), Totals::default());
    }

    #[test]
    fn nested_and_repeated_paths_count_once() {
        let folder = tempdir().unwrap();
        let root = folder.path();
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/b/file"), "123").unwrap();
        let whole = count(&[root.to_path_buf()]);
        assert_eq!((whole.files, whole.folders, whole.bytes), (1, 2, 3));
        assert_eq!(
            count(&[
                root.join("a/b/file"),
                root.to_path_buf(),
                root.join("a/b"),
                root.to_path_buf()
            ]),
            whole
        );
    }

    #[test]
    fn hard_links_use_space_once_and_links_are_not_followed() {
        let folder = tempdir().unwrap();
        let root = folder.path().join("inside");
        fs::create_dir(&root).unwrap();
        fs::write(root.join("file"), vec![1; 5000]).unwrap();
        let before = count(std::slice::from_ref(&root));
        fs::hard_link(root.join("file"), root.join("same")).unwrap();
        let linked = count(std::slice::from_ref(&root));
        assert_eq!((linked.files, linked.bytes), (2, 5000));
        assert_eq!(linked.disk_bytes, before.disk_bytes);
        fs::create_dir(folder.path().join("outside")).unwrap();
        fs::write(folder.path().join("outside/big"), vec![1; 9000]).unwrap();
        symlink("../outside", root.join("link")).unwrap();
        symlink("..", root.join("up")).unwrap();
        let after = count(&[root]);
        assert_eq!((after.files, after.folders), (4, 0));
        assert_eq!(after.bytes, 5000 + "../outside".len() as u64 + 2);
    }

    #[test]
    fn sparse_files_show_a_smaller_size_on_disk() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("sparse");
        File::create(&path).unwrap().set_len(1 << 30).unwrap();
        let totals = count(&[path]);
        assert_eq!(totals.bytes, 1 << 30);
        assert!(totals.disk_bytes < 1 << 20);
    }

    #[test]
    fn unreadable_missing_and_virtual_places_are_skipped() {
        let folder = tempdir().unwrap();
        let root = folder.path();
        fs::create_dir(root.join("locked")).unwrap();
        fs::write(root.join("locked/file"), "123").unwrap();
        fs::write(root.join("open"), "1").unwrap();
        assert_eq!(count(&[root.join("missing")]), Totals::default());
        assert_eq!(
            count(&["/proc".into(), "/sys/class".into()]),
            Totals::default()
        );
        assert!(is_virtual(Path::new("/proc/1")) && !is_virtual(Path::new("/processed")));
        if is_root() {
            return;
        }
        chmod(&root.join("locked"), 0o000);
        let totals = count(&[root.to_path_buf()]);
        chmod(&root.join("locked"), 0o700);
        assert_eq!((totals.files, totals.folders, totals.bytes), (1, 1, 1));
    }

    #[test]
    fn totals_report_and_can_be_cancelled() {
        let folder = tempdir().unwrap();
        fs::write(folder.path().join("a"), "123").unwrap();
        let paths = [folder.path().to_path_buf()];
        let seen = RefCell::new(Vec::new());
        let result = totals(&paths, &Control::default(), &|now| {
            seen.borrow_mut().push(now);
        })
        .unwrap();
        assert_eq!(seen.borrow().last(), Some(&result));
        let control = Control::default();
        control.cancel();
        assert!(matches!(
            totals(&paths, &control, &|_| {}),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn the_ticker_is_due_after_a_tenth_of_a_second() {
        let mut ticker = Ticker::new();
        assert!(!ticker.is_due());
        let Some(earlier) = Instant::now().checked_sub(REPORT_EVERY) else {
            return;
        };
        ticker.0 = earlier;
        assert!(ticker.is_due());
        assert!(!ticker.is_due());
    }

    fn sums(content: &[u8]) -> Checksums {
        let folder = tempdir().unwrap();
        let path = folder.path().join("file");
        fs::write(&path, content).unwrap();
        checksums(&path, &Control::default(), &|_| {}).unwrap()
    }

    #[test]
    fn known_checksums() {
        assert_eq!(
            sums(b"abc"),
            Checksums {
                md5: "900150983cd24fb0d6963f7d28e17f72".into(),
                sha1: "a9993e364706816aba3e25717850c26c9cd0d89d".into(),
                sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
                blake3: "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85".into(),
            }
        );
        let empty = sums(b"");
        assert_eq!(empty.md5, "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(empty.sha1, "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    }

    #[test]
    fn large_files_are_hashed_in_parts() {
        let content: Vec<u8> = (0..CHUNK + 12_345)
            .map(|index| (index % 251) as u8)
            .collect();
        let result = sums(&content);
        assert_eq!(result.md5, hex(&Md5::digest(&content)));
        assert_eq!(result.sha1, hex(&Sha1::digest(&content)));
        assert_eq!(result.sha256, hex(&Sha256::digest(&content)));
        assert_eq!(result.blake3, blake3::hash(&content).to_hex().to_string());
    }

    #[test]
    fn checksums_need_a_regular_file() {
        let folder = tempdir().unwrap();
        let control = Control::default();
        assert!(matches!(
            checksums(folder.path(), &control, &|_| {}),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            checksums(Path::new("/dev/null"), &control, &|_| {}),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            checksums(&folder.path().join("missing"), &control, &|_| {}),
            Err(Error::Io { .. })
        ));
    }

    #[test]
    fn checksums_report_and_can_be_cancelled() {
        let folder = tempdir().unwrap();
        let path = folder.path().join("file");
        fs::write(&path, "abc").unwrap();
        let seen = RefCell::new(Vec::new());
        checksums(&path, &Control::default(), &|part| {
            seen.borrow_mut().push(part);
        })
        .unwrap();
        assert_eq!(seen.borrow().last(), Some(&1.0));
        let control = Control::default();
        control.cancel();
        assert!(matches!(
            checksums(&path, &control, &|_| {}),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn expected_checksums_are_recognised() {
        let sums = sums(b"abc");
        for (text, name) in [
            (sums.md5.clone(), "MD5"),
            (sums.sha1.clone(), "SHA-1"),
            (sums.sha256.clone(), "SHA-256"),
            (sums.blake3.clone(), "BLAKE3"),
            (sums.sha256.to_uppercase(), "SHA-256"),
            (format!("  {}\n", sums.sha256), "SHA-256"),
            (format!("{}  file name.iso", sums.sha256), "SHA-256"),
            (format!("{} *file.iso", sums.md5), "MD5"),
            (format!("\\{}  odd\\nname", sums.md5), "MD5"),
            (format!("SHA256 (a=b.iso) = {}", sums.sha256), "SHA-256"),
            (format!("sha256:{}", sums.sha256), "SHA-256"),
            (
                format!("{} {}", &sums.sha1[..20], &sums.sha1[20..]),
                "SHA-1",
            ),
        ] {
            assert_eq!(sums.matching(&text), Some(name), "{text}");
        }
        let grouped: Vec<String> = sums
            .md5
            .as_bytes()
            .chunks(2)
            .map(|pair| String::from_utf8(pair.to_vec()).unwrap())
            .collect();
        assert_eq!(sums.matching(&grouped.join(" ")), Some("MD5"));
        for text in [
            String::new(),
            " ".into(),
            "file.iso".into(),
            sums.md5[..31].to_string(),
            format!("{}0", sums.md5),
            format!("{}file", sums.md5),
        ] {
            assert_eq!(sums.matching(&text), None, "{text}");
        }
        assert_eq!(Checksums::default().matching(""), None);
        assert_eq!(Checksums::default().matching("abc"), None);
    }

    #[test]
    fn modes_change_only_the_chosen_items() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("file");
        let sub = folder.path().join("sub");
        fs::write(&file, "").unwrap();
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join("inner"), "").unwrap();
        chmod(&file, 0o644);
        chmod(&sub, 0o755);
        chmod(&sub.join("inner"), 0o644);
        let control = Control::default();
        let paths = [file.clone(), sub.clone()];
        let changes = set_mode(&paths, Some(0o600), Some(0o700), false, &control).unwrap();
        assert_eq!(
            changes,
            [change(&file, 0o644, 0o600), change(&sub, 0o755, 0o700)]
        );
        assert_eq!((mode(&file), mode(&sub)), (0o600, 0o700));
        assert_eq!(mode(&sub.join("inner")), 0o644);
        let again = set_mode(&paths, Some(0o600), Some(0o700), false, &control).unwrap();
        assert!(again.is_empty());
        let none = set_mode(&paths, None, None, true, &control).unwrap();
        assert!(none.is_empty());
        let files_only = set_mode(&paths, Some(0o640), None, false, &control).unwrap();
        assert_eq!(files_only, [change(&file, 0o600, 0o640)]);
    }

    #[test]
    fn recursive_modes_use_one_mode_for_files_and_one_for_folders() {
        let folder = tempdir().unwrap();
        let root = folder.path().join("root");
        fs::create_dir_all(root.join("a/b")).unwrap();
        for path in [&root, &root.join("a"), &root.join("a/b")] {
            chmod(path, 0o755);
        }
        for name in ["one", "a/two", "a/b/three"] {
            fs::write(root.join(name), "").unwrap();
            chmod(&root.join(name), 0o644);
        }
        let changes = set_mode(
            std::slice::from_ref(&root),
            Some(0o600),
            Some(0o700),
            true,
            &Control::default(),
        )
        .unwrap();
        assert_eq!(changes.len(), 6);
        for name in ["", "a", "a/b"] {
            assert_eq!(mode(&root.join(name)), 0o700);
        }
        for name in ["one", "a/two", "a/b/three"] {
            assert_eq!(mode(&root.join(name)), 0o600);
        }
    }

    #[test]
    fn folders_can_be_locked_and_opened_again() {
        let folder = tempdir().unwrap();
        let root = folder.path().join("root");
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/b/file"), "").unwrap();
        for path in [&root, &root.join("a"), &root.join("a/b")] {
            chmod(path, 0o700);
        }
        chmod(&root.join("a/b/file"), 0o600);
        let paths = [root.clone()];
        let control = Control::default();
        let locked = set_mode(&paths, Some(0o400), Some(0o600), true, &control).unwrap();
        assert_eq!(locked.len(), 4);
        assert_eq!(locked.last(), Some(&change(&root, 0o700, 0o600)));
        let opened = set_mode(&paths, Some(0o600), Some(0o700), true, &control).unwrap();
        assert_eq!(opened.len(), 4);
        assert_eq!(opened.first(), Some(&change(&root, 0o600, 0o700)));
        assert_eq!(mode(&root.join("a/b/file")), 0o600);
        let closed = set_mode(&paths, None, Some(0o000), true, &control).unwrap();
        assert_eq!(closed.len(), 3);
        set_mode(&paths, None, Some(0o755), true, &control).unwrap();
        assert_eq!(mode(&root.join("a/b")), 0o755);
    }

    #[test]
    fn links_are_never_followed() {
        let folder = tempdir().unwrap();
        let outside = folder.path().join("outside");
        let root = folder.path().join("root");
        fs::create_dir(&outside).unwrap();
        fs::create_dir(&root).unwrap();
        fs::write(outside.join("file"), "").unwrap();
        chmod(&outside, 0o755);
        chmod(&outside.join("file"), 0o644);
        symlink(&outside, root.join("folder-link")).unwrap();
        symlink(outside.join("file"), root.join("file-link")).unwrap();
        symlink("missing", root.join("broken")).unwrap();
        chmod(&root, 0o755);
        let paths = [root.clone(), root.join("file-link")];
        let changes =
            set_mode(&paths, Some(0o600), Some(0o700), true, &Control::default()).unwrap();
        assert_eq!(changes, [change(&root, 0o755, 0o700)]);
        assert_eq!(mode(&outside), 0o755);
        assert_eq!(mode(&outside.join("file")), 0o644);
    }

    #[test]
    fn special_bits_can_be_set_and_cleared() {
        let folder = tempdir().unwrap();
        let sub = folder.path().join("sub");
        fs::create_dir(&sub).unwrap();
        chmod(&sub, 0o755);
        let paths = [sub.clone()];
        let control = Control::default();
        let changes = set_mode(&paths, None, Some(0o1777), false, &control).unwrap();
        assert_eq!(changes, [change(&sub, 0o755, 0o1777)]);
        let changes = set_mode(&paths, None, Some(0o755), false, &control).unwrap();
        assert_eq!(changes, [change(&sub, 0o1777, 0o755)]);
    }

    #[test]
    fn a_failure_restores_what_was_changed() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("file");
        fs::write(&file, "").unwrap();
        chmod(&file, 0o644);
        let missing = folder.path().join("missing");
        let paths = [file.clone(), missing.clone()];
        let error = set_mode(&paths, Some(0o600), None, true, &Control::default()).unwrap_err();
        assert!(matches!(error, Error::Io { path, .. } if path == missing));
        assert_eq!(mode(&file), 0o644);
        let control = Control::default();
        control.cancel();
        assert!(matches!(
            set_mode(&paths, Some(0o600), None, true, &control),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn odd_names_change_mode_too() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let folder = tempdir().unwrap();
        for name in [&b"-rf"[..], b"new\nline", b"\xff", b" "] {
            let path = folder.path().join(OsStr::from_bytes(name));
            fs::write(&path, "").unwrap();
            chmod(&path, 0o644);
        }
        let paths = [folder.path().to_path_buf()];
        let changes = set_mode(&paths, Some(0o600), None, true, &Control::default()).unwrap();
        assert_eq!(changes.len(), 4);
    }

    const PASSWD: &str = "root:x:0:0::/root:/bin/sh\n\
        alice:x:1000:1000:Alice:/home/alice:/bin/zsh\n\
        broken line\n\
        :x:7:7::/:\n\
        second:x:1000:5::/:/bin/sh\n\
        bad:x:number:0::/:\n";

    #[test]
    fn accounts_are_parsed() {
        let names = names_by_id(PASSWD);
        assert_eq!(names.len(), 2);
        assert_eq!(names[&0], "root");
        assert_eq!(names[&1000], "alice");
        assert_eq!(id_by_name(PASSWD, "second"), Some(1000));
        assert_eq!(id_by_name(PASSWD, "bad"), None);
        assert_eq!(id_by_name("wheel:x:998:alice\n", "wheel"), Some(998));
        assert!(names_by_id("").is_empty());
    }

    #[test]
    fn unknown_ids_are_shown_as_numbers() {
        static NOBODY: Names = Names::new("zestfiles-no-such-database", "user", "/no/such/file");
        assert_eq!(NOBODY.name(1234), "1234");
        assert_eq!(NOBODY.name(1234), "1234");
        assert_eq!(NOBODY.id("42").unwrap(), 42);
        assert_eq!(
            NOBODY.id("alice").unwrap_err().to_string(),
            "There is no user named alice"
        );
        assert!(NOBODY.id("4294967295").is_err());
        assert!(NOBODY.id("-1").is_err());
        assert!(NOBODY.id("").is_err());
    }

    #[test]
    fn names_come_from_the_account_file_first() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("passwd");
        fs::write(&file, PASSWD).unwrap();
        let file: &'static str = Box::leak(file.to_str().unwrap().to_string().into_boxed_str());
        let names = Names::new("zestfiles-no-such-database", "user", file);
        assert_eq!(names.name(1000), "alice");
        assert_eq!(names.name(1001), "1001");
        assert_eq!(names.id("alice").unwrap(), 1000);
        assert_eq!(names.id("1001").unwrap(), 1001);
    }

    #[test]
    fn own_groups_are_listed_once() {
        let names = group_names();
        assert!(names.contains(&group_name(rustix::process::getgid().as_raw())));
        assert_eq!(names.iter().collect::<HashSet<_>>().len(), names.len());
        assert!(!user_name(rustix::process::getuid().as_raw()).is_empty());
    }

    #[test]
    fn owners_can_be_set_to_the_same_owner() {
        let folder = tempdir().unwrap();
        let file = folder.path().join("file");
        fs::write(&file, "").unwrap();
        let metadata = fs::metadata(&file).unwrap();
        let user = metadata.uid().to_string();
        let group = metadata.gid().to_string();
        set_owner(&file, None, None).unwrap();
        set_owner(&file, Some(&user), Some(&group)).unwrap();
        set_owner(&file, None, Some(&group)).unwrap();
        assert!(matches!(
            set_owner(&file, Some("zestfiles no such user"), None),
            Err(Error::Invalid(_))
        ));
        assert!(set_owner(&folder.path().join("missing"), Some(&user), None).is_err());
        if !is_root() {
            let error = set_owner(&file, Some("0"), None).unwrap_err();
            assert!(error.to_string().ends_with("permission denied"));
        }
        assert_eq!(fs::metadata(&file).unwrap().uid(), metadata.uid());
    }
}
