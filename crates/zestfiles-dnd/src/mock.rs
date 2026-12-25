use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::FileExt;
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::pipe::{PipeFlags, pipe_with};
use wayland_protocols::wp::primary_selection::zv1::server::{
    zwp_primary_selection_device_manager_v1::{
        self as primary_manager, ZwpPrimarySelectionDeviceManagerV1,
    },
    zwp_primary_selection_device_v1::{self as primary_device, ZwpPrimarySelectionDeviceV1},
    zwp_primary_selection_offer_v1::{self as primary_offer, ZwpPrimarySelectionOfferV1},
    zwp_primary_selection_source_v1::{self as primary_source, ZwpPrimarySelectionSourceV1},
};
use wayland_protocols::xdg::activation::v1::server::xdg_activation_v1::{
    self as activation, XdgActivationV1,
};
use wayland_server::backend::{ClientData, ClientId, GlobalId};
use wayland_server::protocol::{
    wl_buffer::{self, WlBuffer},
    wl_compositor::{self, WlCompositor},
    wl_data_device::{self, WlDataDevice},
    wl_data_device_manager::{self, DndAction, WlDataDeviceManager},
    wl_data_offer::{self, WlDataOffer},
    wl_data_source::{self, WlDataSource},
    wl_keyboard::{self, WlKeyboard},
    wl_pointer::{self, ButtonState, WlPointer},
    wl_seat::{self, Capability, WlSeat},
    wl_shm::{self, WlShm},
    wl_shm_pool::{self, WlShmPool},
    wl_surface::{self, WlSurface},
};
use wayland_server::{
    Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

pub const DEADLINE: Duration = Duration::from_secs(10);
pub const LEFT: u32 = 0x110;
pub const RIGHT: u32 = 0x111;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Strict,
    Hyprland,
}

#[derive(Debug, Clone, Copy)]
pub struct Globals {
    pub data_device: Option<u32>,
    pub primary: bool,
    pub activation: bool,
    pub compositor: u32,
    pub shm: bool,
}

impl Default for Globals {
    fn default() -> Self {
        Self {
            data_device: Some(3),
            primary: true,
            activation: true,
            compositor: 6,
            shm: true,
        }
    }
}

type Job = Box<dyn FnOnce(&mut Compositor) + Send>;

pub struct Server {
    jobs: Option<Sender<Job>>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(style: Style, globals: Globals) -> (Self, UnixStream) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (jobs, received) = mpsc::channel::<Job>();
        let thread = thread::spawn(move || serve(style, globals, ours, &received));
        let server = Self {
            jobs: Some(jobs),
            thread: Some(thread),
        };
        (server, theirs)
    }

    pub fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce(&mut Compositor) -> T + Send + 'static,
    ) -> T {
        let (reply, answer) = mpsc::channel();
        self.jobs
            .as_ref()
            .unwrap()
            .send(Box::new(move |compositor| {
                let _ = reply.send(job(compositor));
            }))
            .unwrap();
        answer.recv_timeout(DEADLINE).unwrap()
    }

    pub fn wait<T: Send + 'static>(
        &self,
        what: &str,
        check: impl Fn(&mut Compositor) -> Option<T> + Send + Sync + 'static,
    ) -> T {
        let check = Arc::new(check);
        let started = Instant::now();
        while started.elapsed() < DEADLINE {
            let check = check.clone();
            if let Some(value) = self.run(move |compositor| check(compositor)) {
                return value;
            }
            thread::sleep(Duration::from_millis(1));
        }
        panic!("the compositor never saw: {what}");
    }

    pub fn wait_until(
        &self,
        what: &str,
        check: impl Fn(&mut Compositor) -> bool + Send + Sync + 'static,
    ) {
        self.wait(what, move |compositor| check(compositor).then_some(()));
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let result = thread.join();
            if !thread::panicking() {
                result.unwrap();
            }
        }
    }
}

struct Peer;

impl ClientData for Peer {}

