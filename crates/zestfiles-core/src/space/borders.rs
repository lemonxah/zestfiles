use crate::search::disks::{Mount, holder, table};
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

const BTRFS_TOP: u64 = 256;

#[derive(Debug, Default)]
pub(super) struct Borders {
    closed: HashMap<PathBuf, HashSet<OsString>>,
    open: HashSet<PathBuf>,
}

impl Borders {
    pub(super) fn around(root: &Path) -> Self {
        let table = fs::read("/proc/self/mountinfo").unwrap_or_default();
        let real = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        Self::read(&table, root, &real, &|path| {
            use std::os::unix::fs::MetadataExt;
            fs::symlink_metadata(path).is_ok_and(|found| found.ino() == BTRFS_TOP)
        })
    }

    fn read(mountinfo: &[u8], root: &Path, real: &Path, is_top: &dyn Fn(&Path) -> bool) -> Self {
        let table = table(mountinfo);
        let visible: HashMap<PathBuf, Mount> = table
            .iter()
            .map(|mount| (mount.path.clone(), mount.clone()))
            .collect();
        let own = holder(&visible, real);
        let mut seen: HashSet<&Path> = own.iter().map(|own| own.root.as_path()).collect();
        let mut borders = Self::default();
        for mount in &table {
            if visible.get(&mount.path) != Some(mount) {
                continue;
            }
            let Some(inside) = mount
                .path
                .strip_prefix(real)
                .ok()
                .filter(|inside| !inside.as_os_str().is_empty())
            else {
                continue;
            };
            let path = root.join(inside);
            let same_disk = own.is_some_and(|own| {
                own.kind == "btrfs" && mount.kind == "btrfs" && own.source == mount.source
            });
            if same_disk && !seen.contains(&*mount.root) && is_top(&mount.path) {
                seen.insert(&mount.root);
                borders.open.insert(path);
            } else if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
                borders
                    .closed
                    .entry(parent.to_path_buf())
                    .or_default()
                    .insert(name.to_os_string());
            }
        }
        borders
    }

    pub(super) fn closed_in(&self, folder: &Path) -> Option<&HashSet<OsString>> {
        self.closed.get(folder)
    }

    pub(super) fn opens(&self, folder: &Path, name: &OsStr) -> bool {
        !self.open.is_empty() && self.open.contains(&folder.join(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &[u8] = b"30 1 0:25 /@ / rw - btrfs /dev/nvme0n1p2 rw,subvol=/@
31 30 0:25 /@home /home rw - btrfs /dev/nvme0n1p2 rw,subvol=/@home
32 30 0:25 /@home /srv/again rw - btrfs /dev/nvme0n1p2 rw,subvol=/@home
33 30 0:25 /@home/me/work /srv/work rw - btrfs /dev/nvme0n1p2 rw,subvol=/@home
34 31 0:40 / /home/me/games rw - btrfs /dev/nvme1n1p1 rw
35 31 0:50 / /home/me/my\\040nas rw - nfs4 10.0.0.1:/share rw
36 30 0:5 / /proc rw - proc proc rw
";

    fn borders(root: &str, real: &str) -> (Vec<String>, Vec<String>) {
        let found = Borders::read(TABLE, Path::new(root), Path::new(real), &|path| {
            path != Path::new("/srv/work")
        });
        let mut open: Vec<String> = found
            .open
            .iter()
            .map(|path| path.display().to_string())
            .collect();
        let mut closed: Vec<String> = found
            .closed
            .iter()
            .flat_map(|(folder, names)| names.iter().map(|name| folder.join(name)))
            .map(|path| path.display().to_string())
            .collect();
        open.sort();
        closed.sort();
        (open, closed)
    }

    #[test]
    fn subvolumes_of_the_same_disk_are_entered_once_and_other_drives_are_not() {
        let (open, closed) = borders("/", "/");
        assert_eq!(open, ["/home"]);
        assert_eq!(
            closed,
            [
                "/home/me/games",
                "/home/me/my nas",
                "/proc",
                "/srv/again",
                "/srv/work"
            ]
        );
    }

    #[test]
    fn a_folder_that_is_reached_through_a_link_keeps_its_name() {
        let (open, closed) = borders("/links/me", "/home/me");
        assert!(open.is_empty());
        assert_eq!(closed, ["/links/me/games", "/links/me/my nas"]);
    }

    #[test]
    fn the_folder_itself_is_never_a_border() {
        assert_eq!(borders("/home/me/games", "/home/me/games").1.len(), 0);
    }
}
