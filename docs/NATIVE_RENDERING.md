# Native rendering and latency plan

**Architecture** — Implement Wayland inside the Rust compositor. Keep the Senin protocol and shell. Use a single scene, one window policy and one presentation scheduler per output. Prove that moving and resizing are responsive at low resource cost before building out the app compatibility layer.

This is the engineering plan for stages 1–2 of the [Wayland migration](WAYLAND_MIGRATION.md). The [headless preview](benchmarks/wayland-headless.md) implements the mixed-client test and parts of R1 and R2. The [GBM preview](benchmarks/gbm.md) adds hardware composition and starts R4. [Client imports](benchmarks/dmabuf.md) cover the nested and offscreen parts of R5. The remaining design and budgets below are proposals. No results from earlier experiments count toward acceptance.

## 1. Start with the problem users can see

Two different failures need separate tests. In the X11 recording at 6.67–6.73 seconds, dragging Brave's left edge produces two page fragments and a black strip. The previous Wayland experiment reportedly lagged and used too many resources. We do not have a trace attributing that lag to a driver, client or compositor. Fixing stale pixels alone would leave the second problem unresolved.

At 1920 × 1080, a 32-bit image occupies 8,294,400 bytes. Copying that image once per refresh at 60 Hz writes 497,664,000 bytes per second, before the reads, compositing or any extra copies. This is a cost illustration, not a measurement of the old session.

| Observation on main | Implementation consequence |
| --- | --- |
| [Direct paint](../crates/senin-compositor/src/backend/direct.rs) retains a software path that draws into a CPU canvas. [Scanout](../crates/senin-compositor/src/backend/direct/scanout.rs) copies every row. | Keep that path available for recovery. Start accelerated output before judging interactive performance. |
| [Scene surfaces](../crates/senin-compositor/src/render.rs) hold CPU pixels and a revision. The patch only covers one revision. | Provide a GPU buffer reference in the scene. When revisions are skipped, merge damage or refresh that surface completely. |
| [GPU drawing](../crates/senin-compositor/src/gpu.rs) and [draw planning](../crates/senin-compositor/src/gpu/plan.rs) now serve both X11 and GBM. | Validate direct scanout, buffer lifetime and recovery on hardware. |
| [The event loop](../crates/senin-compositor/src/main.rs) uses a frame timer and a backend readiness check. | Correlate timer, GPU readiness and page-flip events. Avoid missing a refresh by sleeping for another whole interval after completion. |
| [Current measurements](PERFORMANCE.md) cover X11 submissions. [The load test](../tests/session_load.py) samples RSS and drives X11 input. | Add presentation measurements and an input driver that works without X. Keep the existing tests as a baseline during transition. |

## 2. Define acceptance before optimizing

Start with the GTX 1050 Ti at 1080p60. Record the actual driver, connector, mode, refresh, compositor revision, app version, browser backend, acceleration and video decoder for every run. Compare on the same display and workload. Use fixed refresh with VRR disabled first.

These are initial engineering targets for the accelerated path. A missed budget requires a trace and a fix or an explicit revision justified by measurements. Do not silently relax thresholds. At 60 Hz one refresh takes 16.67 ms. Report milliseconds as well as refresh intervals.

