#[cfg(test)]
mod loss_tests;
mod old;

pub use old::Erased;

use crate::common::is_writable;
use crate::drives::Drives;
use crate::ops::{
    Engine, Numbered, Transfer, exists, explain, fit, free, is_being_written, is_crossing, label,
    lstat, name_of, names_in, protect, relocated, remove_tree, reserve, tidy, transfer_exact,
    unmovable,
};
use crate::{Control, Entry, Error, IoContext, Result, entry, mime};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode, percent_encode};
use rustix::fs::Access;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

const INFO: &str = ".trashinfo";
const STEM_LIMIT: usize = 255 - INFO.len();
const DATE: &str = "%Y-%m-%dT%H:%M:%S";
const ENCODED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'/')
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashItem {
    pub original: PathBuf,
    pub file: PathBuf,
    pub info: PathBuf,
    pub deleted: Option<SystemTime>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrashedEntry {
    pub item: TrashItem,
    pub entry: Entry,
}

#[derive(Clone)]
pub struct Trash {
    home: PathBuf,
    mounts: Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>,
    drives: Drives,
}

struct Store {
    root: PathBuf,
    top: Option<PathBuf>,
}

enum Attempt {
    Done(TrashItem),
    Unusable,
    Crossing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Rename,
    Copy,
    Nowhere,
}

type Device<'a> = &'a dyn Fn(&Path) -> io::Result<u64>;
type Carry<'a> = &'a mut dyn FnMut(&Path, &Path) -> Result<()>;

impl Store {
    fn files(&self) -> PathBuf {
        self.root.join("files")
    }

    fn infos(&self) -> PathBuf {
        self.root.join("info")
    }

    fn is_sound(&self, folder: &Path) -> bool {
        match self.top {
            Some(_) => lstat(folder).is_ok_and(|found| found.is_dir() && found.uid() == user()),
            None => fs::metadata(folder).is_ok_and(|found| found.is_dir()),
        }
    }

    fn is_own(&self) -> bool {
        self.is_sound(&self.root)
            && (self.top.is_none()
                || [self.files(), self.infos()]
                    .iter()
                    .all(|folder| !exists(folder) || self.is_sound(folder)))
    }

    fn is_possible(&self) -> bool {
        if !exists(&self.root) {
            let above = match self.top {
                Some(_) => self.root.parent(),
                None => self.root.ancestors().find(|folder| exists(folder)),
            };
            return above.is_some_and(is_writable);
        }
        self.is_sound(&self.root)
            && [self.files(), self.infos()].iter().all(|folder| {
                if exists(folder) {
                    self.is_sound(folder) && is_writable(folder)
                } else {
                    is_writable(&self.root)
                }
            })
    }

    fn prepare(&self) -> io::Result<()> {
        for folder in [&self.root, &self.files(), &self.infos()] {
            match DirBuilder::new().mode(0o700).create(folder) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                result => result?,
            }
            if !self.is_sound(folder) {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        Ok(())
    }

    fn holds(&self, folder: &Path) -> bool {
        let Some(top) = &self.top else {
            return true;
        };
        let nearest = folder.ancestors().find(|folder| exists(folder));
        match (top.canonicalize(), nearest.map(Path::canonicalize)) {
            (Ok(top), Some(Ok(nearest))) => nearest.starts_with(top),
            _ => false,
        }
    }

    fn info_of(&self, name: &OsStr) -> PathBuf {
        let mut info = name.to_owned();
        info.push(INFO);
        self.infos().join(info)
    }

    fn read_item(&self, name: &OsStr) -> TrashItem {
        let info = self.info_of(name);
        let (original, deleted) = fs::read(&info)
            .map(|text| parse_info(&text, self.top.as_deref()))
            .unwrap_or_default();
        TrashItem {
            original: original.unwrap_or_default(),
            file: self.files().join(name),
            info,
            deleted,
        }
    }

    fn accept(
        &self,
        path: &Path,
        recorded: &Path,
        now: DateTime<Local>,
        carry: Carry<'_>,
    ) -> Result<Attempt> {
        if self.prepare().is_err() {
            return Ok(Attempt::Unusable);
        }
        let date = now.format(DATE).to_string();
        let text = write_info(recorded, &date);
        let is_folder = lstat(path).at(path)?.is_dir();
        let name = name_of(path)?;
        let numbered = Numbered::new(name, is_folder, STEM_LIMIT);
        let mut number = numbered.next;
        let mut candidate = fit(name, is_folder, STEM_LIMIT);
        loop {
            let file = self.files().join(&candidate);
            let info = self.info_of(&candidate);
            if !exists(&file) && claim(&info, text.as_bytes())? {
                match carry(path, &file) {
                    Ok(()) => {
                        if fs::read(&info).ok().as_deref() != Some(text.as_bytes()) {
                            fs::write(&info, &text).at(&info)?;
                        }
                        let original = match &self.top {
                            Some(top) => top.join(recorded),
                            None => recorded.to_path_buf(),
                        };
                        return Ok(Attempt::Done(TrashItem {
                            original,
                            file,
                            info,
                            deleted: parse_date(&date),
                        }));
                    }
                    Err(error) => {
                        let taken = matches!(error, Error::Exists(_));
                        if taken || !exists(&file) {
                            let _ = fs::remove_file(&info);
                        }
                        if is_crossing(&error) {
                            return Ok(Attempt::Crossing);
                        }
                        if !taken {
                            return Err(error);
                        }
                    }
                }
            }
            candidate = numbered.name(number);
            number += 1 + number.saturating_sub(numbered.next) / 8;
        }
    }
}

fn claim(info: &Path, text: &[u8]) -> Result<bool> {
    let mut output = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(info)
    {
        Ok(output) => output,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return Ok(false),
        Err(error) => return Err(explain(info, error)),
    };
    if let Err(error) = output.write_all(text) {
        let _ = fs::remove_file(info);
        return Err(explain(info, error));
    }
    Ok(true)
}

fn mount_stores(top: &Path, user: u32) -> Vec<Store> {
    let shared = top.join(".Trash");
    let sticky = lstat(&shared).is_ok_and(|found| found.is_dir() && found.mode() & 0o1000 != 0);
    let own = top.join(format!(".Trash-{user}"));
    sticky
        .then(|| shared.join(user.to_string()))
        .into_iter()
        .chain([own])
        .map(|root| Store {
            root,
            top: Some(top.to_path_buf()),
        })
        .collect()
}

fn user() -> u32 {
    rustix::process::geteuid().as_raw()
}

fn write_info(path: &Path, date: &str) -> String {
    format!(
        "[Trash Info]\nPath={}\nDeletionDate={date}\n",
        percent_encode(path.as_os_str().as_bytes(), ENCODED)
    )
}

fn parse_info(text: &[u8], top: Option<&Path>) -> (Option<PathBuf>, Option<SystemTime>) {
    let mut path = None;
    let mut date = None;
    let mut inside = false;
    for line in text.split(|byte| *byte == b'\n') {
        let line = line.trim_ascii();
        if line.starts_with(b"[") {
            inside = line == b"[Trash Info]";
        } else if let Some(split) = line
            .iter()
            .position(|byte| *byte == b'=')
            .filter(|_| inside)
        {
            let key = line[..split].trim_ascii();
            let value = line[split + 1..].trim_ascii();
            if key == b"Path" && path.is_none() {
                path = Some(OsString::from_vec(percent_decode(value).collect()));
            } else if key == b"DeletionDate" && date.is_none() {
                date = std::str::from_utf8(value).ok().and_then(parse_date);
            }
        }
    }
    (path.and_then(|path| resolve(Path::new(&path), top)), date)
}

fn resolve(path: &Path, top: Option<&Path>) -> Option<PathBuf> {
    let climbs = path
        .components()
        .any(|part| matches!(part, Component::ParentDir));
    if climbs || path.as_os_str().as_bytes().contains(&0) {
        return None;
    }
    let full: PathBuf = match top {
        None => path.is_absolute().then(|| path.components().collect())?,
        Some(top) => top.join(path).components().collect(),
    };
    let allowed = top.is_none_or(|top| full.starts_with(top) && full != top);
    (allowed && full.file_name().is_some()).then_some(full)
}

fn parse_date(text: &str) -> Option<SystemTime> {
    let text = text.get(..19).unwrap_or(text);
    let naive = NaiveDateTime::parse_from_str(text, DATE).ok()?;
    let found = Local.from_local_datetime(&naive);
    found.earliest().or(found.latest()).map(SystemTime::from)
}

fn unescape(field: &str) -> PathBuf {
    let bytes = field.as_bytes();
    let mut plain = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = bytes
            .get(at + 1..at + 4)
            .filter(|_| bytes[at] == b'\\')
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        match code {
            Some(byte) => {
                plain.push(byte);
                at += 4;
            }
            None => {
                plain.push(bytes[at]);
                at += 1;
            }
        }
    }
    PathBuf::from(OsString::from_vec(plain))
}

fn keeps_trash(kind: &str) -> bool {
    const LOCAL_FUSE: &[&str] = &[
        "bindfs",
        "cryfs",
        "encfs",
        "exfat",
        "gocryptfs",
        "mergerfs",
        "ntfs",
        "ntfs-3g",
        "unionfs",
    ];
    const OTHER: &[&str] = &[
        "9p",
        "afs",
        "autofs",
        "binfmt_misc",
        "bpf",
        "ceph",
        "cgroup",
        "cgroup2",
        "cifs",
        "coda",
        "configfs",
        "cramfs",
        "curlftpfs",
        "davfs",
        "debugfs",
        "devpts",
        "devtmpfs",
        "efivarfs",
        "erofs",
        "fuse",
        "fusectl",
        "glusterfs",
        "hugetlbfs",
        "iso9660",
        "lustre",
        "mqueue",
        "ncpfs",
        "nfs",
        "nfs4",
        "nfsd",
        "none",
        "nsfs",
        "ocfs2",
        "orangefs",
        "proc",
        "pstore",
        "ramfs",
        "resctrl",
        "rootfs",
        "rpc_pipefs",
        "securityfs",
        "selinuxfs",
        "smb3",
        "smbfs",
        "sshfs",
        "squashfs",
        "sysfs",
        "tracefs",
        "vboxsf",
        "virtiofs",
        "vmhgfs",
        "zonefs",
    ];
    match kind.strip_prefix("fuse.") {
        Some(kind) => LOCAL_FUSE.contains(&kind),
        None => !OTHER.contains(&kind),
    }
}

fn parse_mounts(text: &str) -> Vec<PathBuf> {
    let mut mounts: Vec<(PathBuf, bool)> = Vec::new();
    for line in text.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let left: Vec<&str> = left.split(' ').collect();
        let (Some(point), Some(options)) = (left.get(4), left.get(5)) else {
            continue;
        };
        let point = unescape(point);
        let kind = right.split(' ').next().unwrap_or_default();
        let volatile = matches!(kind, "tmpfs")
            && ["/run", "/dev", "/sys", "/proc"]
                .iter()
                .any(|system| point.starts_with(system));
        let usable =
            keeps_trash(kind) && !volatile && options.split(',').all(|option| option != "ro");
        mounts.retain(|(other, _)| *other != point);
        mounts.push((point, usable));
    }
    mounts
        .into_iter()
        .filter_map(|(point, usable)| usable.then_some(point))
        .collect()
}

