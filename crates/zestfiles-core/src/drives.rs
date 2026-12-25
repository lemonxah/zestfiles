use crate::devices::{self, Usage};
use crate::network;
use std::fs::{self, File};
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const CLONING: [&str; 3] = ["btrfs", "xfs", "bcachefs"];
const FAT_LIMIT: u64 = u32::MAX as u64;
const DEPTH: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Names {
    #[default]
    Free,
    Windows,
    WindowsOnly,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub id: String,
    pub file_system: String,
    pub disks: Vec<String>,
    pub rotational: bool,
    pub removable: bool,
    pub remote: bool,
    pub usage: Option<Usage>,
}

impl Place {
    pub fn is_same(&self, other: &Self) -> bool {
        self.id == other.id && self.file_system == other.file_system
    }

    pub fn clones_from(&self, source: &Self) -> bool {
        self.is_same(source) && CLONING.contains(&self.file_system.as_str())
    }

    pub fn largest_file(&self) -> Option<u64> {
        matches!(self.file_system.as_str(), "vfat" | "msdos").then_some(FAT_LIMIT)
    }

    pub fn names(&self) -> Names {
        match self.file_system.as_str() {
            "vfat" | "msdos" | "exfat" => Names::Windows,
            "ntfs" | "ntfs3" | "fuseblk" => Names::WindowsOnly,
            _ => Names::Free,
        }
    }

    pub fn keeps_holes(&self) -> bool {
        !matches!(
            self.file_system.as_str(),
            "vfat" | "msdos" | "exfat" | "fuse.gvfsd-fuse"
        )
    }

    pub fn title(&self) -> Option<&'static str> {
        match self.file_system.as_str() {
            "vfat" | "msdos" => Some("FAT32"),
            "exfat" => Some("exFAT"),
            "ntfs" | "ntfs3" | "fuseblk" => Some("NTFS"),
            _ => None,
        }
    }

    pub fn is_slow(&self) -> bool {
        self.removable || self.remote
    }

    pub fn room(&self) -> Option<u64> {
        self.usage
            .filter(|usage| usage.total > 0)
            .map(|usage| usage.available)
    }

    pub fn shares_disk(&self, other: &Self) -> bool {
        if self.disks.is_empty() || other.disks.is_empty() {
            return self.is_same(other);
        }
        self.disks.iter().any(|disk| other.disks.contains(disk))
    }
}

type Find = Arc<dyn Fn(&Path) -> Option<Place> + Send + Sync>;
type Flush = Arc<dyn Fn(&File) -> io::Result<()> + Send + Sync>;

#[derive(Clone)]
pub struct Drives {
    find: Find,
    sync: Flush,
    settle: Flush,
}

impl std::fmt::Debug for Drives {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Drives")
    }
}

impl Drives {
    pub fn system() -> Self {
        Self::with(|path| {
            let table = fs::read("/proc/self/mountinfo").ok()?;
            place(&table, Path::new("/sys"), path)
        })
    }

    pub fn none() -> Self {
        Self::with(|_| None)
    }

    pub fn with(find: impl Fn(&Path) -> Option<Place> + Send + Sync + 'static) -> Self {
        Self {
            find: Arc::new(find),
            sync: Arc::new(|file| Ok(rustix::fs::syncfs(file)?)),
            settle: Arc::new(File::sync_all),
        }
    }

    pub fn syncing(
        mut self,
        sync: impl Fn(&File) -> io::Result<()> + Send + Sync + 'static,
    ) -> Self {
        self.sync = Arc::new(sync);
        self
    }

    pub fn settling(
        mut self,
        settle: impl Fn(&File) -> io::Result<()> + Send + Sync + 'static,
    ) -> Self {
        self.settle = Arc::new(settle);
        self
    }

    pub fn place(&self, path: &Path) -> Option<Place> {
        (self.find)(path)
    }

    pub(crate) fn sync(&self, file: &File) -> io::Result<()> {
        (self.sync)(file)
    }

    pub(crate) fn settle(&self, file: &File) -> io::Result<()> {
        match (self.settle)(file) {
            Err(error) if is_not_offered(&error) => Ok(()),
            result => result,
        }
    }
}

fn is_not_offered(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(libc::EINVAL | libc::ENOTSUP | libc::ENOSYS)
    )
}

struct Mount {
    device: String,
    point: PathBuf,
    kind: String,
    source: PathBuf,
}

fn mount(line: &[u8]) -> Option<Mount> {
    let fields: Vec<&[u8]> = line.split(|byte| *byte == b' ').collect();
    let split = fields.iter().position(|field| *field == b"-")?;
    let path =
        |field: &[u8]| PathBuf::from(std::ffi::OsString::from_vec(network::octal_unescape(field)));
    Some(Mount {
        device: String::from_utf8_lossy(fields.get(2)?).into_owned(),
        point: path(fields.get(4)?),
        kind: String::from_utf8_lossy(fields.get(split + 1)?).into_owned(),
        source: path(fields.get(split + 2)?),
    })
}

