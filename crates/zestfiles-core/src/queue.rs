use rustix::fs::{FlockOperation, flock};
use rustix::time::{ClockId, clock_gettime};
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const FOLDER: &str = "zestfiles-disks";

#[derive(Clone, Debug)]
pub struct Queue {
    folder: PathBuf,
    owner: String,
}

#[derive(Debug)]
pub struct Ticket {
    name: String,
    owner: String,
    places: Vec<(PathBuf, File)>,
    active: bool,
}

pub fn folder() -> Option<PathBuf> {
    let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
    runtime.is_absolute().then(|| runtime.join(FOLDER))
}

fn count() -> u64 {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

fn folder_name(disk: &str) -> String {
    blake3::hash(disk.as_bytes()).to_hex()[..24].to_string()
}

fn take(path: &Path) -> Option<File> {
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .ok()?;
    flock(&file, FlockOperation::LockExclusive).ok()?;
    Some(file)
}

fn is_alive(name: &str) -> bool {
    let process = name.split('-').nth(1).unwrap_or_default();
    Path::new("/proc").join(process).exists()
}

fn is_active(path: &Path, name: &str) -> bool {
    let Ok(file) = File::open(path) else {
        return false;
    };
    if flock(&file, FlockOperation::NonBlockingLockShared).is_err() {
        return true;
    }
    if !is_alive(name) {
        let _ = fs::remove_file(path);
    }
    false
}

impl Queue {
    pub fn within(folder: PathBuf) -> Self {
        Self {
            folder,
            owner: format!("{}-{}", std::process::id(), count()),
        }
    }

    pub fn draw(&self, disks: &[String]) -> Option<Ticket> {
        if disks.is_empty() {
            return None;
        }
        let now = clock_gettime(ClockId::Boottime);
        let name = format!(
            "{:012}{:09}-{}-{}",
            now.tv_sec,
            now.tv_nsec,
            self.owner,
            count()
        );
        let mut ticket = Ticket {
            name,
            owner: self.owner.clone(),
            places: Vec::new(),
            active: true,
        };
        for disk in disks {
            let folder = self.folder.join(folder_name(disk));
            DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&folder)
                .ok()?;
            let hidden = folder.join(format!(".{}", ticket.name));
            let path = folder.join(&ticket.name);
            let file = take(&hidden)?;
            if fs::rename(&hidden, &path).is_err() {
                let _ = fs::remove_file(&hidden);
                return None;
            }
            ticket.places.push((path, file));
        }
        Some(ticket)
    }
}

impl Ticket {
    pub fn set_active(&mut self, active: bool) {
        if self.active == active {
            return;
        }
        self.active = active;
        let lock = if active {
            FlockOperation::LockExclusive
        } else {
            FlockOperation::LockShared
        };
        for (_, file) in &self.places {
            let _ = flock(file, lock);
        }
    }

    fn is_behind(&self, name: &str) -> bool {
        let owner = name.split_once('-').map(|(_, rest)| rest);
        let own = owner.is_some_and(|rest| {
            rest.strip_prefix(self.owner.as_str())
                .is_some_and(|rest| rest.starts_with('-'))
        });
        !own && !name.starts_with('.') && name < self.name.as_str()
    }

    pub fn is_blocked(&self) -> bool {
        self.places.iter().any(|(path, _)| {
            let names = path.parent().and_then(|folder| fs::read_dir(folder).ok());
            names.into_iter().flatten().flatten().any(|entry| {
                let name = entry.file_name();
                name.to_str()
                    .is_some_and(|name| self.is_behind(name) && is_active(&entry.path(), name))
            })
        })
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        for (path, _) in &self.places {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn disks(names: &[&str]) -> Vec<String> {
        names.iter().map(ToString::to_string).collect()
    }

    fn files(folder: &Path) -> usize {
        let Ok(found) = fs::read_dir(folder) else {
            return 0;
        };
        found
            .flatten()
            .map(|entry| fs::read_dir(entry.path()).unwrap().count())
            .sum()
    }

    #[test]
    fn later_tickets_of_others_wait_for_the_same_disk() {
        let folder = tempdir().unwrap();
        let [one, two, three] = [(); 3].map(|()| Queue::within(folder.path().to_path_buf()));
        let first = one.draw(&disks(&["sda"])).unwrap();
        let second = two.draw(&disks(&["sda", "sdb"])).unwrap();
        let third = three.draw(&disks(&["sdb"])).unwrap();
        let other = three.draw(&disks(&["sdc"])).unwrap();
        assert!(!first.is_blocked() && !other.is_blocked());
        assert!(second.is_blocked() && third.is_blocked());
        drop(first);
        assert!(!second.is_blocked());
        assert!(third.is_blocked());
        drop(second);
        assert!(!third.is_blocked());
        drop((third, other));
        assert_eq!(files(folder.path()), 0);
    }

    #[test]
    fn tickets_of_one_window_do_not_wait_for_each_other_here() {
        let folder = tempdir().unwrap();
        let queue = Queue::within(folder.path().to_path_buf());
        let _first = queue.draw(&disks(&["sda"])).unwrap();
        let second = queue.draw(&disks(&["sda"])).unwrap();
        assert!(!second.is_blocked());
    }

    #[test]
    fn an_idle_ticket_holds_nobody_up() {
        let folder = tempdir().unwrap();
        let [one, two] = [(); 2].map(|()| Queue::within(folder.path().to_path_buf()));
        let mut first = one.draw(&disks(&["sda"])).unwrap();
        let second = two.draw(&disks(&["sda"])).unwrap();
        first.set_active(false);
        assert!(!second.is_blocked());
        assert_eq!(files(folder.path()), 2);
        first.set_active(true);
        assert!(second.is_blocked());
    }

    #[test]
    fn a_ticket_of_a_program_that_ended_is_removed() {
        let folder = tempdir().unwrap();
        let queue = Queue::within(folder.path().to_path_buf());
        let ticket = queue.draw(&disks(&["sda"])).unwrap();
        let place = ticket.places[0].0.parent().unwrap().to_path_buf();
        fs::write(place.join("000000000000000000001-4294967295-0-0"), "").unwrap();
        fs::write(place.join("notes"), "").unwrap();
        assert!(!ticket.is_blocked());
        assert_eq!(files(folder.path()), 2);
    }

    #[test]
    fn nothing_is_drawn_without_a_disk_or_a_folder() {
        let folder = tempdir().unwrap();
        let queue = Queue::within(folder.path().to_path_buf());
        assert!(queue.draw(&[]).is_none());
        let queue = Queue::within("/proc/none".into());
        assert!(queue.draw(&disks(&["sda"])).is_none());
    }
}
