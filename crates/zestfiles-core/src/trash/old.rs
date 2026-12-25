use super::{Trash, TrashItem};
use crate::{Control, Error, Result};
use std::time::{Duration, SystemTime};

const DAY: u64 = 86_400;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Erased {
    pub count: usize,
    pub failed: Vec<String>,
}

fn is_old(item: &TrashItem, days: u64, now: SystemTime) -> bool {
    let age = item
        .deleted
        .and_then(|deleted| now.duration_since(deleted).ok());
    days > 0 && age.is_some_and(|age| age >= Duration::from_secs(days.saturating_mul(DAY)))
}

impl Trash {
    pub fn older_than(&self, days: u64, now: SystemTime) -> Result<Vec<TrashItem>> {
        if days == 0 {
            return Ok(Vec::new());
        }
        Ok(self
            .list()?
            .into_iter()
            .map(|entry| entry.item)
            .filter(|item| is_old(item, days, now))
            .collect())
    }

    fn is_unchanged(&self, item: &TrashItem) -> bool {
        let Some(name) = item.file.file_name() else {
            return false;
        };
        self.stores()
            .iter()
            .any(|store| store.read_item(name) == *item)
    }

    pub fn erase_older_than(
        &self,
        days: u64,
        now: SystemTime,
        control: &Control,
    ) -> Result<Erased> {
        let mut erased = Erased::default();
        for item in self.older_than(days, now)? {
            control.check()?;
            if !self.is_unchanged(&item) {
                continue;
            }
            match self.erase(&item, control) {
                Ok(()) => erased.count += 1,
                Err(Error::Cancelled) => return Err(Error::Cancelled),
                Err(error) => erased.failed.push(error.to_string()),
            }
        }
        Ok(erased)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::{Path, PathBuf};
    use tempfile::{TempDir, tempdir};

    fn dated(root: &Path, name: &str, date: &str) -> PathBuf {
        let trash = root.join("Trash");
        fs::create_dir_all(trash.join("files")).unwrap();
        fs::create_dir_all(trash.join("info")).unwrap();
        let file = trash.join("files").join(name);
        fs::write(&file, name).unwrap();
        fs::write(
            trash.join("info").join(format!("{name}.trashinfo")),
            format!("[Trash Info]\nPath=/work/{name}\n{date}\n"),
        )
        .unwrap();
        file
    }

    fn filled() -> (TempDir, Trash, SystemTime) {
        let root = tempdir().unwrap();
        dated(root.path(), "old", "DeletionDate=2020-01-01T10:00:00");
        dated(root.path(), "new", "DeletionDate=2020-02-20T10:00:00");
        dated(root.path(), "later", "DeletionDate=2031-01-01T10:00:00");
        dated(root.path(), "unknown", "DeletionDate=soon");
        dated(root.path(), "missing", "");
        fs::write(root.path().join("Trash/files/orphan"), "x").unwrap();
        let trash = Trash::with(root.path().join("Trash"), Vec::new());
        let now = trash
            .list()
            .unwrap()
            .into_iter()
            .find(|entry| entry.entry.name == "new")
            .and_then(|entry| entry.item.deleted)
            .unwrap();
        (root, trash, now)
    }

    fn left(trash: &Trash) -> Vec<String> {
        let mut names: Vec<String> = trash
            .list()
            .unwrap()
            .into_iter()
            .map(|entry| entry.entry.name)
            .collect();
        names.sort();
        names
    }

    #[test]
    fn only_items_with_a_known_old_date_are_removed() {
        let (root, trash, now) = filled();
        let old = trash.older_than(30, now).unwrap();
        assert_eq!(old.len(), 1);
        assert_eq!(old[0].original, Path::new("/work/old"));
        let erased = trash.erase_older_than(30, now, &Control::new()).unwrap();
        assert_eq!((erased.count, erased.failed.len()), (1, 0));
        assert_eq!(
            left(&trash),
            ["later", "missing", "new", "orphan", "unknown"]
        );
        assert!(!root.path().join("Trash/info/old.trashinfo").exists());
    }

    #[test]
    fn the_age_is_counted_in_whole_days() {
        let (_root, trash, now) = filled();
        let after = |seconds: u64| now + Duration::from_secs(seconds);
        assert_eq!(trash.older_than(30, after(30 * DAY - 1)).unwrap().len(), 1);
        assert_eq!(trash.older_than(30, after(30 * DAY)).unwrap().len(), 2);
        assert!(trash.older_than(0, after(9000 * DAY)).unwrap().is_empty());
        assert!(trash.older_than(u64::MAX, now).unwrap().is_empty());
    }

    #[test]
    fn a_name_used_again_is_kept_and_a_cancelled_run_stops() {
        let (root, trash, now) = filled();
        let old = trash.older_than(30, now).unwrap().remove(0);
        assert!(trash.is_unchanged(&old));
        dated(root.path(), "old", "DeletionDate=2020-02-20T10:00:00");
        assert!(!trash.is_unchanged(&old));
        dated(root.path(), "old", "DeletionDate=2020-01-01T10:00:00");
        let control = Control::new();
        control.cancel();
        assert!(trash.erase_older_than(30, now, &control).is_err());
        assert_eq!(left(&trash).len(), 6);
    }
}