fn mount_of(table: &[u8], path: &Path) -> Option<Mount> {
    let mut best: Option<Mount> = None;
    for mount in table.split(|byte| *byte == b'\n').filter_map(mount) {
        let depth = mount.point.components().count();
        let deeper = best
            .as_ref()
            .is_none_or(|known| depth >= known.point.components().count());
        if deeper && path.starts_with(&mount.point) {
            best = Some(mount);
        }
    }
    best
}

fn device_of(mount: &Mount) -> String {
    if !mount.device.starts_with("0:") || !mount.source.starts_with("/dev") {
        return mount.device.clone();
    }
    match fs::metadata(&mount.source) {
        Ok(found) if found.rdev() != 0 => {
            let device = found.rdev();
            format!(
                "{}:{}",
                rustix::fs::major(device),
                rustix::fs::minor(device)
            )
        }
        _ => mount.device.clone(),
    }
}

fn place(table: &[u8], sys: &Path, path: &Path) -> Option<Place> {
    let real = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mount = mount_of(table, &real)?;
    let device = device_of(&mount);
    let mut place = Place {
        file_system: mount.kind,
        remote: network::is_remote(&real),
        usage: devices::usage(&real).ok(),
        ..Place::default()
    };
    let block = sys.join("dev/block").join(&device);
    if let Ok(block) = block.canonicalize() {
        add_disks(&block, &mut place, DEPTH);
        place.disks.sort();
        place.disks.dedup();
    }
    place.id = device;
    Some(place)
}

fn is_on(path: &Path, file: &str) -> bool {
    fs::read_to_string(path.join(file)).is_ok_and(|text| text.trim() == "1")
}

