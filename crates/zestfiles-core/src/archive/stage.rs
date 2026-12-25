use super::{STAGING_PREFIX, Skipped, names, tool};
use crate::{Control, IoContext, Result};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, Permissions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt, symlink};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

const LINK_LIMIT: u32 = 40;

static COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug)]
pub(super) struct Staging {
    root: PathBuf,
    pub(super) files: PathBuf,
    _lock: Option<fs::File>,
}

fn unique_name() -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos() as u64;
    let count = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{STAGING_PREFIX}{:x}-{now:x}-{count:x}", std::process::id())
}

impl Staging {
    pub(super) fn new(folder: &Path) -> Result<Self> {
        loop {
            let root = folder.join(unique_name());
            match DirBuilder::new().mode(0o700).create(&root) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error).at(folder),
                Ok(()) => {
                    let files = root.join("files");
                    let _lock = crate::ops::hold(&root);
                    let staging = Self { root, files, _lock };
                    fs::create_dir(&staging.files).at(folder)?;
                    return Ok(staging);
                }
            }
        }
    }

    pub(super) fn name(&self) -> String {
        self.root
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }

    pub(super) fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    pub(super) fn keeps_times(&self) -> bool {
        use rustix::fs::{AtFlags, CWD, Timespec, Timestamps, utimensat};
        let day = Timespec {
            tv_sec: 86_400,
            tv_nsec: 0,
        };
        let times = Timestamps {
            last_access: day,
            last_modification: day,
        };
        utimensat(CWD, &self.root, &times, AtFlags::empty()).is_ok()
    }

    pub(super) fn clear(&self) -> Result<()> {
        remove_all(&self.files).at(&self.files)?;
        fs::create_dir(&self.files).at(&self.files)
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = remove_all(&self.root);
    }
}

fn open_up(path: &Path) -> io::Result<()> {
    let mode = fs::symlink_metadata(path)?.permissions().mode();
    if mode & 0o700 != 0o700 {
        fs::set_permissions(path, Permissions::from_mode(mode & 0o7777 | 0o700))?;
    }
    Ok(())
}

pub(super) fn remove_all(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {}
        result => return result,
    }
    let mut folders = vec![path.to_path_buf()];
    while let Some(folder) = folders.pop() {
        open_up(&folder)?;
        for entry in fs::read_dir(&folder)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                folders.push(entry.path());
            }
        }
    }
    fs::remove_dir_all(path)
}

pub(super) struct Cleaning<'a> {
    pub(super) placeholders: &'a [Skipped],
    pub(super) charset: Option<&'a str>,
    pub(super) writable: bool,
}

#[derive(Debug, Default)]
pub(super) struct Contents {
    pub(super) items: u64,
    pub(super) skipped: Vec<Skipped>,
    links: Vec<PathBuf>,
    modes: Vec<(PathBuf, u32)>,
}

#[derive(Default)]
struct Shared {
    expected: u64,
    paths: Vec<PathBuf>,
}

fn is_newer(metadata: &fs::Metadata, started: Option<SystemTime>) -> bool {
    match (metadata.created(), started) {
        (Ok(created), Some(started)) => created > started,
        _ => false,
    }
}

fn relative<'a>(path: &'a Path, root: &Path) -> &'a Path {
    path.strip_prefix(root).unwrap_or(path)
}

fn drop_file(path: &Path, root: &Path, reason: &str, contents: &mut Contents) -> Result<()> {
    fs::remove_file(path).at(path)?;
    contents.items = contents.items.saturating_sub(1);
    contents.skipped.push(Skipped {
        path: relative(path, root).to_string_lossy().into_owned(),
        reason: reason.to_string(),
    });
    Ok(())
}

