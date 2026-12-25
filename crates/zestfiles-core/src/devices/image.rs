use super::{Action, Device, failure, list, mount, udisks, udisksctl};
use crate::entry::display_name;
use crate::{Control, Entry, Error, IoContext, Kind, Result, process};
use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

const ATTEMPTS: usize = 15;
const PAUSE: Duration = Duration::from_millis(200);
const BLOCKS: &str = "/sys/block";

pub fn is_image(entry: &Entry) -> bool {
    let named = entry
        .extension()
        .is_some_and(|extension| matches!(extension.to_lowercase().as_str(), "iso" | "img"));
    let typed = matches!(
        entry.mime.as_ref(),
        "application/x-cd-image"
            | "application/x-iso9660-image"
            | "application/vnd.efi.iso"
            | "application/vnd.efi.img"
            | "application/x-raw-disk-image"
    );
    entry.kind == Kind::File && (named || typed)
}

pub fn is_attached_image(device: &Device) -> bool {
    device
        .parent
        .as_ref()
        .unwrap_or(&device.node)
        .as_os_str()
        .as_bytes()
        .starts_with(b"/dev/loop")
}

struct Loop {
    node: PathBuf,
    read_only: bool,
}

trait System {
    fn loops(&self, file: &Path) -> Vec<Loop>;
    fn attach(&self, file: &Path) -> Result<PathBuf>;
    fn detach(&self, node: &Path) -> Result<()>;
    fn devices(&self) -> Result<Vec<Device>>;
    fn mount(&self, device: &Device) -> Result<PathBuf>;
    fn pause(&self);
}

struct Udisks<'a> {
    control: &'a Control,
}

fn attached_as(stdout: &[u8]) -> Option<PathBuf> {
    let line = stdout.strip_prefix(b"Mapped file ")?;
    let at = line.windows(4).rposition(|part| part == b" as ")?;
    let node = line[at + 4..].trim_ascii_end();
    let node = node.strip_suffix(b".").unwrap_or(node);
    node.starts_with(b"/dev/")
        .then(|| PathBuf::from(OsString::from_vec(node.to_vec())))
}

fn attach_with(program: &Path, file: &Path, control: &Control) -> Result<PathBuf> {
    let mut command = udisksctl(program);
    command.args(["loop-setup", "-r", "-f"]).arg(file);
    let output = process::capture(&mut command, None, control)?;
    let label = display_name(file);
    if !output.success {
        return Err(failure(Action::Mount, &label, "", &output.stderr_text()));
    }
    attached_as(&output.stdout)
        .ok_or_else(|| Error::Invalid(format!("{label} was attached, but its device is not known")))
}

fn loops_in(blocks: &Path, file: &Path) -> Vec<Loop> {
    let Ok(found) = fs::read_dir(blocks) else {
        return Vec::new();
    };
    let mut loops: Vec<Loop> = found
        .flatten()
        .filter(|block| block.file_name().as_bytes().starts_with(b"loop"))
        .filter(|block| {
            fs::read(block.path().join("loop/backing_file")).is_ok_and(|backing| {
                backing.strip_suffix(b"\n").unwrap_or(&backing) == file.as_os_str().as_bytes()
            })
        })
        .map(|block| Loop {
            node: Path::new("/dev").join(block.file_name()),
            read_only: fs::read(block.path().join("ro")).is_ok_and(|flag| flag.starts_with(b"1")),
        })
        .collect();
    loops.sort_by(|a, b| a.node.cmp(&b.node));
    loops
}

impl System for Udisks<'_> {
    fn loops(&self, file: &Path) -> Vec<Loop> {
        loops_in(Path::new(BLOCKS), file)
    }

    fn attach(&self, file: &Path) -> Result<PathBuf> {
        let program = process::find_program("udisksctl")
            .ok_or_else(|| Error::MissingProgram("udisksctl".into()))?;
        attach_with(&program, file, self.control)
    }

    fn detach(&self, node: &Path) -> Result<()> {
        udisks("loop-delete", node, None, &Control::default()).map(|_| ())
    }

    fn devices(&self) -> Result<Vec<Device>> {
        list(self.control)
    }

    fn mount(&self, device: &Device) -> Result<PathBuf> {
        mount(device, self.control)
    }

    fn pause(&self) {
        thread::sleep(PAUSE);
    }
}

