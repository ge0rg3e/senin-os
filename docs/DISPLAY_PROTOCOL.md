# Senin native display protocol

`SENIN_DISPLAY` contains the absolute path to the display server's Unix stream socket. Each connection owns one window. Messages have a one-byte opcode and a little-endian `u32` payload length. Multi-byte payload fields also use little-endian order.

| Client request | Opcode | Payload |
| --- | ---: | --- |
| Hello | 1 | `u32` protocol version. Send first. Version 1 uses server decorations, version 2 adds client decorations, version 3 adds context menu input, version 4 adds desktop file drops, version 5 adds the text clipboard, version 6 adds session settings, version 7 adds regional presentation, version 8 adds display modes, version 9 adds scaling, version 10 adds input settings and version 11 adds desktop preferences. Version 12 adds spoken feedback. Version 13 adds compact spacing and window shadows. Version 14 adds inactivity timers. Version 15 adds middle clicks. Version 16 adds primary button modifiers. Version 17 adds copy-only file drops. Calendar uses Hello version 20 for date activation when the server advertises support. |
| Title | 2 | 1 to 256 bytes of UTF-8 |
| Present | 3 | `u32` configure serial followed by exactly `width × height × 4` bytes of row-major RGBA8 pixels. The server treats client content as opaque. |
| Window | 4 | Version 2 and later. One byte for Move (1), Minimize (2), Toggle maximize (3) or Close (4). |
| Copy text | 5 | Version 5 and later. 1 byte to 1 MiB of UTF-8. |
| Paste text | 6 | Version 5 and later. Empty. Requests the current clipboard text. |
| Change setting | 7 | Version 6 and later. `u8` setting identifier and `u8` value. The server applies changes from the focused client. |
| Present region | 8 | Version 7 and later. `u32` configure serial, then `u16` x, y, width and height, followed by packed RGBA8 rows for the region. |
| Display action | 9 | Version 8 and later. One byte selects smaller resolution (0), larger resolution (1), lower rate (2), higher rate (3), Keep (4) or Revert (5). Version 9 adds scale down (6) and scale up (7). The current compositor also accepts a seven-byte selection with physical width, height and refresh rate in Hz (three little-endian u16 values), followed by the scale percentage (u8). It publishes supported width, height and rate triples in the private session directory beside the socket with the extension .modes, one space-separated triple per line. Selections are validated against the current output before preview. Only the focused client may request changes. |
| Focus label | 10 | Version 12. Up to 256 bytes of UTF-8 describing the focused control. Empty clears the label. Send only when focused with Screen Reader enabled. Never include secret input. |
| File drag | 11 | Version 4 and later. NUL-separated paths with an optional trailing NUL, up to 64 KiB. |
| File drag with preview | 12 | Version 4 and later. Two bytes for the pointer x and y within a 112 × 96 premultiplied RGBA8 tile, the tile pixels in row order, then one absolute Unix path without a terminator. The whole request payload is limited to 64 KiB. The compositor accepts a drag only from the focused client holding the primary button grab. |
| Menu cursor | 13 | Requires `SENIN_DISPLAY_VERSION` >= 18. One byte selects the normal surface cursor (0), arrow (1), or pointing hand (2). Restore 0 when closing the menu. |
| Terminal tabs | 14 | Requires `SENIN_DISPLAY_VERSION` >= 19. Senin Terminal sends up to 256 ordered records. Each contains a unique `u64` tab ID, a `u16` byte length and up to 256 bytes of UTF-8 title without control characters. Each snapshot replaces the previous list for this window. |

