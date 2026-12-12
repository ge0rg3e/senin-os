# Senin roadmap

This checklist tracks work remaining after the [VM preview at 7ca1834](https://github.com/ge0rg3e/senin-os/commit/7ca1834). See the [preview guide](../distro/vm/README.md) for available features and shortcuts, and [engineering status](STATUS.md) for results from earlier builds.

Keep desktop features in Rust and reuse existing Linux services for hardware access and authorization. For each change, run the relevant [tests](TESTING.md), record the result and update the checklist.

## Desktop feature plan

### Session reliability

- [ ] **Boot and sign-in.** Reproduce the intermittent QEMU startup freeze and the black screen after login separately. Compare WHPX and software emulation. Check that the desktop appears without keyboard input after repeated cold boots.
- [ ] **Suspend and resume.** Recover the display and input after wake. Verify that a locked X11 session stays locked until authentication and that open apps survive. Retest restart under WHPX.
- [ ] **Direct session lock.** Implement locking for the DRM/KMS backend. Exercise manual lock, idle timeout, suspend and TTY switching. The current XSecureLock integration covers X11 sessions.

### Desktop and Settings

- [ ] **Tray menus.** Render DBusMenu trees for apps that only export a menu. Handle nested items, disabled actions and live updates. Extend [the tray test](../tests/tray.py) to verify action dispatch and menu dismissal when the app exits. The dock already supports StatusNotifierItem icons, activation and context menu requests.
- [ ] **Bluetooth.** Add interactive PIN entry and passkey confirmation to the existing BlueZ pairing flow. Handle rejection, cancellation and timeout without leaving a pending prompt.
- [ ] **Region and time.** Add time zone and language selection. The existing per-user preferences control the dock date format and 12/24-hour clock.
- [ ] **Single display.** Save confirmed X11 mode and scale choices across logins. Fall back to a supported mode when a saved mode is unavailable. Extend mode selection and preview rollback to the direct backend.

### Accessibility

- [ ] **Screen reader.** Extend focus announcements to more native controls, including login and Terminal. Keep passwords and hidden input silent. Investigate accessibility support for external X11 applications separately.
- [ ] **Text size.** Extend Larger Text beyond Settings and shell panels. Check native app content, dialogs and buttons for clipping at the smallest supported window sizes.
- [ ] **On-screen keyboard.** Follow the selected keyboard layout, including Romanian characters. Preserve focus and test typing in native apps.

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
- [ ] **Graphics.** Check page flips, refresh rate selection, input routing and TTY restoration on a single physical output. Record GPU model and driver for AMD, Intel and NVIDIA runs. QEMU VirtIO coverage is documented in [engineering status](STATUS.md).

## Bootable OS acceptance

Earlier builds passed a live UEFI boot and a guided BIOS installation in QEMU. Repeat the [installer tests](../distro/iso/BUILD.md#5-test-the-installer) with the latest desktop.

- [ ] Build and verify the ISO. Boot the live desktop and exercise native apps, Settings, networking and audio.
- [ ] Install to an empty virtual disk in BIOS and UEFI modes. Remove the ISO, boot the installed system and check that user files and preferences survive logout and reboot.
- [ ] Apply Debian updates through APT, reboot and repeat login and application checks. Confirm TTY recovery after a failed graphical session.
- [ ] Test encrypted storage and dual boot on disposable disks before physical installation trials.

## Deferred by request

- **Software Center** for graphical application installation and removal.
- **Update Manager** for graphical system updates.
- **Multi-monitor support**, including arrangement, hotplug and per-monitor preferences.
