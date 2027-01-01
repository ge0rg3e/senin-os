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

The mixed SHM fixture commits a 470–940 pixel width range, reverses direction across both limits and checks the resulting width before allowing the app to draw. A separate corner test checks the fixed right and bottom edges. A physical drag from client decorations still needs verification.

After adding xdg resize state and size limits, the same offscreen Brave and Files command delivered 300 DMA-BUF updates and zero SHM updates in 5.01 seconds. Median paint took 0.71 ms. Senin used 15.0% CPU and 162.5 MiB PSS. Brave used 97.0% CPU and 344.4 MiB PSS. CPU use was higher than in the earlier sample. These short runs do not establish the cause or measure input-to-display latency.

### Delayed resize and local video, 31 December 2026

Run `cargo test --locked -p senin-compositor --features gbm-backend delayed_resize`.
The SHM client acknowledges configures and changes its title while skipping intermediate buffers through 100 left-edge reversals. Before the fix, the right edge jumped back 120 pixels after release. The test checks the anchor and width on every frame, then verifies that the final 600×320 buffer replaces the old frame. The pattern encodes the buffer generation, row and column in separate channels. Every row is checked against an independent bilinear reference, excluding the four corner squares where the rounded mask mixes in desktop pixels. Column values allow one level of rounding difference.

The client commits a synchronized child in a separate dispatch before each new parent buffer. The original 480-pixel-wide surface alternates between 440 and 600 pixels on screen. Previously the child stayed at x=288 with a width of 96 while the parent expanded to 600. Both software and accelerated rendering failed on the first frame. Scaling both child edges with the parent places the child at x=360 with a width of 120. The test checks pointer focus immediately inside and outside both edges before and after the replacement buffer arrives.

Run the same pixel checks on CPU and GPU with an accessible render node.

```sh
SENIN_RENDER_NODE=/dev/dri/renderD128 cargo test --locked -p senin-compositor --features gbm-backend delayed_resize -- --include-ignored --test-threads=1
```

Both paths passed 104 captured frames each on the GTX 1050 Ti test machine. The GPU test holds the previous front buffer through the next GBM swap and reads pixels before the swap. Both tests use SHM client buffers. Physical scanout and DMA-BUF client synchronization require separate tests.

For the separate Brave-over-Files test, build the release compositor with `gbm-backend` and the release Files binary. From the repository root run

```sh
ffmpeg -f lavfi -i testsrc2=size=1920x1080:rate=60 -t 6 -c:v libvpx-vp9 -threads 4 -row-mt 1 -deadline realtime -cpu-used 7 -b:v 5M target/motion.webm
for mode in move resize; do
    python3 tests/wayland_browser.py --video target/motion.webm --with-files --mode "$mode" --dmabuf --render-node /dev/dri/renderD128
    python3 tests/wayland_browser.py --video target/motion.webm --with-files --mode "$mode"
done
```

| Renderer | Motion | Client updates in 5 s | Median paint | p95 update gap | Senin CPU |
| --- | --- | ---: | ---: | ---: | ---: |
| GTX 1050 Ti, DMA-BUF | Move | 300 | 0.54 ms | 16.74 ms | 6.0% |
| GTX 1050 Ti, DMA-BUF | Resize | 300 | 0.69 ms | 16.72 ms | 11.4% |
| CPU, SHM | Move | 299 | 5.52 ms | 16.85 ms | 38.0% |
| CPU, SHM | Resize | 299 | 13.34 ms | 17.05 ms | 87.7% |

These are single offscreen samples on NVIDIA 550.163.01. Other tests ran during GPU benchmarking. Each software sample had one update gap above 25 ms. Neither GPU sample had one. Client updates measure buffer delivery. Decoded video drops, physical tearing and input-to-display latency require separate measurements.

### Software rendering after direct ARGB compositing

Profiling the same resize workload showed 9–12 ms spent painting a typical scaled Brave surface. The software renderer now blends premultiplied samples directly into the scene and skips vertical interpolation when the source row is aligned. Fades and glass effects keep the existing rendering path.

