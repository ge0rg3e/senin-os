# 0002. Senin owns its display server and application protocol

Accepted December 8, 2026. Senin implements the display server, compositor, window manager, shell and native application protocol in Rust. This replaces the original Wayland and Smithay backend decision and the corresponding parts of the parent plan.

The first backend runs as a single X11 window for development and VM testing. X11 supplies a framebuffer destination and host input. The desktop and its native clients communicate over Senin's Unix socket. Senin Files is the first client and draws its widgets with Senin Rust code and low-level raster libraries.

This changes application compatibility. Existing X11 and Wayland clients cannot connect to the native socket. An optional compatibility bridge needs its own design and application tests. A direct Linux DRM/KMS output and input backend remains a separate milestone. The nested compositor uses CPU compositing and inline pixels over the socket to keep the first implementation verifiable.
