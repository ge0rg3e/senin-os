# Display architecture

Senin owns a private Unix listener, client connections, window state, and an output framebuffer. The Rust `senin-display` crate encodes the native application protocol. The server validates client messages, retains committed pixel buffers, and owns placement, focus, window state, and pointer capture. Senin Files uses the same protocol as any other native client.

Senin composites the wallpaper, client windows, decorations and shell panels into one X11 output window. The EGL/OpenGL ES backend retains textures and composites them in stack order. Drivers can be supplied by Mesa or another EGL vendor. The software backend uses the same scene order and presents its RGB buffer through x11rb. X11 supplies nested output and host input. Senin owns the individual windows and receives their frames on its native socket.

The event loop polls the backend and client sockets, bounds work per connection, and redraws after scene changes. The desktop performs window hit-testing before sending input events. The shell shares geometry between its paint and hit tests, starts native apps as child processes, and can restore minimized clients.

Senin Files runs in a separate process. It draws its own interface, reads directories and thumbnails on a worker, and submits RGBA frames on the native socket. See the [wire protocol](DISPLAY_PROTOCOL.md).

Senin Terminal is a separate native client. Its PTY runs the user's shell. The terminal translates native keyboard messages into terminal input, parses the resulting byte stream, and rasterizes its text grid into RGBA frames. Separate reader and writer workers keep PTY I/O off the renderer's event loop.

Senin Editor and Senin Media are separate native clients. Editor writes UTF-8 documents with an atomic rename and checks the file contents before replacing the version it opened. Media runs FFprobe and FFmpeg as child processes and draws the current decoded frame through the native socket. FFmpeg handles audio through the guest's ALSA output when available.

The VM launcher can start Brave Origin on the session's Xorg display. Openbox manages the host-level browser and desktop windows. The native compositor continues to own the windows inside the Senin desktop. Senin prepares cutouts in the undecorated desktop frame for every mapped external window, even while the external window is on top. This keeps its pixels visible and clickable as Openbox raises the desktop. The external frame and its cutout share the same radius. Senin reads the top frame extent to distinguish system title bars (12 px radius) from compact or client-drawn bars (8 px). Maximized and fullscreen frames have square corners. The X11 root retains the wallpaper behind moving frames. The compositor keeps its full drawing surface intact while the clipping region moves. The browser receives the X11 display credentials from the session environment, and native clients receive the Senin socket.

Plymouth draws the Senin logo from the initramfs during boot. The graphical greeter draws through the Senin compositor and submits authentication responses to greetd over its Unix socket. PAM verifies the credentials and greetd starts a fresh session as the authenticated user. On installed systems, the greetd PAM stack starts senin-display.service for the greeter. Xorg owns tty7 across sign-in, and PAM supplies the VT number to logind. The greeter paints a fresh image without input text into the root background before disconnecting. The desktop uses this background until its first frame, then slides the sign-in image up over 440 ms. Logging out stops Xorg and removes its runtime authorization files. The next greeter starts with a fresh server and cookie. The live ISO uses startx for autologin. The user's reduced-motion setting replaces the slide with a brief fade.

The taskbar reserves the lower edge of the desktop. Senin uses each panel's alpha mask for both the desktop cutout and the X11 overlay so transparent corners expose the underlying application. When a native window moves above an external client, a temporary X11 window moves the cached pixels and their rounded mask together. X Composite retains obscured client frames for immediate repaint.

Native windows animate from the first client buffer and retain only the last surface after disconnect. X11 clients keep their logical size. For an active external frame, the compatibility monitor uses XRender to scale a named Composite pixmap in a temporary input-transparent window. That window sits below the client between transitions so Xorg can expose the retained image immediately on unmap. Reduced Motion bypasses both effects.

## Direct Linux display

The optional `drm-backend` feature adds a second output backend to the same compositor and display protocol. `--drm` takes an active local seat through libseat and selects a connected DRM/KMS output with a mode that fits the current surface limits. The CPU renderer writes into two XRGB8888 scanout buffers and schedules the next update when KMS completes the previous page flip.

Libinput opens input devices through the seat manager. XKB translates evdev keycodes to Senin keyboard events, and the same desktop handles pointer hit testing, window movement and focus. When the seat is deactivated, input and scanout devices are released. When it is reactivated, the backend reopens them and redraws the existing desktop. On normal exit, the backend restores the previous CRTC configuration.

Direct output currently covers one monitor, CPU composition and native Senin apps. The existing X11 backend provides accelerated EGL and X11 app compatibility. The [validation guide](TESTING.md#direct-linux-display) describes how to start a direct session.
