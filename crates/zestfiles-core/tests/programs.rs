use std::fs::{self, File, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use zestfiles_core::devices::{self, Device, DeviceKind};
use zestfiles_core::{Control, Error, network};

const FOLDER: &str = "ZESTFILES_TEST_FOLDER";

const LSBLK: &str = r#"#!/bin/sh
printf '%s' '{"blockdevices": [
 {"name": "sda", "path": "/dev/sda", "type": "disk", "size": 500, "mountpoints": [null], "children": [
  {"name": "sda1", "path": "/dev/sda1", "type": "part", "size": 400, "fstype": "ext4", "mountpoints": ["/"]},
  {"name": "sda2", "path": "/dev/sda2", "type": "part", "size": 100, "fstype": "ext4", "mountpoints": ["/data"]}]},
 {"name": "sdb", "path": "/dev/sdb", "type": "disk", "size": 32, "tran": "usb", "rm": true, "mountpoints": [null], "children": [
  {"name": "sdb1", "path": "/dev/sdb1", "type": "part", "size": 16, "fstype": "vfat", "label": "Photos", "uuid": "A", "mountpoints": ["/m/photos"]},
  {"name": "sdb2", "path": "/dev/sdb2", "type": "part", "size": 16, "fstype": "crypto_LUKS", "uuid": "B", "mountpoints": [null], "children": [
   {"name": "luks", "path": "/dev/mapper/luks", "type": "crypt", "size": 16, "fstype": "ext4", "mountpoints": ["/m/private"]}]}]}]}'
"#;

const UDISKS: &str = r#"#!/bin/sh
key=
[ "$4" = --key-file ] && IFS= read -r key
printf '%s|%s\n' "$*" "$key" >> "$ZESTFILES_TEST_FOLDER/calls"
case "$1 $3" in
"unlock "*)
  [ "$key" = "open sesame" ] || { echo "Error unlocking $3: Incorrect passphrase" >&2; exit 1; }
  echo "Unlocked $3 as /dev/dm-7." ;;
"mount "*) echo "Mounted $3 at $ZESTFILES_TEST_FOLDER" ;;
"unmount /dev/sdb1")
  [ -e "$ZESTFILES_TEST_FOLDER/busy" ] || exit 0
  echo "Error unmounting $3: GDBus.Error:org.freedesktop.UDisks2.Error.DeviceBusy: target is busy" >&2
  exit 1 ;;
esac
"#;

