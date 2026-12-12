# Engineering status

## Native window snapping

Launch with `powershell -File .\preview.ps1 -ImageDirectory .\dist\senin-vm-motion`. Keep the senin-vm-unlock base disk in place.

Native windows follow the pointer during moves and resizes. A temporary shadow marks the active window. The compositor scales the last frame while the app redraws. Snapping, maximizing and restoring use interruptible springs. Reduced Motion applies the final bounds immediately.

In QEMU, Terminal retained its resized width after snapping and detaching. Frame captures verified mid-transition reversal, maximize and restore, and immediate tiling with Reduced Motion enabled in Settings.

QEMU verified Terminal and Files side by side with the dock visible, a corner drop, keyboard quarter tiles, Escape cancellation, F11 restoration, top-edge maximization, dragging away from a tile and snapping Settings at 125% scale. Openbox manages external X11 windows independently. Quarter tiles use half the available height when each row can fit at least 285 logical pixels.

## Keyboard and mouse

Launch with `powershell -File .\preview.ps1 -ImageDirectory .\dist\senin-vm-input`. The image depends on the senin-vm-unlock base disk.

Settings uses protocol version 10. The X11 session uses setxkbmap for layout changes, X11 keyboard controls for repeat and XInput device properties for libinput preferences. The layout applies after sign-in. Per-user preferences survive logout. Nested and direct sessions leave these controls unavailable.

QEMU verified Romanian and Romanian (Programmers) text input, key repeat, locking, login persistence and pointer speed with a hot-plugged USB mouse. The Terminal scrollback test verified both wheel directions. Tap-to-click still needs testing on a physical touchpad.

## Display mode and scale previews

Launch with `powershell -File .\preview.ps1 -ImageDirectory .\dist\senin-vm-scaling`. Keep `dist/senin-vm-unlock/senin.qcow2` in place as the backing disk.

Native Settings uses protocol version 9 to request mode and scale changes. Senin scales the native desktop and apps in 25 percentage point steps, with a minimum logical desktop of 640 x 480. External X11 apps use their own scale. The compositor follows the active output refresh rate and ignores legacy frame limits. The compositor queries RandR for a single active, unrotated output and handles the rollback timer independently of the client. Keep applies to the current session. Older clients receive the original settings snapshot. The direct and nested backends still report read-only output information.

QEMU verified scaling at 125% and 150% on a 1280 x 800 output, pointer targeting in Settings and the dock, resolution previews, Keep, Escape, Revert and automatic rollback after closing Settings. The virtual monitor offered a single rate at each tested resolution. Test independent rate selection on a monitor that supports it.

## Shared login and lock screen

Run `powershell -File .\preview.ps1 -ImageDirectory .\dist\senin-vm-unlock` from the repository root. The X11 locker uses XSecureLock with Senin's login renderer and password field for the signed-in account. This preview supports password authentication only.

In QEMU, the login and lock screens matched apart from the clock. Masked typing, wrong-password feedback, retry, arrow submission and Enter all passed. The open terminal remained available after unlocking. All 18 compositor tests passed in the guest.

## Volume slider, lock screen and idle timers

The preview in `dist/senin-vm-lock` passed an offline ext4 check, a QCOW2 check and a disk comparison. Launch it with `powershell -File .\preview.ps1 -ImageDirectory .\dist\senin-vm-lock`. The updated compositor runs on the previous preview's Debian base with xss-lock and i3lock installed.

In QEMU the connection label remained pixel-identical during and after a volume drag, four consecutive arrow key changes and reopening Quick Settings. The final level remained at 32%. The mute button and volume slider have separate hit areas.

Super+L covered both the native desktop and a focused Brave window. The Quick Settings lock action and one-minute idle lock also worked. An incorrect password was rejected and the correct password restored the desktop. Both timer values persisted across logout. The one-minute sleep timer suspended the guest while locked. QEMU reported running after wake but the display stayed inactive. Automatic sleep defaults to Never. Locking defaults to ten minutes on installed X11 sessions. Physical battery and backlight controls still need hardware testing.

## Quick Settings and session controls

The Windows QEMU 10.2.0 test used a fresh overlay of the fast-login image with the updated Linux compositor and polkitd. The guest binary matched the host SHA-256. The standalone preview in `dist/senin-vm-quick-settings` passed an offline ext4 check before export, a QCOW2 check and a disk comparison after export. Launch it from this workspace with `powershell -File .\preview.ps1 -ImageDirectory .\dist\senin-vm-quick-settings`.

