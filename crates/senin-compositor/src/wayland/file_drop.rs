//! Copy-only file offers from native Senin windows to Wayland data devices.
//! Each completed offer owns its original selection, even across a second drag.
use super::{
    Client, Desktop, DisplayHandle, Protocol, Resource, Server, WlSurface, SERIAL_COUNTER,
};
use crate::{
    file_uris::{encode, URI_LIST},
    geometry::Point,
    shell::history::Clip,
};
use smithay::reexports::wayland_server::{
    protocol::{
        wl_data_device::WlDataDevice,
        wl_data_device_manager::DndAction,
        wl_data_offer::{Request, WlDataOffer},
    },
    DataInit, Dispatch,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

struct FileOffer;
struct Target {
    device: WlDataDevice,
    offer: WlDataOffer,
    accepted: bool,
    copy: bool,
    pending: Option<std::os::fd::OwnedFd>,
}

struct Drag {
    surface: WlSurface,
    point: Point,
    targets: Vec<Target>,
}
struct Release {
    started: Instant,
    clip: Arc<Clip>,
    phase: Phase,
}

enum Phase {
    Negotiate,
    Sending,
    Motion(Instant),
}

#[derive(Default)]
pub(super) struct Drops {
    drag: Option<Drag>,
    released: Option<Release>,
    completed: Vec<(WlDataOffer, Arc<Clip>, Instant)>,
}

impl Drag {
    fn enter(dh: &DisplayHandle, surface: WlSurface, point: Point) -> Option<Self> {
        let client = surface.client()?;
        // This compositor has one seat. Enumerate only this destination's
        // data devices on enter, never on every pointer movement.
        let mut ids = Vec::new();
        dh.backend_handle()
            .with_all_objects_for(client.id(), |id| {
                if id.interface().name == WlDataDevice::interface().name && ids.len() < 16 {
                    ids.push(id);
                }
            })
            .ok()?;
        let mut targets = Vec::new();
        for id in ids {
            let Ok(device) = WlDataDevice::from_id(dh, id) else {
                continue;
            };
            let Ok(offer) =
                client.create_resource::<WlDataOffer, _, Protocol>(dh, device.version(), FileOffer)
            else {
                continue;
            };
            device.data_offer(&offer);
            offer.offer(URI_LIST.into());
            if device.version() >= 3 {
                offer.source_actions(DndAction::Copy);
            }
            device.enter(
                SERIAL_COUNTER.next_serial().into(),
                &surface,
                point.x.into(),
                point.y.into(),
                Some(&offer),
            );
            targets.push(Target {
                copy: device.version() < 3,
                accepted: false,
                pending: None,
                device,
                offer,
            });
        }
        Some(Self {
            surface,
            point,
            targets,
        })
    }
    fn ready(
        &mut self,
        release: &mut Release,
        clipboard: &mut super::clipboard::Clipboard,
        time: u32,
    ) -> bool {
        let mut accepted = false;
        for t in &mut self.targets {
            if t.accepted && t.copy && t.offer.is_alive() {
                accepted = true;
                if let Some(fd) = t.pending.take() {
                    clipboard.send(fd, release.clip.clone());
                    release.phase = Phase::Sending;
                }
            }
        }
        let expired = release.started.elapsed() >= Duration::from_millis(350);
        match release.phase {
            Phase::Negotiate => accepted || expired,
            Phase::Sending if clipboard.sending(&release.clip) => false,
            Phase::Motion(sent) if sent.elapsed() < Duration::from_millis(32) => false,
            Phase::Motion(_) if accepted || expired => true,
            _ => {
                // Chromium checks the page asynchronously after reading the URI
                // list. Repeat the final motion while the drop zone negotiates.
                for t in &self.targets {
                    t.device
                        .motion(time, self.point.x.into(), self.point.y.into());
                }
                release.phase = Phase::Motion(Instant::now());
                false
            }
        }
    }

    fn motion(&mut self, time: u32, point: Point) {
        if self.point == point {
            return;
        }
        self.point = point;
        for t in &self.targets {
            t.device.motion(time, point.x.into(), point.y.into());
        }
    }
}

impl Drops {
    fn end(&mut self, payload: Option<Arc<Clip>>) {
        let Some(drag) = self.drag.take() else { return };
        for t in drag.targets {
            if let Some(clip) = payload
                .as_ref()
                .filter(|_| t.accepted && t.copy && t.offer.is_alive() && t.device.is_alive())
            {
                t.device.drop();
                if self.completed.len() >= 16 {
                    self.completed.remove(0);
                }
                self.completed.push((t.offer, clip.clone(), Instant::now()));
            } else {
                t.device.leave();
            }
        }
    }
}

impl Server {
    pub(crate) fn negotiating_drop(&self) -> bool {
        self.protocol.drops.released.is_some() || self.receiver.pending()
    }

    pub(crate) fn update_file_drag(&mut self, desktop: &mut Desktop) {
        let released = desktop.released_over_files.take();
        if self.protocol.dragging {
            self.protocol.destination = released.or_else(|| desktop.files_target());
        }
        let drops = &mut self.protocol.drops;
        drops
            .completed
            .retain(|(o, _, start)| o.is_alive() && start.elapsed() < Duration::from_secs(30));
        let time = self.start.elapsed().as_millis() as u32;
        let clipboard = &mut self.protocol.clipboard;
        if let Some(mut release) = drops.released.take() {
            if desktop.greeter.is_some()
                || desktop.dragging_files()
                || desktop.wayland_drop.is_some()
            {
                drops.end(None);
            } else if let Some(drag) = &mut drops.drag {
                if !drag.surface.is_alive() || release.started.elapsed() > Duration::from_secs(2) {
                    drops.end(None);
                } else if drag.ready(&mut release, clipboard, time) {
                    drops.end(Some(release.clip));
                } else {
                    drops.released = Some(release);
                    return;
                }
            }
        }
        let released = desktop.wayland_drop.take();
        let target = released
            .as_ref()
            .map(|(v, p, _)| (v.clone(), *p))
            .or_else(|| desktop.file_drag_target());
        let Some((view, point)) = target else {
            drops.end(None);
            return;
        };
        let surface = view.top.wl_surface();
        if drops.drag.as_ref().is_none_or(|d| d.surface != *surface) {
            drops.end(None);
            drops.drag = Drag::enter(&self.protocol.handle, surface.clone(), point);
        }
        if let Some(drag) = &mut drops.drag {
            drag.motion(time, point);
        }
        if let Some((_, _, paths)) = released {
            drops.released = encode(&paths).map(|s| Release {
                started: Instant::now(),
                clip: Arc::new(Clip::Text(s)),
                phase: Phase::Negotiate,
            });
        }
    }
}

impl Dispatch<WlDataOffer, FileOffer> for Protocol {
    fn request(
        state: &mut Self,
        _: &Client,
        offer: &WlDataOffer,
        request: Request,
        _: &FileOffer,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let drops = &mut state.drops;
        match request {
            Request::Receive { mime_type, fd } if mime_type == URI_LIST => {
                if let Some((_, clip, _)) = drops.completed.iter().find(|(o, _, _)| o == offer) {
                    state.clipboard.send(fd, clip.clone());
                } else if let Some(target) = drops
                    .drag
                    .as_mut()
                    .and_then(|d| d.targets.iter_mut().find(|t| t.offer == *offer))
                {
                    // Chromium requests data on enter. Keep the pipe until the user
                    // releases over this target. Leaving closes it without sending paths.
                    target.pending = Some(fd);
                }
            }
            Request::Destroy | Request::Finish => drops.completed.retain(|(o, _, _)| o != offer),
            _ => {
                let Some(t) = drops
                    .drag
                    .as_mut()
                    .and_then(|d| d.targets.iter_mut().find(|t| t.offer == *offer))
                else {
                    return;
                };
                match request {
                    Request::Accept { mime_type, .. } => {
                        t.accepted = mime_type.as_deref() == Some(URI_LIST)
                    }
                    Request::SetActions { dnd_actions, .. } => {
                        t.copy = dnd_actions
                            .into_result()
                            .is_ok_and(|a| a.contains(DndAction::Copy));
                        offer.action(if t.copy {
                            DndAction::Copy
                        } else {
                            DndAction::None
                        });
                    }
                    _ => {}
                }
            }
        }
    }
}