fn serve(style: Style, globals: Globals, stream: UnixStream, jobs: &Receiver<Job>) {
    let mut display = Display::<Compositor>::new().unwrap();
    let mut handle = display.handle();
    if globals.compositor > 0 {
        handle.create_global::<Compositor, WlCompositor, ()>(globals.compositor, ());
    }
    if globals.shm {
        handle.create_global::<Compositor, WlShm, ()>(1, ());
    }
    let seat = handle.create_global::<Compositor, WlSeat, ()>(7, ());
    if let Some(version) = globals.data_device {
        handle.create_global::<Compositor, WlDataDeviceManager, ()>(version, ());
    }
    if globals.primary {
        handle.create_global::<Compositor, ZwpPrimarySelectionDeviceManagerV1, ()>(1, ());
    }
    if globals.activation {
        handle.create_global::<Compositor, XdgActivationV1, ()>(1, ());
    }
    handle.insert_client(stream, Arc::new(Peer)).unwrap();
    let mut compositor = Compositor {
        style,
        handle: display.handle(),
        seat_global: seat,
        serial: 100,
        surfaces: Vec::new(),
        seats: Vec::new(),
        pointers: Vec::new(),
        keyboards: Vec::new(),
        devices: Vec::new(),
        primary_devices: Vec::new(),
        sources: Vec::new(),
        press_serials: Vec::new(),
        capabilities: Capability::Pointer | Capability::Keyboard,
        drag: None,
        starts: Vec::new(),
        icons: HashMap::new(),
        selection: None,
        primary: None,
        selection_offers: Vec::new(),
        drag_offers: Vec::new(),
        focused: false,
        released_devices: 0,
        released_seats: 0,
        activations: Vec::new(),
    };
    loop {
        loop {
            match jobs.try_recv() {
                Ok(job) => job(&mut compositor),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }
        let _ = display.dispatch_clients(&mut compositor);
        let _ = display.flush_clients();
        thread::sleep(Duration::from_micros(300));
    }
}

pub struct Compositor {
    style: Style,
    handle: DisplayHandle,
    seat_global: GlobalId,
    serial: u32,
    pub surfaces: Vec<WlSurface>,
    pub seats: Vec<WlSeat>,
    pub pointers: Vec<WlPointer>,
    pub keyboards: Vec<WlKeyboard>,
    pub devices: Vec<WlDataDevice>,
    pub primary_devices: Vec<ZwpPrimarySelectionDeviceV1>,
    pub sources: Vec<WlDataSource>,
    press_serials: Vec<(WlSeat, u32)>,
    capabilities: Capability,
    pub drag: Option<ServerDrag>,
    pub starts: Vec<StartedDrag>,
    pub icons: HashMap<u32, IconContent>,
    pub selection: Option<Origin>,
    pub primary: Option<ZwpPrimarySelectionSourceV1>,
    selection_offers: Vec<WlDataOffer>,
    pub drag_offers: Vec<WlDataOffer>,
    focused: bool,
    pub released_devices: usize,
    pub released_seats: usize,
    pub activations: Vec<(String, usize)>,
}

#[derive(Debug, Clone)]
pub struct StartedDrag {
    pub serial: u32,
    pub valid_serial: bool,
    pub origin: u32,
    pub icon: Option<u32>,
    pub mimes: Vec<String>,
    pub actions: Option<DndAction>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconContent {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub pixels: Vec<u8>,
}

pub struct ServerDrag {
    pub origin: Origin,
    pub icon: Option<WlSurface>,
    focus: Option<WlSurface>,
}

#[derive(Clone)]
pub enum Origin {
    Client(WlDataSource),
    External(External),
}

#[derive(Clone)]
pub struct External(Arc<Mutex<ExternalState>>);

pub struct ExternalState {
    pub mimes: Vec<(String, Reply)>,
    pub actions: Option<DndAction>,
    pub log: Vec<String>,
    kept: Vec<OwnedFd>,
}

#[derive(Clone)]
pub enum Reply {
    Bytes(Arc<[u8]>),
    Nothing,
    Silence,
}

#[derive(Default)]
pub struct SourceInfo {
    mimes: Vec<String>,
    actions: Option<DndAction>,
}

pub struct OfferInfo {
    origin: Origin,
    drag: bool,
    state: Mutex<OfferState>,
}

#[derive(Debug, Clone, Default)]
pub struct OfferState {
    pub accepted: Option<String>,
    pub accept_serial: Option<u32>,
    pub received: Vec<String>,
    pub wanted: Option<(DndAction, DndAction)>,
    pub action: Option<DndAction>,
    pub dropped: bool,
    pub finished: bool,
    pub dead: bool,
}

pub struct BufferInfo {
    file: Arc<File>,
    offset: i32,
    width: i32,
    height: i32,
    stride: i32,
}

#[derive(Default)]
pub struct SurfaceInfo(Mutex<Option<WlBuffer>>);

impl External {
    pub fn new(mimes: &[(&str, Reply)], actions: Option<DndAction>) -> Self {
        Self(Arc::new(Mutex::new(ExternalState {
            mimes: mimes
                .iter()
                .map(|(mime, reply)| ((*mime).to_owned(), reply.clone()))
                .collect(),
            actions,
            log: Vec::new(),
            kept: Vec::new(),
        })))
    }

    pub fn files(list: &[u8], actions: DndAction) -> Self {
        Self::new(
            &[("text/uri-list", Reply::Bytes(Arc::from(list)))],
            Some(actions),
        )
    }

    pub fn state(&self) -> MutexGuard<'_, ExternalState> {
        self.0.lock().unwrap()
    }

    pub fn has(&self, entry: &str) -> bool {
        self.state().log.iter().any(|line| line == entry)
    }

    pub fn answer_late(&self, bytes: &[u8]) {
        for pipe in self.state().kept.drain(..) {
            let _ = rustix::io::write(&pipe, bytes);
        }
    }

    pub fn silent_pipes_are_closed(&self) -> bool {
        let state = self.state();
        !state.kept.is_empty()
            && state
                .kept
                .iter()
                .all(|pipe| rustix::io::write(pipe, b"late") == Err(rustix::io::Errno::PIPE))
    }

    fn note(&self, entry: impl Into<String>) {
        self.state().log.push(entry.into());
    }

    fn send(&self, mime: &str, fd: OwnedFd) {
        self.note(format!("send:{mime}"));
        let mut state = self.state();
        let reply = state
            .mimes
            .iter()
            .find(|(offered, _)| offered == mime)
            .map(|(_, reply)| reply.clone());
        match reply {
            Some(Reply::Bytes(bytes)) => {
                thread::spawn(move || {
                    let _ = File::from(fd).write_all(&bytes);
                });
            }
            Some(Reply::Silence) => state.kept.push(fd),
            Some(Reply::Nothing) | None => {}
        }
    }
}

fn source_info(source: &WlDataSource) -> MutexGuard<'_, SourceInfo> {
    source.data::<Mutex<SourceInfo>>().unwrap().lock().unwrap()
}

