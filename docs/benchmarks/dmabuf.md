# Wayland client GPU buffers, 28 December 2026

The opt-in DMA-BUF preview uses EGL to import buffers from Wayland clients. Senin still composes the desktop. It supports a nested interactive window and an offscreen GBM output. An experimental direct KMS preview can also import GPU buffers on a single active seat.

## Interactive preview

From the repository root, build and launch Brave with a temporary profile. Close the preview or press Ctrl+C in the terminal to stop it. Omit `--dmabuf` to try the SHM path on a driver without the required EGL extensions.

```sh
cargo build --locked --release -p senin-compositor --features gbm-backend
python3 tests/wayland_browser.py --interactive --dmabuf
```

Wayland apps draw their own title bars and controls. Senin clips the surface to the app's window geometry and handles edge resizing. Drag Brave by the empty area beside its tabs. A client that supplies no decorations currently gets no title bar.

The host GPU is selected through EGL device discovery. A trace from the nested preview on the GTX 1050 Ti showed imported buffers and no SHM copies. Subsurfaces, CPU thumbnails and CPU screenshots of imported surfaces are incomplete. Preview a disposable window before relying on any desktop integration.

## Desktop preview

Build the compositor as above and make sure the native clients are in the same release directory. Launch the preview in a window from the current desktop.

```sh
cargo build --locked --release -p senin-files -p senin-terminal
python3 tests/wayland_browser.py --desktop --dmabuf
```

Open Start, type Files and press Enter. Repeat with Brave. Use the taskbar to minimize and restore either app. The shell selects Brave Origin, Brave or Firefox ESR in that order. Browser windows are grouped by their Wayland app ID. The launcher passes the preview socket to child processes and keeps X11 display variables out of them. The host can intercept Super or Alt+Tab in nested mode. Click Start or the taskbar directly in that case.

The Python launcher uses a temporary home, settings and browser profile, with session D-Bus services disconnected. Files saved in this temporary home disappear on exit. This is a regular user process that can still access other paths. Close the outer window to exit. To test on a separate active text console, add `--drm --trace target/desktop-kms.log`. The console preview exits after 60 seconds by default. Closing a browser window leaves the desktop running.

The following checks exercise different parts of the desktop. The Xvfb check needs Brave and xdotool. It launches both apps from Start, then verifies taskbar minimize and restore and Alt+Tab. The GPU check starts Files first, verifies native pixels arrived and exercises a moving CSS pattern in Brave on top of it.

```sh
python3 tests/wayland_desktop.py
for mode in move resize; do
    python3 tests/wayland_browser.py --with-files --dmabuf --render-node /dev/dri/renderD128 --mode "$mode"
done
```

The GTX 1050 Ti delivered 300 DMA-BUF updates and zero browser SHM bytes in each five-second run at 1280 × 720 offscreen. These counts describe the compositor workload. Physical display timing and video playback with Files underneath still need separate testing.

| Action | Median paint | Senin CPU | Senin PSS | Browser CPU |
| --- | ---: | ---: | ---: | ---: |
| Move | 0.49 ms | 8.2% | 161.3 MiB | 64.1% |
| Resize | 0.56 ms | 10.8% | 163.4 MiB | 81.2% |

### Resize with client size constraints

The mixed SHM fixture commits a 470–940 pixel width range, reverses direction across both limits and checks the resulting width before allowing the app to draw. A separate corner test checks the fixed right and bottom edges. The tests do not yet cover the full delayed-client reversal sequence or a physical drag from client decorations.

After adding xdg resize state and size limits, the same offscreen Brave and Files command delivered 300 DMA-BUF updates and zero SHM updates in 5.01 seconds. Median paint took 0.71 ms. Senin used 15.0% CPU and 162.5 MiB PSS. Brave used 97.0% CPU and 344.4 MiB PSS. CPU use was higher than in the earlier sample. These short runs do not establish the cause or measure input-to-display latency.

## Menus and fullscreen

In Brave, open the main menu, choose New Tab, then right-click the page and press Escape. Press F11 twice to enter fullscreen and return to the previous window. Senin sends F11 to the focused Wayland client. The client can request fullscreen independently, including from a video player. Fullscreen uses the entire single output. Normal maximization reserves space for the taskbar.

