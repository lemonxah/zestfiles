#![allow(unsafe_code)]

use std::ffi::{OsString, c_void};
use std::io::Read;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle, WindowHandle, XlibDisplayHandle,
    XlibWindowHandle,
};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::WlDataDeviceManager;
use wayland_client::protocol::wl_data_offer::WlDataOffer;
use wayland_client::protocol::wl_pointer::WlPointer;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop, event_created_child,
};
use wayland_server::Resource;
use wayland_server::protocol::wl_data_device_manager::DndAction;
use wayland_server::protocol::wl_seat::Capability;

use crate::mock::{
    DEADLINE, External, Globals, LEFT, Origin, RIGHT, Reply, Server, Style, offer_state,
};
use crate::worker::{Command, WORKERS, Worker, find};
use crate::{Action, Clipboard, DragAndDrop, Error, Event, Icon, Incoming};

const BOTH_STYLES: [Style; 2] = [Style::Strict, Style::Hyprland];
const ANY: DndAction = DndAction::Copy.union(DndAction::Move);

struct Toolkit;

impl Dispatch<WlRegistry, GlobalListContents> for Toolkit {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Toolkit: WlCompositor);
delegate_noop!(Toolkit: ignore WlSurface);
delegate_noop!(Toolkit: ignore WlSeat);
delegate_noop!(Toolkit: ignore WlPointer);
delegate_noop!(Toolkit: WlDataDeviceManager);
delegate_noop!(Toolkit: ignore WlDataOffer);

impl Dispatch<WlDataDevice, ()> for Toolkit {
    fn event(
        _: &mut Self,
        _: &WlDataDevice,
        _: wl_data_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }

    event_created_child!(Toolkit, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

struct Rig {
    surfaces: Vec<WlSurface>,
    queue: EventQueue<Toolkit>,
    connection: Connection,
    server: Server,
}

struct Handler {
    events: Receiver<Event>,
}

impl Handler {
    fn any(&self) -> Event {
        self.events.recv_timeout(DEADLINE).unwrap()
    }

    fn next(&self) -> Event {
        loop {
            let event = self.any();
            if !matches!(event, Event::Files { .. }) {
                return event;
            }
        }
    }

    fn skip_motion(&self) -> Event {
        loop {
            let event = self.next();
            if !matches!(event, Event::Motion { .. }) {
                return event;
            }
        }
    }

    fn assert_silent(&self) {
        let event = self
            .events
            .try_iter()
            .find(|event| !matches!(event, Event::Files { .. }));
        assert!(event.is_none(), "unexpected event {event:?}");
    }
}

impl Rig {
    fn new(style: Style) -> Option<Self> {
        Self::with(style, Globals::default())
    }

    fn with(style: Style, globals: Globals) -> Option<Self> {
        let (server, stream) = Server::start(style, globals);
        let connection = Connection::from_socket(stream).ok()?;
        let (list, mut queue) = registry_queue_init::<Toolkit>(&connection).unwrap();
        let handle = queue.handle();
        let compositor: WlCompositor = list.bind(&handle, 1..=6, ()).unwrap();
        let surfaces = vec![
            compositor.create_surface(&handle, ()),
            compositor.create_surface(&handle, ()),
        ];
        let seat: WlSeat = list.bind(&handle, 1..=7, ()).unwrap();
        seat.get_pointer(&handle, ());
        queue.roundtrip(&mut Toolkit).unwrap();
        Some(Self {
            surfaces,
            queue,
            connection,
            server,
        })
    }

    fn display(&self) -> NonNull<c_void> {
        NonNull::new(self.connection.backend().display_ptr().cast()).unwrap()
    }

    fn surface(&self, index: usize) -> NonNull<c_void> {
        NonNull::new(self.surfaces[index].id().as_ptr().cast()).unwrap()
    }

    fn try_attach(&self, index: usize) -> Result<(DragAndDrop, Handler), Error> {
        let (sender, events) = mpsc::channel();
        let handle = unsafe {
            DragAndDrop::new(self.display(), self.surface(index), move |event| {
                let _ = sender.send(event);
            })
        }?;
        self.server
            .wait_until("the second pointer", |state| state.pointers.len() == 2);
        Ok((handle, Handler { events }))
    }

    fn attach(&self, index: usize) -> (DragAndDrop, Handler) {
        self.try_attach(index).unwrap()
    }

    fn clipboard(&self) -> Clipboard {
        let clipboard = unsafe { Clipboard::new(self.display().as_ptr()) };
        self.server
            .wait_until("the keyboard", |state| state.keyboards.len() == 1);
        clipboard
    }

    fn sync(&mut self) {
        self.queue.roundtrip(&mut Toolkit).unwrap();
        assert!(self.connection.protocol_error().is_none());
    }

    fn press(&mut self, surface: usize) {
        self.server.run(move |state| {
            state.pointer_enter(surface);
            state.press(LEFT);
        });
        self.sync();
    }

    fn focus(&mut self) {
        self.server.run(|state| state.focus_keyboard(0));
        self.sync();
    }

    fn drag_in(&self, source: &External) {
        let source = source.clone();
        self.server.run(move |state| {
            state.drag_from_outside(&source);
            state.hover(0, 10.0, 20.0);
        });
    }

    fn wait_accepted(&self, mime: Option<&'static str>) {
        self.server.wait_until("accept", move |state| {
            state.live_offers().iter().any(|offer| {
                let state = offer_state(offer);
                state.accept_serial.is_some() && state.accepted.as_deref() == mime
            })
        });
    }

    fn drop_drag(&self) -> bool {
        self.server.run(|state| state.drop_drag())
    }

    fn wait_drag_over(&self) {
        self.server
            .wait_until("the end of the drag", |state| state.drag.is_none());
    }
}

fn path(bytes: &[u8]) -> PathBuf {
    PathBuf::from(OsString::from_vec(bytes.to_vec()))
}

fn many_paths(count: usize) -> Vec<PathBuf> {
    (0..count)
        .map(|index| PathBuf::from(format!("/some/folder/{}/file {index}", "x".repeat(80))))
        .collect()
}

fn read_all(mut file: std::fs::File) -> Vec<u8> {
    let mut data = Vec::new();
    file.read_to_end(&mut data).unwrap();
    data
}

fn wait_for(what: &str, check: impl Fn() -> bool) {
    let started = Instant::now();
    while !check() {
        assert!(started.elapsed() < DEADLINE, "never happened: {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn outgoing_drag_offers_types_and_exact_bytes() {
    for style in BOTH_STYLES {
        let Some(mut rig) = Rig::new(style) else {
            return;
        };
        let (dnd, handler) = rig.attach(0);
        rig.press(0);
        let paths = [path(b"/home/a b"), path(b"/raw\xff\n#")];
        dnd.start(&paths, &[Action::Copy, Action::Move], None)
            .unwrap();
        let start = rig
            .server
            .wait("the drag", |state| state.starts.first().cloned());
        assert_eq!(start.mimes, ["text/uri-list", "text/plain;charset=utf-8"]);
        assert_eq!(start.actions, Some(ANY));
        assert_eq!(start.icon, None);
        assert_eq!(start.origin, rig.surfaces[0].id().protocol_id());

        let list = rig
            .server
            .run(|state| state.receive_from_client("text/uri-list"));
        assert_eq!(
            read_all(list),
            b"file:///home/a%20b\r\nfile:///raw%FF%0A%23\r\n"
        );
        let text = rig
            .server
            .run(|state| state.receive_from_client("text/plain;charset=utf-8"));
        assert_eq!(read_all(text), "/home/a b\n/raw\u{fffd}\n#".as_bytes());
        let unknown = rig
            .server
            .run(|state| state.receive_from_client("image/png"));
        assert_eq!(read_all(unknown), b"");

        rig.server
            .run(|state| state.finish_from_outside(Some(DndAction::Copy)));
        assert_eq!(
            handler.next(),
            Event::SourceFinished {
                action: Some(Action::Copy)
            }
        );
        rig.server
            .wait_until("the source to go", |state| state.sources.is_empty());
        rig.sync();
        handler.assert_silent();
    }
}

#[test]
fn drag_uses_the_serial_of_the_press_that_began_the_grab() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, _handler) = rig.attach(0);
    rig.press(0);
    rig.server.run(|state| {
        state.release(LEFT);
        state.press(LEFT);
        state.pointers.len()
    });
    let latest = rig.server.run(|state| state.next_serial()) - 1;
    rig.server.run(|state| {
        for pointer in state.pointers.clone() {
            pointer.motion(9, 3.0, 4.0);
        }
    });
    rig.sync();
    dnd.start(&["/a".into()], &[Action::Copy], None).unwrap();
    let start = rig
        .server
        .wait("the drag", |state| state.starts.first().cloned());
    assert!(start.valid_serial);
    assert_eq!(start.serial, latest);
}

#[test]
fn a_second_button_does_not_change_the_serial() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, _handler) = rig.attach(0);
    rig.press(0);
    rig.server.run(|state| state.press(RIGHT));
    rig.sync();
    dnd.start(&["/a".into()], &[Action::Copy], None).unwrap();
    let start = rig
        .server
        .wait("the drag", |state| state.starts.first().cloned());
    assert!(start.valid_serial);
}