| Question | Proposed pass condition | How to measure |
| --- | --- | --- |
| Does the window follow the pointer? | Under continuous movement, p95 at most two refresh intervals and p99 at most three from input arrival to presentation of the corresponding geometry. | Associate the newest applied input sequence with the output frame. Also count skipped motions and maximum visible position error. |
| Does rendering stay smooth? | At least 99% of eligible fixed-refresh deadlines met during steady drag. No unexplained stall over 50 ms at 60 Hz. | Count actual flips while a visual change is due. Exclude intentional idle periods and separately report client stalls. |
| Does resizing stay coherent? | Zero mixed generations, blank strips or wrong-edge jumps across 100 reversals on each edge. Show the final ready buffer within two refreshes. | Use marked frames and compare edge coordinates. Report time from button release to client readiness separately. |
| Is the idle desktop quiet? | No continuous redraw or upload on an unchanged screen. Target under 1% of one CPU core for the compositor over 60 seconds with no animated clients. | Count wakeups and redraw reasons. Explicitly identify clock, caret, notification and cursor changes. |
| Is moving a static window cheap? | Zero repeated uploads of unchanged client pixels, zero full-output CPU copies and zero synchronous GPU readbacks during normal accelerated dragging. | Instrument bytes copied, texture imports, uploads, readbacks and output damage. Disable recording during timing runs. |
| Is the overall system lighter? | For drag and resize, target no more CPU time per second than the current desktop stack, with no repeatable increase above 10% in total CPU or GPU busy time at comparable output. | Compare Senin + Openbox + Xorg against Senin + any compatibility processes. Also measure the whole session including browser helpers. Report absolute deltas for near-zero values. |
| Does resource use recover? | After warm-up, no continuing growth across ten batches of 100 resize/open/close cycles. After settling, no dead-window buffers or descriptors. Target PSS and attributable GPU memory within 10% of the warm baseline. | Record proportional memory, file descriptors, active imports, pending releases, cache bytes and vendor memory counters where available. Explain allocator caches separately. |

Compare **correct frames delivered** as well as resource use. A frozen window can make a CPU graph look excellent. A window that follows the pointer while its contents stay stale also fails the test.

## 3. Instrument once, reuse everywhere

- [ ] Give every input batch, configure, surface commit, output submission and completed presentation an ID. Record output ID, monotonic timestamp, affected window and damage. Normalize clocks before subtracting timestamps. Exclude text, filenames and clipboard contents.
- [ ] Add a bounded in-memory trace ring and counters. Write summaries off the presentation thread. Default tracing off. Measure the overhead of enabling it.
- [ ] Distinguish input received, geometry applied, client configure sent, commit received, buffer ready, rendering begun, submission, page flip and buffer retirement. A swap return or frame callback cannot stand in for presentation.
- [ ] Report queue depth, oldest pending event, CPU time by stage, GPU time when supported, pixels damaged, imports and cache evictions. Keep the reason for each repaint and fallback. Report missing counters as unavailable.
- [ ] Aggregate p50, p95, p99, worst stall and missed deadlines per workload. Keep separate distributions for pointer motion, window movement, live content changes and resize completion. Use a high-speed camera for input-to-photon claims.
- [ ] Use comparable external measurements for X11 and direct output when their event traces differ. Do not compare X11 enqueue time directly with DRM flip completion.

### Diagnosing a slow frame

| Evidence | First investigation |
| --- | --- |
| Input arrives late while a client sends large frames | Socket read budgets, event dispatch fairness and blocking decode |
| Pointer moves but window geometry waits | Client acknowledgement coupled to movement, queued move requests or a stale grab |
| Window moves but content trails | Configure cadence, app render time, fence readiness and stale buffer selection |
| GPU is idle while CPU usage spikes | Software fallback, pixel conversion, full-output copies, texture churn or blocking driver calls |
| GPU is busy with unchanged content | Unbounded repaint loop, backdrop blur, effects, damage expansion or unnecessary composition |
| A ready frame waits nearly one extra refresh | Timer phase, double throttling, queued flips or queue depth |
| Memory rises after windows close | Retained snapshots, unreleased buffers, fence descriptors, thumbnails or stale output ownership |

## 4. Build the shortest native path

### A. Keep one owner of desktop state

Use Smithay for Wayland protocol handling in the compositor process. Keep Senin in charge of policy. The direct backend owns seat devices and presentation. Never open a second input stack or create a proxy native application for each Wayland window.

- [ ] Separate the part of `Window` that stores bounds, focus, transitions and constraints from the native `Peer`. Use a typed client reference for native and Wayland clients. Resolve each handle through a generation-checked registry.
- [ ] Map one xdg-toplevel to one task. Keep subsurfaces, client-side decorations and popups in a surface tree. Respect parent relationships and popup grabs. Do not introduce a second stacking list for external apps.
- [ ] Use the same geometry transforms for paint, damage, input, window previews and screenshots. Test fractional positions, clipping and negative coordinates. Keep the coordinate space of each rectangle explicit.
- [ ] Dispatch Wayland and Senin clients through the existing poll loop or one replacement event loop. Drain input and presentation events fairly even if one client floods commits. Bound per-client work and flush writes without blocking.