impl Origin {
    fn mimes(&self) -> Vec<String> {
        match self {
            Self::Client(source) => source_info(source).mimes.clone(),
            Self::External(source) => {
                let state = source.state();
                state.mimes.iter().map(|(mime, _)| mime.clone()).collect()
            }
        }
    }

    fn actions(&self) -> Option<DndAction> {
        match self {
            Self::Client(source) => source_info(source).actions,
            Self::External(source) => source.state().actions,
        }
    }

    fn target(&self, mime: Option<String>) {
        match self {
            Self::Client(source) => source.target(mime),
            Self::External(source) => {
                source.note(format!("target:{}", mime.as_deref().unwrap_or("none")));
            }
        }
    }

    fn send(&self, mime: &str, fd: OwnedFd) {
        match self {
            Self::Client(source) => source.send(mime.to_owned(), fd.as_fd()),
            Self::External(source) => source.send(mime, fd),
        }
    }

    fn action(&self, action: DndAction) {
        match self {
            Self::Client(source) if source.version() >= 3 => source.action(action),
            Self::Client(_) => {}
            Self::External(source) => source.note(format!("action:{action:?}")),
        }
    }

    fn dropped(&self) {
        match self {
            Self::Client(source) if source.version() >= 3 => source.dnd_drop_performed(),
            Self::Client(_) => {}
            Self::External(source) => source.note("dropped"),
        }
    }

    fn finished(&self) {
        match self {
            Self::Client(source) if source.version() >= 3 => source.dnd_finished(),
            Self::Client(_) => {}
            Self::External(source) => source.note("finished"),
        }
    }

    fn cancelled(&self) {
        match self {
            Self::Client(source) => source.cancelled(),
            Self::External(source) => source.note("cancelled"),
        }
    }
}

fn offer_info(offer: &WlDataOffer) -> &OfferInfo {
    offer.data::<OfferInfo>().unwrap()
}

pub fn offer_state(offer: &WlDataOffer) -> OfferState {
    offer_info(offer).state.lock().unwrap().clone()
}

impl Compositor {
    pub fn next_serial(&mut self) -> u32 {
        self.serial += 1;
        self.serial
    }

