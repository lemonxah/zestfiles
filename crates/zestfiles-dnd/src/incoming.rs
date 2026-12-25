use std::os::fd::AsFd;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum, event_created_child};

use crate::outgoing::Outgoing;
use crate::state::{Offer, OfferData, Purpose, State, URI_LIST, text_from};
use crate::transfer::Reader;
use crate::web::{self, Choice, Content};
use crate::{Action, Event, Incoming, uri};

const MOTION_INTERVAL: Duration = Duration::from_millis(8);

pub struct Drag {
    pub window: Option<u64>,
    pub offer: WlDataOffer,
    serial: u32,
    choices: Vec<Choice>,
    own: bool,
    x: f64,
    y: f64,
    target: Option<Action>,
    motion_sent: Option<Instant>,
    motion_waiting: bool,
    incoming: Incoming,
    listed: Vec<PathBuf>,
    entered: bool,
}

pub struct Dropped {
    drag: Drag,
    target: Action,
    choice: usize,
    details: Details,
}

#[derive(Default)]
struct Details {
    address: Option<String>,
    name: Option<String>,
}

impl Drag {
    pub fn motion_due(&self) -> Option<Instant> {
        let sent = self.motion_sent?;
        self.motion_waiting.then_some(sent + MOTION_INTERVAL)
    }

    fn accept(&mut self, target: Option<Action>) {
        let source = offer_data(&self.offer).and_then(|data| data.lock().source_actions);
        let wire = target.and_then(|action| wire_actions(action, source, self.own));
        let read = self.choices.iter().find(|choice| !choice.is_detail());
        let mime = read.map(|choice| &choice.mime);
        let target = target.filter(|_| wire.is_some() && mime.is_some());
        if target == self.target {
            return;
        }
        self.target = target;
        let mime = mime.filter(|_| target.is_some()).cloned();
        self.offer.accept(self.serial, mime);
        if self.offer.version() >= 3 {
            let (supported, preferred) = wire
                .filter(|_| target.is_some())
                .unwrap_or((DndAction::None, DndAction::None));
            if let Some(data) = offer_data(&self.offer) {
                data.lock().asked = true;
            }
            self.offer.set_actions(supported, preferred);
        }
    }

    fn action(&self, wanted: Action) -> Action {
        if self.own || wanted == Action::Link {
            return wanted;
        }
        let Some(data) = offer_data(&self.offer) else {
            return wanted;
        };
        let offer = data.lock();
        let chosen = offer.action.filter(|_| !offer.is_unilateral());
        if let Some(chosen) = chosen.and_then(from_wire) {
            return chosen;
        }
        match offer.source_actions {
            Some(source) if source & any_action() == DndAction::Copy => Action::Copy,
            Some(source) if source & any_action() == DndAction::Move => Action::Move,
            _ => wanted,
        }
    }

    fn finish(&self) {
        if self.offer.version() >= 3 {
            let allowed = offer_data(&self.offer).is_some_and(|data| {
                let offer = data.lock();
                offer.is_unilateral() || offer.action.and_then(from_wire).is_some()
            });
            if allowed {
                self.offer.finish();
            }
        }
        self.offer.destroy();
    }

    fn refuse_drop(&self) {
        let unilateral = offer_data(&self.offer).is_some_and(|data| data.lock().is_unilateral());
        if self.offer.version() >= 3 && unilateral {
            self.offer.accept(self.serial, None);
            self.offer.finish();
        }
        self.offer.destroy();
    }
}

impl Dropped {
    pub fn refuse(&self) {
        self.drag.refuse_drop();
    }
}

impl Offer {
    fn is_unilateral(&self) -> bool {
        self.unasked || self.source_actions.is_none()
    }
}

fn offer_data(offer: &WlDataOffer) -> Option<&OfferData> {
    offer.data()
}

fn offered_actions(source: Option<DndAction>) -> Vec<Action> {
    [Action::Copy, Action::Move]
        .into_iter()
        .zip([DndAction::Copy, DndAction::Move])
        .filter(|(_, bit)| source.is_none_or(|source| source.contains(*bit)))
        .map(|(action, _)| action)
        .collect()
}

fn any_action() -> DndAction {
    DndAction::Copy | DndAction::Move
}

fn wire_actions(
    action: Action,
    source: Option<DndAction>,
    own: bool,
) -> Option<(DndAction, DndAction)> {
    let any = any_action();
    match action {
        Action::Copy => Some((any, DndAction::Copy)),
        Action::Move => Some((any, DndAction::Move)),
        Action::Link if own => Some((any, DndAction::Copy)),
        Action::Link => source
            .is_none_or(|source| source.contains(DndAction::Copy))
            .then_some((DndAction::Copy, DndAction::Copy)),
    }
}

pub fn from_wire(action: DndAction) -> Option<Action> {
    match action {
        DndAction::Copy => Some(Action::Copy),
        DndAction::Move => Some(Action::Move),
        _ => None,
    }
}

