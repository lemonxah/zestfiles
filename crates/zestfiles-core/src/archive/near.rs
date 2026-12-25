use super::browse::Stamp;
use super::names;
use super::visits::{Run, start_run};
use crate::drives::Drives;
use crate::entry::display_name;
use crate::format::{Units, size};
use crate::{Control, Error, IoContext, Result, devices, network, ops, places};
use std::fs::{self, File};
use std::ops::Deref;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

const FORWARD: u64 = 256 << 10;

static LAST: Mutex<Option<Arc<Copied>>> = Mutex::new(None);

struct Copied {
    original: PathBuf,
    stamp: Stamp,
    path: PathBuf,
    _run: Run,
}

pub(super) struct Opened {
    original: PathBuf,
    copy: Option<Arc<Copied>>,
}

impl Opened {
    pub(super) fn original(&self) -> &Path {
        &self.original
    }
}

impl Deref for Opened {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.copy.as_ref().map_or(&self.original, |copy| &copy.path)
    }
}

pub(super) fn is_only_read_in_order(path: &Path) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    let end = file
        .metadata()
        .map_or(0, |metadata| metadata.len().saturating_sub(1));
    let fails = |at: u64| file.read_exact_at(&mut [0], at).is_err();
    end > 0 && (fails(end.min(FORWARD)) || fails(0))
}

fn volumes(first: &Path) -> Result<Vec<PathBuf>> {
    let split = names::by_name(first).is_some_and(|named| named.volume.is_some());
    let Some(folder) = first.parent().filter(|_| split) else {
        return Ok(vec![first.to_path_buf()]);
    };
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).at(folder)? {
        let path = entry.at(folder)?.path();
        if path == first || names::first_volume(&path) == first {
            found.push(path);
        }
    }
    Ok(found)
}

fn copied(first: &Path, cache: &Path, control: &Control) -> Result<Copied> {
    let stamp = Stamp::of(first)?;
    let volumes = volumes(first)?;
    let run = start_run(cache)?;
    let mut needed = 0;
    for volume in &volumes {
        needed += fs::metadata(volume).at(volume)?.len();
    }
    if let Ok(usage) = devices::usage(cache)
        && usage.available < needed
    {
        return Err(Error::Invalid(format!(
            "{} has to be copied to this computer before it can be opened, which needs {}. Only {} are free in {}",
            display_name(first),
            size(needed, Units::Binary),
            size(usage.available, Units::Binary),
            cache.display()
        )));
    }
    for volume in &volumes {
        let target = run.folder.join(volume.file_name().unwrap_or_default());
        let input = File::open(volume).at(volume)?;
        let output = File::create_new(&target).at(&target)?;
        let method = ops::Method::Range;
        ops::copy_data(&input, &output, volume, method, control, &mut |_| {})?;
        Drives::none().settle(&output).at(&target)?;
    }
    Ok(Copied {
        original: first.to_path_buf(),
        stamp,
        path: run.folder.join(first.file_name().unwrap_or_default()),
        _run: run,
    })
}

fn last() -> std::sync::MutexGuard<'static, Option<Arc<Copied>>> {
    LAST.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn forget() {
    let gone = last().take();
    drop(gone);
}

pub(super) fn reach(first: PathBuf, control: &Control) -> Result<Opened> {
    let mut copy = None;
    if network::is_gvfs(&first) {
        let stamp = Stamp::of(&first)?;
        copy = last()
            .clone()
            .filter(|last| last.original == first && last.stamp == stamp && last.path.is_file());
        if copy.is_none() && is_only_read_in_order(&first) {
            let cache = places::cache_dir().join("zestfiles/archives");
            let new = Arc::new(copied(&first, &cache, control)?);
            let old = last().replace(new.clone());
            drop(old);
            copy = Some(new);
        }
    }
    Ok(Opened {
        original: first,
        copy,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_parts_of_an_archive_are_copied_and_removed_again() {
        let root = tempfile::tempdir().unwrap();
        let (server, cache) = (root.path().join("server"), root.path().join("cache"));
        fs::create_dir(&server).unwrap();
        for name in ["a.7z.001", "a.7z.002", "b.7z.001", "c.zip", "a.txt"] {
            fs::write(server.join(name), name).unwrap();
        }
        let copy = |name: &str| copied(&server.join(name), &cache, &Control::new()).unwrap();
        let names = |copy: &Copied| {
            let folder = fs::read_dir(copy.path.parent().unwrap()).unwrap();
            let mut names: Vec<_> = folder.map(|entry| entry.unwrap().file_name()).collect();
            names.sort();
            names
        };
        let split = copy("a.7z.001");
        assert_eq!(names(&split), ["a.7z.001", "a.7z.002"]);
        assert_eq!(fs::read_to_string(&split.path).unwrap(), "a.7z.001");
        let single = copy("c.zip");
        assert_eq!(names(&single), ["c.zip"]);
        let opened = Opened {
            original: server.join("c.zip"),
            copy: Some(Arc::new(single)),
        };
        assert_eq!(opened.original(), server.join("c.zip"));
        assert!(opened.starts_with(&cache));
        drop((split, opened));
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
        let control = Control::new();
        control.cancel();
        let stopped = copied(&server.join("c.zip"), &cache, &control);
        assert!(matches!(stopped, Err(Error::Cancelled)));
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
    }

    #[test]
    fn an_archive_on_this_computer_is_read_in_place() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("c.zip");
        fs::write(&file, "archive").unwrap();
        assert!(!is_only_read_in_order(&file));
        assert!(!is_only_read_in_order(&root.path().join("missing")));
        let opened = reach(file.clone(), &Control::new()).unwrap();
        assert_eq!(&*opened, file);
        assert_eq!(opened.original(), file);
    }
}
