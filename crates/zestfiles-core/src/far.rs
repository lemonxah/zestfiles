use crate::entry::{Entry, Kind, describe, without_metadata};
use crate::mime;
use crate::network::{Reach, within};
use std::collections::BTreeMap;
use std::fs::{self, DirEntry};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

type Read = dyn Fn(PathBuf) -> io::Result<Entry> + Send + Sync;

fn read(path: PathBuf) -> io::Result<Entry> {
    fs::symlink_metadata(&path).map(|own| describe(path, &own))
}

pub(crate) fn set_aside(folder: &Path, items: Vec<DirEntry>) -> (Vec<DirEntry>, Vec<Entry>) {
    let limit = crate::network::PATIENCE;
    set_aside_with(&Reach::now(), folder, items, limit, &read)
}

fn set_aside_with(
    reach: &Reach,
    folder: &Path,
    items: Vec<DirEntry>,
    limit: Duration,
    read: &'static Read,
) -> (Vec<DirEntry>, Vec<Entry>) {
    if reach.is_everything_near() || reach.is_far(folder) {
        return (items, Vec::new());
    }
    let place = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let mut near = Vec::with_capacity(items.len());
    let mut far: BTreeMap<PathBuf, Vec<DirEntry>> = BTreeMap::new();
    for item in items {
        let path = || place.join(item.file_name());
        let root = match item.file_type() {
            Ok(kind) if kind.is_symlink() => reach.root(&path()),
            Ok(kind) if kind.is_dir() => reach.place(&path()),
            _ => None,
        };
        match root {
            Some(root) => far.entry(root).or_default().push(item),
            None => near.push(item),
        }
    }
    let entries = thread::scope(|scope| {
        let asked: Vec<_> = far
            .iter()
            .map(|(root, items)| {
                scope.spawn(move || {
                    let paths: Vec<PathBuf> = items.iter().map(DirEntry::path).collect();
                    within(root, limit, move || {
                        paths.into_iter().map(read).collect::<Vec<_>>()
                    })
                })
            })
            .collect();
        let mut entries = Vec::new();
        for (asked, items) in asked.into_iter().zip(far.values()) {
            let answers = asked.join().ok().flatten();
            let mut answers = answers.into_iter().flatten();
            for item in items {
                match answers.next() {
                    Some(Ok(entry)) => entries.push(entry),
                    Some(Err(error)) if error.kind() == io::ErrorKind::NotFound => {}
                    Some(Err(_)) => entries.push(without_metadata(item)),
                    None => entries.push(silent(item)),
                }
            }
        }
        entries
    });
    (near, entries)
}

fn silent(item: &DirEntry) -> Entry {
    let mut entry = without_metadata(item);
    entry.kind = Kind::Directory;
    entry.mime = mime::for_name(&entry.name, entry.kind);
    entry
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::os::unix::fs::symlink;
    use std::sync::{Mutex, MutexGuard};
    use std::time::Instant;
    use tempfile::tempdir;

    static GATE: Mutex<()> = Mutex::new(());

    fn slow(path: PathBuf) -> io::Result<Entry> {
        if path.ends_with("dead") || path.ends_with("film") {
            let _open: Option<MutexGuard<'_, ()>> = GATE.lock().ok();
        }
        read(path)
    }

    #[test]
    fn a_folder_is_listed_although_a_server_in_it_is_silent() {
        let folder = tempdir().unwrap();
        let home = fs::canonicalize(folder.path()).unwrap();
        for name in ["dead", "alive", "near"] {
            fs::create_dir(home.join(name)).unwrap();
        }
        fs::write(home.join("dead/film.mkv"), "12").unwrap();
        fs::write(home.join("alive/song.ogg"), "123").unwrap();
        symlink("dead/film.mkv", home.join("film")).unwrap();
        symlink("alive/song.ogg", home.join("song")).unwrap();
        symlink("near", home.join("link")).unwrap();
        symlink("nothing", home.join("broken")).unwrap();
        let place = home.display();
        let table = format!(
            "1 0 8:1 / / rw - ext4 /dev/sda1 rw\n2 1 0:1 / {place}/dead rw - nfs a:/ rw\n3 1 0:2 / {place}/alive rw - cifs //b/c rw\n"
        );
        let reach = Reach::of(table.as_bytes());
        let list = || {
            let items = fs::read_dir(&home).unwrap().map(Result::unwrap).collect();
            let limit = Duration::from_secs(1);
            let (near, far) = set_aside_with(&reach, &home, items, limit, &slow);
            let mut names: Vec<_> = near.iter().map(DirEntry::file_name).collect();
            names.sort();
            assert_eq!(names, ["broken", "link", "near"]);
            far.into_iter()
                .map(|entry| (entry.name.clone(), entry))
                .collect::<HashMap<_, _>>()
        };
        {
            let _closed = GATE.lock().unwrap();
            let far = list();
            assert_eq!(far.len(), 4);
            for name in ["dead", "film"] {
                assert!(far[name].is_dir() && far[name].modified.is_none(), "{name}");
            }
            assert_eq!(
                far["film"].link_target.as_deref(),
                Some(Path::new("dead/film.mkv"))
            );
            assert!(far["alive"].is_dir() && far["alive"].modified.is_some());
            assert_eq!((far["song"].kind, far["song"].size), (Kind::File, 3));
            let started = Instant::now();
            assert!(list()["dead"].modified.is_none());
            assert!(started.elapsed() < Duration::from_millis(900));
        }
        let started = Instant::now();
        while list()["dead"].modified.is_none() {
            assert!(started.elapsed() < Duration::from_secs(20));
        }
        assert_eq!(list()["film"].size, 2);
        let inside = fs::read_dir(home.join("dead")).unwrap();
        let items: Vec<DirEntry> = inside.map(Result::unwrap).collect();
        let limit = Duration::from_secs(1);
        let (near, far) = set_aside_with(&reach, &home.join("dead"), items, limit, &slow);
        assert_eq!((near.len(), far.len()), (1, 0));
    }
}
