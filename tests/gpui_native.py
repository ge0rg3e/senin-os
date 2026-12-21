"""Exercise a rebuilt OpenPeripherals in an isolated Senin desktop."""
import os
import subprocess
import tempfile
from pathlib import Path

from nested import capture, drag, mouse, run, server, until


def test_native_gpui(runtime):
    with server(runtime, home=runtime, desktop=True) as (_, address, window):
        clients = run("xprop", "-root", "_NET_CLIENT_LIST")
        env = dict(os.environ, HOME=str(runtime), XDG_RUNTIME_DIR=str(runtime),
                   SENIN_DISPLAY=str(address))
        with subprocess.Popen(["tools/gpui/openperipherals"], env=env) as app:
            try:
                def pixel(x, y, color):
                    assert app.poll() is None, "GPUI exited early"
                    width, height, pixels = capture(window)
                    assert (width, height) == (1200, 800)
                    return pixels[y * width + x] == color

                until(lambda: pixel(400, 65, 0x303030), "OpenPeripherals Home tab")
                variables = Path(f"/proc/{app.pid}/environ").read_bytes().split(b"\0")
                assert b"SENIN_DISPLAY=" + bytes(address) in variables
                assert not any(v.startswith((b"DISPLAY=", b"WAYLAND_DISPLAY=", b"WAYLAND_SOCKET="))
                               for v in variables)
                assert clients == run("xprop", "-root", "_NET_CLIENT_LIST")

                # Drag the left edge back and forth while the opposite edge
                # stays fixed. Old frames previously left a gray strip here.
                mouse(window, 182, 180, "mousedown", "1")
                try:
                    for x in [142, 92, 42, 62, 142, 242, 302, 262, 162, 82] * 2:
                        mouse(window, x, 180)
                        assert pixel(1068, 75, 0x171717), "unpainted right edge during resize"
                    until(lambda: pixel(300, 65, 0x303030), "wider layout while dragging")
                    mouse(window, 282, 180)
                    until(lambda: pixel(500, 65, 0x303030), "narrower layout while dragging")
                    mouse(window, 182, 180)
                finally:
                    run("xdotool", "mouseup", "1")
                until(lambda: pixel(400, 65, 0x303030), "final layout after release")

                # The close button repaints only a small part of the title bar.
                mouse(window, 1043, 75)
                until(lambda: pixel(1032, 75, 0xCD414E), "close button hover")
                mouse(window, 658, 75)
                until(lambda: pixel(1032, 75, 0x171717), "close button hover cleared")
                mouse(window, 658, 75, "click", "1")
                until(lambda: pixel(640, 64, 0x303030), "Settings tab selected")
                mouse(window, 1004, 75, "click", "1")
                until(lambda: pixel(460, 19, 0x303030) and pixel(30, 95, 0x101010),
                      "maximized Settings page")
                mouse(window, 1124, 30, "click", "1")
                until(lambda: pixel(640, 64, 0x303030), "floating window restored")
                drag(window, 785, 74, 55, 43)
                until(lambda: pixel(695, 107, 0x303030) and not pixel(640, 64, 0x303030),
                      "native move with unchanged contents")
                mouse(window, 1055, 460, "click", "1")  # Settings > Quit
                assert app.wait(timeout=10) == 0
            finally:
                if app.poll() is None:
                    app.terminate()
                    app.wait(timeout=5)
    print("PASS GPUI over SENIN_DISPLAY, live resize, hover, navigation, maximize, restore, move and quit")


def test_native_entry(runtime):
    """Launch a registered build with legacy app support disabled."""
    name = "openperipherals-gpui"
    data = runtime / ".local/share"
    entry = data / "applications" / f"{name}.desktop"
    entry.parent.mkdir(parents=True)
    icon = runtime / "icon.png"
    run("ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=0xec1276:s=40x40,format=rgb24",
        "-frames:v", "1", "-threads", "1", str(icon))
    entry.write_text("[Desktop Entry]\nType=Application\nName=OpenPeripherals\n"
                     f"Icon={icon}\nExec={name}\n")
    env = dict(os.environ, HOME=str(runtime), XDG_DATA_HOME=str(data),
               XDG_CONFIG_HOME=str(runtime / ".config"))
    subprocess.run(["tools/gpui/register.py", name], env=env, check=True)
    with server(runtime, home=runtime, desktop=True) as (_, address, window):
        clients = run("xprop", "-root", "_NET_CLIENT_LIST")
        until(lambda: capture(window)[2][0] != 0, "Senin desktop")
        run("xdotool", "key", "ctrl+shift+space")
        run("xdotool", "type", "openperipherals")
        run("xdotool", "key", "Return")
        until(lambda: capture(window)[2][65 * 1200 + 400] == 0x303030, "native menu launch")
        assert clients == run("xprop", "-root", "_NET_CLIENT_LIST")
        until(lambda: list(capture(window)[2][-44 * 1200:]).count(0xEC1276) > 200,
              "native taskbar icon from desktop entry")
        mouse(window, 658, 75, "click", "1")
        until(lambda: capture(window)[2][64 * 1200 + 640] == 0x303030, "Settings")
        mouse(window, 1000, 417, "click", "1")
        until(lambda: capture(window)[2][64 * 1200 + 640] != 0x303030, "native window closed")
    print("PASS native desktop launch and taskbar icon")


if __name__ == "__main__":
    for key in ("SENIN_X11_APPS", "SENIN_DISPLAY", "XDG_CURRENT_DESKTOP"):
        os.environ.pop(key, None)
    with tempfile.TemporaryDirectory() as name:
        test_native_entry(Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_native_gpui(Path(name))