#[test]
fn starting_needs_a_button_held_on_this_window() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, _handler) = rig.attach(0);
    let start = || dnd.start(&["/a".into()], &[Action::Copy], None);
    assert_eq!(start(), Err(Error::NoButtonHeld));
    rig.press(0);
    rig.server.run(|state| state.release(LEFT));
    rig.sync();
    assert_eq!(start(), Err(Error::NoButtonHeld));
    rig.server.run(|state| state.pointer_leave(0));
    rig.press(1);
    assert_eq!(start(), Err(Error::NoButtonHeld));
    rig.server.run(|state| state.pointer_leave(1));
    rig.sync();
    assert_eq!(start(), Err(Error::NoButtonHeld));
    rig.press(0);
    assert_eq!(start(), Ok(()));
    rig.server
        .wait_until("the only drag", |state| state.starts.len() == 1);
}

#[test]
fn invalid_requests_are_refused() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, _handler) = rig.attach(0);
    rig.press(0);
    let file = [PathBuf::from("/a")];
    let icon = |width, height, size| {
        Some(Icon {
            width,
            height,
            rgba: vec![0; size],
        })
    };
    assert_eq!(
        dnd.start(&[], &[Action::Copy], None),
        Err(Error::NothingToDrag)
    );
    assert_eq!(dnd.start(&file, &[], None), Err(Error::NoActions));
    assert_eq!(
        dnd.start(&["a/b".into()], &[Action::Copy], None),
        Err(Error::RelativePath("a/b".into()))
    );
    for bad in [
        icon(2, 2, 15),
        icon(0, 2, 0),
        icon(2, 0, 0),
        icon(5000, 1, 20000),
    ] {
        assert_eq!(
            dnd.start(&file, &[Action::Copy], bad),
            Err(Error::InvalidIcon)
        );
    }
    assert_eq!(dnd.start(&file, &[Action::Copy], icon(2, 2, 16)), Ok(()));
}

#[test]
fn allowed_actions_reach_the_compositor() {
    let cases = [
        (vec![Action::Copy], DndAction::Copy),
        (vec![Action::Move], DndAction::Move),
        (vec![Action::Link], DndAction::Copy),
        (vec![Action::Move, Action::Link], ANY),
        (vec![Action::Copy, Action::Move, Action::Link], ANY),
    ];
    for (allowed, expected) in cases {
        let Some(mut rig) = Rig::new(Style::Strict) else {
            return;
        };
        let (dnd, _handler) = rig.attach(0);
        rig.press(0);
        dnd.start(&["/a".into()], &allowed, None).unwrap();
        let start = rig
            .server
            .wait("the drag", |state| state.starts.first().cloned());
        assert_eq!(start.actions, Some(expected), "{allowed:?}");
    }
}

#[test]
fn cancelled_drag_reports_none() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, handler) = rig.attach(0);
    rig.press(0);
    dnd.start(&["/a".into()], &[Action::Copy], None).unwrap();
    rig.server
        .wait_until("the drag", |state| state.drag.is_some());
    rig.server.run(|state| state.cancel_drag());
    assert_eq!(handler.next(), Event::SourceFinished { action: None });
    rig.server
        .wait_until("the source to go", |state| state.sources.is_empty());
    rig.sync();
}

#[test]
fn finished_drag_reports_the_chosen_action() {
    let cases = [
        (
            vec![Action::Copy, Action::Move],
            Some(DndAction::Move),
            Action::Move,
        ),
        (
            vec![Action::Copy, Action::Move],
            Some(DndAction::Copy),
            Action::Copy,
        ),
        (vec![Action::Copy, Action::Move], None, Action::Copy),
        (vec![Action::Move], None, Action::Move),
        (vec![Action::Link], None, Action::Copy),
    ];
    for (allowed, chosen, expected) in cases {
        let Some(mut rig) = Rig::new(Style::Strict) else {
            return;
        };
        let (dnd, handler) = rig.attach(0);
        rig.press(0);
        dnd.start(&["/a".into()], &allowed, None).unwrap();
        rig.server
            .wait_until("the drag", |state| state.drag.is_some());
        rig.server
            .run(move |state| state.finish_from_outside(chosen));
        assert_eq!(
            handler.next(),
            Event::SourceFinished {
                action: Some(expected)
            }
        );
    }
}

#[test]
fn icon_is_premultiplied_and_removed_afterwards() {
    for globals in [
        Globals::default(),
        Globals {
            compositor: 1,
            ..Globals::default()
        },
    ] {
        let Some(mut rig) = Rig::with(Style::Strict, globals) else {
            return;
        };
        let (dnd, handler) = rig.attach(0);
        rig.press(0);
        let icon = Icon {
            width: 2,
            height: 1,
            rgba: vec![200, 100, 50, 128, 255, 9, 0, 255],
        };
        dnd.start(&["/a".into()], &[Action::Copy], Some(icon))
            .unwrap();
        let content = rig.server.wait("the image", |state| {
            let icon = state.starts.first()?.icon?;
            state.icons.get(&icon).cloned()
        });
        assert_eq!((content.width, content.height, content.stride), (2, 1, 8));
        assert_eq!(content.pixels, [25, 50, 100, 128, 0, 9, 255, 255]);
        let surface = rig.server.run(|state| {
            let drag = state.drag.as_ref().unwrap();
            drag.icon.clone().unwrap()
        });
        assert!(surface.is_alive());
        rig.server
            .run(|state| state.finish_from_outside(Some(DndAction::Copy)));
        handler.next();
        rig.server
            .wait_until("the image to go", move |_| !surface.is_alive());
        rig.sync();
    }
}

#[test]
fn drag_starts_without_the_image_when_shared_memory_is_missing() {
    let globals = Globals {
        shm: false,
        ..Globals::default()
    };
    let Some(mut rig) = Rig::with(Style::Strict, globals) else {
        return;
    };
    let (dnd, _handler) = rig.attach(0);
    rig.press(0);
    let icon = Icon {
        width: 1,
        height: 1,
        rgba: vec![1; 4],
    };
    dnd.start(&["/a".into()], &[Action::Copy], Some(icon))
        .unwrap();
    let start = rig
        .server
        .wait("the drag", |state| state.starts.first().cloned());
    assert_eq!(start.icon, None);
}

#[test]
fn a_large_outgoing_list_arrives_complete_while_another_reader_is_stuck() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, handler) = rig.attach(0);
    rig.press(0);
    let paths = many_paths(6000);
    dnd.start(&paths, &[Action::Copy], None).unwrap();
    rig.server
        .wait_until("the drag", |state| state.drag.is_some());
    let stuck = rig
        .server
        .run(|state| state.receive_from_client("text/uri-list"));
    let list = rig
        .server
        .run(|state| state.receive_from_client("text/uri-list"));
    let data = read_all(list);
    assert!(data.len() > 512 * 1024);
    assert_eq!(crate::uri::decode(&data, b""), paths);
    drop(stuck);
    rig.server
        .run(|state| state.finish_from_outside(Some(DndAction::Copy)));
    handler.next();
}

