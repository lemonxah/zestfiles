mod image;

pub use image::{is_attached_image, is_image, mount_image};

use crate::{Control, Error, IoContext, Result, network, process};
use process::Output;
use serde_json::Value;
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceKind {
    Internal,
    Removable,
    Optical,
    Encrypted,
    Phone,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub node: PathBuf,
    pub parent: Option<PathBuf>,
    pub label: String,
    pub file_system: String,
    pub size: u64,
    pub mount: Option<PathBuf>,
    pub kind: DeviceKind,
    pub ejectable: bool,
    pub locked: bool,
    pub system: bool,
    pub uuid: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub total: u64,
    pub free: u64,
    pub available: u64,
}

impl Usage {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }

    pub fn fraction(&self) -> f32 {
        if self.total == 0 {
            0.0
        } else {
            (self.used() as f64 / self.total as f64) as f32
        }
    }
}

const COLUMNS: &str = "NAME,PATH,PKNAME,LABEL,PARTLABEL,PARTTYPE,UUID,FSTYPE,SIZE,MOUNTPOINTS,RM,HOTPLUG,TYPE,TRAN,MODEL,VENDOR,RO";

const HIDDEN_PARTITION_TYPES: [&str; 13] = [
    "c12a7328-f81f-11d2-ba4b-00a0c93ec93b",
    "21686148-6449-6e6f-744e-656564454649",
    "bc13c2ff-59e6-4262-a352-b275fd6f7172",
    "e3c9e316-0b5c-4db8-817d-f92df00215ae",
    "de94bba4-06d1-4d40-a16a-bfd50179d6ac",
    "024dee41-33e7-11d3-9d69-0008c781f39f",
    "5265636f-7665-11aa-aa11-00306543ecac",
    "0xef",
    "0xee",
    "0x27",
    "0x12",
    "0x82",
    "0xab",
];

const HIDDEN_PARTITION_LABELS: [&str; 11] = [
    "efi",
    "esp",
    "efi system partition",
    "efi system",
    "efi partition",
    "bios boot partition",
    "bios boot",
    "bios_grub",
    "grub",
    "microsoft reserved partition",
    "windows re tools",
];

const PLAIN_PARTITION_LABELS: [&str; 14] = [
    "basic data partition",
    "microsoft basic data",
    "linux filesystem",
    "linux filesystem data",
    "linux",
    "linux lvm",
    "linux raid",
    "linux reserved",
    "primary",
    "logical",
    "extended",
    "partition",
    "untitled",
    "untitled partition",
];

const SYSTEM_FOLDERS: [&str; 13] = [
    "/boot", "/efi", "/esp", "/nix", "/gnu", "/var", "/usr", "/etc", "/opt", "/root", "/tmp",
    "/snap", "/sysroot",
];

#[derive(Clone, Debug, Default)]
struct Node {
    path: PathBuf,
    label: String,
    partition_label: String,
    partition_type: String,
    uuid: String,
    file_system: String,
    size: u64,
    mounts: Vec<PathBuf>,
    removable: bool,
    kind: String,
    transport: String,
    model: String,
    vendor: String,
    children: Vec<Node>,
}

fn text(value: &Value, key: &str) -> String {
    match value.get(key) {
        Some(Value::String(text)) => text.trim().to_string(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    }
}

fn flag(value: &Value, key: &str) -> bool {
    match value.get(key) {
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_u64() == Some(1),
        Some(Value::String(text)) => matches!(text.trim(), "1" | "true"),
        _ => false,
    }
}

fn node(value: &Value) -> Option<Node> {
    let name = text(value, "name");
    let path = match text(value, "path") {
        path if !path.is_empty() => PathBuf::from(path),
        _ if name.is_empty() => return None,
        _ => Path::new("/dev").join(&name),
    };
    let mounts = match value.get("mountpoints").or_else(|| value.get("mountpoint")) {
        Some(Value::Array(mounts)) => mounts
            .iter()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .collect(),
        Some(Value::String(mount)) => vec![PathBuf::from(mount)],
        _ => Vec::new(),
    };
    Some(Node {
        path,
        label: text(value, "label"),
        partition_label: text(value, "partlabel"),
        partition_type: text(value, "parttype").to_ascii_lowercase(),
        uuid: text(value, "uuid"),
        file_system: text(value, "fstype"),
        size: text(value, "size").parse().unwrap_or(0),
        mounts,
        removable: flag(value, "rm") || flag(value, "hotplug"),
        kind: text(value, "type"),
        transport: text(value, "tran"),
        model: text(value, "model"),
        vendor: text(value, "vendor"),
        children: nodes(value.get("children")),
    })
}

fn nodes(value: Option<&Value>) -> Vec<Node> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(node)
        .collect()
}

fn tree(json: &str) -> Result<Vec<Node>> {
    let value: Value = serde_json::from_str(json)
        .map_err(|_| Error::Invalid("The list of drives could not be read".into()))?;
    Ok(nodes(value.get("blockdevices")))
}

impl Node {
    fn encrypted(&self) -> bool {
        self.file_system.starts_with("crypto_") || self.file_system == "BitLocker"
    }

    fn holds_files(&self) -> bool {
        !self.file_system.is_empty()
            && !self.encrypted()
            && !self.file_system.ends_with("_member")
            && !matches!(
                self.file_system.as_str(),
                "swap"
                    | "swsuspend"
                    | "squashfs"
                    | "erofs"
                    | "bcache"
                    | "bluestore"
                    | "ceph_bluestore"
                    | "drbd"
                    | "jbd"
                    | "LVM1_member"
                    | "mpath_member"
                    | "stratis"
                    | "vdo"
                    | "DM_verity_hash"
                    | "DM_integrity"
            )
    }

    fn is_zram(&self) -> bool {
        self.path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("zram"))
    }

    fn is_boot_partition(&self) -> bool {
        HIDDEN_PARTITION_TYPES.contains(&self.partition_type.as_str())
            || HIDDEN_PARTITION_LABELS.contains(&self.partition_label.to_lowercase().as_str())
            || (self.file_system == "vfat"
                && self.kind == "part"
                && matches!(self.label.as_str(), "EFI" | "ESP"))
    }

    fn mount(&self) -> Option<&PathBuf> {
        self.mounts
            .iter()
            .filter(|mount| mount.is_absolute())
            .min_by_key(|mount| {
                (
                    **mount != Path::new("/"),
                    is_system_mount(mount),
                    mount.components().count(),
                )
            })
    }

    fn holds_system(&self) -> bool {
        self.mounts.iter().any(|mount| is_system_mount(mount))
            || self.children.iter().any(Node::holds_system)
    }

    fn contains(&self, path: &Path) -> bool {
        self.path == path || self.children.iter().any(|child| child.contains(path))
    }
}

fn is_system_mount(mount: &Path) -> bool {
    mount == Path::new("/")
        || SYSTEM_FOLDERS
            .iter()
            .any(|folder| mount.starts_with(folder))
}

#[derive(Clone, Debug)]
struct Disk {
    path: PathBuf,
    kind: DeviceKind,
    ejectable: bool,
    model: String,
}

impl Disk {
    fn new(node: &Node) -> Self {
        let looped = node.kind == "loop";
        let optical = node.kind == "rom";
        let removable =
            (node.removable || looped || node.transport == "usb") && !node.holds_system();
        Self {
            path: node.path.clone(),
            kind: if optical {
                DeviceKind::Optical
            } else if removable {
                DeviceKind::Removable
            } else {
                DeviceKind::Internal
            },
            ejectable: optical || removable,
            model: model_name(&node.vendor, &node.model),
        }
    }

