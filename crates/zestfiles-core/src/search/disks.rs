use crate::network::octal_unescape;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};

const LOCAL: &[&str] = &[
    "ecryptfs",
    "fuse.cryfs",
    "fuse.encfs",
    "fuse.exfat",
    "fuse.gocryptfs",
    "fuse.ntfs",
    "fuse.ntfs-3g",
    "fuse.securefs",
    "fuse.veracrypt",
    "zfs",
];
const FOREIGN: &[&str] = &[
    "9p",
    "afs",
    "beegfs",
    "ceph",
    "cifs",
    "coda",
    "glusterfs",
    "lustre",
    "ncpfs",
    "nfs",
    "nfs4",
    "orangefs",
    "pvfs2",
    "smb3",
    "smbfs",
    "squashfs",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mount {
    device: Vec<u8>,
    pub(crate) root: PathBuf,
    pub(crate) path: PathBuf,
    pub(crate) kind: String,
    pub(crate) source: Vec<u8>,
}

impl Mount {
    fn is_local(&self) -> bool {
        let kind = self.kind.as_str();
        if FOREIGN.contains(&kind) {
            return false;
        }
        LOCAL.contains(&kind)
            || self.path == Path::new("/")
            || self.source.starts_with(b"/dev/") && kind != "fuse" && !kind.starts_with("fuse.")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Disks {
    pub(super) local: Vec<PathBuf>,
    pub(super) mounts: HashSet<PathBuf>,
}

pub(crate) fn table(mountinfo: &[u8]) -> Vec<Mount> {
    let path = |field: &[u8]| PathBuf::from(OsString::from_vec(octal_unescape(field)));
    mountinfo
        .split(|byte| *byte == b'\n')
        .filter_map(|line| {
            let fields: Vec<&[u8]> = line.split(|byte| *byte == b' ').collect();
            let split = fields.iter().skip(6).position(|field| *field == b"-")? + 6;
            Some(Mount {
                device: fields.get(2)?.to_vec(),
                root: path(fields.get(3)?),
                path: path(fields.get(4)?),
                kind: String::from_utf8_lossy(fields.get(split + 1)?).to_ascii_lowercase(),
                source: octal_unescape(fields.get(split + 2)?),
            })
        })
        .collect()
}

pub(crate) fn holder<'a>(visible: &'a HashMap<PathBuf, Mount>, path: &Path) -> Option<&'a Mount> {
    path.ancestors().find_map(|folder| visible.get(folder))
}

impl Disks {
    pub(super) fn read(mountinfo: &[u8]) -> Self {
        let table = table(mountinfo);
        let visible: HashMap<PathBuf, Mount> = table
            .iter()
            .map(|mount| (mount.path.clone(), mount.clone()))
            .collect();
        let mut local: Vec<&Mount> = Vec::new();
        for mount in &table {
            if visible.get(&mount.path) != Some(mount) || !mount.is_local() {
                continue;
            }
            let shown_elsewhere = visible.values().any(|other| {
                other.device == mount.device
                    && other.root != mount.root
                    && mount.kind != "btrfs"
                    && mount.root.strip_prefix(&other.root).is_ok_and(|inside| {
                        holder(&visible, &other.path.join(inside)) == Some(other)
                    })
            });
            let twice = local.iter().any(|other| {
                other.path == mount.path
                    || (&other.device, &other.root) == (&mount.device, &mount.root)
            });
            if !shown_elsewhere && !twice {
                local.push(mount);
            }
        }
        Self {
            local: local.iter().map(|mount| mount.path.clone()).collect(),
            mounts: visible.into_keys().collect(),
        }
    }

    pub(super) fn of(&self, path: &Path) -> Option<&Path> {
        let mount = path
            .ancestors()
            .find(|folder| self.mounts.contains(*folder))?;
        self.local
            .iter()
            .find(|disk| disk.as_path() == mount)
            .map(PathBuf::as_path)
    }

    pub(super) fn foreign(&self) -> HashSet<PathBuf> {
        self.mounts
            .iter()
            .filter(|path| !self.local.contains(path))
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOUNTINFO: &[u8] = br"42 1 259:2 / / rw,noatime shared:1 - ext4 /dev/nvme0n1p2 rw
41 42 0:9 / /dev rw,nosuid shared:2 - devtmpfs devtmpfs rw,size=4096k
45 42 0:27 / /sys rw,nosuid shared:5 - sysfs sysfs rw
46 42 0:26 / /proc rw,nosuid shared:6 - proc proc rw
56 42 0:52 / /tmp rw,noatime shared:191 - tmpfs tmpfs rw
62 42 0:53 / /home rw,relatime shared:197 - btrfs /dev/nvme3n1p1 rw,subvol=/
68 62 0:55 / /home/shared rw,relatime shared:203 - autofs systemd-1 rw,fd=117
142 68 0:121 / /home/shared rw,relatime shared:485 - nfs4 10.0.0.1:/backup rw,vers=4.2
248 42 259:1 / /boot rw,relatime shared:215 - vfat /dev/nvme0n1p1 rw
362 42 0:75 / /run/user/1000/gvfs rw,nosuid shared:464 - fuse.gvfsd-fuse gvfsd-fuse rw
409 42 0:76 / /run/user/1000/doc rw,nosuid shared:482 - fuse.portal /dev/fuse rw
500 42 8:17 / /media/USB\040stick\303\251\377 rw,nosuid shared:500 - fuseblk /dev/sdb1 rw
501 42 0:80 / /tank rw shared:501 - zfs tank rw
502 42 7:1 / /snap/x/1 ro shared:502 - squashfs /dev/loop1 ro
503 42 0:81 / /srv/files rw shared:503 - cifs //server/files rw
504 42 0:82 / /var/lib/docker/merged rw shared:504 - overlay overlay rw
bad line
505 42 0:83 / /short -
";

    fn usb() -> PathBuf {
        PathBuf::from(OsString::from_vec(b"/media/USB stick\xc3\xa9\xff".to_vec()))
    }

    #[test]
    fn only_local_disks_are_kept() {
        let disks = Disks::read(MOUNTINFO);
        assert_eq!(
            disks.local,
            [
                PathBuf::from("/"),
                "/home".into(),
                "/boot".into(),
                usb(),
                "/tank".into(),
            ]
        );
        assert!(disks.mounts.contains(Path::new("/home/shared")));
        assert!(disks.foreign().contains(Path::new("/tmp")));
        assert!(!disks.foreign().contains(Path::new("/home")));
    }

    #[test]
    fn a_path_belongs_to_the_disk_that_is_mounted_there() {
        let disks = Disks::read(MOUNTINFO);
        let of = |path: &str| disks.of(Path::new(path)).map(Path::to_path_buf);
        assert_eq!(of("/etc/fstab"), Some("/".into()));
        assert_eq!(of("/home/user/a"), Some("/home".into()));
        assert_eq!(of("/homes/a"), Some("/".into()));
        assert_eq!(of("/home/shared/a"), None);
        assert_eq!(of("/proc/1"), None);
        assert_eq!(of("/srv/files/a"), None);
        assert_eq!(of("/srv/other"), Some("/".into()));
        assert_eq!(disks.of(&usb().join("a")), Some(usb().as_path()));
    }

    #[test]
    fn the_same_files_are_not_listed_twice() {
        let twice = Disks::read(
            b"1 0 8:1 / / rw - ext4 /dev/sda1 rw
2 1 8:1 /data/x /srv/x rw - ext4 /dev/sda1 rw
3 1 8:2 / /disk rw - ext4 /dev/sdb1 rw
4 1 8:2 / /again rw - ext4 /dev/sdb1 rw
5 1 0:4 /@ /sub rw - btrfs /dev/sdc1 rw
6 1 0:4 /@home /subhome rw - btrfs /dev/sdc1 rw
",
        );
        assert_eq!(
            twice.local,
            ["/", "/disk", "/sub", "/subhome"].map(PathBuf::from)
        );
        assert_eq!(twice.of(Path::new("/srv/x/a")), None);
    }

    #[test]
    fn a_folder_that_is_mounted_over_itself_is_still_listed() {
        let own = Disks::read(
            b"1 0 8:1 / / rw - ext4 /dev/sda1 rw
2 1 8:1 /home /home rw - ext4 /dev/sda1 rw
",
        );
        assert_eq!(own.local, ["/", "/home"].map(PathBuf::from));
    }

    #[test]
    fn a_live_system_is_searched_too() {
        let live = Disks::read(b"1 0 0:20 / / rw - overlay overlay rw\n");
        assert_eq!(live.local, [PathBuf::from("/")]);
        let remote = Disks::read(b"1 0 0:20 / / rw - nfs4 server:/root rw\n");
        assert!(remote.local.is_empty());
    }
}
