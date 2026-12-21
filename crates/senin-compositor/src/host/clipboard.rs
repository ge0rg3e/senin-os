use crate::shell::history::{Clip, PNG_LIMIT};
use std::time::{Duration, Instant};
use x11rb::protocol::xfixes;

use senin_display::MAX_CLIPBOARD_BYTES;
use x11rb::{
    connection::Connection,
    protocol::{xproto::*, Event},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
    COPY_FROM_PARENT, CURRENT_TIME, NONE,
};

use crate::{state::PasteTarget, Error};

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        CLIPBOARD,
        TARGETS,
        TEXT,
        UTF8_STRING,
        INCR,
        SENIN_CLIPBOARD,
        PNG: b"image/png",
    }
}

const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Clipboard {
    text: String,
    image: Option<Vec<u8>>,
    bridge: Option<Bridge>,
}

struct Bridge {
    atoms: Atoms,
    root: Window,
    incoming: Option<Incoming>,
    observed: Option<Clip>,
    owner: Window,
}

struct Incoming {
    window: Window,
    client: Option<PasteTarget>,
    deadline: Instant,
    target: Atom,
    incremental: bool,
    received: Vec<u8>,
}

impl Clipboard {
    pub fn enable_x11(
        &mut self,
        connection: &RustConnection,
        root: Window,
        owner: Window,
    ) -> Result<(), Error> {
        self.bridge = Some(Bridge {
            atoms: Atoms::new(connection)?.reply()?,
            root,
            incoming: None,
            observed: None,
            owner,
        });
        let bridge = self.bridge.as_ref().unwrap();
        xfixes::query_version(connection, 5, 0)?.reply()?;
        xfixes::select_selection_input(
            connection,
            owner,
            bridge.atoms.CLIPBOARD,
            xfixes::SelectionEventMask::SET_SELECTION_OWNER,
        )?
        .check()?;
        Ok(())
    }

    pub fn copy(
        &mut self,
        connection: &RustConnection,
        owner: Window,
        text: String,
    ) -> Result<(), Error> {
        self.image = None;
        self.text = text;

        if let Some(bridge) = &mut self.bridge {
            bridge.finish(connection, String::new());
            connection.set_selection_owner(owner, bridge.atoms.CLIPBOARD, CURRENT_TIME)?;
            // PRIMARY is the conventional X11 selection for middle-click paste.
            // Keep it in sync with the explicit clipboard so native and external
            // applications share the same copied text.
            connection.set_selection_owner(owner, AtomEnum::PRIMARY.into(), CURRENT_TIME)?;
            connection.flush()?;
        }
        Ok(())
    }

    pub fn copy_image(
        &mut self,
        connection: &RustConnection,
        owner: Window,
        png: Vec<u8>,
    ) -> Result<(), Error> {
        if let Some(bridge) = &mut self.bridge {
            bridge.finish(connection, String::new());
            connection
                .set_selection_owner(owner, bridge.atoms.CLIPBOARD, CURRENT_TIME)?
                .check()?;
        }
        self.image = Some(png);
        Ok(())
    }

    pub fn observed(&mut self) -> Option<Clip> {
        self.bridge.as_mut()?.observed.take()
    }

    pub fn paste(
        &mut self,
        connection: &RustConnection,
        window: Window,
        client: PasteTarget,
    ) -> Result<Option<String>, Error> {
        let local = || {
            if self.image.is_some() {
                String::new()
            } else {
                self.text.clone()
            }
        };
        let Some(bridge) = &mut self.bridge else {
            return Ok(Some(local()));
        };
        let owner = connection
            .get_selection_owner(bridge.atoms.CLIPBOARD)?
            .reply()?
            .owner;
        if owner == window {
            return Ok(Some(local()));
        }
        if owner == NONE {
            return Ok(Some(String::new()));
        }
        bridge.request(connection, Some(client), bridge.atoms.UTF8_STRING)?;
        Ok(None)
    }

    pub fn expire(&mut self, connection: &RustConnection) {
        if let Some(bridge) = self.bridge.as_mut().filter(|bridge| {
            bridge
                .incoming
                .as_ref()
                .is_some_and(|request| Instant::now() >= request.deadline)
        }) {
            bridge.finish(connection, String::new());
        }
    }

