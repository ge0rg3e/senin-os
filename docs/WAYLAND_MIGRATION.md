# SeninOS Wayland migration

**Status** — An [opt-in preview](benchmarks/wayland-headless.md) runs Senin and Wayland clients in one scene. Brave has completed headless motion and resize tests with shared memory and [DMA-BUF](benchmarks/dmabuf.md). The [YouTube motion test](benchmarks/dmabuf.md#youtube-motion-test) also exercises 1080p60 playback during headless drag and resize. The [GBM renderer](benchmarks/gbm.md) has run on a GTX 1050 Ti through a render node. The [first physical preview](benchmarks/dmabuf.md#first-physical-display-run) completed 2,456 KMS flips. A clean VT handoff and Brave playing video while resizing over Files still need verification. The [desktop preview](benchmarks/dmabuf.md#desktop-preview) supports launching native Files and Wayland Brave from Start and switching between them. Brave [menus and fullscreen](benchmarks/dmabuf.md#menus-and-fullscreen) work in the nested preview. An [optional direct login](WAYLAND_LOGIN.md) has passed QEMU login, locking, suspend and rollback tests.

## Progress by milestone, 31 December 2026

| Milestone | Evidence so far | Remaining verification or implementation |
| --- | --- | --- |
| Test session | [Private headless sessions](benchmarks/wayland-headless.md#session-isolation) and mixed native and Wayland scenes | Repeat the [paired virtual tests](benchmarks/desktop-video-xvfb.md) on the same physical display |
| Graphics | [Delayed resize, CPU rendering and DMA-BUF](benchmarks/dmabuf.md#delayed-resize-and-local-video-31-december-2026), [simulated framebuffer rejection](benchmarks/gbm.md#recovery-from-a-rejected-framebuffer) | Physical presentation, input latency, recovery after a real rejection |
| Desktop | Brave, Files, clipboard, file drops and single-display sharing | Broader GTK, Qt, Firefox, Electron and accessibility coverage |
| Hardware and gaming | GTX 1050 Ti offscreen tests, single-output mode switching | Multiple outputs, driver matrix, game input and pacing |
| Legacy apps | Private Steam XWayland launcher | Game compatibility results and general X11 app policy |
| Session | QEMU login, locking and rollback, [headless seat input reset](WAYLAND_LOGIN.md#input-after-locking-or-switching-consoles) | Physical VT and suspend cycles with imported buffers, upgrade and recovery tests |
| Distribution | Optional Wayland installation | Switch the ISO, installer and updater, then retire the X11 desktop |

## First priority: responsive windows with low resource use

Follow the [native rendering plan](NATIVE_RENDERING.md) for the implementation order, measurement method, hardware matrix and proposed performance budgets. Start with a baseline on the current desktop. Run direct GPU tests before broad app integration. A functional Wayland window alone is insufficient to advance.

## What ships at the end

One `senin-compositor` process owns the session, input, window policy and presentation. It accepts native Senin clients and Wayland clients. DRM/KMS drives the display. The installed desktop and greeter start without Xorg, Openbox or an X11 login fallback. Safe graphics uses the same direct session with CPU rendering.

The proposed compatibility option is rootless XWayland for X11-only programs. Keep it a separate build feature and package. A clean installation must work with it absent. It must never own the seat, manage the desktop or start Openbox. Without it, X11-only applications and games will not launch. Decide whether to distribute this option after testing the actual application library.

```text
Senin apps ── senin-display ─────┐
Wayland apps ── Smithay ─────────┼─ Desktop → shared scene → GLES or CPU → DRM/KMS
X11 apps ── optional XWayland ───┘      ↑
                                  libinput + XKB
```

## Boundaries in the code

| Area | Responsibility |
| --- | --- |
| `senin-display`, `peer.rs` | Keep native socket semantics and existing clients working. |
| New `wayland/` module | Use [Smithay](https://github.com/Smithay/smithay) for protocol dispatch, surface roles, input and buffer lifetimes. Pin a compatible release after a Debian 13 build test. |
| `state.rs`, `windows.rs`, `shell/` | Give each toplevel one Senin window ID. Own focus, stacking, geometry, animations, task grouping and hit testing here. Attach popups and subsurfaces to their parent. |
| `render/`, `backend.rs`, `backend/direct/` | Keep client protocol independent of output. Share the scene across headless tests, CPU fallback and accelerated scanout. |
| `main.rs`, launcher and portal code | Drive both client sockets from the event loop, bound per-client work and route launches through one session configuration. |
| `distro/`, `senin-update`, release workflow | Ship matching binaries, dependencies, session helpers and a tested recovery path. |

The [current architecture](ARCHITECTURE.md) already has an optional single-output CPU backend with libseat, libinput and KMS. Build on that code. Keep unrelated working-tree changes separate. Review pending X11 titlebar work for reusable UI and input behavior before retiring the host.

## Delivery order

Each numbered milestone has a demonstration or a test that must pass before the dependent work ships. All new flags, modules and tests below are proposals.

### 1. Establish a baseline and an isolated test session

- [ ] Record the current X11 behavior with a local video in Brave over Files. Repeat left- and right-edge drags, rapid reversals, maximize, restore and Alt+Tab. Use a fixed test page with a visible frame counter and contrasting edges. Save resolution, scale, refresh, renderer, driver, browser version and hardware acceleration status. [All 24 virtual X11 actions passed](benchmarks/x11-video-xvfb.md). The [offscreen GPU trials](benchmarks/local-video-gbm.md) measured 1.18% video frame loss during continuous resize. The [48 matched actions](benchmarks/desktop-video-xvfb.md) showed higher video frame loss during nested Wayland resizing. The physical baseline remains open.
- [x] Add a feature-gated Wayland listener and a headless output for automated tests. Use an isolated home, mode-0700 runtime directory, private D-Bus and unique socket. Keep the test client environment free of inherited X11 display variables. Leave the installed login path unchanged.
- [x] [Map a shared-memory Wayland test window beside a native Senin test window](benchmarks/wayland-headless.md#mixed-client-responsiveness). Exercise configure, commit, frame callbacks, buffer release and client disconnect. A stalled or malformed client must leave the other window responsive.

**Pass when** CI can build the existing desktop and the experimental configuration and demonstrate both window types in the same captured scene without Xvfb or Openbox. Complete R1–R3 in order. Collect baseline measurements in the first PR.

### 2. Prove direct rendering and live resize performance

- [ ] Complete R4–R6 on physical hardware. Bring EGL/GLES to GBM/KMS, validate buffer import and synchronization, and measure direct presentation, idle load and static dragging before tuning resize behavior.

- [x] Honor committed xdg minimum and maximum sizes during floating drags. Route requests from client decorations through the focused pointer grab and signal interactive resize state. Test both limits and opposite-edge anchoring.
- [x] Implement xdg-shell toplevels, subsurfaces, popup positioning and grabs, interactive move and resize, decorations, maximize, minimize and fullscreen. Avoid duplicate decorations. [Decoration and mode checks](benchmarks/dmabuf.md#wayland-decorations-and-window-modes) passed. [Menu and submenu moves, including a delayed GPU popup](benchmarks/dmabuf.md#popup-repositioning) passed on software and offscreen GBM.
- [x] [Delay GPU buffer readiness](benchmarks/dmabuf.md#delayed-gpu-buffers) on either the toplevel or a synchronized child. Keep the previous pixels, child position and child input region together and defer both callbacks. Allow a desynchronized child to draw at its previous position while the parent waits.
- [x] [Track requested, acknowledged and committed geometry separately](benchmarks/dmabuf.md#input-and-geometry-during-delayed-resize). On a left-edge drag, anchor the right edge. Coalesce obsolete requests. Present the last complete surface tree until a conforming replacement commits. Apply geometry, damage, input regions and popup transforms together. Release buffers only when all readers finish.
- [x] Delay SHM client drawing through 100 left-edge reversals, acknowledge configures and skip intermediate sizes. Check the right edge and final buffer.
- [x] Hold a Wayland client without acknowledgements through 100 resize steps and verify that only the latest target waits. Check pointer release when a client disconnects during movement, resize or a client drag.
- [x] Check every row of each captured SHM frame for mixed generations, repeated strips and exposed black areas outside the rounded corner masks.
- [x] Repeat the [patterned frame check](benchmarks/dmabuf.md#delayed-resize-and-local-video-31-december-2026) on offscreen GBM output with a synchronized child. Verify that pointer focus follows both edges of the scaled child.

**Pass when** the synthetic client survives 100 rapid reversals with zero corrupt frames and reaches the final requested size after release. Repeat the recording scenario with native Wayland Brave and Firefox. Verify the client connection, since a browser can reuse an existing process. Require the R8 performance report and [acceptance budgets](NATIVE_RENDERING.md#2-define-acceptance-before-optimizing) before stage 3.

### 3. Complete desktop interactions

- [x] Exchange UTF-8 text between native Senin clients and Wayland Brave. The nested desktop test covers Romanian text, emoji and closing the native source before paste.
- [x] Import the current Wayland selection into Super+V on demand. Verify PNG paste into Files and back into Brave, plus text selection from history.
- [ ] Route keyboard, pointer, touchpad scrolling, key repeat, layouts, compose, input methods, cursor shapes and clipboard ownership through the focused seat. Exercise file drag and drop in both directions.
- [ ] Use the shared shell for the dock, Alt+Tab, previews, snapping, focus restoration, modal dialogs and notifications. Keep Senin pickers above applications and out of the taskbar. Preserve Show in folder, selected file highlighting and desktop labels.
- [x] [Audit](WAYLAND_LOGIN.md#launcher-and-activation-checks) `native_client`, app launchers, desktop actions, Terminal PTYs, Files document handlers and D-Bus activation. Remove forced X11 browser flags for Wayland sessions. Publish the correct Wayland socket only after it is ready and clear activation variables on logout.
- [ ] Test portal file selection, screenshots, PipeWire screen sharing, clipboard history and accessibility. Restrict capture and privileged input operations to authorized paths. Prevent capture of locked or greeter content.

**Pass when** the same interaction suite works across Senin apps, GTK, Qt, Brave, Firefox and an Electron app, including child dialogs, reconnects and closing the parent first.

### 4. Validate additional GPUs and gaming

- [ ] Repeat the direct GPU tests on each supported driver. Exercise unsupported DMA-BUF formats, synchronization failures and software fallback. Advertise only capabilities the active renderer supports.
- [ ] Recheck frame scheduling with effects and desktop services enabled. Record missed refreshes, input-to-present latency, p50/p95/p99 frame times, CPU and GPU load. Compare identical workloads against milestone 1. Measure end-to-end latency separately when hardware is available.
- [ ] Add relative pointer motion, pointer capture and confinement. Test fullscreen, Alt+Tab, focus loss and recovery at 60 Hz and high refresh. Enable direct scanout only for eligible frames and resume composition for overlays, capture and unsupported buffers. Evaluate VRR separately.
- [ ] Test mode rollback, hotplug, mixed scaling, multiple monitors, VT switching, suspend and resume. Verify software graphics on a machine without working GPU acceleration. A missing KMS device needs console recovery.

The direct Wayland session now advertises relative motion and pointer constraints. Run `cargo test --locked -p senin-compositor --features gbm-backend wayland::tests::relative` for lock, confinement, focus loss and pause coverage. An isolated Xwayland Satellite test also confirmed pointer lock and forwarded relative events. In-game rotation, switching back into a game and frame pacing still need a live session check.

**Pass when** resize correctness holds on CPU and GPU, the GPU path introduces no routine full-frame CPU readback, and repeated benchmarks show no unexplained frame pacing or latency regression. Include the GTX 1050 Ti with driver 550.163.01, a newer supported NVIDIA driver, older Intel integrated graphics and AMD Mesa. Report unsupported combinations explicitly.

### 5. Decide the scope of legacy application support

- [ ] Test Steam, a Proton title, a native Wayland game and the user's regular applications. Record the protocol each actually uses, launch success, frame pacing, clipboard and controller behavior.
- [ ] If distributing XWayland, implement its window manager inside Senin. Map windows, transient relationships, menus and selections into the shared desktop. Test restart after a crash, isolation from the greeter and operation with the package absent.
- [ ] Publish a compatibility table. Keep X11 dependencies confined to the optional feature and package. Never silently reroute failed Wayland applications to a full Xorg session.

**Pass when** the default session works with no X server and any advertised compatibility mode passes its own tests. Document unavailable titles before switching defaults.

### 6. Migrate login, locking and recovery

- [ ] Replace the Xorg handoff in `senin-session`, `senin-xclient`, the display service and PAM hooks with an explicit seat handoff between greetd's greeter and the authenticated user. Keep separate sockets and lifetimes. The greeter exposes no external app listener.
- [ ] Replace XSecureLock and xss-lock with compositor-owned locking and PAM authentication. Test manual and idle lock, failed unlock, suspend, VT return, unplugging a monitor and a failed lock helper. Keep every output covered and block application input until authentication succeeds.
- [ ] Package the compositor, session startup, recovery tools and dependencies as a compatible update. The existing binary-only local updater cannot migrate all system files. Test upgrades from stock and previously modified login scripts. Preserve local changes and restore matching helpers and binaries on rollback.
- [ ] Boot the live image and installed system in disposable QEMU guests. Exercise BIOS and UEFI, repeated login/logout, keyring unlock, forced renderer failure, software retry, offline TTY recovery and rollback. Use the shared VM workflow for compositor-only iterations. Rebuild images for packaging and boot changes.

**Pass when** a failed update can be recovered without a network or GUI, the previous release can boot, and no test exposes an unlocked session. Only then change the default.

### 7. Remove the X11 desktop

- [ ] Replace remaining Xvfb, xdotool and Openbox test dependencies with headless protocol tests and direct QEMU checks. Preserve coverage for dragging, clipboard, picker stacking, taskbar order, screenshots and focus.
- [ ] Delete the X11 host, cutouts, overlay windows, compatibility monitor, Openbox configuration and X11-specific login and lock helpers. Remove obsolete environment variables and direct X11 dependencies from the core build.
- [ ] Update `distro/vm/build.sh`, browser setup, ISO package lists, live hooks, greetd configuration, installer, updater, CI and documentation together. Audit installer-only requirements separately so the installation UI remains bootable.
- [ ] Verify a clean build, fresh installation and in-place upgrade. Inspect processes, sockets, environment, package manifests and dependency trees. No Xorg, Openbox or XWayland process may be required for login, startup, native apps, Wayland apps or recovery. Test the optional compatibility package separately.

**Pass when** the core desktop runs through login, daily use, lock, suspend and logout with X11 components absent. Recovery uses direct software rendering or a text console. A previous release stays available for offline rollback.

## Steam compatibility observations

| Application | Launch and runtime | Remaining checks |
| --- | --- | --- |
| Steam | The user resolved the installation issue. Steam recorded a successful game install on 31 December 2026. | Reproduce on a clean installation and verify clipboard and controller behavior. |
| City Car Driving (493490) | Steam recorded a Proton Experimental launch and about 11 minutes of runtime. The user reports working gameplay with intermittent flicker. | Confirm the game window protocol, measure frame pacing and reproduce the flicker. |

The desktop used accelerated EGL on a GTX 1050 Ti. During the recorded run, the compositor logged one 86 ms input delay with no paint and no recorded KMS delay. This does not establish a cause for flicker. Proton alone does not identify which display protocol the game used.

## Evidence required for each milestone

Run focused Rust tests first and `cargo check --workspace --locked` for cross-crate changes. Exercise the supported feature combinations in Debian 13 CI. Keep reproducible fixtures, frame captures, logs and hardware results alongside the [test instructions](TESTING.md). Label untested hardware and applications as unverified. A nested preview alone cannot validate scanout, input latency or safe login.
