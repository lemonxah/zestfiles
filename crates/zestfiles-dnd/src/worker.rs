use std::ffi::c_void;
use std::io::{self, ErrorKind};
use std::os::fd::{AsFd, OwnedFd};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use wayland_client::backend::WaylandError;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, EventQueue};

use crate::state::State;
use crate::{Action, Error, Event, Icon, SharedIncoming, foreign, uri, wait};

pub static WORKERS: Mutex<Vec<(usize, Weak<Worker>)>> = Mutex::new(Vec::new());

pub fn find(workers: &[(usize, Weak<Worker>)], display: usize) -> Option<Arc<Worker>> {
    workers
        .iter()
        .filter(|(address, _)| *address == display)
        .filter_map(|(_, worker)| worker.upgrade())
        .find(|worker| worker.is_running())
}

pub type EventHandler = Box<dyn Fn(Event) + Send>;

pub enum Command {
    AddWindow {
        id: u64,
        surface: WlSurface,
        events: EventHandler,
        incoming: SharedIncoming,
        reply: Sender<Result<(), Error>>,
    },
    RemoveWindow {
        id: u64,
        reply: Sender<()>,
    },
    Start {
        id: u64,
        request: DragRequest,
        reply: Sender<Result<(), Error>>,
    },
    SetTarget {
        id: u64,
        accept: Option<Action>,
    },
    Activate {
        id: u64,
        token: String,
    },
    Store {
        primary: bool,
        text: String,
    },
    Load {
        primary: bool,
        reply: Sender<io::Result<String>>,
    },
    Exit,
}

pub struct DragRequest {
    pub payload: Payload,
    pub allowed: Vec<Action>,
    pub icon: Option<Icon>,
}

#[derive(Clone)]
pub struct Payload {
    pub uris: Arc<[u8]>,
    pub text: Arc<[u8]>,
}

impl Payload {
    pub fn files(paths: &[std::path::PathBuf]) -> Self {
        Self {
            uris: uri::encode(paths).into(),
            text: uri::plain(paths).into(),
        }
    }
}

pub struct Worker {
    connection: Connection,
    commands: Sender<Command>,
    wake: Arc<OwnedFd>,
    thread: Option<JoinHandle<()>>,
    next_id: AtomicU64,
}

impl Worker {
    #[allow(unsafe_code)]
    pub unsafe fn for_display(display: NonNull<c_void>) -> Result<Arc<Self>, Error> {
        let address = display.as_ptr() as usize;
        let mut workers = WORKERS.lock().unwrap_or_else(PoisonError::into_inner);
        workers.retain(|(_, worker)| worker.strong_count() > 0);
        if let Some(worker) = find(&workers, address) {
            return Ok(worker);
        }
        let connection = unsafe { foreign::connection(display) };
        let worker = Arc::new(Self::spawn(connection)?);
        workers.push((address, Arc::downgrade(&worker)));
        Ok(worker)
    }

    fn spawn(connection: Connection) -> Result<Self, Error> {
        let wake = Arc::new(
            eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK).map_err(io::Error::from)?,
        );
        let (commands, received) = mpsc::channel();
        let thread = thread::Builder::new().name("zestfiles-dnd".into()).spawn({
            let connection = connection.clone();
            let wake = wake.clone();
            move || run(&connection, &received, &wake)
        })?;
        Ok(Self {
            connection,
            commands,
            wake,
            thread: Some(thread),
            next_id: AtomicU64::new(0),
        })
    }

    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    #[cfg(test)]
    pub fn ended(&self) -> Weak<OwnedFd> {
        Arc::downgrade(&self.wake)
    }

    pub fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    fn is_running(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }

    pub fn is_current(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|thread| thread.thread().id() == thread::current().id())
    }

    pub fn send(&self, command: Command) {
        if self.commands.send(command).is_ok() {
            let _ = rustix::io::write(&*self.wake, &1u64.to_ne_bytes());
        }
    }

    pub fn ask<T>(&self, command: impl FnOnce(Sender<T>) -> Command) -> Result<T, Error> {
        if self.is_current() {
            return Err(Error::CalledFromCallback);
        }
        let (reply, answer) = mpsc::channel();
        self.send(command(reply));
        wait(&answer)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.send(Command::Exit);
        if !self.is_current()
            && let Some(thread) = self.thread.take()
        {
            let _ = thread.join();
        }
    }
}

