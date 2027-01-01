# Building this app with Senin SDK 0.4

This file is a self-contained guide for coding agents working in a Senin app.
The app is an independent Rust process. Senin SDK owns the event loop, native
window, input, theme and drawing. The compositor discovers apps through desktop
entries. App work belongs in this project.

## Identify the project

- Read `Cargo.toml`, `src/main.rs`, the desktop entry and existing tests.
  Preserve the app ID, version, user changes and data format.
- For a new project, run `/path/to/senin/senin-new org.example.MyApp`
  from the parent directory. Use a unique ID and enter the generated directory.
- For an existing project, keep the Cargo workflow. Add Rust dependencies
  under `[dependencies]` in `Cargo.toml`. Keep `X-Senin-Native=true` and
  set `StartupWMClass` to the executable basename in the launcher.

## Public API and data flow

Here is a complete `src/main.rs` for the example project.

```rust
#[derive(Default)]
struct State {
    done: bool,
}

fn main() -> senin_sdk::Result {
    senin_sdk::run(
        "org.example.MyApp",
        "MyApp",
        State::default(),
        |state, ui| {
            ui.heading("Daily review");
            ui.label(if state.done { "Complete" } else { "Pending" });
            ui.button("Toggle", |s| s.done = !s.done);
        },
    )
}
```

- `run(id, title, initial_state, view)` takes a view implementing
  `Fn(&S, &mut senin_sdk::Ui<S>)`. Return its `senin_sdk::Result` from main.
  Each redraw of the layout can call the view again. Keep it free of side
  effects. Initialize state once before calling `run`.
- The public widgets are `ui.heading(text)`, `ui.label(text)` and
  `ui.button(text, callback)`. Text accepts `&str` and `String`. Widgets stack
  vertically, in call order. Keep copy short and the number of rows small.
- A callback implements `Fn(&mut S) + 'static`. Update the supplied state.
  The SDK rebuilds the view after activation. Capture owned values with
  `move`, for example `ui.button("Add", move |s| s.total += step)` when
  `step` is a copied number. Avoid borrowing the view's state or UI.
- Callbacks run on the window thread. Keep them short. State lives in memory
  until exit. If persistence is requested, separate storage from the view and
  test error handling using temporary paths.
- For background apps enable the `tray` feature on the `senin-sdk` dependency
  in `Cargo.toml`. Use `senin_sdk::tray::{Popover, Tray}`.
  Use `Tray::with_panel` and handle `SHOW_PANEL` with `tray.show_panel(size, &mut state, view)` for a full interactive tray app.
  Keep the handle alive and receive commands off the UI thread.
- Custom windows support `Ui::paint`, `target`, `scroll`, `size`, `watch`
  and `preview`. Version 0.4 supports one window. It lacks editable fields
  and dialogs. Check the installed API before promising
  extra controls. For a fixed set of choices, buttons can update an enum.
  Explain any remaining gap explicitly.
- Use the existing native protocol through the SDK. No direct compositor
  patches, Wayland backend, X11 bridge or manual socket setup are required.
  SeninOS supplies `SENIN_DISPLAY` at runtime.

## Verify the result

1. Add unit tests for nontrivial state transitions. Run `cargo fmt --check`,
   `cargo test` and `cargo build --release` in the project directory.
2. Run `cargo run` from Senin Terminal. Check the initial state, click actions,
   Tab and Shift+Tab navigation, Enter and Space, resizing and closing.
3. For installation, follow the [Cargo guide](SDK.md#install-the-cargo-example-for-your-user).
   Use a temporary `XDG_DATA_HOME` to isolate launcher tests.
4. Report changed files, test results, remaining limits and artifact paths.