Super+A and the taskbar opened Quick Settings. With a virtual duplex HDA device, ALSA reported the volume changing from 73% to 78%, both playback and capture switching off, and both returning to their original states. The stock launcher uses an output-only device. Audible playback, physical microphone input, PipeWire output switching and Wi-Fi remain unverified.

Cancelling a restart left the session running. Logout returned to the greeter. With software emulation, restart returned to the greeter and shutdown exited QEMU. WHPX exited with an unexpected VP exit code 4 during restart and wake. Software emulation entered suspend and QEMU reported running after wake, but the display stayed inactive. In a separate software login test the screen stayed black until a key was pressed. Suspend does not lock the session.

## Installation ISO

The first `dist/iso/senin-amd64.iso` passed SHA-256 verification. QEMU booted the live desktop with UEFI Secure Boot firmware and displayed the Senin-branded graphical installer. A separate offline installation used guided partitioning on a blank virtual disk, installed BIOS GRUB, and created the requested user. The installed system booted without the ISO and the new account opened the graphical desktop.

The ISO uses Debian Installer for advanced storage and rescue options. The installation test covered the guided BIOS path. UEFI installation, encrypted storage, dual boot, and physical hardware remain outside the verified test coverage. Build, customization, and sharing instructions are in the [installation guide](../distro/iso/README.md).

## Boot logo, graphical sign-in and adaptive dock

The `dist/senin-vm-login-dock-v2` image passed SHA-256, offline ext4 and QCOW2 checks. QEMU displayed the Plymouth logo and Senin greeter. PAM rejected an incorrect password, accepted the preview account password and opened the desktop. Framebuffer captures show the sign-in surface moving up with the desktop visible below it. Logging out returned to the greeter.

The dock retracted near Terminal, rose above it at the bottom edge and stayed visible while the pointer was over it. The nested tests exercised the same behavior on CPU and EGL, including raising the dock over an external X11 window and bringing Terminal into focus from that overlay. The locked build, Clippy and 14 Rust unit tests passed.

## Start power control, Editor toolbar and X11 window movement

The `dist/senin-vm-window-fixes` image passed SHA-256, offline ext4 and QCOW2 checks and booted in a maximized Windows QEMU preview. Editor's Open, Save and Close controls responded independently in the packaged VM. The Start power control was checked in QEMU, including keyboard focus and the confirmation screen. The nested test confirmed that accepting the prompt exits the session.

A regression test moved an X11 window while the Senin process was paused and verified that the X server immediately restored the uncovered desktop pixels. The check passed with the CPU renderer and with EGL on Mesa llvmpipe. A rapid drag of the Brave Origin welcome window in the packaged VM also restored the wallpaper under the old position while the mouse button was still down.

## Unified taskbar and right-aligned window controls

The `dist/senin-vm-taskbar-v2` image passed SHA-256, offline ext4 and QCOW2 checks and booted in the maximized Windows QEMU preview. The packaged VM showed minimize, maximize and close along the right edge of Files. The Brave Origin taskbar menu displayed **New Window** and **New Incognito Window** from the installed desktop entry. Selecting **New Window** opened the browser.

The nested test activated a custom action with a quoted argument, unpinned and repinned Terminal, closed its window from the taskbar and confirmed that dragging its icon changed the order across a session restart. The Debian workspace passed formatting, locked build, Clippy and 14 unit tests.

## Desktop drag and alignment

The `dist/senin-vm-desktop-grid` image passed SHA-256, offline ext4 and QCOW2 checks. Formatting, locked workspace build, Clippy and 14 unit tests passed on Debian. The nested CPU test observed the icon at two pointer positions during a drag, confirmed that the grid disappeared on release, and checked that create and rename completed without toasts. An EGL capture showed the dragged icon and its highlighted destination cell.

## Desktop file actions and inline naming

The `dist/senin-vm-desktop-inline` image passed SHA-256, offline ext4 and QCOW2 checks. Formatting, the locked workspace build, Clippy with warnings denied and 14 unit tests passed on Debian.

The graphical checks exercised the shared context menu in the desktop and Files, creating items, renaming them, the file clipboard, Trash and restoration, and opening Terminal in a selected folder. The desktop checks confirmed inline creation and renaming, repositioning an icon and restoring its position after restart, and dragging a file into an open Files window. Captures confirmed the color of the wallpaper behind the menu and the border and fill of the drag selection.

## EGL/OpenGL ES desktop composition

