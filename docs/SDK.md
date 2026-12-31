# Senin SDK for Rust

A Senin SDK app runs as a regular process. It creates an XDG toplevel on
`WAYLAND_DISPLAY`, requests server decorations and paints with `senin-ui`.
The SDK uses shared memory for frames. The compositor needs no application
code, registration or rebuild. A compiled app does not need the source tree.

## Create an app

Use Linux with a Wayland session and the Rust toolchain from
[`rust-toolchain.toml`](../rust-toolchain.toml). On Debian install the build
dependencies and fonts with
`sudo apt install build-essential pkg-config libxkbcommon-dev fonts-dejavu-core python3`.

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
The last component becomes the initial title. Keep the Wayland ID and desktop
filename in sync when renaming the app.

## Write the interface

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

The first version supports a single window, a dark palette, headings,
single-line labels and buttons. Layout is vertical with no scrolling.
Text entry, automatic theme changes and multiple windows are still open work.

## Install the example for your user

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
initial SDK commit is available with this dependency.

```toml
senin-sdk = { git = "https://github.com/ge0rg3e/senin-os.git", rev = "576c9c340d4c756a71635379a66aec2ee8bea74e" }
```

See the [repository license](../LICENSE) when distributing software.

## Test from the SeninOS checkout

```sh
cargo run --locked -p senin-sdk --example counter
cargo test --locked -p senin-sdk
cargo build --locked -p senin-compositor --features wayland-backend
python3 tests/sdk.py
```

The last command builds a new app outside the workspace, starts it under
the headless compositor with `SENIN_DISPLAY` removed and checks the Wayland
app ID and frame trace. It needs the D-Bus tools used by the headless tests.
