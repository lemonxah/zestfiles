use super::effect::{Effect, Emit, Env};
use super::message::{Failure, FailureKind, Message, OpenIn, SidebarItem, SidebarMessage};
use super::{App, ToastKind};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use zestfiles_core::Control;
use zestfiles_core::config::OnConnect;
use zestfiles_core::devices::{self, Device, DeviceKind, Usage};
use zestfiles_core::format::count;
use zestfiles_core::nav::Location;
use zestfiles_core::network::{PATIENCE, within};

const TURN: Duration = Duration::from_millis(400);
const SETTLING: Duration = Duration::from_secs(10);
const SHOWN: Duration = Duration::from_secs(20);
const FAREWELL: Duration = Duration::from_secs(12);

#[derive(Default)]
pub struct Drives {
    known: Option<HashMap<PathBuf, HashSet<PathBuf>>>,
    ours: HashMap<PathBuf, (Instant, Option<u64>)>,
    unreadable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arrival {
    pub disk: PathBuf,
    pub volumes: Vec<Device>,
    pub late: bool,
    pub manual: bool,
}

#[derive(Clone, Debug)]
pub enum DriveTask {
    Claim(Vec<Arrival>, Duration),
    Mount(Vec<Device>, bool),
}

#[derive(Clone, Debug)]
pub enum DriveMessage {
    Connected(Vec<Arrival>),
    Mount(PathBuf),
    Mounted {
        open: bool,
        results: Vec<(Device, Result<PathBuf, Failure>)>,
    },
    Ejected(Box<Device>, Result<(), Failure>),
}

fn disk(device: &Device) -> &Path {
    device.parent.as_deref().unwrap_or(&device.node)
}

fn announced(device: &Device) -> bool {
    let name = disk(device).file_name().unwrap_or_default();
    device.ejectable && !device.system && !name.to_string_lossy().starts_with("loop")
}

fn inner(device: &Device) -> bool {
    device.node.starts_with("/dev/mapper") || device.node.to_string_lossy().starts_with("/dev/dm-")
}

fn names(volumes: &[Device]) -> Option<(String, &'static str)> {
    let (first, rest) = volumes.split_first()?;
    Some(if rest.is_empty() {
        (first.label.clone(), "is")
    } else {
        let more = count(rest.len(), "more volume", "more volumes");
        (format!("{} and {more}", first.label), "are")
    })
}

fn farewell(device: &Device) -> String {
    let name = &device.label;
    let image = disk(device).to_string_lossy().starts_with("/dev/loop");
    match device.kind {
        DeviceKind::Optical => format!("{name} was ejected"),
        DeviceKind::Phone => format!("It is safe to disconnect {name}"),
        _ if image => format!("{name} was detached"),
        _ => format!("It is safe to remove {name}"),
    }
}

pub(super) fn mounts_of_disk<'a>(
    devices: impl IntoIterator<Item = &'a Device>,
    wanted: &'a Device,
) -> BTreeSet<PathBuf> {
    devices
        .into_iter()
        .filter(|device| disk(device) == disk(wanted))
        .chain([wanted])
        .filter_map(|device| device.mount.clone())
        .collect()
}

pub(super) fn step_out(mount: Option<&Path>, home: &Path) {
    let inside = |mount| std::env::current_dir().is_ok_and(|folder| folder.starts_with(mount));
    if mount.is_some_and(inside) {
        let _ = std::env::set_current_dir(home).or_else(|_| std::env::set_current_dir("/"));
    }
}

pub(super) fn usages(devices: &[Device]) -> Vec<Option<Usage>> {
    let ask = |device: &Device| {
        let mount = device.mount.clone()?;
        let place = mount.clone();
        within(&place, PATIENCE, move || devices::usage(&mount).ok()).flatten()
    };
    thread::scope(|scope| {
        let asked: Vec<_> = devices
            .iter()
            .map(|device| scope.spawn(move || ask(device)))
            .collect();
        asked
            .into_iter()
            .map(|usage| usage.join().ok().flatten())
            .collect()
    })
}

pub(super) fn work(task: DriveTask, env: &Env, emit: &Emit) {
    match task {
        DriveTask::Claim(arrivals, wait) => {
            std::thread::sleep(wait);
            let now = SystemTime::now();
            let arrivals: Vec<Arrival> = arrivals
                .into_iter()
                .filter_map(|mut arrival| {
                    arrival.volumes.retain(|volume| {
                        let hints = env.arrivals.hints(&volume.node);
                        arrival.manual |= hints.manual;
                        !hints.ignored
                    });
                    let ours = !arrival.volumes.is_empty()
                        && (arrival.late || env.arrivals.claim(&arrival.disk, now).unwrap_or(true));
                    ours.then_some(arrival)
                })
                .collect();
            if !arrivals.is_empty() {
                emit(Message::Drives(DriveMessage::Connected(arrivals)));
            }
        }
        DriveTask::Mount(volumes, open) => {
            if env.system {
                let results = volumes
                    .into_iter()
                    .map(|device| {
                        let result = devices::mount(&device, &Control::default());
                        (device, result.map_err(Failure::from))
                    })
                    .collect();
                emit(Message::Drives(DriveMessage::Mounted { open, results }));
            }
        }
    }
}

