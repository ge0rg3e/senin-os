# Validation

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