    fn rank(&self) -> u8 {
        match self.kind {
            DeviceKind::Internal | DeviceKind::Encrypted => 0,
            DeviceKind::Removable | DeviceKind::Phone => 1,
            DeviceKind::Optical => 2,
        }
    }
}

fn model_name(vendor: &str, model: &str) -> String {
    let model = model.replace('_', " ");
    let model = model.trim();
    let vendor = vendor.replace('_', " ");
    let vendor = vendor.trim();
    let generic = ["", "ata", "generic", "usb", "generic-", "general"]
        .contains(&vendor.to_lowercase().as_str());
    if model.is_empty() {
        if generic {
            String::new()
        } else {
            vendor.to_string()
        }
    } else if generic || model.to_lowercase().starts_with(&vendor.to_lowercase()) {
        model.to_string()
    } else {
        format!("{vendor} {model}")
    }
}

fn size_text(size: u64) -> String {
    const UNITS: [&str; 7] = ["bytes", "kB", "MB", "GB", "TB", "PB", "EB"];
    let mut amount = size as f64;
    let mut unit = 0;
    while amount >= 999.5 && unit + 1 < UNITS.len() {
        amount /= 1000.0;
        unit += 1;
    }
    let tenths = (amount * 10.0).round() / 10.0;
    if unit == 0 || tenths >= 10.0 || tenths.fract() == 0.0 {
        format!("{} {}", amount.round(), UNITS[unit])
    } else {
        format!("{tenths:.1} {}", UNITS[unit])
    }
}

fn own_label(node: &Node) -> Option<String> {
    if !node.label.is_empty() {
        return Some(node.label.clone());
    }
    let name = node.partition_label.as_str();
    let lower = name.to_lowercase();
    (!name.is_empty()
        && !PLAIN_PARTITION_LABELS.contains(&lower.as_str())
        && !HIDDEN_PARTITION_LABELS.contains(&lower.as_str()))
    .then(|| name.to_string())
}

fn volume_label(node: &Node, disk: &Disk, inherited: Option<&str>) -> String {
    if let Some(label) = own_label(node).or_else(|| inherited.map(str::to_string)) {
        return label;
    }
    let size = size_text(node.size);
    if node.encrypted() {
        return format!("{size} encrypted volume");
    }
    match disk.kind {
        DeviceKind::Optical => "Disc".into(),
        DeviceKind::Removable if !disk.model.is_empty() => disk.model.clone(),
        _ => format!("{size} volume"),
    }
}

struct Volume {
    device: Device,
    rank: u8,
    pool: Option<String>,
}

#[derive(Default)]
struct Walk {
    volumes: Vec<Volume>,
    seen: HashSet<PathBuf>,
}

impl Walk {
    fn visit(&mut self, node: &Node, disk: &Disk, inherited: Option<&str>) {
        if node.is_zram() || !self.seen.insert(node.path.clone()) {
            return;
        }
        let label = own_label(node);
        let passed = if node.encrypted() || node.kind == "crypt" {
            label.as_deref().or(inherited)
        } else {
            None
        };
        let before = self.volumes.len();
        for child in &node.children {
            self.visit(child, disk, passed);
        }
        let partitioned = self.volumes.len() > before;
        if node.encrypted() && self.volumes.len() == before + 1 {
            self.volumes[before].device.uuid.clone_from(&node.uuid);
        }
        let locked = node.encrypted() && node.children.is_empty();
        if !locked && !node.holds_files() {
            return;
        }
        let mount = node.mount().cloned();
        if mount.is_none() && (partitioned || !node.mounts.is_empty() || node.is_boot_partition()) {
            return;
        }
        let pool = matches!(node.file_system.as_str(), "btrfs" | "bcachefs")
            .then(|| node.uuid.clone())
            .filter(|uuid| !uuid.is_empty());
        if let Some(pool) = &pool
            && let Some(first) = self
                .volumes
                .iter_mut()
                .find(|volume| volume.pool.as_ref() == Some(pool))
        {
            first.device.size = first.device.size.saturating_add(node.size);
            if first.device.mount.is_none() && mount.is_some() {
                first.device.system = mount.as_deref().is_some_and(is_system_mount);
                first.device.mount = mount;
                first.device.node = node.path.clone();
                first.device.parent = (disk.path != node.path).then(|| disk.path.clone());
            }
            return;
        }
        let system = mount.as_deref().is_some_and(is_system_mount);
        self.volumes.insert(
            before,
            Volume {
                rank: disk.rank(),
                pool,
                device: Device {
                    node: node.path.clone(),
                    parent: (disk.path != node.path).then(|| disk.path.clone()),
                    label: volume_label(node, disk, inherited),
                    file_system: node.file_system.clone(),
                    size: node.size,
                    mount,
                    kind: if locked {
                        DeviceKind::Encrypted
                    } else {
                        disk.kind
                    },
                    ejectable: disk.ejectable,
                    locked,
                    system,
                    uuid: node.uuid.clone(),
                },
            },
        );
    }
}

fn lsblk(control: &Control) -> Result<String> {
    let output = process::run(
        Command::new("lsblk")
            .args(["-J", "-b", "-o", COLUMNS])
            .env("LC_ALL", "C.UTF-8"),
        control,
    )?;
    Ok(output.stdout_text())
}

pub fn list(control: &Control) -> Result<Vec<Device>> {
    let mut devices = parse_lsblk(&lsblk(control)?)?;
    let optical = devices
        .iter()
        .position(|device| device.kind == DeviceKind::Optical)
        .unwrap_or(devices.len());
    let phones = match phones(control) {
        Err(Error::Cancelled) => return Err(Error::Cancelled),
        found => found.unwrap_or_default(),
    };
    devices.splice(optical..optical, phones);
    Ok(devices)
}

pub fn parse_lsblk(json: &str) -> Result<Vec<Device>> {
    let mut walk = Walk::default();
    for node in tree(json)? {
        let disk = Disk::new(&node);
        walk.visit(&node, &disk, None);
    }
    walk.volumes.sort_by_key(|volume| volume.rank);
    Ok(walk
        .volumes
        .into_iter()
        .map(|volume| volume.device)
        .collect())
}

const PHONE_MONITORS: [&str; 3] = [
    "gvfs-mtp-volume-monitor",
    "gvfs-gphoto2-volume-monitor",
    "gvfs-afc-volume-monitor",
];

fn phones(control: &Control) -> Result<Vec<Device>> {
    let supported = ["/usr/lib", "/usr/libexec"].iter().any(|folder| {
        PHONE_MONITORS
            .iter()
            .any(|program| Path::new(folder).join(program).is_file())
    });
    if !supported {
        return Ok(Vec::new());
    }
    let mut devices = parse_phones(&network::volume_listing(control)?);
    for device in &mut devices {
        device.mount = network::mounted_folder(&device.node.to_string_lossy());
    }
    Ok(devices)
}

fn parse_phones(listing: &str) -> Vec<Device> {
    let mut devices: Vec<Device> = Vec::new();
    let mut label = "";
    for line in listing.lines().map(str::trim) {
        if let Some((_, name)) = line
            .strip_prefix("Volume(")
            .and_then(|rest| rest.split_once("): "))
        {
            label = name;
            continue;
        }
        let Some(uri) = line.strip_prefix("activation_root=") else {
            continue;
        };
        let Some((scheme @ ("mtp" | "gphoto2" | "afc"), _)) = uri.split_once("://") else {
            continue;
        };
        let label = if label.is_empty() { "Phone" } else { label };
        if devices.iter().any(|device| {
            device.node == Path::new(uri) || (device.label == label && device.file_system != scheme)
        }) {
            continue;
        }
        devices.push(Device {
            node: PathBuf::from(uri),
            parent: None,
            label: label.to_string(),
            file_system: scheme.to_string(),
            size: 0,
            mount: None,
            kind: DeviceKind::Phone,
            ejectable: true,
            locked: false,
            system: false,
            uuid: String::new(),
        });
    }
    devices
}