#[test]
fn a_new_drag_reports_the_unfinished_one_first() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, handler) = rig.attach(0);
    rig.press(0);
    dnd.start(&["/first".into()], &[Action::Copy, Action::Move], None)
        .unwrap();
    rig.server
        .wait_until("the drag", |state| state.starts.len() == 1);
    let first = rig.server.run(|state| {
        state.drop_outside(DndAction::Move);
        state.sources[0].clone()
    });
    rig.press(0);
    handler.assert_silent();
    dnd.start(&["/second".into()], &[Action::Copy], None)
        .unwrap();
    assert_eq!(
        handler.next(),
        Event::SourceFinished {
            action: Some(Action::Move)
        }
    );
    rig.server
        .wait_until("the next drag", |state| state.starts.len() == 2);
    rig.server.run(move |_| first.dnd_finished());
    rig.server
        .wait_until("one source", |state| state.sources.len() == 1);
    handler.assert_silent();
    rig.server
        .run(|state| state.finish_from_outside(Some(DndAction::Copy)));
    assert_eq!(
        handler.next(),
        Event::SourceFinished {
            action: Some(Action::Copy)
        }
    );
    rig.sync();
    handler.assert_silent();
}

#[test]
fn a_button_press_ends_a_drag_the_compositor_dropped_silently() {
    let Some(mut rig) = Rig::new(Style::Hyprland) else {
        return;
    };
    let (dnd, handler) = rig.attach(0);
    rig.press(0);
    dnd.start(&["/a".into()], &[Action::Copy], None).unwrap();
    rig.server
        .wait_until("the drag", |state| state.drag.is_some());
    rig.press(0);
    assert_eq!(handler.next(), Event::SourceFinished { action: None });
}

#[test]
fn old_compositors_get_no_actions() {
    let globals = Globals {
        data_device: Some(1),
        ..Globals::default()
    };
    let Some(mut rig) = Rig::with(Style::Strict, globals) else {
        return;
    };
    let (dnd, handler) = rig.attach(0);
    rig.press(0);
    dnd.start(&["/a".into()], &[Action::Copy], None).unwrap();
    let start = rig
        .server
        .wait("the drag", |state| state.starts.first().cloned());
    assert_eq!(start.actions, None);
    rig.server.run(|state| state.cancel_drag());
    assert_eq!(handler.next(), Event::SourceFinished { action: None });

    let source = External::files(b"file:///x\r\n", ANY);
    rig.drag_in(&source);
    assert_eq!(handler.next(), Event::Enter { x: 10.0, y: 20.0 });
    dnd.set_target(Some(Action::Move));
    rig.wait_accepted(Some("text/uri-list"));
    assert!(rig.drop_drag());
    assert!(matches!(
        handler.next(),
        Event::Drop {
            action: Action::Move,
            ..
        }
    ));
    wait_for("the end", || source.has("finished"));
    rig.sync();
}

#[test]
fn incoming_events_carry_coordinates() {
    for style in BOTH_STYLES {
        let Some(mut rig) = Rig::new(style) else {
            return;
        };
        let (dnd, handler) = rig.attach(0);
        assert_eq!(dnd.incoming(), None);
        rig.drag_in(&External::files(b"file:///a\r\n", ANY));
        assert_eq!(handler.next(), Event::Enter { x: 10.0, y: 20.0 });
        assert_eq!(
            dnd.incoming(),
            Some(Incoming {
                files: true,
                actions: vec![Action::Copy, Action::Move]
            })
        );
        rig.server.run(|state| state.motion(12.5, 0.25));
        assert_eq!(handler.next(), Event::Motion { x: 12.5, y: 0.25 });
        rig.server.run(|state| state.motion(-1.0, 99.0));
        assert_eq!(handler.next(), Event::Motion { x: -1.0, y: 99.0 });
        rig.server.run(|state| state.unhover());
        assert_eq!(handler.next(), Event::Leave);
        assert_eq!(dnd.incoming(), None);
        rig.server.run(|state| state.hover(0, 1.0, 2.0));
        assert_eq!(handler.next(), Event::Enter { x: 1.0, y: 2.0 });
        rig.sync();
    }
}

#[test]
fn a_position_the_compositor_made_up_is_not_reported() {
    for actions in [Some(ANY), None] {
        let Some(mut rig) = Rig::new(Style::Hyprland) else {
            return;
        };
        let (dnd, handler) = rig.attach(0);
        let reply = Reply::Bytes(Arc::from(*b"file:///a\r\n"));
        let source = External::new(&[("text/uri-list", reply)], actions);
        rig.server.run({
            let source = source.clone();
            move |state| {
                state.drag_from_outside(&source);
                state.enter(0, 1.0, 1.0);
            }
        });
        rig.sync();
        dnd.set_target(Some(Action::Move));
        assert_eq!(dnd.incoming(), None);
        rig.drop_drag();
        wait_for("the cancellation", || source.has("cancelled"));
        assert!(!source.has("finished"));
        rig.sync();
        handler.assert_silent();

        rig.server.run(move |state| {
            state.drag_from_outside(&source);
            state.enter(0, 1.0, 1.0);
            state.motion(2.0, 3.0);
        });
        assert_eq!(handler.next(), Event::Enter { x: 2.0, y: 3.0 });
        assert!(dnd.incoming().is_some());
    }
}

#[test]
fn a_drag_released_before_it_moves_does_nothing() {
    let Some(mut rig) = Rig::new(Style::Hyprland) else {
        return;
    };
    let (dnd, handler) = rig.attach(0);
    rig.press(0);
    dnd.start(&["/a".into()], &[Action::Move], None).unwrap();
    rig.server
        .wait_until("the drag", |state| state.drag.is_some());
    rig.server.run(|state| state.enter(0, 1.0, 1.0));
    rig.sync();
    dnd.set_target(Some(Action::Move));
    assert!(!rig.drop_drag());
    assert_eq!(handler.next(), Event::SourceFinished { action: None });
    rig.sync();
    handler.assert_silent();
}

#[test]
fn fast_motion_is_thinned_out_but_ends_at_the_last_position() {
    let Some(rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (_dnd, handler) = rig.attach(0);
    rig.drag_in(&External::files(b"file:///a\r\n", ANY));
    handler.next();
    rig.server.run(|state| {
        for step in 1..=500 {
            state.motion(f64::from(step), 7.0);
        }
    });
    let mut seen = Vec::new();
    while seen.last() != Some(&500.0) {
        let Event::Motion { x, y } = handler.next() else {
            panic!("not a motion event");
        };
        assert_eq!(y, 7.0);
        seen.push(x);
    }
    assert!(seen.is_sorted());
    assert!(seen.len() < 250, "{} events", seen.len());
}

#[test]
fn drop_yields_decoded_paths_and_finishes_the_offer() {
    for style in BOTH_STYLES {
        let Some(mut rig) = Rig::new(style) else {
            return;
        };
        let (dnd, handler) = rig.attach(0);
        let source = External::files(
            b"# comment\r\nfile:///a%20b\r\nhttps://example.org/\r\nfile://localhost/raw%FF\r\n",
            ANY,
        );
        rig.drag_in(&source);
        handler.next();
        dnd.set_target(Some(Action::Copy));
        rig.wait_accepted(Some("text/uri-list"));
        let serial = rig.server.run(|state| {
            state.motion(33.0, 44.0);
            let offer = &state.live_offers()[0];
            offer_state(offer).accept_serial
        });
        assert!(serial.is_some());
        assert!(rig.drop_drag());
        assert_eq!(
            handler.skip_motion(),
            Event::Drop {
                x: 33.0,
                y: 44.0,
                paths: vec![path(b"/a b"), path(b"/raw\xff")],
                action: Action::Copy
            }
        );
        assert_eq!(dnd.incoming(), None);
        wait_for("the end", || source.has("finished"));
        assert!(!source.has("cancelled"));
        rig.wait_drag_over();
        rig.server
            .wait_until("the offer to go", |state| state.live_offers().is_empty());
        rig.sync();
        handler.assert_silent();
    }
}

#[test]
fn a_target_that_accepts_nothing_gets_no_drop() {
    for style in BOTH_STYLES {
        for accept_first in [false, true] {
            let Some(mut rig) = Rig::new(style) else {
                return;
            };
            let (dnd, handler) = rig.attach(0);
            let source = External::files(b"file:///a\r\n", ANY);
            rig.drag_in(&source);
            handler.next();
            wait_for("the request", || source.has("send:text/uri-list"));
            if accept_first {
                dnd.set_target(Some(Action::Move));
                rig.wait_accepted(Some("text/uri-list"));
                dnd.set_target(None);
                rig.wait_accepted(None);
            } else {
                dnd.set_target(None);
            }
            assert_eq!(rig.drop_drag(), style == Style::Hyprland);
            assert_eq!(handler.next(), Event::Leave);
            wait_for("the cancellation", || source.has("cancelled"));
            assert!(!source.has("finished"));
            rig.sync();
            handler.assert_silent();
        }
    }
}

#[test]
fn a_drop_that_races_with_a_refusal_is_refused() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, handler) = rig.attach(0);
    let source = External::files(b"file:///a\r\n", ANY);
    rig.drag_in(&source);
    handler.next();
    dnd.set_target(Some(Action::Copy));
    rig.wait_accepted(Some("text/uri-list"));
    let dropped = rig.server.run({
        let dnd = dnd.clone();
        move |state| {
            dnd.set_target(None);
            thread::sleep(Duration::from_millis(50));
            state.drop_drag()
        }
    });
    assert!(dropped);
    assert_eq!(handler.next(), Event::Leave);
    wait_for("the cancellation", || source.has("cancelled"));
    rig.sync();
}