    fn targets(&self) -> Vec<WlDataDevice> {
        let count = match self.style {
            Style::Strict => usize::MAX,
            Style::Hyprland => 1,
        };
        self.devices.iter().take(count).cloned().collect()
    }

    pub fn pointer_enter(&mut self, surface: usize) {
        self.press_serials.clear();
        for pointer in self.pointers.clone() {
            let serial = self.next_serial();
            pointer.enter(serial, &self.surfaces[surface], 1.0, 1.0);
            pointer.frame();
        }
    }

    pub fn pointer_leave(&mut self, surface: usize) {
        for pointer in self.pointers.clone() {
            let serial = self.next_serial();
            pointer.leave(serial, &self.surfaces[surface]);
            pointer.frame();
        }
    }

    pub fn press(&mut self, button: u32) {
        let first = self.press_serials.is_empty();
        for pointer in self.pointers.clone() {
            let serial = self.next_serial();
            if first && let Some(seat) = pointer.data::<WlSeat>() {
                self.press_serials.push((seat.clone(), serial));
            }
            pointer.button(serial, 1, button, ButtonState::Pressed);
            pointer.frame();
        }
    }

    pub fn release(&mut self, button: u32) {
        self.press_serials.clear();
        for pointer in self.pointers.clone() {
            let serial = self.next_serial();
            pointer.button(serial, 2, button, ButtonState::Released);
            pointer.frame();
        }
    }

    pub fn focus_keyboard(&mut self, surface: usize) {
        self.focused = true;
        for keyboard in self.keyboards.clone() {
            let serial = self.next_serial();
            keyboard.enter(serial, &self.surfaces[surface], Vec::new());
        }
        self.send_selection();
        self.send_primary();
    }

    pub fn unfocus_keyboard(&mut self, surface: usize) {
        self.focused = false;
        for keyboard in self.keyboards.clone() {
            let serial = self.next_serial();
            keyboard.leave(serial, &self.surfaces[surface]);
        }
    }

    pub fn select(&mut self, origin: Option<Origin>) {
        if let Some(old) = std::mem::replace(&mut self.selection, origin) {
            old.cancelled();
        }
        self.send_selection();
    }

    fn create_offer(&self, device: &WlDataDevice, origin: &Origin, drag: bool) -> WlDataOffer {
        let client = device.client().unwrap();
        let info = OfferInfo {
            origin: origin.clone(),
            drag,
            state: Mutex::default(),
        };
        let offer: WlDataOffer = client
            .create_resource::<WlDataOffer, OfferInfo, Self>(&self.handle, device.version(), info)
            .unwrap();
        device.data_offer(&offer);
        for mime in origin.mimes() {
            offer.offer(mime);
        }
        offer
    }

    fn send_selection(&mut self) {
        if !self.focused {
            return;
        }
        for device in self.targets() {
            let offer = self
                .selection
                .as_ref()
                .map(|origin| self.create_offer(&device, origin, false));
            device.selection(offer.as_ref());
            self.selection_offers.extend(offer);
        }
    }

    fn send_primary(&mut self) {
        if !self.focused {
            return;
        }
        for device in &self.primary_devices {
            let Some(source) = &self.primary else {
                device.selection(None);
                continue;
            };
            let client = device.client().unwrap();
            let offer = client
                .create_resource::<_, ZwpPrimarySelectionSourceV1, Self>(
                    &self.handle,
                    1,
                    source.clone(),
                )
                .unwrap();
            device.data_offer(&offer);
            let mimes = source.data::<Mutex<Vec<String>>>().unwrap().lock().unwrap();
            for mime in mimes.iter() {
                offer.offer(mime.clone());
            }
            device.selection(Some(&offer));
        }
    }

    pub fn poke_offers(&self) -> usize {
        let offers = self.selection_offers.iter().chain(&self.drag_offers);
        let alive = offers.filter(|offer| offer.is_alive());
        alive.map(|offer| offer.offer("late".into())).count()
    }

    pub fn drag_from_outside(&mut self, source: &External) {
        self.drag = Some(ServerDrag {
            origin: Origin::External(source.clone()),
            icon: None,
            focus: None,
        });
    }

    pub fn hover(&mut self, surface: usize, x: f64, y: f64) {
        self.enter(surface, x, y);
        if self.style == Style::Hyprland {
            self.motion(x, y);
        }
    }

