"""Check the headless compositor and its client without a host display."""
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
from unittest.mock import patch
from urllib.parse import quote

from wayland_browser import headless_session


def check_client(root):
    assert Path(os.environ["HOME"]) == root / "home"
    assert Path(os.environ["XDG_RUNTIME_DIR"]) == root
    assert stat.S_IMODE(root.stat().st_mode) == 0o700
    assert os.environ["XDG_SESSION_TYPE"] == "wayland"
    assert not {"DISPLAY", "XAUTHORITY", "GDK_BACKEND", "QT_QPA_PLATFORM",
                "WAYLAND_SOCKET", "SENIN_X11_APPS",
                "SENIN_X11_DISPLAY", "SENIN_LOGIN_DISPLAY", "SESSION_MANAGER",
                "SDL_VIDEODRIVER", "MOZ_ENABLE_WAYLAND", "ELECTRON_OZONE_PLATFORM_HINT"}.intersection(os.environ)
    assert Path(os.environ["SENIN_DISPLAY"]) == root / f"senin-{os.getppid()}.sock"
    assert Path(os.environ["SENIN_DISPLAY"]).is_socket()
    assert os.environ["WAYLAND_DISPLAY"] == f"wayland-senin-{os.getppid()}"
    assert (root / os.environ["WAYLAND_DISPLAY"]).is_socket()
    assert (root / "bus").is_socket()
    bus_id = subprocess.check_output([
        "dbus-send", "--session", "--print-reply=literal", "--dest=org.freedesktop.DBus",
        "/org/freedesktop/DBus", "org.freedesktop.DBus.GetId",
    ], text=True, timeout=5).strip()
    # The compositor does not propagate child exit codes.
    (root / "client-bus-id").write_text(bus_id)


def check_session(compositor):
    with tempfile.TemporaryDirectory(prefix="senin-session-") as directory:
        root = Path(directory)
        with headless_session(root) as env:
            assert env["DBUS_SESSION_BUS_ADDRESS"].startswith(f"unix:path={quote(str(root))}/bus,")
            # Exercise the compositor itself, even when the preview wrapper
            # has already sanitized its copy of the host environment.
            env.update(DISPLAY=":99", XAUTHORITY="/host/auth", GDK_BACKEND="x11",
                       QT_QPA_PLATFORM="xcb", WAYLAND_DISPLAY="host", WAYLAND_SOCKET="42",
                       SENIN_X11_APPS="1", SENIN_X11_DISPLAY=":99", SENIN_LOGIN_DISPLAY=":98",
                       SESSION_MANAGER="host", SDL_VIDEODRIVER="x11", MOZ_ENABLE_WAYLAND="0",
                       ELECTRON_OZONE_PLATFORM_HINT="x11")
            subprocess.run([compositor, "--headless", "--", sys.executable, __file__,
                            "--client", directory], env=env, check=True, timeout=15)
            bus_id = (root / "client-bus-id").read_text()
            assert bus_id
        assert not (root / "bus").exists()
        return bus_id


if __name__ == "__main__":
    if sys.argv[1:2] == ["--client"]:
        check_client(Path(sys.argv[2]))
    else:
        binary = sys.argv[1] if len(sys.argv) > 1 else "target/debug/senin-compositor"
        with patch.dict(os.environ, DISPLAY=":99", XAUTHORITY="/host/auth",
                        GDK_BACKEND="x11", QT_QPA_PLATFORM="xcb",
                        WAYLAND_DISPLAY="host", WAYLAND_SOCKET="42", SENIN_X11_APPS="1",
                        SENIN_X11_DISPLAY=":99", SESSION_MANAGER="host",
                        DBUS_SESSION_BUS_ADDRESS="unix:path=/host/bus"):
            first = check_session(binary)
            second = check_session(binary)
            assert first != second
        print("PASS private headless sessions and client environment")