#[test]
fn lists_without_local_files_are_not_drops() {
    for style in BOTH_STYLES {
        let Some(mut rig) = Rig::new(style) else {
            return;
        };
        let (dnd, handler) = rig.attach(0);
        let lists: [&[u8]; 3] = [b"ftp://example.org/a\r\nfile://other-host/b\r\n", b"", b"#"];
        for list in lists {
            let source = External::files(list, ANY);
            rig.drag_in(&source);
            handler.next();
            dnd.set_target(Some(Action::Copy));
            rig.wait_accepted(Some("text/uri-list"));
            assert!(rig.drop_drag());
            assert_eq!(handler.next(), Event::Leave);
            wait_for("the cancellation", || source.has("cancelled"));
            rig.wait_drag_over();
            rig.sync();
        }
    }
}

#[test]
fn text_is_delivered_when_there_are_no_files() {
    let bytes = |text: &str| Reply::Bytes(Arc::from(text.as_bytes()));
    let text = "text/plain;charset=utf-8";
    let cases = [
        (vec![(text, bytes("one\r\ntwo"))], text, "one\ntwo"),
        (
            vec![("text/plain", bytes("x")), ("UTF8_STRING", bytes("y"))],
            "UTF8_STRING",
            "y",
        ),
        (
            vec![
                ("text/html", bytes("<b>")),
                ("text/plain", bytes("plain\0")),
            ],
            "text/plain",
            "plain",
        ),
        (
            vec![
                (text, bytes("ftp://example.org")),
                ("text/uri-list", bytes("ftp://example.org\r\n")),
            ],
            "text/uri-list",
            "ftp://example.org",
        ),
    ];
    for style in BOTH_STYLES {
        for (mimes, accepted, expected) in &cases {
            let Some(mut rig) = Rig::new(style) else {
                return;
            };
            let (dnd, handler) = rig.attach(0);
            let source = External::new(mimes, Some(DndAction::Copy));
            rig.drag_in(&source);
            handler.next();
            assert_eq!(
                dnd.incoming(),
                Some(Incoming {
                    files: *accepted == "text/uri-list",
                    actions: vec![Action::Copy]
                })
            );
            dnd.set_target(Some(Action::Copy));
            rig.wait_accepted(Some(accepted));
            assert!(rig.drop_drag());
            assert_eq!(
                handler.next(),
                Event::DropText {
                    x: 10.0,
                    y: 20.0,
                    text: (*expected).into()
                }
            );
            wait_for("the end", || source.has("finished"));
            rig.sync();
        }
    }
}

#[test]
fn links_and_pictures_of_browsers_are_delivered() {
    let bytes = |data: &[u8]| Reply::Bytes(Arc::from(data));
    let wide: Vec<u8> = "https://a.example/b\nA page"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let url = "text/x-moz-url";
    let list = "text/uri-list";
    let web_list = bytes(b"https://a.example/b\r\n");
    let text = ("text/plain", bytes(b"https://a.example/b"));
    let link = |title: Option<&str>| Event::DropLink {
        x: 10.0,
        y: 20.0,
        url: "https://a.example/b".into(),
        title: title.map(str::to_string),
    };
    let promised = |text: &str| -> Reply {
        let wide: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        bytes(&wide)
    };
    let from = |address: Option<&str>, mime: &str, name: Option<&str>| Event::DropData {
        x: 10.0,
        y: 20.0,
        mime: mime.into(),
        name: name.map(str::to_string),
        address: address.map(str::to_string),
        data: b"\x89PNG\0\xff".to_vec(),
    };
    let picture = |mime: &str, name: Option<&str>| from(None, mime, name);
    let data = bytes(b"\x89PNG\0\xff");
    let address = "application/x-moz-file-promise-url";
    let file_name = "application/x-moz-file-promise-dest-filename";
    let cases = [
        (
            vec![
                (address, promised("https://a.example/c.jpg")),
                (file_name, promised("c.jpg")),
                ("image/png", data.clone()),
                (url, bytes(&wide)),
                (list, web_list.clone()),
            ],
            list,
            from(Some("https://a.example/c.jpg"), "image/png", Some("c.jpg")),
        ),
        (
            vec![
                (address, promised("data:image/png;base64,AA")),
                (file_name, Reply::Nothing),
                ("image/png", data.clone()),
            ],
            "image/png",
            picture("image/png", None),
        ),
        (
            vec![
                (address, promised("https://a.example/c.jpg")),
                ("image/png", Reply::Nothing),
                (url, bytes(&wide)),
            ],
            "image/png",
            link(Some("A page")),
        ),
        (
            vec![text.clone(), (url, bytes(&wide))],
            url,
            link(Some("A page")),
        ),
        (
            vec![text.clone(), (list, web_list.clone())],
            list,
            link(None),
        ),
        (
            vec![
                (list, web_list.clone()),
                (url, bytes(&wide)),
                ("image/bmp", bytes(b"other")),
                ("image/png", data.clone()),
            ],
            list,
            picture("image/png", None),
        ),
        (
            vec![
                (url, bytes(&wide)),
                ("application/octet-stream;name=\"a b.png\"", data.clone()),
            ],
            "application/octet-stream;name=\"a b.png\"",
            picture("application/octet-stream", Some("a b.png")),
        ),
        (
            vec![(url, bytes(&wide)), ("image/png", Reply::Nothing)],
            "image/png",
            link(Some("A page")),
        ),
        (
            vec![(url, bytes(b"about:blank")), text.clone()],
            url,
            Event::DropText {
                x: 10.0,
                y: 20.0,
                text: "https://a.example/b".into(),
            },
        ),
    ];
    for style in BOTH_STYLES {
        for (mimes, accepted, expected) in &cases {
            let Some(mut rig) = Rig::new(style) else {
                return;
            };
            let (dnd, handler) = rig.attach(0);
            let source = External::new(mimes, Some(DndAction::Copy));
            rig.drag_in(&source);
            handler.next();
            dnd.set_target(Some(Action::Copy));
            rig.wait_accepted(Some(accepted));
            assert!(rig.drop_drag());
            assert_eq!(handler.next(), *expected);
            wait_for("the end", || source.has("finished"));
            rig.sync();
        }
    }
}

#[test]
fn unusable_types_are_ignored() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, handler) = rig.attach(0);
    let source = External::new(&[("text/html", Reply::Nothing)], Some(ANY));
    rig.drag_in(&source);
    dnd.set_target(Some(Action::Copy));
    rig.server.run(|state| state.motion(1.0, 1.0));
    assert!(!rig.drop_drag());
    rig.server.run(|state| state.hover_without_source(0));
    rig.sync();
    rig.drag_in(&External::files(b"file:///a\r\n", ANY));
    assert_eq!(handler.next(), Event::Enter { x: 10.0, y: 20.0 });
}

#[test]
fn a_large_incoming_list_arrives_complete() {
    for style in BOTH_STYLES {
        let Some(mut rig) = Rig::new(style) else {
            return;
        };
        let (dnd, handler) = rig.attach(0);
        let paths = many_paths(6000);
        let source = External::files(&crate::uri::encode(&paths), ANY);
        rig.drag_in(&source);
        handler.next();
        dnd.set_target(Some(Action::Copy));
        rig.wait_accepted(Some("text/uri-list"));
        assert!(rig.drop_drag());
        let Event::Drop { paths: dropped, .. } = handler.next() else {
            panic!("not a drop");
        };
        assert_eq!(dropped, paths);
        rig.sync();
    }
}

