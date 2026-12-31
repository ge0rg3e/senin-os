# Wayland preview, 28 December 2026

Senin can run a native client and a Wayland xdg-shell client in one compositor without an X server. The first preview uses a 1280 × 720 CPU canvas with a 60 Hz timer. It leaves the installed desktop and login path unchanged.

## Run locally

Build on Linux with the normal compositor dependencies, libxkbcommon development files and XKB keyboard data. Install `python3`, `dbus-daemon` and `dbus-bin` for the headless session checks. The test creates private sockets. Brave needs its normal sandbox and a writable temporary directory.

```sh
cargo build --locked -p senin-compositor --features wayland-backend
python3 tests/wayland_session.py
cargo test --locked -p senin-compositor --features wayland-backend mixed_scene_without_x11
cargo build --locked --release -p senin-compositor --features wayland-backend
for mode in stationary move resize; do
    python3 tests/wayland_browser.py --mode "$mode" --trace "target/$mode.trace"
done
```

For an interactive nested preview on the current X11 desktop, run the release binary with `--wayland -- PROGRAM [ARG ...]`. Use `--headless` in place of `--wayland` for the private CPU output. Both modes print the Senin and Wayland display names. The child receives both sockets in its environment, with the host display removed. Use a separate profile for single-instance apps. Neither option starts a login session.

## Session isolation

Each headless browser run uses a temporary home and XDG directories, a mode-0700 runtime directory and a private session bus. The bus has no service directories, so desktop services such as portals cannot auto-start. The harness clears inherited X11 and Wayland connection settings. The compositor creates fresh Wayland and native sockets under the runtime directory. The interactive nested preview still needs its host display.

`tests/wayland_session.py` starts two sessions with deliberately stale display and bus settings. In each session a client launched by the compositor checks its environment and both sockets and asks D-Bus for its ID. The test verifies that the IDs differ and the bus sockets disappear on shutdown. Both sessions passed on Debian 13 with the Wayland-only debug binary and with the GBM release binary. The installed login path is unchanged.

## Mixed-client responsiveness

The automated mixed-client test uses actual socket connections, verifies pixels from both clients, and checks padded SHM rows, unmap and remap, frame callbacks, and release of superseded buffers. It advances the output after two commits, then changes the window width twice while the client waits for a callback. Only the latest attachment is copied. Geometry changes immediately. Senin scales the previous frame until a fresh one arrives. Resize requests retain one unacknowledged size and the latest target.

The test also keeps the Wayland window mapped while its client stops reading events. The native client submits a new frame and waits for the captured scene to show its new color alongside the previous Wayland image. Next the Wayland client requests a buffer scale of zero. The test checks for the specific `wl_surface.invalid_scale` protocol error, verifies that the disconnected window disappears, and confirms that the same native connection can still repaint. This checks a short stall and a protocol error. It does not measure prolonged socket backpressure.

## Headless browser results

One release run per mode on the Ryzen 2600 host, using a local moving CSS pattern in Brave with a fresh profile. After three seconds of startup, the script sampled five seconds per mode. It exercised the desktop's pointer and button handlers using a two-second triangular motion. The resize test dragged the left edge inward by up to 250 pixels. [Full traces](wayland-headless.csv) include startup and teardown.

| Mode | Paints | Median paint | SHM copied | Senin CPU | Senin PSS | Browser CPU | Browser PSS |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Stationary | 300 | 3.56 ms | 137.8 MB/s | 33.0% | 32.2 MiB | 49.8% | 271.4 MiB |
| Move | 300 | 3.23 ms | 137.8 MB/s | 31.2% | 32.2 MiB | 77.8% | 288.4 MiB |
| Resize | 300 | 2.95 ms | 117.2 MB/s | 31.8% | 33.7 MiB | 118.3% | 278.5 MiB |

CPU is normalized to one logical core. Browser CPU includes readable processes in the isolated browser session present at both sample boundaries. PSS is an end-of-sample snapshot. The smaller window during resize reduced the bytes copied. Brave logged Vulkan and GPU command-buffer errors during startup. GPU acceleration and decode were unverified.

Set `SENIN_FRAME_TRACE=1` to emit frame samples through a bounded queue on stderr. A gap in frame IDs indicates lost trace samples. Start times are relative to trace initialization. Paint time includes shell advancement and backend painting. Client dispatch and SHM copying occur before that timer. Byte counters cover accepted native pixel payloads and SHM pixel copies, excluding stride padding, scene composition and GPU transfers. A callback signals completion of the paint step. Physical presentation time, input latency, unique video frames and tearing cannot be measured here.

The script accepts `--video PATH` for a local muted clip. It checks for buffer traffic, so verify playback and decoder statistics separately. The [X11 YouTube benchmark](x11-video.md) used different content, resolution and hardware output. A direct performance comparison requires a repeat of that workload on accelerated KMS.

## Open work

This preview supports basic pointer and keyboard input, one output, and opaque rendering of SHM top-level windows. The original baseline dismissed popup menus. The [updated preview](dmabuf.md#menus-and-fullscreen) supports application and context menus. Subsurface composition, correct transparent window geometry, additional input protocols, cross-protocol clipboard integration, and output changes still need work. This baseline predates [GBM output and partial SHM copies](gbm.md). The [DMA-BUF preview](dmabuf.md) adds client imports. Physical display timing and explicit synchronization tests remain open. Keep Xorg removal gated on the [migration checks](../WAYLAND_MIGRATION.md).