impl App {
    pub(super) fn no_devices(&mut self, problem: &str) {
        if !std::mem::replace(&mut self.sidebar.drives.unreadable, true) {
            let text = format!("Drives cannot be listed: {problem}");
            self.toast(ToastKind::Error, text);
        }
    }

    fn update_free_space(&mut self) {
        let devices = &self.sidebar.devices;
        for pane in self.tabs.iter_mut().flat_map(|tab| tab.panes.iter_mut()) {
            let Some((folder, shown)) = pane.folder().map(Path::to_path_buf).zip(pane.usage) else {
                continue;
            };
            let found = devices
                .iter()
                .filter_map(|(device, usage)| Some((device.mount.as_ref()?, (*usage)?)))
                .filter(|(mount, usage)| usage.total == shown.total && folder.starts_with(mount))
                .max_by_key(|(mount, _)| mount.components().count());
            if let Some((_, usage)) = found {
                pane.usage = Some(usage);
            }
        }
    }

    pub(super) fn devices_loaded(&mut self, devices: Vec<(Device, Option<Usage>)>) {
        let mut present: HashMap<PathBuf, HashSet<PathBuf>> = HashMap::new();
        for (device, _) in devices.iter().filter(|(device, _)| announced(device)) {
            present
                .entry(disk(device).to_path_buf())
                .or_default()
                .insert(device.node.clone());
        }
        self.sidebar.devices = devices;
        self.sidebar.drives.unreadable = false;
        self.update_free_space();
        let Some(known) = self.sidebar.drives.known.replace(present.clone()) else {
            return;
        };
        let mut gone = Vec::new();
        self.sidebar.drives.ours.retain(|disk, (_, toast)| {
            let here = present.contains_key(disk);
            if !here {
                gone.extend(*toast);
            }
            here
        });
        self.toasts.retain(|toast| !gone.contains(&toast.id));
        if self.config.behaviour.on_connect == OnConnect::Nothing
            || self.chooser.is_some()
            || self.leaving.small
        {
            return;
        }
        let mut arrivals: Vec<Arrival> = Vec::new();
        for (device, _) in &self.sidebar.devices {
            if !announced(device) || !self.shows_device(device) {
                continue;
            }
            let late = match known.get(disk(device)) {
                Some(volumes) if volumes.contains(&device.node) || inner(device) => continue,
                Some(_) if !self.is_settling(disk(device)) => continue,
                Some(_) => true,
                None => false,
            };
            match arrivals
                .iter_mut()
                .find(|arrival| arrival.disk == disk(device))
            {
                Some(arrival) => arrival.volumes.push(device.clone()),
                None => arrivals.push(Arrival {
                    disk: disk(device).to_path_buf(),
                    volumes: vec![device.clone()],
                    late,
                    manual: false,
                }),
            }
        }
        if !arrivals.is_empty() {
            let wait = if self.focused { Duration::ZERO } else { TURN };
            self.effects
                .push(Effect::Drives(DriveTask::Claim(arrivals, wait)));
        }
    }

    fn is_settling(&self, disk: &Path) -> bool {
        self.sidebar
            .drives
            .ours
            .get(disk)
            .is_some_and(|(since, _)| self.now.saturating_duration_since(*since) < SETTLING)
    }

    pub(super) fn drive_message(&mut self, message: DriveMessage) {
        match message {
            DriveMessage::Connected(arrivals) => {
                for arrival in arrivals {
                    self.connected(arrival);
                }
            }
            DriveMessage::Mount(disk) => {
                let volumes = self.volumes_of(&disk);
                self.mount_all(volumes, false);
            }
            DriveMessage::Mounted { open, results } => self.mounted(open, results),
            DriveMessage::Ejected(device, result) => self.ejected(device, result),
        }
    }

    fn volumes_of(&self, wanted: &Path) -> Vec<Device> {
        self.sidebar
            .devices
            .iter()
            .map(|(device, _)| device)
            .filter(|device| disk(device) == wanted)
            .cloned()
            .collect()
    }