pub(super) fn clean(root: &Path, cleaning: &Cleaning, control: &Control) -> Result<Contents> {
    let mut contents = Contents::default();
    for item in cleaning
        .placeholders
        .iter()
        .filter(|item| item.reason == tool::OUTSIDE)
    {
        let path = Path::new(&item.path);
        let inside = path
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        let path = root.join(path);
        if inside
            && fs::symlink_metadata(&path)
                .is_ok_and(|metadata| metadata.is_file() && metadata.len() == 0)
        {
            fs::remove_file(&path).at(&path)?;
        }
    }
    let started = fs::symlink_metadata(root)
        .and_then(|metadata| metadata.created())
        .ok();
    let mut shared: HashMap<(u64, u64), Shared> = HashMap::new();
    let mut odd_names = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        control.check()?;
        let mode = fs::symlink_metadata(&folder).at(&folder)?.mode() & 0o7777;
        if mode & 0o700 != 0o700 {
            fs::set_permissions(&folder, Permissions::from_mode(mode | 0o700)).at(&folder)?;
            if !cleaning.writable && folder != root {
                contents
                    .modes
                    .push((relative(&folder, root).to_path_buf(), mode));
            }
        }
        for entry in fs::read_dir(&folder).at(&folder)? {
            let path = entry.at(&folder)?.path();
            let metadata = fs::symlink_metadata(&path).at(&path)?;
            let kind = metadata.file_type();
            contents.items += 1;
            if cleaning.charset.is_some()
                && path.file_name().is_some_and(|name| name.to_str().is_none())
            {
                odd_names.push(path.clone());
            }
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_symlink() {
                contents.links.push(relative(&path, root).to_path_buf());
            } else if kind.is_file() {
                let mode = metadata.mode() & 0o7777;
                let wanted = mode & 0o777 | if cleaning.writable { 0o600 } else { 0 };
                if mode != wanted {
                    fs::set_permissions(&path, Permissions::from_mode(wanted)).at(&path)?;
                }
                if metadata.nlink() > 1 && !is_newer(&metadata, started) {
                    let entry = shared.entry((metadata.dev(), metadata.ino())).or_default();
                    entry.expected = metadata.nlink();
                    entry.paths.push(path);
                }
            } else {
                drop_file(&path, root, "is a device, pipe or socket", &mut contents)?;
            }
        }
    }
    for group in shared.into_values() {
        if group.expected > group.paths.len() as u64 {
            for path in &group.paths {
                drop_file(path, root, tool::OUTSIDE, &mut contents)?;
            }
        }
    }
    if cleaning.charset.is_some() && !odd_names.is_empty() {
        rename_odd(root, odd_names, cleaning.charset, &mut contents, control)?;
    }
    Ok(contents)
}