pub fn known_bits(action: WEnum<DndAction>) -> DndAction {
    match action {
        WEnum::Value(action) => action,
        WEnum::Unknown(bits) => DndAction::from_bits_truncate(bits),
    }
}

impl State {
    pub fn set_target(&mut self, window: u64, accept: Option<Action>) {
        for seat in &mut self.seats {
            if let Some(drag) = &mut seat.drag
                && drag.window == Some(window)
                && drag.entered
            {
                drag.accept(accept);
            }
        }
    }

    pub fn deliver_motion(&mut self, now: Instant) {
        let mut due = Vec::new();
        for drag in self.seats.iter_mut().filter_map(|seat| seat.drag.as_mut()) {
            if drag.motion_due().is_some_and(|time| time <= now) {
                drag.motion_waiting = false;
                drag.motion_sent = Some(now);
                due.push((drag.window, drag.x, drag.y));
            }
        }
        for (window, x, y) in due {
            self.emit(window, Event::Motion { x, y });
        }
    }

    pub fn end_hover(&mut self, seat: u32) {
        if let Some(drag) = self.seat(seat).and_then(|seat| seat.drag.take()) {
            drag.offer.destroy();
            self.leave(&drag);
        }
    }

    fn leave(&self, drag: &Drag) {
        if drag.entered {
            self.set_incoming(drag.window, None);
            self.emit(drag.window, Event::Leave);
        }
    }

    fn enter(&mut self, seat: u32) {
        let Some(drag) = self.seat(seat).and_then(|seat| seat.drag.as_mut()) else {
            return;
        };
        drag.entered = true;
        let (window, x, y) = (drag.window, drag.x, drag.y);
        let incoming = drag.incoming.clone();
        self.set_incoming(window, Some(incoming));
        self.emit(window, Event::Enter { x, y });
        self.report_files(seat);
    }

    fn report_files(&self, seat: u32) {
        let drag = self
            .seats
            .iter()
            .find(|entry| entry.name == seat)
            .and_then(|seat| seat.drag.as_ref())
            .filter(|drag| drag.entered && !drag.listed.is_empty());
        if let Some(drag) = drag {
            let source = offer_data(&drag.offer).and_then(|data| data.lock().source_actions);
            self.emit(
                drag.window,
                Event::Files {
                    paths: drag.listed.clone(),
                    actions: offered_actions(source),
                },
            );
        }
    }

    fn list_files(&mut self, offer: &WlDataOffer, mime: String) {
        if let Ok((reader, write)) = Reader::open() {
            offer.receive(mime, write.as_fd());
            self.readers.push((reader, Purpose::List(offer.clone())));
        }
    }

    pub fn finish_list(&mut self, offer: &WlDataOffer, data: &[u8]) {
        let host = rustix::system::uname();
        let paths = uri::decode(data, host.nodename().to_bytes());
        let found = self.seats.iter_mut().find_map(|seat| {
            let name = seat.name;
            let drag = seat.drag.as_mut()?;
            (drag.offer == *offer).then_some((name, drag))
        });
        if let Some((seat, drag)) = found {
            drag.listed = paths;
            self.report_files(seat);
        }
    }

    fn hover(
        &mut self,
        seat: u32,
        serial: u32,
        surface: &WlSurface,
        (x, y): (f64, f64),
        offer: WlDataOffer,
    ) {
        self.end_hover(seat);
        let window = self
            .windows
            .iter()
            .rfind(|window| window.surface == *surface)
            .map(|window| window.id);
        let own = self.outgoing.iter().any(Outgoing::is_active);
        let (files, choices, source) = offer_data(&offer).map_or_else(Default::default, |data| {
            let offer = data.lock();
            (
                offer.find(URI_LIST),
                web::choices(&offer),
                offer.source_actions,
            )
        });
        let window = window.filter(|_| !choices.is_empty());
        let incoming = Incoming {
            files: files.is_some(),
            actions: offered_actions(source),
        };
        let position_known = offer.version() < 3
            || offer_data(&offer).is_some_and(|data| !data.lock().is_unilateral());
        if let Some(mime) = files.clone().filter(|_| window.is_some() && !own) {
            self.list_files(&offer, mime);
        }
        let Some(state) = self.seat(seat) else {
            return;
        };
        if state.announced.as_ref() == Some(&offer) {
            state.announced = None;
        }
        state.drag = Some(Drag {
            window,
            offer,
            serial,
            choices,
            own,
            x,
            y,
            target: None,
            motion_sent: None,
            motion_waiting: false,
            incoming,
            listed: Vec::new(),
            entered: false,
        });
        if position_known {
            self.enter(seat);
        }
    }

    fn motion(&mut self, seat: u32, x: f64, y: f64) {
        if let Some(drag) = self.seat(seat).and_then(|seat| seat.drag.as_mut()) {
            drag.x = x;
            drag.y = y;
            if !drag.entered {
                self.enter(seat);
                return;
            }
            drag.motion_waiting = true;
            drag.motion_sent.get_or_insert_with(|| {
                let now = Instant::now();
                now.checked_sub(MOTION_INTERVAL).unwrap_or(now)
            });
        }
        self.deliver_motion(Instant::now());
    }