    pub fn enter(&mut self, surface: usize, x: f64, y: f64) {
        self.unhover();
        let (x, y) = match self.style {
            Style::Strict => (x, y),
            Style::Hyprland => (400.0, 300.0),
        };
        let origin = self.drag.as_ref().unwrap().origin.clone();
        let surface = self.surfaces[surface].clone();
        let serial = self.next_serial();
        let actions = origin.actions();
        for device in self.targets() {
            let offer = self.create_offer(&device, &origin, true);
            if offer.version() >= 3 {
                if self.style == Style::Strict {
                    self.negotiate(&offer);
                    offer.source_actions(actions.unwrap_or(DndAction::Copy));
                } else if let Some(actions) = actions.filter(|actions| !actions.is_empty()) {
                    offer.source_actions(actions);
                    offer.action(if actions.contains(DndAction::Move) {
                        DndAction::Move
                    } else {
                        DndAction::Copy
                    });
                }
            }
            device.enter(serial, &surface, x, y, Some(&offer));
            self.drag_offers.push(offer);
        }
        self.drag.as_mut().unwrap().focus = Some(surface);
    }

    pub fn hover_without_source(&mut self, surface: usize) {
        let serial = self.next_serial();
        for device in self.targets() {
            device.enter(serial, &self.surfaces[surface], 0.0, 0.0, None);
        }
    }

    fn negotiate(&self, offer: &WlDataOffer) {
        let info = offer_info(offer);
        let mut state = info.state.lock().unwrap();
        let source = info.origin.actions().unwrap_or(DndAction::Copy);
        let (wanted, preferred) = state.wanted.unwrap_or((DndAction::None, DndAction::None));
        let available = wanted & source;
        let action = if available.contains(preferred) && !preferred.is_empty() {
            preferred
        } else if available.contains(DndAction::Copy) {
            DndAction::Copy
        } else {
            available
        };
        if state.action != Some(action) {
            state.action = Some(action);
            offer.action(action);
            info.origin.action(action);
        }
    }

    pub fn force_action(&self, action: DndAction) {
        for offer in self.live_offers() {
            offer_info(&offer).state.lock().unwrap().action = Some(action);
            offer.action(action);
            offer_info(&offer).origin.action(action);
        }
    }

    pub fn motion(&self, x: f64, y: f64) {
        for device in self.targets() {
            device.motion(5, x, y);
        }
    }

    pub fn unhover(&mut self) {
        let Some(drag) = &mut self.drag else {
            return;
        };
        if drag.focus.take().is_none() {
            return;
        }
        for offer in &self.drag_offers {
            let mut state = offer_info(offer).state.lock().unwrap();
            state.dead |= !state.dropped;
        }
        for device in self.targets() {
            device.leave();
        }
    }

    pub fn live_offers(&self) -> Vec<WlDataOffer> {
        let live = |offer: &&WlDataOffer| offer.is_alive() && !offer_state(offer).dead;
        self.drag_offers.iter().filter(live).cloned().collect()
    }

    pub fn drop_drag(&mut self) -> bool {
        self.press_serials.clear();
        let Some(origin) = self.drag.as_ref().map(|drag| drag.origin.clone()) else {
            return false;
        };
        let offers = self.live_offers();
        let accepted = offers.iter().any(|offer| {
            let state = offer_state(offer);
            let taken = state.accepted.is_some();
            match self.style {
                Style::Hyprland => taken || !state.received.is_empty(),
                Style::Strict if offer.version() < 3 => true,
                Style::Strict => taken && state.action.is_some_and(|action| !action.is_empty()),
            }
        });
        if !accepted {
            self.unhover();
            self.drag = None;
            origin.cancelled();
            return false;
        }
        for offer in &offers {
            offer_info(offer).state.lock().unwrap().dropped = true;
        }
        for device in self.targets() {
            device.drop();
        }
        self.unhover();
        if self.style == Style::Strict {
            origin.dropped();
        }
        true
    }

    pub fn cancel_drag(&mut self) {
        self.unhover();
        if let Some(drag) = self.drag.take() {
            drag.origin.cancelled();
        }
    }

    pub fn receive_from_client(&self, mime: &str) -> File {
        let Some(ServerDrag { origin, .. }) = &self.drag else {
            panic!("no drag");
        };
        let (read, write) = pipe_with(PipeFlags::CLOEXEC).unwrap();
        origin.send(mime, write);
        File::from(read)
    }

    pub fn drop_outside(&self, action: DndAction) {
        let origin = &self.drag.as_ref().unwrap().origin;
        origin.action(action);
        origin.dropped();
    }

