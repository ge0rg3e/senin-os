//! xdg-decoration negotiation. Commit changes with the associated surface,
//! so a delayed client never gets two title bars while changing mode.
use super::{with_states, Protocol, ToplevelSurface, View, XdgToplevelSurfaceData};
pub(super) use smithay::reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode;
use smithay::{
    reexports::{
        wayland_protocols::xdg::decoration::zv1::server::{
            zxdg_decoration_manager_v1::ZxdgDecorationManagerV1 as Manager,
            zxdg_toplevel_decoration_v1::{
                Error, Request, ZxdgToplevelDecorationV1 as Decoration,
            },
        },
        wayland_server::{
            delegate_dispatch, delegate_global_dispatch, Client, DataInit, Dispatch, DisplayHandle,
            Resource, WEnum,
        },
    },
    wayland::shell::xdg::decoration::{
        XdgDecorationHandler, XdgDecorationManagerGlobalData, XdgDecorationState,
    },
};

delegate_global_dispatch!(Protocol: [Manager: XdgDecorationManagerGlobalData] => XdgDecorationState);
delegate_dispatch!(Protocol: [Manager: ()] => XdgDecorationState);

// Smithay owns the decoration resource. Its handler has no destruction hook,
// so also track when the next commit must revert to client decorations.
impl Dispatch<Decoration, ToplevelSurface> for Protocol {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &Decoration,
        request: Request,
        top: &ToplevelSurface,
        handle: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let Request::SetMode {
            mode: WEnum::Unknown(_),
        } = request
        {
            resource.post_error(Error::InvalidMode, "invalid decoration mode");
            return;
        }
        if matches!(request, Request::Destroy) {
            if let Some(view) = state.views.iter().find(|v| v.top == *top) {
                let mut pending = view.state.borrow_mut();
                pending.decoration_destroyed = true;
                pending.requested_decoration = None;
                if !top.is_initial_configure_sent() {
                    pending.server_decorated = false;
                }
            }
            top.with_pending_state(|s| s.decoration_mode = None);
        }
        <XdgDecorationState as Dispatch<Decoration, ToplevelSurface, Self>>::request(
            state, client, resource, request, top, handle, data_init,
        );
    }
}

// Some Chromium clients request server decorations by default even though
// they provide their own header when configured for client-side decoration.
fn client_header(id: &str) -> bool {
    let id = id.strip_suffix(".desktop").unwrap_or(id);
    [
        "spotify",
        "com.spotify.Client",
        "discord",
        "com.discordapp.Discord",
        "discordcanary",
        "discordptb",
    ]
    .iter()
    .any(|name| id.eq_ignore_ascii_case(name))
}

impl Protocol {
    // Metadata can arrive after get_toplevel_decoration. Never create a
    // decoration for clients which did not negotiate one.
    pub(super) fn refresh_decoration(&self, top: &ToplevelSurface) {
        let requested = self
            .views
            .iter()
            .find(|v| v.top == *top)
            .and_then(|v| v.state.borrow().requested_decoration);
        if let Some(mode) = requested {
            self.decorate(top.clone(), mode);
        }
    }

    fn decorate(&self, top: ToplevelSurface, mode: Mode) {
        let Some(view) = self.views.iter().find(|v| v.top == top) else {
            return;
        };
        let custom = with_states(top.wl_surface(), |states| {
            states
                .data_map
                .get::<XdgToplevelSurfaceData>()
                .is_some_and(|role| {
                    role.lock()
                        .unwrap()
                        .app_id
                        .as_deref()
                        .is_some_and(client_header)
                })
        });
        let mut state = view.state.borrow_mut();
        state.requested_decoration = Some(mode);
        state.decoration_destroyed = false;
        let mode = if custom { Mode::ClientSide } else { mode };
        let changed = top.with_pending_state(|s| s.decoration_mode.replace(mode) != Some(mode));
        if !changed {
            return;
        }
        if top.is_initial_configure_sent() {
            top.send_configure();
        } else {
            // Reserve the title bar in the first size suggestion.
            state.server_decorated = mode == Mode::ServerSide;
        }
    }
}

impl XdgDecorationHandler for Protocol {
    fn new_decoration(&mut self, top: ToplevelSurface) {
        self.decorate(top, Mode::ServerSide);
    }
    fn request_mode(&mut self, top: ToplevelSurface, mode: Mode) {
        self.decorate(top, mode);
    }
    fn unset_mode(&mut self, top: ToplevelSurface) {
        self.decorate(top, Mode::ServerSide);
    }
}

impl View {
    pub fn server_decorated(&self) -> bool {
        self.state.borrow().server_decorated
    }
    pub(super) fn committed_decoration(&self) -> bool {
        !self.state.borrow().decoration_destroyed
            && self.top.current_state().decoration_mode == Some(Mode::ServerSide)
    }
}

#[test]
fn custom_header_ids_are_exact_and_case_insensitive() {
    for name in [
        "spotify",
        "com.spotify.Client",
        "Discord",
        "com.discordapp.Discord.desktop",
    ] {
        assert!(client_header(name));
    }
    for name in ["", "spotify-helper", "org.example.Discord", "obs"] {
        assert!(!client_header(name));
    }
}