    pub fn event(
        &mut self,
        connection: &RustConnection,
        event: &Event,
    ) -> Result<Option<(PasteTarget, String)>, Error> {
        let Some(bridge) = &mut self.bridge else {
            return Ok(None);
        };
        match event {
            Event::XfixesSelectionNotify(e)
                if e.selection == bridge.atoms.CLIPBOARD
                    && e.owner != bridge.owner
                    && e.owner != NONE =>
            {
                bridge.request(connection, None, bridge.atoms.TARGETS)?;
            }
            Event::SelectionRequest(request)
                if request.selection == bridge.atoms.CLIPBOARD
                    || request.selection == u32::from(AtomEnum::PRIMARY) =>
            {
                let image = self
                    .image
                    .as_deref()
                    .filter(|_| request.selection == bridge.atoms.CLIPBOARD);
                bridge.send(connection, request, &self.text, image)?;
            }
            Event::SelectionClear(event) if event.selection == bridge.atoms.CLIPBOARD => {
                self.image = None;
            }
            Event::SelectionNotify(reply)
                if bridge.incoming.as_ref().is_some_and(|incoming| {
                    reply.requestor == incoming.window
                        && reply.target == incoming.target
                        && reply.selection == bridge.atoms.CLIPBOARD
                }) =>
            {
                if reply.property == bridge.atoms.SENIN_CLIPBOARD {
                    return bridge.read(connection);
                }
                if let Some(incoming) = &mut bridge.incoming {
                    if incoming.target == bridge.atoms.TARGETS
                        || incoming.target == bridge.atoms.PNG
                    {
                        incoming.target = bridge.atoms.UTF8_STRING;
                        bridge.convert(connection)?;
                        return Ok(None);
                    }
                    if incoming.target == bridge.atoms.UTF8_STRING {
                        incoming.target = AtomEnum::STRING.into();
                        bridge.convert(connection)?;
                        return Ok(None);
                    }
                }
                return Ok(bridge.finish(connection, String::new()));
            }
            Event::PropertyNotify(property)
                if property.state == Property::NEW_VALUE
                    && property.atom == bridge.atoms.SENIN_CLIPBOARD
                    && bridge.incoming.as_ref().is_some_and(|incoming| {
                        incoming.incremental && incoming.window == property.window
                    }) =>
            {
                return bridge.read(connection);
            }
            _ => {}
        }
        Ok(None)
    }
}

impl Bridge {
    fn request(
        &mut self,
        connection: &RustConnection,
        client: Option<PasteTarget>,
        target: Atom,
    ) -> Result<(), Error> {
        // A fresh window isolates late replies from a previous conversion.
        self.finish(connection, String::new());
        let requestor = connection.generate_id()?;
        connection
            .create_window(
                COPY_FROM_PARENT as u8,
                requestor,
                self.root,
                0,
                0,
                1,
                1,
                0,
                WindowClass::INPUT_ONLY,
                COPY_FROM_PARENT,
                &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
            )?
            .check()?;
        self.incoming = Some(Incoming {
            window: requestor,
            client,
            deadline: Instant::now() + TIMEOUT,
            target,
            incremental: false,
            received: Vec::new(),
        });
        self.convert(connection)?;
        Ok(())
    }

    fn convert(&self, connection: &RustConnection) -> Result<(), Error> {
        if let Some(incoming) = &self.incoming {
            connection.convert_selection(
                incoming.window,
                self.atoms.CLIPBOARD,
                incoming.target,
                self.atoms.SENIN_CLIPBOARD,
                CURRENT_TIME,
            )?;
            connection.flush()?;
        }
        Ok(())
    }

    fn read(
        &mut self,
        connection: &RustConnection,
    ) -> Result<Option<(PasteTarget, String)>, Error> {
        let Some(incoming) = &mut self.incoming else {
            return Ok(None);
        };
        let limit = if incoming.target == self.atoms.PNG {
            PNG_LIMIT
        } else {
            MAX_CLIPBOARD_BYTES
        };
        let remaining = limit - incoming.received.len();
        let data = connection
            .get_property(
                true,
                incoming.window,
                self.atoms.SENIN_CLIPBOARD,
                AtomEnum::ANY,
                0,
                remaining.div_ceil(4) as u32,
            )?
            .reply()?;
        incoming.deadline = Instant::now() + TIMEOUT;
        if incoming.target == self.atoms.TARGETS {
            let has = |target| {
                data.value32()
                    .is_some_and(|mut atoms| atoms.any(|a| a == target))
            };
            incoming.target = if has(self.atoms.PNG) {
                self.atoms.PNG
            } else if has(self.atoms.UTF8_STRING) {
                self.atoms.UTF8_STRING
            } else if has(AtomEnum::STRING.into()) {
                AtomEnum::STRING.into()
            } else {
                return Ok(self.finish(connection, String::new()));
            };
            self.convert(connection)?;
            return Ok(None);
        }
        if data.type_ == self.atoms.INCR && !incoming.incremental && data.format == 32 {
            incoming.incremental = true;
            return Ok(None);
        }
        if data.type_ != incoming.target
            || data.format != 8
            || data.bytes_after != 0
            || data.value.len() > remaining
        {
            return Ok(self.finish(connection, String::new()));
        }
        let complete = !incoming.incremental || data.value.is_empty();
        incoming.received.extend(data.value);
        if !complete {
            return Ok(None);
        }
        let bytes = std::mem::take(&mut incoming.received);
        if incoming.target == self.atoms.PNG {
            self.observed = Some(Clip::Image(bytes));
            return Ok(self.finish(connection, String::new()));
        }
        let text = if incoming.target == u32::from(AtomEnum::STRING) {
            let converted: String = bytes.into_iter().map(char::from).collect();
            if converted.len() <= MAX_CLIPBOARD_BYTES {
                converted
            } else {
                String::new()
            }
        } else {
            String::from_utf8(bytes).unwrap_or_default()
        };
        Ok(self.finish(connection, text))
    }