**Review test** — A native and a Wayland window can cross each other, exchange focus and close independently. Neither a stalled client nor an invalid buffer can freeze the shell.

### B. Avoid unnecessary pixel transfers

| Source | Normal path | Fallback |
| --- | --- | --- |
| Existing Senin RGBA frame | Retain a texture by window and revision. Upload only valid changes. | Existing CPU surface and bounded damage |
| Wayland shared memory | Validate bounds and format, copy only required regions into owned storage or a retained texture. | CPU composition of valid shared-memory formats |
| Wayland DMA-BUF | Import supported planes, strides, offsets and modifiers into the EGL renderer. Reuse imports while valid. | Negotiate a supported path and report import failure correctly. Never interpret an unknown layout as linear pixels. |
| Shell, wallpaper and icons | Retain unchanged resources. Move them through transforms. | Cache software layers and redraw affected regions |
| Compatible fullscreen buffer | Consider direct scanout after composition passes. | Composited presentation on rejection or when another visible element requires it |

- [ ] Split EGL display and target handling from shared scene drawing. Start with a single renderer and one output. Avoid a chain of offscreen renderers or a permanent full-size CPU staging image on the GPU path.
- [ ] Add an explicit scene buffer variant for imported resources. Keep GPU handles on their owning thread. Validate resource sizes and bound bytes per client and for the session before allocating.
- [ ] Track the last use of each buffer across composition, capture, direct scanout and every output. A newer commit does not imply the old buffer is free. Release promptly once all consumers are done.
- [ ] Model acquire and release synchronization explicitly. Never wait for a client's fence on the input thread. A late surface keeps its previous valid content while other windows continue. Advertise [explicit synchronization](https://wayland.app/protocols/linux-drm-syncobj-v1) only when the complete path works.
- [ ] Use a software path for unsupported GPUs. Make renderer type, selected device, import failures and fallback reason visible in diagnostics. Test SHM-only operation independently.

**Review test** — Drag a paused video and a static file window for 30 seconds. After warm-up, unchanged textures are reused and the accelerated path performs no full-screen CPU copy. Repeat with video playing and verify only changing content incurs transfers.

### C. Schedule around the display