The `dist/senin-vm-gpu` image passed SHA-256, offline ext4 and QCOW2 checks. QEMU on Windows booted it at 1280 × 800 with VirtIO VirGL. Senin reported `EGL/OpenGL ES (accelerated)` and `virgl (NVIDIA GeForce GTX 1050 Ti/PCIe/SSE2)` from the guest. The compositor blends the desktop layers on the GPU. Native applications continue to submit CPU-rendered pixels through the existing display protocol.

The Debian builder passed formatting, locked build, Clippy with warnings denied and ten unit tests. The nested smoke suite passed with EGL on Xvfb. A separate motion check exercised retained EGL textures and the native protocol passed using the automatic CPU fallback. AMD, Intel and the native Linux NVIDIA driver still need checks on physical hardware.

## Smooth shell edges and package icons

The `dist/senin-vm-smooth` image passed SHA-256, offline ext4 and QCOW2 checks. QEMU on Windows booted it at 1280 × 800. The dock rendered the icon from the Brave Origin package. Framebuffer captures of the dock and calendar showed fractional pixel coverage along the rounded borders.

## Desktop shell and supplied artwork

On December 8, 2026, the Debian 13 amd64 builder passed formatting, locked check and build, Clippy on all targets with warnings denied, and nine unit tests. The desktop image at `dist/senin-vm-shell` passed SHA-256, offline ext4 and QCOW2 checks. QEMU on Windows booted it at 1280 × 800 and displayed the supplied wallpaper, Senin logo and application artwork.

## Brave Origin and opening photos from Files

On December 8, 2026, Debian 13 amd64 built the workspace with Rust 1.94.0. Formatting, locked check and build, Clippy on all targets with warnings denied, nine unit tests and the nested smoke test passed. Senin Files 0.1.0 opened the bundled wallpaper JPEG in Senin Media 0.1.0 in Xvfb 21.1.16 with Openbox 3.6.1 and FFmpeg 7.1.6.

In QEMU, Files opened the wallpaper in Media. Brave Origin rendered a local HTTP test page after its free Linux onboarding, and Super+Tab switched between the browser and the native desktop.

## Media, Editor and Appearance

On December 8, 2026, Debian 13 amd64 built the workspace with Rust 1.94.0. Formatting, locked check and build, Clippy on all targets with warnings denied, and nine unit tests passed.

On Xvfb 21.1.16 with Openbox 3.6.1, Senin Media 0.1.0 displayed a PNG, opened an H.264 MP4 from Senin Files 0.1.0, advanced video frames, held a fixed frame on pause and sought with the keyboard and pointer. The test guest used FFmpeg 7.1.6. Senin Editor 0.1.0 opened and saved a file from Files, preserved an external edit and saved a separate copy. Appearance accepted keyboard input and restored all three settings on restart. The native input, window management and Terminal checks also passed.

The `dist/senin-vm-media` image passed SHA-256, offline ext4 and QCOW2 checks. QEMU 10.2.0 with TCG booted the Debian 13 amd64 Xorg 21.1.16 session at 1280 × 800. Senin Media 0.1.0 displayed a JPEG and played, paused and sought in an MP4 with MPEG-4 video and AAC audio using FFmpeg 7.1.5. The emulated Intel HDA output yielded a 48 kHz stereo WAV capture with nonzero samples after adding Debian's ALSA state initialization. QEMU powered off after ACPI shutdown, with the previously observed `virtio_gpu` warning. Physical GPU acceleration and host speaker output through SDL remain unverified.

## Native terminal and window drag pacing

On December 8, 2026, Debian 13 amd64 in QEMU built the workspace with Rust 1.94.0. Formatting, locked check and build, Clippy on all targets with warnings denied, and seven unit tests passed.

On Xvfb 21.1.16 with Openbox 3.6.1, the native protocol probe observed exact window positions while the pointer was held. Senin Files 0.1.0 passed its launcher, folder-creation, minimize and restore checks. Senin Terminal 0.1.0 launched from the same desktop, ran a shell command on a PTY, rendered a truecolor background, interrupted a foreground job with Ctrl+C, and reported larger PTY dimensions after maximize. The taskbar remained above the dragged terminal and recovered its original pixels as it was uncovered. Shell exit removed only the terminal window.

The paced drag test submitted 60.0 cached frames per second to Xvfb. The test method and the distinction between submissions and physical presentation are in [rendering and performance](PERFORMANCE.md).

The `dist/senin-vm-terminal` preview passed SHA-256, offline ext4 and QCOW2 checks. QEMU 10.2.0 with TCG booted the Debian 13 amd64 image into the Xorg 21.1.16 session at 1280 × 800. The taskbar opened Senin Terminal 0.1.0, `stty size` displayed `26 86`, and framebuffer captures showed a translated terminal while the virtual mouse button was held. QEMU powered off after ACPI shutdown. The guest kernel emitted the `virtio_gpu` warning at poweroff seen in the earlier native preview.