struct Closed;

fn run(connection: &Connection, commands: &Receiver<Command>, wake: &OwnedFd) {
    let mut queue = connection.new_event_queue();
    let mut state = State::new(queue.handle());
    let _registry = connection.display().get_registry(&queue.handle(), ());
    let ready = queue
        .roundtrip(&mut state)
        .and_then(|_| queue.roundtrip(&mut state));
    if ready.is_ok() {
        while let Ok(true) = step(connection, &mut queue, &mut state, commands, wake) {}
    }
    shut_down(connection, &mut queue, &mut state);
}

fn shut_down(connection: &Connection, queue: &mut EventQueue<State>, state: &mut State) {
    let no_reads = loop {
        let _ = queue.dispatch_pending(state);
        let guard = queue.prepare_read();
        if guard.is_some() || connection.backend().last_error().is_some() {
            break guard;
        }
    };
    state.release();
    drop(no_reads);
    let _ = connection.flush();
}

fn step(
    connection: &Connection,
    queue: &mut EventQueue<State>,
    state: &mut State,
    commands: &Receiver<Command>,
    wake: &OwnedFd,
) -> Result<bool, Closed> {
    queue.dispatch_pending(state).map_err(|_| Closed)?;
    loop {
        match commands.try_recv() {
            Ok(Command::Exit) | Err(TryRecvError::Disconnected) => return Ok(false),
            Ok(command) => state.handle(command),
            Err(TryRecvError::Empty) => break,
        }
    }
    state.expire(Instant::now());
    let blocked = unless_blocked(connection.flush())?.is_none();
    let Some(guard) = queue.prepare_read() else {
        return Ok(true);
    };

    let display_events = if blocked {
        PollFlags::IN | PollFlags::OUT
    } else {
        PollFlags::IN
    };
    let display = guard.connection_fd();
    let mut fds = vec![
        PollFd::from_borrowed_fd(display, display_events),
        PollFd::new(wake, PollFlags::IN),
    ];
    let transfers = fds.len();
    let readers = state.readers.iter().map(|(reader, _)| reader.as_fd());
    fds.extend(readers.map(|fd| PollFd::from_borrowed_fd(fd, PollFlags::IN)));
    let writers = state.writers.iter().map(AsFd::as_fd);
    fds.extend(writers.map(|fd| PollFd::from_borrowed_fd(fd, PollFlags::OUT)));

    let timeout = state.next_deadline().map(|deadline| {
        let left = deadline.saturating_duration_since(Instant::now());
        Timespec::try_from(left + Duration::from_millis(1)).unwrap_or(Timespec {
            tv_sec: 1,
            tv_nsec: 0,
        })
    });
    match poll(&mut fds, timeout.as_ref()) {
        Ok(_) | Err(rustix::io::Errno::INTR) => {}
        Err(_) => return Err(Closed),
    }
    let ready: Vec<bool> = fds.iter().map(|fd| !fd.revents().is_empty()).collect();
    let readable = !(fds[0].revents() - PollFlags::OUT).is_empty();
    drop(fds);

    if readable {
        unless_blocked(guard.read())?;
    } else {
        drop(guard);
    }
    if ready[1] {
        let _ = rustix::io::read(wake, &mut [0u8; 8]);
    }
    state.transfer(&ready[transfers..]);
    Ok(true)
}

fn unless_blocked<T>(result: Result<T, WaylandError>) -> Result<Option<T>, Closed> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(WaylandError::Io(error)) if error.kind() == ErrorKind::WouldBlock => Ok(None),
        Err(_) => Err(Closed),
    }
}