    fn finish(
        &mut self,
        connection: &RustConnection,
        text: String,
    ) -> Option<(PasteTarget, String)> {
        let incoming = self.incoming.take()?;
        if let Ok(cookie) = connection.destroy_window(incoming.window) {
            cookie.ignore_error();
            let _ = connection.flush();
        }
        // An immediate native paste can replace the pending TARGETS query.
        // Keep the resulting text in history in either case.
        if !text.is_empty() {
            self.observed = Some(Clip::Text(text.clone()));
        }
        incoming.client.map(|client| (client, text))
    }

    fn send(
        &self,
        connection: &RustConnection,
        request: &SelectionRequestEvent,
        text: &str,
        image: Option<&[u8]>,
    ) -> Result<(), Error> {
        let property = if request.property == NONE {
            request.target
        } else {
            request.property
        };
        let latin1 = text.chars().all(|ch| ch as u32 <= 255);
        let delivered = if request.target == self.atoms.TARGETS {
            let mut targets = vec![self.atoms.TARGETS];
            if image.is_some() {
                targets.push(self.atoms.PNG);
            } else {
                targets.extend([self.atoms.UTF8_STRING, self.atoms.TEXT]);
                if latin1 {
                    targets.push(AtomEnum::STRING.into());
                }
            }
            connection
                .change_property32(
                    PropMode::REPLACE,
                    request.requestor,
                    property,
                    AtomEnum::ATOM,
                    &targets,
                )?
                .check()
                .is_ok()
        } else if let Some(bytes) = image {
            request.target == self.atoms.PNG
                && self.write(
                    connection,
                    request.requestor,
                    property,
                    self.atoms.PNG,
                    bytes,
                )?
        } else if request.target == self.atoms.UTF8_STRING || request.target == self.atoms.TEXT {
            self.write(
                connection,
                request.requestor,
                property,
                self.atoms.UTF8_STRING,
                text.as_bytes(),
            )?
        } else if latin1 && request.target == u32::from(AtomEnum::STRING) {
            let bytes: Vec<_> = text.chars().map(|ch| ch as u8).collect();
            self.write(
                connection,
                request.requestor,
                property,
                request.target,
                &bytes,
            )?
        } else {
            false
        };
        connection
            .send_event(
                false,
                request.requestor,
                EventMask::NO_EVENT,
                SelectionNotifyEvent {
                    response_type: SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: request.time,
                    requestor: request.requestor,
                    selection: request.selection,
                    target: request.target,
                    property: if delivered { property } else { NONE },
                },
            )?
            .ignore_error();
        connection.flush()?;
        Ok(())
    }

    fn write(
        &self,
        connection: &RustConnection,
        window: Window,
        property: Atom,
        type_: Atom,
        bytes: &[u8],
    ) -> Result<bool, Error> {
        let mut mode = PropMode::REPLACE;
        // Publish the full property before notifying the requester. Bound each
        // X11 request independently of the size of the selection.
        for chunk in bytes.chunks(32 * 1024) {
            if connection
                .change_property8(mode, window, property, type_, chunk)?
                .check()
                .is_err()
            {
                return Ok(false);
            }
            mode = PropMode::APPEND;
        }
        if bytes.is_empty() {
            return Ok(connection
                .change_property8(mode, window, property, type_, bytes)?
                .check()
                .is_ok());
        }
        Ok(true)
    }
}