#[test]
fn a_source_that_never_writes_does_not_hang() {
    for style in BOTH_STYLES {
        let Some(mut rig) = Rig::new(style) else {
            return;
        };
        let (dnd, handler) = rig.attach(0);
        let source = External::new(
            &[
                ("text/uri-list", Reply::Silence),
                ("text/plain", Reply::Silence),
            ],
            Some(ANY),
        );
        rig.drag_in(&source);
        handler.next();
        dnd.set_target(Some(Action::Copy));
        rig.wait_accepted(Some("text/uri-list"));
        let started = Instant::now();
        assert!(rig.drop_drag());
        assert_eq!(handler.next(), Event::Leave);
        assert!(started.elapsed() >= Duration::from_secs(2));
        wait_for("the cancellation", || source.has("cancelled"));
        rig.wait_drag_over();
        assert!(!source.has("send:text/plain"));
        assert!(source.silent_pipes_are_closed());

        let next = External::files(b"file:///a\r\n", ANY);
        rig.drag_in(&next);
        handler.next();
        dnd.set_target(Some(Action::Copy));
        rig.wait_accepted(Some("text/uri-list"));
        assert!(rig.drop_drag());
        assert!(matches!(handler.next(), Event::Drop { .. }));
        rig.sync();
    }
}

#[test]
fn the_action_follows_the_target_and_the_source() {
    let cases = [
        (Action::Copy, Some(ANY), Action::Copy),
        (Action::Move, Some(ANY), Action::Move),
        (Action::Link, Some(ANY), Action::Link),
        (Action::Move, Some(DndAction::Copy), Action::Copy),
        (Action::Copy, Some(DndAction::Move), Action::Move),
        (Action::Link, Some(DndAction::Copy), Action::Link),
        (Action::Copy, None, Action::Copy),
    ];
    for style in BOTH_STYLES {
        for (wanted, offered, expected) in cases {
            let Some(mut rig) = Rig::new(style) else {
                return;
            };
            let (dnd, handler) = rig.attach(0);
            let reply = Reply::Bytes(Arc::from(*b"file:///a\r\n"));
            let source = External::new(&[("text/uri-list", reply)], offered);
            rig.drag_in(&source);
            handler.next();
            dnd.set_target(Some(wanted));
            rig.wait_accepted(Some("text/uri-list"));
            rig.sync();
            assert!(rig.drop_drag(), "{style:?} {wanted:?} {offered:?}");
            let Event::Drop { action, .. } = handler.next() else {
                panic!("not a drop");
            };
            assert_eq!(action, expected, "{style:?} {wanted:?} {offered:?}");
            wait_for("the end", || source.has("finished"));
            rig.sync();
        }
    }
}

#[test]
fn a_link_is_refused_when_the_source_only_moves() {
    for style in BOTH_STYLES {
        let Some(mut rig) = Rig::new(style) else {
            return;
        };
        let (dnd, handler) = rig.attach(0);
        let source = External::files(b"file:///a\r\n", DndAction::Move);
        rig.drag_in(&source);
        handler.next();
        dnd.set_target(Some(Action::Copy));
        rig.wait_accepted(Some("text/uri-list"));
        dnd.set_target(Some(Action::Link));
        rig.wait_accepted(None);
        assert_eq!(rig.drop_drag(), style == Style::Hyprland);
        assert_eq!(handler.next(), Event::Leave);
        wait_for("the cancellation", || source.has("cancelled"));
        assert!(!source.has("finished"));
        rig.sync();
    }
}

#[test]
fn an_action_chosen_by_the_compositor_wins() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, handler) = rig.attach(0);
    rig.drag_in(&External::files(b"file:///a\r\n", ANY));
    handler.next();
    dnd.set_target(Some(Action::Copy));
    rig.wait_accepted(Some("text/uri-list"));
    rig.server.wait_until("the negotiation", |state| {
        offer_state(&state.live_offers()[0]).action == Some(DndAction::Copy)
    });
    rig.server.run(|state| state.force_action(DndAction::Move));
    assert!(rig.drop_drag());
    assert!(matches!(
        handler.next(),
        Event::Drop {
            action: Action::Move,
            ..
        }
    ));
    rig.sync();
}

#[test]
fn a_drag_inside_our_own_window_is_delivered() {
    for style in BOTH_STYLES {
        for wanted in [Action::Copy, Action::Move, Action::Link] {
            let Some(mut rig) = Rig::new(style) else {
                return;
            };
            let (dnd, handler) = rig.attach(0);
            rig.press(0);
            let paths = many_paths(2000);
            dnd.start(&paths, &[Action::Copy], None).unwrap();
            rig.server
                .wait_until("the drag", |state| state.drag.is_some());
            rig.server.run(|state| state.hover(0, 5.0, 6.0));
            assert_eq!(handler.next(), Event::Enter { x: 5.0, y: 6.0 });
            rig.server.run(|state| state.motion(8.0, 9.0));
            assert_eq!(handler.next(), Event::Motion { x: 8.0, y: 9.0 });
            dnd.set_target(Some(wanted));
            rig.wait_accepted(Some("text/uri-list"));
            assert!(rig.drop_drag());
            assert_eq!(
                handler.next(),
                Event::Drop {
                    x: 8.0,
                    y: 9.0,
                    paths,
                    action: wanted
                }
            );
            assert_eq!(
                handler.next(),
                Event::SourceFinished {
                    action: Some(wanted)
                }
            );
            rig.wait_drag_over();
            rig.sync();
            handler.assert_silent();
        }
    }
}

#[test]
fn a_refused_drag_inside_our_own_window_is_cancelled() {
    for style in BOTH_STYLES {
        let Some(mut rig) = Rig::new(style) else {
            return;
        };
        let (dnd, handler) = rig.attach(0);
        rig.press(0);
        dnd.start(&["/a".into()], &[Action::Copy], None).unwrap();
        rig.server
            .wait_until("the drag", |state| state.drag.is_some());
        rig.server.run(|state| state.hover(0, 5.0, 6.0));
        assert_eq!(handler.next(), Event::Enter { x: 5.0, y: 6.0 });
        assert!(!rig.drop_drag());
        assert_eq!(handler.next(), Event::Leave);
        assert_eq!(handler.next(), Event::SourceFinished { action: None });
        rig.sync();
    }
}

#[test]
fn two_windows_share_one_device_and_get_their_own_events() {
    for style in BOTH_STYLES {
        let Some(mut rig) = Rig::new(style) else {
            return;
        };
        let (first, first_events) = rig.attach(0);
        let (second, second_events) = rig.attach(1);
        assert_eq!(rig.server.run(|state| state.devices.len()), 1);
        let source = External::files(b"file:///a\r\n", ANY);
        rig.drag_in(&source);
        first_events.next();
        first.set_target(Some(Action::Copy));
        rig.wait_accepted(Some("text/uri-list"));
        rig.server.run(|state| state.hover(1, 3.0, 4.0));
        assert_eq!(first_events.next(), Event::Leave);
        assert_eq!(second_events.next(), Event::Enter { x: 3.0, y: 4.0 });
        assert_eq!(first.incoming(), None);
        assert!(second.incoming().is_some());
        first.set_target(Some(Action::Copy));
        second.set_target(Some(Action::Move));
        rig.wait_accepted(Some("text/uri-list"));
        assert!(rig.drop_drag());
        assert!(matches!(
            second_events.next(),
            Event::Drop {
                action: Action::Move,
                ..
            }
        ));
        rig.sync();
        first_events.assert_silent();
    }
}

#[test]
fn closing_a_window_refuses_what_hovers_over_it() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (_kept, kept_events) = rig.attach(1);
    let (dnd, handler) = rig.attach(0);
    let source = External::files(b"file:///a\r\n", ANY);
    rig.drag_in(&source);
    handler.next();
    dnd.set_target(Some(Action::Move));
    rig.wait_accepted(Some("text/uri-list"));
    drop(dnd);
    rig.wait_accepted(None);
    assert!(!rig.drop_drag());
    assert!(source.has("cancelled"));
    rig.sync();
    kept_events.assert_silent();
}

