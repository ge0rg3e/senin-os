# Validation

## QEMU boot

Boot a fresh [Linux preview](../distro/vm/README.md#linux-preview) with `quiet splash`. Check that the logo, progress bar and short status text remain visible until the first login frame. Check for an exposed console, black frames or a resize during handoff.

Shut down the guest and repeat without `quiet splash` in the kernel arguments. Check for kernel and systemd messages before login.

## External application startup in the preview

Use disposable snapshots of the same powered-off disk and profile. Compare the first launch after login against a repeat boot, keeping the graphics adapter and CPU count fixed. A VM reboot preserves the host disk cache. Record the guest uptime before launch and when `xdotool search --onlyvisible --class Brave` first returns a window. For Discord record the splash and the main window separately. Keep the network conditions and the interval from login to launch consistent.

For a control run, create `~/.config/senin/no-preload` before signing in. Check the difference in sectors read in `/proc/diskstats` for `vda` across each launch. In the default run verify the file chooser works, the portal starts before launching Brave and `journalctl -b` shows no activation timeout for `org.bluez`.

## Login keyring

Run `bash tests/keyring.sh` for packaging, PAM hooks and desktop startup
checks. With `gnome-keyring`, `libsecret-tools` and `dbus-daemon` installed,
run `bash tests/keyring.sh --session` to store a disposable secret and read
it from a fresh private bus and daemon. The test emulates PAM's login input
in a temporary home. It leaves the signed-in user's keyring untouched.

In an installed VM, log in through greetd with a disposable account.
Check that a Secret Service client can store an item without a second
password prompt and retrieve it after signing out and back in.

## Native desktop visual comparison

Capture the guest output at 1600 by 900 with 100% scaling in the dark theme. Use QEMU monitor screendump and convert the PPM to PNG without resizing. Match the window positions in the reference scene. Name the four captures `studioMENU.png`, `studioCAL.png`, `studioFILES.png` and `studioAPPS.png`. Use Start, the date panel with two notifications, Files with Settings, and Terminal with Editor and Media respectively.

Run `python3 tests/ui_compare.py REFERENCES CAPTURES --diff DIFFS` on a host with Pillow. Supply the original reference directory with `06 Senin.png`, `07 Senin.png`, `08 Start.png` and `08a Calendar.png`. The report counts exact RGB matches and mean absolute error per channel. It includes dynamic content such as the date, notification times and paths. Use `--exact` for a nonzero exit code on any changed pixel in the measured regions.

## Session load and client recovery

Use an otherwise empty disposable X11 session with the release apps installed, xdotool and the native compositor socket exported as SENIN_DISPLAY. Export SENIN_TEST_SERVER_PID with the compositor PID. Run `python3 -u tests/session_load.py` from the external test harness. A native Terminal running the test would itself take one of the twelve slots.

The test opens three Files, four Editor and three Terminal processes plus two protocol probes. It sends a burst of Tab keys while holding Alt and checks that Escape preserves keyboard focus. It stops one test Editor, switches focus, kills that process and immediately requests a replacement window. Check for SESSION_LOAD_PASS and compare the baseline, loaded and closed memory samples. Summed process RSS counts shared pages more than once.

## Repeated X11 suspend

In a disposable standard VGA preview, record the initial value of `cat /sys/power/suspend_stats/success` in Terminal. Type a unique line in Editor and leave it unsaved. Lock with Super+L, verify rejection of a wrong password, then unlock. Open Start, select Suspend and confirm. Wait for the screen to go black, press Shift and verify that the password prompt appears before the document becomes accessible. Unlock and append a marker. Repeat the suspend cycle, check both the line and marker and append a second marker. Verify the kernel success counter increased by two.

## Stereo playback in QEMU

Use a disposable preview with the standard Intel HDA output. Add `-audiodev wav,id=senin-audio,path=out.wav -device intel-hda -device hda-duplex,audiodev=senin-audio` to the QEMU command. Run `bash tests/audio.sh` inside the logged-in Senin session with DISPLAY and SENIN_DISPLAY exported. Use the default Super+A shortcut and leave the keyboard alone. The probe changes Master volume and mute, plays four test tones and starts Media with a generated MP4.

After AUDIO_DONE, shut down the guest and run `python3 tests/audio.py out.wav` on the host. Both channels should show the volume reduction, silence during the 880 Hz probe, recovery of the previous level and the 1320 Hz AAC signal.

## System sound effects

The original WAV assets are in `distro/common/sounds` and are installed with the active desktop version. In an audio-enabled disposable preview, check the welcome sound after the first desktop frame, a notification sound for a normal notification, warning/error sounds for critical or categorized notifications, and the screenshot sound only after a screenshot is saved. Attach and remove an input device and USB storage to check the matching device sounds. Quiet mode should suppress notification sounds. Confirm shutdown or restart sound last, since those actions end the guest session.

## Media audio playback

Open an MP3, WAV, FLAC, OGG/OGA, AAC/M4A, or Opus file in Senin Media. Check the audio title, play/pause, elapsed time and seeking, restart after the track ends, and MPRIS play/pause controls. Also open a video with an audio stream and confirm its video and audio continue to play together.

## Wired networking in the preview

Run `python3 tests/network.py dist/latest` with QEMU on PATH. Use `--qemu` for the executable and `--firmware` for a separate QEMU firmware directory. The test boots a temporary snapshot of the base image into a systemd test target and starts networkd and resolved. It needs internet access and Python 3 in the guest.

The test checks the DHCP default route, flushes the DNS cache, resolves example.com and downloads its HTTPS page into /run. QEMU then disconnects the virtual NIC. The test waits for the route to disappear, reconnects the NIC and repeats the checks without restarting either service. An unreachable example.com can also cause a failure.

## Native window snapping

Resize Terminal along its right edge and watch for blank strips while the application redraws. Drag it by the title bar and check that the shadow fades after release. Snap it, then drag it away and verify it returns to the resized width. Press Super+Up and quickly press Super+Down during the transition. Verify that the window reverses smoothly and lands at the original bounds. Enable Reduced Motion in Appearance and repeat to check that transitions are immediate.

Tile Terminal left with Super+Left and drag Files to the right edge. Check that the preview disappears on release and the windows meet without covering the dock. Press Super+Ctrl+Up or Down to select a quarter. Test corner drops, dragging away from a tile, and pressing Escape during a move. Drag to the top center and check that Super+Down returns to the previous floating size and position. Verify that F11 twice returns to the same tile. Test minimizing and reopening from the dock. Repeat after changing display scale. The dock should remain visible for tiles when no other window obstructs it.

## Keyboard and mouse

In an X11 session, open Keyboard & Mouse in Settings. Change the layout and type into search or Terminal. Check the Romanian standard layout with the left bracket key and the programmers layout with right Alt+A. Hold a letter with Key Repeat off and on. Verify that changing the layout still allows locking and unlocking the session. Log out and back in to check that the user preferences return.

Test pointer speed with a relative mouse. Check natural scrolling in a long document and tap-to-click with a touchpad. Disconnect and reconnect a device to check capability detection and preference restoration. Check that the touchpad row is absent without a compatible device. Nested previews must leave host input devices unchanged.

## Display modes

Open Settings and select Displays in a single-output X11 session. Controls appear only when the output reports alternatives. Verify a larger and a smaller resolution, including 1024 x 768 or below. Check that the desktop, dock and window controls fit the new output. Confirm that Revert and Escape restore the original mode. Close Settings during a preview and wait 15 seconds to verify automatic rollback. Choose Keep and wait another 15 seconds to verify the session retains the new mode.

On hardware offering several rates at the same resolution, change the refresh rate and check the monitor's reported frequency. Preview 125% scale and check that the physical mode stays unchanged, text grows and pointer clicks align. Test Keep and Revert and check that shrinking the resolution preserves a usable desktop. Seed an old frame_limit=30 preference and check that the next save drops it. In a nested session check that host display modes cannot be changed.

## Start session controls

In a disposable logged-in VM, compare the Start footer with the actions allowed by logind for the signed-in user. Only actions that return `yes` at session startup should appear alongside Log out. Use Tab to focus Log out and Left or Right to cycle. Activate once, then press Escape and reopen Start to check cancellation. Confirm each supported action separately with Enter or a second click. In an installed X11 session, verify the lock on suspend and resume. The live ISO and direct backend lack an authenticated locker. Verify that failed requests leave the session running and show a notice.

In a nested preview without `--session`, only Log out should appear. The nested power test exits the preview without issuing a machine power request.

## Quick Settings

The nested test opens the read-only preview from the taskbar and with **Super+A**. Escape and a click outside the panel should dismiss it without changing host devices.

In a logged-in Linux session, use Tab or Up and Down to move focus and Enter to activate a control. Drag the slider or click the track. Left, Right and the mouse wheel adjust volume in five percent steps. Verify that consecutive changes settle at the requested level and the connection label stays visible. Check the separate speaker and microphone mute buttons against the actual audio devices. With two PipeWire outputs, select one and start a new audio stream. Repeat the volume check on an ALSA-only system with a Master mixer.

On a test Wi-Fi adapter managed by NetworkManager, try the radio toggle and reopen the panel to refresh devices. Select a personal Wi-Fi network and enter the password, or leave it blank to try a saved connection. Escape should discard the password. Verify a failed connection leaves the panel usable. Check the connected network name after joining. Enterprise sign-in and hidden networks are outside this panel's scope.

## Locking and power management

In an installed X11 session, press **Super+L**. Check that the lock covers native and external applications. Compare the lock screen with login for the signed-in account, allowing for the clock and account selection. Verify the field accepts typing immediately and masks each character. Press Escape to clear it. Submit a wrong password with the arrow, check the error and retry with Enter. Lock again and unlock with the arrow. Verify the same windows remain open. Check the eye toggles on two successive clicks and holding F2 gives a temporary preview. In **Settings → General**, select separate lock and suspend intervals, including Never. Verify both timers survive a logout. Test idle lock and sleep separately on a disposable disk. Check for the lock screen after waking. On a laptop, verify the battery percentage, charging state and brightness controls against the physical device.

## Workspace checks

Run in the Senin workspace on Linux.

```sh
cargo fmt --all -- --check
cargo check --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --locked
sh tests/nested.sh
```

On Debian the smoke test uses Xvfb, xauth, Openbox, xdotool, x11-utils, x11-apps, Python 3, FFmpeg and the DejaVu fonts. The harness creates a private X display, starts Senin as the session user, and verifies native client messages and host pixels, including window positions during an active drag. It checks folder creation in Files, PTY input and resizing in Terminal, opening and saving text in Editor, and persistence of Appearance changes. It generates a PNG and an H.264 MP4 to exercise pixels, playback, pause and seeking in Media.

In an installed Senin session, try **Settings → Appearance → Wallpaper → Choose a picture**. Cancel once, open a corrupt PNG, then choose a valid PNG in Downloads. The first two operations must leave the background unchanged. Remove the original test picture, restart the desktop, check that the wallpaper persists, then select Senin to reset.

For the desktop portal, open a local HTML page in Brave containing `<input type="file">` and `<input type="file" multiple>`. Check that Files opens above Brave, Escape restores browser focus, and a filename containing spaces and a # reaches the page intact. Select two files in the second input and verify the count. Use Ctrl+S twice with the same filename and cancel at the Replace prompt. Check that the first saved copy remains intact.

The desktop tests share a temporary scaled copy of the bundled wallpaper. The Media test opens the original wallpaper JPEG from Files, checks its pixels in Media, then closes it and opens the MP4 from the same directory.

The file actions test uses a temporary home directory and Trash. It opens both context menus, creates a file and folder, transfers a file using the shared file clipboard, renames with F2, trashes and restores a file, drags it onto another folder, and checks the working directory of the terminal launched from Files.

The text clipboard test copies multiline UTF-8 through the native protocol, verifies that a background window cannot overwrite it, and pastes it after the source window closes.

Run `python3 tests/browser_clipboard.py` separately in a disposable 1600 × 900 Senin X11 session with the release apps installed, Brave Origin, xdotool and both DISPLAY and SENIN_DISPLAY exported. The test drives the keyboard and mouse, replaces clipboard text and selects the free Linux option in a temporary browser profile. It expects the 540 × 600 first-run window at 100% scale. Leave the session untouched until all three clipboard checks finish.

The desktop selection test checks the visible rectangle and translucent fill during a pointer drag, verifies that the rectangle disappears on release, and moves both selected items into Files with Cut and Paste.

The desktop naming and drag test confirms that the icon follows the pointer while held and snaps to an invisible grid on release, including a drop at the far right edge. It checks that labels render directly over the wallpaper, rename text is centered, and successful file operations show no toast. It creates a folder on the desktop, restores a changed icon position after restarting the shell, and drops a file into an open Files window.

The taskbar test uses an app entry with a custom action, selects it with the keyboard, and checks that its quoted argument arrives intact. It verifies unpinning, pinning, closing and reordering applications through the actual shell UI, including order after a session restart.

The X11 desktop tests overlap a native client with an external window. Opening Start or a taskbar or desktop context menu must keep the external window active and visible. Escape and outside clicks dismiss the menu. Choosing the native window raises it. The taskbar test moves an external window across native icons, minimizes and restores it from the new position, and verifies that pinning preserves the order after restart. It also drags the pinned launcher after closing the window.

The Start power test opens the menu from the taskbar, clicks the power button, and confirms logout with Enter.

On the X11 preview, launch and close Settings and Brave separately. Check that the entire window scales with its title and text, and that no desktop frame interrupts the closing animation. Switch focus during the effect, move a window, and verify there is no stale copy. Cancel an unsaved Editor close and verify the window stays open. Repeat with Reduced Motion enabled to check immediate presentation. Compare the taskbar with and without a connected network interface. The offline globe should change to a monitor for Ethernet or radio waves for Wi-Fi. Click the volume and clock areas separately.

In the VM, overlap Brave and Settings, leaving part of each visible. Alternate clicks between their exposed areas. An uncovered patch of the browser page should stay visible throughout each focus change. Open Start over the page and check the page remains visible at its rounded corners. Check that the external title bar has a horizontal line, square and cross. Maximize and restore using the middle button, then minimize and reopen from the taskbar. Check that maximized windows have square corners and restored ones have a single curved edge.

The Editor test clicks the toolbar's Open and Save buttons and closes the window from the top-right control. The X11 drag check pauses Senin while an external window moves and checks that the pixels underneath remain visible without waiting for the next desktop frame. It then moves the external window over the dock, raises the dock above it, and selects Terminal to bring the native desktop forward.

For the VM login check, boot with `quiet splash`, verify the boot logo, reject an incorrect password, and sign in with the preview account. Record sign-in on both VGA and VirtIO GL. Check that the input clears and the sign-in surface stays visible until it slides up over the desktop, without any blank frames. Check Reduced Motion separately for a short fade. Verify that the Xorg PID stays the same through sign-in and changes after logout. Check that the new greeter accepts input.

In windowed QEMU, drag Terminal and an external window beyond the top and left edges of the guest. The pointer should stay at the nearest edge and the window should never jump to the opposite side. Move an external window quickly and check for a duplicate at its previous position. Open and dismiss Start, the calendar and Sound & network above a solid browser page. Only the panel and the page should be visible during each transition. In All apps, scroll one tick and check that the first row changes. Launch an external application and check that the three dots under its icon disappear when its window opens.

Drag Terminal rapidly across a Brave window, then open Start and Sound & network over the browser. Check a recording frame by frame for black rectangles. Click an uncovered part of Brave to raise it. Minimize and restore it from the taskbar and verify that the desktop stays visible behind it.

Use Mesa EGL and Xvfb to exercise the OpenGL ES scene and the automatic software fallback. The expected prefix is checked at each server startup.

```sh
SENIN_RENDERER=egl SENIN_EXPECT_RENDERER=EGL/OpenGL sh tests/nested.sh
LIBGL_ALWAYS_SOFTWARE=1 SENIN_RENDERER=auto SENIN_EXPECT_RENDERER=CPU/X11 sh tests/nested.sh
```

Run `cat "${SENIN_DISPLAY%.sock}.renderer"` in Senin Terminal to identify the active renderer. It reports the EGL driver or the CPU fallback for that session.

The host window manager can reserve shortcuts such as Alt+Tab and Alt+F4 during a nested run. The taskbar and title-bar controls are available from the nested window. Physical display, GPU, and keyboard layout coverage require separate runs.

## Direct Linux display

Build on Linux with the development packages for libseat, libinput, libudev and libxkbcommon. On Debian these are `libseat-dev`, `libinput-dev`, `libudev-dev` and `libxkbcommon-dev`. Run from an authenticated local text VT with an active logind or seatd session and a connected KMS display.

```sh
cargo build --workspace --locked --release --features senin-compositor/drm-backend
target/release/senin-compositor --drm --desktop distro/common/background.png
```

The compositor should report `CPU/DRM/KMS` in the session's `.renderer` file. Open Terminal from the taskbar and type a command. Switch to a different VT with **Ctrl+Alt+F2** and return to the original VT to verify the desktop and window contents recover. Use **Start → Power → Log out** to verify the original text VT returns.
