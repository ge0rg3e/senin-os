# Display architecture

Senin owns a private Unix listener, client connections, window state, and an output framebuffer. The Rust `senin-display` crate encodes the native application protocol. The server validates client messages, retains committed pixel buffers, and owns placement, focus, window state, and pointer capture. Senin Files uses the same protocol as any other native client.

Senin composites the wallpaper, client windows, decorations and shell panels into one X11 output window. The EGL/OpenGL ES backend retains textures and composites them in stack order. Drivers can be supplied by Mesa or another EGL vendor. The software backend uses the same scene order and presents its RGB buffer through x11rb. X11 supplies nested output and host input. Senin owns the individual windows and receives their frames on its native socket.

The event loop polls the backend and client sockets, bounds work per connection, and redraws after scene changes. The desktop performs window hit-testing before sending input events. The shell shares geometry between its paint and hit tests, starts native apps as child processes, and can restore minimized clients.

Senin Files runs in a separate process. It draws its own interface, reads directories and thumbnails on a worker, and submits RGBA frames on the native socket. See the [wire protocol](DISPLAY_PROTOCOL.md).

Senin Terminal is a separate native client. Its PTY runs the user's shell. The terminal translates native keyboard messages into terminal input, parses the resulting byte stream, and rasterizes its text grid into RGBA frames. Separate reader and writer workers keep PTY I/O off the renderer's event loop.

Senin Editor and Senin Media are separate native clients. Editor writes UTF-8 documents with an atomic rename and checks the file contents before replacing the version it opened. Media runs FFprobe and FFmpeg as child processes and draws the current decoded frame through the native socket. FFmpeg handles audio through the guest's ALSA output when available.

The VM launcher can start Brave Origin on the session's Xorg display. Openbox manages the host-level browser and desktop windows. The native compositor continues to own the windows inside the Senin desktop. The browser receives the X11 display credentials from the session environment, and native clients receive the Senin socket.

Plymouth draws the Senin logo from the initramfs during boot. The graphical greeter draws through the Senin compositor and submits authentication responses to greetd over its Unix socket. PAM verifies the credentials and greetd starts a fresh session as the authenticated user. That session draws the desktop below a retained sign-in image and translates the image up as the desktop appears. The user's reduced-motion setting replaces the slide with a brief fade.

The dock slides out when a visible window enters its clearance area. The bottom edge can reveal it over that window. Native windows and the dock share Senin's scene. In an X11 compatibility session Senin tracks external window geometry and presents overlapping shell panels in shaped windows above those clients.

## Direct Linux display

The optional `drm-backend` feature adds a second output backend to the same compositor and display protocol. `--drm` takes an active local seat through libseat and selects a connected DRM/KMS output with a mode that fits the current surface limits. The CPU renderer writes into two XRGB8888 scanout buffers and schedules the next update when KMS completes the previous page flip.

Libinput opens input devices through the seat manager. XKB translates evdev keycodes to Senin keyboard events, and the same desktop handles pointer hit testing, window movement and focus. When the seat is deactivated, input and scanout devices are released. When it is reactivated, the backend reopens them and redraws the existing desktop. On normal exit, the backend restores the previous CRTC configuration.

Direct output currently covers one monitor, CPU composition and native Senin apps. The existing X11 backend provides accelerated EGL and X11 app compatibility. The [validation guide](TESTING.md#direct-linux-display) describes how to start a direct session.
