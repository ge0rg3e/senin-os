# Rendering and performance

See the [installed X11 video benchmark](benchmarks/x11-video.md) for measured frame loss and resource usage during window movement and resize.

See the [Wayland headless smoke test](benchmarks/wayland-headless.md) for early SHM copy costs and browser CPU measurements. Its workload and output differ from the X11 video test.

The [DMA-BUF preview](benchmarks/dmabuf.md) imports client textures and includes a nested Brave launcher. The [YouTube motion test](benchmarks/dmabuf.md#youtube-motion-test) measures dropped frames and resource use for two 1080p60 clips on the offscreen output. See the [GBM comparison](benchmarks/gbm.md) for GPU composition measurements. For the physical display tests, see the [latency and resource budgets](NATIVE_RENDERING.md#2-define-acceptance-before-optimizing). Those targets have not yet been measured.

On an accelerated EGL/OpenGL ES driver, Senin keeps the wallpaper, native window surfaces and shell panels as textures. A client commit refreshes that window's texture. Moving a native window only changes the draw coordinates while its content is unchanged. OpenGL handles blending, clipping and presentation, and Senin requests a swap interval of one.

The software backend uses X11 backing pixmaps to present completed frames. During a title-bar drag, it retains the desktop backdrop and moving window in separate pixmaps. It restores the damaged output and copies the window at the latest pointer position. Only shell pixels that overlap the moving window need a new blend when the content and desktop layers are unchanged.

The event loop wakes for host or client I/O and coalesces consecutive drag motion events. Presentation targets the RandR refresh rate of the output most covered by the host window, with a 60 Hz fallback when timing data is missing. In the VM that timing comes from the virtual output. Physical presentation timing and scanout synchronization require separate validation. Native clients still rasterize their UI on the CPU and send pixels inline over a Unix stream. EGL acceleration applies to the compositor.

A Debian 13 amd64 QEMU guest with Xvfb 21.1.16 received 540 XTest motion events over three seconds while dragging a native client. Senin submitted 181 frames from the cached layers, with 180 frame intervals spanning 3001.5 ms, equivalent to 60.0 submissions per second. The rate measures submissions to the X server. A unit test checks the 120 Hz calculation from RandR mode data.

Media scales decoded video to the viewport within 960 × 540 and samples at 24 frames per second. The decoder keeps the latest frame available at its current position. During steady playback, Media copies the image into its existing window buffer and redraws only the playback controls.
