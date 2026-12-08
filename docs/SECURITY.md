# Session boundaries

Start Senin as the logged-in user. The server checks that `XDG_RUNTIME_DIR` is absolute, owned by that user and mode 0700 before binding a Unix socket. It removes the socket on normal shutdown. The current trust boundary is the login user.

Message lengths, versions and configured pixel dimensions are checked before frames are accepted. Connections, queued output and the amount read per turn are bounded. The server disconnects clients with invalid messages and clients that fail to send Hello within the startup deadline. Clients own only the window on their own connection. Keyboard events go to the focused native window, and pointer capture starts from host input.

The native client launcher passes arguments directly and gives children the Senin socket address. The host X11 session remains responsible for protecting input outside the preview. Direct device access, session locking, application sandbox integration and a production security review remain future work.