## Native display server

On December 8, 2026, Debian 13 amd64 in QEMU built the native display workspace with Rust 1.94.0. Formatting, locked workspace check, Clippy on all targets with warnings denied, five unit tests, and the locked debug build passed. The Cargo dependency graph contains neither Smithay, Wayland nor libcosmic.

With Xvfb 21.1.16 and Openbox 3.6.1 as the nested X11 host, the native protocol probe verified a client connection, pixel presentation, keyboard focus, translated pixels, anchored top-edge resize, maximize and fullscreen restoration, client close, and socket cleanup. The probe also verified rejection of an invalid message. Senin Files 0.1.0 launched from the same desktop's application menu, created a real folder through keyboard input, minimized through its title bar, and restored through the taskbar. The compositor exited cleanly and removed its socket.

The Windows preview in `dist/senin-vm-native` passed SHA-256 verification, offline ext4 checking and `qemu-img check`. With QEMU 10.2.0 using TCG, Debian 13 amd64 and Xorg 21.1.16 booted into Senin at 1280 × 800. A virtual mouse click launched Senin Files 0.1.0 from the taskbar. Virtual keyboard input opened the new-folder dialog and the updated listing showed `vmcheck`. QEMU powered down after the ACPI request. The guest kernel emitted a `virtio_gpu` warning during poweroff.

Direct display hardware, GPU composition and an application compatibility bridge remain open. The sections below record results for earlier desktop previews.

## Historical previews

On December 8, 2026 the Debian 13 amd64 QEMU guest built Senin with Rust 1.94.0 and the pinned dependency graph. Formatting, locked workspace check, Clippy on all targets with warnings denied, the placement unit test, and the locked debug build passed.

All ten initial PLAN.md acceptance items have implementation, documentation or runtime evidence. In a private Xvfb/Openbox display using Mesa software rendering, Weston Terminal connected to Senin’s socket, rendered, took focus and executed typed input. Its pixels moved by 96 × 72 on a title-bar drag. A top-edge resize changed its height while preserving the bottom edge. Client exit restored the empty background. Closing the host window exited successfully and removed the socket.

A second run nested Senin inside headless Weston and observed Weston Terminal attach a buffer through the command launcher. The full pixel and input checks ran on the X11 host. The test guest lacked three optional drag-and-drop cursor names. Drag-and-drop behavior and client cursor rendering remain open.

Milestone 2 includes interactive resize, maximize, fullscreen and restoration of floating geometry. The Debian graphical smoke test exercised both expanded modes and restored the terminal to the same pixel bounds after each. Native GPU performance, physical displays, XWayland, secure lock, desktop shell and Debian session packaging remain pending. The legacy Dovetail images belong to the separate parent project.


## Bootable Debian preview

The amd64 VM boots its supplied kernel and initramfs with virtio graphics and disk. A local preview account starts Senin on Xorg through tty1 autologin. During QEMU testing, a click focused Weston Terminal, a typed command wrote a file, DNS resolved deb.debian.org, and weston-simple-shm rendered a second Wayland window. Exiting the initial terminal returned to tty1. After ACPI shutdown and a second boot on the same overlay, the terminal read the original file contents.

The Windows launcher created an overlay and started QEMU with WHPX in an SDL dummy-driver check. The graphical checks used QEMU framebuffer captures and virtual mouse and keyboard input. The first automated keystroke immediately after focusing the restored session was missed once. The repeated command succeeded. Formatting, locked workspace check, Clippy, unit tests and the expanded nested smoke test passed.

The image uses direct kernel boot and console autologin. Authenticated graphical login, firmware boot, the live ISO, installer, audio and update testing remain pending.


## Desktop preview

The first graphical desktop VM in `dist/senin-vm-desktop` introduced an original wallpaper and a Rust dock with Files, Text Editor, Terminal and Log out. The original preview retains its separate persistent disk.

QEMU testing verified that Files opens Thunar and can create a folder, Mousepad can save a document, and Foot can read it back. Closing Foot leaves the desktop running. Confirming logout returns to tty1, where `senin-session` restarts the desktop. Formatting, locked check, Clippy, unit tests and the nested compositor smoke test passed.

The GTK save dialog extended beyond the right and bottom edges at the tested virtual resolution. Its save action was accessible. Foot fell back to the C.UTF-8 locale at launch. Xorg still hosts the compositor in the VM.


