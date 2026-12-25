use std::io;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_data_device::WlDataDevice;
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::WlDataOffer;
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_pointer::{self, ButtonState, WlPointer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::{self, Capability, WlSeat};
use wayland_client::protocol::wl_shm::WlShm;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1;
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1;
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1;
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

use crate::incoming::{Drag, Dropped};
use crate::outgoing::Outgoing;
use crate::selection::Sources;
use crate::transfer::{Progress, Reader, Writer};
use crate::worker::{Command, EventHandler, Payload};
use crate::{Error, Event, Incoming, SharedIncoming};

pub const URI_LIST: &str = "text/uri-list";
pub const TEXT_UTF8: &str = "text/plain;charset=utf-8";
pub const TEXT_X11: &str = "UTF8_STRING";
pub const TEXT_PLAIN: &str = "text/plain";

pub struct State {
    pub queue: QueueHandle<Self>,
    pub compositor: Option<WlCompositor>,
    pub shm: Option<WlShm>,
    pub manager: Option<WlDataDeviceManager>,
    pub primary_manager: Option<ZwpPrimarySelectionDeviceManagerV1>,
    pub activation: Option<XdgActivationV1>,
    pub seats: Vec<Seat>,
    pub windows: Vec<Window>,
    pub outgoing: Vec<Outgoing>,
    pub sources: Sources,
    pub readers: Vec<(Reader, Purpose)>,
    pub writers: Vec<Writer>,
    pub input_seat: Option<u32>,
}

pub struct Window {
    pub id: u64,
    pub surface: WlSurface,
    pub events: EventHandler,
    pub incoming: SharedIncoming,
}

pub struct Seat {
    pub name: u32,
    pub seat: WlSeat,
    pub pointer: Option<WlPointer>,
    pub keyboard: Option<WlKeyboard>,
    pub device: Option<WlDataDevice>,
    pub primary_device: Option<ZwpPrimarySelectionDeviceV1>,
    pub pointer_surface: Option<WlSurface>,
    pub held: Vec<u32>,
    pub press: Option<Press>,
    pub serial: u32,
    pub focused: bool,
    pub announced: Option<WlDataOffer>,
    pub drag: Option<Drag>,
    pub selection: Option<WlDataOffer>,
    pub primary_announced: Option<ZwpPrimarySelectionOfferV1>,
    pub primary_selection: Option<ZwpPrimarySelectionOfferV1>,
}

pub struct Press {
    pub serial: u32,
    pub surface: WlSurface,
}

pub enum Purpose {
    Drop(Dropped),
    List(WlDataOffer),
    Clipboard {
        mime: String,
        reply: Sender<io::Result<String>>,
    },
}

#[derive(Default)]
pub struct OfferData(Mutex<Offer>);

#[derive(Default)]
pub struct Offer {
    pub mimes: Vec<String>,
    pub source_actions: Option<DndAction>,
    pub action: Option<DndAction>,
    pub asked: bool,
    pub unasked: bool,
}

impl OfferData {
    pub fn lock(&self) -> MutexGuard<'_, Offer> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Offer {
    pub fn find(&self, wanted: &str) -> Option<String> {
        self.mimes
            .iter()
            .find(|mime| mime.eq_ignore_ascii_case(wanted))
            .cloned()
    }

    pub fn find_text(&self) -> Option<String> {
        [TEXT_UTF8, TEXT_X11, TEXT_PLAIN]
            .iter()
            .find_map(|mime| self.find(mime))
    }
}

pub enum SourceData {
    Drag(Payload),
    Clipboard(Arc<[u8]>),
}

impl SourceData {
    pub fn content(&self, mime: &str) -> Option<Arc<[u8]>> {
        match (self, mime) {
            (Self::Drag(payload), URI_LIST) => Some(payload.uris.clone()),
            (Self::Drag(payload), TEXT_UTF8) => Some(payload.text.clone()),
            (Self::Clipboard(text), TEXT_UTF8 | TEXT_X11 | TEXT_PLAIN) => Some(text.clone()),
            _ => None,
        }
    }
}

impl Seat {
    fn new(name: u32, seat: WlSeat) -> Self {
        Self {
            name,
            seat,
            pointer: None,
            keyboard: None,
            device: None,
            primary_device: None,
            pointer_surface: None,
            held: Vec::new(),
            press: None,
            serial: 0,
            focused: false,
            announced: None,
            drag: None,
            selection: None,
            primary_announced: None,
            primary_selection: None,
        }
    }

    fn release_pointer(&mut self) {
        self.held.clear();
        self.press = None;
        self.pointer_surface = None;
        if let Some(pointer) = self.pointer.take()
            && pointer.version() >= 3
        {
            pointer.release();
        }
    }

    fn release_keyboard(&mut self) {
        self.focused = false;
        if let Some(keyboard) = self.keyboard.take()
            && keyboard.version() >= 3
        {
            keyboard.release();
        }
    }

    fn release(mut self) {
        self.release_pointer();
        self.release_keyboard();
        let drag = self.drag.take().map(|drag| drag.offer);
        let offers = [drag, self.announced.take(), self.selection.take()];
        for offer in offers.into_iter().flatten() {
            offer.destroy();
        }
        let offers = [self.primary_announced.take(), self.primary_selection.take()];
        for offer in offers.into_iter().flatten() {
            offer.destroy();
        }
        if let Some(device) = self.device.take()
            && device.version() >= 2
        {
            device.release();
        }
        if let Some(device) = self.primary_device.take() {
            device.destroy();
        }
        if self.seat.version() >= 5 {
            self.seat.release();
        }
    }
}

impl State {
    pub fn new(queue: QueueHandle<Self>) -> Self {
        Self {
            queue,
            compositor: None,
            shm: None,
            manager: None,
            primary_manager: None,
            activation: None,
            seats: Vec::new(),
            windows: Vec::new(),
            outgoing: Vec::new(),
            sources: Sources::default(),
            readers: Vec::new(),
            writers: Vec::new(),
            input_seat: None,
        }
    }

    pub fn seat(&mut self, name: u32) -> Option<&mut Seat> {
        self.seats.iter_mut().find(|seat| seat.name == name)
    }

    pub fn emit(&self, window: Option<u64>, event: Event) {
        if let Some(window) = self.windows.iter().find(|entry| Some(entry.id) == window) {
            (window.events)(event);
        }
    }

    pub fn set_incoming(&self, window: Option<u64>, incoming: Option<Incoming>) {
        if let Some(window) = self.windows.iter().find(|entry| Some(entry.id) == window) {
            *window
                .incoming
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = incoming;
        }
    }

    pub fn handle(&mut self, command: Command) {
        match command {
            Command::AddWindow {
                id,
                surface,
                events,
                incoming,
                reply,
            } => {
                let supported = self.manager.is_some();
                if supported {
                    self.windows.push(Window {
                        id,
                        surface,
                        events,
                        incoming,
                    });
                }
                let _ = reply.send(supported.then_some(()).ok_or(Error::Unsupported));
            }
            Command::RemoveWindow { id, reply } => {
                self.set_target(id, None);
                self.windows.retain(|window| window.id != id);
                let _ = reply.send(());
            }
            Command::Start { id, request, reply } => {
                let _ = reply.send(self.start_drag(id, request));
            }
            Command::SetTarget { id, accept } => self.set_target(id, accept),
            Command::Activate { id, token } => {
                let window = self.windows.iter().find(|window| window.id == id);
                if let (Some(activation), Some(window)) = (&self.activation, window)
                    && !token.contains('\0')
                {
                    activation.activate(token, &window.surface);
                }
            }
            Command::Store { primary, text } => self.store(primary, text),
            Command::Load { primary, reply } => self.load(primary, reply),
            Command::Exit => {}
        }
    }

    pub fn next_deadline(&self) -> Option<Instant> {
        let readers = self.readers.iter().map(|(reader, _)| reader.deadline());
        let writers = self.writers.iter().map(Writer::deadline);
        let motions = self
            .seats
            .iter()
            .filter_map(|seat| seat.drag.as_ref()?.motion_due());
        readers.chain(writers).chain(motions).min()
    }

    pub fn expire(&mut self, now: Instant) {
        self.writers.retain(|writer| writer.deadline() > now);
        let expired: Vec<_> = self
            .readers
            .extract_if(.., |(reader, _)| reader.deadline() <= now)
            .collect();
        for (reader, purpose) in expired {
            drop(reader);
            self.finish_read(purpose, Err(io::ErrorKind::TimedOut.into()));
        }
        self.deliver_motion(now);
    }

    pub fn transfer(&mut self, ready: &[bool]) {
        let mut ready = ready.iter().copied();
        let readers = std::mem::take(&mut self.readers);
        for (mut reader, purpose) in readers {
            if !ready.next().unwrap_or(false) {
                self.readers.push((reader, purpose));
                continue;
            }
            let data = match reader.advance() {
                Ok(Progress::Pending) => {
                    self.readers.push((reader, purpose));
                    continue;
                }
                Ok(Progress::Done(data)) => Ok(data),
                Err(error) => Err(error),
            };
            drop(reader);
            self.finish_read(purpose, data);
        }
        self.writers.retain_mut(|writer| {
            !ready.next().unwrap_or(false) || matches!(writer.advance(), Ok(Progress::Pending))
        });
    }

    fn finish_read(&mut self, purpose: Purpose, data: io::Result<Vec<u8>>) {
        match purpose {
            Purpose::Drop(dropped) => self.finish_drop(dropped, data.ok()),
            Purpose::List(offer) => self.finish_list(&offer, &data.unwrap_or_default()),
            Purpose::Clipboard { mime, reply } => {
                let _ = reply.send(data.map(|data| text_from(&mime, &data)));
            }
        }
    }

    pub fn release(&mut self) {
        for (_, purpose) in std::mem::take(&mut self.readers) {
            if let Purpose::Drop(dropped) = purpose {
                dropped.refuse();
            }
        }
        self.writers.clear();
        for outgoing in std::mem::take(&mut self.outgoing) {
            outgoing.destroy();
        }
        self.sources.destroy();
        for seat in std::mem::take(&mut self.seats) {
            seat.release();
        }
        if let Some(manager) = self.primary_manager.take() {
            manager.destroy();
        }
        if let Some(activation) = self.activation.take() {
            activation.destroy();
        }
        self.windows.clear();
    }

    fn bind(&mut self, registry: &WlRegistry, name: u32, interface: &str, version: u32) {
        let queue = &self.queue;
        if interface == WlCompositor::interface().name {
            self.compositor = Some(registry.bind(name, version.min(4), queue, ()));
        } else if interface == WlShm::interface().name {
            self.shm = Some(registry.bind(name, 1, queue, ()));
        } else if interface == WlDataDeviceManager::interface().name {
            self.manager = Some(registry.bind(name, version.min(3), queue, ()));
        } else if interface == ZwpPrimarySelectionDeviceManagerV1::interface().name {
            self.primary_manager = Some(registry.bind(name, 1, queue, ()));
        } else if interface == XdgActivationV1::interface().name {
            self.activation = Some(registry.bind(name, 1, queue, ()));
        } else if interface == WlSeat::interface().name {
            let seat = registry.bind(name, version.min(5), queue, name);
            self.seats.push(Seat::new(name, seat));
        } else {
            return;
        }
        for seat in &mut self.seats {
            if seat.device.is_none() {
                seat.device = self
                    .manager
                    .as_ref()
                    .map(|manager| manager.get_data_device(&seat.seat, queue, seat.name));
            }
            if seat.primary_device.is_none() {
                seat.primary_device = self
                    .primary_manager
                    .as_ref()
                    .map(|manager| manager.get_device(&seat.seat, queue, seat.name));
            }
        }
    }

    fn remove_seat(&mut self, name: u32) {
        if let Some(index) = self.seats.iter().position(|seat| seat.name == name) {
            self.end_hover(name);
            self.seats.remove(index).release();
        }
    }
}

pub fn text_from(mime: &str, data: &[u8]) -> String {
    let text = String::from_utf8_lossy(data);
    let text = text.trim_end_matches('\0');
    if mime == TEXT_X11 {
        return text.to_owned();
    }
    text.replace("\r\n", "\n").replace('\r', "\n")
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => state.bind(registry, name, &interface, version),
            wl_registry::Event::GlobalRemove { name } => state.remove_seat(name),
            _ => {}
        }
    }
}

