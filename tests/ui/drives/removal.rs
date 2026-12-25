use super::{devices, internal, stick};
use crate::support::{Screen, plain, sample};
use std::time::Duration;
use zestfiles::app::drives::DriveMessage;
use zestfiles::app::effect::Effect;
use zestfiles::app::message::{Failure, FailureKind, Message, SidebarMessage};
use zestfiles::ui::sidebar::ids;
use zestfiles_core::devices::{Device, DeviceKind};
use zestfiles_core::keymap::Command;
use zestfiles_core::network::{Origin, Protocol, Share};

fn plugged(screen: &Screen) -> Device {
    Device {
        mount: Some(screen.path("Pictures")),
        ..stick("sdq", 1, "Photos")
    }
}

fn eject(screen: &mut Screen, device: &Device) {
    devices(screen, &[internal(), device.clone()]);
    screen.click_id(ids::action(&device.node));
    let ejects = |effect: &Effect| matches!(effect, Effect::Eject(known) if **known == *device);
    assert!(screen.did(ejects));
    assert!(screen.app.sidebar.busy.contains(&device.node));
}

fn answer(screen: &mut Screen, device: &Device, result: Result<(), Failure>) {
    let ejected = DriveMessage::Ejected(Box::new(device.clone()), result);
    screen.send(Message::Drives(ejected));
}

fn notified(screen: &Screen) -> Vec<(String, String)> {
    let notes = screen.performed.iter().filter_map(|effect| match effect {
        Effect::Notify { title, text } => Some((title.clone(), text.clone())),
        _ => None,
    });
    notes.collect()
}

#[test]
fn an_ejected_drive_is_reported_as_safe_to_remove() {
    let mut screen = Screen::with(plain(), sample);
    let photos = plugged(&screen);
    eject(&mut screen, &photos);
    assert!(screen.toasts().is_empty());
    answer(&mut screen, &photos, Ok(()));
    assert!(screen.app.sidebar.busy.is_empty());
    assert!(screen.shows("Finished. It is safe to remove Photos"));
    assert!(notified(&screen).is_empty());
    screen.later(Duration::from_secs(8));
    assert_eq!(screen.toasts().len(), 1);
    screen.later(Duration::from_secs(20));
    assert!(screen.toasts().is_empty());

    screen.app.focused = false;
    answer(&mut screen, &photos, Ok(()));
    let note = ("Finished", "It is safe to remove Photos");
    assert_eq!(notified(&screen), [(note.0.into(), note.1.into())]);
}

#[test]
fn ejecting_a_drive_leaves_all_its_volumes() {
    let mut screen = Screen::with(plain(), sample);
    let photos = plugged(&screen);
    let films = Device {
        mount: Some(screen.path("Music")),
        ..stick("sdq", 2, "Films")
    };
    let other = Device {
        mount: Some(screen.path("Documents")),
        ..stick("sdr", 1, "Other")
    };
    devices(&mut screen, &[photos.clone(), films, other]);
    for folder in ["Pictures", "Music", "Documents"] {
        screen.command(Command::NewTab);
        screen.go(screen.path(folder));
    }
    screen.send(Message::Sidebar(SidebarMessage::Eject(Box::new(photos))));
    let shown: Vec<_> = screen
        .app
        .tabs
        .iter()
        .map(|tab| tab.panes[0].folder().unwrap().to_path_buf())
        .collect();
    let home = screen.home();
    let documents = screen.path("Documents");
    assert_eq!(shown, [&home, &home, &home, &documents].map(Clone::clone));
}

#[test]
fn a_place_is_left_before_it_is_unmounted_or_disconnected() {
    let screen = || {
        let mut screen = Screen::with(plain(), sample);
        screen.go(screen.path("Pictures"));
        screen
    };
    let mut unmounts = screen();
    let photos = plugged(&unmounts);
    unmounts.send(Message::Sidebar(SidebarMessage::Unmount(Box::new(photos))));
    assert!(unmounts.did(|effect| matches!(effect, Effect::Unmount(_))));

    let mut disconnects = screen();
    let share = Share {
        label: "films on nas".into(),
        source: "smb://nas/films".into(),
        path: disconnects.path("Pictures"),
        protocol: Protocol::Smb,
        origin: Origin::Gvfs,
        mounted: true,
    };
    disconnects.send(Message::Sidebar(SidebarMessage::Disconnect(share)));
    assert!(disconnects.did(|effect| matches!(effect, Effect::Disconnect(_))));

    for screen in [unmounts, disconnects] {
        assert_eq!(screen.app.pane().folder(), Some(screen.home().as_path()));
    }
}

#[test]
fn every_kind_of_drive_has_its_own_words() {
    let mut screen = Screen::with(plain(), sample);
    let photos = plugged(&screen);
    for (node, kind, text) in [
        ("/dev/sr0", DeviceKind::Optical, "Photos was ejected"),
        ("/dev/loop3", DeviceKind::Removable, "Photos was detached"),
        (
            "mtp://phone/",
            DeviceKind::Phone,
            "It is safe to disconnect Photos",
        ),
        (
            "/dev/sdq",
            DeviceKind::Encrypted,
            "It is safe to remove Photos",
        ),
    ] {
        let device = Device {
            node: node.into(),
            parent: None,
            kind,
            ..photos.clone()
        };
        answer(&mut screen, &device, Ok(()));
        assert_eq!(screen.toasts(), [format!("Finished. {text}")]);
        screen.app.toasts.clear();
    }
}

#[test]
fn a_drive_in_use_names_the_programs_and_can_be_tried_again() {
    let mut screen = Screen::with(plain(), sample);
    let photos = plugged(&screen);
    eject(&mut screen, &photos);
    let busy = Failure {
        kind: FailureKind::Other,
        text: "Photos is in use by mpv and zsh".into(),
    };
    answer(&mut screen, &photos, Err(busy));
    assert!(screen.shows("Photos is in use by mpv and zsh"));
    assert!(screen.app.sidebar.busy.is_empty());
    screen.performed.clear();
    screen.click("Try again");
    assert!(screen.did(|effect| matches!(effect, Effect::Eject(_))));
    assert!(screen.app.sidebar.busy.contains(&photos.node));
    assert!(screen.toasts().is_empty());

    let cancelled = Failure {
        kind: FailureKind::Cancelled,
        text: "Cancelled".into(),
    };
    answer(&mut screen, &photos, Err(cancelled));
    assert!(screen.toasts().is_empty());
    assert!(screen.app.sidebar.busy.is_empty());
}

#[test]
fn a_busy_drive_does_not_eject_twice() {
    let mut screen = Screen::with(plain(), sample);
    let photos = plugged(&screen);
    eject(&mut screen, &photos);
    let again = SidebarMessage::Eject(Box::new(photos.clone()));
    screen.send(Message::Sidebar(again));
    let ejects = |effect: &&Effect| matches!(effect, Effect::Eject(_));
    assert_eq!(screen.performed.iter().filter(ejects).count(), 1);
}
