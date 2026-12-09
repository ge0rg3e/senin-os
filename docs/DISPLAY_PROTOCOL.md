# Senin native display protocol

`SENIN_DISPLAY` contains the absolute path to the display server's Unix stream socket. Each connection owns one window. Messages have a one-byte opcode and a little-endian `u32` payload length. Multi-byte payload fields also use little-endian order.

| Client request | Opcode | Payload |
| --- | ---: | --- |
| Hello | 1 | `u32` protocol version. Send first. Version 1 uses server decorations, version 2 adds client decorations, version 3 adds context menu input, version 4 adds desktop file drops, and version 5 adds the text clipboard. |
| Title | 2 | 1 to 256 bytes of UTF-8 |
| Present | 3 | `u32` configure serial followed by exactly `width × height × 4` bytes of row-major RGBA8 pixels. The server treats client content as opaque. |
| Window | 4 | Version 2 and later. One byte for Move (1), Minimize (2), Toggle maximize (3) or Close (4). |
| Copy text | 5 | Version 5 and later. 1 byte to 1 MiB of UTF-8. |
| Paste text | 6 | Version 5 and later. Empty. Requests the current clipboard text. |

| Server event | Opcode | Payload |
| --- | ---: | --- |
| Configure | 16 | `u32` serial, `u32` width, `u32` height |
| Focus | 17 | `u8` focused flag |
| Pointer motion | 18 | `i32` content-local x and y |
| Primary button | 19 | `i32` content-local x and y, `u8` pressed flag |
| Scroll | 20 | `i32` lines, positive upwards |
| Key | 21 | `u32` Unicode scalar or named-key code, then `u8` modifier bits in Shift, Ctrl, Alt, Logo order |
| Close | 22 | Empty. The client closes its connection when ready. |
| Context menu | 23 | Version 3 and later. `i32` content-local x and y where the secondary button was pressed. |
| Desktop file drop | 24 | Version 4 and later. `i32` content-local x and y followed by one or more absolute Unix paths separated by NUL, up to 64 KiB including coordinates. |
| Clipboard text | 25 | Version 5 and later. Up to 1 MiB of UTF-8. |

The first configure accepts Hello. Present with that serial and size maps the window. On resize the server sends a new configure and may display the previous content clipped to the new bounds until it receives a matching frame. Superseded frames are discarded. Disconnecting destroys the window. The desktop sends key presses to the focused client. Pointer coordinates may be negative during a grab or when leaving the window. The current limits are 12 simultaneous connections and 2560 × 1600 pixels per surface. Named-key values and envelope limits are defined in the [Rust wire codec](../crates/senin-display/src/lib.rs).

A client using version 2 or later paints its own toolbar and window controls into the surface. The server applies window requests to the focused window on that connection. A Move request requires an active primary-button grab from the same window and starts from the original screen coordinates of that press. The server owns placement, live movement, and edge and corner resizing. Close sends the Close event so an app can present a save prompt before disconnecting.

A client using `hello_context_menu` can handle secondary-button events and the F2 named key. It can supply actions to `senin-ui::ContextMenu` and render the menu into its own surface. The file clipboard is shared between the desktop and Files within the session.

Files uses `hello_file_drop` to receive paths when the user ends a drag from the desktop over a Files window. Files chooses the destination from the drop coordinates and performs the move using the same operations as the clipboard.

A client using `hello_clipboard` can copy and request text while focused. Text copied from a native client remains available for the session after the window closes. In the packaged desktop, the server exchanges text with the X11 `CLIPBOARD` selection. Paste events are sent only to the client that requested them while it still has focus.