impl Dispatch<WlSeat, u32> for State {
    fn event(
        state: &mut Self,
        proxy: &WlSeat,
        event: wl_seat::Event,
        name: &u32,
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        let wl_seat::Event::Capabilities { capabilities } = event else {
            return;
        };
        let capabilities = match capabilities {
            WEnum::Value(capabilities) => capabilities,
            WEnum::Unknown(bits) => Capability::from_bits_truncate(bits),
        };
        let Some(seat) = state.seat(*name) else {
            return;
        };
        if !capabilities.contains(Capability::Pointer) {
            seat.release_pointer();
        } else if seat.pointer.is_none() {
            seat.pointer = Some(proxy.get_pointer(queue, *name));
        }
        if !capabilities.contains(Capability::Keyboard) {
            seat.release_keyboard();
        } else if seat.keyboard.is_none() {
            seat.keyboard = Some(proxy.get_keyboard(queue, *name));
        }
    }
}

impl Dispatch<WlPointer, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(seat) = state.seat(*name) else {
            return;
        };
        match event {
            wl_pointer::Event::Enter { surface, .. } => {
                seat.held.clear();
                seat.press = None;
                seat.pointer_surface = Some(surface);
            }
            wl_pointer::Event::Leave { .. } => {
                seat.held.clear();
                seat.press = None;
                seat.pointer_surface = None;
            }
            wl_pointer::Event::Button {
                serial,
                button,
                state: WEnum::Value(button_state),
                ..
            } => {
                seat.serial = serial;
                if button_state == ButtonState::Released {
                    seat.held.retain(|held| *held != button);
                    if seat.held.is_empty() {
                        seat.press = None;
                    }
                } else {
                    let new_grab = seat.held.is_empty();
                    seat.held.push(button);
                    if new_grab {
                        seat.press = seat
                            .pointer_surface
                            .clone()
                            .map(|surface| Press { serial, surface });
                        state.drag_was_lost();
                    }
                }
                state.input_seat = Some(*name);
            }
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlKeyboard,
        event: wl_keyboard::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(seat) = state.seat(*name) else {
            return;
        };
        match event {
            wl_keyboard::Event::Enter { serial, .. } => {
                seat.serial = serial;
                seat.focused = true;
            }
            wl_keyboard::Event::Leave { .. } => seat.focused = false,
            wl_keyboard::Event::Key { serial, .. }
            | wl_keyboard::Event::Modifiers { serial, .. } => {
                seat.serial = serial;
                state.input_seat = Some(*name);
            }
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(State: WlCompositor);
wayland_client::delegate_noop!(State: WlDataDeviceManager);
wayland_client::delegate_noop!(State: ZwpPrimarySelectionDeviceManagerV1);
wayland_client::delegate_noop!(State: XdgActivationV1);
wayland_client::delegate_noop!(State: ignore WlShm);
wayland_client::delegate_noop!(State: ignore WlSurface);
wayland_client::delegate_noop!(State: wayland_client::protocol::wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(State: ignore wayland_client::protocol::wl_buffer::WlBuffer);