    pub fn finish_from_outside(&mut self, action: Option<DndAction>) {
        let origin = self.drag.take().unwrap().origin;
        if let Some(action) = action {
            origin.action(action);
        }
        origin.dropped();
        origin.finished();
    }

    pub fn remove_seat(&mut self) {
        self.handle.remove_global::<Self>(self.seat_global.clone());
    }

    pub fn set_capabilities(&mut self, capabilities: Capability) {
        self.capabilities = capabilities;
        for seat in &self.seats {
            seat.capabilities(capabilities);
        }
    }

    pub fn close_client(&self) {
        let client = self.seats[0].client().unwrap();
        client.kill(
            &self.handle,
            wayland_server::backend::protocol::ProtocolError {
                code: 1,
                object_id: 1,
                object_interface: "wl_display".into(),
                message: "closed by the test".into(),
            },
        );
    }

    fn start_drag(
        &mut self,
        seat: &WlSeat,
        source: WlDataSource,
        origin: &WlSurface,
        icon: Option<WlSurface>,
        serial: u32,
    ) {
        let valid_serial = self.press_serials.contains(&(seat.clone(), serial));
        let info = {
            let info = source_info(&source);
            StartedDrag {
                serial,
                valid_serial,
                origin: origin.id().protocol_id(),
                icon: icon.as_ref().map(|icon| icon.id().protocol_id()),
                mimes: info.mimes.clone(),
                actions: info.actions,
            }
        };
        self.starts.push(info);
        if !valid_serial && self.style == Style::Strict {
            source.cancelled();
            return;
        }
        if let Some(old) = self.drag.take()
            && self.style == Style::Hyprland
        {
            old.origin.cancelled();
        }
        for pointer in self.pointers.clone() {
            let serial = self.next_serial();
            pointer.leave(serial, origin);
            pointer.frame();
        }
        self.drag = Some(ServerDrag {
            origin: Origin::Client(source),
            icon,
            focus: None,
        });
    }

    fn finish_offer(&mut self, offer: &WlDataOffer) {
        let info = offer_info(offer);
        let state = offer_state(offer);
        if self.style == Style::Hyprland {
            info.state.lock().unwrap().dead = true;
            info.state.lock().unwrap().finished = true;
            if state.accepted.is_none() || state.received.is_empty() {
                info.origin.cancelled();
            } else {
                info.origin.dropped();
                info.origin.finished();
            }
            self.drag = None;
            return;
        }
        let action = state.action.unwrap_or(DndAction::None);
        let settled = action == DndAction::Copy || action == DndAction::Move;
        if !info.drag || !state.dropped || state.accepted.is_none() || !settled || state.finished {
            offer.post_error(wl_data_offer::Error::InvalidFinish, "invalid finish");
            return;
        }
        info.state.lock().unwrap().finished = true;
        info.origin.finished();
        self.drag = None;
    }
}

macro_rules! simple_global {
    ($($interface:ty),*) => {
        $(impl GlobalDispatch<$interface, ()> for Compositor {
            fn bind(
                _: &mut Self,
                _: &DisplayHandle,
                _: &Client,
                resource: New<$interface>,
                (): &(),
                init: &mut DataInit<'_, Self>,
            ) {
                init.init(resource, ());
            }
        })*
    };
}

simple_global!(
    WlCompositor,
    WlShm,
    WlDataDeviceManager,
    ZwpPrimarySelectionDeviceManagerV1,
    XdgActivationV1
);

impl Dispatch<XdgActivationV1, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &XdgActivationV1,
        request: activation::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let activation::Request::Activate { token, surface } = request {
            let index = state.surfaces.iter().position(|known| *known == surface);
            state.activations.push((token, index.unwrap()));
        }
    }
}

impl GlobalDispatch<WlSeat, ()> for Compositor {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WlSeat>,
        (): &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let seat = init.init(resource, ());
        seat.capabilities(state.capabilities);
        state.seats.push(seat);
    }
}

impl Dispatch<WlCompositor, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WlCompositor,
        request: wl_compositor::Request,
        (): &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_compositor::Request::CreateSurface { id } = request {
            state.surfaces.push(init.init(id, SurfaceInfo::default()));
        }
    }
}

