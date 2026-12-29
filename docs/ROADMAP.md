# Senin roadmap

See the [preview guide](../distro/vm/README.md) for available features and shortcuts.

Keep desktop features in Rust and reuse existing Linux services for hardware access and authorization. For each change, run the relevant [tests](TESTING.md), record the result and update the checklist.

## Native app SDK for third-party developers

Developers should be able to build, test and distribute a native SeninOS app from their own repository without rebuilding the OS or compositor.

- [ ] **SDK installer for developers.** Package `senin-sdk` for installation through APT and App Center. Include the `senin` command, starter templates and build dependencies. Verify that a developer can create and run a project on a fresh installation.
- [ ] **App installer for users.** Have `senin package` build a Debian package with the executable, icon and native desktop entry. Let users open the package in App Center, review its source and requested package changes, then approve installation. Test launch, upgrade and removal on a system without the SDK.
- [ ] **Developer guide.** Walk developers through installing the SDK, creating a first window, running the app on SeninOS and packaging it for other users. Include a runnable starter project and API reference.
- [ ] **Native SDK.** Provide a versioned Rust library that external projects can use without a SeninOS checkout. Reuse `senin-display` and `senin-ui` so built-in and third-party apps share the same window, rendering and input code. Document [display protocol](DISPLAY_PROTOCOL.md) compatibility across releases.
- [ ] **Toolkit support.** Evaluate a native backend for an existing toolkit such as GPUI. Test whether it can submit frames and receive events directly through the Senin socket without an X11 bridge.
- [ ] **Standalone example.** Build a sample app in a separate repository and install its executable, icon and desktop entry on a stock SeninOS image. Verify that it launches from search in its own process, appears in the taskbar and handles resizing, keyboard and pointer input like Files. The test must pass without modifying or rebuilding `senin-compositor`.

## Desktop feature plan

### Session reliability

- [ ] **Browser integration.** Exercise Firefox ESR on the ISO. Verify browser dock focus and close, file dialogs and multiple windows on both images.
- [ ] Boot the [recovery entries](UPDATES.md#boot-and-startup-recovery) on an installed system and exercise a failed greeter and user session through greetd.

- [ ] **Hardware suspend and resume.** Check physical display and input recovery, idle locking and application state.
- [ ] **Direct session lock.** Implement locking for the DRM/KMS backend. Exercise manual lock, idle timeout, suspend and TTY switching. The current XSecureLock integration covers X11 sessions.

### Desktop and Settings

- [ ] **Bluetooth.** Add interactive PIN entry and passkey confirmation to the existing BlueZ pairing flow. Handle rejection, cancellation and timeout without leaving a pending prompt.
- [ ] **Region and time.** Add time zone and language selection. The existing per-user preferences control the dock date format and 12/24-hour clock.
- [ ] Exercise monitor replacement and unavailable modes on hardware. Extend mode selection and preview rollback to the direct backend.

### Accessibility

- [ ] **Screen reader.** Extend focus announcements to more native controls, including login and Terminal. Keep passwords and hidden input silent. Investigate accessibility support for external X11 applications separately.
- [ ] **Text size.** Extend Larger Text beyond Settings and shell panels. Check native app content, dialogs and buttons for clipping at the smallest supported window sizes.
- [ ] **On-screen keyboard.** Follow the selected keyboard layout, including Romanian characters. Preserve focus and test typing in native apps.

## Wayland migration

Follow the [Wayland migration plan](WAYLAND_MIGRATION.md) to bring external windows into Senin’s compositor and retire the Xorg and Openbox session. Start with the [native rendering benchmarks](NATIVE_RENDERING.md) and the Brave resize regression. Require measured latency and resource results before switching sessions.

## Graphics on physical hardware

The [display architecture](ARCHITECTURE.md) covers the native protocol and X11 session. The direct backend currently presents a CPU framebuffer on one DRM/KMS output.

- [ ] Add GPU composition to the direct backend and measure frame pacing at the selected refresh rate. Keep the CPU fallback usable.
- [ ] Support GPU-backed buffers in the [native protocol](DISPLAY_PROTOCOL.md) and track damaged regions to avoid unnecessary redraws. Test client rendering separately from composition.
- [ ] Review application isolation and the [session boundaries](SECURITY.md) before wider deployment.

## Implemented features that need testing

Use a disposable VM for account changes and installation tests. Record the image revision, backend and hardware with each result.

- [ ] **Accounts.** The preview has passed sign-in and the Add User prompt was tested through cancellation. In an authorized administrator session, create a standard account, change its password, reset it from another account and verify login. Check that an unauthorized request leaves accounts unchanged.
- [ ] **Speech.** Verify audible playback, repeat and interruption on a real audio output. Check that speech stops on focus loss and stays silent during password entry. Local speech synthesis and the Settings switch have been exercised.
- [ ] **Windows.** Check focus restoration across Alt+Tab, minimized windows, workspace changes and external X11 dialogs. Test clipboard exchange, browser rendering, WebGL and video decoding separately.
- [ ] **Quick Settings.** Verify PipeWire output switching, microphone capture, Wi-Fi connection and reconnection on a system with NetworkManager. The minimal VM covers ALSA controls.
- [ ] **Peripherals.** Test Bluetooth pairing on a physical adapter, printing through a configured CUPS queue and safe eject on a physical USB drive. Confirm that Files updates its Volumes list after mount and unmount.
- [ ] **Laptop controls.** Verify battery reporting, brightness changes, tap-to-click and natural scrolling on physical hardware.
- [ ] **Graphics.** Check page flips, refresh rate selection, input routing and TTY restoration on a single physical output. Record GPU model and driver for AMD, Intel and NVIDIA runs.

## Bootable OS acceptance

- [ ] Verify a published update between two signed release images and start a fresh graphical session.

Earlier builds passed a live UEFI boot and a guided BIOS installation in QEMU. Repeat the [installer tests](../distro/iso/BUILD.md#5-test-the-installer) with the latest desktop.

- [ ] Build and verify the ISO. Boot the live desktop and exercise native apps, Settings, networking and audio.
- [ ] Install to an empty virtual disk in BIOS and UEFI modes. Remove the ISO, boot the installed system and check that user files and preferences survive logout and reboot.
- [ ] Apply Debian updates through APT, reboot and repeat login and application checks. Confirm TTY recovery after a failed graphical session.
- [ ] Test encrypted storage and dual boot on disposable disks before physical installation trials.

## Deferred

- **Multi-monitor support**, including arrangement, hotplug and per-monitor preferences.