    fn drop_performed(&mut self, seat: u32) {
        let Some(drag) = self.seat(seat).and_then(|seat| seat.drag.take()) else {
            return;
        };
        let Some(target) = drag.target else {
            drag.refuse_drop();
            self.leave(&drag);
            return;
        };
        self.read_drop(drag, target, 0, Details::default());
    }

    fn read_drop(&mut self, drag: Drag, target: Action, choice: usize, details: Details) {
        let mime = drag.choices.get(choice).map(|choice| choice.mime.clone());
        let opened = mime.and_then(|mime| Some((mime, Reader::open().ok()?)));
        let Some((mime, (reader, write))) = opened else {
            drag.refuse_drop();
            self.leave(&drag);
            return;
        };
        drag.offer.receive(mime, write.as_fd());
        let dropped = Dropped {
            drag,
            target,
            choice,
            details,
        };
        self.readers.push((reader, Purpose::Drop(dropped)));
    }

    pub fn finish_drop(&mut self, dropped: Dropped, data: Option<Vec<u8>>) {
        let Dropped {
            drag,
            target,
            choice,
            mut details,
        } = dropped;
        let has_window = self
            .windows
            .iter()
            .any(|window| Some(window.id) == drag.window);
        let data = data.filter(|_| has_window);
        let used = drag.choices.get(choice);
        let optional = used.is_some_and(|used| {
            used.is_detail() || matches!(used.content, Content::Picture { .. })
        });
        let goes_on = has_window && (data.is_some() || optional);
        let event = data.zip(used).and_then(|(data, used)| {
            let (x, y) = (drag.x, drag.y);
            Some(match &used.content {
                Content::Files => {
                    let host = rustix::system::uname();
                    let paths = uri::decode(&data, host.nodename().to_bytes());
                    (!paths.is_empty()).then(|| Event::Drop {
                        x,
                        y,
                        paths,
                        action: drag.action(target),
                    })?
                }
                Content::Address => {
                    details.address = web::promised_address(&data);
                    return None;
                }
                Content::Name => {
                    details.name = web::detail(&data);
                    return None;
                }
                Content::Picture { mime, name } => (!data.is_empty()).then(|| Event::DropData {
                    x,
                    y,
                    mime: mime.clone(),
                    name: name.clone().or_else(|| details.name.take()),
                    address: details.address.take(),
                    data,
                })?,
                Content::Link(format) => {
                    let (url, title) = web::link(*format, &data)?;
                    Event::DropLink { x, y, url, title }
                }
                Content::Text => {
                    let text = text_from(&used.mime, &data);
                    (!text.is_empty()).then_some(Event::DropText { x, y, text })?
                }
            })
        });
        if event.is_none() && goes_on && choice + 1 < drag.choices.len() {
            self.read_drop(drag, target, choice + 1, details);
        } else {
            self.conclude_drop(&drag, target, event);
        }
    }

    fn conclude_drop(&mut self, drag: &Drag, target: Action, event: Option<Event>) {
        let Some(event) = event else {
            drag.refuse_drop();
            self.leave(drag);
            return;
        };
        if drag.own {
            self.dropped_on_ourselves(drag.action(target));
        }
        drag.finish();
        self.set_incoming(drag.window, None);
        self.emit(drag.window, event);
    }
}

impl Dispatch<WlDataDevice, u32> for State {
    fn event(
        state: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                if let Some(seat) = state.seat(*name)
                    && let Some(unused) = seat.announced.replace(id)
                {
                    unused.destroy();
                }
            }
            wl_data_device::Event::Enter {
                serial,
                surface,
                x,
                y,
                id: Some(offer),
            } => state.hover(*name, serial, &surface, (x, y), offer),
            wl_data_device::Event::Leave => state.end_hover(*name),
            wl_data_device::Event::Motion { x, y, .. } => state.motion(*name, x, y),
            wl_data_device::Event::Drop => state.drop_performed(*name),
            wl_data_device::Event::Selection { id } => {
                if let Some(seat) = state.seat(*name) {
                    if seat.announced == id {
                        seat.announced = None;
                    }
                    if let Some(old) = std::mem::replace(&mut seat.selection, id) {
                        old.destroy();
                    }
                }
            }
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, OfferData::default()),
    ]);
}

impl Dispatch<WlDataOffer, OfferData> for State {
    fn event(
        _: &mut Self,
        _: &WlDataOffer,
        event: wl_data_offer::Event,
        data: &OfferData,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mut offer = data.lock();
        match event {
            wl_data_offer::Event::Offer { mime_type } => offer.mimes.push(mime_type),
            wl_data_offer::Event::SourceActions { source_actions } => {
                offer.source_actions = Some(known_bits(source_actions));
            }
            wl_data_offer::Event::Action { dnd_action } => {
                let action = known_bits(dnd_action);
                offer.unasked = !offer.asked && !action.is_empty();
                offer.action = Some(action);
            }
            _ => {}
        }
    }
}
