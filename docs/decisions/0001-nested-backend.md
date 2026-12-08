# 0001. Start with Smithay and one nested EGL output

Superseded by [0002. Senin owns its display server and application protocol](0002-native-display.md).

Accepted for the first milestone. Pin Smithay 0.7.0 (MIT) with desktop, wayland_frontend and backend_winit. Cargo.lock records the resolved graph. Smithay re-exports matching Calloop, Wayland and Winit APIs. Its Space and OutputDamageTracker cover scene ordering and damage for the first output. Adapt the tagged Smallvil protocol and grab implementations, retaining their MIT notice. Senin owns application placement, redraw scheduling, session startup and error reporting.

The host compositor retains display and input ownership. Direct DRM/seat access and shell toolkit selection have later acceptance tests. Before choosing Iced, prototype layer surfaces, keyboard routing and accessibility against real clients.

Reviewed [Smithay 0.7.0 API](https://docs.rs/smithay/0.7.0/smithay/), [Smallvil at the pinned release](https://github.com/Smithay/smithay/tree/a166cf4c94b5aedc332a65aa1dd753e8148829c3/smallvil) and the [XDG shell specification](https://wayland.app/protocols/xdg-shell).