The following ranges cover three more five-second runs of each software command above. Each row gives the minimum and maximum of the per-run measurements. CPU percentages use one logical core as 100%.

| Motion | Median paint | Senin CPU | Brave CPU | Client updates | Gaps over 25 ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Move | 3.17–3.30 ms | 23.6–25.4% | 170.0–178.6% | 298–299 | 2–3 |
| Resize | 3.71–5.59 ms | 33.8–42.4% | 184.9–198.8% | 297–301 | 0–3 |

Brave used 160.6% CPU moving and 168.4% resizing in the original single software samples. Its CPU usage increased in the later runs, so the compositor savings overstate the improvement across both processes. Client update gaps still reached 33.85 ms. The benchmark now also prints p95, p99 and maximum paint times and client gaps to track these outliers.

### Firefox ESR and Brave over Files

Use the local video command above with `--browser firefox-esr`. The harness creates a temporary profile, disables remote reuse and starts Firefox in a floating window. A default maximized window prevented the benchmark from reaching the resize grip. The test checks that at least ten different window widths occur during a resize run.

Five-second samples with DMA-BUF enabled on the GTX 1050 Ti yielded the following results. Firefox ESR 153.9.0 used both SHM and DMA-BUF during resize, so both types of update can occur in the same frame.

| Browser | Motion | Paints | Median paint | Longest client update gap | Gaps over 25 ms |
| --- | --- | ---: | ---: | ---: | ---: |
| Brave | Resize | 301 | 0.62 ms | 17.11 ms | 0 |
| Firefox ESR | Move | 301 | 0.53 ms | 99.98 ms | 22 |
| Firefox ESR | Resize | 301 | 1.93 ms | 166.79 ms | 12 |
| Firefox ESR | Resize repeat | 301 | 1.71 ms | 166.61 ms | 9 |

The Firefox SHM-only resize run also showed a 150.55 ms gap. The compositor kept painting during the pauses. The longer runs below separate the initial pauses from sustained playback. These traces cannot establish decoded video frame drops or physical presentation latency.

#### Callback timing during sustained resize

Run both browsers with the same local video and a new temporary profile for each trial.

```sh
for browser in firefox-esr brave-browser; do
    python3 tests/wayland_browser.py --browser "$browser" --with-files --mode resize \
        --dmabuf --render-node /dev/dri/renderD128 --video target/motion.webm \
        --seconds 15 --trace "target/$browser-resize.trace"
done
```

The benchmark waits three seconds after launch before measuring. For runs longer than five seconds it reports both phases and the full sample. A gap crossing the boundary belongs to the phase where the next buffer arrived. The trace counts callbacks sent for sampled application windows, popups and subsurfaces. It excludes cursor surfaces. `deferred` counts callbacks waiting for mapping or a ready buffer. `waiting_ack` counts sampled toplevels still awaiting a resize acknowledgement at the start of the frame.

| Browser | Measured interval | Paints with updates | Longest update gap | Paints with deferred callbacks | Paints awaiting resize acknowledgement |
| --- | --- | ---: | ---: | ---: | ---: |
| Firefox ESR | First 5 s | 270/301 | 149.87 ms | 0 | 29 |
| Firefox ESR | Next 10 s | 599/599 | 17.90 ms | 0 | 0 |
| Brave | First 5 s | 301/301 | 16.90 ms | 0 | 151 |
| Brave | Next 10 s | 601/601 | 16.93 ms | 0 | 301 |

In a separate 25-second Firefox run with client protocol logging, the largest update gap was 200.06 ms. Firefox dispatched two successive groups of frame callbacks about 205 ms apart even though the compositor timestamps differed by 17 ms. All gaps above 50 ms occurred during the first five measured seconds. The observation narrows the pause to the interval between callback generation and client processing. It does not identify which Firefox startup activity, scheduling delay or transport delay was responsible. A resize acknowledgement can remain outstanding while the client continues submitting video frames, as the Brave trace shows.

After the synchronized child placement fix, a ten-second repeat with the same options produced 601 paints in each browser run. Brave supplied updates on all 601 paints. Firefox supplied updates on 265 of the first 301 paints and all 300 subsequent paints. The longest Firefox gap was 233.40 ms in the initial interval and 17.29 ms afterward. Neither run showed deferred callbacks. The initial Firefox pause remains unresolved.

