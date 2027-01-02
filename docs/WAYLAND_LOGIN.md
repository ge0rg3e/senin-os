# Direct Wayland login

The optional session runs the Senin shell on DRM/KMS. Native clients and Wayland clients share one desktop. The greeter has its own seat lifetime and never starts a Wayland server. The authenticated user gets a new Wayland socket. Steam uses a private rootless Xwayland display. Other X11-only applications still require the previous session.

## Recovery

If login fails, switch to a console with Ctrl+Alt+F3 and sign in. The following command restores the previous login immediately and ends the current graphical session. Save open work first.

```sh
sudo /usr/local/sbin/senin-wayland-rollback --restart
```

Omit `--restart` to restore the previous login on the next boot. If the console is inaccessible, boot GRUB with `systemd.unit=multi-user.target`, sign in, run the rollback command without `--restart`, then reboot. The override uses systemd bind mounts scoped to greetd. The underlying greetd configuration, PAM hook and previous desktop binaries remain in place. If greetd fails repeatedly and reaches its service start limit, the recovery unit disables the override and restarts greetd. A user session that exits back to a functioning greeter may still require manual rollback.

## Build and install

Run from the repository root on an installed SeninOS system. This uses a separate directory from the standard updater. Repeat the build and install for future Wayland changes.

```sh
sudo apt-get install build-essential fonts-dejavu-core pkg-config libpipewire-0.3-dev libxcb-cursor-dev libclang-dev libseat-dev libinput-dev libgbm-dev libxkbcommon-dev libudev-dev git zenity
cargo build --locked --release --workspace --features senin-compositor/gbm-backend
distro/common/steam/build target/release
distro/common/screencast/build target/release/senin-screencast
sudo ./distro/vm/senin-install-wayland
```

Reboot to start the new login. For a software rendering test, append `senin.safe=1` to the kernel command line in GRUB for one boot. From Terminal check the session and renderer with

```sh
loginctl show-session "$XDG_SESSION_ID" -p Type -p Active -p LockedHint
cat "${SENIN_DISPLAY%.sock}.renderer"
```

## Steam

