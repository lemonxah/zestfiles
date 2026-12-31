use crate::jobs::{asks, listing, text};
use crate::support::{Screen, plain, sample, write};
use std::fs::{self, File};
use std::os::unix::fs::{FileExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use zestfiles::app::dialog::{Connect, Dialog, DialogMessage};
use zestfiles::app::effect::JobSpec;
use zestfiles::app::ids;
use zestfiles::app::message::{DropAction, Message, SidebarMessage};
use zestfiles::app::outside::System;
use zestfiles::app::pane::Status;
use zestfiles::app::signin::SecretMessage;
use zestfiles::app::{Start, ToastKind};
use zestfiles::bus::Buses;
use zestfiles_core::Control;
use zestfiles_core::administrator::Caller;
use zestfiles_core::archive::Format;
use zestfiles_core::config::{Config, KeepAwake, OnConnect};
use zestfiles_core::devices::Device;
use zestfiles_core::drives::Drives;
use zestfiles_core::keymap::Command;
use zestfiles_core::nav::Location;
use zestfiles_core::network::{self, Share};
use zestfiles_core::ops::Resolution;
use zestfiles_core::session::Session;
use zestfiles_core::trash::Trash;

const MARK: &str = "/etc/zestfiles-test-machine";
const PASSWORD: &str = "orange";

static ALONE: Mutex<()> = Mutex::new(());

struct Real {
    screen: Screen,
    _alone: MutexGuard<'static, ()>,
}

fn run(script: &str) -> String {
    let output = Process::new("bash").args(["-c", script]).output().unwrap();
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{script}: {errors}");
    String::from_utf8(output.stdout).unwrap()
}

fn real_with(config: Config) -> Real {
    real_as(config, "/usr/local/bin/zestfiles")
}

fn real_as(config: Config, program: &str) -> Real {
    assert!(
        Path::new(MARK).exists(),
        "these tests change drives and servers, {MARK} marks a machine made for them"
    );
    let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    for share in connected() {
        let _ = network::disconnect(&share, &Control::default());
    }
    let screen = Screen::start_on(
        Arc::default(),
        config,
        |_| Session::default(),
        sample,
        |env| {
            env.outside = Arc::new(System::default());
            env.drives = Drives::system();
            env.trash = Trash::system();
            env.buses = Buses::usual();
            env.system = true;
            env.administrator = Some(Caller::of(program.into()).unwrap());
        },
        |_| Start::default(),
    );
    Real {
        screen,
        _alone: alone,
    }
}

fn connected() -> Vec<Share> {
    let mut shares = network::shares();
    shares.retain(|share| share.path.starts_with("/run/user"));
    shares
}

fn real() -> Real {
    real_with(plain())
}

fn dialog(screen: &Screen) -> Option<&Connect> {
    match screen.app.dialogs.last() {
        Some(Dialog::Connect(connect)) => Some(connect),
        _ => None,
    }
}

fn replace(screen: &mut Screen, id: iced::widget::Id, text: &str) {
    screen.click_id(id);
    screen.key("ctrl+a");
    screen.write(text);
}

fn ask_for(screen: &mut Screen, uri: &str) {
    screen.command(Command::ConnectServer);
    replace(screen, ids::dialog(), uri);
    screen.key("enter");
    screen.wait(
        "an answer of the server",
        |app| !matches!(app.dialogs.last(), Some(Dialog::Connect(connect)) if connect.busy),
    );
}

fn trust(screen: &mut Screen) {
    if dialog(screen).is_some_and(|connect| connect.question.is_some()) {
        screen.click("Connect");
        screen.wait(
            "the trusted server",
            |app| !matches!(app.dialogs.last(), Some(Dialog::Connect(connect)) if connect.busy),
        );
    }
}

fn sign_in(screen: &mut Screen, user: &str, password: &str) {
    replace(screen, ids::dialog_part("user"), user);
    replace(screen, ids::dialog_secret(), password);
    screen.key("enter");
    screen.wait(
        "an answer to the password",
        |app| !matches!(app.dialogs.last(), Some(Dialog::Connect(connect)) if connect.busy),
    );
}

fn folder(screen: &Screen) -> PathBuf {
    screen.app.pane().folder().expect("a folder").to_path_buf()
}

fn connect(screen: &mut Screen, uri: &str) -> PathBuf {
    let before = folder(screen);
    ask_for(screen, uri);
    trust(screen);
    if dialog(screen).is_some_and(|connect| connect.ask_credentials) {
        sign_in(screen, "tester", PASSWORD);
        trust(screen);
    }
    assert!(
        screen.app.dialogs.is_empty(),
        "{uri}: {:?}",
        screen.app.dialogs
    );
    screen.wait("the folder of the server", |app| {
        app.pane()
            .folder()
            .is_some_and(|folder| folder != before.as_path())
    });
    folder(screen)
}

fn finished(screen: &mut Screen) {
    screen.wait("the work or a question", |app| {
        app.jobs.is_empty() || !app.dialogs.is_empty()
    });
    assert!(screen.app.jobs.is_empty(), "{:?}", screen.app.dialogs);
    let mut toasts = screen.app.toasts.iter();
    let failed = toasts.find(|toast| toast.kind == ToastKind::Error);
    assert!(failed.is_none(), "{failed:?}");
}

fn listed(screen: &mut Screen, name: &str) {
    screen.wait(name, |app| {
        app.pane().entries.iter().any(|entry| entry.name == name)
    });
}

fn erase(screen: &mut Screen, names: &[&str]) {
    screen.select(names);
    screen.command(Command::Delete);
    assert!(!screen.app.dialogs.is_empty());
    screen.key("enter");
    finished(screen);
}

fn files_can_be_changed(screen: &mut Screen, far: &Path, behind: &Path) {
    let home = screen.home();
    write(home.join("film.mkv"), vec![9; 3 << 20]);
    if folder(screen) != far {
        screen.go(far);
    }
    screen.key("f3");
    screen.go(&home);
    screen.select(&["film.mkv", "Documents", "alpha.txt"]);
    screen.key("shift+f5");
    finished(screen);
    assert_eq!(listing(behind), ["Documents", "alpha.txt", "film.mkv"]);
    assert_eq!(fs::read(behind.join("film.mkv")).unwrap(), vec![9; 3 << 20]);
    assert_eq!(
        text(behind.join("Documents/letter.txt")),
        text(home.join("Documents/letter.txt"))
    );

    screen.select(&["beta.txt"]);
    screen.key("shift+f6");
    finished(screen);
    assert!(!home.join("beta.txt").exists());
    assert_eq!(text(behind.join("beta.txt")), "beta beta\n");
    fs::remove_file(behind.join("beta.txt")).unwrap();
    let holes = File::create(home.join("holes.img")).unwrap();
    holes.write_all_at(b"end", 5 << 20).unwrap();
    drop(holes);
    listed(screen, "holes.img");
    screen.select(&["holes.img"]);
    screen.key("shift+f5");
    finished(screen);
    assert!(
        fs::read(behind.join("holes.img")).unwrap() == fs::read(home.join("holes.img")).unwrap()
    );
    fs::remove_file(behind.join("holes.img")).unwrap();

    screen.key("f6");
    assert_eq!(folder(screen), far);
    screen.key("f5");
    screen.wait("the copies", |app| app.pane().len() == 3);
    archives_can_be_made(screen, behind);
    a_folder_is_merged_and_the_copy_undone(screen, far, behind);
    a_search_finds_files_inside(screen);
    screen.select(&["alpha.txt"]);
    screen.key("f2");
    screen.key("ctrl+a");
    screen.write("größe 100%.txt");
    screen.key("enter");
    finished(screen);
    assert!(behind.join("größe 100%.txt").is_file());
    assert!(!behind.join("alpha.txt").exists());

    screen.command(Command::NewFolder);
    screen.key("ctrl+a");
    screen.write("new one");
    screen.key("enter");
    finished(screen);
    assert!(behind.join("new one").is_dir());

    screen.select(&["film.mkv"]);
    screen.key("shift+f6");
    screen.wait("the question about the name", |app| {
        matches!(app.dialogs.last(), Some(Dialog::Conflict { .. }))
    });
    screen.key("escape");
    finished(screen);
    assert!(behind.join("film.mkv").exists());
    fs::remove_file(home.join("film.mkv")).unwrap();
    screen.settle();
    screen.select(&["film.mkv"]);
    screen.key("shift+f6");
    finished(screen);
    assert!(!behind.join("film.mkv").exists());
    assert_eq!(fs::metadata(home.join("film.mkv")).unwrap().len(), 3 << 20);

    erase(screen, &["Documents", "new one", "größe 100%.txt"]);
    assert_eq!(listing(behind), Vec::<String>::new());
    screen.wait("the empty folder", |app| app.pane().is_empty());
}

fn a_folder_is_merged_and_the_copy_undone(screen: &mut Screen, far: &Path, behind: &Path) {
    let home = screen.home();
    write(home.join("Documents/letter.txt"), "a changed letter");
    write(home.join("Documents/extra.txt"), "extra");
    screen.key("f6");
    assert_eq!(folder(screen), home);
    screen.select(&["Documents"]);
    screen.key("shift+f5");
    screen.wait("the question about the folder", |app| {
        matches!(app.dialogs.last(), Some(Dialog::Conflict { .. }))
    });
    screen.click("Merge");
    screen.wait("the question about the file", |app| {
        matches!(app.dialogs.last(), Some(Dialog::Conflict { conflict, .. }) if conflict.source.name == "letter.txt")
    });
    screen.click("Replace");
    screen.wait("the end or a question", |app| {
        app.jobs.is_empty() || matches!(app.dialogs.last(), Some(Dialog::Conflict { conflict, .. }) if conflict.source.name != "letter.txt")
    });
    if !screen.app.jobs.is_empty() {
        screen.click("Skip");
    }
    finished(screen);
    assert_eq!(
        text(behind.join("Documents/letter.txt")),
        "a changed letter"
    );
    assert_eq!(text(behind.join("Documents/extra.txt")), "extra");

    screen.select(&["alpha.txt"]);
    screen.key("shift+f5");
    screen.wait("the question about the file", |app| {
        matches!(app.dialogs.last(), Some(Dialog::Conflict { .. }))
    });
    screen.click("Keep both");
    finished(screen);
    assert!(
        listing(behind).contains(&"alpha (2).txt".to_string()),
        "{:?}",
        listing(behind)
    );
    screen.command(Command::Undo);
    screen.wait("the question about the trash", |app| {
        matches!(app.dialogs.last(), Some(Dialog::Question(_)))
    });
    screen.click("Delete permanently");
    finished(screen);
    assert!(!listing(behind).contains(&"alpha (2).txt".to_string()));
    screen.key("f6");
    assert_eq!(folder(screen), far);
    screen.key("f5");
}

fn a_search_finds_files_inside(screen: &mut Screen) {
    screen.key("ctrl+f");
    screen.write("letter");
    screen.wait("the found file", |app| {
        app.pane()
            .entries
            .iter()
            .any(|entry| entry.name == "letter.txt")
    });
    screen.key("escape");
    screen.wait("the folder", |app| app.pane().search.is_none());
}

fn an_archive_is_browsed(screen: &mut Screen, name: &str) {
    let id = screen.app.pane().id;
    let file = folder(screen).join(name);
    let place = |inside: &str| Location::Archive {
        file: file.clone(),
        inside: inside.into(),
    };
    screen.app.navigate(id, place("Documents"));
    screen.send(Message::Nothing);
    screen.wait(name, |app| {
        app.pane()
            .entries
            .iter()
            .any(|entry| entry.name == "letter.txt")
    });
    screen.key("alt+left");
    screen.wait("the folder", |app| app.pane().folder().is_some());
}

fn archives_can_be_made(screen: &mut Screen, behind: &Path) {
    for format in [Format::Zip, Format::SevenZip, Format::TarGz] {
        screen.select(&["Documents"]);
        screen.command(Command::Compress);
        screen.send(Message::Dialog(DialogMessage::CompressFormat(format)));
        screen.key("enter");
        finished(screen);
        let name = format!("Documents.{}", format.extension());
        assert!(behind.join(&name).is_file(), "{:?}", screen.toasts());
        an_archive_is_browsed(screen, &name);
        fs::rename(behind.join("Documents"), behind.join("before")).unwrap();
        screen.key("f5");
        listed(screen, "before");
        screen.select(&[&name]);
        screen.command(Command::ExtractHere);
        finished(screen);
        let letter = |folder: &str| text(behind.join(folder).join("letter.txt"));
        assert_eq!(letter("Documents"), letter("before"), "{name}");
        run(&format!("rm -r {}/Documents", behind.display()));
        screen.key("f5");
        listed(screen, &name);
        screen.select(&[&name]);
        screen.command(Command::ExtractAndTrash);
        screen.wait("the work or a question", |app| {
            app.jobs.is_empty() || !app.dialogs.is_empty()
        });
        if asks(screen) {
            assert!(screen.shows_part("cannot be moved to the trash"));
            assert!(behind.join(&name).exists());
            screen.click("Delete permanently");
        }
        finished(screen);
        assert!(!behind.join(&name).exists());
        assert_eq!(letter("Documents"), letter("before"), "{name}");
        run(&format!(
            "cd {}; rm -rf before .Trash-1000",
            behind.display()
        ));
        screen.key("f5");
    }
}

fn server_works(uri: &str, behind: &str) {
    let behind = Path::new(behind);
    run(&format!("rm -rf {}/*", behind.display()));
    let mut real = real();
    let screen = &mut real.screen;
    let far = connect(screen, uri);
    files_can_be_changed(screen, &far, behind);

    fs::write(behind.join("still here"), "").unwrap();
    for _ in 0..3 {
        disconnect(screen, &far);
        assert_eq!(connect(screen, uri), far);
        screen.settle();
        assert_eq!(screen.app.pane().status, Status::Ready);
        assert!(screen.names().contains(&"still here".to_string()));
    }
    disconnect(screen, &far);
}

fn disconnect(screen: &mut Screen, far: &Path) {
    let share = screen
        .app
        .sidebar
        .shares
        .iter()
        .find(|share| far.starts_with(&share.path))
        .cloned();
    let share = share.expect("the server is in the sidebar");
    screen.send(Message::Sidebar(SidebarMessage::Disconnect(share.clone())));
    screen.wait("the server to go", |app| {
        app.sidebar
            .shares
            .iter()
            .all(|other| other.path != share.path)
    });
    assert!(!folder(screen).starts_with(&share.path));
}

#[test]
#[ignore = "needs a machine made for it"]
fn a_windows_share_works() {
    server_works("smb://127.0.0.1/files", "/srv/share");
}

#[test]
#[ignore = "needs a machine made for it"]
fn sftp_works() {
    server_works("sftp://tester@127.0.0.1/srv/share", "/srv/share");
}

#[test]
#[ignore = "needs a machine made for it"]
fn ftp_works() {
    server_works("ftp://tester@127.0.0.1:2121/", "/srv/share");
}

#[test]
#[ignore = "needs a machine made for it"]
fn webdav_works() {
    server_works("dav://tester@127.0.0.1:8088/", "/srv/share");
}

#[test]
#[ignore = "needs a machine made for it"]
fn nfs_works() {
    server_works("nfs://127.0.0.1/srv/nfs", "/srv/nfs");
}

fn mounted_share_works(kind: &str, source: &str, options: &str, behind: &str) {
    run(&format!(
        "sudo mkdir -p /mnt/{kind}; sudo umount /mnt/{kind} 2>/dev/null; sudo mount -t {kind} -o {options} {source} /mnt/{kind}; rm -rf {behind}/*"
    ));
    let mut real = real();
    let screen = &mut real.screen;
    let far = Path::new("/mnt").join(kind);
    assert!(network::is_remote(&far));
    files_can_be_changed(screen, &far, Path::new(behind));
    screen.go(screen.home());
    run(&format!("sudo umount /mnt/{kind}"));
}

#[test]
#[ignore = "needs a machine made for it"]
fn a_share_mounted_with_nfs_works() {
    mounted_share_works("nfs4", "127.0.0.1:/srv/nfs", "rw", "/srv/nfs");
}

#[test]
#[ignore = "needs a machine made for it"]
fn a_share_mounted_with_cifs_works() {
    let options = "username=tester,password=orange,uid=1000,gid=1000,actimeo=0,nohandlecache";
    mounted_share_works("cifs", "//127.0.0.1/files", options, "/srv/share");
}

#[test]
#[ignore = "needs a machine made for it"]
fn a_server_without_a_share_lists_its_shares() {
    let mut real = real();
    let screen = &mut real.screen;
    ask_for(screen, "smb://127.0.0.1");
    if dialog(screen).is_some_and(|connect| connect.shares.is_empty() && connect.ask_credentials) {
        sign_in(screen, "tester", PASSWORD);
    }
    let names: Vec<String> = dialog(screen)
        .expect("the dialog")
        .shares
        .iter()
        .map(|share| share.name.clone())
        .collect();
    assert_eq!(names, ["files", "public"]);
}

#[test]
#[ignore = "needs a machine made for it"]
fn a_password_is_kept_in_the_keyring_until_it_is_forgotten() {
    let mut real = real();
    let screen = &mut real.screen;
    let uri = "smb://127.0.0.1/files";
    screen.send(Message::Secrets(SecretMessage::Forget(uri.into())));
    screen.app.toasts.clear();
    ask_for(screen, uri);
    assert!(dialog(screen).is_some_and(|connect| connect.ask_credentials));
    sign_in(screen, "tester", "wrong");
    assert!(screen.shows("The user name or password is wrong"));
    screen.click("Save the password");
    sign_in(screen, "tester", PASSWORD);
    assert!(screen.app.dialogs.is_empty());
    network::disconnect(&connected()[0], &Control::default()).unwrap();
    screen.settle();

    let opens = |screen: &mut Screen| {
        ask_for(screen, uri);
        screen.app.dialogs.is_empty()
    };
    assert!(opens(screen), "{:?}", screen.app.dialogs);
    network::disconnect(&connected()[0], &Control::default()).unwrap();
    screen.settle();
    screen.send(Message::Secrets(SecretMessage::Forget(uri.into())));
    assert!(
        screen
            .toasts()
            .iter()
            .any(|text| text.ends_with("was removed"))
    );
    assert!(!opens(screen));
}

fn device(screen: &Screen, label: &str) -> Option<Device> {
    let mut devices = screen.app.sidebar.devices.iter();
    let (device, _) = devices.find(|(device, _)| device.label == label)?;
    Some(device.clone())
}

fn mount(screen: &mut Screen, label: &str) -> PathBuf {
    screen.wait(label, |app| {
        app.sidebar
            .devices
            .iter()
            .any(|(device, _)| device.label == label)
    });
    let drive = device(screen, label).unwrap();
    if drive.mount.is_none() {
        screen.send(Message::Sidebar(SidebarMessage::Mount(Box::new(drive))));
        screen.wait("the drive to be mounted", |app| {
            let mut devices = app.sidebar.devices.iter();
            devices.any(|(device, _)| device.label == label && device.mount.is_some())
        });
    }
    let folder = device(screen, label).unwrap().mount.unwrap();
    run(&format!(
        "find '{}' -mindepth 1 -maxdepth 1 ! -name lost+found -exec rm -rf {{}} +",
        folder.display()
    ));
    screen.settle();
    folder
}

fn unmount(screen: &mut Screen, label: &str) {
    let drive = device(screen, label).unwrap();
    screen.send(Message::Sidebar(SidebarMessage::Unmount(Box::new(drive))));
    screen.wait("the drive to be released", |app| {
        let mut devices = app.sidebar.devices.iter();
        devices.any(|(device, _)| device.label == label && device.mount.is_none())
    });
}

fn beside(screen: &mut Screen, drive: &Path) {
    screen.go(drive);
    if screen.app.tab().panes.len() == 1 {
        screen.key("f3");
    } else {
        screen.key("f6");
    }
    screen.go(screen.home());
}

#[test]
#[ignore = "needs a machine made for it"]
fn drives_for_windows_get_names_that_fit() {
    for label in ["FATSTICK", "EXSTICK", "NTSTICK"] {
        let mut real = real();
        let screen = &mut real.screen;
        let drive = mount(screen, label);
        let name = "what: a \"day\"?.txt";
        write(screen.path(name), "day");
        beside(screen, &drive);
        screen.select(&[name]);
        screen.key("shift+f5");
        screen.wait("the question about the name", |app| {
            matches!(app.dialogs.last(), Some(Dialog::Question(_)))
        });
        screen.key("enter");
        finished(screen);
        let names = listing(&drive);
        let copied: Vec<&String> = names.iter().filter(|name| name.ends_with(".txt")).collect();
        assert_eq!(copied.len(), 1, "{label}: {names:?}");
        assert!(!copied[0].contains([':', '"', '?']), "{label}: {names:?}");
        assert_eq!(text(drive.join(copied[0])), "day");

        let old = drive.join("photo.JPG");
        write(&old, "photo");
        screen.key("f6");
        screen.wait("the new file", |app| {
            app.pane()
                .entries
                .iter()
                .any(|entry| entry.name == "photo.JPG")
        });
        screen.select(&["photo.JPG"]);
        screen.key("f2");
        screen.key("ctrl+a");
        screen.write("photo.jpg");
        screen.key("enter");
        finished(screen);
        assert!(
            listing(&drive).contains(&"photo.jpg".to_string()),
            "{label}"
        );
        assert!(
            !listing(&drive).contains(&"photo.JPG".to_string()),
            "{label}"
        );

        screen.select(&["photo.jpg"]);
        screen.key("delete");
        finished(screen);
        assert!(!drive.join("photo.jpg").exists());
        screen.command(Command::Undo);
        finished(screen);
        assert_eq!(text(drive.join("photo.jpg")), "photo", "{label}");
        unmount(screen, label);
        assert!(!folder(screen).starts_with(&drive), "{label}");
    }
}

#[test]
#[ignore = "needs a machine made for it"]
fn a_copy_keeps_its_time_and_is_on_the_drive() {
    for label in ["FATSTICK", "EXSTICK", "NTSTICK", "SMALL"] {
        let mut real = real();
        let screen = &mut real.screen;
        let drive = mount(screen, label);
        run(&format!(
            "touch -d '2021-06-05 04:03:02' '{}'",
            screen.path("alpha.txt").display()
        ));
        beside(screen, &drive);
        screen.select(&["alpha.txt"]);
        screen.key("shift+f5");
        finished(screen);
        let time = |path: PathBuf| fs::metadata(path).unwrap().mtime();
        let kept = time(drive.join("alpha.txt")) - time(screen.path("alpha.txt"));
        assert!(kept.abs() <= 2, "{label}: {kept}");
        unmount(screen, label);
        let again = mount_only(screen, label);
        assert_eq!(text(again.join("alpha.txt")), "alpha\n", "{label}");
        unmount(screen, label);
    }
}

fn mount_only(screen: &mut Screen, label: &str) -> PathBuf {
    let drive = device(screen, label).unwrap();
    screen.send(Message::Sidebar(SidebarMessage::Mount(Box::new(drive))));
    screen.wait("the drive to be mounted", |app| {
        let mut devices = app.sidebar.devices.iter();
        devices.any(|(device, _)| device.label == label && device.mount.is_some())
    });
    device(screen, label).unwrap().mount.unwrap()
}

#[test]
#[ignore = "needs a machine made for it"]
fn a_file_too_large_for_fat_is_left_out_on_request() {
    let mut real = real();
    let screen = &mut real.screen;
    let drive = mount(screen, "FATSTICK");
    let large = File::create(screen.path("large.iso")).unwrap();
    large.set_len((4 << 30) + 5).unwrap();
    beside(screen, &drive);
    screen.select(&["large.iso", "alpha.txt"]);
    screen.key("shift+f5");
    screen.wait("the question", |app| {
        matches!(app.dialogs.last(), Some(Dialog::Question(_)))
    });
    assert!(screen.shows_part("large.iso"));
    screen.key("enter");
    finished(screen);
    assert_eq!(listing(&drive), ["alpha.txt"]);
    unmount(screen, "FATSTICK");
}

#[test]
#[ignore = "needs a machine made for it"]
fn a_full_drive_is_told_before_and_during_a_copy() {
    let mut real = real();
    let screen = &mut real.screen;
    let drive = mount(screen, "SMALL");
    write(screen.path("film.mkv"), vec![5; 40 << 20]);
    beside(screen, &drive);
    screen.select(&["film.mkv"]);
    screen.key("shift+f5");
    screen.wait("the question about the space", |app| {
        matches!(app.dialogs.last(), Some(Dialog::Question(_)))
    });
    assert!(screen.shows_part("Not enough space in “SMALL”"));
    screen.click("Copy anyway");
    screen.wait("the end of the copy", |app| {
        app.jobs.is_empty() || matches!(app.dialogs.last(), Some(Dialog::Failure { .. }))
    });
    assert!(
        screen.shows_part("full") || screen.shows_part("space"),
        "{:?}",
        screen.texts()
    );
    screen.key("escape");
    finished(screen);
    assert!(!drive.join("film.mkv").exists());
    assert!(!listing(&drive).iter().any(|name| name.contains("film")));
    unmount(screen, "SMALL");
}

#[test]
#[ignore = "needs a machine made for it"]
fn a_locked_drive_opens_with_its_password_only() {
    if run("lsblk -no LABEL")
        .lines()
        .all(|label| label != "CRYPTED")
    {
        run(
            "cd /sys/bus/pci/drivers/xhci_hcd; for hub in 0*; do echo $hub | sudo tee unbind bind; done",
        );
    }
    let mut real = real();
    let screen = &mut real.screen;
    screen.wait("the locked drive", |app| {
        app.sidebar.devices.iter().any(|(device, _)| device.locked)
    });
    let locked = |screen: &Screen| {
        let mut devices = screen.app.sidebar.devices.iter();
        devices.find(|(device, _)| device.locked).cloned()
    };
    let (drive, _) = locked(screen).unwrap();
    screen.send(Message::Sidebar(SidebarMessage::Mount(Box::new(drive))));
    assert!(matches!(
        screen.app.dialogs.last(),
        Some(Dialog::Password(_))
    ));
    screen.write("wrong");
    screen.key("enter");
    screen.wait(
        "the refusal",
        |app| matches!(app.dialogs.last(), Some(Dialog::Password(password)) if password.wrong),
    );
    screen.key("ctrl+a");
    screen.write(PASSWORD);
    screen.key("enter");
    screen.wait("the drive to open", |app| {
        app.dialogs.is_empty()
            && app.sidebar.devices.iter().any(|(device, _)| {
                !device.locked && device.mount.is_some() && device.label == "SECRET"
            })
    });
    let drive = device(screen, "SECRET").unwrap();
    let folder = drive.mount.clone().unwrap();
    write(folder.join("note.txt"), "secret");
    screen.go(&folder);
    assert!(screen.names().contains(&"note.txt".to_string()));
    screen.send(Message::Sidebar(SidebarMessage::Eject(Box::new(drive))));
    screen.wait("the drive to be locked", |app| {
        app.sidebar
            .devices
            .iter()
            .all(|(device, _)| device.locked || device.label != "SECRET")
    });
    assert!(!folder.exists() || listing(&folder).is_empty());
}

#[test]
#[ignore = "needs a machine made for it"]
fn a_drive_in_use_is_not_released() {
    let mut real = real();
    let screen = &mut real.screen;
    let folder = mount(screen, "SMALL");
    write(folder.join("open.txt"), "open");
    let held = File::open(folder.join("open.txt")).unwrap();
    let drive = device(screen, "SMALL").unwrap();
    screen.send(Message::Sidebar(SidebarMessage::Unmount(Box::new(drive))));
    screen.settle();
    assert!(device(screen, "SMALL").unwrap().mount.is_some());
    assert!(!screen.toasts().is_empty(), "the reason is shown");
    drop(held);
    unmount(screen, "SMALL");
}

fn usb(label: &str) -> String {
    let node = run(&format!("readlink -f /dev/disk/by-label/{label}"));
    let name = node.trim().trim_start_matches("/dev/").to_string();
    let path = run(&format!("readlink -f /sys/block/{name}/device"));
    let mut folder = PathBuf::from(path.trim());
    while !folder.join("authorized").exists() || !folder.join("idVendor").exists() {
        assert!(folder.pop(), "{label} is not on USB");
    }
    folder.display().to_string()
}

fn plug(device: &str, on: bool) {
    let value = u8::from(on);
    run(&format!("echo {value} | sudo tee {device}/authorized"));
}

#[test]
#[ignore = "needs a machine made for it"]
fn a_drive_pulled_out_during_a_copy_is_told_and_can_come_back() {
    let mut config = plain();
    config.behaviour.on_connect = OnConnect::Show;
    let mut real = real_with(config);
    let screen = &mut real.screen;
    let drive = mount(screen, "FATSTICK");
    write(screen.path("film.mkv"), vec![5; 600 << 20]);
    beside(screen, &drive);
    let usb = usb("FATSTICK");
    screen.select(&["film.mkv"]);
    screen.impatient = true;
    screen.key("shift+f5");
    std::thread::sleep(Duration::from_millis(150));
    screen.pump();
    plug(&usb, false);
    screen.wait("the drive to go", |app| {
        app.sidebar
            .devices
            .iter()
            .all(|(device, _)| device.label != "FATSTICK")
    });
    screen.wait("the end of the copy", |app| {
        app.jobs.is_empty() || !app.dialogs.is_empty()
    });
    while !screen.app.dialogs.is_empty() {
        screen.key("escape");
        screen.settle();
    }
    screen.wait("the end of the copy", |app| app.jobs.is_empty());
    screen.impatient = false;
    assert_eq!(folder(screen), screen.home());
    assert_eq!(
        fs::metadata(screen.path("film.mkv")).unwrap().len(),
        600 << 20
    );
    screen.app.toasts.clear();
    plug(&usb, true);
    screen.wait("the drive to be offered", |app| {
        app.toasts
            .iter()
            .any(|toast| toast.text == "FATSTICK is connected")
    });
    screen.click("Mount");
    screen.wait("the drive to be mounted", |app| {
        let mut devices = app.sidebar.devices.iter();
        devices.any(|(device, _)| device.label == "FATSTICK" && device.mount.is_some())
    });
    unmount(screen, "FATSTICK");
}

#[test]
#[ignore = "needs a machine made for it"]
fn the_window_answers_while_a_server_is_silent() {
    run("rm -rf /srv/share/*; echo one > /srv/share/one.txt; mkdir /srv/share/sub");
    let mut real = real();
    let screen = &mut real.screen;
    let far = connect(screen, "smb://127.0.0.1/files");
    assert_eq!(screen.names(), ["sub", "one.txt"]);
    run("sudo pkill -STOP smbd");
    screen.impatient = true;
    screen.go(far.join("sub"));
    let home = screen.home();
    screen.go(&home);
    let started = std::time::Instant::now();
    while screen.names().is_empty() {
        assert!(
            started.elapsed().as_secs() < 5,
            "the home folder is not shown"
        );
        std::thread::sleep(Duration::from_millis(10));
        screen.pump();
    }
    assert!(screen.names().contains(&"alpha.txt".to_string()));
    run("sudo pkill -CONT smbd");
    screen.impatient = false;
    screen.settle();
    assert_eq!(folder(screen), home);
}

#[test]
#[ignore = "needs a machine made for it"]
fn the_computer_is_kept_awake_during_a_copy() {
    let mut config = plain();
    config.behaviour.keep_awake = KeepAwake::Computer;
    let mut real = real_with(config);
    let screen = &mut real.screen;
    write(screen.path("film.mkv"), vec![5; 900 << 20]);
    let drive = mount(screen, "FATSTICK");
    beside(screen, &drive);
    screen.select(&["film.mkv"]);
    screen.impatient = true;
    screen.key("shift+f5");
    screen.app.jobs[0].started -= Duration::from_secs(5);
    let list = || {
        run(
            "busctl call org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager ListInhibitors",
        )
    };
    let started = std::time::Instant::now();
    while !list().contains("zestfiles") {
        assert!(started.elapsed().as_secs() < 10, "nothing keeps it awake");
        std::thread::sleep(Duration::from_millis(20));
        screen.send(Message::Tick);
    }
    screen.impatient = false;
    finished(screen);
    screen.wait("the rest", |_| !list().contains("zestfiles"));
    unmount(screen, "FATSTICK");
}

#[test]
#[ignore = "needs a machine made for it"]
fn the_trash_of_a_drive_is_listed_and_emptied() {
    let mut real = real();
    let screen = &mut real.screen;
    let drive = mount(screen, "SMALL");
    write(drive.join("old.txt"), "old");
    screen.go(&drive);
    screen.select(&["old.txt"]);
    screen.key("delete");
    finished(screen);
    assert!(!drive.join("old.txt").exists());
    let id = screen.app.pane().id;
    screen.app.navigate(id, Location::Trash);
    screen.send(Message::Nothing);
    assert!(screen.names().contains(&"old.txt".to_string()));
    screen.command(Command::EmptyTrash);
    screen.key("enter");
    screen.key("tab");
    if !screen.app.dialogs.is_empty() {
        screen.click("Empty trash");
    }
    finished(screen);
    assert!(screen.app.env.trash.is_empty());
    let left = run(&format!("find '{}' -name 'old*' | wc -l", drive.display()));
    assert_eq!(left.trim(), "0");
    assert!(!asks(screen));
    unmount(screen, "SMALL");
}

fn protected(real: &mut Real) -> PathBuf {
    run(
        "sudo rm -rf /opt/zestfiles-test; sudo mkdir /opt/zestfiles-test
         echo old | sudo tee /opt/zestfiles-test/alpha.txt > /dev/null",
    );
    let folder = PathBuf::from("/opt/zestfiles-test");
    real.screen.go(&folder);
    assert!(!real.screen.app.pane().writable);
    real.screen.command(Command::Administrator);
    assert!(real.screen.app.pane().administrator);
    real.screen.app.toasts.clear();
    folder
}

fn copied_to(real: &mut Real, name: &str, folder: &Path) {
    let source = real.screen.path(name);
    real.screen.app.start_job(JobSpec::Transfer {
        action: DropAction::Copy,
        sources: vec![source],
        folder: folder.to_path_buf(),
    });
    real.screen.pump();
}

fn ends(real: &mut Real) {
    real.screen
        .wait("the end of the task", |app| app.jobs.is_empty());
    real.screen.settle();
}

fn owner(path: &Path) -> (u32, u32, u32) {
    let found = fs::symlink_metadata(path).unwrap();
    (found.uid(), found.gid(), found.mode() & 0o7777)
}

#[test]
#[ignore = "needs the virtual machine of tests/real/run.sh"]
fn files_of_root_are_changed_as_administrator() {
    let mut real = real();
    let folder = protected(&mut real);
    copied_to(&mut real, "beta.txt", &folder);
    ends(&mut real);
    assert_eq!(real.screen.toasts(), Vec::<String>::new());
    assert_eq!(text(folder.join("beta.txt")), "beta beta\n");
    assert_eq!(owner(&folder.join("beta.txt")), (0, 0, 0o644));

    copied_to(&mut real, "alpha.txt", &folder);
    real.screen
        .wait("a question", |app| !app.dialogs.is_empty());
    assert_eq!(text(folder.join("alpha.txt")), "old\n");
    real.screen.send(Message::Dialog(DialogMessage::Resolve(
        Resolution::Overwrite,
    )));
    ends(&mut real);
    assert_eq!(text(folder.join("alpha.txt")), "alpha\n");

    real.screen.key("ctrl+shift+n");
    real.screen.key("ctrl+a");
    real.screen.write("made");
    real.screen.key("enter");
    ends(&mut real);
    assert_eq!(owner(&folder.join("made")), (0, 0, 0o755));

    real.screen.select(&["alpha.txt"]);
    real.screen.command(Command::Properties);
    for change in [
        DialogMessage::Owner(Some(1000)),
        DialogMessage::Group(Some(1000)),
        DialogMessage::Octal("0640".into()),
        DialogMessage::Submit,
    ] {
        real.screen.send(Message::Dialog(change));
    }
    ends(&mut real);
    assert_eq!(real.screen.toasts(), Vec::<String>::new());
    assert_eq!(owner(&folder.join("alpha.txt")), (1000, 1000, 0o640));

    real.screen.select(&["alpha.txt", "made"]);
    real.screen.key("delete");
    real.screen.key("enter");
    ends(&mut real);
    assert_eq!(listing(&folder), ["beta.txt"]);
    assert_eq!(run("pgrep -f '[-]-as-administrator' || true"), "");
}

#[test]
#[ignore = "needs the virtual machine of tests/real/run.sh"]
fn a_stopped_task_as_administrator_leaves_nothing() {
    let mut real = real();
    let folder = protected(&mut real);
    let large = real.screen.path("large");
    File::create(&large).unwrap().set_len(6 << 30).unwrap();
    real.screen.impatient = true;
    copied_to(&mut real, "large", &folder);
    real.screen.wait("the first bytes", |app| {
        app.jobs.iter().any(|job| job.progress.done_bytes > 0)
    });
    real.screen.app.jobs[0].control.cancel();
    real.screen.impatient = false;
    ends(&mut real);
    assert_eq!(listing(&folder), ["alpha.txt"]);
    assert!(real.screen.toasts()[0].ends_with("was cancelled"));
    assert_eq!(run("pgrep -f '[-]-as-administrator' || true"), "");
}

#[test]
#[ignore = "needs the virtual machine of tests/real/run.sh"]
fn without_the_password_nothing_is_changed() {
    for (program, expected) in [
        (
            "zestfiles-refused",
            "The administrator rights were not given",
        ),
        ("zestfiles-asks", "asks for the password"),
    ] {
        let mut real = real_as(plain(), &format!("/usr/local/bin/{program}"));
        let folder = protected(&mut real);
        copied_to(&mut real, "beta.txt", &folder);
        ends(&mut real);
        let told = real.screen.toasts().join(" ");
        assert!(told.contains(expected), "{told}");
        assert_eq!(listing(&folder), ["alpha.txt"]);
    }
}

#[test]
#[ignore = "needs the virtual machine of tests/real/run.sh"]
fn the_helper_does_nothing_for_others() {
    let said = |command: &str| run(&format!("{command} < /dev/null 2>&1 || true"));
    for command in [
        "/usr/local/bin/zestfiles --as-administrator",
        "PKEXEC_UID=0 /usr/local/bin/zestfiles --as-administrator",
        "sudo /usr/local/bin/zestfiles --as-administrator",
    ] {
        assert!(said(command).contains("through pkexec"), "{command}");
    }
    let request = r#"[{"Delete":{"path":"/etc"}},{"Delete":{"path":"/home/tester"}}]"#;
    let answer = run(&format!(
        "(echo '{request}'; sleep 1) | pkexec --disable-internal-agent \
         /usr/local/bin/zestfiles --as-administrator"
    ));
    assert_eq!(answer.matches("cannot be deleted").count(), 2, "{answer}");
    assert!(Path::new("/etc/passwd").exists() && Path::new("/home/tester").exists());
}
