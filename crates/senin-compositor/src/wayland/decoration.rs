//! xdg-decoration negotiation. Commit changes with the associated surface,
//! so a delayed client never gets two title bars while changing mode.
use super::{Protocol, ToplevelSurface, View};
use smithay::{
    reexports::{
        wayland_protocols::xdg::decoration::zv1::server::{
            zxdg_decoration_manager_v1::ZxdgDecorationManagerV1 as Manager,
            zxdg_toplevel_decoration_v1::{
                Error, Mode, Request, ZxdgToplevelDecorationV1 as Decoration,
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

impl Protocol {
    fn decorate(&self, top: ToplevelSurface, mode: Mode) {
        let Some(view) = self.views.iter().find(|v| v.top == top) else {
            return;
        };
        let mut state = view.state.borrow_mut();
        state.decoration_destroyed = false;
        top.with_pending_state(|s| s.decoration_mode = Some(mode));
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
