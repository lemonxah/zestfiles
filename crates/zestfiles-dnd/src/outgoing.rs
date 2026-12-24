use std::fs::File;
use std::io::Write;
use std::os::fd::{AsFd, OwnedFd};

use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_client::protocol::wl_data_source::{self, WlDataSource};
use wayland_client::protocol::wl_shm::Format;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};

use crate::incoming::{from_wire, known_bits};
use crate::state::{SourceData, State, TEXT_UTF8, URI_LIST};
use crate::transfer::Writer;
use crate::worker::DragRequest;
use crate::{Action, Error, Event, Icon};

pub struct Outgoing {
    window: u64,
    source: WlDataSource,
    icon: Option<IconSurface>,
    assumed: Action,
    chosen: Option<Action>,
    own: Option<Action>,
    dropped: bool,
    reported: bool,
}

struct IconSurface {
    surface: WlSurface,
    buffer: WlBuffer,
    width: i32,
    height: i32,
}

impl Outgoing {
    pub fn is_active(&self) -> bool {
        !self.reported && !self.dropped
    }

    fn action(&self) -> Action {
        self.own.or(self.chosen).unwrap_or(self.assumed)
    }

    pub fn destroy(self) {
        self.source.destroy();
        if let Some(icon) = self.icon {
            icon.surface.destroy();
            icon.buffer.destroy();
        }
    }
}

impl IconSurface {
    fn show(&self) {
        self.surface.attach(Some(&self.buffer), 0, 0);
        if self.surface.version() >= 4 {
            self.surface.damage_buffer(0, 0, self.width, self.height);
        } else {
            self.surface.damage(0, 0, self.width, self.height);
        }
        self.surface.commit();
    }
}

impl State {
    pub fn start_drag(&mut self, window: u64, request: DragRequest) -> Result<(), Error> {
        let origin = self
            .windows
            .iter()
            .find(|entry| entry.id == window)
            .map(|entry| entry.surface.clone())
            .filter(Proxy::is_alive)
            .ok_or(Error::InvalidSurface)?;
        let manager = self.manager.clone().ok_or(Error::Unsupported)?;
        let (device, serial) = self
            .seats
            .iter()
            .find_map(|seat| {
                let press = seat.press.as_ref()?;
                (press.surface == origin).then_some((seat.device.clone(), press.serial))
            })
            .ok_or(Error::NoButtonHeld)?;
        let device = device.ok_or(Error::Unsupported)?;

        self.retire_drag();
        let source = manager.create_data_source(&self.queue, SourceData::Drag(request.payload));
        source.offer(URI_LIST.into());
        source.offer(TEXT_UTF8.into());
        let moves = request.allowed.contains(&Action::Move);
        let copies = request.allowed.iter().any(|action| *action != Action::Move);
        if source.version() >= 3 {
            let mut actions = DndAction::None;
            actions.set(DndAction::Copy, copies);
            actions.set(DndAction::Move, moves);
            source.set_actions(actions);
        }
        let icon = request.icon.and_then(|icon| self.icon_surface(&icon));
        let icon_surface = icon.as_ref().map(|icon| &icon.surface);
        device.start_drag(Some(&source), &origin, icon_surface, serial);
        if let Some(icon) = &icon {
            icon.show();
        }
        for seat in &mut self.seats {
            seat.press = None;
        }
        self.outgoing.push(Outgoing {
            window,
            source,
            icon,
            assumed: if copies { Action::Copy } else { Action::Move },
            chosen: None,
            own: None,
            dropped: false,
            reported: false,
        });
        Ok(())
    }

    fn icon_surface(&self, icon: &Icon) -> Option<IconSurface> {
        let compositor = self.compositor.as_ref()?;
        let shm = self.shm.as_ref()?;
        let width = i32::try_from(icon.width).ok()?;
        let height = i32::try_from(icon.height).ok()?;
        let pixels = icon.premultiplied();
        let size = i32::try_from(pixels.len()).ok()?;
        let memory = memfd_create("zestfiles-drag-icon", MemfdFlags::CLOEXEC).ok()?;
        let mut file = File::from(memory);
        file.write_all(&pixels).ok()?;
        let pool = shm.create_pool(file.as_fd(), size, &self.queue, ());
        let buffer = pool.create_buffer(
            0,
            width,
            height,
            width * 4,
            Format::Argb8888,
            &self.queue,
            (),
        );
        pool.destroy();
        Some(IconSurface {
            surface: compositor.create_surface(&self.queue, ()),
            buffer,
            width,
            height,
        })
    }

    pub fn dropped_on_ourselves(&mut self, action: Action) {
        if let Some(outgoing) = self.outgoing.iter_mut().find(|entry| !entry.reported) {
            outgoing.own = Some(action);
        }
    }

    pub fn drag_was_lost(&mut self) {
        if self.outgoing.iter().any(Outgoing::is_active) {
            self.retire_drag();
        }
    }

    fn retire_drag(&mut self) {
        let Some(outgoing) = self.outgoing.iter_mut().find(|entry| !entry.reported) else {
            return;
        };
        outgoing.reported = true;
        let window = outgoing.window;
        let action = outgoing.dropped.then(|| outgoing.action());
        self.emit(Some(window), Event::SourceFinished { action });
    }

    fn source_done(&mut self, source: &WlDataSource, success: bool) {
        let index = self
            .outgoing
            .iter()
            .position(|entry| entry.source == *source);
        let Some(index) = index else {
            self.sources.cancelled(source);
            return;
        };
        let outgoing = self.outgoing.remove(index);
        let report = !outgoing.reported;
        let window = outgoing.window;
        let action = success.then(|| outgoing.action());
        outgoing.destroy();
        if report {
            self.emit(Some(window), Event::SourceFinished { action });
        }
    }

    pub fn send_content(&mut self, data: &SourceData, mime: &str, fd: OwnedFd) {
        if let Some(content) = data.content(mime)
            && let Ok(writer) = Writer::new(fd, content)
        {
            self.writers.push(writer);
        }
    }
}

impl Dispatch<WlDataSource, SourceData> for State {
    fn event(
        state: &mut Self,
        source: &WlDataSource,
        event: wl_data_source::Event,
        data: &SourceData,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                state.send_content(data, &mime_type, fd);
            }
            wl_data_source::Event::Cancelled => state.source_done(source, false),
            wl_data_source::Event::DndFinished => state.source_done(source, true),
            wl_data_source::Event::DndDropPerformed => {
                for outgoing in &mut state.outgoing {
                    outgoing.dropped |= outgoing.source == *source;
                }
            }
            wl_data_source::Event::Action { dnd_action } => {
                for outgoing in &mut state.outgoing {
                    if outgoing.source == *source {
                        outgoing.chosen = from_wire(known_bits(dnd_action));
                    }
                }
            }
            _ => {}
        }
    }
}