1. Drain ready seat, client, fence and output events within a work budget. Preserve key, button and grab boundaries. Coalesce only replaceable absolute motion. Accumulate relative deltas for games.
2. Update the pointer and window target independently of client drawing. Snapshot the newest eligible surface state per output while respecting synchronized subsurface commits.
3. Compute visible damage from old and new bounds, content, cursor, shadows, blur sampling and exposed regions. Track damage history for reused back buffers. Use a complete redraw when age or history is unknown.
4. Predict the next presentation deadline from actual flip feedback. Start with a conservative measured render margin. If nothing changed, sleep until an event or real timer is due.
5. Submit at most one outstanding flip per output initially. Keep pending scene state replaceable. Do not accumulate a FIFO of obsolete drag frames. Revisit buffering only if traces justify the latency trade-off.
6. On completion, retire prior resources, report [presentation feedback](https://wayland.app/protocols/presentation-time) for displayed or discarded content and schedule the next frame when required. Send frame callbacks to pace visible clients according to the [Wayland protocol](https://wayland.freedesktop.org/docs/html/apa.html).

Prefer a hardware cursor when supported. Fall back to a damaged software cursor. Measure window movement independently because a smooth cursor can hide a delayed scene. When a client is hidden, limit frame work and avoid new imports until needed. Test restoring it without waiting indefinitely for a callback.

**Review test** — Replay 125, 500 and 1,000 Hz pointer streams at fixed 60 Hz and on a high-refresh output. Check latency percentiles, input sequence ordering, final coordinates, idle wakeups and responsiveness under competing client load.

### D. Make resize visually coherent

Track four pieces of state per toplevel. They are the user's current target, the last configure sent, the configure acknowledged by the client and the last usable committed surface tree. Follow [xdg-shell configure semantics](https://wayland.app/protocols/xdg-shell). An acknowledgement alone cannot supply new pixels.

- [ ] For movement, update the scene transform immediately. Do not resize or upload the client.
- [ ] For a resize, hold the opposite edge fixed, apply size constraints, bound outstanding state and coalesce redundant intermediate targets. Send the final target and clear the resizing state on release. Handle clients that skip intermediate serials or commit a different valid size.
- [ ] While waiting, show the last coherent content anchored to the fixed edge. Clip it during shrink and fill uncovered space deliberately during growth. Compare a bounded preview transform with an unscaled preview in the browser test. Never combine unrelated old and new page regions.
- [ ] Commit geometry, regions, scale, decorations and synchronized child surfaces as one scene change. Use the same transform for pointer hit testing. Record how long a preview remains visible.
- [ ] Cancel cleanly on Escape, disconnect, output loss or lock. Keep other apps usable even if no new buffer arrives. Make pointer release reliable after a stalled resize.

**Review test** — Inject client delays of 0, 8, 20, 50 and 200 ms, skipped configures and a never-ready buffer. Use unique frame numbers in all corners. Check every composite for mixed frames and test clicks on moving controls. Run the same script against Files and a Wayland test client, then repeat the original Brave workload.

## 5. Benchmark the whole session

Use release builds on Debian 13. Warm up for 30 seconds. Run each interactive case five times for 30 seconds, alternating baseline and candidate order. Use the same input trace, application builds, isolated profiles, local media, power mode, settings and monitor. Record cold startup separately. Retain every run, including failed ones. Disable capture for timing, then repeat with capture enabled to check visual correctness and observer overhead.

| Case | Workload | What would block progress |
| --- | --- | --- |
| Idle | Empty desktop, then ten static windows, then a minimized video | Repeated full paints, periodic large allocations or background work proportional to hidden windows |
| Move | Drag Files, a static Wayland test window and Brave across each other | Visible pointer separation, repeated content uploads, corrupted stacking or input mismatch |
| Resize | Repeatedly drag each edge and corner over Files, with Brave paused and playing | Old page fragments, black strips, jumping anchor, stale final geometry or resource growth |
| Browser | Scroll a local page, type, switch tabs and play a fixed 1080p60 clip | Decoder fallback left unreported, compositor stalls or excessive copies |
| Effects | Repeat moves with effects off, then with shadows, blur, transitions and previews enabled individually | A default effect breaks the budget or does work for covered content |
| Multitasking | Ten clients, one suspended, a busy browser and repeated focus switches | Event starvation, missed button release, stuck focus or unbounded pending work |
| Gaming | Native Wayland game, then optional XWayland/Proton. Repeat windowed, borderless, fullscreen, Alt+Tab and with a notification. | Input loss, broken relative motion, missed synchronization, worse frame-time tails or a black screen when leaving scanout |
| Recovery | Lock while dragging, suspend during playback, switch VT, unplug and reconnect a monitor, restart a client | Stale private pixels, stuck input, freed resources still in use or a persistent busy loop |
| Endurance | Repeated open/close, resize and fullscreen cycles, then two hours of mixed use | Growth in memory, descriptors, imports, callbacks or queue depth after warm-up |

### Hardware matrix

| Environment | Required evidence |
| --- | --- |
| Headless CI | Deterministic buffer, damage, input, configure and resource accounting tests. Use a fake clock for ordering. |
| QEMU preview | Direct session, software rendering, login, lock, crash recovery and offline rollback. Deploy desktop-only changes through the shared workflow. |
| GTX 1050 Ti with NVIDIA 550.163.01 | First hardware target. Record KMS, GBM, EGL, DMA-BUF formats, sync capabilities and actual driver behavior. Verify both negotiated acceleration and explicit fallback. |
| Same GPU with a newer supported driver | Repeat independently where available. Do not change the development host's driver as part of testing. |
| Older Intel integrated GPU and AMD Mesa | Check shared memory, limited bandwidth, GPU memory pressure, effects and screen capture. |
| High-refresh and mixed-output hardware | Check independent pacing, scale boundaries, output removal, fullscreen transitions and VRR separately. |

Do not use VM results to claim hardware latency. Do not average a failing GPU into a fleet-wide pass. If a proprietary driver cannot support a reliable path, publish the limitation, retain the previous release for affected users and keep the new default gated.

### Resource policy for limited hardware

1. Preserve input, frame correctness and lock behavior first. Prevent runaway work at the source.
2. Bound cached previews and imported resources by bytes, evict inactive entries and use separate limits for client-owned and compositor-owned memory. Never evict resources still referenced by a scanout or GPU operation.
3. Under sustained overload, reduce backdrop blur and live preview refresh first. Expose a reduced-effects preference and record the reason for automatic changes. Re-test full effects independently.
4. Retain CPU fallback with damage history for alternating buffers. Test a moving cursor over a static desktop and a small changing window. Require idle quiescence, correct pixels, stable memory and working recovery even when the GPU performance budget cannot be met.
5. Keep graphics API selection capability-based. Avoid a mandatory Vulkan dependency for the shell. Validate game rendering and compositor rendering separately.

## 6. Implementation backlog and decision points

Each row is a reviewable change. Keep the existing login path intact through R10. A prototype that only works inside another desktop does not count as direct-output evidence.

| Order | Change | Evidence required to proceed |
| --- | --- | --- |
| R1 | Add trace IDs and counters to the existing event loop, native client path and output backends. Add a repeatable local browser fixture and input script. | Baseline report with limitations, raw samples and trace overhead |
| R2 | Extract shared window policy and renderer resources from the X11 host. Keep current output selectable. | Existing compositor, label, picker, drag, clipboard and window tests pass |
| R3 | Add a headless output with fake timing, a private Wayland socket and a small SHM test client. | Two protocols share one scene. No X server required by this test |
| R4 | Build direct EGL/GLES on GBM. Present a static scene, then a moving native window. Preserve CPU recovery. | Real flip timestamps, idle counters, hotplug failure handling and GPU identification |
| R5 | Add retained SHM textures, DMA-BUF capability negotiation, import caching, fence handling and bounded release tracking. | No per-move upload, no leaked buffers and no UI stall from a late fence |
| R6 | Implement per-output scheduling, damage history, hardware cursor and visibility throttling. | Static drag and idle budgets on the first physical GPU |
| R7 | Implement xdg-shell resize, synchronized children, popups and geometry-aware input. | Artificial delay suite and all four edge tests pass without stale strips |
| R8 | Run Files and native Wayland Brave together on direct output. Repeat the recorded workload with local media. | Five comparable runs, visual evidence and resource reports. Stop for investigation if any required budget fails |
| R9 | Add desktop services and effects in independently measurable changes. | Re-run the R8 comparison after each change and check picker, clipboard, sharing and lock interactions |
| R10 | Add game input, fullscreen optimization, optional compatibility and the wider hardware matrix. | No input or pacing regression in the supported configurations. Publish exceptions |
| R11 | Migrate the greeter, lock, packages and updater in the preview VM. | Pass the [migration recovery checks](WAYLAND_MIGRATION.md#6-migrate-login-locking-and-recovery) |
| R12 | Retire the Xorg desktop and Openbox after the full release gate. | Fresh install, in-place upgrade and offline restoration on supported configurations |

### Required result record

Store baseline and candidate records with the same fields. Keep only synthetic or explicitly approved media. A missing measurement is an open item.

```text
revision / build features / date / test case / run number
hardware / kernel / driver / output mode / scale / VRR
client / protocol / decoder / renderer / buffer format / sync path
input events / geometry updates / presentation count / missed deadlines
input-to-present p50 p95 p99 / client-ready delay / worst stall
CPU seconds by process / GPU busy / power if available
PSS / GPU memory / live imports / open descriptors / queue high-water mark
bytes uploaded / copied / read back / output damage / fallback reason
visual failures / raw trace location / verdict / follow-up
```

**First go/no-go decision** — Present the R8 evidence before expanding scope. If geometry waits on a client, fix scheduling. If uploads dominate, fix buffer handling. If one driver fails, isolate its capability path. If available data cannot distinguish these causes, improve instrumentation first. Never remove the working session to force adoption.