fn volumes(system: &dyn System, node: &Path) -> Result<Vec<Device>> {
    Ok(system
        .devices()?
        .into_iter()
        .filter(|device| device.node == node || device.parent.as_deref() == Some(node))
        .collect())
}

fn mount_loop(system: &dyn System, node: &Path, label: &str, control: &Control) -> Result<PathBuf> {
    for attempt in 0..ATTEMPTS {
        control.check()?;
        if attempt > 0 {
            system.pause();
        }
        let found = volumes(system, node)?;
        if let Some(mounted) = found.iter().find_map(|device| device.mount.clone()) {
            return Ok(mounted);
        }
        if let Some(device) = found.iter().find(|device| !device.locked) {
            return system.mount(device);
        }
        if !found.is_empty() {
            return Err(Error::PasswordNeeded);
        }
    }
    Err(Error::Invalid(format!(
        "{label} has no file system that can be mounted"
    )))
}

fn mount_with(system: &dyn System, file: &Path, control: &Control) -> Result<PathBuf> {
    let label = display_name(file);
    let mut node = None;
    for known in system.loops(file) {
        let mounted = volumes(system, &known.node)?
            .into_iter()
            .find_map(|device| device.mount);
        if let Some(mounted) = mounted {
            return Ok(mounted);
        }
        if known.read_only {
            node.get_or_insert(known.node);
        }
    }
    let node = match node {
        Some(node) => node,
        None => system.attach(file)?,
    };
    match mount_loop(system, &node, &label, control) {
        Ok(folder) => Ok(folder),
        Err(Error::PasswordNeeded) => Err(Error::Invalid(format!(
            "{label} is encrypted. Unlock it under Devices in the sidebar"
        ))),
        Err(error) => {
            let _ = system.detach(&node);
            Err(error)
        }
    }
}

pub fn mount_image(file: &Path, control: &Control) -> Result<PathBuf> {
    control.check()?;
    let file = fs::canonicalize(file).at(file)?;
    if !fs::metadata(&file).at(&file)?.is_file() {
        return Err(Error::Invalid(format!(
            "{} is not a disk image",
            display_name(&file)
        )));
    }
    mount_with(&Udisks { control }, &file, control)
}

#[cfg(test)]
mod tests {
    use super::super::DeviceKind;
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::ffi::OsStr;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::tempdir;

    fn device(node: &str, parent: Option<&str>, mount: Option<&str>, locked: bool) -> Device {
        Device {
            node: node.into(),
            parent: parent.map(PathBuf::from),
            uuid: String::new(),
            label: "ARCH".into(),
            file_system: "iso9660".into(),
            size: 1,
            mount: mount.map(PathBuf::from),
            kind: DeviceKind::Removable,
            ejectable: true,
            locked,
            system: false,
        }
    }

    #[derive(Default)]
    struct Fake {
        loops: Vec<(&'static str, bool)>,
        devices: Vec<Device>,
        appears_after: usize,
        fails: bool,
        waited: Cell<usize>,
        log: RefCell<Vec<String>>,
    }

    impl Fake {
        fn note(&self, text: impl Into<String>) {
            self.log.borrow_mut().push(text.into());
        }
    }

    impl System for Fake {
        fn loops(&self, _: &Path) -> Vec<Loop> {
            self.loops
                .iter()
                .map(|(node, read_only)| Loop {
                    node: node.into(),
                    read_only: *read_only,
                })
                .collect()
        }

        fn attach(&self, file: &Path) -> Result<PathBuf> {
            self.note(format!("attach {}", file.display()));
            Ok("/dev/loop7".into())
        }

        fn detach(&self, node: &Path) -> Result<()> {
            self.note(format!("detach {}", node.display()));
            Ok(())
        }

        fn devices(&self) -> Result<Vec<Device>> {
            Ok(if self.waited.get() < self.appears_after {
                Vec::new()
            } else {
                self.devices.clone()
            })
        }

        fn mount(&self, device: &Device) -> Result<PathBuf> {
            self.note(format!("mount {}", device.node.display()));
            if self.fails {
                Err(Error::Invalid("broken".into()))
            } else {
                Ok("/run/media/me/ARCH".into())
            }
        }