fn rename_odd(
    root: &Path,
    mut paths: Vec<PathBuf>,
    charset: Option<&str>,
    contents: &mut Contents,
    control: &Control,
) -> Result<()> {
    paths.retain(|path| !names::is_free(path));
    paths.sort_by_key(|path| std::cmp::Reverse(path.components().count()));
    let raw: Vec<&[u8]> = paths
        .iter()
        .map(|path| path.file_name().unwrap_or_default().as_bytes())
        .collect();
    let decoded = super::zip::decode(&raw, charset, control);
    for (path, name) in paths.iter().zip(decoded) {
        let usable = !name.contains(['/', '\0', '\u{fffd}']) && !matches!(&*name, "." | "..");
        let is_dir = path.is_dir() && !path.is_symlink();
        let Some(parent) = path.parent().filter(|_| usable) else {
            continue;
        };
        let renamed = names::place(path, parent, OsStr::new(&name), is_dir)?;
        let (old, new) = (relative(path, root), relative(&renamed, root));
        let moved = |path: &mut PathBuf| {
            if let Ok(rest) = path.strip_prefix(old) {
                *path = if rest.as_os_str().is_empty() {
                    new.to_path_buf()
                } else {
                    new.join(rest)
                };
            }
        };
        contents.links.iter_mut().for_each(moved);
        contents.modes.iter_mut().for_each(|(path, _)| moved(path));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Reach {
    Outside,
    Inside(Vec<usize>),
}

enum Step {
    Into(OsString),
    Up,
    Stay,
    Root,
}

fn steps(target: &Path) -> Vec<Step> {
    target
        .components()
        .map(|part| match part {
            Component::Normal(name) => Step::Into(name.to_os_string()),
            Component::ParentDir => Step::Up,
            Component::CurDir => Step::Stay,
            Component::RootDir | Component::Prefix(_) => Step::Root,
        })
        .collect()
}

fn reach(root: &Path, link: &Path, target: &Path, siblings_known: bool) -> Reach {
    let mut place: Vec<OsString> = link
        .parent()
        .into_iter()
        .flat_map(Path::iter)
        .map(OsStr::to_os_string)
        .collect();
    let mut crossings = Vec::new();
    let mut hops = 0;
    let mut pending: VecDeque<(Step, Option<usize>)> = steps(target)
        .into_iter()
        .enumerate()
        .map(|(index, step)| (step, Some(index)))
        .collect();
    while let Some((step, index)) = pending.pop_front() {
        match step {
            Step::Root => return Reach::Outside,
            Step::Stay => continue,
            Step::Up => {
                if place.pop().is_none() {
                    return Reach::Outside;
                }
                continue;
            }
            Step::Into(name) => place.push(name),
        }
        let here = root.join(place.iter().collect::<PathBuf>());
        let metadata = fs::symlink_metadata(&here);
        if place.len() == 1 {
            if !siblings_known && metadata.is_err() {
                return Reach::Outside;
            }
            crossings.extend(index);
        }
        if metadata.is_ok_and(|metadata| metadata.is_symlink()) {
            hops += 1;
            if hops > LINK_LIMIT {
                break;
            }
            let Ok(next) = fs::read_link(&here) else {
                return Reach::Outside;
            };
            place.pop();
            for step in steps(&next).into_iter().rev() {
                pending.push_front((step, None));
            }
        }
    }
    Reach::Inside(crossings)
}

pub(super) fn drop_escaping_links(
    root: &Path,
    contents: &mut Contents,
    siblings_known: bool,
) -> Result<usize> {
    let mut escaping = HashSet::new();
    for link in &contents.links {
        let path = root.join(link);
        let target = match fs::read_link(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                escaping.insert(link.clone());
                continue;
            }
            result => result.at(&path)?,
        };
        if reach(root, link, &target, siblings_known) == Reach::Outside {
            escaping.insert(link.clone());
        }
    }
    contents.links.retain(|link| !escaping.contains(link));
    for link in &escaping {
        let path = root.join(link);
        if !names::is_free(&path) {
            drop_file(&path, root, tool::OUTSIDE, contents)?;
        }
    }
    Ok(escaping.len())
}

pub(super) fn top_level(root: &Path) -> Result<Vec<(OsString, bool)>> {
    let mut items = Vec::new();
    for entry in fs::read_dir(root).at(root)? {
        let entry = entry.at(root)?;
        let is_dir = entry.file_type().at(entry.path())?.is_dir();
        items.push((entry.file_name(), is_dir));
    }
    items.sort();
    Ok(items)
}

fn plan(items: &[(OsString, bool)], folder: &Path) -> HashMap<OsString, OsString> {
    let mut taken: HashSet<OsString> = HashSet::new();
    let own: HashSet<&OsString> = items.iter().map(|(name, _)| name).collect();
    items
        .iter()
        .map(|(name, is_dir)| {
            let chosen = (1..u32::MAX)
                .map(|number| names::numbered(name, number, *is_dir))
                .find(|candidate| {
                    (candidate == name || !own.contains(candidate))
                        && !taken.contains(candidate)
                        && names::is_free(&folder.join(candidate))
                })
                .unwrap_or_else(|| name.clone());
            taken.insert(chosen.clone());
            (name.clone(), chosen)
        })
        .collect()
}

fn redirect_links(
    root: &Path,
    contents: &Contents,
    chosen: &HashMap<OsString, OsString>,
) -> Result<()> {
    if chosen.iter().all(|(old, new)| old == new) {
        return Ok(());
    }
    for link in &contents.links {
        let path = root.join(link);
        let target = fs::read_link(&path).at(&path)?;
        let Reach::Inside(crossings) = reach(root, link, &target, true) else {
            continue;
        };
        let mut changed = false;
        let redirected: PathBuf = target
            .components()
            .enumerate()
            .map(|(index, part)| {
                let new = chosen
                    .get(part.as_os_str())
                    .filter(|new| crossings.contains(&index) && *new != part.as_os_str());
                changed |= new.is_some();
                new.map_or(part.as_os_str(), OsString::as_os_str)
            })
            .collect();
        if changed {
            fs::remove_file(&path).at(&path)?;
            symlink(&redirected, &path).at(&path)?;
        }
    }
    Ok(())
}

impl Contents {
    pub(super) fn keep_only(&mut self, folder: &Path, names: &HashSet<OsString>) {
        let chosen = |path: &Path| {
            let rest = path.strip_prefix(folder).ok()?;
            names
                .contains(rest.iter().next()?)
                .then(|| rest.to_path_buf())
        };
        self.links = self.links.iter().filter_map(|link| chosen(link)).collect();
        self.modes = self
            .modes
            .iter()
            .filter_map(|(path, mode)| Some((chosen(path)?, *mode)))
            .collect();
    }
}

pub(super) fn restore_modes(contents: &Contents, locate: impl Fn(&Path) -> Option<PathBuf>) {
    for (path, mode) in contents.modes.iter().rev() {
        if let Some(current) = locate(path) {
            let _ = fs::set_permissions(current, Permissions::from_mode(*mode));
        }
    }
}

pub(super) enum Layout<'a> {
    Spread,
    Together(&'a OsStr),
}

pub(super) fn deliver(
    staging: &Staging,
    contents: &Contents,
    folder: &Path,
    layout: &Layout,
) -> Result<Vec<PathBuf>> {
    let root = &staging.files;
    if let Layout::Together(name) = layout {
        let target = names::place(root, folder, name, true)?;
        restore_modes(contents, |path| Some(target.join(path)));
        return Ok(vec![target]);
    }
    let items = top_level(root)?;
    let chosen = plan(&items, folder);
    redirect_links(root, contents, &chosen)?;
    let mut moved: Vec<(&OsString, PathBuf)> = Vec::new();
    for (name, is_dir) in &items {
        let wanted = chosen.get(name).unwrap_or(name);
        match names::place(&root.join(name), folder, wanted, *is_dir) {
            Ok(target) => moved.push((name, target)),
            Err(error) => {
                for (name, target) in moved.iter().rev() {
                    let _ = fs::rename(target, root.join(name));
                }
                return Err(error);
            }
        }
    }
    let by_name: HashMap<&OsStr, &PathBuf> = moved
        .iter()
        .map(|(name, target)| (name.as_os_str(), target))
        .collect();
    restore_modes(contents, |path| {
        let mut parts = path.iter();
        let target = by_name.get(parts.next()?)?;
        Some(target.iter().chain(parts).collect())
    });
    Ok(moved.into_iter().map(|(_, target)| target).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;

    const PLAIN: Cleaning = Cleaning {
        placeholders: &[],
        charset: None,
        writable: false,
    };

    fn staging() -> (tempfile::TempDir, Staging) {
        let folder = tempfile::tempdir().unwrap();
        let staging = Staging::new(folder.path()).unwrap();
        (folder, staging)
    }

    fn mode(path: &Path) -> u32 {
        fs::symlink_metadata(path).unwrap().mode() & 0o7777
    }

    fn set_mode(path: &Path, mode: u32) {
        fs::set_permissions(path, Permissions::from_mode(mode)).unwrap();
    }

    fn names_in(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn staging_is_private_hidden_and_removed_on_drop() {
        let (folder, staging) = staging();
        assert!(staging.name().starts_with('.'));
        assert_eq!(mode(&staging.root), 0o700);
        let locked = staging.files.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("file"), b"x").unwrap();
        set_mode(&locked, 0);
        drop(staging);
        assert_eq!(names_in(folder.path()), Vec::<String>::new());
    }

    #[test]
    fn staging_in_a_missing_folder_names_that_folder() {
        let folder = tempfile::tempdir().unwrap();
        let missing = folder.path().join("missing");
        let error = Staging::new(&missing).unwrap_err();
        assert!(matches!(error, Error::Io { path, .. } if path == missing));
    }

    #[test]
    fn clearing_leaves_an_empty_folder() {
        let (_folder, staging) = staging();
        fs::write(staging.files.join("a"), b"x").unwrap();
        staging.clear().unwrap();
        assert_eq!(names_in(&staging.files), Vec::<String>::new());
    }

    #[test]
    fn cleaning_drops_special_bits_and_special_files() {
        let (_folder, staging) = staging();
        let file = staging.files.join("suid");
        fs::write(&file, b"x").unwrap();
        set_mode(&file, 0o6755);
        let pipe = staging.files.join("pipe");
        rustix::fs::mkfifoat(rustix::fs::CWD, &pipe, rustix::fs::Mode::RWXU).unwrap();
        let _socket = std::os::unix::net::UnixListener::bind(staging.files.join("s")).unwrap();
        let contents = clean(&staging.files, &PLAIN, &Control::default()).unwrap();
        assert_eq!(mode(&file), 0o755);
        assert_eq!(names_in(&staging.files), ["suid"]);
        assert_eq!(contents.items, 1);
        assert_eq!(contents.skipped.len(), 2);
    }

    #[test]
    fn hard_links_to_files_outside_are_dropped() {
        let folder = tempfile::tempdir().unwrap();
        let outside = folder.path().join("outside");
        fs::write(&outside, b"precious").unwrap();
        let staging = Staging::new(folder.path()).unwrap();
        fs::hard_link(&outside, staging.files.join("bad")).unwrap();
        fs::write(staging.files.join("one"), b"x").unwrap();
        fs::hard_link(staging.files.join("one"), staging.files.join("two")).unwrap();
        let contents = clean(&staging.files, &PLAIN, &Control::default()).unwrap();
        assert_eq!(names_in(&staging.files), ["one", "two"]);
        assert_eq!(contents.skipped[0].path, "bad");
        assert_eq!(fs::read(&outside).unwrap(), b"precious");
    }

    #[test]
    fn only_links_that_leave_the_archive_are_dropped() {
        let (_folder, staging) = staging();
        let root = &staging.files;
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::write(root.join("a/file"), b"x").unwrap();
        let links = [
            ("a/ok", "file", true),
            ("a/b/up", "../file", true),
            ("a/dangling", "missing", true),
            ("a/root", "../a/file", true),
            ("a/absolute", "/etc/passwd", false),
            ("a/out", "../../x", false),
            ("a/deep", "b/../../../x", false),
            ("a/parent", "b/back", true),
            ("a/b/back", "..", true),
            ("a/tricky", "b/back/../../x", false),
            ("a/loop", "loop", true),
            ("a/through", "absolute/x", false),
        ];
        for (name, target, _) in links {
            symlink(target, root.join(name)).unwrap();
        }
        let mut contents = clean(root, &PLAIN, &Control::default()).unwrap();
        let dropped = drop_escaping_links(root, &mut contents, true).unwrap();
        for (name, target, kept) in links {
            assert_eq!(
                fs::read_link(root.join(name)).is_ok(),
                kept,
                "{name} -> {target}"
            );
        }
        assert_eq!(dropped, 5);
        assert_eq!(contents.skipped.len(), 5);
    }

    #[test]
    fn links_to_unknown_neighbours_are_dropped_when_items_join_other_files() {
        let (_folder, staging) = staging();
        let root = &staging.files;
        fs::create_dir(root.join("a")).unwrap();
        fs::create_dir(root.join("b")).unwrap();
        symlink("../b/x", root.join("a/known")).unwrap();
        symlink("../notes", root.join("a/unknown")).unwrap();
        let mut contents = clean(root, &PLAIN, &Control::default()).unwrap();
        assert_eq!(drop_escaping_links(root, &mut contents, true).unwrap(), 0);
        assert_eq!(drop_escaping_links(root, &mut contents, false).unwrap(), 1);
        assert_eq!(names_in(&root.join("a")), ["known"]);
    }

    #[test]
    fn links_follow_items_that_get_a_new_name() {
        let (folder, staging) = staging();
        let root = &staging.files;
        fs::create_dir(root.join("a")).unwrap();
        fs::create_dir(root.join("b")).unwrap();
        fs::write(root.join("b/file"), b"new").unwrap();
        symlink("../b/file", root.join("a/link")).unwrap();
        symlink("b", root.join("top")).unwrap();
        fs::create_dir(folder.path().join("b")).unwrap();
        fs::write(folder.path().join("b/file"), b"old").unwrap();
        let mut contents = clean(root, &PLAIN, &Control::default()).unwrap();
        drop_escaping_links(root, &mut contents, false).unwrap();
        let created = deliver(&staging, &contents, folder.path(), &Layout::Spread).unwrap();
        assert_eq!(
            created,
            ["a", "b (2)", "top"].map(|name| folder.path().join(name))
        );
        assert_eq!(fs::read(folder.path().join("a/link")).unwrap(), b"new");
        assert_eq!(fs::read(folder.path().join("top/file")).unwrap(), b"new");
        assert_eq!(fs::read(folder.path().join("b/file")).unwrap(), b"old");
    }

    #[test]
    fn read_only_folders_are_moved_and_keep_their_mode() {
        for layout in [Layout::Spread, Layout::Together(OsStr::new("own"))] {
            let (folder, staging) = staging();
            let inner = staging.files.join("top/inner");
            fs::create_dir_all(&inner).unwrap();
            fs::write(inner.join("file"), b"x").unwrap();
            set_mode(&inner, 0o500);
            set_mode(&staging.files.join("top"), 0o555);
            let contents = clean(&staging.files, &PLAIN, &Control::default()).unwrap();
            let created = deliver(&staging, &contents, folder.path(), &layout).unwrap();
            let top = match layout {
                Layout::Spread => created[0].clone(),
                Layout::Together(_) => created[0].join("top"),
            };
            assert_eq!(mode(&top), 0o555);
            assert_eq!(mode(&top.join("inner")), 0o500);
            assert_eq!(fs::read(top.join("inner/file")).unwrap(), b"x");
            remove_all(&created[0]).unwrap();
        }
    }

    #[test]
    fn disc_images_become_writable() {
        let (_folder, staging) = staging();
        let top = staging.files.join("top");
        fs::create_dir(&top).unwrap();
        fs::write(top.join("file"), b"x").unwrap();
        set_mode(&top.join("file"), 0o444);
        set_mode(&top, 0o555);
        let cleaning = Cleaning {
            writable: true,
            ..PLAIN
        };
        let contents = clean(&staging.files, &cleaning, &Control::default()).unwrap();
        assert_eq!(mode(&top), 0o755);
        assert_eq!(mode(&top.join("file")), 0o644);
        assert!(contents.modes.is_empty());
    }

    #[test]
    fn empty_placeholders_of_refused_links_are_removed() {
        let (folder, staging) = staging();
        let outside = folder.path().join("outside");
        fs::write(&outside, b"").unwrap();
        fs::write(staging.files.join("r"), b"").unwrap();
        fs::write(staging.files.join("full"), b"x").unwrap();
        let absolute = outside.to_str().unwrap();
        let refused = ["r", "full", "../../outside", absolute].map(|path| Skipped {
            path: path.into(),
            reason: tool::OUTSIDE.into(),
        });
        let cleaning = Cleaning {
            placeholders: &refused,
            ..PLAIN
        };
        clean(&staging.files, &cleaning, &Control::default()).unwrap();
        assert_eq!(names_in(&staging.files), ["full"]);
        assert!(outside.exists());
    }

    #[test]
    fn planned_names_avoid_existing_and_archived_names() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("a"), b"x").unwrap();
        let items = [("a", false), ("a (2)", false), ("b", false)]
            .map(|(name, is_dir)| (OsString::from(name), is_dir));
        let chosen = plan(&items, folder.path());
        assert_eq!(chosen[OsStr::new("a")], "a (3)");
        assert_eq!(chosen[OsStr::new("a (2)")], "a (2)");
        assert_eq!(chosen[OsStr::new("b")], "b");
    }

    #[test]
    fn cleaning_stops_when_cancelled() {
        let (_folder, staging) = staging();
        let control = Control::default();
        control.cancel();
        assert!(matches!(
            clean(&staging.files, &PLAIN, &control),
            Err(Error::Cancelled)
        ));
    }

    #[test]
    fn a_failed_delivery_puts_everything_back() {
        let (folder, staging) = staging();
        fs::write(staging.files.join("a"), b"1").unwrap();
        fs::write(staging.files.join("b"), b"2").unwrap();
        let contents = clean(&staging.files, &PLAIN, &Control::default()).unwrap();
        let missing = folder.path().join("missing");
        assert!(deliver(&staging, &contents, &missing, &Layout::Spread).is_err());
        assert_eq!(names_in(&staging.files), ["a", "b"]);
    }

    #[test]
    fn a_failed_delivery_moves_everything_back() {
        let (_folder, staging) = staging();
        fs::write(staging.files.join("a"), b"one").unwrap();
        let folder = staging.files.join("b/inner");
        fs::create_dir_all(&folder).unwrap();
        let result = deliver(&staging, &Contents::default(), &folder, &Layout::Spread);
        assert!(result.is_err(), "{result:?}");
        assert_eq!(names_in(&folder), Vec::<String>::new());
        assert_eq!(names_in(&staging.files), ["a", "b"]);
        assert_eq!(fs::read(staging.files.join("a")).unwrap(), b"one");
    }
}
