# Milestones

The native display stack provides a Rust server, application socket, shell, files app, and a nested X11 backend. It includes server decorations, focus, interactive move and resize, minimize and restore, maximize, and fullscreen.

Senin can composite the X11 output with EGL/OpenGL ES and falls back to CPU rendering. The next display milestone is a direct Linux hardware backend for output and input, with seat management, display configuration, and recovery to a TTY. Rendering work includes shared GPU buffers, damage tracking and KMS presentation. The X11 compatibility path needs separate coverage for application rendering, focus, dialogs and clipboard. The [display stack decision](decisions/0002-native-display.md) describes the current scope.

## Graphics on physical hardware

1. Boot a Senin session from a TTY on one connected DRM/KMS output. Present the existing CPU framebuffer with page flips, route input to the active seat, and restore the TTY on exit.
2. Connect GPU composition to the direct display backend and measure presentation against the output's actual refresh rate. Verify on AMD, Intel and NVIDIA hardware, recording the GPU model and installed driver for each run. Exercise switching TTYs, suspend and resume, and attaching a second monitor before expanding the hardware matrix.
3. Give native applications a way to submit GPU-backed buffers. Verify app rendering and compositor rendering independently. For a browser using the optional X11 bridge, verify window behavior and check WebGL and video decoding separately.

The QEMU preview offers a basic `virtio_gpu` device and a VirGL mode. Testing vendor drivers and physical outputs requires native Linux sessions on the target hardware.

## Bootable OS acceptance

1. Start a usable Senin session from a Debian graphical login and recover to a TTY after logout or failure.
2. Build a live ISO, boot it in QEMU and exercise applications, settings, networking and audio.
3. Install onto a disposable virtual disk, detach the ISO and reboot into the installed session. Verify user files survive logout and reboot.
4. Apply an OS update, reboot and repeat session and application checks before physical hardware trials.

Later stages cover motion, productivity, accessibility, system integration and distribution.