#[test]
fn a_seat_that_disappears_ends_the_hover() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, handler) = rig.attach(0);
    rig.drag_in(&External::files(b"file:///a\r\n", ANY));
    handler.next();
    rig.server.run(|state| state.remove_seat());
    assert_eq!(handler.next(), Event::Leave);
    rig.server
        .wait_until("the device to go", |state| state.devices.is_empty());
    rig.press(0);
    assert_eq!(
        dnd.start(&["/a".into()], &[Action::Copy], None),
        Err(Error::NoButtonHeld)
    );
}

#[test]
fn input_devices_can_come_and_go() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, _handler) = rig.attach(0);
    rig.press(0);
    rig.server
        .run(|state| state.set_capabilities(Capability::empty()));
    rig.server
        .wait_until("fewer pointers", |state| state.pointers.len() == 1);
    assert_eq!(
        dnd.start(&["/a".into()], &[Action::Copy], None),
        Err(Error::NoButtonHeld)
    );
    rig.server
        .run(|state| state.set_capabilities(Capability::Pointer | Capability::Keyboard));
    rig.server
        .wait_until("the pointer", |state| state.pointers.len() == 2);
    rig.press(0);
    dnd.start(&["/a".into()], &[Action::Copy], None).unwrap();
}

#[test]
fn dropping_the_last_handle_ends_the_thread_and_keeps_the_display() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let alive = Arc::new(());
    let held = alive.clone();
    let dnd = unsafe {
        DragAndDrop::new(rig.display(), rig.surface(0), move |_| {
            let _ = &held;
        })
    }
    .unwrap();
    let clone = dnd.clone();
    drop(dnd);
    assert_eq!(Arc::strong_count(&alive), 2);
    drop(clone);
    assert_eq!(Arc::strong_count(&alive), 1);
    rig.server.wait_until("everything released", |state| {
        state.released_devices == 1
            && state.released_seats == 1
            && state.devices.is_empty()
            && state.primary_devices.is_empty()
            && state.pointers.len() == 1
            && state.keyboards.is_empty()
    });
    rig.sync();

    let (dnd, handler) = rig.attach(0);
    assert_eq!(rig.server.run(|state| state.devices.len()), 1);
    rig.press(0);
    dnd.start(&["/a".into()], &[Action::Copy], None).unwrap();
    rig.server
        .wait_until("the drag", |state| state.drag.is_some());
    rig.server.run(|state| state.cancel_drag());
    assert_eq!(handler.next(), Event::SourceFinished { action: None });
}

#[test]
fn dropping_the_handle_during_a_drag_releases_it() {
    let Some(mut rig) = Rig::new(Style::Hyprland) else {
        return;
    };
    let (dnd, _handler) = rig.attach(0);
    rig.press(0);
    let icon = Icon {
        width: 1,
        height: 1,
        rgba: vec![0; 4],
    };
    dnd.start(&["/a".into()], &[Action::Copy], Some(icon))
        .unwrap();
    rig.server
        .wait_until("the drag", |state| state.drag.is_some());
    drop(dnd);
    rig.server.wait_until("the drag to go", |state| {
        state.drag.is_none() && state.sources.is_empty()
    });
    rig.sync();
}

#[test]
fn a_closed_connection_gives_errors_and_no_hang() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, _handler) = rig.attach(0);
    rig.server.run(|state| state.close_client());
    assert!(rig.queue.roundtrip(&mut Toolkit).is_err());
    let started = Instant::now();
    wait_for("the error", || {
        dnd.start(&["/a".into()], &[Action::Copy], None) == Err(Error::Closed)
    });
    assert!(started.elapsed() < DEADLINE);
    dnd.set_target(Some(Action::Copy));
    assert_eq!(rig.try_attach(0).err(), Some(Error::Closed));
    drop(dnd);
}

#[test]
fn a_compositor_without_data_devices_is_reported() {
    let globals = Globals {
        data_device: None,
        ..Globals::default()
    };
    let Some(rig) = Rig::with(Style::Strict, globals) else {
        return;
    };
    assert_eq!(rig.try_attach(0).err(), Some(Error::Unsupported));
}

#[test]
fn a_wrong_object_is_not_taken_for_a_surface() {
    let Some(rig) = Rig::new(Style::Strict) else {
        return;
    };
    let seat = rig.queue.handle();
    let registry = rig.connection.display().get_registry(&seat, ());
    let pointer = NonNull::new(registry.id().as_ptr().cast()).unwrap();
    let result = unsafe { DragAndDrop::new(rig.display(), pointer, |_| {}) };
    assert_eq!(result.err(), Some(Error::InvalidSurface));
}

impl Dispatch<WlRegistry, ()> for Toolkit {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[test]
fn the_handler_can_change_the_target_but_cannot_wait() {
    let Some(rig) = Rig::new(Style::Strict) else {
        return;
    };
    let slot: Arc<Mutex<Option<DragAndDrop>>> = Arc::default();
    let (sender, events) = mpsc::channel();
    let dnd = unsafe {
        let slot = slot.clone();
        DragAndDrop::new(rig.display(), rig.surface(0), move |event| {
            if event == (Event::Enter { x: 10.0, y: 20.0 })
                && let Some(dnd) = &*slot.lock().unwrap()
            {
                dnd.set_target(Some(Action::Copy));
                let refused = dnd.start(&["/a".into()], &[Action::Copy], None);
                sender.send((event, refused.err())).unwrap();
            }
        })
    }
    .unwrap();
    *slot.lock().unwrap() = Some(dnd.clone());
    rig.drag_in(&External::files(b"file:///a\r\n", ANY));
    let (_, refused) = events.recv_timeout(DEADLINE).unwrap();
    assert_eq!(refused, Some(Error::CalledFromCallback));
    rig.wait_accepted(Some("text/uri-list"));
    slot.lock().unwrap().take();
}

#[test]
fn the_handler_can_drop_the_last_handle() {
    let Some(rig) = Rig::new(Style::Strict) else {
        return;
    };
    let slot: Arc<Mutex<Option<DragAndDrop>>> = Arc::default();
    let alive = Arc::new(());
    let held = alive.clone();
    let dnd = unsafe {
        let slot = slot.clone();
        DragAndDrop::new(rig.display(), rig.surface(0), move |_| {
            let _ = &held;
            drop(slot.lock().unwrap().take());
        })
    }
    .unwrap();
    *slot.lock().unwrap() = Some(dnd);
    rig.drag_in(&External::files(b"file:///a\r\n", ANY));
    wait_for("the end of the thread", || Arc::strong_count(&alive) == 1);
    rig.server
        .wait_until("the device to go", |state| state.devices.is_empty());
    std::mem::forget(rig.connection.clone());
}

struct Handles(RawDisplayHandle, RawWindowHandle);

impl HasDisplayHandle for Handles {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(unsafe { DisplayHandle::borrow_raw(self.0) })
    }
}

impl HasWindowHandle for Handles {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(unsafe { WindowHandle::borrow_raw(self.1) })
    }
}

struct NoHandles;

impl HasDisplayHandle for NoHandles {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

impl HasWindowHandle for NoHandles {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Err(HandleError::Unavailable)
    }
}

#[test]
fn window_handles_of_other_platforms_are_refused() {
    let handles = Handles(
        RawDisplayHandle::Xlib(XlibDisplayHandle::new(None, 0)),
        RawWindowHandle::Xlib(XlibWindowHandle::new(1)),
    );
    let result = DragAndDrop::from_handles(&handles, |_| {});
    assert_eq!(result.err(), Some(Error::NotWayland));
    let result = DragAndDrop::from_handles(&NoHandles, |_| {});
    assert_eq!(result.err(), Some(Error::HandleUnavailable));
}

#[test]
fn window_handles_of_a_wayland_window_work_through_a_trait_object() {
    trait Window: HasWindowHandle + HasDisplayHandle {}
    impl<T: HasWindowHandle + HasDisplayHandle> Window for T {}

    let Some(rig) = Rig::new(Style::Hyprland) else {
        return;
    };
    let handles = Handles(
        RawDisplayHandle::Wayland(WaylandDisplayHandle::new(rig.display())),
        RawWindowHandle::Wayland(WaylandWindowHandle::new(rig.surface(0))),
    );
    let window: &dyn Window = &handles;
    let (sender, events) = mpsc::channel();
    let _dnd = DragAndDrop::from_handles(window, move |event| {
        let _ = sender.send(event);
    })
    .unwrap();
    rig.drag_in(&External::files(b"file:///a\r\n", ANY));
    let event = events.recv_timeout(DEADLINE).unwrap();
    assert_eq!(event, Event::Enter { x: 10.0, y: 20.0 });
}

