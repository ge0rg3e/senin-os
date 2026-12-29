//! A private, unmapped drop surface lets Smithay negotiate native file drops
//! using the same seat, offer validation and cancellation as any other target.
//! Both ends run on the compositor loop. Never wait for the source to write.
use super::{Connection as Peer, Desktop, Display, Error, PollFd, PollFlags, Protocol, WlSurface};
use crate::{
    file_uris::{decode, URI_LIST},
    geometry::Point,
    windows::WindowId,
};
use std::{
    io::{self, Read},
    os::{fd::AsFd, unix::net::UnixStream},
    sync::Arc,
    time::{Duration, Instant},
};
use wayland_client::{
    backend::WaylandError,
    delegate_noop, event_created_child,
    protocol::{
        wl_compositor::WlCompositor,
        wl_data_device::{self, WlDataDevice},
        wl_data_device_manager::{DndAction, WlDataDeviceManager},
        wl_data_offer::{self, WlDataOffer},
        wl_registry::{self, WlRegistry},
        wl_seat::WlSeat,
        wl_surface,
    },
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
};

pub(super) type Target = (WindowId, Point);

pub(super) struct Receiver {
    pub surface: WlSurface,
    queue: EventQueue<State>,
    state: State,
}

#[derive(Default)]
struct State {
    seat: Option<WlSeat>,
    manager: Option<WlDataDeviceManager>,
    surface: Option<wl_surface::WlSurface>,
    offer: Option<WlDataOffer>,
    uri_list: bool,
    target: Option<Target>,
    transfer: Option<Transfer>,
}

struct Transfer {
    offer: WlDataOffer,
    target: Target,
    reader: io::PipeReader,
    bytes: Vec<u8>,
    start: Instant,
}

impl Receiver {
    pub fn new(display: &mut Display<Protocol>, protocol: &mut Protocol) -> Result<Self, Error> {
        let (server, socket) = UnixStream::pair()?;
        let mut dh = display.handle();
        let client = dh.insert_client(server, Arc::new(Peer::default()))?;
        let conn = Connection::from_socket(socket)?;
        let mut queue = conn.new_event_queue();
        let qh = queue.handle();
        conn.display().get_registry(&qh, ());
        let mut state = State::default();
        conn.flush()?;
        display.dispatch_clients(protocol)?;
        display.flush_clients()?;
        queue.prepare_read().ok_or("missing registry")?.read()?;
        queue.dispatch_pending(&mut state)?;
        let manager = state
            .manager
            .as_ref()
            .ok_or("missing data device manager")?;
        manager.get_data_device(state.seat.as_ref().ok_or("missing seat")?, &qh, ());
        conn.flush()?;
        display.dispatch_clients(protocol)?;
        let id = state
            .surface
            .as_ref()
            .ok_or("missing drop surface")?
            .id()
            .protocol_id();
        let surface = client.object_from_protocol_id(&dh, id)?;
        Ok(Self {
            surface,
            queue,
            state,
        })
    }

    pub fn poll_fds<'a>(&'a self, sources: &mut Vec<PollFd<'a>>) {
        sources.push(PollFd::new(&self.queue, PollFlags::IN));
        if let Some(t) = &self.state.transfer {
            sources.push(PollFd::new(&t.reader, PollFlags::IN));
        }
    }

    pub fn pending(&self) -> bool {
        self.state.transfer.is_some()
    }

    pub fn dispatch(
        &mut self,
        desktop: &mut Desktop,
        dropped: Option<Target>,
    ) -> Result<(), Error> {
        if dropped.is_some() {
            self.state.target = dropped;
        }
        if let Some(read) = self.queue.prepare_read() {
            match read.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
            }
        }
        self.queue.dispatch_pending(&mut self.state)?;
        if let Some(mut t) = self.state.transfer.take() {
            let mut chunk = [0; 8192];
            if desktop.greeter.is_none() && t.start.elapsed() < Duration::from_secs(5) {
                loop {
                    match t.reader.read(&mut chunk) {
                        Ok(0) => {
                            if let Some(paths) = decode(&t.bytes) {
                                if desktop.receive_files(t.target, paths) {
                                    t.offer.finish();
                                }
                            }
                            break;
                        }
                        Ok(n) if t.bytes.len() + n <= 4 * senin_display::MAX_DROP_BYTES => {
                            t.bytes.extend_from_slice(&chunk[..n])
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            self.state.transfer = Some(t);
                            self.queue.flush()?;
                            return Ok(());
                        }
                        _ => break,
                    }
                }
            }
            t.offer.destroy();
        }
        self.queue.flush()?;
        Ok(())
    }
}

delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ignore WlDataDeviceManager);

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        s: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name, interface, ..
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    s.surface = Some(
                        registry
                            .bind::<WlCompositor, _, _>(name, 1, qh, ())
                            .create_surface(qh, ()),
                    )
                }
                "wl_seat" => s.seat = Some(registry.bind(name, 1, qh, ())),
                "wl_data_device_manager" => s.manager = Some(registry.bind(name, 3, qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(
        s: &mut Self,
        offer: &WlDataOffer,
        event: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            if s.offer.as_ref() == Some(offer) && mime_type == URI_LIST {
                s.uri_list = true;
            }
        }
    }
}

impl Dispatch<WlDataDevice, ()> for State {
    event_created_child!(State, WlDataDevice, [wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ())]);
    fn event(
        s: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                if let Some(old) = s.offer.replace(id) {
                    old.destroy();
                }
                s.uri_list = false;
            }
            wl_data_device::Event::Enter {
                serial,
                id: Some(offer),
                ..
            } => {
                if s.uri_list && s.transfer.is_none() && s.offer.as_ref() == Some(&offer) {
                    offer.accept(serial, Some(URI_LIST.into()));
                    offer.set_actions(DndAction::Copy, DndAction::Copy);
                } else {
                    offer.accept(serial, None);
                }
            }
            wl_data_device::Event::Drop => {
                if let (Some(target), Some(offer)) = (s.target.take(), s.offer.as_ref()) {
                    if let Ok((reader, writer)) = io::pipe() {
                        if rustix::io::ioctl_fionbio(&reader, true).is_ok() {
                            offer.receive(URI_LIST.into(), writer.as_fd());
                            s.transfer = Some(Transfer {
                                target,
                                offer: s.offer.take().unwrap(),
                                reader,
                                bytes: Vec::new(),
                                start: Instant::now(),
                            });
                        }
                    }
                }
            }
            wl_data_device::Event::Leave => {
                s.target = None;
                if let Some(offer) = s.offer.take() {
                    offer.destroy();
                }
            }
            _ => {}
        }
    }
}
