# Native GPUI preview on Senin

The Linux preview opens a GPUI window directly on `SENIN_DISPLAY`. Senin
handles placement, input, focus and window actions. GPUI renders the scene
with Blade and Vulkan. The application must be rebuilt with the Senin backend.
Existing GPUI binaries and other toolkits such as Electron still need their
own compatible display backend.

## Build and run OpenPeripherals

Use a standalone Linux checkout with a Cargo.lock that pins the crates.io
releases of GPUI 0.2.2 and blade-graphics 0.7.1. Install the application's
usual Linux build dependencies, GNU patch and a Vulkan driver for the GPU.
Run from the Senin repository in a native session.

```sh
tools/gpui/build.sh /path/to/openperipherals
tools/gpui/openperipherals
```

The build copies the application into a temporary directory, verifies the
two dependency archives against pinned checksums and patches those copies.
It leaves the application checkout, Cargo registry sources and installed
binaries alone. Cargo writes the optimized binary to
`target/gpui-native/build/release/openperipherals-gpui`.

The launcher selects the native socket, clears the X11 and Wayland display
variables and gives the preview its own lock, socket and settings under
`$XDG_RUNTIME_DIR/senin-gpui-preview`. These settings are temporary. If the
session has multiple Senin sockets, set `SENIN_DISPLAY` explicitly. Use
**Settings → Quit** to exit the preview.

Use `vulkaninfo --summary` to check which Vulkan devices are available.
Software rendering can make interaction slow. The launcher respects
`VK_DRIVER_FILES` and `VK_ICD_FILENAMES`. It can also use an optional local
NVIDIA manifest in
`target/gpui-native/vulkan/usr/share/vulkan/icd.d/nvidia_icd.json`
when the matching driver libraries are already installed.

## Launch automatically from the Senin menu

After building, register the optimized executable for the current user.

```sh
tools/gpui/register.py openperipherals-gpui
```

Registration expects a desktop ID matching the rebuilt executable name and
a desktop entry that launches the program directly via `Exec`. The helper
copies the native build into `$XDG_DATA_HOME/senin/gpui/<id>/bin`, keeps
backups of existing user entries and updates the menu entry and any existing
matching autostart entry. It preserves arguments such as `--tray`. Unlike the
isolated preview, this launch uses the application's usual settings and
single-instance lock. Exit a running legacy copy before testing.

Senin looks for `X-Senin-Native=true` in the desktop entry. It passes
`SENIN_DISPLAY` to marked applications and removes X11 and Wayland display
variables. These entries are available even when X11 application support is
disabled. For third-party native windows, the shell matches the executable
name with the installed desktop ID or `StartupWMClass` to load the taskbar
icon. The registration helper keeps the original command available outside
Senin. Restore the original launch commands at any time with

```sh
tools/gpui/register.py --remove openperipherals-gpui
```

The desktop marker works for any application that already speaks the Senin
protocol. It cannot add that capability to an existing executable. A vendor
build of GPUI with only X11 and Wayland backends still needs a compatible
backend or a separate protocol bridge.

## Rendering and limitations

The adapter shares GPUI's Linux event loop and text system. It renders to
an offscreen RGBA texture, waits for GPU completion and reads pixels through
a Vulkan buffer allocated for CPU downloads. For client decorations the
adapter sends a full frame after each configure, skips identical frames and
sends the bounding rectangle of subsequent changes with the region protocol.
Server-decorated windows use full frames. The frame timer targets 60 Hz.
During interactive resize Senin keeps one requested size in flight and
changes window position and size together when the matching pixels arrive.
GPUI handles queued size changes before the next regular frame timer.
The GPU still copies the entire texture to host memory on each draw.

The preview supports a single display at scale 1, basic pointer, keyboard and
scroll input, and native move, minimize and maximize actions. Cross-application
clipboard, IME, custom cursors, fullscreen and raw platform handles remain
unsupported. GPUI's default Linux features still compile X11 and Wayland
dependencies. Application-specific integrations such as the tray may depend
on a separate display backend.

## Test

After building OpenPeripherals, run `tests/gpui_native.sh`. Xvfb and Openbox
host an isolated Senin compositor. The tests check menu launch and the taskbar icon
with X11 application support disabled. They check the application's display
environment and X11 client list, then verify live resize, hover repainting,
navigation, maximize, restore, move and quit using the compositor's pixels.
