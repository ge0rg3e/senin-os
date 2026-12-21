# GPUI applications in the native Senin session

Senin's Rust applications use `SENIN_DISPLAY`. GPUI 0.2.2 and Discord use
Wayland or X11 platform backends and cannot speak that socket directly. The
native integration therefore needs a Wayland frontend owned by the Senin
compositor.

## Target architecture

The compositor will expose a private `WAYLAND_DISPLAY` socket for the login
session. GPUI applications will connect to it with their normal Wayland
backend. The compositor will translate each `wl_surface` into a Senin window
surface and reuse the existing native window state for placement, focus,
resize, stacking, taskbar entries and input.

The X11 compatibility path remains available for applications that require
X11. GPUI applications launched by Senin will receive the Wayland socket and
will have `DISPLAY`, `SENIN_X11_APPS` and X11 helper variables removed.

## Required protocol pieces

The first frontend needs the core compositor, shared-memory buffers, outputs,
seat input, `xdg-shell`, client decorations, fractional scale, clipboard and
Linux DMA-BUF globals. Shared-memory buffers provide a CPU fallback. DMA-BUF
import is required for GPUI's Blade Vulkan renderer and Discord's accelerated
renderer.

Surface commits become native frame revisions. Configure events are generated
from the existing Senin window geometry, and pointer and keyboard events are
sent through the same input path as `senin-terminal` and `senin-settings`.

## Implementation stages

1. Add a Wayland server owned by the compositor and publish the required
   globals.
2. Implement `xdg_toplevel` lifecycle, title and app-id tracking, configure
   acknowledgements, close, focus, move and resize.
3. Import shared-memory buffers into native `Surface` pixels and exercise a
   small Wayland client in the nested compositor tests.
4. Import Linux DMA-BUF buffers and synchronize release events with the
   compositor frame loop.
5. Route clipboard, drag-and-drop, text input and cursor shapes.
6. Launch OpenPeripherals and Discord through the Wayland socket and remove
   their X11 task classification.

The protocol frontend must reach the DMA-BUF stage before enabling it for the
desktop session. Advertising a partial display would make GPUI connect and
then fail while creating its renderer.
