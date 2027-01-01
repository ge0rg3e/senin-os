# Senin SDK for Rust

[Coding agent guide](SDK_AI.md)

Use `senin-sdk` as the Cargo package name and `senin_sdk` in Rust code.

A Senin SDK app runs in its own process and connects to the same
`SENIN_DISPLAY` Unix socket as Senin Terminal and Files. The SDK uses
`senin-display` for input, settings, window actions and RGBA frames.
It uses `senin-ui` for drawing and the system window controls. No
per-application compositor changes or SDK installation are needed at runtime.

Launch the app from Senin Terminal or the SeninOS menu. A Wayland session
alone cannot supply this protocol. The app exits with an explanation if
`SENIN_DISPLAY` is missing.

## Create an app with Cargo

Use a SeninOS desktop session and the Rust toolchain from
[`rust-toolchain.toml`](../rust-toolchain.toml). On Debian install the build
dependencies and fonts with
`sudo apt install build-essential pkg-config fonts-dejavu-core python3`.

From the SeninOS checkout, create an independent Cargo project in your home directory.

```sh
generator="$PWD/senin-new"
cd "$HOME"
"$generator" org.example.Counter
cd org.example.Counter
cargo run
```

The generator refuses to replace an existing directory. Choose an application ID
such as `org.example.MyNotes` with at least three dot-separated components.
Each component starts with a letter and uses ASCII letters, numbers or underscores.
The last component becomes the initial title. Keep the app ID and desktop
filename in sync when renaming the app.

### Write the Cargo interface

Edit `src/main.rs`. The third argument to `run` is the initial state.
The view reads that state and builds a vertical list. Button callbacks can
change it, which rebuilds the view. Keep callbacks short because they run on
the window event loop.

```rust
fn main() -> senin_sdk::Result {
    senin_sdk::run("org.example.Counter", "Counter", 0_u64, |count, ui| {
        ui.heading(format!("Count: {count}"));
        ui.label("Use the mouse or press Tab and Enter.");
        ui.button("Add one", |n| *n += 1);
        ui.button("Reset", |n| *n = 0);
    })
}
```

Use Tab and Shift+Tab to move between buttons. Enter and Space activate the
focused button. Pressing a button and releasing outside cancels the click.

The SDK supports a single window, live theme and accent updates, headings,
single-line labels and buttons. Use `Ui::size`, `Ui::paint`, `Ui::target`, `Ui::scroll` and `Ui::watch` for custom layouts with scrolling and periodic refresh.
Text entry and multiple windows are still open work.

### Install the Cargo example for your user

From the generated project, with `~/.local/bin` on your desktop session's PATH,
run the following commands. Substitute your own binary and desktop file names
for a different ID.

```sh
cargo install --path . --locked --root "$HOME/.local"
install -Dm644 org.example.Counter.desktop \
    "${XDG_DATA_HOME:-$HOME/.local/share}/applications/org.example.Counter.desktop"
```

The generated manifest references the absolute path of this checkout. When
sharing the project, replace the path dependency with a pinned Git dependency
and run `cargo build` to refresh the project's lockfile. For example, the
native SDK commit is available with this dependency.

```toml
senin-sdk = { git = "https://github.com/ge0rg3e/senin-os.git", rev = "6c0af41c53166da10088114c48445206e4fe51f1" }
```

See the [repository license](../LICENSE) when distributing software.

## Migrating from 0.1

Update the SDK dependency and rebuild the app with Cargo. Set
`X-Senin-Native=true` in the desktop entry so the shell provides the socket.
Use the executable basename for `StartupWMClass` so window grouping works.

## Status items in SDK 0.4

Run the example from the SeninOS checkout.

```sh
cargo run --locked -p senin-sdk --features tray --example tray
```

Click the icon to display a full interactive view above the dock. **Add break** updates the counter. Escape or an outside click dismisses the view. Right click and choose **Quit** to stop the example. It needs a D-Bus user session and a StatusNotifier host. A window is optional.

For an existing project, add `features = ["tray"]` to the `senin-sdk` dependency in `Cargo.toml`. See [the Rust example](../crates/senin-sdk/examples/tray.rs).

Keep the `senin_sdk::tray::Tray` handle alive in the background process. Build a `Popover` with a short, nonempty label, up to five details and one or two buttons. Use distinct command IDs. Wait on `events()` outside the window event loop. Call `update` when data changes. Dropping the handle unregisters the item.

For a complete application in the tray, register with `Tray::with_panel` and handle `senin_sdk::tray::SHOW_PANEL` by calling `tray.show_panel((390, 760), &mut state, view)`. Pass the same view as for `senin_sdk::run`. Use `ui.header_height()` in custom painters so the view uses the full height. The call returns on dismissal. State remains in the caller. A service can use `show_panel_on` with its session socket. The desktop matches each click with a single request from the tray owner within three seconds. The surface has no task entry or window controls. Windowless summary menus use `Tray::new` instead.

SeninOS displays the label alongside the icon when space permits. A primary click opens an anchored panel. Right click opens a standard menu. Larger menus, small screens and older shells use the standard menu. The transport is StatusNotifierItem with XAyatanaLabel and DBusMenu. Keep sensitive data out of these session-visible fields.

## Test from the SeninOS checkout

```sh
cargo run --locked -p senin-sdk --example counter
cargo test --locked -p senin-sdk --features tray
cargo build --locked -p senin-compositor --features wayland-backend
python3 tests/sdk.py
```

The Python test builds an external app and checks its first native frame
in a headless Senin session. It requires the D-Bus tools used by the desktop tests.
