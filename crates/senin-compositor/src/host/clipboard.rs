use std::time::{Duration, Instant};

use senin_display::MAX_CLIPBOARD_BYTES;
use x11rb::{
    connection::Connection,
    protocol::{xproto::*, Event},
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
    COPY_FROM_PARENT, CURRENT_TIME, NONE,
};

use crate::{windows::WindowId, Error};

x11rb::atom_manager! {
    pub Atoms: AtomsCookie {
        CLIPBOARD,
        TARGETS,
        TEXT,
        UTF8_STRING,
        INCR,
        SENIN_CLIPBOARD,
    }
}

const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(super) struct Clipboard {
    text: String,
    bridge: Option<Bridge>,
}

struct Bridge {
    atoms: Atoms,
    root: Window,
    incoming: Option<Incoming>,
}

struct Incoming {
    window: Window,
    client: WindowId,
    deadline: Instant,
    target: Atom,
    incremental: bool,
    received: Vec<u8>,
}

impl Clipboard {
    pub fn enable_x11(&mut self, connection: &RustConnection, root: Window) -> Result<(), Error> {
        self.bridge = Some(Bridge {
            atoms: Atoms::new(connection)?.reply()?,
            root,
            incoming: None,
        });
        Ok(())
    }

    pub fn copy(
        &mut self,
        connection: &RustConnection,
        owner: Window,
        text: String,
    ) -> Result<(), Error> {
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

    pub fn paste(
        &mut self,
        connection: &RustConnection,
        window: Window,
        client: WindowId,
    ) -> Result<Option<String>, Error> {
        let Some(bridge) = &mut self.bridge else {
            return Ok(Some(self.text.clone()));
        };
        let owner = connection
            .get_selection_owner(bridge.atoms.CLIPBOARD)?
            .reply()?
            .owner;
        if owner == window {
            return Ok(Some(self.text.clone()));
        }
        if owner == NONE {
            return Ok(Some(String::new()));
        }
        // A fresh window isolates late replies from a previous conversion.
        bridge.finish(connection, String::new());
        let requestor = connection.generate_id()?;
        connection
            .create_window(
                COPY_FROM_PARENT as u8,
                requestor,
                bridge.root,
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
        bridge.incoming = Some(Incoming {
            window: requestor,
            client,
            deadline: Instant::now() + TIMEOUT,
            target: bridge.atoms.UTF8_STRING,
            incremental: false,
            received: Vec::new(),
        });
        bridge.convert(connection)?;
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
    ) -> Result<Option<(WindowId, String)>, Error> {
        let Some(bridge) = &mut self.bridge else {
            return Ok(None);
        };
        match event {
            Event::SelectionRequest(request)
                if request.selection == bridge.atoms.CLIPBOARD
                    || request.selection == u32::from(AtomEnum::PRIMARY) =>
            {
                bridge.send(connection, request, &self.text)?;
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

    fn read(&mut self, connection: &RustConnection) -> Result<Option<(WindowId, String)>, Error> {
        let Some(incoming) = &mut self.incoming else {
            return Ok(None);
        };
        let remaining = MAX_CLIPBOARD_BYTES - incoming.received.len();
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

    fn finish(&mut self, connection: &RustConnection, text: String) -> Option<(WindowId, String)> {
        let incoming = self.incoming.take()?;
        if let Ok(cookie) = connection.destroy_window(incoming.window) {
            cookie.ignore_error();
            let _ = connection.flush();
        }
        Some((incoming.client, text))
    }

    fn send(
        &self,
        connection: &RustConnection,
        request: &SelectionRequestEvent,
        text: &str,
    ) -> Result<(), Error> {
        let property = if request.property == NONE {
            request.target
        } else {
            request.property
        };
        let latin1 = text.chars().all(|ch| ch as u32 <= 255);
        let delivered = if request.target == self.atoms.TARGETS {
            let mut targets = vec![self.atoms.TARGETS, self.atoms.UTF8_STRING, self.atoms.TEXT];
            if latin1 {
                targets.push(AtomEnum::STRING.into());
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