fn with_programs(name: &str, programs: &[(&str, &str)], check: impl FnOnce(&Path)) {
    if let Some(folder) = std::env::var_os(FOLDER) {
        check(Path::new(&folder));
        return;
    }
    let folder = tempfile::tempdir().unwrap();
    for (program, text) in programs {
        let path = folder.path().join(program);
        fs::write(&path, text).unwrap();
        fs::set_permissions(&path, Permissions::from_mode(0o755)).unwrap();
    }
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("PATH", folder.path())
        .env(FOLDER, folder.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn calls(folder: &Path) -> Vec<String> {
    let file = folder.join("calls");
    let text = fs::read_to_string(&file).unwrap_or_default();
    let _ = fs::remove_file(file);
    text.lines().map(str::to_string).collect()
}

fn found(node: &str) -> Device {
    devices::list(&Control::default())
        .unwrap()
        .into_iter()
        .find(|device| device.node == Path::new(node))
        .unwrap()
}

fn drive(node: &str) -> Device {
    Device {
        node: node.into(),
        parent: None,
        label: "Drive".into(),
        file_system: "ext4".into(),
        size: 1,
        mount: Some("/m/drive".into()),
        kind: DeviceKind::Removable,
        ejectable: true,
        locked: false,
        system: false,
        uuid: String::new(),
    }
}

#[test]
fn a_drive_is_unlocked_with_a_pass_phrase_that_no_other_program_sees() {
    let name = "a_drive_is_unlocked_with_a_pass_phrase_that_no_other_program_sees";
    with_programs(name, &[("udisksctl", UDISKS)], |folder| {
        let control = Control::default();
        let device = drive("/dev/sdq1");
        let wrong = devices::unlock(&device, "guess", &control);
        assert!(matches!(wrong, Err(Error::WrongPassword)));
        let empty = devices::unlock(&device, "", &control);
        assert!(matches!(empty, Err(Error::PasswordNeeded)));
        let opened = devices::unlock(&device, "open sesame", &control);
        assert_eq!(opened.unwrap(), folder);
        assert_eq!(
            calls(folder),
            [
                "unlock -b /dev/sdq1 --key-file /dev/stdin|guess",
                "unlock -b /dev/sdq1 --key-file /dev/stdin|open sesame",
                "mount -b /dev/dm-7|",
            ]
        );
    });
}

#[test]
fn a_drive_is_switched_off_when_nothing_on_it_is_in_use() {
    let name = "a_drive_is_switched_off_when_nothing_on_it_is_in_use";
    let programs = [("udisksctl", UDISKS), ("lsblk", LSBLK)];
    with_programs(name, &programs, |folder| {
        let control = Control::default();
        let photos = found("/dev/sdb1");
        fs::create_dir(folder.join("photos")).unwrap();
        let used = Device {
            mount: Some(folder.join("photos")),
            ..photos.clone()
        };
        fs::write(folder.join("busy"), "").unwrap();
        let open = File::create(folder.join("photos/open")).unwrap();
        let text = devices::eject(&photos, &control).unwrap_err().to_string();
        assert_eq!(text, "Photos is in use");
        assert_eq!(calls(folder), ["unmount -b /dev/sdb1|"]);
        let text = devices::unmount(&used, &control).unwrap_err().to_string();
        assert!(text.starts_with("Photos is in use by "), "{text}");
        assert_eq!(calls(folder), ["unmount -b /dev/sdb1|"]);
        drop(open);
        fs::remove_file(folder.join("busy")).unwrap();
        devices::eject(&photos, &control).unwrap();
        assert_eq!(
            calls(folder),
            [
                "unmount -b /dev/sdb1|",
                "unmount -b /dev/mapper/luks|",
                "lock -b /dev/sdb2|",
                "power-off -b /dev/sdb|",
            ]
        );
    });
}

#[test]
fn the_drive_of_the_system_is_never_ejected() {
    let name = "the_drive_of_the_system_is_never_ejected";
    let programs = [("udisksctl", UDISKS), ("lsblk", LSBLK)];
    with_programs(name, &programs, |folder| {
        let refused = devices::eject(&drive("/dev/sda2"), &Control::default());
        assert_eq!(
            refused.unwrap_err().to_string(),
            "The drive holds the running system and cannot be ejected"
        );
        assert_eq!(calls(folder), [""; 0]);
    });
}

#[test]
fn missing_programs_are_named() {
    with_programs("missing_programs_are_named", &[], |folder| {
        let control = Control::default();
        let device = drive("/dev/sdq1");
        let picture = folder.join("disk.iso");
        fs::write(&picture, "").unwrap();
        let text = |result: Result<PathBuf, Error>| result.unwrap_err().to_string();
        let none = || PathBuf::new();
        for (problem, program) in [
            (text(devices::list(&control).map(|_| none())), "lsblk"),
            (text(devices::mount(&device, &control)), "udisksctl"),
            (text(devices::unlock(&device, "a", &control)), "udisksctl"),
            (
                text(devices::unmount(&device, &control).map(|()| none())),
                "udisksctl",
            ),
            (
                text(devices::eject(&device, &control).map(|()| none())),
                "lsblk",
            ),
            (text(devices::mount_image(&picture, &control)), "udisksctl"),
            (
                text(network::discover(&control).map(|_| none())),
                "avahi-browse",
            ),
        ] {
            assert_eq!(problem, format!("{program} is not installed"));
        }
        let refused = network::attempt("smb://server/films", None, false, &control);
        let problem = refused.unwrap_err().to_string();
        assert!(problem.contains("nstall"), "{problem}");
    });
}