The Wayland preview has a private clipboard. The nested desktop check copies Romanian text and an emoji from a native client, closes that client, pastes into Brave’s address bar, appends a character and copies back to a second native client. It compares the UTF-8 bytes without submitting the query.

To paste a browser image into Files, copy the image in Brave, open Super+V, wait for the thumbnail, select it and press Ctrl+V in Files. The nested test copies a 37 × 23 image from a local page, selects it in history and checks the pasted file byte for byte. It pastes the selection back into Brave and checks the decoded size and pixel color. Copying new text removes the previous file selection.

Senin requests external data on text paste or when clipboard history opens. Keep the source running until the transfer finishes. Super+V imports the current selection, preferring PNG over text. It does not collect every background copy. Incoming text is limited to 1 MiB. PNG imports are limited to 32 MiB and 10 million pixels. Image decoding and thumbnail generation run on a worker. The bridge handles up to 64 KiB per transfer per event loop iteration with a five-second transfer timeout.

The nested desktop test exercises Brave's application menu and context menu, then checks the transition from a 900 × 620 browser window to the 1200 × 720 output and back. The compositor trace reports mapped popup surfaces as `popups`. A separate SHM fixture checks pointer coordinates outside the parent bounds and cleanup after dismissal. The hardware popup test checks an imported GPU buffer over a contrasting SHM parent.

Popup positioning follows the parent's window geometry and the client's requested constraints. Nested menu grabs and repositioning still need broader application testing. The preview does not implement exclusive display modes or pointer confinement for games.

## Direct display preview

From a separate active Linux text console, log in as the normal desktop user and run the following in the repository after the release build. This takes over the display on that console. The launcher creates a disposable Brave profile and asks Senin to exit after 60 seconds. Close Brave to exit earlier. The terminal shortcut Ctrl+C is unavailable while the direct compositor owns the console.

```sh
python3 tests/wayland_browser.py --interactive --drm --dmabuf --trace target/kms-preview.log
```

Move and resize the browser during playback. Inspect the trace for nonzero dma_frames and completed KMS page flips with sequence, kms_us and wait_us. Static windows may produce no flips. The wait includes event dispatch time. Set --drm-timeout to change the preview duration.

This mode requires accelerated GBM scanout and discovers the corresponding render node through EGL. Losing the seat or failing presentation ends the DMA-BUF preview so the desktop can release imported textures before EGL teardown. Screenshot shortcuts are disabled in this mode. Omit --dmabuf to test SHM clients with CPU fallback. Neither mode replaces the installed session.

### First physical display run

The GTX 1050 Ti drove a 1360 × 768 output at 60 Hz for about 52 seconds. The trace recorded 2,457 compositor frames including the initial modeset, 2,456 completed KMS page flips, 1,870 DMA-BUF updates and zero SHM bytes. Time from flip submission to event processing was 14.62 ms at the median and 15.79 ms at the 95th percentile. This interval includes waiting for refresh and excludes earlier application, input and rendering work. The driver reported sequence zero, so the sequence field cannot measure skipped refreshes on this system.

The first run ended with EBUSY near a console switch. The trace did not identify the failing call. The updated preview releases the display before a requested VT switch and retries a busy page flip with the same locked buffer after delays of 1, 2, 4, 8 and 16 ms. These changes still need a physical retest. The launcher prints a summary when tracing is enabled, including on failure.

## Hardware checks

```sh
cargo test --locked -p senin-compositor --features gbm-backend dma_roundtrip -- --ignored --test-threads=1
for mode in stationary move resize; do
    python3 tests/wayland_browser.py --render-node /dev/dri/renderD128 --mode "$mode" --dmabuf
done
```

The hardware tests run with ordinary GBM allocation and again with scanout requested and EGL render-node discovery. Both passed on the GTX 1050 Ti through the render node. Each test exports a GBM buffer, passes the plane descriptors through a Wayland connection, imports it into EGL and checks the rendered RGB value. It checks release on unmap and verifies that destroying the client buffer removes the cached texture. A separate nonblocking eventfd test covers readiness detection.

