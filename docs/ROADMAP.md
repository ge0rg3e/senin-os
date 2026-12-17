# Senin roadmap

This checklist tracks work remaining after the [VM preview at 7ca1834](https://github.com/ge0rg3e/senin-os/commit/7ca1834). See the [preview guide](../distro/vm/README.md) for available features and shortcuts, and [engineering status](STATUS.md) for results from earlier builds.

Keep desktop features in Rust and reuse existing Linux services for hardware access and authorization. For each change, run the relevant [tests](TESTING.md), record the result and update the checklist.

## Desktop feature plan

### Session reliability

- [x] **Native client recovery.** Exercise the twelve-client limit, rapid switching, a stopped Editor and immediate replacement after termination in [QEMU](STATUS.md#session-load-and-recovery).

- [x] **Boot recovery.** Debian 13 generated both GRUB entries and passed grub-script-check. The [launcher test](../tests/recovery.sh) covers temporary safe graphics, early failures, previous-version selection and failure reset.
- [x] **Safe graphics.** The compositor reported CPU/X11 under Xvfb with temporary default preferences and an intact invalid appearance file.
- [x] **Development setup.** Two runs of `senin-dev setup` with simulated tools reused the current checkout. Fresh tool installation and Codex sign-in still need an online test.
- [x] **Brave Origin clipboard.** Verify Editor to Brave, Brave to Editor and Brave to Terminal in [QEMU](STATUS.md#x11-clipboard-and-browser-launch).
- [ ] **Browser integration.** Exercise Firefox ESR on the ISO. Verify browser dock focus and close, file dialogs and multiple windows on both images.
- [ ] Boot the [recovery entries](UPDATES.md#boot-and-startup-recovery) on an installed system and exercise a failed greeter and user session through greetd.

- [x] **X11 startup.** First-frame monitoring, visibility redraws and recovery timeout tested with Debian 13. Three WHPX cold boots of the updated preview reached the desktop without extra input after password submission.
- [ ] **Boot reliability.** Investigate the intermittent early WHPX boot freeze and MSI delivery errors. Repeat on the installation ISO and physical hardware.
- [x] **X11 suspend and resume in QEMU.** Verify manual lock, password rejection, two locked resumes and unsaved Editor text with [standard VGA and s2idle](STATUS.md#repeated-suspend-and-resume).
- [ ] **Hardware suspend and resume.** Check physical display and input recovery, idle locking and application state. Retest restart under WHPX.
- [ ] **Direct session lock.** Implement locking for the DRM/KMS backend. Exercise manual lock, idle timeout, suspend and TTY switching. The current XSecureLock integration covers X11 sessions.

### Desktop and Settings

- [x] **X11 clipboard.** Verify native text export to CLIPBOARD and PRIMARY and import from CLIPBOARD in [QEMU](STATUS.md#x11-clipboard-and-browser-launch).

- [x] **External windows.** Show X11 tasks in the dock and Alt+Tab, minimize, restore and close them, and save pinned launcher IDs. See [QEMU coverage](STATUS.md#external-windows-in-the-dock-and-switcher).
- [x] **Installed applications.** Search and launch visible desktop entries in X11 sessions. Open PDF and HTML documents with the default application from Files. The [QEMU test](STATUS.md#installed-applications-and-document-opening) covered discovery during a running session and PDF dispatch.
- [x] **Tray menus.** The dock renders DBusMenu actions and submenus. The [tray test](../tests/tray.py) passed under Xvfb with Openbox and a private session bus, covering mouse and keyboard navigation, disabled items, live updates, action dispatch and dismissal on disconnect.
- [ ] **Bluetooth.** Add interactive PIN entry and passkey confirmation to the existing BlueZ pairing flow. Handle rejection, cancellation and timeout without leaving a pending prompt.
- [ ] **Region and time.** Add time zone and language selection. The existing per-user preferences control the dock date format and 12/24-hour clock.
- [x] **Single display on X11.** Save confirmed resolution, rate and scale. Restore only an advertised mode with a supported scale. Verified 125% scale across logout and login at 1280 × 800 in QEMU.
- [ ] Exercise monitor replacement and unavailable modes on hardware. Extend mode selection and preview rollback to the direct backend.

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

- [x] **Virtual audio output.** Verify stereo levels, mute, unmute and AAC playback through [QEMU WAV capture](STATUS.md#stereo-playback-and-quick-settings).

- [x] **Wired preview networking.** Verify DHCP, DNS, HTTPS and recovery after virtual cable disconnect in [QEMU](STATUS.md#wired-networking-in-qemu).

Use a disposable VM for account changes and installation tests. Record the image revision, backend and hardware with each result.

- [ ] **Accounts.** The preview has passed sign-in and the Add User prompt was tested through cancellation. In an authorized administrator session, create a standard account, change its password, reset it from another account and verify login. Check that an unauthorized request leaves accounts unchanged.
- [ ] **Speech.** Verify audible playback, repeat and interruption on a real audio output. Check that speech stops on focus loss and stays silent during password entry. Local speech synthesis and the Settings switch have been exercised.
- [ ] **Windows.** Check focus restoration across Alt+Tab, minimized windows, workspace changes and external X11 dialogs. Test clipboard exchange, browser rendering, WebGL and video decoding separately.
- [ ] **Quick Settings.** Verify PipeWire output switching, microphone capture, Wi-Fi connection and reconnection on a system with NetworkManager. The minimal VM covers ALSA controls.
- [ ] **Peripherals.** Test Bluetooth pairing on a physical adapter, printing through a configured CUPS queue and safe eject on a physical USB drive. Confirm that Files updates its Volumes list after mount and unmount.
- [ ] **Laptop controls.** Verify battery reporting, brightness changes, tap-to-click and natural scrolling on physical hardware.
- [ ] **Graphics.** Check page flips, refresh rate selection, input routing and TTY restoration on a single physical output. Record GPU model and driver for AMD, Intel and NVIDIA runs. QEMU VirtIO coverage is documented in [engineering status](STATUS.md).

## Bootable OS acceptance

- [x] **Desktop CLI updates.** Debian 13 QEMU tests passed for signed local release fixtures, corrupt downloads, rollback and reinstallation. See [desktop updates](UPDATES.md).
- [x] **Local development updates.** Debian 13 QEMU tests passed for interrupted input, consecutive local installs, rollback and restoring the base desktop.
- [ ] Verify a published update between two signed release images and start a fresh graphical session.

Earlier builds passed a live UEFI boot and a guided BIOS installation in QEMU. Repeat the [installer tests](../distro/iso/BUILD.md#5-test-the-installer) with the latest desktop.

- [ ] Build and verify the ISO. Boot the live desktop and exercise native apps, Settings, networking and audio.
- [ ] Install to an empty virtual disk in BIOS and UEFI modes. Remove the ISO, boot the installed system and check that user files and preferences survive logout and reboot.
- [ ] Apply Debian updates through APT, reboot and repeat login and application checks. Confirm TTY recovery after a failed graphical session.
- [ ] Test encrypted storage and dual boot on disposable disks before physical installation trials.

## Deferred by request

- **Software Center** for graphical application installation and removal.
- **Update Manager** for graphical system updates.
- **Multi-monitor support**, including arrangement, hotplug and per-monitor preferences.