#[test]
fn handles_can_be_shared_between_threads() {
    fn check<T: Send + Sync + Clone + std::fmt::Debug>() {}
    check::<DragAndDrop>();
    check::<Error>();
    check::<Event>();
}

#[test]
fn a_toolkit_that_reads_the_same_display_does_not_disturb_drags() {
    let Some(rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (dnd, handler) = rig.attach(0);
    let Rig {
        mut queue,
        connection,
        server,
        surfaces,
    } = rig;
    let (stop, stopped) = mpsc::channel::<()>();
    let toolkit = thread::spawn(move || {
        while stopped.try_recv() == Err(mpsc::TryRecvError::Empty) {
            queue.roundtrip(&mut Toolkit).unwrap();
        }
    });
    for round in 1..=30 {
        server.run(|state| {
            state.pointer_enter(0);
            state.press(LEFT);
        });
        wait_for("the press", || {
            dnd.start(&["/a".into()], &[Action::Copy], None) == Ok(())
        });
        server.wait_until("the drag", move |state| {
            state.starts.len() == round && state.drag.is_some()
        });
        server.run(|state| state.hover(0, 1.0, 1.0));
        assert_eq!(handler.next(), Event::Enter { x: 1.0, y: 1.0 });
        dnd.set_target(Some(Action::Copy));
        server.wait_until("accept", |state| {
            state
                .live_offers()
                .iter()
                .any(|offer| offer_state(offer).action == Some(DndAction::Copy))
        });
        assert!(server.run(|state| state.drop_drag()));
        assert!(matches!(handler.next(), Event::Drop { .. }));
        assert!(matches!(
            handler.next(),
            Event::SourceFinished { action: Some(_) }
        ));
    }
    stop.send(()).unwrap();
    toolkit.join().unwrap();
    drop(dnd);
    assert!(connection.protocol_error().is_none());
    drop(surfaces);
}

#[test]
fn handles_can_come_and_go_while_another_thread_reads() {
    let Some(rig) = Rig::new(Style::Strict) else {
        return;
    };
    let display = rig.display();
    let surface = rig.surface(0);
    let Rig {
        mut queue,
        connection,
        server,
        surfaces,
    } = rig;
    let (stop, stopped) = mpsc::channel::<()>();
    let toolkit = thread::spawn(move || {
        while stopped.try_recv() == Err(mpsc::TryRecvError::Empty) {
            queue.roundtrip(&mut Toolkit).unwrap();
        }
    });
    for _ in 0..100 {
        drop(unsafe { DragAndDrop::new(display, surface, |_| {}) }.unwrap());
    }
    stop.send(()).unwrap();
    toolkit.join().unwrap();
    assert!(connection.protocol_error().is_none());
    server.wait_until("no device", |state| state.devices.is_empty());
    drop(surfaces);
}

#[test]
fn looking_for_another_display_does_not_keep_a_worker_alive() {
    let Some(rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (stop, stopped) = mpsc::channel::<()>();
    let seeker = thread::spawn(move || {
        while stopped.try_recv() == Err(mpsc::TryRecvError::Empty) {
            let workers = WORKERS.lock().unwrap().clone();
            for _ in 0..200 {
                assert!(find(&workers, 1).is_none());
            }
        }
    });
    let mut early = 0;
    for _ in 0..200 {
        let worker = unsafe { Worker::for_display(rig.display()) }.unwrap();
        let ended = worker.ended();
        thread::sleep(Duration::from_micros(200));
        drop(worker);
        early += usize::from(ended.upgrade().is_some());
    }
    stop.send(()).unwrap();
    seeker.join().unwrap();
    assert_eq!(early, 0);
}

#[test]
fn offers_nobody_looked_at_yet_are_destroyed_with_the_last_handle() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let worker = unsafe { Worker::for_display(rig.display()) }.unwrap();
    let surface = unsafe { crate::foreign::surface(worker.connection(), rig.surface(0)) }.unwrap();
    let (entered, waiting) = mpsc::channel();
    let (resume, resumed) = mpsc::channel::<()>();
    let events = Box::new(move |event| {
        if matches!(event, Event::Enter { .. }) {
            entered.send(()).unwrap();
            resumed.recv().unwrap();
        }
    });
    worker
        .ask(|reply| Command::AddWindow {
            id: 0,
            surface,
            events,
            incoming: Arc::default(),
            reply,
        })
        .unwrap()
        .unwrap();
    rig.focus();
    rig.drag_in(&External::files(b"file:///a\r\n", ANY));
    waiting.recv_timeout(DEADLINE).unwrap();
    rig.server.run(|state| {
        for _ in 0..10 {
            let source = External::new(&[("text/plain", Reply::Nothing)], None);
            state.select(Some(Origin::External(source)));
        }
    });
    rig.sync();
    let ending = thread::spawn(move || drop(worker));
    thread::sleep(Duration::from_millis(100));
    resume.send(()).unwrap();
    ending.join().unwrap();
    rig.server
        .wait_until("the device to go", |state| state.devices.is_empty());
    let left = rig.server.run(|state| state.poke_offers());
    rig.sync();
    assert_eq!(left, 0);
}

#[test]
fn a_second_device_of_the_same_program_would_see_no_drops() {
    let globals = Globals::default();
    for (style, visible) in [(Style::Strict, true), (Style::Hyprland, false)] {
        let Some(mut rig) = Rig::with(style, globals) else {
            return;
        };
        let (list, _queue) = registry_queue_init::<Toolkit>(&rig.connection).unwrap();
        let handle = rig.queue.handle();
        let manager: WlDataDeviceManager = list.bind(&handle, 1..=3, ()).unwrap();
        let seat: WlSeat = list.bind(&handle, 1..=7, ()).unwrap();
        manager.get_data_device(&seat, &handle, ());
        rig.sync();
        let (_dnd, handler) = rig.attach(0);
        assert_eq!(rig.server.run(|state| state.devices.len()), 2);
        rig.drag_in(&External::files(b"file:///a\r\n", ANY));
        rig.sync();
        if visible {
            assert_eq!(handler.next(), Event::Enter { x: 10.0, y: 20.0 });
        } else {
            thread::sleep(Duration::from_millis(50));
            handler.assert_silent();
        }
    }
}

#[test]
fn clipboard_and_drag_and_drop_share_the_first_device() {
    for clipboard_first in [true, false] {
        let Some(mut rig) = Rig::new(Style::Hyprland) else {
            return;
        };
        let early = clipboard_first.then(|| rig.clipboard());
        let (dnd, handler) = rig.attach(0);
        let clipboard = early.unwrap_or_else(|| rig.clipboard());
        assert_eq!(rig.server.run(|state| state.devices.len()), 1);

        rig.focus();
        clipboard.store("copied in a text field");
        rig.server
            .wait_until("the selection", |state| state.selection.is_some());
        rig.sync();
        assert_eq!(clipboard.load().unwrap(), "copied in a text field");

        let source = External::files(b"file:///a\r\n", ANY);
        rig.drag_in(&source);
        assert_eq!(handler.next(), Event::Enter { x: 10.0, y: 20.0 });
        dnd.set_target(Some(Action::Copy));
        rig.wait_accepted(Some("text/uri-list"));
        assert_eq!(clipboard.load().unwrap(), "copied in a text field");
        assert!(rig.drop_drag());
        assert!(matches!(handler.next(), Event::Drop { .. }));
        assert_eq!(clipboard.load().unwrap(), "copied in a text field");

        drop(dnd);
        assert_eq!(clipboard.load().unwrap(), "copied in a text field");
        assert_eq!(rig.server.run(|state| state.devices.len()), 1);
        drop(clipboard);
        rig.server
            .wait_until("the device to go", |state| state.devices.is_empty());
        rig.sync();
    }
}

#[test]
fn clipboard_reads_what_other_programs_copied() {
    let bytes = |text: &[u8]| Reply::Bytes(Arc::from(text));
    let long = "line\r\n".repeat(50_000);
    let long_lf = "line\n".repeat(50_000);
    let cases = [
        (
            vec![("text/plain;charset=utf-8", bytes(b"a\r\nb\rc"))],
            "a\nb\nc",
        ),
        (vec![("UTF8_STRING", bytes(b"a\r\nb"))], "a\r\nb"),
        (vec![("text/plain", bytes(b"\xffx"))], "\u{fffd}x"),
        (vec![("TEXT/PLAIN", bytes(b"upper"))], "upper"),
        (
            vec![
                ("text/plain", bytes(b"worse")),
                ("text/plain;charset=utf-8", bytes(b"better")),
            ],
            "better",
        ),
        (vec![("text/plain", Reply::Nothing)], ""),
        (
            vec![("text/plain;charset=utf-8", bytes(long.as_bytes()))],
            &long_lf,
        ),
    ];
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let clipboard = rig.clipboard();
    rig.focus();
    for (mimes, expected) in cases {
        let source = External::new(&mimes, None);
        rig.server
            .run(move |state| state.select(Some(Origin::External(source))));
        rig.sync();
        assert_eq!(clipboard.load().unwrap(), expected);
    }
}

#[test]
fn clipboard_errors_are_reported() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let clipboard = rig.clipboard();
    let message = |result: std::io::Result<String>| result.unwrap_err().to_string();
    clipboard.store("ignored without focus");
    assert_eq!(
        message(clipboard.load()),
        "The window does not have keyboard focus."
    );
    rig.focus();
    assert_eq!(message(clipboard.load()), "The clipboard is empty.");
    assert_eq!(message(clipboard.load_primary()), "The clipboard is empty.");
    let image = External::new(&[("image/png", Reply::Nothing)], None);
    rig.server
        .run(move |state| state.select(Some(Origin::External(image))));
    rig.sync();
    assert_eq!(
        message(clipboard.load()),
        "The clipboard does not contain text."
    );
    rig.server.run(|state| state.unfocus_keyboard(0));
    rig.sync();
    assert_eq!(
        message(clipboard.load()),
        "The window does not have keyboard focus."
    );
    let none = unsafe { Clipboard::new(std::ptr::null_mut()) };
    assert_eq!(
        message(none.load()),
        "The connection to the compositor is closed."
    );
    none.store("x");
}