        fn pause(&self) {
            self.waited.set(self.waited.get() + 1);
        }
    }

    fn mount_on(fake: &Fake) -> Result<PathBuf> {
        mount_with(fake, Path::new("/files/arch.iso"), &Control::default())
    }

    #[test]
    fn an_image_is_attached_and_its_first_volume_mounted() {
        for appears_after in [0, 3] {
            let fake = Fake {
                devices: vec![
                    device("/dev/sdb1", Some("/dev/sdb"), Some("/m/other"), false),
                    device("/dev/loop7p1", Some("/dev/loop7"), None, false),
                    device("/dev/loop7p2", Some("/dev/loop7"), None, false),
                ],
                appears_after,
                ..Fake::default()
            };
            assert_eq!(mount_on(&fake).unwrap(), Path::new("/run/media/me/ARCH"));
            assert_eq!(
                *fake.log.borrow(),
                ["attach /files/arch.iso", "mount /dev/loop7p1"]
            );
        }
        let whole = Fake {
            devices: vec![device("/dev/loop7", None, None, false)],
            ..Fake::default()
        };
        mount_on(&whole).unwrap();
        assert_eq!(whole.log.borrow()[1], "mount /dev/loop7");
    }

    #[test]
    fn an_attached_image_is_used_again() {
        let mounted = Fake {
            loops: vec![("/dev/loop3", false)],
            devices: vec![device("/dev/loop3", None, Some("/m/arch"), false)],
            ..Fake::default()
        };
        assert_eq!(mount_on(&mounted).unwrap(), Path::new("/m/arch"));
        assert!(mounted.log.borrow().is_empty());

        let idle = Fake {
            loops: vec![("/dev/loop3", true)],
            devices: vec![device("/dev/loop3", None, None, false)],
            ..Fake::default()
        };
        mount_on(&idle).unwrap();
        assert_eq!(*idle.log.borrow(), ["mount /dev/loop3"]);

        let writable = Fake {
            loops: vec![("/dev/loop3", false)],
            devices: vec![
                device("/dev/loop3", None, None, false),
                device("/dev/loop7", None, None, false),
            ],
            ..Fake::default()
        };
        mount_on(&writable).unwrap();
        assert_eq!(
            *writable.log.borrow(),
            ["attach /files/arch.iso", "mount /dev/loop7"]
        );
    }

    #[test]
    fn a_loop_device_does_not_stay_when_mounting_fails() {
        let broken = Fake {
            devices: vec![device("/dev/loop7", None, None, false)],
            fails: true,
            ..Fake::default()
        };
        assert_eq!(mount_on(&broken).unwrap_err().to_string(), "broken");
        assert_eq!(broken.log.borrow().last().unwrap(), "detach /dev/loop7");

        let empty = Fake::default();
        assert_eq!(
            mount_on(&empty).unwrap_err().to_string(),
            "arch.iso has no file system that can be mounted"
        );
        assert_eq!(empty.waited.get(), ATTEMPTS - 1);
        assert_eq!(empty.log.borrow().last().unwrap(), "detach /dev/loop7");
    }

    #[test]
    fn an_encrypted_image_stays_attached() {
        let fake = Fake {
            devices: vec![device("/dev/loop7", None, None, true)],
            ..Fake::default()
        };
        assert_eq!(
            mount_on(&fake).unwrap_err().to_string(),
            "arch.iso is encrypted. Unlock it under Devices in the sidebar"
        );
        assert_eq!(*fake.log.borrow(), ["attach /files/arch.iso"]);
    }

    #[test]
    fn a_cancelled_control_removes_the_loop_device() {
        let fake = Fake::default();
        let control = Control::default();
        control.cancel();
        assert!(matches!(
            mount_with(&fake, Path::new("/files/arch.iso"), &control),
            Err(Error::Cancelled)
        ));
        assert_eq!(fake.log.borrow().last().unwrap(), "detach /dev/loop7");
    }

    #[test]
    fn the_answer_of_udisksctl_is_parsed() {
        let node = |text: &[u8]| attached_as(text);
        assert_eq!(
            node(b"Mapped file /home/me/arch.iso as /dev/loop0.\n"),
            Some("/dev/loop0".into())
        );
        assert_eq!(
            node(b"Mapped file /m/such as /dev/loop1 as \xff.iso as /dev/loop12.\n"),
            Some("/dev/loop12".into())
        );
        for text in [&b""[..], b"Mapped file x\n", b"Mapped file x as y.\n"] {
            assert_eq!(node(text), None);
        }
    }