impl Dispatch<WlSurface, SurfaceInfo> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        surface: &WlSurface,
        request: wl_surface::Request,
        data: &SurfaceInfo,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_surface::Request::Attach { buffer, .. } => *data.0.lock().unwrap() = buffer,
            wl_surface::Request::Commit => {
                let buffer = data.0.lock().unwrap().clone();
                if let Some(info) = buffer
                    .as_ref()
                    .and_then(|buffer| buffer.data::<BufferInfo>())
                {
                    let mut pixels = vec![0; (info.stride * info.height) as usize];
                    info.file
                        .read_exact_at(&mut pixels, info.offset as u64)
                        .unwrap();
                    state.icons.insert(
                        surface.id().protocol_id(),
                        IconContent {
                            width: info.width,
                            height: info.height,
                            stride: info.stride,
                            pixels,
                        },
                    );
                }
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, surface: &WlSurface, _: &SurfaceInfo) {
        let is_icon = state
            .drag
            .as_ref()
            .is_some_and(|drag| drag.icon.as_ref() == Some(surface));
        if is_icon {
            state.cancel_drag();
        }
    }
}

impl Dispatch<WlShm, ()> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlShm,
        request: wl_shm::Request,
        (): &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_shm::Request::CreatePool { id, fd, .. } = request {
            init.init(id, Arc::new(File::from(fd)));
        }
    }
}

impl Dispatch<WlShmPool, Arc<File>> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlShmPool,
        request: wl_shm_pool::Request,
        file: &Arc<File>,
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if let wl_shm_pool::Request::CreateBuffer {
            id,
            offset,
            width,
            height,
            stride,
            format,
        } = request
        {
            assert_eq!(format, WEnum::Value(wl_shm::Format::Argb8888));
            init.init(
                id,
                BufferInfo {
                    file: file.clone(),
                    offset,
                    width,
                    height,
                    stride,
                },
            );
        }
    }
}

impl Dispatch<WlBuffer, BufferInfo> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlBuffer,
        _: wl_buffer::Request,
        _: &BufferInfo,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        seat: &WlSeat,
        request: wl_seat::Request,
        (): &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_seat::Request::GetPointer { id } => {
                state.pointers.push(init.init(id, seat.clone()));
            }
            wl_seat::Request::GetKeyboard { id } => {
                state.keyboards.push(init.init(id, seat.clone()));
            }
            wl_seat::Request::Release => state.released_seats += 1,
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, seat: &WlSeat, (): &()) {
        state.seats.retain(|entry| entry != seat);
    }
}

impl Dispatch<WlPointer, WlSeat> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlPointer,
        _: wl_pointer::Request,
        _: &WlSeat,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, pointer: &WlPointer, _: &WlSeat) {
        state.pointers.retain(|entry| entry != pointer);
    }
}

impl Dispatch<WlKeyboard, WlSeat> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WlKeyboard,
        _: wl_keyboard::Request,
        _: &WlSeat,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, keyboard: &WlKeyboard, _: &WlSeat) {
        state.keyboards.retain(|entry| entry != keyboard);
    }
}

impl Dispatch<WlDataDeviceManager, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WlDataDeviceManager,
        request: wl_data_device_manager::Request,
        (): &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device_manager::Request::CreateDataSource { id } => {
                let source = init.init(id, Mutex::new(SourceInfo::default()));
                state.sources.push(source);
            }
            wl_data_device_manager::Request::GetDataDevice { id, seat } => {
                state.devices.push(init.init(id, seat));
            }
            _ => {}
        }
    }
}

impl Dispatch<WlDataSource, Mutex<SourceInfo>> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        source: &WlDataSource,
        request: wl_data_source::Request,
        _: &Mutex<SourceInfo>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_source::Request::Offer { mime_type } => {
                source_info(source).mimes.push(mime_type);
            }
            wl_data_source::Request::SetActions { dnd_actions } => {
                let WEnum::Value(actions) = dnd_actions else {
                    source.post_error(wl_data_source::Error::InvalidActionMask, "invalid mask");
                    return;
                };
                source_info(source).actions = Some(actions);
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, source: &WlDataSource, _: &Mutex<SourceInfo>) {
        state.sources.retain(|entry| entry != source);
        let is_dragged = matches!(
            &state.drag,
            Some(ServerDrag { origin: Origin::Client(dragged), .. }) if dragged == source
        );
        if is_dragged {
            state.unhover();
            state.drag = None;
        }
        if matches!(&state.selection, Some(Origin::Client(selected)) if selected == source) {
            state.selection = None;
        }
    }
}