fn add_disks(block: &Path, place: &mut Place, depth: usize) {
    let below: Vec<PathBuf> = fs::read_dir(block.join("slaves"))
        .into_iter()
        .flatten()
        .filter_map(|item| item.ok()?.path().canonicalize().ok())
        .collect();
    if !below.is_empty() && depth > 0 {
        for block in below {
            add_disks(&block, place, depth - 1);
        }
        return;
    }
    let disk = match block.parent() {
        Some(disk) if block.join("partition").exists() => disk,
        _ => block,
    };
    let Some(name) = disk.file_name() else {
        return;
    };
    place.disks.push(name.to_string_lossy().into_owned());
    place.rotational |= is_on(disk, "queue/rotational");
    let by_usb = disk
        .components()
        .any(|part| part.as_os_str().to_string_lossy().starts_with("usb"));
    let is_card =
        fs::read_to_string(disk.join("device/type")).is_ok_and(|kind| kind.trim() == "SD");
    place.removable |= by_usb || is_card || is_on(disk, "removable");
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use tempfile::{TempDir, tempdir};

    struct Sys(TempDir);

    impl Sys {
        fn new() -> Self {
            let root = tempdir().unwrap();
            fs::create_dir_all(root.path().join("dev/block")).unwrap();
            Self(root)
        }

        fn path(&self) -> &Path {
            self.0.path()
        }

        fn block(&self, number: &str, path: &str, files: &[(&str, &str)]) -> &Self {
            let folder = self.path().join("devices").join(path);
            fs::create_dir_all(&folder).unwrap();
            for (name, text) in files {
                let file = folder.join(name);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, text).unwrap();
            }
            symlink(&folder, self.path().join("dev/block").join(number)).unwrap();
            self
        }

        fn below(&self, upper: &str, lower: &str) -> &Self {
            let slaves = self.path().join("devices").join(upper).join("slaves");
            fs::create_dir_all(&slaves).unwrap();
            let lower = self.path().join("devices").join(lower);
            symlink(&lower, slaves.join(lower.file_name().unwrap())).unwrap();
            self
        }

        fn find(&self, device: &str) -> Place {
            let table = format!("1 0 {device} / / rw - ext4 /dev/none rw\n");
            place(table.as_bytes(), self.path(), Path::new("/")).unwrap()
        }
    }

    #[test]
    fn a_partition_belongs_to_its_disk() {
        let sys = Sys::new();
        sys.block(
            "8:0",
            "ata1/block/sda",
            &[("queue/rotational", "1\n"), ("removable", "0\n")],
        )
        .block("8:1", "ata1/block/sda/sda1", &[("partition", "1\n")])
        .block("8:2", "ata1/block/sda/sda2", &[("partition", "2\n")]);
        let (one, two) = (sys.find("8:1"), sys.find("8:2"));
        assert_eq!(one.disks, ["sda"]);
        assert!(one.rotational && !one.removable && !one.is_slow());
        assert!(!one.is_same(&two) && one.shares_disk(&two));
    }

    #[test]
    fn subvolumes_belong_to_one_file_system() {
        let sys = Sys::new();
        let find = |device: &str, source: &str| {
            let table = format!("1 0 {device} / / rw - btrfs {source} rw\n");
            place(table.as_bytes(), sys.path(), Path::new("/")).unwrap()
        };
        let (one, two) = (find("0:41", "/dev/null"), find("0:42", "/dev/null"));
        assert_eq!(one.id, "1:3");
        assert!(one.is_same(&two) && one.clones_from(&two));
        assert!(!one.is_same(&find("0:41", "/dev/zero")));
        assert_eq!(find("0:41", "nothing").id, "0:41");
    }

    #[test]
    fn sticks_cards_and_drives_on_usb_are_removable() {
        let sys = Sys::new();
        sys.block("8:0", "pci/usb3/3-1/block/sda", &[("removable", "0\n")])
            .block("8:16", "pci/ata/block/sdb", &[("removable", "1\n")])
            .block("179:0", "mmc0/block/mmcblk0", &[("device/type", "SD\n")])
            .block("179:8", "mmc1/block/mmcblk1", &[("device/type", "MMC\n")]);
        let removable = ["8:0", "8:16", "179:0", "179:8"].map(|device| sys.find(device).removable);
        assert_eq!(removable, [true, true, true, false]);
    }

    #[test]
    fn encrypted_and_joined_disks_are_followed_down() {
        let sys = Sys::new();
        sys.block("8:0", "ata1/block/sda", &[("queue/rotational", "1")])
            .block("8:1", "ata1/block/sda/sda1", &[("partition", "1")])
            .block("8:16", "ata2/block/sdb", &[("queue/rotational", "0")])
            .block("9:0", "virtual/block/md0", &[])
            .block("253:0", "virtual/block/dm-0", &[])
            .below("virtual/block/md0", "ata1/block/sda/sda1")
            .below("virtual/block/md0", "ata2/block/sdb")
            .below("virtual/block/dm-0", "virtual/block/md0");
        let place = sys.find("253:0");
        assert_eq!(place.disks, ["sda", "sdb"]);
        assert!(place.rotational);
        assert!(place.shares_disk(&sys.find("8:16")));
    }

    #[test]
    fn the_deepest_and_newest_mount_counts() {
        let table = b"1 0 8:1 / / rw - ext4 /dev/a rw
2 1 8:2 / /mnt/My\\040Disk rw shared:1 - vfat /dev/b rw
3 1 8:3 / /mnt/My\\040Disk rw - exfat /dev/c rw
broken
4 1 0:44 / /mnt/My rw - tmpfs tmpfs rw
";
        let kind = |path: &str| mount_of(table, Path::new(path)).unwrap().kind;
        assert_eq!(kind("/home"), "ext4");
        assert_eq!(kind("/mnt/My Disk/a"), "exfat");
        assert_eq!(kind("/mnt/My/a"), "tmpfs");
        assert_eq!(kind("/mnt/Myself"), "ext4");
    }

    #[test]
    fn places_without_a_disk_are_told_apart_by_their_number() {
        let place = |id: &str| Place {
            id: id.into(),
            file_system: "nfs4".into(),
            ..Place::default()
        };
        assert!(place("0:50").shares_disk(&place("0:50")));
        assert!(!place("0:50").shares_disk(&place("0:51")));
    }

    #[test]
    fn file_systems_know_their_limits() {
        let place = |kind: &str| Place {
            file_system: kind.into(),
            ..Place::default()
        };
        assert_eq!(place("vfat").largest_file(), Some(4_294_967_295));
        assert_eq!(place("exfat").largest_file(), None);
        assert_eq!(place("exfat").names(), Names::Windows);
        assert_eq!(place("ntfs3").names(), Names::WindowsOnly);
        assert_eq!(place("ext4").names(), Names::Free);
        assert!(place("btrfs").clones_from(&place("btrfs")));
        assert!(!place("ext4").clones_from(&place("ext4")));
    }

    #[test]
    fn a_file_system_that_reports_no_size_has_no_known_room() {
        let mut place = Place {
            usage: Some(Usage::default()),
            ..Place::default()
        };
        assert_eq!(place.room(), None);
        place.usage = Some(Usage {
            total: 10,
            free: 5,
            available: 4,
        });
        assert_eq!(place.room(), Some(4));
    }

    #[test]
    fn the_real_system_is_read() {
        let folder = tempdir().unwrap();
        let place = Drives::system().place(folder.path()).unwrap();
        assert!(!place.file_system.is_empty());
        assert!(place.room().is_some());
        assert_eq!(Drives::none().place(folder.path()), None);
    }
}