The NVIDIA 550.163.01 driver on the GTX 1050 Ti reported 48 usable format and modifier pairs across four 32-bit RGB formats. The importer skips external-only layouts. The driver did not pass the DRM syncobj eventfd probe. These runs used implicit acquire synchronization and EGL native completion fences. Explicit timeline handling still needs a compatible driver test. The preview retains up to three submissions awaiting completion and caches up to 64 live client buffer imports.

The measurements below predate the switch to client-side decorations. The current headless movement test starts a compositor drag directly to avoid clicking a browser tab.

## Local animation

One five-second sample per condition on the [GBM fixture](gbm.md), after three seconds of startup. The compositor used a 1280 × 720 headless output. All sampled client frames arrived by DMA-BUF. Senin copied zero SHM bytes. During resize the changing title-bar dimensions still required texture uploads. CPU percentages use one logical core as 100%. PSS is proportional process memory.

| Mode | DMA-BUF updates | Median paint | Senin CPU | Senin PSS | Browser CPU | Texture uploads |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Stationary | 301 | 0.44 ms | 6.0% | 58.3 MiB | 48.1% | 0 MB/s |
| Move | 300 | 0.41 ms | 6.0% | 58.4 MiB | 46.7% | 0 MB/s |
| Resize | 300 | 0.79 ms | 13.2% | 70.6 MiB | 90.7% | 4.4 MB/s |

Paint timing excludes protocol dispatch and import. The trace cannot determine physical presentation latency, driver-internal copies or tearing. Brave logged a Vulkan initialization warning. These samples include title mask caching added since the earlier SHM run. Local traces are in `target/desktop-benchmark/dma-*.trace`.

## YouTube motion test

Build the release preview as above. Run from the repository root with Node 22+, Python 3, Brave installed under /opt, and nvidia-smi on a single NVIDIA GPU. Set SENIN_RENDER_NODE to select a different render node. The harness opens muted YouTube watch pages, uses a disposable profile for each trial and declines optional cookies when the English consent dialog appears. It writes one trace per clip and mode and appends valid samples to samples.jsonl. Use a fresh results directory for each pass.

```sh
RESULTS=target/desktop-benchmark/video-01 node tests/wayland_video.mjs stationary move resize
```

The [coaster](https://www.youtube.com/watch?v=nx3bxwcEfv4&t=68s) and [ski run](https://www.youtube.com/watch?v=MJUeEMIGgco&t=110s) use the same source segments as the [installed X11 baseline](x11-video.md). The harness requests 1080p, checks playback time against wall time, samples video height on video frame callbacks and reads Brave's video playback counters. It rejects paused or interrupted samples that fail these checks. Each trial samples process CPU for 15 seconds and snapshots proportional memory at the start. Video counters include sampler shutdown. GPU busy, decoder busy and VRAM cover the entire card, including the host desktop.

The source is 1920 × 1080 at approximately 60 fps. The headless compositor scales the browser content into a 1280 × 720 scene with a 60 Hz timer. Scripted drags follow a two-second triangular wave, moving the window horizontally or varying its width from 650 to 900 pixels at the left edge. The installed X11 test used a physical 1920 × 1080 output, wider resizes (800–1680 pixels), a different motion curve and more repetitions. Comparing the drop rates directly would overstate what this test can establish. Physical input latency, scanout timing and game performance remain unmeasured.

### Results on the GTX 1050 Ti

One trial per clip per mode. The table combines frame counts and averages the two resource samples in each mode. CPU uses 100% per logical core. See the [per-clip counters](wayland-video.csv) for memory, decoder, geometry events and GPU measurements.

| Mode | Dropped / total | Loss | Senin CPU | Senin PSS | Brave CPU | Brave PSS | GPU busy |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Stationary | 1 / 1856 | 0.05% | 4.5% | 70.0 MiB | 210.4% | 871 MiB | 8.8% |
| Move | 1 / 1856 | 0.05% | 4.6% | 70.1 MiB | 206.3% | 830 MiB | 12.2% |
| Resize | 47 / 1851 | 2.54% | 12.3% | 82.3 MiB | 345.5% | 1005 MiB | 17.5% |

All six trials recorded zero waiting events and zero SHM bytes. Brave used software AV1 decoding through dav1d. Resize was the most expensive condition for both processes. Each resize trial delivered 173 browser resize events over about 15.5 seconds and required roughly 68 MB of texture uploads. The measurements do not isolate the cause of the dropped frames.