| Server event | Opcode | Payload |
| --- | ---: | --- |
| Configure | 16 | `u32` serial, `u32` width, `u32` height |
| Focus | 17 | `u8` focused flag |
| Pointer motion | 18 | `i32` content-local x and y |
| Primary button | 19 | `i32` content-local x and y, `u8` pressed flag. Version 16 adds a `u8` modifier mask with the same bits as Key. |
| Scroll | 20 | `i32` lines, positive upwards |
| Key | 21 | `u32` Unicode scalar or named-key code, then `u8` modifier bits in Shift, Ctrl, Alt, Logo order |
| Close | 22 | Empty. The client closes its connection when ready. |
| Context menu | 23 | Version 3 and later. `i32` content-local x and y where the secondary button was pressed. |
| Desktop file drop | 24 | Version 4 and later. `i32` content-local x and y followed by one or more absolute Unix paths separated by NUL, up to 64 KiB including coordinates. |
| Clipboard text | 25 | Version 5 and later. Up to 1 MiB of UTF-8. |
| Settings | 26 | Version 6 and later. `u8` preference bits, `u8` display scale percentage (zero before version 9 or if unavailable), `u8` status bits, and `u16` desktop width, height, and display refresh rate in Hz. A zero refresh rate indicates that the backend could not report it. Version 10 appends six input bytes. Version 11 appends eight desktop preference bytes. Byte 0 is the legacy Keep Dock Visible preference. The taskbar always reserves its work area. Byte 1 selects an accent from 0 to 4. Byte 2 enables larger labels. Bytes 3 through 6 select the modifier presets for Quick Settings, notifications, the keyboard and magnifier. Byte 7 selects the dock date format (0 US, 1 Romanian, 2 UK, 3 ISO 8601) via setting 20. Version 13 extends byte 1 with accent 5, byte 2 with 90% text (2), and byte 7 with the short day and month format (4). It appends two boolean bytes for compact spacing (setting 22) and disabled shadows (setting 23). For versions 11 and 12 the compositor sends 23 bytes and substitutes 0 for unsupported options. Version 13 receives 25 bytes. |
| Middle click | 27 | Version 15 and later. `i32` content-local x and y. |
| Copy files | 28 | Version 17 and later. Same payload as File drop. Copy only, with no move or Trash action. |
| Select tab | 29 | Terminal receives a `u64` tab ID from its published list. Ignore IDs for closed tabs. |

The compositor advertises optional extensions through `SENIN_DISPLAY_VERSION` when launching native clients. Keep the existing Hello version and skip unsupported extensions if this variable is missing or too low.

The first configure accepts Hello. Present with that serial and size maps the window. On resize the server sends a new configure and may display the previous content clipped to the new bounds until it receives a matching frame. Superseded frames are discarded. Disconnecting destroys the window. The desktop sends key presses to the focused client. Pointer coordinates may be negative during a grab or when leaving the window. The current limits are 12 simultaneous connections and 2560 × 1600 pixels per surface. Named-key values and envelope limits are defined in the [Rust wire codec](../crates/senin-display/src/lib.rs).

A client using version 2 or later paints its own toolbar and window controls into the surface. The server applies window requests to the focused window on that connection. A Move request requires an active primary-button grab from the same window and starts from the original screen coordinates of that press. The server owns placement, live movement, and edge and corner resizing. Close sends the Close event so an app can present a save prompt before disconnecting.

A client using `hello_context_menu` can handle secondary-button events and the F2 named key. It can supply actions to `senin-ui::ContextMenu` and render the menu into its own surface. The file clipboard is shared between the desktop and Files within the session.

Files uses `hello_copy_drop` to receive paths when the user ends a drag from the desktop over a Files window. Files chooses the destination from the drop coordinates and performs the move using the same operations as the clipboard.

A client using `hello_clipboard` can copy and request text while focused. Native clipboard text survives the source window closing. In an X11 session, explicit native copies replace both `CLIPBOARD` and `PRIMARY`, so external apps can also paste with the middle button. External apps can subsequently replace either selection independently. Native paste reads only `CLIPBOARD`. Paste events are sent only to the requesting client while it still has focus.

Version 14 appends two unsigned bytes to the 25-byte settings payload when a session locker is available. Setting 24 controls the lock delay and setting 25 controls the suspend delay. Both accept 0 (Never), 1, 5, 10, 15, 30 or 60 minutes. Older clients receive their original payload.

Settings receives the current snapshot and subsequent updates in protocol version 6 and later. The setting identifiers 1 through 6 correspond to the light theme, reduced motion, opaque panels, high contrast, hidden desktop items, and the 24-hour clock. They accept 0 or 1 and map to preference bits 0 through 5. Version 12 uses setting 21 and preference bit 7 for Screen Reader. The server masks this bit for older clients. Identifier 7 is retired. The compositor follows output timing automatically. Status bit 0 indicates that the shell is available. Bit 1 indicates a persistence error. From version 8, status bits 2 and 3 announce resolution and refresh rate choices. Bits 4 through 7 give the remaining preview time in seconds. Preference bit 6 reports a display change error. Version 9 uses 25 percentage point scale steps from 100 through 200. Reported mode dimensions are physical pixels, while window and pointer coordinates use logical pixels.

In version 10, setting identifiers 8 through 12 control keyboard layout, key repeat, pointer speed, natural scrolling and tap-to-click. The settings event appends those five values in order and a status byte. The layout index follows `senin_display::LAYOUTS`. Speed ranges from 0 to 10 with 5 as the neutral value. The other three values are booleans. Status bits 0 through 4 indicate available controls in the same order and bit 5 indicates an input change failed. The compositor sends the original nine-byte payload to older clients.

Version 7 clients can update rectangular regions after completing a full Present for the current configure serial. Regions use window-local coordinates. They must be nonempty and fit within the configured surface. Each update preserves pixels outside its rectangle.