## Launcher and taskbar

The launcher first shipped in the VM at `dist/senin-vm-launcher`. The launcher searches bundled applications and open windows by name. Open it with Apps or Ctrl+Shift+Space. The taskbar keeps the application shortcuts accessible and displays running window titles with a focus indicator.

QEMU testing confirmed mouse opening, keyboard filtering, app launch, switching by taskbar and by search, typing into the focused editor, and the two-step logout. Formatting, locked workspace check, Clippy, unit tests and the nested compositor smoke test passed.

The launcher currently indexes Files, Text Editor and Terminal. Additional installed desktop entries, workspace controls and notification integration remain later work.

An early boot emitted an ext4 bitmap warning. The release filesystem passed an offline e2fsck, the repacked image matched the checked disk byte for byte, and a fresh QEMU boot passed the launcher and focus checks without a filesystem error.


## Window controls

The window controls first shipped in the VM at `dist/senin-vm-windows`. On the desktop, clicking the taskbar button of the focused window minimizes it. Click its button again or select it in Apps to restore it. Alt+Tab and Alt+Shift+Tab cycle through windows, including minimized windows, and Alt+F4 sends the app a close request.

QEMU testing confirmed taskbar minimize and restore, native minimize in Foot, restoring an unsaved Mousepad document from Apps, keyboard switching in both directions, and keyboard focus moving to another visible window after minimize or close. Mousepad displayed its usual save prompt when asked to close. Save dialogs currently appear as separate tasks.

The rebuilt disk passed offline ext4 checks and a byte-for-byte image comparison. The packaged QCOW2 booted and accepted keyboard input after terminal minimize and restore. Formatting, locked check, Clippy, unit tests and the nested compositor smoke test passed.


## Ridge desktop

The Ridge VM in `dist/senin-vm-ridge` introduced a translucent full-width taskbar, a searchable icon grid with directional navigation, and a shared palette for the shell, Thunar, Mousepad and Foot. The VM initializes visible home folders using xdg-user-dirs-update.

In QEMU, Files opened Thunar with the Senin GTK theme, the grid launched Mousepad with the matching editor scheme, and search launched Foot with the matching terminal palette. The selection highlight and normal keyboard input were verified. The release image passed offline filesystem checks and matched the tested disk byte for byte. Rust formatting, tests, lint and the nested compositor smoke test passed.

The theme covers the shipped GTK 3 apps and Foot. Other toolkits need their own integration.

## Senin Files

The first native Files preview is in `dist/senin-vm-files`. The Files pin opens Senin's Rust Wayland file manager with a sidebar, address bar, grid and list views, and a new-folder dialog. The app reads the guest filesystem and generates JPEG thumbnails. Mousepad opens text files and other files use the installed desktop handlers. Editor and Terminal launch the themed Mousepad and Foot clients.

QEMU testing verified opening a JPEG thumbnail directory, creating and entering a folder, switching to the file list and opening a text file in Mousepad. The release passed offline filesystem checks and matched the tested disk byte for byte. Formatting, locked check, Clippy, workspace tests and the nested compositor smoke test passed.

## Files with libcosmic

The second Files preview uses a pinned libcosmic revision for the native application's window decorations, controls, dialog and scrollable grid. The compositor centers the taskbar pins and uses a quieter application menu with a search field. The Debian VM retains the Ridge wallpaper and the Mousepad and Foot clients. This preview uses the software rendering path for Files. Frame times and physical GPU behavior remain unmeasured.

On Debian 13 amd64 in QEMU, the Senin Wayland client showed a JPEG thumbnail, created a folder, changed between grid and list, edited the location field, and opened a text file in Mousepad by keyboard and double-click. The workspace passed formatting, locked check, Clippy, build and unit tests. The nested Xvfb compositor smoke test also passed with three optional drag-and-drop cursor names missing.

## Dawn desktop

The Windows preview starts the Dawn image in `dist/senin-vm-dawn`. Files opens toward the right with a solid background and a readable taskbar label from launch. The thinner taskbar spans the screen and pins Brave Origin alongside the bundled apps.

The QEMU guest runs Debian 13 amd64 with Xorg hosting the Senin compositor. Brave Origin package 1.100.62 opened as a native Wayland client from the Senin app menu. After selecting Brave's free Linux option, `xdg-settings get default-web-browser` returned `brave-origin.desktop`, and `xdg-open https://example.com` opened a tab in Brave Origin. Formatting, locked check, Clippy, build, unit tests and the nested compositor smoke test passed.
