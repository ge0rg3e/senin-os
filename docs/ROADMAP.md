# Milestones

The native display stack provides a Rust server, application socket, shell, files app, and a nested X11 backend. It includes server decorations, focus, interactive move and resize, minimize and restore, maximize, and fullscreen.

Senin can composite the X11 output with EGL/OpenGL ES and falls back to CPU rendering. The optional direct backend presents the CPU scene on one DRM/KMS output and handles seat input and virtual terminal changes. Rendering work includes GPU composition on the direct backend, shared GPU buffers, and damage tracking. The X11 compatibility path needs coverage for application rendering, focus, dialogs and clipboard. The [display architecture](ARCHITECTURE.md) describes the current scope.

## Graphics on physical hardware

1. Boot a Senin session from a TTY on one connected DRM/KMS output. Present the CPU framebuffer with page flips, route input to the active seat, and restore the TTY on exit. This path was verified with VirtIO in QEMU and needs validation on physical outputs.
2. Connect GPU composition to the direct display backend and measure presentation against the output's actual refresh rate. Verify on AMD, Intel and NVIDIA hardware, recording the GPU model and installed driver for each run. Exercise switching TTYs, suspend and resume, and attaching a second monitor before expanding the hardware matrix.
3. Give native applications a way to submit GPU-backed buffers. Verify app rendering and compositor rendering independently. For a browser using the optional X11 bridge, verify window behavior and check WebGL and video decoding separately.

The QEMU preview offers a basic `virtio_gpu` device and a VirGL mode. Testing vendor drivers and physical outputs requires native Linux sessions on the target hardware.

## Bootable OS acceptance

1. Start a usable Senin session from a Debian graphical login and recover to a TTY after logout or failure.
2. Build a live ISO, boot it in QEMU and exercise applications, settings, networking and audio.
3. Install onto a disposable virtual disk, detach the ISO and reboot into the installed session. Verify user files survive logout and reboot.
4. Apply an OS update, reboot and repeat session and application checks before physical hardware trials.

## Desktop feature plan

The current Settings protocol covers light mode, reduced motion, opaque panels, high contrast, desktop item visibility, clock format and display controls. Expand the native Rust shell and Settings app in these steps, using existing Linux services for device management and permissions.

1. **Session controls** (implemented, QEMU resume issues under investigation). Offer logout and supported suspend, restart and shutdown actions in Start.
2. **Quick Settings** (ALSA controls verified in QEMU, PipeWire and Wi-Fi pending). Click the network indicator or clock, or press Super+A. The panel controls volume, speaker and microphone mute, default PipeWire output, Wi-Fi radio and network selection. The ISO includes PipeWire and NetworkManager. The minimal VM uses ALSA and systemd-networkd.
3. **Lock and power management**. Installed X11 sessions use xss-lock and XSecureLock with the Senin login form for password authentication and locking on sleep. Super+L, the Quick Settings lock action, wrong-password rejection and idle locking passed QEMU checks. Verify resume and physical battery and brightness controls. The direct backend still needs a locker.
4. **Displays and input**. Single-output X11 sessions support resolution, refresh rate and scale previews with a 15-second rollback. Add persistent per-monitor settings, monitor arrangement and hotplug handling. Extend the single-output direct backend. X11 sessions support keyboard layouts, key repeat, pointer speed, natural scrolling and tap-to-click on compatible devices. Add shortcut customization and verify physical touchpads.
5. **Window management**. Native windows support edge snapping, corner tiles and keyboard tiling. Four native workspaces have a visual Alt+Tab switcher. Test focus restoration with minimized and external windows.
6. **Notifications and capture**. The desktop supports notification history, Do Not Disturb, StatusNotifierItem indicators, native screenshots and silent screen recording. Add support for applications that publish DBusMenu trees.
7. **Personalization and accessibility**. Users can choose a JPEG wallpaper, accent color, dock visibility and larger labels. Magnification, an on-screen keyboard and local speech are available. Extend speech coverage beyond the supported native controls.
8. **System integration**. Settings supports Bluetooth pairing without a PIN, removable drives and safe eject, CUPS printer selection, default apps, dock date and time formats and local accounts. Verify privileged account changes in a disposable administrator session. Update controls remain deferred.