fn home_trash(data_home: Option<OsString>, home: Option<PathBuf>) -> PathBuf {
    data_home
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| home.map(|home| home.join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/nonexistent"))
        .join("Trash")
}

fn device_of(path: &Path) -> io::Result<u64> {
    let mut path = path;
    loop {
        match fs::metadata(path) {
            Ok(found) => return Ok(found.dev()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => match path.parent() {
                Some(parent) => path = parent,
                None => return Err(error),
            },
            Err(error) => return Err(error),
        }
    }
}

fn stores_for(
    mounts: &[PathBuf],
    real: &Path,
    here: u64,
    device: Device<'_>,
) -> Vec<(Store, PathBuf)> {
    let mut tops: Vec<(&PathBuf, &Path)> = mounts
        .iter()
        .filter(|top| device(top).is_ok_and(|found| found == here))
        .filter_map(|top| {
            let inner = real.strip_prefix(top.canonicalize().ok()?).ok()?;
            Some((top, inner))
        })
        .collect();
    tops.sort_by_key(|(_, inner)| inner.components().count());
    tops.into_iter()
        .flat_map(|(top, inner)| {
            mount_stores(top, user())
                .into_iter()
                .map(|store| (store, inner.to_path_buf()))
        })
        .collect()
}

fn system_mounts() -> Vec<PathBuf> {
    let text = fs::read("/proc/self/mountinfo").unwrap_or_default();
    parse_mounts(&String::from_utf8_lossy(&text))
}

impl fmt::Debug for Trash {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Trash")
            .field("home", &self.home)
            .finish_non_exhaustive()
    }
}

impl Trash {
    pub fn system() -> Self {
        let home = home_trash(std::env::var_os("XDG_DATA_HOME"), std::env::home_dir());
        Self::following(home, system_mounts).on(Drives::system())
    }

    pub fn with(home: PathBuf, mounts: Vec<PathBuf>) -> Self {
        Self::following(home, move || mounts.clone())
    }

    pub fn following(
        home: PathBuf,
        mounts: impl Fn() -> Vec<PathBuf> + Send + Sync + 'static,
    ) -> Self {
        Self {
            home,
            mounts: Arc::new(mounts),
            drives: Drives::none(),
        }
    }

    pub fn on(mut self, drives: Drives) -> Self {
        self.drives = drives;
        self
    }

    pub fn folders(&self) -> Vec<PathBuf> {
        self.folders_on(&(self.mounts)())
    }

    fn folders_on(&self, mounts: &[PathBuf]) -> Vec<PathBuf> {
        let stores = self.stores_on(mounts).into_iter();
        stores.map(|store| store.root).collect()
    }

    pub fn contains(&self, path: &Path) -> bool {
        self.folders()
            .iter()
            .any(|folder| path.starts_with(folder) && path != folder)
    }

    fn home_store(&self) -> Store {
        Store {
            root: self.home.clone(),
            top: None,
        }
    }

    fn stores(&self) -> Vec<Store> {
        self.stores_on(&(self.mounts)())
    }

    fn stores_on(&self, mounts: &[PathBuf]) -> Vec<Store> {
        let mut stores = vec![self.home_store()];
        for top in mounts {
            stores.extend(mount_stores(top, user()));
        }
        stores.retain(Store::is_own);
        let mut seen = HashSet::new();
        stores.retain(|store| seen.insert(store.root.clone()));
        stores
    }

    pub fn put(&self, path: &Path) -> Result<TrashItem> {
        self.put_under(path, &Control::new())
    }

    pub(crate) fn put_under(&self, path: &Path, control: &Control) -> Result<TrashItem> {
        self.put_with(path, &mut Engine::strict(Transfer::Move, control))
    }

    pub(crate) fn put_with(&self, path: &Path, engine: &mut Engine<'_>) -> Result<TrashItem> {
        self.put_through(path, &device_of, &mut relocated, engine)
    }

    fn put_through(
        &self,
        path: &Path,
        device: Device<'_>,
        rename: Carry<'_>,
        engine: &mut Engine<'_>,
    ) -> Result<TrashItem> {
        let path = tidy(path)?;
        lstat(&path).at(&path)?;
        protect(&path, std::env::home_dir().as_deref(), "moved to the trash")?;
        let name = name_of(&path)?;
        let parent = path.parent().unwrap_or(Path::new("/"));
        let folder = parent.canonicalize().at(parent)?;
        let real = folder.join(name);
        let mounts = (self.mounts)();
        self.check_place(&path, &real, &mounts)?;
        let climbs = path
            .components()
            .any(|part| matches!(part, Component::ParentDir));
        let original = if climbs { &real } else { &path };
        let now = Local::now();
        let here = device(&folder).at(&folder)?;
        let home = self.home_store();
        let mut home_usable = false;
        if device(&self.home).is_ok_and(|found| found == here) {
            self.make_room_for_home();
            match home.accept(&path, original, now, rename)? {
                Attempt::Done(item) => return Ok(item),
                Attempt::Crossing => home_usable = true,
                Attempt::Unusable => {}
            }
        }
        for (store, recorded) in stores_for(&mounts, &real, here, device) {
            if let Attempt::Done(item) = store.accept(&path, &recorded, now, rename)? {
                return Ok(item);
            }
        }
        if home_usable || self.clones(&folder) {
            if let Some(kept) = unmovable(&path) {
                return Err(Error::Invalid(format!(
                    "{} cannot be removed from its folder, so {} stays where it is",
                    kept.display(),
                    label(&path)
                )));
            }
            self.make_room_for_home();
            let mut carry = |from: &Path, to: &Path| transfer_exact(engine, from, to);
            if let Attempt::Done(item) = home.accept(&path, original, now, &mut carry)? {
                return Ok(item);
            }
        }
        rustix::fs::access(&folder, Access::WRITE_OK).at(&path)?;
        Err(Error::NoTrash(path))
    }

    fn make_room_for_home(&self) {
        if let Some(parent) = self.home.parent() {
            let _ = DirBuilder::new().recursive(true).mode(0o700).create(parent);
        }
    }

    fn clones(&self, folder: &Path) -> bool {
        let source = self.drives.place(folder);
        source.is_some_and(|source| {
            let target = self.drives.place(&self.home);
            target.is_some_and(|target| target.clones_from(&source))
        })
    }

    pub(crate) fn ways(&self, paths: &[PathBuf]) -> (Vec<PathBuf>, HashSet<PathBuf>) {
        self.ways_by(paths, &device_of)
    }

    fn ways_by(&self, paths: &[PathBuf], device: Device<'_>) -> (Vec<PathBuf>, HashSet<PathBuf>) {
        let mounts = (self.mounts)();
        let mut known: HashMap<&Path, Way> = HashMap::new();
        let (mut refused, mut copied) = (Vec::new(), HashSet::new());
        for path in paths {
            let Some(parent) = path.parent() else {
                continue;
            };
            let way = *known
                .entry(parent)
                .or_insert_with(|| self.way(&mounts, parent, device));
            match way {
                Way::Rename => {}
                Way::Copy => {
                    copied.insert(path.clone());
                }
                Way::Nowhere => refused.push(path.clone()),
            }
        }
        (refused, copied)
    }

    fn way(&self, mounts: &[PathBuf], folder: &Path, device: Device<'_>) -> Way {
        let Ok(folder) = folder.canonicalize() else {
            return Way::Rename;
        };
        let Ok(here) = device(&folder) else {
            return Way::Rename;
        };
        if !is_writable(&folder)
            || device(&self.home).is_ok_and(|home| home == here)
            || stores_for(mounts, &folder, here, device)
                .iter()
                .any(|(store, _)| store.is_possible())
        {
            return Way::Rename;
        }
        if self.clones(&folder) && self.home_store().is_possible() {
            return Way::Copy;
        }
        Way::Nowhere
    }

    fn check_place(&self, path: &Path, real: &Path, mounts: &[PathBuf]) -> Result<()> {
        let home = self.home.clone();
        for root in self.folders_on(mounts).into_iter().chain([home]) {
            let root = root.canonicalize().unwrap_or(root);
            if real.starts_with(&root) {
                return Err(Error::Invalid(format!(
                    "{} is already in the trash",
                    label(path)
                )));
            }
            if root.starts_with(real) {
                return Err(Error::Invalid(format!(
                    "{} contains the trash folder and cannot be moved to the trash",
                    label(path)
                )));
            }
        }
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<TrashedEntry>> {
        let mut entries = Vec::new();
        for store in self.stores() {
            let files = store.files();
            let names = match names_in(&files) {
                Ok(names) => names,
                Err(error) if error.kind() == io::ErrorKind::NotFound || store.top.is_some() => {
                    continue;
                }
                Err(error) => return Err(explain(&files, error)),
            };
            for name in names {
                let item = store.read_item(&name);
                if is_being_written(&item.file) {
                    continue;
                }
                let Ok(mut entry) = entry::read(&item.file) else {
                    continue;
                };
                if let Some(name) = item.original.file_name() {
                    entry.name = name.to_string_lossy().into_owned();
                    entry.hidden = entry.name.starts_with('.');
                    entry.mime = mime::for_name(&entry.name, entry.kind);
                }
                entries.push(TrashedEntry { item, entry });
            }
        }
        entries.sort_by(|one, other| {
            (other.item.deleted, &one.item.file).cmp(&(one.item.deleted, &other.item.file))
        });
        Ok(entries)
    }

    pub fn is_empty(&self) -> bool {
        self.stores().iter().all(|store| {
            fs::read_dir(store.files()).map_or(true, |mut items| items.next().is_none())
        })
    }

    fn store_at(&self, item: &TrashItem) -> Option<Store> {
        let name = item.file.file_name()?;
        self.stores()
            .into_iter()
            .find(|store| store.files().join(name) == item.file && store.info_of(name) == item.info)
    }

    fn store_of(&self, item: &TrashItem) -> Result<Store> {
        let name = item.file.file_name().unwrap_or_default();
        self.store_at(item)
            .filter(|store| store.read_item(name) == *item)
            .ok_or_else(|| Error::Invalid(format!("{} is not in the trash", label(&item.file))))
    }

    pub fn restore(&self, item: &TrashItem) -> Result<PathBuf> {
        self.restore_under(item, &Control::new())
    }

    pub(crate) fn restore_under(&self, item: &TrashItem, control: &Control) -> Result<PathBuf> {
        self.restore_with(item, &mut Engine::strict(Transfer::Move, control))
    }

    pub(crate) fn leaves_drive(&self, item: &TrashItem) -> bool {
        let from = item.file.parent().map(device_of);
        let to = item.original.parent().map(device_of);
        matches!((from, to), (Some(Ok(from)), Some(Ok(to))) if from != to)
    }

    pub(crate) fn restore_with(
        &self,
        item: &TrashItem,
        engine: &mut Engine<'_>,
    ) -> Result<PathBuf> {
        let store = self.store_of(item)?;
        let found = lstat(&item.file).at(&item.file)?;
        let (Some(folder), Some(name)) = (item.original.parent(), item.original.file_name()) else {
            return Err(Error::Invalid(format!(
                "The original location of {} is not known",
                label(&item.file)
            )));
        };
        if !store.holds(folder) {
            return Err(Error::Invalid(format!(
                "{} cannot be restored because {} is a link to another place now",
                label(&item.original),
                folder.display()
            )));
        }
        let _claim = reserve(&item.file)?;
        fs::create_dir_all(folder).at(folder)?;
        loop {
            let target = folder.join(free(folder, name, found.is_dir()));
            match transfer_exact(engine, &item.file, &target) {
                Err(Error::Exists(_)) => {}
                Err(error) => return Err(error),
                Ok(()) => {
                    let _ = fs::remove_file(&item.info);
                    return Ok(target);
                }
            }
        }
    }

    pub fn erase(&self, item: &TrashItem, control: &Control) -> Result<()> {
        if self.store_at(item).is_some() && !exists(&item.file) && !exists(&item.info) {
            return Ok(());
        }
        self.store_of(item)?;
        let _claim = reserve(&item.file)?;
        ignore_missing(remove_tree(&item.file, control))?;
        ignore_missing(fs::remove_file(&item.info).at(&item.info))
    }

    fn empty_one(&self, store: &Store, item: &TrashItem, control: &Control) -> Result<bool> {
        let name = item.file.file_name().unwrap_or_default();
        if store.read_item(name) != *item || is_being_written(&item.file) {
            return Ok(false);
        }
        let _claim = reserve(&item.file)?;
        ignore_missing(remove_tree(&item.file, control))?;
        let _ = fs::remove_file(&item.info);
        Ok(true)
    }

    pub fn empty(&self, control: &Control) -> Result<usize> {
        self.empty_into(control, &mut Vec::new())
    }

    pub fn empty_into(&self, control: &Control, gone: &mut Vec<PathBuf>) -> Result<usize> {
        let mut count = 0;
        let mut failure = None;
        for store in self.stores() {
            let infos = names_in(&store.infos()).unwrap_or_default();
            let items: Vec<TrashItem> = names_in(&store.files())
                .unwrap_or_default()
                .iter()
                .map(|name| store.read_item(name))
                .collect();
            for item in items {
                control.check()?;
                match self.empty_one(&store, &item, control) {
                    Ok(true) => {
                        count += 1;
                        gone.push(item.original);
                    }
                    Ok(false) => {}
                    Err(Error::Cancelled) => return Err(Error::Cancelled),
                    Err(error) => failure = failure.or(Some(error)),
                }
            }
            for name in infos {
                let stem = name.as_bytes().strip_suffix(INFO.as_bytes());
                if stem.is_some_and(|stem| !exists(&store.files().join(OsStr::from_bytes(stem)))) {
                    let _ = fs::remove_file(store.infos().join(&name));
                }
            }
            if failure.is_none() {
                let _ = fs::remove_file(store.root.join("directorysizes"));
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(count),
        }
    }
}

fn ignore_missing(result: Result<()>) -> Result<()> {
    match result {
        Err(Error::Io { source, .. }) if source.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(test)]
impl Trash {
    fn put_by(
        &self,
        path: &Path,
        device: Device<'_>,
        rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
    ) -> Result<TrashItem> {
        let mut rename = |from: &Path, to: &Path| {
            rename(from, to).map_err(|error| match error.kind() {
                io::ErrorKind::AlreadyExists => Error::Exists(to.to_path_buf()),
                _ => explain(from, error),
            })
        };
        let control = Control::new();
        let mut engine = Engine::strict(Transfer::Move, &control);
        self.put_through(path, device, &mut rename, &mut engine)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kind;
    use crate::ops::relocate;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::sync::Mutex;
    use std::time::Duration;
    use tempfile::{TempDir, tempdir};

    struct Place {
        _root: TempDir,
        base: PathBuf,
        trash: Trash,
    }

    fn place() -> Place {
        let root = tempdir().unwrap();
        let base = root.path().canonicalize().unwrap();
        fs::create_dir(base.join("work")).unwrap();
        fs::create_dir(base.join("disk")).unwrap();
        let trash = Trash::with(base.join("data/Trash"), vec![base.join("disk")]);
        Place {
            _root: root,
            base,
            trash,
        }
    }

    impl Place {
        fn file(&self, name: impl AsRef<Path>, text: &str) -> PathBuf {
            let path = self.base.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        }

        fn device(&self) -> impl Fn(&Path) -> io::Result<u64> + use<> {
            let disk = self.base.join("disk");
            move |path| Ok(if path.starts_with(&disk) { 2 } else { 1 })
        }

        fn put_on_disk(&self, path: &Path) -> Result<TrashItem> {
            self.trash.put_by(path, &self.device(), &relocate)
        }

        fn own(&self) -> PathBuf {
            self.base.join(format!("disk/.Trash-{}", user()))
        }
    }

    fn names(folder: impl AsRef<Path>) -> Vec<OsString> {
        names_in(folder.as_ref()).unwrap()
    }

    fn text(path: impl AsRef<Path>) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn chmod(path: impl AsRef<Path>, mode: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn an_item_goes_to_the_home_trash_and_back() {
        let place = place();
        let path = place.file("work/my file.txt", "text");
        let item = place.trash.put(&path).unwrap();
        let root = place.base.join("data/Trash");
        assert!(!exists(&path));
        assert_eq!(item.original, path);
        assert_eq!(item.file, root.join("files/my file.txt"));
        assert_eq!(item.info, root.join("info/my file.txt.trashinfo"));
        let age = SystemTime::now()
            .duration_since(item.deleted.unwrap())
            .unwrap();
        assert!(age < Duration::from_secs(7300));
        let info = text(&item.info);
        let lines: Vec<&str> = info.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "[Trash Info]");
        assert!(lines[1].starts_with("Path=/"));
        assert!(lines[1].ends_with("/work/my%20file.txt"));
        let date = lines[2].strip_prefix("DeletionDate=").unwrap();
        assert!(NaiveDateTime::parse_from_str(date, DATE).is_ok());
        for folder in [&root, &root.join("files"), &root.join("info")] {
            assert_eq!(lstat(folder).unwrap().mode() & 0o777, 0o700);
        }
        let listed = place.trash.list().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].item, item);
        assert_eq!(listed[0].entry.name, "my file.txt");
        assert_eq!(listed[0].entry.path, item.file);
        assert_eq!(listed[0].entry.size, 4);
        assert_eq!(place.trash.folders(), std::slice::from_ref(&root));
        assert!(place.trash.contains(&item.file));
        assert!(!place.trash.contains(&path));
        assert!(!place.trash.is_empty());
        assert_eq!(place.trash.restore(&item).unwrap(), path);
        assert_eq!(text(&path), "text");
        assert!(!exists(&item.info));
        assert!(place.trash.is_empty());
        assert!(place.trash.list().unwrap().is_empty());
    }

    #[test]
    fn drives_are_used_from_the_moment_they_are_mounted_until_they_are_gone() {
        let mut place = place();
        let mounted = Arc::new(Mutex::new(Vec::new()));
        let source = mounted.clone();
        place.trash = Trash::following(place.base.join("data/Trash"), move || {
            source.lock().unwrap().clone()
        });
        let refused = |result: Result<TrashItem>| {
            let error = result.unwrap_err().to_string();
            assert!(error.contains("no usable trash folder"), "{error}");
        };
        let path = place.file("disk/a.txt", "a");
        refused(place.put_on_disk(&path));

        mounted.lock().unwrap().push(place.base.join("disk"));
        let item = place.put_on_disk(&path).unwrap();
        assert_eq!(item.file, place.own().join("files/a.txt"));
        assert_eq!(place.trash.folders(), [place.own()]);
        assert!(place.trash.contains(&item.file) && !place.trash.is_empty());
        assert_eq!(place.trash.list().unwrap()[0].item, item);
        let later = SystemTime::now() + Duration::from_secs(3 * 86400);
        assert_eq!(place.trash.older_than(1, later).unwrap().len(), 1);

        mounted.lock().unwrap().clear();
        assert!(place.trash.folders().is_empty() && place.trash.is_empty());
        assert!(place.trash.list().unwrap().is_empty());
        assert!(!place.trash.contains(&item.file));
        assert!(place.trash.older_than(1, later).unwrap().is_empty());
        assert_eq!(place.trash.empty(&Control::new()).unwrap(), 0);
        assert!(place.trash.erase(&item, &Control::new()).is_err());
        assert!(place.trash.restore(&item).is_err());
        let other = place.file("disk/b.txt", "b");
        refused(place.put_on_disk(&other));
        assert_eq!(names(place.own().join("files")), ["a.txt"]);

        mounted.lock().unwrap().push(place.base.join("disk"));
        assert_eq!(place.trash.restore(&item).unwrap(), path);
        place.put_on_disk(&other).unwrap();
        assert_eq!(place.trash.empty(&Control::new()).unwrap(), 1);
    }

    fn asks_first(place: &Place, path: &Path) -> bool {
        let paths = [path.to_path_buf()];
        !place.trash.ways_by(&paths, &place.device()).0.is_empty()
    }

    fn agrees(state: &str, change: impl FnOnce(&Path, &Path)) -> bool {
        let place = place();
        let path = place.file("disk/folder/a.txt", "a");
        let (disk, own) = (place.base.join("disk"), place.own());
        change(&disk, &own);
        let asks = asks_first(&place, &path);
        let result = place.put_on_disk(&path);
        for folder in [&disk, &own, &own.join("files"), &own.join("info")] {
            if folder.is_dir() && !folder.is_symlink() {
                chmod(folder, 0o700);
            }
        }
        match result {
            Ok(item) => assert!(!asks && exists(&item.file), "{state}"),
            Err(Error::NoTrash(_)) => assert!(asks && exists(&path), "{state}"),
            Err(error) => panic!("{state}: {error}"),
        }
        !asks
    }

    #[test]
    fn deleting_is_offered_only_when_the_trash_of_the_drive_cannot_be_used() {
        if rustix::process::geteuid().is_root() {
            return;
        }
        let made = |own: &Path| {
            fs::create_dir_all(own.join("files")).unwrap();
            fs::create_dir_all(own.join("info")).unwrap();
        };
        assert!(agrees("no trash yet", |_, _| {}));
        assert!(agrees("a trash", |_, own| made(own)));
        assert!(agrees("an empty trash folder", |_, own| {
            fs::create_dir(own).unwrap();
        }));
        assert!(agrees(
            "a trash on a drive with a closed top",
            |disk, own| {
                made(own);
                chmod(disk, 0o500);
            }
        ));
        assert!(agrees("a closed folder around an open trash", |_, own| {
            made(own);
            chmod(own, 0o500);
        }));
        assert!(agrees("a shared trash", |disk, _| {
            let shared = disk.join(".Trash");
            fs::create_dir(&shared).unwrap();
            chmod(&shared, 0o1777);
            chmod(disk, 0o500);
        }));

        assert!(!agrees("a closed top without a trash", |disk, _| {
            chmod(disk, 0o500);
        }));
        assert!(!agrees(
            "a shared trash without the sticky bit",
            |disk, _| {
                fs::create_dir(disk.join(".Trash")).unwrap();
                chmod(disk, 0o500);
            }
        ));
        assert!(!agrees("a file in place of the trash", |_, own| {
            fs::write(own, "").unwrap();
        }));
        assert!(!agrees("a link in place of the trash", |disk, own| {
            fs::create_dir(disk.join("elsewhere")).unwrap();
            std::os::unix::fs::symlink("elsewhere", own).unwrap();
        }));
        assert!(!agrees("a closed trash without folders", |_, own| {
            fs::create_dir(own).unwrap();
            chmod(own, 0o500);
        }));
        assert!(!agrees("a closed trash without one folder", |_, own| {
            fs::create_dir_all(own.join("files")).unwrap();
            chmod(own, 0o500);
        }));
        for (name, other) in [("files", "info"), ("info", "files")] {
            assert!(!agrees("a file in the trash", |_, own| {
                fs::create_dir_all(own.join(other)).unwrap();
                fs::write(own.join(name), "").unwrap();
            }));
        }
    }

    #[test]
    fn deleting_is_offered_only_while_the_drive_is_not_known() {
        let mut place = place();
        let mounted = Arc::new(Mutex::new(Vec::new()));
        let source = mounted.clone();
        place.trash = Trash::following(place.base.join("data/Trash"), move || {
            source.lock().unwrap().clone()
        });
        let path = place.file("disk/a.txt", "a");
        assert!(asks_first(&place, &path));
        mounted.lock().unwrap().push(place.base.join("disk"));
        assert!(!asks_first(&place, &path));
        mounted.lock().unwrap().clear();
        assert!(asks_first(&place, &path));
    }

    #[test]
    fn a_trash_that_does_not_exist_yet_is_empty() {
        let place = place();
        assert!(place.trash.is_empty());
        assert!(place.trash.list().unwrap().is_empty());
        assert!(place.trash.folders().is_empty());
        assert_eq!(place.trash.empty(&Control::new()).unwrap(), 0);
        assert!(!exists(&place.base.join("data")));
    }

    #[test]
    fn odd_names_survive() {
        let place = place();
        let odd = [
            OsString::from_vec(b"bad \xff\xfe name".to_vec()),
            "two\nlines".into(),
            "-rf".into(),
            "100% =sure[1]".into(),
            " spaces ".into(),
            "\u{1F980}".into(),
            ".hidden".into(),
            "x".repeat(255).into(),
            format!("{}.tar.gz", "\u{e9}".repeat(120)).into(),
        ];
        for name in odd {
            let path = place.base.join("work").join(&name);
            fs::write(&path, name.as_bytes()).unwrap();
            let item = place.trash.put(&path).unwrap();
            assert!(!exists(&path));
            let listed = place.trash.list().unwrap();
            assert_eq!(listed[0].item, item);
            assert_eq!(listed[0].entry.name, name.to_string_lossy());
            assert_eq!(listed[0].entry.hidden, name == ".hidden");
            assert_eq!(place.trash.restore(&item).unwrap(), path);
            assert_eq!(fs::read(&path).unwrap(), name.as_bytes());
        }
    }

    #[test]
    fn info_paths_are_percent_encoded() {
        let path = OsString::from_vec(b"/a b/\xff%=\n~.-_".to_vec());
        let info = write_info(Path::new(&path), "2024-01-02T03:04:05");
        assert_eq!(
            info,
            "[Trash Info]\nPath=/a%20b/%FF%25%3D%0A~.-_\nDeletionDate=2024-01-02T03:04:05\n"
        );
        let (read, date) = parse_info(info.as_bytes(), None);
        assert_eq!(read.unwrap().as_os_str(), path);
        assert_eq!(date, parse_date("2024-01-02T03:04:05"));
        assert!(date.is_some());
    }

    #[test]
    fn equal_names_get_their_own_place() {
        let place = place();
        let mut items = Vec::new();
        for text in ["1", "2", "3"] {
            let path = place.file("work/a.txt", text);
            items.push(place.trash.put(&path).unwrap());
        }
        assert_eq!(
            names(place.base.join("data/Trash/files")),
            ["a (2).txt", "a (3).txt", "a.txt"]
        );
        let path = place.base.join("work/a.txt");
        assert_eq!(place.trash.restore(&items[1]).unwrap(), path);
        assert_eq!(text(&path), "2");
        assert_eq!(
            place.trash.restore(&items[0]).unwrap(),
            place.base.join("work/a (2).txt")
        );
        assert_eq!(text(&path), "2");
        assert_eq!(text(place.base.join("work/a (2).txt")), "1");
    }

    #[test]
    fn leftover_files_and_infos_are_never_replaced() {
        let place = place();
        place.file("data/Trash/files/a", "orphan file");
        place.file("data/Trash/info/a (2).trashinfo", "orphan info");
        let path = place.file("work/a", "new");
        let item = place.trash.put(&path).unwrap();
        assert_eq!(item.file, place.base.join("data/Trash/files/a (3)"));
        assert_eq!(text(place.base.join("data/Trash/files/a")), "orphan file");
        assert_eq!(
            text(place.base.join("data/Trash/info/a (2).trashinfo")),
            "orphan info"
        );
        assert!(!exists(&place.base.join("data/Trash/info/a.trashinfo")));
    }

    #[test]
    fn folders_links_and_read_only_folders_can_be_trashed() {
        let place = place();
        let inner = place.file("work/d/x", "x");
        let folder = inner.parent().unwrap().to_path_buf();
        chmod(&folder, 0o555);
        let link = place.base.join("work/l");
        symlink(&folder, &link).unwrap();
        let linked = place.trash.put(&link).unwrap();
        assert_eq!(text(&inner), "x");
        let slashed = PathBuf::from(format!("{}/", folder.display()));
        let item = place.trash.put(&slashed).unwrap();
        assert_eq!(item.original, folder);
        assert_eq!(lstat(&item.file).unwrap().mode() & 0o777, 0o555);
        assert_eq!(place.trash.restore(&item).unwrap(), folder);
        assert_eq!(place.trash.restore(&linked).unwrap(), link);
        assert_eq!(fs::read_link(&link).unwrap(), folder);
        assert_eq!(text(&inner), "x");
        chmod(&folder, 0o755);
    }

    #[test]
    fn files_on_another_mount_use_its_own_trash() {
        let place = place();
        let path = place.file("disk/some dir/a", "a");
        let item = place.put_on_disk(&path).unwrap();
        assert_eq!(item.original, path);
        assert_eq!(item.file, place.own().join("files/a"));
        assert!(text(&item.info).contains("\nPath=some%20dir/a\n"));
        assert_eq!(lstat(&place.own()).unwrap().mode() & 0o777, 0o700);
        assert!(!exists(&place.base.join("data")));
        let listed = place.trash.list().unwrap();
        assert_eq!(listed[0].item, item);
        fs::remove_dir(place.base.join("disk/some dir")).unwrap();
        assert_eq!(place.trash.restore(&item).unwrap(), path);
    }

    #[test]
    fn a_shared_mount_trash_is_used_only_when_sticky_and_real() {
        let place = place();
        let shared = place.base.join("disk/.Trash");
        fs::create_dir(&shared).unwrap();
        chmod(&shared, 0o777);
        let item = place.put_on_disk(&place.file("disk/a", "a")).unwrap();
        assert!(item.file.starts_with(place.own()));
        chmod(&shared, 0o1777);
        let item = place.put_on_disk(&place.file("disk/b", "b")).unwrap();
        let inside = shared.join(user().to_string());
        assert_eq!(item.file, inside.join("files/b"));
        assert!(text(&item.info).contains("\nPath=b\n"));
        assert_eq!(place.trash.folders(), [inside, place.own()]);
        assert_eq!(place.trash.list().unwrap().len(), 2);
        fs::rename(&shared, place.base.join("moved")).unwrap();
        symlink(place.base.join("moved"), &shared).unwrap();
        let item = place.put_on_disk(&place.file("disk/c", "c")).unwrap();
        assert!(item.file.starts_with(place.own()));
        assert_eq!(place.trash.folders(), [place.own()]);
    }

    #[test]
    fn the_nearest_mount_is_preferred() {
        let place = place();
        let path = place.file("disk/inner/a", "a");
        let trash = Trash::with(
            place.base.join("data/Trash"),
            vec![place.base.join("disk"), place.base.join("disk/inner")],
        );
        let item = trash.put_by(&path, &place.device(), &relocate).unwrap();
        assert!(item.file.starts_with(place.base.join("disk/inner")));
        assert!(text(&item.info).contains("\nPath=a\n"));
    }

    #[test]
    fn files_without_a_usable_trash_stay_and_say_so() {
        let place = place();
        let path = place.file("disk/a", "a");
        let outside = Trash::with(place.base.join("data/Trash"), Vec::new());
        symlink(place.base.join("work"), place.own()).unwrap();
        for trash in [&outside, &place.trash] {
            let error = trash
                .put_by(&path, &place.device(), &relocate)
                .unwrap_err()
                .to_string();
            assert!(error.starts_with("a cannot be moved to the trash"));
            assert!(error.ends_with("It can be deleted permanently instead"));
            assert_eq!(text(&path), "a");
        }
        assert!(names(place.base.join("work")).is_empty());
        assert!(!exists(&place.base.join("data")));
    }

    #[test]
    fn a_refused_rename_on_the_home_device_falls_back_to_a_copy() {
        let place = place();
        let crossing =
            |_: &Path, _: &Path| -> io::Result<()> { Err(io::ErrorKind::CrossesDevices.into()) };
        let same = |_: &Path| -> io::Result<u64> { Ok(1) };
        let inner = place.file("work/d/x", "x");
        let folder = inner.parent().unwrap();
        let item = place.trash.put_by(folder, &same, &crossing).unwrap();
        assert!(!exists(folder));
        assert_eq!(text(item.file.join("x")), "x");
        assert_eq!(place.trash.list().unwrap()[0].item, item);
        let path = place.file("disk/a", "a");
        assert!(
            place
                .trash
                .put_by(&path, &place.device(), &crossing)
                .is_err()
        );
        assert_eq!(text(&path), "a");
        assert!(names(place.own().join("info")).is_empty());
    }

    #[test]
    fn a_failed_rename_leaves_nothing_in_the_trash() {
        let place = place();
        let path = place.file("work/a", "a");
        let refused =
            |_: &Path, _: &Path| -> io::Result<()> { Err(io::ErrorKind::PermissionDenied.into()) };
        let error = place.trash.put_by(&path, &device_of, &refused).unwrap_err();
        assert!(error.to_string().ends_with("permission denied"));
        assert!(names(place.base.join("data/Trash/info")).is_empty());
        assert!(names(place.base.join("data/Trash/files")).is_empty());
        assert!(place.trash.put(&place.base.join("work/missing")).is_err());
        assert!(names(place.base.join("data/Trash/info")).is_empty());
    }

    #[test]
    fn the_trash_itself_and_its_contents_cannot_be_trashed() {
        let place = place();
        let item = place.trash.put(&place.file("work/a", "a")).unwrap();
        for (path, message) in [
            (item.file.clone(), "a is already in the trash"),
            (item.info.clone(), "a.trashinfo is already in the trash"),
            (
                place.base.join("data"),
                "data contains the trash folder and cannot be moved to the trash",
            ),
        ] {
            assert_eq!(place.trash.put(&path).unwrap_err().to_string(), message);
        }
        assert!(place.trash.put(Path::new("/")).is_err());
        assert!(place.trash.put(Path::new("/proc")).is_err());
        assert_eq!(text(&item.file), "a");
    }

    #[test]
    fn broken_infos_do_not_break_the_list() {
        let place = place();
        let files = "data/Trash/files";
        let info = "data/Trash/info";
        for (name, info_text) in [
            (
                "good",
                Some("[Trash Info]\nPath=/x/good\nDeletionDate=2020-01-01T00:00:00\n"),
            ),
            (
                "windows",
                Some("[Trash Info]\r\nPath=/x/windows\r\nDeletionDate=2020-01-02T00:00:00Z\r\n"),
            ),
            (
                "twice",
                Some("[Trash Info]\nPath=/x/first\nPath=/x/second\n[Other]\nPath=/x/third\n"),
            ),
            (
                "bad date",
                Some("[Trash Info]\nPath=/x/bad\nDeletionDate=yesterday\n"),
            ),
            ("relative", Some("[Trash Info]\nPath=x/y\n")),
            ("climbs", Some("[Trash Info]\nPath=/x/../y\n")),
            ("root", Some("[Trash Info]\nPath=/\n")),
            ("other group", Some("[Other]\nPath=/x/y\n")),
            ("nul", Some("[Trash Info]\nPath=/x/%00y\n")),
            ("empty", Some("")),
            ("no info", None),
        ] {
            place.file(Path::new(files).join(name), "data");
            if let Some(text) = info_text {
                place.file(Path::new(info).join(format!("{name}.trashinfo")), text);
            }
        }
        place.file(
            Path::new(info).join("gone.trashinfo"),
            "[Trash Info]\nPath=/x/gone\n",
        );
        fs::write(
            place.base.join(info).join("binary.trashinfo"),
            b"\xff\x00\xfe",
        )
        .unwrap();
        fs::create_dir(place.base.join(info).join("folder.trashinfo")).unwrap();
        let listed = place.trash.list().unwrap();
        assert_eq!(listed.len(), 11);
        let of = |name: &str| {
            listed
                .iter()
                .find(|found| found.item.file.file_name() == Some(OsStr::new(name)))
                .unwrap()
        };
        assert_eq!(listed[0].entry.name, "windows");
        assert_eq!(listed[1].entry.name, "good");
        assert_eq!(of("windows").item.original, Path::new("/x/windows"));
        assert!(of("windows").item.deleted > of("good").item.deleted);
        assert_eq!(of("twice").item.original, Path::new("/x/first"));
        assert_eq!(of("twice").item.deleted, None);
        assert_eq!(of("bad date").item.original, Path::new("/x/bad"));
        for name in [
            "relative",
            "climbs",
            "root",
            "other group",
            "nul",
            "empty",
            "no info",
        ] {
            let found = of(name);
            assert_eq!(found.item.original, Path::new(""));
            assert_eq!(found.entry.name, name);
            let error = place.trash.restore(&found.item).unwrap_err().to_string();
            assert_eq!(
                error,
                format!("The original location of {name} is not known")
            );
            assert!(exists(&found.item.file));
        }
    }

    #[test]
    fn mount_infos_cannot_point_outside_the_mount() {
        let top = Path::new("/disk");
        for (path, expected) in [
            ("a/b", Some("/disk/a/b")),
            ("/disk/a", Some("/disk/a")),
            ("/etc/passwd", None),
            ("../etc", None),
            ("a/../../etc", None),
            ("", None),
            ("/disk", None),
        ] {
            assert_eq!(
                resolve(Path::new(path), Some(top)),
                expected.map(PathBuf::from),
                "{path}"
            );
        }
    }

    #[test]
    fn broken_links_are_listed() {
        let place = place();
        let link = place.base.join("work/l");
        symlink("missing", &link).unwrap();
        place.trash.put(&link).unwrap();
        let listed = place.trash.list().unwrap();
        assert_eq!(listed[0].entry.kind, Kind::BrokenLink);
        assert_eq!(listed[0].entry.name, "l");
    }

    #[test]
    fn restoring_makes_missing_folders_and_never_replaces() {
        let place = place();
        let path = place.file("work/one/two/a.txt", "trashed");
        let item = place.trash.put(&path).unwrap();
        fs::remove_dir_all(place.base.join("work/one")).unwrap();
        assert_eq!(place.trash.restore(&item).unwrap(), path);
        let item = place.trash.put(&path).unwrap();
        fs::write(&path, "newer").unwrap();
        let restored = place.trash.restore(&item).unwrap();
        assert_eq!(restored, path.with_file_name("a (2).txt"));
        assert_eq!(text(&path), "newer");
        assert_eq!(text(restored), "trashed");
        assert!(place.trash.restore(&item).is_err());
        let item = place.trash.put(&path).unwrap();
        fs::remove_dir_all(place.base.join("work/one")).unwrap();
        fs::write(place.base.join("work/one"), "in the way").unwrap();
        assert!(place.trash.restore(&item).is_err());
        assert_eq!(text(&item.file), "newer");
        assert!(exists(&item.info));
    }

    #[test]
    fn items_from_elsewhere_are_refused() {
        let place = place();
        let precious = place.file("work/precious", "x");
        let item = place.trash.put(&place.file("work/a", "a")).unwrap();
        let foreign = TrashItem {
            file: precious.clone(),
            ..item.clone()
        };
        let climbing = TrashItem {
            file: item.file.join(".."),
            ..item.clone()
        };
        let mixed = TrashItem {
            info: precious.clone(),
            ..item.clone()
        };
        for wrong in [foreign, climbing, mixed] {
            assert!(place.trash.erase(&wrong, &Control::new()).is_err());
            assert!(place.trash.restore(&wrong).is_err());
        }
        assert_eq!(text(&precious), "x");
        assert_eq!(text(&item.file), "a");
    }

    #[test]
    fn erasing_removes_one_item() {
        let place = place();
        let locked = place.file("work/d/sub/x", "x");
        chmod(locked.parent().unwrap(), 0o500);
        let precious = place.file("work/precious/y", "y");
        symlink(precious.parent().unwrap(), place.base.join("work/d/link")).unwrap();
        let folder = place.trash.put(&place.base.join("work/d")).unwrap();
        let kept = place.trash.put(&place.file("work/a", "a")).unwrap();
        let control = Control::new();
        control.cancel();
        assert!(matches!(
            place.trash.erase(&folder, &control),
            Err(Error::Cancelled)
        ));
        assert!(exists(&folder.file) && exists(&folder.info));
        place.trash.erase(&folder, &Control::new()).unwrap();
        assert!(!exists(&folder.file) && !exists(&folder.info));
        assert_eq!(text(&precious), "y");
        assert_eq!(place.trash.list().unwrap()[0].item, kept);
        place.trash.erase(&folder, &Control::new()).unwrap();
    }

    #[test]
    fn emptying_removes_everything_everywhere() {
        let place = place();
        for name in ["a", "b"] {
            place
                .trash
                .put(&place.file(Path::new("work").join(name), "x"))
                .unwrap();
        }
        place.trash.put(&place.file("work/d/x", "x")).unwrap();
        place.put_on_disk(&place.file("disk/c", "c")).unwrap();
        place.file("data/Trash/files/orphan", "x");
        place.file("data/Trash/info/orphan2.trashinfo", "x");
        place.file("data/Trash/info/unrelated", "x");
        place.file("data/Trash/directorysizes", "x");
        let control = Control::new();
        control.cancel();
        assert!(matches!(place.trash.empty(&control), Err(Error::Cancelled)));
        assert_eq!(place.trash.list().unwrap().len(), 5);
        assert_eq!(place.trash.empty(&Control::new()).unwrap(), 5);
        assert!(place.trash.is_empty());
        assert_eq!(names(place.base.join("data/Trash/info")), ["unrelated"]);
        assert!(names(place.own().join("files")).is_empty());
        assert!(names(place.own().join("info")).is_empty());
        assert!(!exists(&place.base.join("data/Trash/directorysizes")));
        assert_eq!(place.trash.empty(&Control::new()).unwrap(), 0);
    }

    #[test]
    fn dates_are_local_and_tolerant() {
        let date = parse_date("2024-06-15T12:30:45").unwrap();
        let local: DateTime<Local> = date.into();
        assert_eq!(local.format(DATE).to_string(), "2024-06-15T12:30:45");
        assert_eq!(parse_date("2024-06-15T12:30:45.123"), Some(date));
        for bad in [
            "",
            "2024",
            "2024-13-01T00:00:00",
            "\u{1F980}2024-06-15T12:30",
        ] {
            assert_eq!(parse_date(bad), None);
        }
    }

    #[test]
    fn mounts_skip_system_network_and_read_only_file_systems() {
        let text = "\
42 1 259:2 / / rw,noatime shared:1 - ext4 /dev/nvme0n1p2 rw
51 42 0:26 / /proc rw,nosuid shared:11 - proc proc rw
43 41 0:28 / /dev/shm rw,nosuid shared:3 - tmpfs tmpfs rw
52 42 0:30 / /run rw,nosuid shared:12 - tmpfs tmpfs rw
56 42 0:52 / /tmp rw,noatime shared:191 - tmpfs tmpfs rw
62 42 0:53 / /home/user rw,relatime shared:197 - btrfs /dev/nvme3n1p1 rw
68 62 0:55 / /home/user/shared rw shared:203 - autofs systemd-1 rw
142 68 0:121 / /home/user/shared rw shared:485 - nfs4 server:/x rw
70 42 8:1 / /run/media/user/My\\040Stick\\134x rw - vfat /dev/sda1 rw
71 42 8:2 / /run/media/user/disc ro - udf /dev/sr0 ro
72 42 8:3 / /mnt/windows rw - fuseblk /dev/sdb1 rw
73 42 0:75 / /run/user/1000/gvfs rw - fuse.gvfsd-fuse gvfsd-fuse rw
74 42 0:76 / /mnt/ssh rw - fuse.sshfs host: rw
75 42 0:77 / /mnt/vault rw - fuse.gocryptfs /x rw
76 42 0:78 / /mnt/smb rw - cifs //server/x rw
77 42 8:4 / /mnt/twice rw - nfs4 server:/x rw
78 42 8:4 / /mnt/twice rw - ext4 /dev/sdc1 rw
broken line
1 2 3
";
        let expected = [
            "/",
            "/tmp",
            "/home/user",
            "/run/media/user/My Stick\\x",
            "/mnt/windows",
            "/mnt/vault",
            "/mnt/twice",
        ];
        assert_eq!(parse_mounts(text), expected.map(PathBuf::from));
        assert!(parse_mounts("").is_empty());
    }

    #[test]
    fn the_mount_table_of_this_system_is_readable() {
        let table = fs::read("/proc/self/mountinfo").unwrap_or_default();
        for mount in parse_mounts(&String::from_utf8_lossy(&table)) {
            assert!(mount.is_absolute());
            assert!(!mount.starts_with("/proc") && !mount.starts_with("/sys"));
        }
    }

    #[test]
    fn escapes_in_the_mount_table_are_decoded() {
        for (field, plain) in [
            ("/a\\040b", "/a b"),
            ("/a\\011b\\012c", "/a\tb\nc"),
            ("/a\\", "/a\\"),
            ("/a\\04", "/a\\04"),
            ("/a\\999", "/a\\999"),
        ] {
            assert_eq!(unescape(field), Path::new(plain));
        }
    }

    #[test]
    fn the_home_trash_follows_the_data_folder() {
        let home = Some(PathBuf::from("/home/user"));
        for (data, expected) in [
            (Some("/data"), "/data/Trash"),
            (Some("relative"), "/home/user/.local/share/Trash"),
            (Some(""), "/home/user/.local/share/Trash"),
            (None, "/home/user/.local/share/Trash"),
        ] {
            assert_eq!(
                home_trash(data.map(OsString::from), home.clone()),
                Path::new(expected)
            );
        }
        assert_eq!(home_trash(None, None), Path::new("/nonexistent/Trash"));
    }

    #[test]
    fn many_equal_names_find_a_place_quickly() {
        let place = place();
        for _ in 0..150 {
            let path = place.file("work/a", "x");
            place.trash.put(&path).unwrap();
        }
        assert_eq!(place.trash.list().unwrap().len(), 150);
    }
}
