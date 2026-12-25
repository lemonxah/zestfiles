#![deny(unsafe_code)]
#![allow(clippy::missing_safety_doc)]

mod error;
mod foreign;
mod incoming;
mod outgoing;
mod selection;
mod state;
mod transfer;
mod uri;
mod web;
mod worker;

#[cfg(test)]
mod mock;
#[cfg(test)]
mod tests;

use std::ffi::c_void;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

pub use error::Error;

use worker::{Command, DragRequest, Payload, Worker};

const REPLY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Action {
    Copy,
    Move,
    Link,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Enter {
        x: f64,
        y: f64,
    },
    Motion {
        x: f64,
        y: f64,
    },
    Files {
        paths: Vec<PathBuf>,
        actions: Vec<Action>,
    },
    Leave,
    Drop {
        x: f64,
        y: f64,
        paths: Vec<PathBuf>,
        action: Action,
    },
    DropText {
        x: f64,
        y: f64,
        text: String,
    },
    DropLink {
        x: f64,
        y: f64,
        url: String,
        title: Option<String>,
    },
    DropData {
        x: f64,
        y: f64,
        mime: String,
        name: Option<String>,
        address: Option<String>,
        data: Vec<u8>,
    },
    SourceFinished {
        action: Option<Action>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Icon {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    pub files: bool,
    pub actions: Vec<Action>,
}

type SharedIncoming = Arc<Mutex<Option<Incoming>>>;

#[derive(Clone)]
pub struct DragAndDrop {
    window: Arc<Registration>,
}

struct Registration {
    id: u64,
    worker: Arc<Worker>,
    incoming: SharedIncoming,
}

impl DragAndDrop {
    #[allow(unsafe_code)]
    pub unsafe fn new(
        display: NonNull<c_void>,
        surface: NonNull<c_void>,
        events: impl Fn(Event) + Send + 'static,
    ) -> Result<Self, Error> {
        let worker = unsafe { Worker::for_display(display) }?;
        let surface = unsafe { foreign::surface(worker.connection(), surface) }?;
        let incoming = SharedIncoming::default();
        let id = worker.next_id();
        let window = Arc::new(Registration {
            id,
            worker,
            incoming: incoming.clone(),
        });
        let events = Box::new(events);
        window.worker.ask(|reply| Command::AddWindow {
            id,
            surface,
            events,
            incoming,
            reply,
        })??;
        Ok(Self { window })
    }

    #[allow(unsafe_code)]
    pub fn from_handles(
        window: &(impl HasWindowHandle + HasDisplayHandle + ?Sized),
        events: impl Fn(Event) + Send + 'static,
    ) -> Result<Self, Error> {
        let display = window
            .display_handle()
            .map_err(|_| Error::HandleUnavailable)?;
        let surface = window
            .window_handle()
            .map_err(|_| Error::HandleUnavailable)?;
        match (display.as_raw(), surface.as_raw()) {
            (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) => unsafe {
                Self::new(display.display, surface.surface, events)
            },
            _ => Err(Error::NotWayland),
        }
    }

    pub fn start(
        &self,
        paths: &[PathBuf],
        allowed: &[Action],
        icon: Option<Icon>,
    ) -> Result<(), Error> {
        if paths.is_empty() {
            return Err(Error::NothingToDrag);
        }
        if allowed.is_empty() {
            return Err(Error::NoActions);
        }
        if let Some(path) = paths.iter().find(|path| !path.is_absolute()) {
            return Err(Error::RelativePath(path.clone()));
        }
        if icon.as_ref().is_some_and(|icon| !icon.is_valid()) {
            return Err(Error::InvalidIcon);
        }
        let request = DragRequest {
            payload: Payload::files(paths),
            allowed: allowed.to_vec(),
            icon,
        };
        let id = self.window.id;
        self.window
            .worker
            .ask(|reply| Command::Start { id, request, reply })?
    }

    pub fn set_target(&self, accept: Option<Action>) {
        self.window.worker.send(Command::SetTarget {
            id: self.window.id,
            accept,
        });
    }

    pub fn activate(&self, token: String) {
        self.window.worker.send(Command::Activate {
            id: self.window.id,
            token,
        });
    }

    pub fn incoming(&self) -> Option<Incoming> {
        self.window
            .incoming
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl fmt::Debug for DragAndDrop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DragAndDrop")
            .field("window", &self.window.id)
            .finish_non_exhaustive()
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        let (reply, removed) = mpsc::channel();
        self.worker
            .send(Command::RemoveWindow { id: self.id, reply });
        if !self.worker.is_current() {
            let _ = wait(&removed);
        }
    }
}

impl Icon {
    const MAX_SIDE: u32 = 4096;

    fn is_valid(&self) -> bool {
        let side = 1..=Self::MAX_SIDE;
        side.contains(&self.width)
            && side.contains(&self.height)
            && self.rgba.len() as u64 == u64::from(self.width) * u64::from(self.height) * 4
    }

    fn premultiplied(&self) -> Vec<u8> {
        self.rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| {
                let alpha = u32::from(pixel[3]);
                let scale = |channel: u8| ((u32::from(channel) * alpha + 127) / 255) as u8;
                [scale(pixel[2]), scale(pixel[1]), scale(pixel[0]), pixel[3]]
            })
            .collect()
    }
}

pub struct Clipboard {
    worker: Option<Arc<Worker>>,
}

impl Clipboard {
    #[allow(unsafe_code)]
    pub unsafe fn new(display: *mut c_void) -> Self {
        let worker =
            NonNull::new(display).and_then(|display| unsafe { Worker::for_display(display) }.ok());
        Self { worker }
    }

    pub fn load(&self) -> io::Result<String> {
        self.read(false)
    }

    pub fn store<T: Into<String>>(&self, text: T) {
        self.write(false, text.into());
    }

    pub fn load_primary(&self) -> io::Result<String> {
        self.read(true)
    }

    pub fn store_primary<T: Into<String>>(&self, text: T) {
        self.write(true, text.into());
    }

    fn read(&self, primary: bool) -> io::Result<String> {
        let worker = self
            .worker
            .as_ref()
            .ok_or_else(|| io::Error::other(Error::Closed))?;
        worker
            .ask(|reply| Command::Load { primary, reply })
            .map_err(io::Error::other)?
    }

    fn write(&self, primary: bool, text: String) {
        if let Some(worker) = &self.worker {
            worker.send(Command::Store { primary, text });
        }
    }
}

fn wait<T>(answer: &mpsc::Receiver<T>) -> Result<T, Error> {
    answer
        .recv_timeout(REPLY_TIMEOUT)
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => Error::Timeout,
            mpsc::RecvTimeoutError::Disconnected => Error::Closed,
        })
}