#[test]
fn clipboard_does_not_hang_on_a_silent_program() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let clipboard = rig.clipboard();
    rig.focus();
    let source = External::new(&[("text/plain", Reply::Silence)], None);
    rig.server.run({
        let source = source.clone();
        move |state| state.select(Some(Origin::External(source)))
    });
    rig.sync();
    let error = clipboard.load().unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    assert!(source.silent_pipes_are_closed());
}

#[test]
fn clipboard_replaces_its_own_text_and_drops_the_old_source() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let clipboard = rig.clipboard();
    rig.focus();
    let long = "0123456789".repeat(30_000);
    for text in ["first", "", long.as_str(), "last\r\nline"] {
        let count = rig.server.run(|state| state.sources.len());
        clipboard.store(text);
        rig.server.wait_until("a single source", move |state| {
            state.sources.len() == 1 && state.selection.is_some() && count <= 1
        });
        wait_for("the new text", || {
            clipboard.load().ok() == Some(text.replace("\r\n", "\n"))
        });
    }
    let other = External::new(&[("text/plain", Reply::Nothing)], None);
    rig.server
        .run(move |state| state.select(Some(Origin::External(other))));
    rig.server
        .wait_until("no source", |state| state.sources.is_empty());
    rig.sync();
}

#[test]
fn primary_selection_is_separate_from_the_clipboard() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let clipboard = rig.clipboard();
    rig.focus();
    clipboard.store("clipboard");
    for text in ["selected", "selected again"] {
        clipboard.store_primary(text);
        wait_for("the primary text", || {
            clipboard.load_primary().ok().as_deref() == Some(text)
        });
    }
    wait_for("the text", || {
        clipboard.load().ok().as_deref() == Some("clipboard")
    });
    rig.sync();
}

#[test]
fn clipboard_works_without_a_primary_selection() {
    let globals = Globals {
        primary: false,
        ..Globals::default()
    };
    let Some(mut rig) = Rig::with(Style::Strict, globals) else {
        return;
    };
    let clipboard = rig.clipboard();
    rig.focus();
    clipboard.store_primary("ignored");
    assert!(clipboard.load_primary().is_err());
    clipboard.store("text");
    wait_for("the text", || {
        clipboard.load().ok().as_deref() == Some("text")
    });
}

#[test]
fn the_files_are_listed_while_they_hover() {
    for style in BOTH_STYLES {
        for (actions, expected) in [
            (ANY, vec![Action::Copy, Action::Move]),
            (DndAction::Copy, vec![Action::Copy]),
        ] {
            let Some(mut rig) = Rig::new(style) else {
                return;
            };
            let (dnd, handler) = rig.attach(0);
            rig.drag_in(&External::files(b"file:///a%20b\r\nfile:///c\r\n", actions));
            assert!(matches!(handler.any(), Event::Enter { .. }));
            assert_eq!(
                handler.any(),
                Event::Files {
                    paths: vec!["/a b".into(), "/c".into()],
                    actions: expected,
                }
            );
            dnd.set_target(Some(Action::Copy));
            rig.wait_accepted(Some("text/uri-list"));
            assert!(rig.drop_drag());
            assert!(matches!(handler.any(), Event::Drop { .. }));
            rig.sync();
        }
    }
}

#[test]
fn files_are_listed_after_the_position_is_known() {
    let Some(mut rig) = Rig::new(Style::Hyprland) else {
        return;
    };
    let (_dnd, handler) = rig.attach(0);
    let source = External::files(b"file:///a\r\n", ANY);
    rig.server.run({
        let source = source.clone();
        move |state| {
            state.drag_from_outside(&source);
            state.enter(0, 1.0, 1.0);
        }
    });
    wait_for("the request", || source.has("send:text/uri-list"));
    thread::sleep(Duration::from_millis(30));
    rig.sync();
    assert!(handler.events.try_recv().is_err());
    rig.server.run(|state| state.motion(2.0, 3.0));
    assert_eq!(handler.any(), Event::Enter { x: 2.0, y: 3.0 });
    assert!(matches!(handler.any(), Event::Files { .. }));
}

#[test]
fn a_list_that_comes_after_the_drag_left_is_ignored() {
    let Some(mut rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (_dnd, handler) = rig.attach(0);
    let source = External::new(&[("text/uri-list", Reply::Silence)], Some(ANY));
    rig.drag_in(&source);
    assert!(matches!(handler.any(), Event::Enter { .. }));
    wait_for("the request", || source.has("send:text/uri-list"));
    rig.server.run(|state| state.unhover());
    assert_eq!(handler.any(), Event::Leave);
    source.answer_late(b"file:///a\r\n");
    thread::sleep(Duration::from_millis(30));
    rig.sync();
    assert!(handler.events.try_recv().is_err());
}

#[test]
fn our_own_files_are_not_listed_again() {
    for style in BOTH_STYLES {
        let Some(mut rig) = Rig::new(style) else {
            return;
        };
        let (dnd, handler) = rig.attach(0);
        rig.press(0);
        dnd.start(&["/a".into()], &[Action::Copy, Action::Move], None)
            .unwrap();
        rig.server
            .wait_until("the drag", |state| state.drag.is_some());
        rig.server.run(|state| state.hover(0, 10.0, 20.0));
        assert!(matches!(handler.any(), Event::Enter { .. }));
        thread::sleep(Duration::from_millis(30));
        rig.sync();
        assert!(
            !handler
                .events
                .try_iter()
                .any(|event| matches!(event, Event::Files { .. }))
        );
    }
}

#[test]
fn a_token_activates_the_right_window() {
    let Some(rig) = Rig::new(Style::Strict) else {
        return;
    };
    let (_first, _) = rig.attach(0);
    let (second, _) = rig.attach(1);
    second.activate("a\0b".into());
    second.activate("token-1".into());
    rig.server.wait_until("the activation", |state| {
        state.activations == [("token-1".to_string(), 1)]
    });
}

#[test]
fn a_compositor_without_activation_is_no_problem() {
    let globals = Globals {
        activation: false,
        ..Globals::default()
    };
    let Some(mut rig) = Rig::with(Style::Strict, globals) else {
        return;
    };
    let (handle, events) = rig.attach(0);
    handle.activate("token-1".into());
    rig.sync();
    events.assert_silent();
}
