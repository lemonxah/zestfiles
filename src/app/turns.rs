use super::archives::Purpose;
use super::effect::{Env, JobSpec};
use super::message::DropAction;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use zestfiles_core::Control;
use zestfiles_core::archive::Destination;
use zestfiles_core::config::OneAtATime;
use zestfiles_core::drives::Place;
use zestfiles_core::queue::{Queue, Ticket};

const GLANCE: Duration = Duration::from_millis(50);

struct Slot {
    id: u64,
    disks: Vec<String>,
    control: Control,
    asking: bool,
    ticket: Option<Ticket>,
}

impl Slot {
    fn is_active(&self) -> bool {
        !self.asking && !self.control.is_paused() && !self.control.is_cancelled()
    }

    fn show(&mut self) {
        let active = self.is_active();
        if let Some(ticket) = &mut self.ticket {
            ticket.set_active(active);
        }
    }
}

#[derive(Default)]
pub struct Turns {
    slots: Mutex<Vec<Slot>>,
    changed: Condvar,
    queue: Option<Queue>,
}

pub struct Turn<'a> {
    turns: &'a Turns,
    id: u64,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.turns.lock().retain(|slot| slot.id != self.id);
        self.turns.changed.notify_all();
    }
}

impl Turn<'_> {
    pub fn asking(&self, asking: bool) {
        if let Some(slot) = self.turns.lock().iter_mut().find(|slot| slot.id == self.id) {
            slot.asking = asking;
            slot.show();
        }
        self.turns.changed.notify_all();
    }
}

fn is_blocked(slots: &[Slot], id: u64) -> bool {
    let Some(place) = slots.iter().position(|slot| slot.id == id) else {
        return false;
    };
    let (before, own) = (&slots[..place], &slots[place]);
    before
        .iter()
        .any(|slot| slot.is_active() && slot.disks.iter().any(|disk| own.disks.contains(disk)))
        || own.ticket.as_ref().is_some_and(Ticket::is_blocked)
}

impl Turns {
    pub fn shared(folder: Option<PathBuf>) -> Self {
        Self {
            queue: folder.map(Queue::within),
            ..Self::default()
        }
    }

    pub fn refresh(&self) {
        self.lock().iter_mut().for_each(Slot::show);
        self.changed.notify_all();
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Slot>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn take(
        &self,
        id: u64,
        disks: Vec<String>,
        control: &Control,
        hurried: impl Fn() -> bool,
        waits: impl Fn(bool),
    ) -> Turn<'_> {
        let mut slots = self.lock();
        slots.push(Slot {
            id,
            ticket: self.queue.as_ref().and_then(|queue| queue.draw(&disks)),
            disks,
            control: control.clone(),
            asking: false,
        });
        let turn = Turn { turns: self, id };
        let mut waited = false;
        while is_blocked(&slots, id) {
            if !waited {
                waited = true;
                waits(true);
            }
            slots = self
                .changed
                .wait_timeout(slots, GLANCE)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            if control.is_cancelled() || hurried() {
                break;
            }
        }
        drop(slots);
        if waited {
            waits(false);
        }
        turn
    }
}

fn parent(path: &Path) -> &Path {
    path.parent().unwrap_or(Path::new("/"))
}

fn written(spec: &JobSpec) -> Option<(Vec<&Path>, &Path, bool)> {
    if let Some((sources, folder)) = spec.copied() {
        return match spec {
            JobSpec::Transfer { action, .. } | JobSpec::GoOn { action, .. }
                if *action != DropAction::Link =>
            {
                Some((sources, folder, *action == DropAction::Move))
            }
            JobSpec::FillIn { .. } => Some((sources, folder, false)),
            _ => None,
        };
    }
    Some(match spec {
        JobSpec::Duplicate(sources) => (
            sources.iter().map(PathBuf::as_path).collect(),
            parent(sources.first()?),
            false,
        ),
        JobSpec::Unpack {
            purpose: Purpose::Folder(folder),
            ..
        } => (Vec::new(), folder, false),
        spec => (Vec::new(), packed(spec)?, false),
    })
}

pub fn packed(spec: &JobSpec) -> Option<&Path> {
    match spec {
        JobSpec::Extract {
            archive,
            destination,
            ..
        } => Some(match destination {
            Destination::Folder(folder) => folder,
            Destination::Here | Destination::OwnFolder => parent(archive),
        }),
        JobSpec::Compress { target, .. } => Some(parent(target)),
        JobSpec::Download { folder, .. } => Some(folder),
        _ => None,
    }
}

