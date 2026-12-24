# Senin native application ABI

`senin-native` exposes a small C ABI for applications that cannot link the Rust
workspace directly. It connects one application window to the Unix socket named
by `SENIN_DISPLAY`. The compositor owns geometry, focus and window actions.

The ABI is a transport adapter. It does not provide an X11 or Wayland surface.
Applications render RGBA pixels and consume Senin input events. A patch or
adapter must still translate its toolkit's rendering and input types to these
calls.

The public header is `crates/senin-native/include/senin_native.h`. The library
builds as both `libsenin_native.so` and a static library. Handles are opaque and
must be released with `senin_client_disconnect`.

The ABI is versioned independently from the wire protocol. New fields are added
only through new functions or event kinds. Existing structure layouts and error
codes remain stable within the ABI major version.

The first version supports configure, focus, motion, buttons, scroll, keyboard,
close, context-menu, middle-click, clipboard text, full-frame presentation,
region presentation and window actions. File drops and settings events are
reported as unsupported until their C representations are defined.
