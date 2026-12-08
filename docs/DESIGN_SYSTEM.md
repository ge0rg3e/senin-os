# Senin design system

## Senin Files

Senin Files uses graphite surfaces, blue folder icons and a cool selection accent. Its sidebar reaches the top of the window. Navigation, the address field, view controls and window buttons sit on one line. The grid preserves space between file previews and uses the same selection treatment as the list.

The floating taskbar centers a compact surface containing the Senin button, apps and system status. A dot beneath an icon marks an open window, including minimized windows. Desktop items start on the left and can be aligned across the whole work area. Their names appear directly over the wallpaper with a subtle shadow. The launcher opens above the Senin button and uses the same dark slate surfaces as Files.

## Native window controls

Files, Terminal, Editor and Media share the Rust window controls in `senin-ui`. The controls in the upper-right corner are minimize, maximize and close, in that order. They show their symbols on hover, respond on press, and activate when released over the original control. Drag the free area in the app toolbar to move the window, or double-click it to toggle maximize. Floating windows have 12-pixel corners and a compositor-managed resize target along each edge.

The desktop, taskbar and Files use `senin_ui::ContextMenu<Action>`. A translucent slate fill lets the underlying surface show through and a smooth outline keeps the edge visible. The menu handles positioning, grouped rows, scrolling and keyboard navigation. Applications supply `MenuItem<Action>` values and receive `MenuInput::Activate(action)`. A native Rust application can use the same component by adding `senin-ui` as a dependency and handling the context menu event from [display protocol version 3](DISPLAY_PROTOCOL.md).

The integrated toolbar, sidebar proportions and compact window controls take visual cues from [Thanas-OS](https://github.com/Thanas-R/Thanas-OS). Senin draws the interface using its own Rust components, palette and assets.

The desktop uses the supplied [wallpaper](../wallpaper.jpg) and [logo](../icons/logo.png). Build packaging copies the original JPEG, and the compositor resamples it for its output. The Start button renders the supplied logo with its transparent background.

Files, Terminal, Editor and Media use the supplied [application icons](../icons/) in the taskbar and launcher. The launcher shows the Settings icon for Appearance and keeps the power button in its footer. The compositor build prepares the PNGs at the sizes the shell draws.

Brave Origin uses the installed PNG from the `Icon` field in its desktop entry. Senin rescales it once at session startup and reuses it in the dock and launcher. The dock, launcher and Appearance panel blend pixels along curved boundaries. The panel images are cached between changes.
