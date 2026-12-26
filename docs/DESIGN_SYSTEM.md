# Senin design system

## Desktop and native applications

The five native apps share a 56 px header that continues the window background. Files, Editor and Terminal place tabs in the header. Media places image tools there. Settings continues the sidebar into the header. Reserve the rightmost 115 px for window actions. Leave free header space for dragging.

The default dark theme uses #1c1d1f for the main surface, #232426 for sidebars, #323335 for selected tabs, #f1f0eb for text and #f7bd65 for the accent. Read the current appearance from the display connection. Settings offers six accents, two spacing options, text at 90%, 100% or 110%, reduced motion and a window shadow switch.

## Senin Files

Senin Files uses graphite surfaces, blue folder icons and a configurable selection accent. Its sidebar reaches the top of the window. Navigation, the address field, view controls and window buttons sit on one line. The grid preserves space between file previews and uses the same selection treatment as the list.

The fixed taskbar centers the Senin button and application icons, with system status on the right. A line beneath an icon marks an open window, including minimized windows. Desktop items start on the left and can be aligned across the whole work area. Their names appear directly over the wallpaper with a subtle shadow. The launcher opens above the center of the taskbar and uses the same graphite surfaces as Files. It displays recently opened local documents. The date opens notification history and a calendar with month navigation and a Today button.

## Native window controls

Files, Terminal, Editor, Settings and Media share the Rust window controls in `senin-ui`. The controls in the upper-right corner are minimize, maximize and close, in that order. They highlight on hover, respond on press, and activate when released over the original control. Drag the free area in the app toolbar to move the window, or double-click it to toggle maximize. Floating windows have 18-pixel corners and a compositor-managed resize target along each edge.

The desktop, taskbar, Settings and Files use `senin_ui::ContextMenu<Action>`. Menus use the sidebar surface, neutral hover color, a fine outline and 34 px rows. Selection menus mark the current choice with a check and keep keyboard focus visible while scrolling. The menu handles positioning, grouped rows, scrolling and keyboard navigation. Applications supply `MenuItem<Action>` values and receive `MenuInput::Activate(action)`. A native Rust application can use the same component by adding `senin-ui` as a dependency and handling the context menu event from [display protocol version 3](DISPLAY_PROTOCOL.md).

The integrated toolbar, sidebar proportions and compact window controls take visual cues from [Thanas-OS](https://github.com/Thanas-R/Thanas-OS). Senin draws the interface using its own Rust components, palette and assets.

The desktop uses a solid [default background](../distro/common/background.png) and [logo](../icons/logo.png). Build packaging copies the original PNG, and the compositor resamples it for its output. The Start button renders the supplied logo with its transparent background.

Files, Terminal, Editor and Media use the supplied [application icons](../icons/) in the taskbar and launcher. The launcher keeps links to Documents, Downloads, Settings and power controls in its footer. The compositor build prepares the PNGs at the sizes the shell draws.

Brave Origin uses the installed PNG from the `Icon` field in its desktop entry. Senin rescales it once at session startup and reuses it in the taskbar and launcher. The taskbar, launcher and Appearance panel blend pixels along curved boundaries. The panel images are cached between changes.
