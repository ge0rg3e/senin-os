# Validation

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

On a test Wi-Fi adapter managed by NetworkManager, try the radio toggle and Refresh devices. Select a personal Wi-Fi network and enter the password, or leave it blank to try a saved connection. Escape should discard the password. Verify a failed connection leaves the panel usable. Check the connected network name after joining. Enterprise sign-in and hidden networks are outside this panel's scope.

## Locking and power management

In an installed X11 session, press **Super+L** or select **Lock screen** in Quick Settings. Check that the lock covers native and external applications. Compare the lock screen with login for the signed-in account, allowing for the clock and account selection. Verify the field accepts typing immediately and masks each character. Press Escape to clear it. Submit a wrong password with the arrow, check the error and retry with Enter. Lock again and unlock with the arrow. Verify the same windows remain open. Click either timer in Quick Settings to cycle through the durations and Never. Verify both timers survive a logout. Test idle lock and sleep separately on a disposable disk. Check for the lock screen after waking. On a laptop, verify the battery percentage, charging state and brightness controls against the physical device.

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

The desktop tests share a temporary scaled copy of the bundled wallpaper. The Media test opens the original wallpaper JPEG from Files, checks its pixels in Media, then closes it and opens the MP4 from the same directory.

The file actions test uses a temporary home directory and Trash. It opens both context menus, creates a file and folder, transfers a file using the shared file clipboard, renames with F2, trashes and restores a file, drags it onto another folder, and checks the working directory of the terminal launched from Files.

The text clipboard test copies multiline UTF-8 through the native protocol, verifies that a background window cannot overwrite it, and pastes it after the source window closes.

The desktop selection test checks the visible rectangle and translucent fill during a pointer drag, verifies that the rectangle disappears on release, and moves both selected items into Files with Cut and Paste.

The desktop naming and drag test confirms that the icon follows the pointer while held and snaps to an invisible grid on release, including a drop at the far right edge. It checks that labels render directly over the wallpaper, rename text is centered, and successful file operations show no toast. It creates a folder on the desktop, restores a changed icon position after restarting the shell, and drops a file into an open Files window.

The taskbar test uses an app entry with a custom action, selects it with the keyboard, and checks that its quoted argument arrives intact. It verifies unpinning, pinning, closing and reordering applications through the actual shell UI, including order after a session restart.

The Start power test opens the menu from the taskbar, clicks the power button, and confirms logout with Enter.

The Editor test clicks the toolbar's Open and Save buttons and closes the window from the top-right control. The X11 drag check pauses Senin while an external window moves and checks that the pixels underneath remain visible without waiting for the next desktop frame. It then moves the external window over the dock, raises the dock above it, and selects Terminal to bring the native desktop forward.

The Terminal test verifies dock retraction when a window moves into its space, edge reveal while Terminal is maximized, and retraction when the pointer leaves. For the VM login check, boot with `quiet splash`, verify the boot logo, reject an incorrect password, and sign in with the preview account. The transition should show the desktop below the moving sign-in surface. Log out to verify that greetd restores the greeter.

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
target/release/senin-compositor --drm --desktop wallpaper.jpg
```

The compositor should report `CPU/DRM/KMS` in the session's `.renderer` file. Open Terminal from the taskbar and type a command. Switch to a different VT with **Ctrl+Alt+F2** and return to the original VT to verify the desktop and window contents recover. Use **Start → Power → Log out** to verify the original text VT returns.