    #[test]
    fn udisksctl_gets_a_read_only_request() {
        let dir = tempdir().unwrap();
        let program = dir.path().join("udisksctl");
        let script = "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"${0%/*}/arguments\"\n\
            case \"$4\" in *refused*) echo 'Error setting up loop device: GDBus.Error:org.freedesktop.UDisks2.Error.NotAuthorized: Not authorized to perform operation' >&2; exit 1;; esac\n\
            echo \"Mapped file $4 as /dev/loop5.\"\n";
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        let attach = |file: &str| {
            for _ in 0..50 {
                match attach_with(&program, Path::new(file), &Control::default()) {
                    Err(Error::Io { source, .. })
                        if source.kind() == std::io::ErrorKind::ExecutableFileBusy =>
                    {
                        thread::sleep(Duration::from_millis(20));
                    }
                    other => return other,
                }
            }
            panic!("the program stays busy");
        };
        assert_eq!(attach("/a b/-x.iso").unwrap(), Path::new("/dev/loop5"));
        assert_eq!(
            fs::read_to_string(dir.path().join("arguments")).unwrap(),
            "loop-setup\n-r\n-f\n/a b/-x.iso\n"
        );
        assert_eq!(
            attach("/refused.iso").unwrap_err().to_string(),
            "You are not allowed to change refused.iso. It was not mounted"
        );
    }

    #[test]
    fn loop_devices_of_a_file_are_found() {
        let dir = tempdir().unwrap();
        let block = |name: &str, backing: Option<&[u8]>, flag: &str| {
            let folder = dir.path().join(name);
            fs::create_dir_all(folder.join("loop")).unwrap();
            fs::write(folder.join("ro"), flag).unwrap();
            if let Some(backing) = backing {
                fs::write(folder.join("loop/backing_file"), backing).unwrap();
            }
        };
        block("loop0", None, "0\n");
        block("loop1", Some(b"/m/\xff.iso\n"), "1\n");
        block("loop2", Some(b"/m/\xff.iso\n"), "0\n");
        block("loop3", Some(b"/m/other.iso\n"), "0\n");
        block("sda", Some(b"/m/\xff.iso\n"), "0\n");
        let found = loops_in(dir.path(), Path::new(OsStr::from_bytes(b"/m/\xff.iso")));
        let found: Vec<(&Path, bool)> = found
            .iter()
            .map(|found| (found.node.as_path(), found.read_only))
            .collect();
        assert_eq!(
            found,
            [
                (Path::new("/dev/loop1"), true),
                (Path::new("/dev/loop2"), false)
            ]
        );
        assert!(loops_in(&dir.path().join("missing"), Path::new("/x")).is_empty());
    }

    #[test]
    fn only_files_are_mounted() {
        let dir = tempdir().unwrap();
        let control = Control::default();
        assert!(matches!(
            mount_image(dir.path(), &control),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            mount_image(&dir.path().join("missing.iso"), &control),
            Err(Error::Io { .. })
        ));
    }

    #[test]
    fn devices_of_images_are_known() {
        for (node, parent, image) in [
            ("/dev/loop0", None, true),
            ("/dev/loop0p1", Some("/dev/loop0"), true),
            ("/dev/mapper/luks", Some("/dev/loop0"), true),
            ("/dev/sdb1", Some("/dev/sdb"), false),
            ("mtp://phone/", None, false),
        ] {
            assert_eq!(is_attached_image(&device(node, parent, None, false)), image);
        }
    }

    #[test]
    fn images_are_known_by_name_and_type() {
        let dir = tempdir().unwrap();
        let image = |name: &str, folder: bool| {
            let path = dir.path().join(name);
            if folder {
                fs::create_dir(&path).unwrap();
            } else {
                fs::write(&path, "x").unwrap();
            }
            is_image(&crate::entry::read(&path).unwrap())
        };
        assert!(image("a.iso", false));
        assert!(image("b.IMG", false));
        assert!(!image("c.zip", false));
        assert!(!image("d.iso", true));
    }
}