impl Dispatch<WlDataDevice, WlSeat> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WlDataDevice,
        request: wl_data_device::Request,
        seat: &WlSeat,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device::Request::StartDrag {
                source: Some(source),
                origin,
                icon,
                serial,
            } => state.start_drag(seat, source, &origin, icon, serial),
            wl_data_device::Request::SetSelection { source, .. } => {
                if let Some(source) = &source {
                    assert!(source_info(source).actions.is_none());
                }
                state.select(source.map(Origin::Client));
            }
            wl_data_device::Request::Release => state.released_devices += 1,
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, device: &WlDataDevice, _: &WlSeat) {
        state.devices.retain(|entry| entry != device);
    }
}

impl Dispatch<WlDataOffer, OfferInfo> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        offer: &WlDataOffer,
        request: wl_data_offer::Request,
        info: &OfferInfo,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let strict = state.style == Style::Strict;
        let finished = offer_state(offer).finished;
        if strict && finished && !matches!(request, wl_data_offer::Request::Destroy) {
            offer.post_error(wl_data_offer::Error::InvalidFinish, "used after finish");
            return;
        }
        match request {
            wl_data_offer::Request::Accept { serial, mime_type } => {
                {
                    let mut state = info.state.lock().unwrap();
                    if state.dead {
                        return;
                    }
                    state.accepted.clone_from(&mime_type);
                    state.accept_serial = Some(serial);
                }
                if info.drag {
                    info.origin.target(mime_type);
                }
            }
            wl_data_offer::Request::Receive { mime_type, fd } => {
                info.state.lock().unwrap().received.push(mime_type.clone());
                info.origin.send(&mime_type, fd);
            }
            wl_data_offer::Request::SetActions {
                dnd_actions,
                preferred_action,
            } => {
                let (WEnum::Value(actions), WEnum::Value(preferred)) =
                    (dnd_actions, preferred_action)
                else {
                    offer.post_error(wl_data_offer::Error::InvalidActionMask, "invalid mask");
                    return;
                };
                if !info.drag {
                    offer.post_error(wl_data_offer::Error::InvalidOffer, "not a drag");
                    return;
                }
                if preferred.bits().count_ones() > 1 || !actions.contains(preferred) {
                    offer.post_error(wl_data_offer::Error::InvalidAction, "invalid action");
                    return;
                }
                info.state.lock().unwrap().wanted = Some((actions, preferred));
                if strict {
                    state.negotiate(offer);
                }
            }
            wl_data_offer::Request::Finish => state.finish_offer(offer),
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, offer: &WlDataOffer, info: &OfferInfo) {
        let ended = offer_state(offer);
        if !info.drag || ended.finished {
            return;
        }
        match state.style {
            Style::Strict if ended.dropped && offer.version() < 3 => info.origin.finished(),
            Style::Strict if ended.dropped => {
                state.drag = None;
                info.origin.cancelled();
            }
            Style::Hyprland if !ended.dead => info.origin.finished(),
            _ => {}
        }
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceManagerV1, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionDeviceManagerV1,
        request: primary_manager::Request,
        (): &(),
        _: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        match request {
            primary_manager::Request::CreateSource { id } => {
                init.init(id, Mutex::new(Vec::<String>::new()));
            }
            primary_manager::Request::GetDevice { id, .. } => {
                state.primary_devices.push(init.init(id, ()));
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpPrimarySelectionSourceV1, Mutex<Vec<String>>> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionSourceV1,
        request: primary_source::Request,
        mimes: &Mutex<Vec<String>>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let primary_source::Request::Offer { mime_type } = request {
            mimes.lock().unwrap().push(mime_type);
        }
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceV1, ()> for Compositor {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionDeviceV1,
        request: primary_device::Request,
        (): &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let primary_device::Request::SetSelection { source, .. } = request {
            if let Some(old) = std::mem::replace(&mut state.primary, source) {
                old.cancelled();
            }
            state.send_primary();
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, device: &ZwpPrimarySelectionDeviceV1, (): &()) {
        state.primary_devices.retain(|entry| entry != device);
    }
}

impl Dispatch<ZwpPrimarySelectionOfferV1, ZwpPrimarySelectionSourceV1> for Compositor {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpPrimarySelectionOfferV1,
        request: primary_offer::Request,
        source: &ZwpPrimarySelectionSourceV1,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let primary_offer::Request::Receive { mime_type, fd } = request {
            source.send(mime_type, fd.as_fd());
        }
    }
}