The ISO, VM and direct session installer enable i386 and install the graphics, audio and runtime libraries. Install Steam separately through APT using Debian’s `steam-installer` or Valve’s `steam-launcher`. Launch from the menu, a Steam link or the `steam` command. The wrapper starts a private Xwayland server with [xwayland-satellite](https://github.com/Supreeeme/xwayland-satellite/tree/v0.8.3) only when needed. The Senin patch supports 100% scale without the viewporter protocol and lets floating X11 windows request their own initial sizes.

On NVIDIA, the wrapper disables GPU rendering in Steam’s embedded browser to reduce flicker. Games keep their normal graphics drivers. To test the accelerated interface, exit Steam and run `SENIN_STEAM_CEF_GPU=1 steam`.

The Wayland launcher waits for the private X window manager and checks the authenticated connection before starting Steam. If startup fails, it retries the bridge once. It never repeats the game command.

Run `bash tests/steam.sh` to check launcher selection, arguments and desktop actions. On an installed system, open the library and Friends, check their separate windows, then exit Steam and verify that the private X server exits.

### Euro Truck Simulator 2 menu cursor

The VM and ISO ship the same Steam wrapper. On X11 and Wayland, a plain ETS2 desktop shortcut or `steam -applaunch 227300` adds `-sysmouse` to work around a frozen menu pointer. To compare with the original input path, run `SENIN_ETS2_SYSMOUSE=0 steam -applaunch 227300`.

Steam's Library Play button bypasses the wrapper. For that path, add `-sysmouse` to the game's Launch Options, after `%command%` if present. The images leave Steam profiles, Proton selection and controller bindings to the user.

### Black horizontal bands in Euro Truck Simulator 2

If the native Linux game shows repeated strips of the image but its own screenshot looks correct, try Mesa Zink for this game. Zink runs the game's OpenGL rendering through Vulkan. This cleared the bands at 1920×1080 on a GeForce GTX 1050 Ti with NVIDIA 550.163.01 and Mesa 25.0.7. The Steam overlay stayed enabled.

Close the game. In Steam, open **Library → Euro Truck Simulator 2 → Properties → General → Launch Options**. Save any existing options before testing this line.

```sh
__GLX_VENDOR_LIBRARY_NAME=mesa MESA_LOADER_DRIVER_OVERRIDE=zink GALLIUM_DRIVER=zink %command%
```

Relaunch the game and check the menu and a drive. To confirm GPU acceleration, look for `[gl] driver: zink Vulkan` followed by your GPU name in `~/.local/share/Euro Truck Simulator 2/game.log.txt`. To revert, restore the previous launch options and restart the game. Keep these variables local to the game.

### ETS2 crashes or low frame rates

Zink can clear the bands while still crashing during a drive. On the GTX 1050 Ti configuration above, three crashes with Zink stopped at the same instruction in Mesa Gallium. Two earlier crashes stopped in NVIDIA's OpenGL library. These locations alone cannot identify the cause.

Save a copy of `game.log.txt` and the matching `.dmp` before relaunching. For a comparison that avoids both native OpenGL paths, remove the Zink launch options and select Proton Experimental under the game's **Properties → Compatibility** in Steam. Back up local profiles first and use a temporary profile if the usual one is missing. Compare the same route at 1920×1080 with scaling set to 100%. To restore the native build, clear the compatibility override and restore the saved launch options.

## Sign-in appearance

The selected account’s wallpaper and lock-screen clock style are visible **before authentication**. Choose **Both** or **Lock screen** to show the large clock here. **Desktop** and **Off** hide it. The sign-in clock reserves space for the password field. Motion settings apply to the desktop.

The session hook provisions two files per UID under `/var/lib/senin-wayland`. The user session writes decoded RGB pixels and clock settings. The greeter can read these files without access to home directories. Switching accounts replaces the previous image. A missing or invalid snapshot falls back to system artwork. To replace a personal image, choose **Fuji** under **Settings → Appearance → Wallpapers**.

## Display settings

Settings lists the active connector's supported progressive resolutions and refresh rates at 100% scale. Select Keep within 15 seconds to save a change. Revert or let the timer expire to restore the previous mode. The next login restores the saved mode if the monitor still offers it. Booting with `senin.safe=1` skips the saved mode and uses software rendering.

The pointer uses the installed cursor theme at a nominal size of 24. Set `XCURSOR_THEME` and `XCURSOR_SIZE` in the session environment before the compositor starts to override these defaults.

## Input after locking or switching consoles

Before entering the isolated lock prompt or handing the seat to another VT, Senin releases held Wayland keys and mouse navigation buttons. This covers keys already delivered to the client and presses still queued in the current input batch.

Run the headless regression test with

```sh
cargo test --locked -p senin-compositor --features gbm-backend seat_pause_releases_modifiers_and_navigation_grabs
```

The test repeats the handoff with Ctrl and the back button held and Alt queued. It checks Smithay’s pressed keys, modifier state, pointer grab and last input serial. It does not switch a hardware VT.

For a direct session check on a test system, focus a text field in a Wayland app. Switch to tty3 with Ctrl+Alt+F3 and release the keys there. Return to the graphical VT, unlock, and type a few letters. Verify that typing inserts text, clicking another window changes focus and the browser back button still works. Repeat after locking with Super+L and after suspend. Check that the lock prompt covers the desktop until authentication succeeds.

## Diagnosing pauses

The direct Wayland desktop writes a small per-session log under the runtime directory. Inspect it before signing out.

```sh
tail -40 "${SENIN_DISPLAY%.sock}.stalls"
```

- A slow loop reports its longest stage, elapsed microseconds, CPU time and major faults. The intentional poll sleep is excluded.
- `frame-wait` samples the kernel wait channel during a long loop. A value of zero is inconclusive.
- `kms-busy` records repeated driver refusals before submission. `kms-recovered` marks a successful retry. The compositor holds one pending frame and continues processing input between retries for up to two seconds.
- `kms-delay` measures submission to event processing when a display flip takes at least 50 ms. Where the kernel provides a usable timestamp, `present_us` estimates time until the display event and `delivery_us` measures the remaining time until the compositor handled it.
- `login-display` records whether the desktop reused the active mode with a page flip or performed a modeset. A missing previous mode means the output was inactive when the new session opened it.

See the [controlled load tests](benchmarks/wayland-pressure.md) for a separate offscreen check.

## Quiet USB headset

The VM and ISO install a WirePlumber startup hook for USB ID `1532:0557`. It waits up to two seconds for the BlackShark playback and capture devices to become free before the initial probe. If the stereo sink reports zero routes after startup, the hook waits up to five seconds for both devices to be idle. It then asks WirePlumber to release and reacquire just that card once. The hook leaves saved levels and mute settings to WirePlumber.

Run `bash tests/blackshark-route.sh` for the simulated startup cases. Inspect the current boot with `journalctl --user -b -u wireplumber.service | grep BlackShark`. A healthy route needs no retry and produces no recovery message. If the headset stays busy or another process owns the reservation, automatic recovery stops.

If a Razer BlackShark V2 X USB stays quiet at maximum volume, check whether WirePlumber discovered its speaker route. With the headset selected as the default output, run the following commands.

```sh
wpctl inspect @DEFAULT_AUDIO_SINK@ | grep -E 'node.name|device.routes'
wpctl get-volume @DEFAULT_AUDIO_SINK@
cat /proc/asound/cards
```

Find the headset's card ID in brackets. For a card named `USB`, run `amixer -c USB sget Speaker`. Compare its dB reading before and after lowering the desktop volume. ALSA and the desktop use different percentage scales.

If `device.routes` is zero and the dB reading stays fixed, pause playback and take off the headset. A new probe can restore a much louder saved level. Restarting WirePlumber briefly interrupts audio for all apps in your session.

```sh
systemctl --user restart wireplumber
wpctl status
```

Confirm the headset is still the default output before running `wpctl set-volume @DEFAULT_AUDIO_SINK@ 25%`. Check the route count and mixer again. Resume playback at low volume and raise it gradually.

## Open links in an existing browser

Install both the compositor and `senin-wayland-session`, then sign out and back in. Senin accepts one-use Wayland activation tokens from the focused client after recent input. For launchers that omit the token, the authenticated desktop also listens for GIO launch notifications. It matches the desktop file to an existing window after recent input. The listener checks the URI count without reading the links.

1. Open a single Brave window as your default browser. Cover it with Senin Terminal.
2. Run `printf '%s\n' https://example.org/` and click the printed link. Check that Brave comes forward with the new tab selected. Press Ctrl+L and type a few letters to verify keyboard focus. Press Escape.
3. Minimize Brave and run `xdg-open https://example.org/` in Terminal. Verify that the existing window restores and receives focus.
4. Repeat with a link in Discord. If Discord asks for confirmation, check focus after accepting.

Run the protocol and launcher tests separately. The second test starts a private session bus and uses a temporary URL handler. It requires `dbus-run-session`, `gdbus`, `gio` and `xdg-open`.

```sh
cargo test --locked -p senin-compositor --features gbm-backend existing_toplevel_requires_a_recent_one_use_activation
cargo test --locked -p senin-compositor --features gbm-backend link_launch_notification -- --ignored
```

## Drag files into Wayland apps

Drag a file from the desktop or Senin Files onto a drop area in an app such as Brave. Press Escape before releasing the mouse to cancel. The compositor offers a copy and keeps the original file in place. It sends file paths only after release. The receiving app decides what to do with the files.

The test in `tests/wayland_desktop.py` uses a local page in Brave to check cancellation, filenames, file contents and preservation of the original. In the other direction, drag local files from a Wayland app into a Senin Files folder. These drops always copy. The file picker and Trash do not accept external drops. Set `SENIN_TEST_GTK=1` when running the desktop test to check this direction with GTK 3, including Escape cancellation.

## Terminal image paste

Use Ctrl+V in Codex to attach a copied image. Ctrl+Shift+V requests plain text from Senin Terminal. Programs running inside the terminal have no Wayland surface of their own. The compositor exposes the ext and wlr data control protocols to same-user foreground jobs in Senin Terminal when they connect. These protocols allow reading and replacing the clipboard for the lifetime of the connection, even after focus changes.

To include the optional image paste check, run `SENIN_TEST_CODEX="$(command -v codex)" python3 tests/wayland_desktop.py` with a configured CLI and release builds of the compositor and terminal. The test pastes a generated PNG into an empty prompt and closes it without submitting.

## Verification on December 29, 2026

Brave uses a Wayland subsurface for its fullscreen notice. Without a frame callback on that surface, a video left fullscreen after about 1.5 seconds. Senin samples direct child overlays with their parent and sends frame callbacks before painting. Clients can prepare their next frame while the GPU draws the current one. DMA-BUF release still waits for the completion fence. The nested test holds F11 and video fullscreen for eight seconds each. A separate accelerated test on the GTX 1050 Ti kept a local canvas video fullscreen for 12 seconds using DMA-BUF.

The Brave copy test starts Ctrl during a mouse selection and releases the mouse before pressing C. A pointer grab by the focused client must still deliver modifier keys. The test checks the actual copied text using a separate native client.

In a disposable QEMU guest, `tests/direct_modes.rs` switched from 1280×800 at 75 Hz to 1280×768 at 60 Hz through the Settings protocol. Manual revert and idle timeout both restored the original mode. Keep persisted the selected mode across login. This test changes the saved resolution, so run it only in a disposable guest.

The GTX 1050 Ti passed the offscreen GBM resize test, including a rejected change and repeated resizes with the same EGL context. This test does not switch the physical monitor. The nested Brave test in `tests/wayland_desktop.py` checks both wheel directions using browser wheel events.

A disposable Debian 13 QEMU/KVM snapshot with software KMS completed two logins through greetd. The session unlocked the login keyring, launched Files, exposed the Wayland seat and output, and removed the previous sockets on logout. Super+L, loginctl lock-session, wrong and correct credentials, switching to tty3 and returning, and suspend followed by QMP wake all exercised the isolated lock prompt. The VM included the Debian PAM helper, logind, polkit and gnome-keyring. A missing compositor triggered rollback to the Xorg greeter and a successful X11 login.

The GTX 1050 Ti passed the offscreen GBM capture test. Physical NVIDIA boot, VT return and suspend with imported buffers still require verification. The direct backend currently selects one output. XWayland, gaming compatibility and PipeWire screen sharing remain outside this session's verified coverage.

## Screen sharing

In an authenticated direct Wayland session, select a screen or window in the
Senin prompt and confirm sharing. Brave may request separate grants for
the preview and the actual stream. Cancel any unexpected prompt. No grant is
remembered. A red indicator shows the stop shortcut **Super+Shift+6**. Locking
the desktop, switching virtual consoles or changing resolution ends the session.

The portal supports one screen or window stream at a time, with a hidden or
embedded cursor, at up to 30 fps. Window capture renders the selected client
and its subsurfaces separately, excluding other windows and notifications.
Resizing keeps the initial stream dimensions. Closing the window ends sharing.
The portal does not provide system audio or remote input.
Capture reads back GPU pixels on changed frames while a consumer is connected.
The producer reuses the last frame for static content. Applications with
unrestricted access to the user's PipeWire server may also see an active node.

For a local check, install python3-gi, gstreamer1.0-tools and gstreamer1.0-pipewire
and run `python3 tests/wayland_screencast.py`. Cancel the first prompt and
approve the second. Add `--window` to test an open application instead.
The test discards the video locally and closes the session.

### OBS Studio

Senin Software installs Debian's `obs-plugins` with `obs-studio`. For an
existing installation missing the PipeWire source, install `obs-plugins` and
reopen OBS. Under **Sources**, choose **+**, then **Screen Capture (PipeWire)**.
Use **Open Selector** to choose **Entire screen** or a specific window,
including a game window. This uses the same source for both capture modes.

## Launcher and activation checks

On 31 December 2026 the private session test injected stale X11, toolkit and socket settings into the compositor. Clients in two isolated sessions received distinct live Wayland and native sockets. The launcher, GIO desktop actions, Files document handlers, Terminal links and PTYs share the same list of inherited display settings to remove. Browser commands select the Wayland backend in the direct session.

In a disposable Debian 13 SeninOS guest, the activation test seeded a stale display and descriptor in the user manager. It bound a real Wayland listener, published the session through D-Bus, inspected a newly launched systemd user service and checked cleanup with the user manager still running. A separate direct login test found no Wayland socket at the greeter. Two authenticated logins used different sockets. Sending SIGTERM to the first user compositor restored the greeter, removed the socket and cleared the activation settings while the serial login remained open. The guest used CPU/DRM/KMS with no Xorg, Openbox or Xwayland process in the direct session.

Run the private session test from the repository root with a release GBM build.

```sh
python3 tests/wayland_session.py target/release/senin-compositor
```

Run the following test **only in a disposable VM** with a user D-Bus session and systemd user manager. It changes the activation environment. The compiled test binary can also be copied into the guest and invoked with the same environment and test filter.

```sh
SENIN_DISPOSABLE_VM=1 XDG_CURRENT_DESKTOP=Senin:GNOME \
    cargo test --locked -p senin-compositor --features gbm-backend -- \
    --ignored activation_follows_listener_lifetime_in_disposable_vm
```

A clean VM image built before the dependency change lacked `libseat.so.1`. Its first direct boot failed and disabled the override. On a second unmodified snapshot, the updated installer pulled in `libseat1` before enabling the override. Reboot, direct login, user service activation and software KMS passed without a manual package install. The updated ISO and VM package lists still need fresh image builds.

For the offline rollback check, QEMU disconnected the virtual network adapter. From the serial console, the test ended the direct user session and ran `sudo /usr/local/sbin/senin-wayland-rollback --restart`. The previous greeter returned, the Wayland override was disabled and no Wayland socket remained. A password login launched the previous desktop and created its native socket with the adapter still reporting no carrier.

## Wayland presentation timing

Wayland clients can use `wp_presentation` to learn when a surface update reached the display. The compositor sends the regular frame callback as soon as it samples the buffer, so the client can start drawing again. On a direct display it reports presentation after the KMS page flip completes. It uses the monotonic flip timestamp when available. Headless previews use the time when painting finishes. An update replaced before sampling receives a discard event.

Run `cargo test --locked -p senin-compositor --features gbm-backend mixed_scene_without_x11` to check the event order. The client commits two buffers before the first sample, waits for the frame callback, then submits another update while the compositor delays painting. Only the sampled buffer should receive a presentation timestamp.

For a Vulkan smoke test, use a native Wayland client with `VK_KHR_present_id` and recreate the swapchain several times while drawing. Repeat with `VK_KHR_present_wait`. Check that the client continues presenting after each recreation. Test Xwayland separately because its presentation path differs.

## Scroll input

The direct session forwards fractional touchpad distances, separate horizontal and vertical stops, continuous device motion and high-resolution wheel values. Native Senin apps still receive whole vertical lines. On 31 December 2026 the headless mixed-client test checked the wire events from seat versions 7 and 9, including one axis stopping while the other continued. It also checked that smooth events carried no wheel detents. Physical touchpad feel remains unverified.

```sh
cargo test --locked -p senin-compositor --features gbm-backend mixed_scene_without_x11
```

## Taskbar and tray

Click the active taskbar button to minimize the window. Click again to restore it. When one button represents several windows, Senin uses the most recently focused window. Launching a running desktop entry from Start raises it. Picking a thumbnail selects that specific window.

Tray icons still receive their StatusNotifierItem and DBusMenu requests. For an ordinary primary activation or a top-level Open, Show or Restore command, Senin also raises the existing window when it can match the indicator's ID or title to an app ID or installed entry. A command such as **Open Discord** names the app explicitly. Submenus, disabled commands and unrelated actions such as **Check For Updates** do not trigger this extra focus change. The app handles opening a new window if none exists.

## When an app stops unexpectedly

Look in Notification Center for the app name and the reason Linux reported. Quiet mode suppresses the banner and sound. A message such as **Invalid memory access (SIGSEGV)** identifies the failure, but finding the bug may still require an application log. **Forced termination (SIGKILL)** does not indicate who stopped the process. A numeric exit code comes from the program itself.

Senin monitors its directly launched apps and children returned by the desktop entry launcher. An app activated over D-Bus, an already running instance or a game started by Steam may run in a different process whose exit status is unavailable. Closing a window or disconnecting from Wayland alone does not establish a crash. Check the current direct session's process outcomes and protocol errors before signing out.

```sh
grep -E 'event=(app-exit|browser-exit|wayland-protocol-error)' "${SENIN_DISPLAY%.sock}.stalls" | tail -20
```