#### Firefox startup and offline comparison

On 31 December 2026, three pairs of ten-second resize runs alternated Firefox ESR 153.9.0 with and without its `--offline` flag. Each launch used a fresh temporary profile, the same local video over Files and the GTX 1050 Ti render node. The harness keeps normal Firefox behavior by default. To repeat a pair, set `VIDEO` to the local clip path and run the following command.

```sh
for flag in --firefox-offline ""; do
    python3 tests/wayland_browser.py --browser firefox-esr ${flag:+"$flag"} \
        --with-files --mode resize --dmabuf --render-node /dev/dri/renderD128 \
        --video "$VIDEO" --seconds 10 --trace "target/firefox${flag}-resize.trace"
done
```

| Firefox mode | Longest client update gap in each run | Total gaps above 25 ms | Paints with updates in the last five seconds |
| --- | --- | ---: | ---: |
| Default | 183.62, 150.01, 100.31 ms | 33 | 899/899 |
| Offline | 33.37, 33.21, 33.32 ms | 4 | 900/900 |

The table starts after three seconds of warmup. The harness now reports the largest gap between browser updates during warmup, including the gap to the first measured update. It excludes time before the first buffer. In the last pair that gap reached 166.68 ms by default and 166.87 ms offline. Brave reached 33.07 ms during warmup and 17.25 ms across 600 measured paints.

A separate Firefox profile recorded network activity, remote settings and experiment processing on the browser main thread during startup. The comparison suggests that background activity contributes to the later gaps. It does not isolate a single task or explain the initial pause. No measured Firefox run in the table deferred callbacks. Offline mode is a diagnostic control for local content only. Physical display timing and decoded video drops remain unmeasured.

#### Does resizing trigger the initial Firefox pause?

Three alternating stationary and resize trials used the same local video over Files, Firefox offline mode and four seconds of measurement after the three-second warmup. The table shows the largest warmup gap in each trial, including the first measured update.