pub fn usage(path: &Path) -> Result<Usage> {
    let stat = rustix::fs::statvfs(path).at(path)?;
    let unit = if stat.f_frsize > 0 {
        stat.f_frsize
    } else {
        stat.f_bsize
    };
    Ok(Usage {
        total: stat.f_blocks.saturating_mul(unit),
        free: stat.f_bfree.saturating_mul(unit),
        available: stat.f_bavail.saturating_mul(unit),
    })
}

fn programs_using(path: &Path) -> Vec<String> {
    let mut names = BTreeSet::new();
    for process in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let folder = process.path();
        let numeric = process
            .file_name()
            .to_str()
            .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()));
        if !numeric {
            continue;
        }
        let inside =
            |link: PathBuf| fs::read_link(link).is_ok_and(|target| target.starts_with(path));
        let busy = ["cwd", "root", "exe"]
            .iter()
            .any(|name| inside(folder.join(name)))
            || fs::read_dir(folder.join("fd"))
                .into_iter()
                .flatten()
                .flatten()
                .any(|link| inside(link.path()));
        if busy && let Ok(name) = fs::read(folder.join("comm")) {
            names.insert(String::from_utf8_lossy(&name).trim().to_string());
        }
    }
    names.retain(|name| !name.is_empty());
    names.into_iter().collect()
}

pub(crate) fn busy(label: &str, path: &Path) -> Error {
    Error::Invalid(busy_text(label, &programs_using(path)))
}

fn busy_text(label: &str, programs: &[String]) -> String {
    match programs {
        [] => format!("{label} is in use"),
        [one] => format!("{label} is in use by {one}"),
        [first, second] => format!("{label} is in use by {first} and {second}"),
        [first, second, third] => format!("{label} is in use by {first}, {second} and {third}"),
        [first, second, third, rest @ ..] => format!(
            "{label} is in use by {first}, {second}, {third} and {} more",
            rest.len()
        ),
    }
}

fn udisks(verb: &str, node: &Path, key: Option<&[u8]>, control: &Control) -> Result<Output> {
    let program = process::find_program("udisksctl")
        .ok_or_else(|| Error::MissingProgram("udisksctl".into()))?;
    let mut command = udisksctl(&program);
    command.arg(verb).arg("-b").arg(node);
    if key.is_some() {
        command.args(["--key-file", "/dev/stdin"]);
    }
    process::capture(&mut command, key, control)
}

fn udisksctl(program: &Path) -> Command {
    let terminal = File::open("/dev/tty").is_ok();
    let mut command = match process::find_program("setsid") {
        Some(setsid) if terminal => {
            let mut command = Command::new(setsid);
            command.arg("--wait").arg(program);
            command
        }
        _ => Command::new(program),
    };
    command.env("LC_ALL", "C.UTF-8").env_remove("LANGUAGE");
    command
}

fn udisks_message(stderr: &str) -> String {
    let line = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.contains("authentication agent"))
        .find(|line| line.starts_with("Error"))
        .or_else(|| stderr.lines().map(str::trim).find(|line| !line.is_empty()))
        .unwrap_or_default();
    let mut message = match line.split_once("GDBus.Error:") {
        Some((_, rest)) => rest.split_once(": ").map_or(rest, |(_, message)| message),
        None => line,
    };
    while message.starts_with("Error ")
        && let Some((_, rest)) = message.split_once(": ")
    {
        message = rest;
    }
    message.trim().trim_end_matches('.').to_string()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Mount,
    Unmount,
    Unlock,
    Lock,
    PowerOff,
}

impl Action {
    fn verb(self) -> &'static str {
        match self {
            Self::Mount => "mount",
            Self::Unmount => "unmount",
            Self::Unlock => "unlock",
            Self::Lock => "lock",
            Self::PowerOff => "power-off",
        }
    }

    fn done(self) -> &'static str {
        match self {
            Self::Mount => "mounted",
            Self::Unmount => "unmounted",
            Self::Unlock => "unlocked",
            Self::Lock => "locked",
            Self::PowerOff => "powered off",
        }
    }
}

fn failure(action: Action, label: &str, file_system: &str, stderr: &str) -> Error {
    let has = |text: &str| stderr.contains(text);
    if has("NotAuthorizedDismissed") || has("authentication dialog was dismissed") {
        return Error::Cancelled;
    }
    if action == Action::Unlock
        && [
            "Incorrect passphrase",
            "No key available with this passphrase",
            "Failed to activate device: Operation not permitted",
        ]
        .iter()
        .any(|text| has(text))
    {
        return Error::WrongPassword;
    }
    let done = action.done();
    Error::Invalid(if has("NotAuthorized") || has("Not authorized") {
        format!("You are not allowed to change {label}. It was not {done}")
    } else if has("DeviceBusy") || has("target is busy") || has(" in use") || has("resource busy") {
        format!("{label} is in use")
    } else if has("connecting to the udisks daemon") {
        "The udisks2 service is not running".into()
    } else if has("Error looking up object") || has("Error looking up drive") {
        format!("{label} is no longer connected")
    } else if has("is not a mountable filesystem") {
        format!("{label} has no file system that can be mounted")
    } else if has("unknown filesystem type") {
        format!("The file system {file_system} is not supported by this computer")
    } else if has("wrong fs type") && file_system.starts_with("ntfs") {
        format!(
            "{label} could not be mounted. It may be damaged, or Windows was not shut down completely"
        )
    } else if has("wrong fs type") {
        format!("{label} could not be mounted. The file system may be damaged or not supported")
    } else {
        match udisks_message(stderr) {
            message if message.is_empty() => format!("{label} could not be {done}"),
            message => format!("{label} could not be {done}: {message}"),
        }
    })
}

fn mounted_at(stdout: &[u8], exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let line = stdout.strip_prefix(b"Mounted ")?;
    let split = line.windows(4).position(|part| part == b" at ")?;
    let bytes = &line[split + 4..];
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    if bytes.is_empty() {
        return None;
    }
    let path = |bytes: &[u8]| PathBuf::from(OsString::from_vec(bytes.to_vec()));
    let full = path(bytes);
    if let Some(short) = bytes.strip_suffix(b".") {
        let short = path(short);
        if !exists(&full) && exists(&short) {
            return Some(short);
        }
    }
    Some(full)
}

fn already_mounted_at(stderr: &str) -> Option<PathBuf> {
    let (_, rest) = stderr.split_once("is already mounted at `")?;
    let end = rest.find("', `").or_else(|| rest.rfind('\''))?;
    (end > 0).then(|| PathBuf::from(&rest[..end]))
}

fn unlocked_as(text: &str) -> Option<PathBuf> {
    let (_, rest) = text
        .split_once("Unlocked ")
        .and_then(|(_, rest)| rest.split_once(" as "))
        .or_else(|| text.split_once("is already unlocked as "))?;
    let node = rest.lines().next()?.trim().trim_end_matches('.');
    (!node.is_empty()).then(|| PathBuf::from(node))
}

fn mount_node(node: &Path, label: &str, file_system: &str, control: &Control) -> Result<PathBuf> {
    let output = udisks(Action::Mount.verb(), node, None, control)?;
    let errors = output.stderr_text();
    if output.success {
        return mounted_at(&output.stdout, |path| path.exists()).ok_or_else(|| {
            Error::Invalid(format!("{label} was mounted, but its folder is not known"))
        });
    }
    already_mounted_at(&errors).ok_or_else(|| failure(Action::Mount, label, file_system, &errors))
}