    fn connected(&mut self, arrival: Arrival) {
        if !self.volumes_of(&arrival.disk).contains(&arrival.volumes[0]) {
            return;
        }
        let Arrival {
            disk,
            volumes,
            late,
            manual,
        } = arrival;
        let wanted = match self.config.behaviour.on_connect {
            OnConnect::Mount | OnConnect::Open if manual => OnConnect::Show,
            wanted => wanted,
        };
        if !late {
            self.sidebar
                .drives
                .ours
                .insert(disk.clone(), (self.now, None));
        }
        let ready = volumes.iter().any(|volume| !volume.locked);
        match wanted {
            OnConnect::Nothing => {}
            OnConnect::Mount | OnConnect::Open if late => self.mount_all(volumes, false),
            OnConnect::Mount if ready => self.mount_all(volumes, false),
            OnConnect::Open if ready => self.mount_all(volumes, true),
            _ if late => {}
            _ => self.offer(&disk, volumes),
        }
    }

    fn offer(&mut self, disk: &Path, volumes: Vec<Device>) {
        let Some((names, verb)) = names(&volumes) else {
            return;
        };
        let first = volumes
            .iter()
            .find(|volume| !volume.locked)
            .unwrap_or(&volumes[0]);
        let open = Message::Sidebar(SidebarMessage::Open(
            OpenIn::Here,
            SidebarItem::Device(Box::new(first.clone())),
        ));
        let mounts = volumes
            .iter()
            .any(|volume| !volume.locked && volume.mount.is_none());
        self.toast_with(
            ToastKind::Info,
            format!("{names} {verb} connected"),
            Some((if first.locked { "Unlock" } else { "Open" }.into(), open)),
        );
        let expires = self.now + SHOWN;
        if let Some(toast) = self.toasts.last_mut() {
            toast.expires = expires;
            toast.other = mounts.then(|| {
                (
                    "Mount".to_string(),
                    Message::Drives(DriveMessage::Mount(disk.to_path_buf())),
                )
            });
            let id = toast.id;
            if let Some((_, toast)) = self.sidebar.drives.ours.get_mut(disk) {
                *toast = Some(id);
            }
        }
    }

    fn mount_all(&mut self, volumes: Vec<Device>, open: bool) {
        let mount = volumes.iter().find_map(|volume| volume.mount.clone());
        let volumes: Vec<Device> = volumes
            .into_iter()
            .filter(|volume| !volume.locked && volume.mount.is_none())
            .filter(|volume| self.sidebar.busy.insert(volume.node.clone()))
            .collect();
        let open = match mount {
            Some(mount) if open => {
                self.open_drive(mount);
                false
            }
            _ => open,
        };
        if !volumes.is_empty() {
            self.effects
                .push(Effect::Drives(DriveTask::Mount(volumes, open)));
        }
    }

    fn mounted(&mut self, open: bool, results: Vec<(Device, Result<PathBuf, Failure>)>) {
        let mut done = Vec::new();
        let mut first = None;
        for (device, result) in results {
            self.sidebar.busy.remove(&device.node);
            match result {
                Ok(path) => {
                    first.get_or_insert(path);
                    done.push(device);
                }
                Err(failure) if failure.kind == FailureKind::Cancelled => {}
                Err(failure) => self.toast(ToastKind::Error, failure.text),
            }
        }
        self.effects.push(Effect::LoadDevices);
        let (Some(path), Some((names, verb))) = (first, names(&done)) else {
            return;
        };
        if open {
            self.open_drive(path);
        } else {
            self.toast_with(
                ToastKind::Success,
                format!("{names} {verb} mounted"),
                Some((
                    "Open".into(),
                    Message::Go(OpenIn::Here, Location::Path(path)),
                )),
            );
        }
    }

    fn ejected(&mut self, device: Box<Device>, result: Result<(), Failure>) {
        self.sidebar.busy.remove(&device.node);
        self.effects.push(Effect::LoadDevices);
        match result {
            Ok(()) => {
                let text = farewell(&device);
                self.toast(ToastKind::Success, format!("Finished. {text}"));
                let expires = self.now + FAREWELL;
                if let Some(toast) = self.toasts.last_mut() {
                    toast.expires = expires;
                }
                if !self.focused && self.config.behaviour.notify_after_seconds > 0 {
                    self.effects.push(Effect::Notify {
                        title: "Finished".into(),
                        text,
                    });
                }
            }
            Err(failure) if failure.kind == FailureKind::Cancelled => {}
            Err(failure) => {
                let again = Message::Sidebar(SidebarMessage::Eject(device));
                self.toast_with(
                    ToastKind::Error,
                    failure.text,
                    Some(("Try again".into(), again)),
                );
            }
        }
    }

    fn open_drive(&mut self, path: PathBuf) {
        let engaged = !self.dialogs.is_empty()
            || self.menu.is_some()
            || self.drag.is_some()
            || self.pane().rename.is_some()
            || self.pane().location_edit.is_some();
        let active = self.active;
        self.go(OpenIn::NewTab, Location::Path(path));
        if engaged {
            self.active = active;
        }
    }
}