| Headless setup | Stationary (ms) | Resize (ms) |
| --- | --- | --- |
| Previous setup with an unused bus address | 226.47, 204.90, 205.78 | 150.34, 149.96, 166.90 |
| [Private session bus](wayland-headless.md#session-isolation) | 205.17, 198.75, 210.37 | 166.75, 149.91, 150.14 |

The pause occurred even without a drag and persisted with a working session bus. These trials do not identify its cause. In separate five-second Brave resize checks with the private bus, the browser supplied updates on 300/300 measured paints alone and 301/301 over Files. The largest measured gaps were 17.24 ms and 17.92 ms respectively.

## Menus and fullscreen

In Brave, open the main menu, choose New Tab, then right-click the page and press Escape. Press F11 twice to enter fullscreen and return to the previous window. Senin sends F11 to the focused Wayland client. The client can request fullscreen independently, including from a video player. Fullscreen uses the entire single output. Normal maximization reserves space for the taskbar.

The Wayland preview has a private clipboard. The nested desktop check copies Romanian text and an emoji from a native client, closes that client, pastes into Brave’s address bar, appends a character and copies back to a second native client. It compares the UTF-8 bytes without submitting the query.

To paste a browser image into Files, copy the image in Brave, open Super+V, wait for the thumbnail, select it and press Ctrl+V in Files. The nested test copies a 37 × 23 image from a local page, selects it in history and checks the pasted file byte for byte. It pastes the selection back into Brave and checks the decoded size and pixel color. Copying new text removes the previous file selection.

Senin requests external data on text paste or when clipboard history opens. Keep the source running until the transfer finishes. Super+V imports the current selection, preferring PNG over text. It does not collect every background copy. Incoming text is limited to 1 MiB. PNG imports are limited to 32 MiB and 10 million pixels. Image decoding and thumbnail generation run on a worker. The bridge handles up to 64 KiB per transfer per event loop iteration with a five-second transfer timeout.

The nested desktop test exercises Brave's application menu and context menu, then checks the transition from a 900 × 620 browser window to the 1200 × 720 output and back. The compositor trace reports mapped popup surfaces as `popups`. A separate SHM fixture checks pointer coordinates outside the parent bounds and cleanup after dismissal. The hardware popup test checks an imported GPU buffer over a contrasting SHM parent.

Popup positioning follows the parent's window geometry and the client's requested constraints. Nested menu grabs and repositioning still need broader application testing. The preview does not implement exclusive display modes or pointer confinement for games.

### Popup repositioning

The software and offscreen GBM tests use an xdg-shell v3 menu with a submenu. The client acknowledges two reposition requests, moving the requested x coordinate from 362 to 262 and then 162. It redraws the main window after each acknowledgement. Both menus must stay at the original position until the menu commits. A position-only commit then moves both menus by 200 pixels without attaching another buffer. The tests check pixels and pointer targeting at all three locations. Before the fix, the first parent redraw already showed the menu in the wrong place.

Both tests passed on 31 December 2026. The GBM test uses SHM client buffers and reads back the composed scene on the GTX 1050 Ti. A separate test imports a real DMA-BUF for a repositioned popup and uses an eventfd to hold its acquire signal for three repaints. The parent changes color immediately while the old menu stays visible and interactive. After the signal the menu moves from x=40 to x=320, grows from 120 to 160 pixels wide and accepts input only from x=340 through x=379. Coordinates are relative to the parent. The test also checks frame callbacks, buffer releases and texture cleanup. The signal is simulated because this driver lacks the required DRM timeline support.

```sh
cargo test --locked -p senin-compositor --features gbm-backend -- --include-ignored --test-threads=1 popup_outside popup_reposition delayed_popup
```

## Direct display preview

From a separate active Linux text console, log in as the normal desktop user and run the following in the repository after the release build. This takes over the display on that console. The launcher creates a disposable Brave profile and asks Senin to exit after 60 seconds. Close Brave to exit earlier. The terminal shortcut Ctrl+C is unavailable while the direct compositor owns the console.

```sh
python3 tests/wayland_browser.py --interactive --drm --dmabuf --trace target/kms-preview.log
```

Move and resize the browser during playback. Inspect the trace for nonzero dma_frames and completed KMS page flips with sequence, kms_us and wait_us. Static windows may produce no flips. Set --drm-timeout to change the preview duration.

The summary reports the median, p95, p99 and sample count for each available timing. The initial modeset produces no flip event. Intervals use successive positive, increasing KMS timestamps even when the sequence stays zero. Idle periods can lengthen intervals, so use continuous motion for pacing tests.

| Trace field | Interval |
| --- | --- |
| wait_us | Start of the successful page flip call to processing its completion on the compositor thread |
| present_us | Start of that call to the kernel flip timestamp |
| delivery_us | Kernel flip timestamp to processing the event |
| motion_us | Latest pointer motion handled by Senin that changed the rounded cursor position for this buffer to the kernel flip timestamp |

The last three fields require a kernel timestamp within the measured monotonic interval. The motion field also requires a position change. A busy retry keeps the original motion sample. Motion arriving after submission belongs to a later buffer. This measurement excludes input device and kernel queue delays before Senin dispatches the event, application response time for later buffers and panel response time. It cannot establish end-to-end input latency.

Earlier asynchronous builds started the wait timer when the compositor collected the worker result. That could omit most of a refresh interval. Keep those historical measurements separate from traces using the worker start time.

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

### Delayed GPU buffers

Run the three offscreen regression tests on a render node with DMA-BUF import and export.

```sh
SENIN_RENDER_NODE=/dev/dri/renderD128 cargo test --locked -p senin-compositor --features gbm-backend -- --ignored --test-threads=1 delayed_parent delayed_child
```

On the GTX 1050 Ti, delaying either the parent or its synchronized child previously let one frame callback through early. Both cases now hold the previous image across three repaints. The tests sample pixels at x=80, 240 and 400 to distinguish the parent, the area the child will move into and the child itself. When the signal arrives, both callbacks fire and the child moves from x=320 to x=160 with the new buffers. A third test verifies that a desynchronized child can draw new content at x=320 while its parent waits.

Pointer checks cover the same transition. The client narrows the child's input region to 100 pixels. While the synchronized update waits, x=500 still targets the old child. After the move, x=259 targets the child and x=260 targets the parent. The independent child accepts the narrower region as soon as its own image updates. The software popup test also checks that the pixel immediately outside a menu's input region passes through, accounting for the xdg geometry offset.

The tests import a real DMA-BUF and use a test-only eventfd to control when Senin may sample it. They check release counts and texture cleanup. Explicit DRM timeline synchronization and physical presentation still require separate verification.

After this change, the local video resize test over Files ran for 10 seconds per browser. Brave supplied updates on 601/601 paints with a maximum gap of 17.56 ms. Firefox ESR supplied updates on 257/300 paints in the first five seconds with a maximum gap of 233.23 ms, then 300/300 with a maximum gap of 17.21 ms. Neither trace recorded deferred callbacks. The cause of the early Firefox gaps remains open.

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

## Wayland decorations and window modes

Senin advertises xdg-decoration v1. A client without a decoration object keeps its own window frame. Senin normally supplies a frame when a client requests one. Spotify and Discord negotiate client-side decorations so their own controls remain visible without a second title bar. Changing ownership takes effect with the client's commit. Fullscreen uses the whole output and restores the previous window mode on exit.

The server frame uses the native 44-pixel header, taskbar icon, window controls, adaptive corners and a one-pixel outline. The five-pixel resize target remains available. A consistent neutral toolbar color determines the header background and text contrast. When samples disagree or contain vivid colors, the desktop theme supplies the background. For imported DMA-BUFs the GPU samples the client texture and selects the matching foreground without a CPU readback.

On 31 December 2026 three real protocol tests passed. A server-decorated window moved by its title bar, minimized from its controls and restored at the same bounds. The same client drawing its own frame kept its requested content size and received clicks in the title area. The mode test ran fullscreen, maximize while fullscreen, restore to maximized, restore to floating, change to client decorations, unset the preference and destroy the decoration object. It checked the configured dimensions and that acknowledging a change alone leaves the old frame in place.

The [popup and submenu checks](#popup-repositioning), delayed GPU buffer tests and patterned GBM resize test passed on the GTX 1050 Ti. The isolated desktop test with GTK enabled also passed, including Brave menus, the fullscreen notice, focus switching, clipboard and file drops. These are protocol and rendering checks. Physical display timing remains separate.

```sh
cargo test --locked -p senin-compositor --features gbm-backend -- title_bar presentation_modes
cargo test --locked -p senin-compositor --features gbm-backend -- --ignored --test-threads=1 delayed_resize_keeps_the_pattern delayed_popup popup_reposition delayed_parent delayed_child
cargo build --locked --release -p senin-compositor -p senin-files --features gbm-backend
SENIN_TEST_GTK=1 python3 tests/wayland_desktop.py
```

## Input and geometry during delayed resize

On 31 December 2026 both patterned resize tests passed through 100 left-edge reversals. The latest target, the acknowledged configure and the sampled surface remained independent. The client acknowledged 600×320 while the displayed buffer stayed at 480×320. A region-only commit removed columns 160 through 239 from that buffer's input area. In the scaled window, pointer focus stayed on the client at columns 199 and 300 and left at 200 and 299. All four columns accepted input again after the 600×320 replacement arrived. Both the software renderer and offscreen GBM on the GTX 1050 Ti passed the pixel and pointer assertions.

The delayed DMA-BUF tests also changed the root input region and minimum size while the parent or its synchronized child waited on an acquire fence. The old limits and region applied until the new pixels could be sampled. A child still received input inside a hole in the parent. The popup test checked that repositioning, cropping and input moved together. SHM releases follow copying, and imported buffers stay referenced by each outstanding GPU submission until its completion fence signals.

```sh
cargo test --locked -p senin-compositor --features gbm-backend -- delayed_resize stalled_resize interactive_resize
cargo test --locked -p senin-compositor --features gbm-backend -- --ignored --test-threads=1 delayed_resize_keeps_the_pattern delayed_popup popup_reposition delayed_parent delayed_child
```