pub fn disks(spec: &JobSpec, mode: OneAtATime, env: &Env) -> Vec<String> {
    let Some((sources, folder, moves)) = written(spec) else {
        return Vec::new();
    };
    if mode == OneAtATime::Never {
        return Vec::new();
    }
    let Some(target) = env.drives.place(folder) else {
        return Vec::new();
    };
    if mode == OneAtATime::Auto && !target.rotational && !target.removable {
        return Vec::new();
    }
    let light = |source: &Place| {
        if moves {
            target.is_same(source)
        } else {
            target.clones_from(source)
        }
    };
    let mut folders: Vec<&Path> = sources.iter().map(|source| parent(source)).collect();
    folders.sort_unstable();
    folders.dedup();
    let writes = folders.is_empty()
        || folders.iter().any(|folder| {
            env.drives
                .place(folder)
                .is_none_or(|source| !light(&source))
        });
    if !writes {
        return Vec::new();
    }
    if target.disks.is_empty() {
        vec![target.id]
    } else {
        target.disks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, channel};
    use std::thread;
    use std::time::Instant;

    const PATIENCE: Duration = Duration::from_secs(20);

    struct Worker {
        control: Control,
        hurry: Arc<AtomicBool>,
        started: Receiver<bool>,
    }

    fn worker(turns: &Arc<Turns>, id: u64, disk: &str) -> Worker {
        let (sender, started) = channel();
        let control = Control::new();
        let hurry = Arc::new(AtomicBool::new(false));
        let (turns, disks) = (turns.clone(), vec![disk.to_string()]);
        let (held, hurried) = (control.clone(), hurry.clone());
        thread::spawn(move || {
            let waits = |waits| {
                if waits {
                    let _ = sender.send(false);
                }
            };
            let turn = turns.take(id, disks, &held, || hurried.load(Ordering::SeqCst), waits);
            let _ = sender.send(true);
            while !held.is_cancelled() {
                thread::sleep(Duration::from_millis(1));
            }
            drop(turn);
        });
        Worker {
            control,
            hurry,
            started,
        }
    }

    impl Worker {
        fn runs(&self) -> bool {
            self.started.recv_timeout(PATIENCE).unwrap()
        }

        fn still_waits(&self) -> bool {
            self.started.recv_timeout(GLANCE * 3).is_err()
        }
    }

    #[test]
    fn jobs_on_one_disk_wait_and_others_do_not() {
        let turns = Arc::new(Turns::default());
        let first = worker(&turns, 1, "sda");
        assert!(first.runs());
        let second = worker(&turns, 2, "sda");
        assert!(!second.runs());
        let third = worker(&turns, 3, "sda");
        assert!(!third.runs());
        let other = worker(&turns, 4, "sdb");
        assert!(other.runs());
        assert!(second.still_waits());
        first.control.cancel();
        assert!(second.runs());
        assert!(third.still_waits());
        second.control.cancel();
        assert!(third.runs());
        third.control.cancel();
        other.control.cancel();
    }

    #[test]
    fn a_waiting_job_can_be_started_or_cancelled() {
        let turns = Arc::new(Turns::default());
        let first = worker(&turns, 1, "sda");
        assert!(first.runs());
        let second = worker(&turns, 2, "sda");
        assert!(!second.runs());
        second.hurry.store(true, Ordering::SeqCst);
        assert!(second.runs());
        let third = worker(&turns, 3, "sda");
        assert!(!third.runs());
        third.control.cancel();
        assert!(third.runs());
        first.control.cancel();
        second.control.cancel();
    }

    #[test]
    fn a_paused_job_lets_the_next_one_go() {
        let turns = Arc::new(Turns::default());
        let first = worker(&turns, 1, "sda");
        assert!(first.runs());
        let second = worker(&turns, 2, "sda");
        assert!(!second.runs());
        first.control.pause();
        assert!(second.runs());
        first.control.cancel();
        second.control.cancel();
    }

    #[test]
    fn a_job_that_asks_lets_the_next_one_go() {
        let turns = Turns::default();
        let control = Control::new();
        let own = || vec!["sda".to_string()];
        let first = turns.take(1, own(), &control, || false, |_| {});
        first.asking(true);
        let started = Instant::now();
        let second = turns.take(2, own(), &control, || started.elapsed() > PATIENCE, |_| {});
        assert!(started.elapsed() < PATIENCE);
        first.asking(false);
        drop((first, second));
        assert!(turns.lock().is_empty());
    }
}
