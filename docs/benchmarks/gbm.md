# GBM output preview, 28 December 2026

The opt-in `gbm-backend` feature shares Senin's GLES renderer between X11 and GBM. A DRM render node can exercise GPU composition without acquiring the seat or replacing the current desktop. The existing software renderer remains available.

## Reproduce the comparison

Use Linux with the direct backend build dependencies, libgbm-dev, libEGL and an accessible hardware render node. These commands use the node on the test machine.

```sh
cargo build --locked --release -p senin-compositor --features gbm-backend
cargo test --locked -p senin-compositor --features gbm-backend retained_window_across_gbm_swaps -- --ignored
for mode in stationary move resize; do
    python3 tests/wayland_browser.py --mode "$mode" --trace "target/cpu-$mode.trace"
    python3 tests/wayland_browser.py --render-node /dev/dri/renderD128 --mode "$mode" --trace "target/gpu-$mode.trace"
done
```

The dedicated hardware test holds the previous front buffer through the next swap. It draws a solid window at four positions, reads one pixel per frame to check its location and color, and checks that only the first frame uploads the texture. Production code has no such readback.

## Test conditions

Ryzen 2600, GTX 1050 Ti, NVIDIA 550.163.01. The [headless fixture](wayland-headless.md) used the same local CSS animation for both backends. Each row represents one five-second sample after three seconds of startup. CPU percentages use one logical core as 100%. PSS is proportional process memory at the end of each run. MB/s uses decimal units.

| Mode | Output | Paints | Median paint | Senin CPU | Senin PSS | Brave CPU | SHM MB/s | Texture MB/s |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Stationary | CPU | 300 | 3.33 ms | 34.0% | 32.7 MiB | 79.0% | 107.2 | 0 |
| Stationary | GBM | 300 | 1.18 ms | 12.2% | 75.0 MiB | 84.1% | 107.1 | 116.7 |
| Move | CPU | 299 | 3.31 ms | 30.2% | 32.7 MiB | 78.3% | 106.4 | 0 |
| Move | GBM | 300 | 1.55 ms | 14.6% | 77.0 MiB | 89.9% | 107.1 | 116.7 |
| Resize | CPU | 300 | 3.32 ms | 35.6% | 31.2 MiB | 113.9% | 103.0 | 0 |
| Resize | GBM | 300 | 1.14 ms | 17.0% | 76.6 MiB | 105.9% | 103.8 | 110.6 |

GPU composition reduced Senin CPU time and increased process memory in this sample. Painting covers the time spent submitting the scene, including the swap and GBM lock. The timer excludes copying from the client before paint. It cannot establish when the GPU finished or when pixels appeared on the monitor. Brave logged Vulkan and GPU command-buffer errors during startup. Hardware rendering was confirmed for Senin only. There was no video decoder workload. Full local traces live in `target/desktop-benchmark/gbm-{cpu,gpu}-{stationary,move,resize}.trace`.

The compositor copies a bounded damage rectangle from SHM for compatible commits. It takes the full attachment when size changes or an earlier commit was superseded. The GLES 2 uploader includes unchanged columns to upload contiguous rows without a staging copy. This accounts for the higher texture traffic. Unchanged windows reuse their existing textures.

## Physical output and recovery

The experimental `--wayland --drm` path requires a separate active Linux VT and a seat-accessible card. It requests GBM buffers, registers the returned layout with DRM, holds the old framebuffer until the flip completes and traces the KMS sequence and timestamp. The headless tests did not switch VTs or exercise the physical connector. The [first physical run](dmabuf.md#first-physical-display-run) confirmed modesetting and page flips. Hotplug, seat recovery and CPU fallback for SHM clients after a rejected flip still need validation. Keep the existing login session until those checks pass. `SENIN_RENDERER=software` selects CPU output for direct mode.

NVIDIA 550 returned ENOSYS for explicit GBM surface usage flags here. The preview retries surface creation with driver-selected usage only on that error. A real KMS framebuffer still has to accept the resulting layout.

### Recovery from a rejected framebuffer

When KMS rejects a GBM layout during registration, modesetting or an asynchronous page flip, Senin requests a redraw. With shared-memory clients it can switch to CPU rendering. With DMA-BUF enabled it keeps the EGL context alive, reads the finished GPU scene into a reusable canvas and copies that canvas into a linear DRM framebuffer. This adds a full-frame readback on every fallback frame. Normal accelerated presentation skips that copy.

The fallback handles unsupported layouts and the driver errors `EINVAL`, `ENOSPC` and `EOPNOTSUPP` on GPU submission. A busy page flip still follows the bounded retry path. A rejected linear flip, loss of display access or loss of the EGL context with DMA-BUF active can still end the session. Look for `event=kms-linear-fallback` in the latency trace when an asynchronous rejection or a rejected DMA-BUF session framebuffer triggers recovery.

The following test uses a simulated driver rejection and a real unattached framebuffer. Set the card and render node to the same GPU.

```sh
SENIN_TEST_DRM_CARD=/dev/dri/card0 SENIN_RENDER_NODE=/dev/dri/renderD128 \
  cargo test --locked -p senin-compositor --features gbm-backend rejected_flip_can_copy -- --ignored
```

On the GTX 1050 Ti the test verified the first, second and last rows of a 317×239 frame while retaining the previous GBM buffer. The DMA-BUF scanout test also checks imported pixels in the local copy. The cursor test verifies a hidden cursor in the remote capture and a visible cursor in local output. These tests leave the active monitor untouched. A physical flip rejection followed by a successful linear flip still needs verification.

## COSMIC comparison

Reviewed System76's cosmic-comp revision `2b5c481`. Its [client DMA-BUF import](https://github.com/pop-os/cosmic-comp/blob/2b5c481/src/backend/kms/mod.rs#L725-L781) checks EGL image creation. Its [scanout feedback](https://github.com/pop-os/cosmic-comp/blob/2b5c481/src/backend/kms/surface/mod.rs#L1588-L1632) limits advertised scanout layouts to formats the renderer can also sample. [Acquire synchronization](https://github.com/pop-os/cosmic-comp/blob/2b5c481/src/wayland/handlers/compositor.rs#L184-L236) gates commits until the producer is ready. The [DMA-BUF preview](dmabuf.md) exercises the import and release path on one device.

COSMIC [disables overlay planes for NVIDIA](https://github.com/pop-os/cosmic-comp/blob/2b5c481/src/backend/kms/mod.rs#L1144-L1154) and [starts rendering immediately on that vendor](https://github.com/pop-os/cosmic-comp/blob/2b5c481/src/backend/kms/surface/timings.rs#L366-L389). Senin currently uses a single primary plane and paces direct output through the pending flip. COSMIC [repositions the window after a resize commit](https://github.com/pop-os/cosmic-comp/blob/2b5c481/src/shell/layout/floating/grabs/resize.rs#L608-L644). Senin's preview updates geometry immediately and scales the most recent complete frame. Compare both behaviors under an intentionally delayed client before finalizing that policy.
