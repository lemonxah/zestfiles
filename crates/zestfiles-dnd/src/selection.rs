use std::io;
use std::os::fd::AsFd;
use std::sync::Arc;
use std::sync::mpsc::Sender;

use wayland_client::protocol::wl_data_source::WlDataSource;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_device_v1::{
    self, ZwpPrimarySelectionDeviceV1,
};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_offer_v1::{
    self, ZwpPrimarySelectionOfferV1,
};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_source_v1::{
    self, ZwpPrimarySelectionSourceV1,
};

use crate::state::{OfferData, Purpose, Seat, SourceData, State, TEXT_PLAIN, TEXT_UTF8, TEXT_X11};
use crate::transfer::Reader;

#[derive(Default)]
pub struct Sources {
    clipboard: Vec<WlDataSource>,
    primary: Vec<ZwpPrimarySelectionSourceV1>,
}

impl Sources {
    pub fn cancelled(&mut self, source: &WlDataSource) {
        for source in self.clipboard.extract_if(.., |entry| entry == source) {
            source.destroy();
        }
    }

    pub fn destroy(&mut self) {
        for source in self.clipboard.drain(..) {
            source.destroy();
        }
        for source in self.primary.drain(..) {
            source.destroy();
        }
    }
}

impl State {
    fn focused_seat(&self) -> Option<&Seat> {
        let mut focused = self.seats.iter().filter(|seat| seat.focused);
        let first = focused.clone().next();
        focused
            .find(|seat| Some(seat.name) == self.input_seat)
            .or(first)
    }

    pub fn store(&mut self, primary: bool, text: String) {
        let Some(seat) = self.focused_seat() else {
            return;
        };
        let data = SourceData::Clipboard(Arc::from(text.into_bytes()));
        let mimes = [TEXT_UTF8, TEXT_X11, TEXT_PLAIN];
        if primary {
            let (Some(manager), Some(device)) = (&self.primary_manager, &seat.primary_device)
            else {
                return;
            };
            let source = manager.create_source(&self.queue, data);
            for mime in mimes {
                source.offer(mime.into());
            }
            device.set_selection(Some(&source), seat.serial);
            self.sources.primary.push(source);
        } else {
            let (Some(manager), Some(device)) = (&self.manager, &seat.device) else {
                return;
            };
            let source = manager.create_data_source(&self.queue, data);
            for mime in mimes {
                source.offer(mime.into());
            }
            device.set_selection(Some(&source), seat.serial);
            self.sources.clipboard.push(source);
        }
    }

    pub fn load(&mut self, primary: bool, reply: Sender<io::Result<String>>) {
        match self.request_text(primary) {
            Ok((reader, mime)) => {
                self.readers
                    .push((reader, Purpose::Clipboard { mime, reply }));
            }
            Err(error) => {
                let _ = reply.send(Err(error));
            }
        }
    }

    fn request_text(&self, primary: bool) -> io::Result<(Reader, String)> {
        let failure = |text: &str| io::Error::other(text.to_owned());
        let seat = self
            .focused_seat()
            .ok_or_else(|| failure("The window does not have keyboard focus."))?;
        let data = if primary {
            seat.primary_selection.as_ref().and_then(Proxy::data)
        } else {
            seat.selection.as_ref().and_then(Proxy::data)
        };
        let data: &OfferData = data.ok_or_else(|| failure("The clipboard is empty."))?;
        let mime = data
            .lock()
            .find_text()
            .ok_or_else(|| failure("The clipboard does not contain text."))?;
        let (reader, write) = Reader::open()?;
        if primary {
            if let Some(offer) = &seat.primary_selection {
                offer.receive(mime.clone(), write.as_fd());
            }
        } else if let Some(offer) = &seat.selection {
            offer.receive(mime.clone(), write.as_fd());
        }
        Ok((reader, mime))
    }
}

impl Dispatch<ZwpPrimarySelectionDeviceV1, u32> for State {
    fn event(
        state: &mut Self,
        _: &ZwpPrimarySelectionDeviceV1,
        event: zwp_primary_selection_device_v1::Event,
        name: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(seat) = state.seat(*name) else {
            return;
        };
        let unused = match event {
            zwp_primary_selection_device_v1::Event::DataOffer { offer } => {
                seat.primary_announced.replace(offer)
            }
            zwp_primary_selection_device_v1::Event::Selection { id } => {
                if seat.primary_announced == id {
                    seat.primary_announced = None;
                }
                std::mem::replace(&mut seat.primary_selection, id)
            }
            _ => None,
        };
        if let Some(offer) = unused {
            offer.destroy();
        }
    }

    event_created_child!(State, ZwpPrimarySelectionDeviceV1, [
        zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE
            => (ZwpPrimarySelectionOfferV1, OfferData::default()),
    ]);
}

impl Dispatch<ZwpPrimarySelectionOfferV1, OfferData> for State {
    fn event(
        _: &mut Self,
        _: &ZwpPrimarySelectionOfferV1,
        event: zwp_primary_selection_offer_v1::Event,
        data: &OfferData,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_primary_selection_offer_v1::Event::Offer { mime_type } = event {
            data.lock().mimes.push(mime_type);
        }
    }
}

impl Dispatch<ZwpPrimarySelectionSourceV1, SourceData> for State {
    fn event(
        state: &mut Self,
        source: &ZwpPrimarySelectionSourceV1,
        event: zwp_primary_selection_source_v1::Event,
        data: &SourceData,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_primary_selection_source_v1::Event::Send { mime_type, fd } => {
                state.send_content(data, &mime_type, fd);
            }
            zwp_primary_selection_source_v1::Event::Cancelled => {
                let primary = &mut state.sources.primary;
                for source in primary.extract_if(.., |entry| entry == source) {
                    source.destroy();
                }
            }
            _ => {}
        }
    }
}