pub fn mount(device: &Device, control: &Control) -> Result<PathBuf> {
    if device.kind == DeviceKind::Phone {
        return network::connect(&device.node.to_string_lossy(), None, control);
    }
    if device.locked {
        return Err(Error::PasswordNeeded);
    }
    mount_node(&device.node, &device.label, &device.file_system, control)
}

fn unmount_node(node: &Path, label: &str, mount: Option<&Path>, control: &Control) -> Result<()> {
    let output = udisks(Action::Unmount.verb(), node, None, control)?;
    let errors = output.stderr_text();
    if output.success || errors.contains("Error.NotMounted") || errors.contains("is not mounted") {
        return Ok(());
    }
    if let Some(mount) = mount
        && (errors.contains("DeviceBusy") || errors.contains("target is busy"))
    {
        return Err(busy(label, mount));
    }
    Err(failure(Action::Unmount, label, "", &errors))
}

pub fn unmount(device: &Device, control: &Control) -> Result<()> {
    if device.kind == DeviceKind::Phone {
        return network::disconnect_uri(
            &device.node.to_string_lossy(),
            &device.label,
            device.mount.as_deref(),
            control,
        );
    }
    unmount_node(
        &device.node,
        &device.label,
        device.mount.as_deref(),
        control,
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Unmount(PathBuf, PathBuf),
    Lock(PathBuf),
    RemoveLoop(PathBuf),
    OpenTray(PathBuf),
    PowerOff(PathBuf),
}

fn release(node: &Node, steps: &mut Vec<Step>) {
    for child in &node.children {
        release(child, steps);
    }
    for mount in node.mounts.iter().filter(|mount| mount.is_absolute()) {
        let step = Step::Unmount(node.path.clone(), mount.clone());
        if !steps.contains(&step) {
            steps.push(step);
        }
    }
    if node.encrypted() && !node.children.is_empty() {
        steps.push(Step::Lock(node.path.clone()));
    }
}

fn eject_steps(json: &str, device: &Path) -> Result<Vec<Step>> {
    let mut steps = Vec::new();
    let Some(disk) = tree(json)?.into_iter().find(|disk| disk.contains(device)) else {
        return Ok(steps);
    };
    if disk.holds_system() {
        return Err(Error::Invalid(
            "The drive holds the running system and cannot be ejected".into(),
        ));
    }
    release(&disk, &mut steps);
    steps.push(match disk.kind.as_str() {
        "rom" => Step::OpenTray(disk.path),
        "loop" => Step::RemoveLoop(disk.path),
        _ => Step::PowerOff(disk.path),
    });
    Ok(steps)
}

fn lock_steps(json: &str, device: &Path) -> Result<Vec<Step>> {
    fn find(node: &Node, device: &Path) -> Option<Vec<Step>> {
        if node.encrypted() && !node.children.is_empty() && node.contains(device) {
            let mut steps = Vec::new();
            release(node, &mut steps);
            return Some(steps);
        }
        node.children.iter().find_map(|child| find(child, device))
    }
    Ok(tree(json)?
        .iter()
        .find_map(|disk| find(disk, device))
        .unwrap_or_default())
}

fn finished(step: &Step, stderr: &str) -> bool {
    match step {
        Step::Unmount(..) => stderr.contains("NotMounted") || stderr.contains("is not mounted"),
        Step::Lock(_) => stderr.contains("is not unlocked"),
        Step::RemoveLoop(_) => {
            stderr.contains("Error looking up object") || stderr.contains("is not a loop device")
        }
        Step::PowerOff(_) => {
            stderr.contains("No usb device")
                || stderr.contains("NotSupported")
                || stderr.contains("Error looking up")
        }
        Step::OpenTray(_) => false,
    }
}

fn take_step(step: &Step, label: &str, control: &Control) -> Result<()> {
    let (action, node) = match step {
        Step::Unmount(node, mount) => return unmount_node(node, label, Some(mount), control),
        Step::OpenTray(node) => {
            let output =
                process::capture(Command::new("eject").arg("--").arg(node), None, control)?;
            return if output.success {
                Ok(())
            } else {
                Err(Error::Invalid(format!("{label} could not be ejected")))
            };
        }
        Step::RemoveLoop(node) => {
            let output = udisks("loop-delete", node, None, control)?;
            let errors = output.stderr_text();
            return if output.success || finished(step, &errors) {
                Ok(())
            } else {
                Err(failure(Action::Unmount, label, "", &errors))
            };
        }
        Step::Lock(node) => (Action::Lock, node),
        Step::PowerOff(node) => (Action::PowerOff, node),
    };
    let output = udisks(action.verb(), node, None, control)?;
    let errors = output.stderr_text();
    if output.success || finished(step, &errors) {
        Ok(())
    } else {
        Err(failure(action, label, "", &errors))
    }
}

pub fn eject(device: &Device, control: &Control) -> Result<()> {
    if device.kind == DeviceKind::Phone {
        return unmount(device, control);
    }
    for step in eject_steps(&lsblk(control)?, &device.node)? {
        take_step(&step, &device.label, control)?;
    }
    Ok(())
}

pub fn lock(device: &Device, control: &Control) -> Result<()> {
    for step in lock_steps(&lsblk(control)?, &device.node)? {
        take_step(&step, &device.label, control)?;
    }
    Ok(())
}

pub fn unlock_only(device: &Device, passphrase: &str, control: &Control) -> Result<PathBuf> {
    if passphrase.is_empty() {
        return Err(Error::PasswordNeeded);
    }
    let output = udisks(
        Action::Unlock.verb(),
        &device.node,
        Some(passphrase.as_bytes()),
        control,
    )?;
    let errors = output.stderr_text();
    let text = if output.success {
        output.stdout_text()
    } else {
        errors.clone()
    };
    match unlocked_as(&text) {
        Some(node) => Ok(node),
        None if output.success => Err(Error::Invalid(format!(
            "{} was unlocked, but its contents were not found",
            device.label
        ))),
        None => Err(failure(Action::Unlock, &device.label, "", &errors)),
    }
}

pub fn unlock(device: &Device, passphrase: &str, control: &Control) -> Result<PathBuf> {
    let node = unlock_only(device, passphrase, control)?;
    mount_node(&node, &device.label, "", control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::thread;
    use std::time::Duration;
    use tempfile::tempdir;

    const GB: u64 = 1_000_000_000;

    fn item(name: &str, kind: &str, changes: Value) -> Value {
        let mut item = json!({
            "name": name, "path": format!("/dev/{name}"), "pkname": null, "label": null,
            "partlabel": null, "parttype": null, "uuid": null, "fstype": null, "size": 500 * GB,
            "mountpoints": [], "rm": false, "hotplug": false, "type": kind, "tran": null,
            "model": null, "vendor": null, "ro": false
        });
        for (key, value) in changes.as_object().unwrap() {
            item[key] = value.clone();
        }
        item
    }

    fn listing(disks: Value) -> String {
        json!({ "blockdevices": disks }).to_string()
    }

    fn parse(disks: Value) -> Vec<Device> {
        parse_lsblk(&listing(disks)).unwrap()
    }

    fn labels(devices: &[Device]) -> Vec<&str> {
        devices.iter().map(|device| device.label.as_str()).collect()
    }

    fn usb(children: Value) -> Value {
        item(
            "sdb",
            "disk",
            json!({ "rm": true, "hotplug": true, "tran": "usb", "vendor": "SanDisk ", "model": "Ultra_Fit", "size": 32 * GB, "children": children }),
        )
    }

    #[test]
    fn a_typical_computer() {
        let devices = parse(json!([
            item(
                "sda",
                "disk",
                json!({ "tran": "sata", "vendor": "ATA", "model": "Samsung", "children": [
                    item("sda1", "part", json!({ "label": "Windows", "partlabel": "Basic data partition", "fstype": "ntfs" })),
                ]})
            ),
            item(
                "zram0",
                "disk",
                json!({ "label": "zram0", "fstype": "swap", "mountpoints": ["[SWAP]"] })
            ),
            item("sdc", "disk", json!({})),
            item(
                "nvme0n1",
                "disk",
                json!({ "tran": "nvme", "children": [
                    item("nvme0n1p1", "part", json!({ "partlabel": "EFI", "fstype": "vfat", "mountpoints": ["/boot"], "size": 2 * GB })),
                    item("nvme0n1p2", "part", json!({ "label": "root", "fstype": "ext4", "mountpoints": ["/"] })),
                    item("nvme0n1p3", "part", json!({ "fstype": "swap" })),
                    item("nvme0n1p4", "part", json!({ "label": "home", "fstype": "btrfs", "mountpoints": ["/home/me"] })),
                    item("nvme0n1p5", "part", json!({ "fstype": "xfs", "size": 500_107_862_016_u64 })),
                ]})
            ),
        ]));
        assert_eq!(
            labels(&devices),
            ["Windows", "2 GB volume", "root", "home", "500 GB volume"]
        );
        assert_eq!(
            devices[0],
            Device {
                node: "/dev/sda1".into(),
                parent: Some("/dev/sda".into()),
                label: "Windows".into(),
                file_system: "ntfs".into(),
                size: 500 * GB,
                mount: None,
                kind: DeviceKind::Internal,
                ejectable: false,
                locked: false,
                system: false,
                uuid: String::new(),
            }
        );
        let system: Vec<bool> = devices.iter().map(|device| device.system).collect();
        assert_eq!(system, [false, true, true, false, false]);
        assert_eq!(devices[3].mount, Some("/home/me".into()));
    }

    #[test]
    fn removable_drives_are_named_and_ejectable() {
        let devices = parse(json!([usb(json!([
            item(
                "sdb1",
                "part",
                json!({ "fstype": "exfat", "size": 31 * GB })
            ),
            item(
                "sdb2",
                "part",
                json!({ "fstype": "ext4", "label": "Backup", "mountpoints": ["/run/media/me/Backup"] })
            ),
        ]))]));
        assert_eq!(labels(&devices), ["SanDisk Ultra Fit", "Backup"]);
        for device in &devices {
            assert_eq!(device.kind, DeviceKind::Removable);
            assert_eq!(device.parent, Some("/dev/sdb".into()));
            assert!(device.ejectable && !device.system);
        }
        let whole = parse(json!([item(
            "sdb",
            "disk",
            json!({ "tran": "usb", "fstype": "vfat", "label": "STICK" })
        )]));
        assert_eq!(whole[0].kind, DeviceKind::Removable);
        assert_eq!(whole[0].parent, None);
        assert_eq!(whole[0].label, "STICK");
    }

    #[test]
    fn a_removable_drive_with_the_system_is_internal() {
        let devices = parse(json!([usb(json!([
            item(
                "sdb1",
                "part",
                json!({ "fstype": "ext4", "mountpoints": ["/"] })
            ),
            item("sdb2", "part", json!({ "fstype": "ext4", "label": "data" })),
        ]))]));
        assert!(
            devices
                .iter()
                .all(|device| { device.kind == DeviceKind::Internal && !device.ejectable })
        );
    }

    #[test]
    fn drives_are_sorted_by_kind_and_otherwise_keep_their_order() {
        let devices = parse(json!([
            item(
                "sr0",
                "rom",
                json!({ "fstype": "iso9660", "label": "MOVIE", "rm": true })
            ),
            item("sr1", "rom", json!({ "fstype": "udf", "size": 4 * GB })),
            item("sr2", "rom", json!({ "size": 0 })),
            usb(json!([item("sdb1", "part", json!({ "fstype": "vfat" }))])),
            item("sdz", "disk", json!({ "fstype": "ext4", "label": "z" })),
            item("sda", "disk", json!({ "fstype": "ext4", "label": "a" })),
        ]));
        assert_eq!(
            labels(&devices),
            ["z", "a", "SanDisk Ultra Fit", "MOVIE", "Disc"]
        );
        assert_eq!(devices[3].kind, DeviceKind::Optical);
        assert!(devices[3].ejectable);
    }

    #[test]
    fn encrypted_volumes_are_locked_until_opened() {
        let locked = parse(json!([usb(json!([
            item("sdb1", "part", json!({ "fstype": "crypto_LUKS" })),
            item(
                "sdb2",
                "part",
                json!({ "fstype": "crypto_LUKS", "partlabel": "secrets" })
            ),
            item(
                "sdb3",
                "part",
                json!({ "fstype": "BitLocker", "size": 1_500_000_000_000_u64 })
            ),
        ]))]));
        assert_eq!(
            labels(&locked),
            [
                "500 GB encrypted volume",
                "secrets",
                "1.5 TB encrypted volume"
            ]
        );
        for device in &locked {
            assert_eq!(device.kind, DeviceKind::Encrypted);
            assert!(device.locked && device.ejectable);
            assert_eq!(device.mount, None);
        }
        let opened = parse(json!([usb(json!([item(
            "sdb1",
            "part",
            json!({ "fstype": "crypto_LUKS", "partlabel": "secrets", "children": [
                item("luks-1", "crypt", json!({ "path": "/dev/mapper/luks-1", "fstype": "ext4", "mountpoints": ["/run/media/me/x"] }))
            ]})
        )]))]));
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0].node, Path::new("/dev/mapper/luks-1"));
        assert_eq!(opened[0].parent, Some("/dev/sdb".into()));
        assert_eq!(opened[0].label, "secrets");
        assert_eq!(opened[0].file_system, "ext4");
        assert_eq!(opened[0].kind, DeviceKind::Removable);
        assert!(!opened[0].locked);
    }

    #[test]
    fn volumes_inside_lvm_and_raid_are_found_once() {
        let array = item(
            "md0",
            "raid1",
            json!({ "fstype": "ext4", "label": "array" }),
        );
        let devices = parse(json!([
            item(
                "sda",
                "disk",
                json!({ "children": [
                    item("sda1", "part", json!({ "fstype": "crypto_LUKS", "children": [
                        item("crypt", "crypt", json!({ "fstype": "LVM2_member", "children": [
                            item("vg-root", "lvm", json!({ "path": "/dev/mapper/vg-root", "fstype": "xfs", "label": "deep" })),
                            item("vg-swap", "lvm", json!({ "fstype": "swap" })),
                        ]}))
                    ]})),
                    item("sda2", "part", json!({ "fstype": "linux_raid_member", "children": [array.clone()] })),
                ]})
            ),
            item(
                "sdb",
                "disk",
                json!({ "fstype": "linux_raid_member", "children": [array] })
            ),
            item(
                "sdc",
                "disk",
                json!({ "fstype": "zfs_member", "label": "tank" })
            ),
        ]));
        assert_eq!(labels(&devices), ["deep", "array"]);
        assert_eq!(devices[0].parent, Some("/dev/sda".into()));
        assert_eq!(devices[1].parent, Some("/dev/sda".into()));
    }

    #[test]
    fn system_partitions_are_left_out_unless_mounted() {
        let part = |name: &str, changes: Value| item(name, "part", changes);
        let devices = parse(json!([item(
            "sda",
            "disk",
            json!({ "children": [
                part("sda1", json!({ "fstype": "vfat", "parttype": "C12A7328-f81f-11d2-ba4b-00a0c93ec93b" })),
                part("sda2", json!({ "fstype": "vfat", "partlabel": "EFI System Partition" })),
                part("sda3", json!({ "fstype": "vfat", "label": "EFI" })),
                part("sda4", json!({ "fstype": "ntfs", "parttype": "de94bba4-06d1-4d40-a16a-bfd50179d6ac" })),
                part("sda5", json!({ "partlabel": "BIOS boot partition" })),
                part("sda6", json!({ "fstype": "vfat", "parttype": "0xef" })),
                part("sda7", json!({ "fstype": "vfat", "label": "EFI", "mountpoints": ["/run/media/me/EFI"] })),
                part("sda8", json!({ "fstype": "vfat", "partlabel": "ESP", "mountpoints": ["/boot/efi"], "size": 300_000_000 })),
                part("sda9", json!({ "fstype": "ntfs", "parttype": "0x7", "label": "Data" })),
            ]})
        )]));
        assert_eq!(labels(&devices), ["EFI", "300 MB volume", "Data"]);
        assert_eq!(
            devices
                .iter()
                .map(|device| device.system)
                .collect::<Vec<_>>(),
            [false, true, false]
        );
    }

    #[test]
    fn loops_show_images_but_not_packages() {
        let devices = parse(json!([
            item(
                "loop0",
                "loop",
                json!({ "fstype": "squashfs", "mountpoints": ["/snap/core/1"] })
            ),
            item("loop1", "loop", json!({ "fstype": "erofs" })),
            item(
                "loop2",
                "loop",
                json!({ "fstype": "iso9660", "label": "ARCH", "mountpoints": ["/run/media/me/ARCH"] })
            ),
            item("loop3", "loop", json!({ "size": 0 })),
        ]));
        assert_eq!(labels(&devices), ["ARCH"]);
        assert_eq!(devices[0].kind, DeviceKind::Removable);
        assert!(devices[0].ejectable);
    }

    #[test]
    fn a_disk_image_written_to_a_stick_appears_once() {
        let iso = json!({ "fstype": "iso9660", "label": "ARCH_2026", "tran": "usb", "rm": true, "children": [
            item("sdb1", "part", json!({ "fstype": "iso9660", "label": "ARCH_2026" })),
            item("sdb2", "part", json!({ "fstype": "vfat", "label": "ARCHISO_EFI", "parttype": "0xef" })),
        ]});
        let devices = parse(json!([item("sdb", "disk", iso)]));
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].node, Path::new("/dev/sdb1"));
    }

    #[test]
    fn the_most_useful_mount_point_is_chosen() {
        let mount = |mounts: Value| {
            let devices = parse(json!([item(
                "sda",
                "disk",
                json!({ "fstype": "btrfs", "mountpoints": mounts })
            )]));
            assert_eq!(devices.len(), 1);
            (
                devices[0]
                    .mount
                    .clone()
                    .map(|path| path.display().to_string()),
                devices[0].system,
            )
        };
        assert_eq!(
            mount(json!(["/home", "/var/log", "/"])),
            (Some("/".into()), true)
        );
        assert_eq!(
            mount(json!(["/var/cache", "/home"])),
            (Some("/home".into()), false)
        );
        assert_eq!(
            mount(json!(["/mnt/a/deep", "/mnt/b"])),
            (Some("/mnt/b".into()), false)
        );
        assert_eq!(mount(json!(["/var/log"])), (Some("/var/log".into()), true));
        assert_eq!(mount(json!([null])), (None, false));
        assert_eq!(mount(json!(null)), (None, false));
    }

    #[test]
    fn a_btrfs_pool_on_several_disks_is_one_volume() {
        let devices = parse(json!([
            item(
                "sda",
                "disk",
                json!({ "fstype": "btrfs", "label": "pool", "uuid": "u1" })
            ),
            item(
                "sdb",
                "disk",
                json!({ "children": [
                    item("sdb1", "part", json!({ "fstype": "btrfs", "label": "pool", "uuid": "u1", "mountpoints": ["/mnt/pool"] }))
                ]})
            ),
            item(
                "sdc",
                "disk",
                json!({ "fstype": "ext4", "label": "one", "uuid": "u2" })
            ),
            item(
                "sdd",
                "disk",
                json!({ "fstype": "ext4", "label": "clone", "uuid": "u2" })
            ),
        ]));
        assert_eq!(labels(&devices), ["pool", "one", "clone"]);
        assert_eq!(devices[0].size, 1000 * GB);
        assert_eq!(devices[0].mount, Some("/mnt/pool".into()));
        assert_eq!(devices[0].node, Path::new("/dev/sdb1"));
        assert_eq!(devices[0].parent, Some("/dev/sdb".into()));
    }

    #[test]
    fn older_lsblk_output_is_understood() {
        let devices = parse(json!([{
            "name": "sdb", "size": "32000000000", "type": "disk", "rm": "1", "hotplug": "0", "fstype": null,
            "children": [
                { "name": "sdb1", "size": "31000000000", "type": "part", "fstype": "vfat", "rm": "1", "mountpoint": "/mnt/usb" }
            ]
        }]));
        assert_eq!(devices[0].node, Path::new("/dev/sdb1"));
        assert_eq!(devices[0].size, 31 * GB);
        assert_eq!(devices[0].mount, Some("/mnt/usb".into()));
        assert_eq!(devices[0].label, "31 GB volume");
        assert_eq!(devices[0].kind, DeviceKind::Removable);
    }

    #[test]
    fn empty_and_broken_lists() {
        assert!(parse_lsblk("{\"blockdevices\": []}").unwrap().is_empty());
        assert!(parse_lsblk("{}").unwrap().is_empty());
        assert!(
            parse_lsblk("{\"blockdevices\": [{}, 5, null]}")
                .unwrap()
                .is_empty()
        );
        assert!(matches!(parse_lsblk(""), Err(Error::Invalid(_))));
        assert!(matches!(parse_lsblk("lsblk: oops"), Err(Error::Invalid(_))));
    }

    #[test]
    fn sizes_are_short() {
        for (size, expected) in [
            (0, "0 bytes"),
            (999, "999 bytes"),
            (1000, "1 kB"),
            (1_440_000, "1.4 MB"),
            (9_960_000_000, "10 GB"),
            (31_914_983_424, "32 GB"),
            (999_600_000_000, "1 TB"),
            (2_000_398_934_016, "2 TB"),
            (u64::MAX, "18 EB"),
        ] {
            assert_eq!(size_text(size), expected);
        }
    }

    #[test]
    fn model_names_skip_generic_vendors() {
        for (vendor, model, expected) in [
            ("ATA", "Samsung SSD", "Samsung SSD"),
            ("SanDisk", "SanDisk Ultra", "SanDisk Ultra"),
            ("Kingston", "DataTraveler_3.0", "Kingston DataTraveler 3.0"),
            ("Generic-", "SD/MMC", "SD/MMC"),
            ("WD", "", "WD"),
            ("", "", ""),
        ] {
            assert_eq!(model_name(vendor, model), expected);
        }
    }

    #[test]
    fn usage_counts_used_space() {
        let usage = Usage {
            total: 100,
            free: 40,
            available: 30,
        };
        assert_eq!(usage.used(), 60);
        assert!((usage.fraction() - 0.6).abs() < 1e-6);
        assert_eq!(Usage::default().fraction(), 0.0);
        let odd = Usage {
            total: 1,
            free: 5,
            available: 0,
        };
        assert_eq!(odd.used(), 0);
        let dir = tempdir().unwrap();
        let real = super::usage(dir.path()).unwrap();
        assert!(real.total > 0 && real.free <= real.total && real.available <= real.total);
        assert!(super::usage(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn mount_output_is_parsed() {
        let nothing = |_: &Path| false;
        assert_eq!(
            mounted_at(b"Mounted /dev/sdb1 at /run/media/me/My disk\n", nothing),
            Some("/run/media/me/My disk".into())
        );
        assert_eq!(
            mounted_at(b"Mounted /dev/sdb1 at /run/media/me/look at me\n", nothing),
            Some("/run/media/me/look at me".into())
        );
        let short = |path: &Path| path == Path::new("/run/media/me/X");
        assert_eq!(
            mounted_at(b"Mounted /dev/sdb1 at /run/media/me/X.\n", short),
            Some("/run/media/me/X".into())
        );
        let dotted = |path: &Path| path.as_os_str() == "/run/media/me/X.";
        assert_eq!(
            mounted_at(b"Mounted /dev/sdb1 at /run/media/me/X.\n", dotted),
            Some("/run/media/me/X.".into())
        );
        assert_eq!(
            mounted_at(b"Mounted /dev/sdb1 at /m/\xff\n", nothing).unwrap(),
            PathBuf::from(OsString::from_vec(b"/m/\xff".to_vec()))
        );
        for text in ["", "Mounted /dev/sdb1", "Mounted /dev/sdb1 at \n", "other"] {
            assert_eq!(mounted_at(text.as_bytes(), nothing), None, "{text}");
        }
    }

    #[test]
    fn an_existing_mount_is_read_from_the_error() {
        let error = "Error mounting /dev/sdb1: GDBus.Error:org.freedesktop.UDisks2.Error.AlreadyMounted: Device /dev/sdb1 is already mounted at `/run/media/me/It's mine'.";
        assert_eq!(
            already_mounted_at(error),
            Some("/run/media/me/It's mine".into())
        );
        let two = "Device /dev/sdb1 is already mounted at `/', `/home'.\n";
        assert_eq!(already_mounted_at(two), Some("/".into()));
        assert_eq!(already_mounted_at("something else"), None);
        assert_eq!(already_mounted_at("is already mounted at `'"), None);
    }

    #[test]
    fn unlock_output_is_parsed() {
        assert_eq!(
            unlocked_as("Unlocked /dev/sdb1 as /dev/dm-1.\n"),
            Some("/dev/dm-1".into())
        );
        assert_eq!(
            unlocked_as(
                "Error unlocking /dev/sdb1: GDBus.Error:org.freedesktop.UDisks2.Error.Failed: Device /dev/sdb1 is already unlocked as /dev/dm-3"
            ),
            Some("/dev/dm-3".into())
        );
        assert_eq!(unlocked_as("Unlocked /dev/sdb1.\n"), None);
        assert_eq!(unlocked_as(""), None);
    }

    #[test]
    fn errors_are_explained() {
        let text = |action, file_system: &str, stderr: &str| {
            failure(action, "Stick", file_system, stderr).to_string()
        };
        let remote = |name: &str, message: &str| {
            format!(
                "Error mounting /dev/sdb1: GDBus.Error:org.freedesktop.UDisks2.Error.{name}: {message}"
            )
        };
        assert!(matches!(
            failure(
                Action::Mount,
                "Stick",
                "",
                &remote(
                    "NotAuthorizedDismissed",
                    "The authentication dialog was dismissed"
                )
            ),
            Error::Cancelled
        ));
        assert_eq!(
            text(
                Action::Unmount,
                "",
                &format!(
                    "Error creating textual authentication agent: x\n{}",
                    remote(
                        "NotAuthorizedCanObtain",
                        "Not authorized to perform operation"
                    )
                )
            ),
            "You are not allowed to change Stick. It was not unmounted"
        );
        assert_eq!(
            text(
                Action::PowerOff,
                "",
                "Error powering off drive: GDBus.Error:org.freedesktop.UDisks2.Error.Failed: The drive in use: Device /dev/sdb1 is mounted (udisks-error-quark, 0)"
            ),
            "Stick is in use"
        );
        let wrong = remote(
            "Failed",
            "Error mounting /dev/sdb1 at /run/media/me/x: wrong fs type, bad option, bad superblock on /dev/sdb1, missing codepage or helper program, or other error",
        );
        assert!(text(Action::Mount, "ntfs", &wrong).contains("Windows"));
        assert!(!text(Action::Mount, "ext4", &wrong).contains("Windows"));
        assert_eq!(
            text(
                Action::Mount,
                "zonefs",
                &remote("Failed", "unknown filesystem type 'zonefs'")
            ),
            "The file system zonefs is not supported by this computer"
        );
        assert_eq!(
            text(
                Action::Mount,
                "",
                "Object /org/x is not a mountable filesystem."
            ),
            "Stick has no file system that can be mounted"
        );
        assert_eq!(
            text(
                Action::Mount,
                "",
                "Error looking up object for device /dev/sdb1"
            ),
            "Stick is no longer connected"
        );
        assert_eq!(
            text(
                Action::Mount,
                "",
                "Error connecting to the udisks daemon: no"
            ),
            "The udisks2 service is not running"
        );
        assert_eq!(
            text(
                Action::Lock,
                "",
                &remote(
                    "Failed",
                    "Error locking /dev/dm-1 (/dev/sdb1): Some reason."
                )
            ),
            "Stick could not be locked: Some reason"
        );
        assert_eq!(text(Action::Mount, "", ""), "Stick could not be mounted");
    }

    #[test]
    fn a_wrong_passphrase_is_recognised() {
        for reason in [
            "Failed to activate device: Incorrect passphrase.",
            "Failed to activate device: Operation not permitted",
            "No key available with this passphrase.",
        ] {
            let stderr = format!(
                "Error unlocking /dev/sdb1: GDBus.Error:org.freedesktop.UDisks2.Error.Failed: Error unlocking /dev/sdb1: {reason}"
            );
            assert!(matches!(
                failure(Action::Unlock, "x", "", &stderr),
                Error::WrongPassword
            ));
        }
        let other = "Error unlocking /dev/sdb1: GDBus.Error:org.freedesktop.UDisks2.Error.Failed: Error unlocking /dev/sdb1: Device is broken";
        assert_eq!(
            failure(Action::Unlock, "x", "", other).to_string(),
            "x could not be unlocked: Device is broken"
        );
    }

    #[test]
    fn verbs_match_udisksctl() {
        let verbs = [
            Action::Mount,
            Action::Unmount,
            Action::Unlock,
            Action::Lock,
            Action::PowerOff,
        ]
        .map(Action::verb);
        assert_eq!(verbs, ["mount", "unmount", "unlock", "lock", "power-off"]);
    }

    #[test]
    fn ejecting_releases_everything_on_the_drive_first() {
        let json = listing(json!([
            item(
                "sda",
                "disk",
                json!({ "fstype": "ext4", "mountpoints": ["/"] })
            ),
            usb(json!([
                item(
                    "sdb1",
                    "part",
                    json!({ "fstype": "vfat", "mountpoints": ["/m/a", "/m/b", "/m/a"] })
                ),
                item(
                    "sdb2",
                    "part",
                    json!({ "fstype": "crypto_LUKS", "children": [
                        item("luks", "crypt", json!({ "path": "/dev/mapper/luks", "fstype": "ext4", "mountpoints": ["/m/c"] }))
                    ]})
                ),
                item("sdb3", "part", json!({ "fstype": "crypto_LUKS" })),
                item("sdb4", "part", json!({ "fstype": "ext4" })),
            ])),
            item(
                "sr0",
                "rom",
                json!({ "fstype": "udf", "mountpoints": ["/m/disc"] })
            ),
            item("loop0", "loop", json!({ "fstype": "iso9660" })),
        ]));
        let unmount = |node: &str, mount: &str| Step::Unmount(node.into(), mount.into());
        for node in ["/dev/sdb", "/dev/sdb1", "/dev/sdb4", "/dev/mapper/luks"] {
            assert_eq!(
                eject_steps(&json, Path::new(node)).unwrap(),
                [
                    unmount("/dev/sdb1", "/m/a"),
                    unmount("/dev/sdb1", "/m/b"),
                    unmount("/dev/mapper/luks", "/m/c"),
                    Step::Lock("/dev/sdb2".into()),
                    Step::PowerOff("/dev/sdb".into()),
                ]
            );
        }
        assert_eq!(
            eject_steps(&json, Path::new("/dev/sr0")).unwrap(),
            [
                unmount("/dev/sr0", "/m/disc"),
                Step::OpenTray("/dev/sr0".into())
            ]
        );
        assert_eq!(
            eject_steps(&json, Path::new("/dev/loop0")).unwrap(),
            [Step::RemoveLoop("/dev/loop0".into())]
        );
        assert!(
            eject_steps(&json, Path::new("/dev/gone"))
                .unwrap()
                .is_empty()
        );
        assert!(matches!(
            eject_steps(&json, Path::new("/dev/sda")),
            Err(Error::Invalid(_))
        ));
        assert_eq!(
            lock_steps(&json, Path::new("/dev/mapper/luks")).unwrap(),
            [
                unmount("/dev/mapper/luks", "/m/c"),
                Step::Lock("/dev/sdb2".into())
            ]
        );
        assert!(
            lock_steps(&json, Path::new("/dev/sdb1"))
                .unwrap()
                .is_empty()
        );
        assert!(
            lock_steps(&json, Path::new("/dev/sdb3"))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn steps_that_are_already_done_are_not_errors() {
        let node = PathBuf::from("/dev/sdb");
        let name = "GDBus.Error:org.freedesktop.UDisks2.Error";
        assert!(finished(
            &Step::Unmount(node.clone(), "/m".into()),
            &format!("{name}.NotMounted: Device `/dev/sdb1' is not mounted")
        ));
        assert!(finished(
            &Step::Lock(node.clone()),
            "Device /dev/sdb is not unlocked"
        ));
        assert!(finished(
            &Step::PowerOff(node.clone()),
            &format!("{name}.Failed: No usb device")
        ));
        assert!(finished(
            &Step::RemoveLoop(node.clone()),
            "Error looking up object for device /dev/loop0"
        ));
        assert!(!finished(&Step::PowerOff(node.clone()), "The drive in use"));
        assert!(!finished(&Step::OpenTray(node), "anything"));
    }

    #[test]
    fn busy_messages_name_a_few_programs() {
        let programs = ["a", "b", "c", "d", "e"].map(String::from);
        let text = |count: usize| busy_text("Stick", &programs[..count]);
        assert_eq!(text(0), "Stick is in use");
        assert_eq!(text(1), "Stick is in use by a");
        assert_eq!(text(2), "Stick is in use by a and b");
        assert_eq!(text(3), "Stick is in use by a, b and c");
        assert_eq!(text(5), "Stick is in use by a, b, c and 2 more");
    }

    #[test]
    fn programs_using_a_folder_are_found() {
        let dir = tempdir().unwrap();
        let folder = fs::canonicalize(dir.path()).unwrap();
        assert!(programs_using(&folder).is_empty());
        let mut child = Command::new("sleep")
            .arg("30")
            .current_dir(&folder)
            .spawn()
            .unwrap();
        let mut found = Vec::new();
        for _ in 0..100 {
            found = programs_using(&folder);
            if found == ["sleep"] {
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert_eq!(found, ["sleep"]);
    }

    #[test]
    fn phones_come_from_the_volume_list() {
        let listing = "Drive(0): SSD\n  Type: GProxyDrive (GProxyVolumeMonitorUDisks2)\nVolume(0): Data\n  uuid=1\n\
            Volume(1): Pixel 8\n  Type: GProxyVolume (GProxyVolumeMonitorMTP)\n  ids:\n   unix-device: '/dev/bus/usb/001/006'\n  uuid=x\n  activation_root=mtp://Google_Pixel_8/\n  Mount(0): Pixel 8 -> mtp://Google_Pixel_8/\n\
            Volume(2): Pixel 8\n  activation_root=gphoto2://Google_Pixel_8/\n\
            Volume(3): Camera\n  activation_root=gphoto2://Canon/\n\
            Volume(4): iPhone\n  activation_root=afc://0123/\n\
            Volume(5): Server\n  activation_root=sftp://box/\n";
        let phones = parse_phones(listing);
        assert_eq!(labels(&phones), ["Pixel 8", "Camera", "iPhone"]);
        assert_eq!(phones[0].node, Path::new("mtp://Google_Pixel_8/"));
        assert_eq!(phones[0].file_system, "mtp");
        assert!(phones.iter().all(|phone| {
            phone.kind == DeviceKind::Phone && phone.ejectable && phone.mount.is_none()
        }));
        assert!(parse_phones("").is_empty());
    }

    fn device(node: &str, kind: DeviceKind, locked: bool) -> Device {
        Device {
            node: node.into(),
            parent: None,
            label: "Stick".into(),
            file_system: String::new(),
            size: 0,
            mount: None,
            kind,
            ejectable: false,
            locked,
            system: false,
            uuid: String::new(),
        }
    }

    #[test]
    fn a_password_is_asked_for_before_anything_runs() {
        let control = Control::default();
        let locked = device("/dev/zestfiles-none", DeviceKind::Encrypted, true);
        assert!(matches!(
            mount(&locked, &control),
            Err(Error::PasswordNeeded)
        ));
        assert!(matches!(
            unlock(&locked, "", &control),
            Err(Error::PasswordNeeded)
        ));
        let phone = device("mtp://zestfiles-test-phone/", DeviceKind::Phone, false);
        unmount(&phone, &control).unwrap();
        eject(&phone, &control).unwrap();
    }

    #[test]
    fn a_cancelled_control_stops_every_command() {
        let control = Control::default();
        control.cancel();
        let stick = device("/dev/zestfiles-none", DeviceKind::Removable, false);
        assert!(matches!(
            process::capture(&mut Command::new("true"), None, &control),
            Err(Error::Cancelled)
        ));
        if process::find_program("lsblk").is_some() {
            assert!(matches!(list(&control), Err(Error::Cancelled)));
            assert!(matches!(eject(&stick, &control), Err(Error::Cancelled)));
            assert!(matches!(lock(&stick, &control), Err(Error::Cancelled)));
        }
        if process::find_program("udisksctl").is_some() {
            assert!(matches!(mount(&stick, &control), Err(Error::Cancelled)));
            assert!(matches!(unmount(&stick, &control), Err(Error::Cancelled)));
            assert!(matches!(
                unlock(&stick, "secret", &control),
                Err(Error::Cancelled)
            ));
        }
    }

    #[test]
    fn the_wanted_columns_are_known_to_lsblk() {
        if process::find_program("lsblk").is_none() {
            return;
        }
        let output = process::capture(
            Command::new("lsblk").args(["-J", "-b", "-o", COLUMNS]),
            None,
            &Control::default(),
        )
        .unwrap();
        assert!(!output.stderr_text().contains("unknown column"));
        if output.success {
            parse_lsblk(&output.stdout_text()).unwrap();
        }
    }
}
