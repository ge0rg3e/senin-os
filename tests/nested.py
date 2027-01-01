"""Exercise Senin's native socket and actual output pixels in Xvfb with Openbox."""
import os
import pathlib
import re
import shlex
import signal
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import time
from contextlib import contextmanager

SERVER = pathlib.Path("target/debug/senin-compositor").resolve()
WALLPAPER = pathlib.Path("distro/common/background.png").resolve()


def run(*args):
    return subprocess.check_output(args, stderr=subprocess.DEVNULL)


def until(probe, description, timeout=25):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            if result := probe():
                return result
        except subprocess.CalledProcessError:
            pass
        time.sleep(0.06)
    raise AssertionError(f"Timed out waiting for {description}")


def capture(window):
    data = run("xwd", "-silent", "-id", window)
    header = struct.unpack_from(">25I", data)
    width, height = header[4:6]
    assert header[11] == 32 and header[12] == width * 4
    pixels = bytearray(memoryview(data)[header[0] + header[19] * 12:])
    # XImage stores 24-bit RGB in 32-bit words. EGL can fill the unused byte.
    padding = 3 if sys.byteorder == "little" else 0
    pixels[padding::4] = bytes(width * height)
    return width, height, memoryview(pixels).cast("I")


def bounds(window, color):
    width, height, pixels = capture(window)
    left, top, right, bottom = width, height, -1, -1
    packed = struct.pack("=I", color)
    for y in range(height):
        row = pixels[y * width:(y + 1) * width].tobytes()
        first = row.find(packed)
        while first >= 0 and first % 4:
            first = row.find(packed, first + 1)
        if first >= 0:
            last = row.rfind(packed)
            while last % 4:
                last = row.rfind(packed, 0, last + 3)
            left, right = min(left, first // 4), max(right, last // 4)
            top, bottom = min(top, y), y
    return (left, top, right, bottom) if right >= 0 else None


def icon_pixel(pixels, index):
    color = pixels[index]
    red, green, blue = (color >> 16) & 255, (color >> 8) & 255, color & 255
    return (red > 190 and green > 190 and blue > 190) or (blue > 190 and blue - red > 60)


def mouse(window, x, y, *action):
    run("xdotool", "mousemove", "--window", window, str(x), str(y), *action)


def drag(window, x, y, dx, dy):
    mouse(window, x, y, "mousedown", "1")
    time.sleep(0.08)
    run("xdotool", "mousemove_relative", "--", str(dx), str(dy))
    time.sleep(0.08)
    run("xdotool", "mouseup", "1")


@contextmanager
def server(runtime, *args, home=None, x11_apps=False, desktop=False):
    if desktop:
        wallpaper = runtime / "desktop-wallpaper.jpg"
        if not wallpaper.exists():
            run("ffmpeg", "-v", "error", "-i", str(WALLPAPER), "-vf", "scale=960:-2",
                "-frames:v", "1", "-threads", "1", str(wallpaper))
        args += ("--desktop", wallpaper)
    env = dict(os.environ, XDG_RUNTIME_DIR=str(runtime))
    if home:
        env.update(HOME=str(home), XDG_CONFIG_HOME=str(home / ".config"),
                   XDG_CACHE_HOME=str(home / ".cache"),
                   XDG_STATE_HOME=str(home / ".local" / "state"),
                   XDG_DATA_HOME=str(home / ".local" / "share"))
    if x11_apps:
        env["SENIN_X11_APPS"] = "1"
    with subprocess.Popen([SERVER, *args], env=env, stdout=subprocess.PIPE, text=True) as process:
        try:
            address = until(lambda: next(iter(runtime.glob("senin-*.sock")), None), "native socket", timeout=40)
            window = until(lambda: run("xdotool", "search", "--onlyvisible", "--name",
                                       "^Senin Desktop$").decode().split()[0], "host window", timeout=45)
            assert process.stdout.readline().strip() == f"SENIN_DISPLAY={address}"
            if expected := os.environ.get("SENIN_EXPECT_RENDERER"):
                renderer = address.with_suffix(".renderer").read_text().strip()
                assert renderer.startswith(expected), renderer
            run("xdotool", "windowactivate", "--sync", window)
            yield process, address, window
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()


class Client:
    def __init__(self, path):
        self.socket = socket.socket(socket.AF_UNIX)
        self.socket.settimeout(8)
        self.socket.connect(str(path))

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.socket.close()

    def send(self, tag, body):
        self.socket.sendall(struct.pack("<BI", tag, len(body)) + body)

    def event(self, expected):
        with self.socket.makefile("rb", buffering=0) as stream:
            while True:
                header = read_exact(stream, 5)
                tag, length = struct.unpack("<BI", header)
                payload = read_exact(stream, length)
                if tag == expected:
                    return payload

    def frame(self, rgba):
        serial, width, height = struct.unpack("<III", self.event(16))
        self.send(3, struct.pack("<I", serial) + rgba * (width * height))
        return width, height


def read_exact(stream, count):
    data = bytearray()
    while len(data) < count:
        part = stream.read(count - len(data))
        if not part:
            raise AssertionError("Unexpected end of native stream")
        data.extend(part)
    return bytes(data)


def test_protocol(runtime):
    rgba = bytes([222, 110, 70, 255])
    color = 0xDE6E46
    with server(runtime) as (process, address, window):
        until(lambda: capture(window)[2][0] == 0x171C25, "empty scene")
        with Client(address) as invalid:
            invalid.socket.sendall(struct.pack("<BI", 3, 0xFFFFFFFF))
            assert invalid.socket.recv(1) == b""
        with Client(address) as client:
            client.send(1, struct.pack("<I", 1))
            client.send(2, "Probe".encode())
            client.frame(rgba)
            x, y, right, bottom = until(lambda: bounds(window, color), "native client pixels")
            mouse(window, x + 120, y + 100, "click", "1")
            run("xdotool", "key", "shift+s")
            assert struct.unpack("<IB", client.event(21)) == (ord("S"), 1)
            mouse(window, x + 120, y - 15, "mousedown", "1")
            run("xdotool", "mousemove_relative", "48", "32")
            until(lambda: bounds(window, color) == (x + 48, y + 32, right + 48, bottom + 32),
                  "translated client pixels while dragging")
            run("xdotool", "mousemove_relative", "48", "40")
            moved = (x + 96, y + 72, right + 96, bottom + 72)
            until(lambda: bounds(window, color) == moved, "latest position before releasing the drag")
            run("xdotool", "mouseup", "1")
            x, y, right, bottom = moved
            drag(window, x + 120, y - 42, 0, 64)
            client.frame(rgba)
            floating = (x, y + 64, right, bottom)
            until(lambda: bounds(window, color) == floating, "top-edge resize with the bottom edge anchored")
            width, height, _ = capture(window)
            mouse(window, right - 54, floating[1] - 15, "click", "1")
            client.frame(rgba)
            until(lambda: bounds(window, color) == (1, 44, width - 2, height - 2), "maximized client")
            mouse(window, width - 60, 19, "click", "1")
            client.frame(rgba)
            until(lambda: bounds(window, color) == floating, "restored floating geometry")
            run("xdotool", "key", "F11")
            client.frame(rgba)
            until(lambda: bounds(window, color) == (0, 0, width - 1, height - 1), "fullscreen client")
            run("xdotool", "key", "F11")
            client.frame(rgba)
            until(lambda: bounds(window, color) == floating, "restored fullscreen geometry")
            mouse(window, right - 18, floating[1] - 15, "click", "1")
            assert client.event(22) == b""
        until(lambda: bounds(window, color) is None, "background after client disconnect")
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0
        assert not address.exists()
    subprocess.run([SERVER, "--session", "--", "/bin/true"],
                   env=dict(os.environ, XDG_RUNTIME_DIR=str(runtime)), check=True, timeout=8)
    assert not list(runtime.glob("senin-*.sock"))
    print("PASS: native protocol, invalid message, pixels, focus, keyboard, drag, resize, maximize, fullscreen, restore, close, socket cleanup")


def test_present_region(runtime):
    base = 0xDE6E46
    update = 0x3B92DF
    with server(runtime) as (process, address, window):
        with Client(address) as client:
            client.send(1, struct.pack("<I", 7))
            serial, width, height = struct.unpack("<III", client.event(16))
            client.send(3, struct.pack("<I", serial) + bytes.fromhex("de6e46ff") * (width * height))
            left, top, right, bottom = until(lambda: bounds(window, base), "version 7 full buffer")
            # Senin clips a one-pixel outline inside client-decorated windows.
            # Region coordinates are relative to the original surface origin.
            assert (right - left + 1, bottom - top + 1) == (width - 2, height - 2)
            x, y = left - 1, top - 1
            # The curved outline blends into both the background and the
            # client. A binary clip would give a single jump on each row.
            stride, _, pixels = capture(window)
            for row, low, high in [(y, 0x17, 0x40), (y + 1, 0x40, 0xDE)]:
                reds = [pixels[row * stride + x + dx] >> 16 for dx in range(13, 17)]
                assert low < reds[0] < reds[1] < reds[2] < reds[3] < high, reds
            client.send(8, struct.pack("<I4H", serial, 24, 30, 20, 12) + bytes.fromhex("3b92dfff") * 240)
            until(lambda: bounds(window, update) == (x + 24, y + 30, x + 43, y + 41),
                  "region presented at its window-local coordinates")
            width, _, pixels = capture(window)
            assert pixels[(y + 30) * width + x + 23] == base
            client.send(8, struct.pack("<I4H", serial, 65535, 0, 1, 1) + bytes(4))
            until(lambda: bounds(window, base) is None, "out-of-bounds region rejected")
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: regional presentation uses local coordinates and preserves surrounding pixels")


def test_text_clipboard(runtime):
    text = "Bună, Senin!\nClipboard corect.".encode()
    with server(runtime) as (process, address, _):
        with Client(address) as sender:
            sender.send(1, struct.pack("<I", 5))
            sender.frame(bytes([222, 110, 70, 255]))
            assert sender.event(17) == b"\x01"
            sender.send(5, text)
            sender.send(6, b"")
            assert sender.event(25) == text
            with Client(address) as other:
                other.send(1, struct.pack("<I", 5))
                other.frame(bytes([92, 163, 72, 255]))
                assert other.event(17) == b"\x01"
                assert sender.event(17) == b"\x00"
                sender.send(5, b"Unfocused request")
                other.send(6, b"")
                assert other.event(25) == text
        with Client(address) as reader:
            reader.send(1, struct.pack("<I", 5))
            reader.frame(bytes([92, 163, 72, 255]))
            assert reader.event(17) == b"\x01"
            reader.send(6, b"")
            assert reader.event(25) == text
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: native text clipboard respects focus and outlives its source window")


def test_desktop_thumbnails(runtime):
    home = runtime / "thumbnails-home"
    desktop = home / "Desktop"
    desktop.mkdir(parents=True)

    def photo(color):
        run("ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"color={color}:s=120x180",
            "-threads", "1", "-frames:v", "1", "-y", str(desktop / "Image.png"))

    run("ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=red:s=240x120:d=1",
        "-c:v", "mpeg4", str(desktop / "Clip.mp4"))
    photo("lime")
    (desktop / "Broken.png").write_bytes(b"invalid")
    recent = home / ".local/state/senin/recent"
    recent.mkdir(parents=True)
    (recent / "0123456789abcdef").write_bytes(os.fsencode(desktop / "Clip.mp4"))
    with server(runtime, home=home, desktop=True) as (process, _, window):
        width, height, pixels = capture(window)
        until(lambda: capture(window)[2][134 * width + 80] >> 16 > 240, "video thumbnail")
        until(lambda: capture(window)[2][225 * width + 80] & 0xff00 > 0xf000, "image thumbnail")
        photo("blue")
        # The temporary PNG icon also has bright blue pixels. Wait for the
        # solid blue photo before closing the session and checking its cache.
        def replaced():
            pixel = capture(window)[2][225 * width + 80]
            return pixel & 255 > 240 and pixel >> 8 < 10
        until(replaced, "image replaced")
        pixels = capture(window)[2]
        assert pixels[(height-24)*width + 4] == pixels[(height-24)*width + width-4] == 0x151618
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0

    # Restart with empty RAM caches. Both desktop and Start should use the
    # stored frames without rewriting them when the menu opens again.
    cache = home / ".cache/senin/thumbnails/v1"
    def stamps():
        return {p: p.stat().st_mtime_ns for p in cache.glob("*/*.rgba")}
    before = stamps()
    assert len(before) == 2
    restart = runtime / "warm"
    restart.mkdir(mode=0o700)
    with server(restart, home=home, desktop=True) as (_, _, window):
        until(lambda: capture(window)[2][134 * width + 80] >> 16 > 240, "cached desktop video")
        for _ in range(2):
            run("xdotool", "key", "Super_L")
            x, y = (width-548)//2 + 39, height-44-447+252
            until(lambda: capture(window)[2][y*width+x] >> 16 > 240, "cached Start video")
            run("xdotool", "key", "Escape")
            until(lambda: capture(window)[2][y*width+x] >> 16 < 240, "closed Start menu")
        assert stamps() == before


def wait_for_editor(window):
    # The orange Editor icon appears in its title bar after the document loads.
    height = capture(window)[1]
    until(lambda: (icon := bounds(window, 0xFDB452)) and icon[1] < height - 44,
          "text file opened directly in Editor")


def test_files(runtime):
    home = runtime / "home"
    home.mkdir()
    note = home / "note.txt"
    note.write_text("Original note\n")
    with server(runtime, home=home, desktop=True) as (process, address, window):
        until(lambda: capture(window)[2][0] != 0, "wallpaper")
        width, height, pixels = capture(window)
        start_x = width // 2 - 66
        assert any(pixels[y * width + x] == 0xFFFFFF
                   for y in range(height - 34, height - 14) for x in range(start_x - 10, start_x + 10))
        mouse(window, start_x, height - 24, "click", "1")
        run("xdotool", "type", "files")
        run("xdotool", "key", "Return")
        until(lambda: (match := bounds(window, 0x232426)) and match[3] - match[1] > 400,
              "Files launched through the application menu")
        dock_x = width // 2 + 22
        indicator = (height - 5) * width + dock_x
        until(lambda: capture(window)[2][indicator] != pixels[indicator],
              "running indicator below the Files icon")
        run("xdotool", "key", "ctrl+shift+n")
        run("xdotool", "type", "native-folder")
        run("xdotool", "key", "Return")
        until(lambda: (home / "native-folder").is_dir(), "folder created by native Files")
        probe_x, probe_y = width * 3 // 5, height // 2
        assert capture(window)[2][probe_y * width + probe_x] != pixels[probe_y * width + probe_x]
        left = (width - 849) * 3 // 5
        top = (height - 44 - 557) // 3
        mouse(window, left + 751, top + 22, "click", "1")
        until(lambda: capture(window)[2][probe_y * width + probe_x] == pixels[probe_y * width + probe_x],
              "Files minimized")
        mouse(window, dock_x, height - 24, "click", "1")
        until(lambda: capture(window)[2][probe_y * width + probe_x] != pixels[probe_y * width + probe_x],
              "Files restored with the taskbar")
        run("xdotool", "key", "Right", "Right", "Return")
        wait_for_editor(window)
        run("xdotool", "key", "ctrl+a")
        run("xdotool", "type", "Edited from Files")
        run("xdotool", "key", "ctrl+s")
        until(lambda: note.read_text() != "Original note\n", "save file opened from Files")
        assert note.read_text() == "Edited from Files", repr(note.read_text())
        run("xdotool", "key", "alt+F4")
        # Openbox takes Alt+F4 for the nested host window.
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: Senin Files, folder creation, minimize, task switching, open in Editor, save, host shutdown")


def test_desktop_items(runtime):
    home = runtime / "desktop-items-home"
    home.mkdir()
    folder = home / "Desktop" / "Projects"
    with server(runtime, home=home, desktop=True) as (process, address, window):
        until(lambda: capture(window)[2][0] != 0, "desktop wallpaper")
        folder.mkdir(parents=True)
        (folder / "inside.txt").write_text("In Projects\n")
        (folder.parent / "Notes.txt").write_text("Desktop note\n")
        width, height, _ = capture(window)
        until(lambda: capture(window)[2][84 * width + 74] == 0x4BABF2,
              "new Desktop folder appears in the left grid")
        until(lambda: capture(window)[2][170 * width + 74] >> 16 > 210,
              "new Desktop file appears in the left grid")
        mouse(window, 70, 80, "click", "--repeat", "2", "--delay", "75", "1")
        left, top = (width - 849) * 3 // 5, (height - 44 - 557) // 3
        def projects_visible():
            _, _, pixels = capture(window)
            return any(pixels[y * width + x] == 0xEFEFEF
                       for y in range(top + 128, top + 175)
                       for x in range(left + 230, left + 286))

        until(projects_visible, "Files opened the Desktop folder")
        run("xdotool", "key", "ctrl+shift+n")
        run("xdotool", "type", "desktop-test")
        run("xdotool", "key", "Return")
        until(lambda: (folder / "desktop-test").is_dir(), "new folder created inside Projects")
        mouse(window, left + 822, top + 22, "click", "1")
        until(lambda: capture(window)[2][(top + 180) * width + left + 10] != 0x232426, "Files closed")
        mouse(window, 74, 170, "click", "1")
        run("xdotool", "key", "Return")
        wait_for_editor(window)
        run("xdotool", "key", "ctrl+a")
        run("xdotool", "type", "Edited from Desktop")
        run("xdotool", "key", "ctrl+s")
        until(lambda: (folder.parent / "Notes.txt").read_text() == "Edited from Desktop",
              "save the Desktop file directly from Editor")
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: live Desktop items, opening folders with double-click and files with Enter")


def test_desktop_selection(runtime):
    home = runtime / "desktop-selection-home"
    desktop = home / "Desktop"
    folder = desktop / "Archive"
    folder.mkdir(parents=True)
    names = ("First.txt", "Second.txt")
    for name in names:
        (desktop / name).write_text(name)

    with server(runtime, home=home, desktop=True) as (process, address, window):
        width, _, _ = capture(window)
        edge = 175 * width + 153
        inside = 175 * width + 142
        until(lambda: icon_pixel(capture(window)[2], 258 * width + 74), "both desktop files")
        wallpaper = capture(window)[2][inside]
        mouse(window, 153, 145, "mousedown", "1")
        mouse(window, 30, 285)
        until(lambda: capture(window)[2][edge] == 0x8EC5FF, "desktop selection outline while dragging")
        assert capture(window)[2][inside] != wallpaper, "selection tints the wallpaper"
        run("xdotool", "mouseup", "1")
        until(lambda: capture(window)[2][edge] != 0x8EC5FF, "selection outline removed on release")
        run("xdotool", "key", "ctrl+x")
        clipboard = address.with_suffix(".files-clipboard")
        until(lambda: clipboard.is_file() and all(name.encode() in clipboard.read_bytes()
                                                  for name in names), "both files cut")
        mouse(window, 70, 80, "click", "1")
        run("xdotool", "key", "Return")
        until(lambda: bounds(window, 0x232426), "destination opened in Files")
        run("xdotool", "key", "ctrl+v")
        until(lambda: all((folder / name).is_file() for name in names), "both files moved to Files")
        assert all(not (desktop / name).exists() for name in names)
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: desktop selection rectangle and moving two selected files into Files")


def test_files_multi_selection(runtime):
    home = runtime / "files-multi-home"
    documents = home / "Documents"
    destination = documents / "Destination"
    destination.mkdir(parents=True)
    (home / "Desktop").mkdir()
    expected = {"Destination", "a.txt", "b.txt", "c.txt", "d.txt"}
    for name in ("a.txt", "b.txt", "c.txt", "d.txt"):
        (documents / name).write_text(name + "\n")
    with server(runtime, home=home, desktop=True) as (process, address, window):
        env = dict(os.environ, HOME=str(home), SENIN_DISPLAY=str(address),
                   XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(home / ".config"))
        width, height, _ = capture(window)
        left, top = (width - 849) * 3 // 5, (height - 44 - 557) // 3
        files = subprocess.Popen([SERVER.with_name("senin-files"), documents], env=env)
        try:
            def selected():
                pixels = capture(window)[2]
                return tuple(pixels[(top + 101) * width + left + 206 + col * 128] == 0x363027
                             for col in range(5))

            def rendered(col):
                pixels = capture(window)[2]
                return any(icon_pixel(pixels, (top + y) * width + left + x)
                           for y in range(96, 190, 4)
                           for x in range(253 + col * 128 - 25, 253 + col * 128 + 25, 4))

            def click(col, modifier=None):
                x, y = left + 253 + col * 128, top + 133
                if modifier:
                    run("xdotool", "keydown", modifier)
                mouse(window, x, y, "click", "1")
                if modifier:
                    run("xdotool", "keyup", modifier)

            def clipboard():
                path = address.with_suffix(".files-clipboard")
                if not path.is_file():
                    return None
                data = path.read_bytes()
                return (data[0], data[1:].split(b"\0")) if data else None

            until(lambda: capture(window)[2][(top + 298) * width + left + 80] == 0x232426,
                  "Files window")
            until(lambda: all(rendered(col) for col in range(5)), "Files entries")
            click(1)
            until(lambda: selected() == (False, True, False, False, False), "click selection")
            run("xdotool", "keydown", "Shift_L")
            mouse(window, left + 253 + 3 * 128, top + 133, "click", "1")
            run("xdotool", "keyup", "Shift_L")
            until(lambda: selected() == (False, True, True, True, False), "Shift-click range selection")
            click(2, "Control_L")
            until(lambda: selected() == (False, True, False, True, False), "Ctrl-click toggle selection")
            run("xdotool", "key", "ctrl+a")
            until(lambda: selected() == (True,) * 5, "Ctrl+A selection")
            run("xdotool", "key", "ctrl+c")
            until(lambda: (state := clipboard()) is not None and state[0] == 0, "copied selection")
            _, paths = clipboard()
            assert {pathlib.Path(os.fsdecode(path)).name for path in paths} == expected

            click(1)
            until(lambda: selected() == (False, True, False, False, False), "plain click collapses selection")
            click(2, "Control_L")
            until(lambda: selected() == (False, True, True, False, False), "two files selected for cut")
            run("xdotool", "key", "ctrl+x")
            until(lambda: (state := clipboard()) is not None and state[0] == 1, "cut selection")
            _, paths = clipboard()
            assert {pathlib.Path(os.fsdecode(path)).name for path in paths} == {"a.txt", "b.txt"}

            mouse(window, left + 253, top + 133, "click", "--repeat", "2", "--delay", "75", "1")
            until(lambda: not any(rendered(col) for col in range(2, 5)), "destination folder shown")
            run("xdotool", "key", "ctrl+v")
            until(lambda: (destination / "a.txt").is_file() and (destination / "b.txt").is_file(),
                  "two files pasted together")
            assert not (documents / "a.txt").exists() and not (documents / "b.txt").exists()
            assert (destination / "a.txt").read_text() == "a.txt\n"

            run("xdotool", "key", "alt+Left")
            until(lambda: all(rendered(col) for col in range(3))
                  and not any(rendered(col) for col in range(3, 5)), "Files refreshed after paste")
            mouse(window, left + 500, top + 300, "click", "9")
            until(lambda: rendered(0) and rendered(1) and not rendered(2), "Files mouse forward")
            mouse(window, left + 500, top + 300, "click", "8")
            until(lambda: rendered(2), "Files mouse back")
            mouse(window, left + 500, top + 300, "mousedown", "1")
            mouse(window, left + 320, top + 100)
            time.sleep(0.15)
            run("xdotool", "mouseup", "1")
            until(lambda: selected() == (False, True, True, False, False), "marquee selects two files")
            mouse(window, left + 253 + 128, top + 133, "click", "3")
            run("xdotool", "key", "Down", "Down", "Return")
            until(lambda: (state := clipboard()) is not None and state[0] == 0,
                  "Copy from the selection menu")
            mouse(window, left + 253, top + 133, "click", "--repeat", "2", "--delay", "75", "1")
            until(lambda: rendered(0) and rendered(1) and not rendered(2), "destination reopened")
            run("xdotool", "key", "ctrl+v")
            for name in ("c.txt", "d.txt"):
                until(lambda: (destination / name).is_file(), "copy " + name)
                assert (destination / name).read_bytes() == (documents / name).read_bytes()

            run("xdotool", "key", "alt+Left")
            until(lambda: rendered(2) and not rendered(3), "original files still shown")
            click(1)
            click(2, "Control_L")
            until(lambda: selected() == (False, True, True, False, False), "two files for Trash")
            run("xdotool", "key", "Delete")
            trash = home / ".local" / "share" / "Trash"
            until(lambda: (trash / "files" / "c.txt").is_file() and (trash / "files" / "d.txt").is_file(),
                  "two files moved to Trash")
            assert not (documents / "c.txt").exists() and not (documents / "d.txt").exists()

            mouse(window, left + 80, top + 298, "click", "1")
            until(lambda: rendered(0) and rendered(1) and not rendered(2), "Trash entries shown")
            click(0)
            click(1, "Control_L")
            until(lambda: selected() == (True, True, False, False, False), "two Trash entries selected")
            run("xdotool", "key", "Delete")
            confirm = until(lambda: bounds(window, 0xC53440), "permanent deletion confirmation")
            assert (trash / "files" / "c.txt").is_file() and (trash / "files" / "d.txt").is_file()
            mouse(window, (confirm[0] + confirm[2]) // 2, (confirm[1] + confirm[3]) // 2, "click", "1")
            until(lambda: not (trash / "files" / "c.txt").exists()
                  and not (trash / "files" / "d.txt").exists(), "two Trash entries deleted")
            assert not (trash / "info" / "c.txt.trashinfo").exists()
            assert not (trash / "info" / "d.txt.trashinfo").exists()
        finally:
            files.terminate()
            files.wait(timeout=8)
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: Files click, Ctrl/Shift/Ctrl+A and marquee selection, multi copy/cut/paste, Trash delete")


def test_files_multi_drag(runtime):
    home = runtime / "files-drag-home"
    source = home / "Source"
    destination = home / "Destination"
    desktop = home / "Desktop"
    source.mkdir(parents=True)
    destination.mkdir()
    desktop.mkdir()
    for name in ("a.txt", "b.txt", "c.txt", "d.txt"):
        (source / name).write_text(name + "\n")
    with server(runtime, home=home, desktop=True) as (process, address, window):
        env = dict(os.environ, HOME=str(home), SENIN_DISPLAY=str(address),
                   XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(home / ".config"))
        width, height, _ = capture(window)
        left, top = (width - 849) * 3 // 5, (height - 44 - 557) // 3
        first = subprocess.Popen([SERVER.with_name("senin-files"), destination], env=env)
        until(lambda: capture(window)[2][(top + 298) * width + left + 80] == 0x232426,
              "destination Files window")
        second = subprocess.Popen([SERVER.with_name("senin-files"), source], env=env)
        try:
            left2, top2 = left + 24, top + 24

            def selected(cx, cy):
                pixels = capture(window)[2]
                return tuple(pixels[(cy + 101) * width + cx + 206 + col * 128] == 0x363027
                             for col in range(4))

            def rendered(col):
                pixels = capture(window)[2]
                return any(icon_pixel(pixels, (top2 + y) * width + left2 + x)
                           for y in range(96, 190, 4)
                           for x in range(253 + col * 128 - 25, 253 + col * 128 + 25, 4))

            def click(col, modifier=None):
                x, y = left2 + 253 + col * 128, top2 + 133
                if modifier:
                    run("xdotool", "keydown", modifier)
                mouse(window, x, y, "click", "1")
                if modifier:
                    run("xdotool", "keyup", modifier)

            until(lambda: capture(window)[2][(top2 + 298) * width + left2 + 80] == 0x232426,
                  "source Files window")
            until(lambda: all(rendered(col) for col in range(4)), "source entries")
            click(2)
            until(lambda: selected(left2, top2) == (False, False, True, False), "one file selected")
            click(3, "Control_L")
            until(lambda: selected(left2, top2) == (False, False, True, True), "two files selected for desktop drag")
            mouse(window, left2 + 253 + 2 * 128, top2 + 133, "mousedown", "1")
            mouse(window, width - 50, 300)
            time.sleep(0.2)
            run("xdotool", "mouseup", "1")
            until(lambda: (desktop / "c.txt").is_file() and (desktop / "d.txt").is_file(),
                  "two selected files dragged to the desktop")
            assert not (source / "c.txt").exists() and not (source / "d.txt").exists()

            until(lambda: rendered(0) and rendered(1) and not rendered(2)
                  and not rendered(3), "source refreshed after desktop drag")
            click(0)
            until(lambda: selected(left2, top2) == (True, False, False, False), "one file selected")
            click(1, "Control_L")
            until(lambda: selected(left2, top2) == (True, True, False, False), "two files selected for window drag")
            # Expose the destination's file area. Its sidebar has separate drop targets.
            drag(window, left2 + 440, top2 + 14, 0, 180)
            top2 += 180
            until(lambda: selected(left2, top2) == (True, True, False, False), "source moved")
            mouse(window, left2 + 253, top2 + 133, "mousedown", "1")
            mouse(window, left + 350, top + 155)
            time.sleep(0.2)
            run("xdotool", "mouseup", "1")
            until(lambda: (destination / "a.txt").is_file() and (destination / "b.txt").is_file(),
                  "two selected files dragged into another Files window")
            assert not (source / "a.txt").exists() and not (source / "b.txt").exists()
            assert not (desktop / "a.txt").exists() and not (desktop / "b.txt").exists()
        finally:
            second.terminate()
            second.wait(timeout=8)
            first.terminate()
            first.wait(timeout=8)
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: drag selected files to the desktop and into another Files window")


def test_files_picker_selection(runtime):
    home = runtime / "files-picker-home"
    documents = home / "Documents"
    folder = documents / "Sub"
    folder.mkdir(parents=True)
    for name in ("one.txt", "two.txt", "three.txt"):
        (documents / name).write_text(name)
    with server(runtime, home=home, desktop=True) as (process, address, window):
        env = dict(os.environ, HOME=str(home), SENIN_DISPLAY=str(address),
                   XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(home / ".config"))
        width, height, _ = capture(window)
        left, top = (width - 849) * 3 // 5, (height - 44 - 557) // 3

        def rendered(cx, cy, col):
            pixels = capture(window)[2]
            return any(icon_pixel(pixels, (cy + y) * width + cx + x)
                       for y in range(96, 190, 4)
                       for x in range(253 + col * 128 - 25, 253 + col * 128 + 25, 4))

        def selected(cx, cy, col):
            pixels = capture(window)[2]
            return pixels[(cy + 101) * width + cx + 206 + col * 128] == 0x363027

        files = subprocess.Popen([SERVER.with_name("senin-files"), "--pick-files", documents],
                                 env=env, stdout=subprocess.PIPE)
        try:
            until(lambda: capture(window)[2][(top + 298) * width + left + 80] == 0x232426,
                  "file picker window")
            until(lambda: all(rendered(left, top, col) for col in range(4)), "file picker entries")
            mouse(window, left + 253 + 128, top + 133, "click", "1")
            until(lambda: selected(left, top, 1), "first file picked")
            mouse(window, left + 253 + 2 * 128, top + 133, "click", "1")
            until(lambda: selected(left, top, 1) and selected(left, top, 2), "two files picked")
            run("xdotool", "key", "Return")
            output = files.communicate(timeout=5)[0]
            assert output.split(b"\0") == [str(documents / "one.txt").encode(),
                                           str(documents / "three.txt").encode()]
        finally:
            if files.poll() is None:
                files.terminate()
                files.wait(timeout=8)

        until(lambda: capture(window)[2][(top + 298) * width + left + 80] != 0x232426,
              "file picker closed")
        folders = subprocess.Popen([SERVER.with_name("senin-files"), "--pick-folders", documents],
                                   env=env, stdout=subprocess.PIPE)
        try:
            left2, top2 = left + 24, top + 24
            until(lambda: capture(window)[2][(top2 + 298) * width + left2 + 80] == 0x232426,
                  "folder picker window")
            until(lambda: rendered(left2, top2, 0), "folder picker entry")
            run("xdotool", "key", "ctrl+a")
            until(lambda: selected(left2, top2, 0), "folder picked with Ctrl+A")
            run("xdotool", "key", "Return")
            output = folders.communicate(timeout=5)[0]
            assert output.split(b"\0") == [str(folder).encode()]
        finally:
            if folders.poll() is None:
                folders.terminate()
                folders.wait(timeout=8)
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: picker multiple file and folder selection")


def test_files_hidden(runtime):
    home = runtime / "hidden-home"
    folder = home / "Documents"
    (folder / ".config").mkdir(parents=True)
    (folder / ".secret.txt").write_text("hidden")
    with server(runtime, home=home, desktop=True) as (process, address, window):
        env = dict(os.environ, HOME=str(home), SENIN_DISPLAY=str(address),
                   XDG_CONFIG_HOME=str(home / ".config"))
        files = subprocess.Popen([SERVER.with_name("senin-files"), folder], env=env)
        try:
            width, height, _ = capture(window)
            left, top = (width - 849) * 3 // 5, (height - 44 - 557) // 3
            def tiles():
                pixels = capture(window)[2]
                return tuple(pixels[(top + 133) * width + left + x] for x in (253, 380))

            def toggle():
                x, y = left + 470, top + 294
                mouse(window, x, y, "click", "3")
                until(lambda: capture(window)[2][(y + 202) * width + x + 52] == 0x232426,
                      "hidden files menu row")
                mouse(window, x + 105, y + 212, "click", "1")

            until(lambda: tiles()[1] == 0x1C1D1F, "empty directory view")
            toggle()
            until(lambda: tiles() == (0x5398DC, 0xCACACA), "hidden folder and file")
            toggle()
            until(lambda: tiles()[1] == 0x1C1D1F, "hidden entries removed")
            run("xdotool", "key", "ctrl+h")
            until(lambda: tiles() == (0x5398DC, 0xCACACA), "Ctrl+H shares menu state")
            mouse(window, left + 822, top + 56, "click", "1")
            def list_sizes():
                pixels = capture(window)[2]
                # Both the hidden folder and file have text in the Size column.
                return all(sum(pixels[(top+y)*width+left+x] != 0x1C1D1F
                               for x in range(514, 565) for y in range(mid-6, mid+7)) > 22
                           for mid in (143, 189))
            until(list_sizes, "list sizes for hidden folder and file")
            def reopen():
                nonlocal files, left, top
                files.terminate()
                files.wait(timeout=8)
                until(lambda: capture(window)[2][(top+300)*width+left+600] != 0x1C1D1F,
                      "Files window closed")
                # Senin cascades each new window within a session.
                left += 24
                top += 24
                files = subprocess.Popen([SERVER.with_name("senin-files"), folder], env=env)

            reopen()
            until(lambda: capture(window)[2][(top+300)*width+left+600] == 0x1C1D1F and not list_sizes(),
                  "hidden entries stay hidden after reopening Files")
            run("xdotool", "key", "ctrl+h")
            until(list_sizes, "list view restored after reopening Files")
            mouse(window, left + 790, top + 56, "click", "1")
            until(lambda: tiles() == (0x5398DC, 0xCACACA), "grid restored")
            run("xdotool", "key", "ctrl+h")
            until(lambda: tiles()[1] == 0x1C1D1F, "hidden entries turned off")
            reopen()
            until(lambda: tiles()[1] == 0x1C1D1F, "hidden entries stay off after restart")
            run("xdotool", "key", "ctrl+h")
            until(lambda: tiles() == (0x5398DC, 0xCACACA), "grid view persisted after restart")
        finally:
            files.terminate()
            files.wait(timeout=8)
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: Files context menu and Ctrl+H toggle hidden files and folders")


def test_files_home_guard(runtime):
    home = runtime / "guard-home"
    config = home / ".config" / "senin"
    config.mkdir(parents=True)
    (config / "files-show-hidden").touch()
    (home / ".backup").mkdir()
    visible = home / "note.txt"
    visible.touch()
    data = runtime / "guard-data"
    with server(runtime, home=runtime / "guard-desktop", desktop=True) as (process, address, window):
        env = dict(os.environ, HOME=str(home), SENIN_DISPLAY=str(address),
                   XDG_CONFIG_HOME=str(home / ".config"), XDG_DATA_HOME=str(data),
                   XDG_CACHE_HOME=str(runtime / "guard-cache"))
        files = subprocess.Popen([SERVER.with_name("senin-files"), home], env=env)
        try:
            width, height, _ = capture(window)
            x = (width - 849) * 3 // 5 + 253
            y = (height - 44 - 557) // 3 + 133

            def first_icon():
                return capture(window)[2][y * width + x]

            until(lambda: first_icon() == 0xCACACA, "old show-hidden flag ignored")
            run("xdotool", "key", "ctrl+h")
            until(lambda: first_icon() == 0x5398DC, "hidden folders visible")
            run("xdotool", "key", "ctrl+a", "Delete")
            until(lambda: (data / "Trash/files/note.txt").exists(), "only visible file trashed")
            assert config.is_dir()
            mouse(window, x, y, "click", "1")
            run("xdotool", "key", "Delete")
            until(lambda: bounds(window, 0xC53440), "hidden data warning")
            run("xdotool", "key", "Delete", "Return", "Escape")
            until(lambda: not bounds(window, 0xC53440), "warning cancelled")
            assert config.is_dir()
            run("xdotool", "key", "Delete")
            confirm = until(lambda: bounds(window, 0xC53440), "explicit confirmation required")
            mouse(window, (confirm[0] + confirm[2]) // 2, (confirm[1] + confirm[3]) // 2, "click", "1")
            until(lambda: (data / "Trash/files/.backup").is_dir(), "confirmed move to Trash")
            until(lambda: first_icon() == 0x5398DC, "config remains visible")
            mouse(window, x, y, "click", "1")
            run("xdotool", "key", "Delete")
            time.sleep(0.25)
            assert config.is_dir() and not bounds(window, 0xC53440)
        finally:
            files.terminate()
            files.wait(timeout=8)
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: Home skips hidden entries on Select All and confirms moving them to Trash")


def test_file_actions(runtime):
    home = runtime / "file-actions-home"
    desktop = home / "Desktop"
    destination = desktop / "Archive"
    destination.mkdir(parents=True)
    source = desktop / "source.txt"
    source.write_text("Move me\n")
    with server(runtime, home=home, desktop=True) as (process, address, window):
        width, height, _ = capture(window)
        left, top = (width - 900) * 3 // 5, (height - 48 - 620) // 3

        def menu(x, y, steps):
            mouse(window, x, y, "click", "3")
            run("xdotool", "key", "Down")
            until(lambda: bounds(window, 0x323335), "context menu selection")
            for _ in range(steps - 1):
                run("xdotool", "key", "Down")
            run("xdotool", "key", "Return")

        def submit(name):
            run("xdotool", "type", name)
            run("xdotool", "key", "Return")

        def dialog_visible():
            _, _, pixels = capture(window)
            return pixels[(top + 276) * width + left + 450] == 0x7BE2CE

        def await_file(x, y):
            def rendered():
                _, _, pixels = capture(window)
                return any(pixels[(y + dy) * width + x + dx] == 0x718C89
                           for dx in range(-10, 11, 3) for dy in range(-12, 13, 3))
            until(rendered, "file tile")

        menu(65, 425, 1)
        until(lambda: bounds(window, 0x8FBFF7), "new file name on the desktop")
        assert (desktop / "New File").is_file()
        submit("made.txt")
        created = desktop / "made.txt"
        until(created.is_file, "file created from the desktop context menu")
        until(lambda: not bounds(window, 0x8FBFF7), "desktop name field closed")
        created.write_text("Created from Desktop\n")

        mouse(window, 70, 80, "click", "1")
        run("xdotool", "key", "Return")
        until(lambda: bounds(window, 0x151B26), "Files opened separately")
        mouse(window, left + 50, top + 350, "click", "1")
        await_file(left + 400, top + 148)
        menu(left + 500, top + 400, 2)
        until(dialog_visible, "new folder dialog")
        submit("Scratch")
        until((desktop / "Scratch").is_dir, "folder created from the Files context menu")
        until(lambda: not dialog_visible(), "new folder dialog closed")

        until(lambda: capture(window)[2][345 * width + 72] == 0x6C92AE, "desktop source icon")
        mouse(window, 72, 345, "click", "1")
        run("xdotool", "key", "ctrl+x")
        until(lambda: address.with_suffix(".files-clipboard").exists(), "desktop cut clipboard")
        menu(left + 264, top + 145, 5)
        moved = destination / source.name
        until(moved.is_file, "cut on Desktop and pasted into a folder in Files")
        assert not source.exists() and moved.read_text() == "Move me\n"

        made_x, item_y = left + 532, top + 148
        await_file(made_x, item_y)
        mouse(window, made_x, item_y, "click", "1")
        run("xdotool", "key", "F2")
        until(dialog_visible, "rename dialog")
        submit("renamed file.txt")
        renamed = desktop / "renamed file.txt"
        until(renamed.is_file, "file renamed with F2")
        until(lambda: not dialog_visible(), "rename dialog closed")
        assert renamed.read_text() == "Created from Desktop\n" and not created.exists()

        await_file(made_x, item_y)
        mouse(window, made_x, item_y, "click", "1")
        run("xdotool", "key", "Delete")
        trash = home / ".local" / "share" / "Trash"
        record = trash / "info" / (renamed.name + ".trashinfo")
        until(lambda: (trash / "files" / renamed.name).is_file(), "file moved to Trash")
        assert "renamed%20file.txt" in record.read_text() and not renamed.exists()

        mouse(window, left + 50, top + 380, "click", "1")
        await_file(left + 264, item_y)
        menu(left + 264, item_y, 2)
        until(renamed.is_file, "file restored from Trash")
        assert renamed.read_text() == "Created from Desktop\n"
        until(lambda: not record.exists(), "restored file metadata removed")

        mouse(window, left + 50, top + 350, "click", "1")
        await_file(made_x, item_y)
        drag(window, made_x, item_y, left + 264 - made_x, 0)
        until(lambda: (destination / renamed.name).is_file(), "file dragged onto a folder in Files")
        assert not renamed.exists()

        mouse(window, left + 500, top + 400, "click", "3")
        run("xdotool", "key", "Up", "Return")
        terminal_left, terminal_top = left + 24, top + 24
        until(lambda: capture(window)[2][(terminal_top + 250) * width + terminal_left + 450] == 0x111719,
              "terminal opened from Files")
        marker = home / "terminal-directory"
        submit(f"pwd > {shlex.quote(str(marker))}")
        until(lambda: marker.is_file() and marker.read_text().strip() == str(desktop), "terminal starts in the Files directory")

        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: Desktop and Files context menus, create, rename, cross-window cut/paste, Trash/restore, drag and Terminal directory")


def test_dock_menu(runtime):
    home = runtime / "dock-menu-home"
    applications = home / ".local" / "share" / "applications"
    applications.mkdir(parents=True)
    marker = home / "dock action marker"
    (applications / "senin-terminal.desktop").write_text(
        "[Desktop Entry]\nType=Application\nName=Terminal\nExec=/usr/bin/true\n"
        "Actions=WriteMarker;\n\n[Desktop Action WriteMarker]\n"
        f'Name=Write a marker\nExec=/usr/bin/touch "{marker}"\n'
    )

    with server(runtime, home=home, desktop=True) as (process, address, window):
        width, height, _ = capture(window)
        icon = (width // 2, height - 24)
        left, top = (width - 900) * 3 // 5, (height - 48 - 620) // 3
        terminal_sample = (top + 250) * width + left + 450

        def terminal_visible():
            return capture(window)[2][terminal_sample] == 0x111719

        def dock_menu():
            mouse(window, *icon, "click", "3")
            run("xdotool", "key", "Down")
            until(lambda: bounds(window, 0x323335), "dock menu keyboard highlight")

        dock_menu()
        run("xdotool", "key", "Down", "Return")
        until(marker.is_file, "custom desktop action dispatched with its quoted argument")
        dock_menu()
        run("xdotool", "key", "Up", "Return")
        settings = home / ".config" / "senin" / "appearance.conf"
        until(lambda: settings.is_file() and "unpinned_apps=34" in settings.read_text().splitlines(),
              "dock pin saved")
        run("xdotool", "key", "ctrl+shift+space")
        run("xdotool", "type", "terminal")
        run("xdotool", "key", "Return")
        until(terminal_visible, "unpinned Terminal window opened from launcher")
        def running_dot():
            rgb = capture(window)[2][(height - 6) * width + icon[0]]
            return rgb != 0x111824
        until(running_dot, "running app remains in the dock")
        dock_menu()
        run("xdotool", "key", "Up", "Up", "Return")
        until(lambda: "unpinned_apps=32" in settings.read_text().splitlines(), "running app pinned again")
        dock_menu()
        run("xdotool", "key", "Up", "Return")
        until(lambda: not terminal_visible(), "Terminal closed from the dock menu")
        drag(window, *icon, -50, 0)
        until(lambda: "dock_order=1,0,2,3,4,5" in settings.read_text().splitlines(), "taskbar drag order saved")
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()

    with server(runtime, home=home, desktop=True) as (process, address, window):
        width, height, _ = capture(window)
        icon = (width // 2 - 44, height - 24)
        dock_menu()
        marker.unlink()
        run("xdotool", "key", "Down", "Return")
        until(marker.is_file, "reordered Terminal icon restored after restarting the shell")
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: dock custom action, unpin, running indicator, repin, close and reordered icons after restart")


def test_quick_settings(runtime):
    home = runtime / "quick-settings-home"
    home.mkdir()
    with server(runtime, home=home, desktop=True) as (process, _, window):
        width, height, _ = capture(window)
        center = width // 2
        tray = (width - 60, height - 24)
        mouse(window, *tray)
        until(lambda: bounds(window, 0x384A5D), "status area hover")

        def panel_strip():
            pixels = capture(window)[2]
            start = (height - 110) * width + width - 220
            return pixels[start:start + 140].tobytes()

        desktop = panel_strip()
        mouse(window, *tray, "click", "1")
        until(lambda: panel_strip() != desktop, "Quick Settings above the dock")
        run("xdotool", "key", "Escape")
        until(lambda: panel_strip() == desktop, "Escape dismisses Quick Settings")
        run("xdotool", "key", "Super_L+a")
        until(lambda: panel_strip() != desktop, "Quick Settings keyboard shortcut")
        mouse(window, center, height // 2, "click", "1")
        until(lambda: panel_strip() == desktop, "outside click dismisses Quick Settings")
        assert process.poll() is None
    print("PASS: Quick Settings opens by mouse and keyboard in a read-only preview")


def test_start_power(runtime):
    home = runtime / "start-power-home"
    home.mkdir()
    with server(runtime, home=home, desktop=True) as (process, address, window):
        width, height, _ = capture(window)
        start_x = width // 2 - 88
        menu_left = (width - 570) // 2
        power_x = menu_left + 570 - 166 + 20
        power_y = height - 48 - 12 - 28
        mouse(window, start_x, height - 24, "click", "1")
        until(lambda: bounds(window, 0xDEB97A), "power button in the Start footer")
        mouse(window, power_x, power_y, "click", "1")
        assert process.poll() is None, "first power click asks for confirmation"
        run("xdotool", "key", "Return")
        assert process.wait(timeout=10) == 0 and not address.exists()
    print("PASS: Start power button opens logout confirmation and Enter confirms")


def test_x11_clipboard(runtime):
    with tempfile.TemporaryDirectory(dir=runtime) as directory, server(
        pathlib.Path(directory), "--session", x11_apps=True, desktop=True
    ) as (_, address, _):
        subprocess.run([sys.executable, pathlib.Path(__file__).with_name("x11_clipboard.py")],
                       env=dict(os.environ, SENIN_DISPLAY=str(address)), check=True, timeout=60)


def test_external_titlebar(runtime):
    # Exercise the X11 decorations without installing Spotify or using an account.
    home = runtime / "spotify-frame"
    home.mkdir()
    with server(runtime, "--session", home=home, x11_apps=True, desktop=True):
        client = subprocess.Popen(["xmessage", "-title", "Spotify frame fixture",
                                   "-geometry", "650x400+240+180", "Player"])
        try:
            window = until(lambda: run("xdotool", "search", "--onlyvisible", "--name",
                                       "^Spotify frame fixture$").decode().split()[0],
                           "external player window")
            frame = re.search(rb"Parent window id: (0x[0-9a-f]+)",
                              run("xwininfo", "-id", window, "-tree"))[1].decode()

            def kind(name):
                run("xprop", "-id", window, "-f", "_NET_WM_WINDOW_TYPE", "32a", "-set",
                    "_NET_WM_WINDOW_TYPE", "_NET_WM_WINDOW_TYPE_" + name)

            def state(name):
                return name.encode() in run("xprop", "-id", window, "_NET_WM_STATE")

            def point(offset, *action):
                geometry = run("xdotool", "getwindowgeometry", "--shell", frame)
                width = int(re.search(rb"WIDTH=(\d+)", geometry)[1])
                mouse(frame, width - offset, 14, *action)

            def close_hover():
                width, height, pixels = capture(frame)
                return width >= 650 and height >= 400 and pixels[14 * width + width - 36] == 0xB64056

            kind("NORMAL")
            # A normal server-decorated window gets the same rounded hover
            # tiles as native windows. The glyph itself occupies the center.
            for offset in (98, 63, 28):
                point(offset)
                def hover_tile():
                    width, _, pixels = capture(frame)
                    color = 0xB64056 if offset == 28 else 0x323335
                    return pixels[14 * width + width - offset - 8] == color
                until(hover_tile, f"native hover at {offset}")
            run("xdotool", "set_window", "--class", "Spotify", window)
            point(23)
            until(close_hover, "Spotify close button")
            kind("DIALOG")
            until(lambda: not close_hover(), "ordinary dialog decorations")
            kind("NORMAL")
            until(close_hover, "main window decorations restored")
            point(69, "click", "1")
            until(lambda: state("MAXIMIZED_VERT"), "maximize player")
            until(lambda: capture(frame)[0] > 660, "maximized controls repositioned")
            point(69, "click", "1")
            until(lambda: not state("MAXIMIZED_VERT") and capture(frame)[0] < 660, "restore player")
            point(98, "click", "1")
            until(lambda: state("HIDDEN") and b"IsUnMapped" in run("xwininfo", "-id", frame),
                  "minimize player")
            run("xdotool", "windowactivate", "--sync", window)
            until(lambda: not state("HIDDEN") and b"IsViewable" in run("xwininfo", "-id", frame),
                  "restore minimized player")
            # Openbox maps a tiny frame during its restore animation.
            until(lambda: capture(frame)[1] >= 400, "restored player geometry")
            point(23)
            until(close_hover, "restored close button")
            run("xdotool", "click", "1")
            client.wait(timeout=5)
        finally:
            client.terminate()
            client.wait(timeout=5)
    print("PASS: native title controls, Spotify frame, dialog fallback, maximize, restore, minimize and close")


def test_x11_window_move(runtime):
    home = runtime / "x11-move-home"
    home.mkdir()
    root = re.search(rb"Window id: (0x[0-9a-f]+)", run("xwininfo", "-root"))[1].decode()
    with server(runtime, "--session", desktop=True,
                home=home, x11_apps=True) as (desktop, address, window):
        width, height, _ = capture(root)

        def mapped_taskbar():
            children = run("xwininfo", "-root", "-children").decode(errors="replace")
            geometry = rf"{width}x44\+0\+{height - 44}"
            for bar in re.findall(rf"(?m)^\s*(0x[0-9a-f]+).*?{geometry}\s", children):
                if b"Map State: IsViewable" in run("xwininfo", "-id", bar):
                    return bar

        taskbar = until(mapped_taskbar, "X11 taskbar before opening the first client")
        sample = 220 * width + 280
        before = until(lambda: capture(root)[2][sample], "desktop pixels on the X11 root")
        with subprocess.Popen(["xmessage", "-title", "Occlusion fixture",
                               "-geometry", "380x270+140+130", "X11 window"]) as client:
            try:
                other = until(lambda: run("xdotool", "search", "--onlyvisible",
                                          "--name", "^Occlusion fixture$").decode().split()[0],
                              "external X11 window")
                until(lambda: capture(root)[2][sample] != before, "X11 window covers the desktop")
                external_pixel = capture(root)[2][sample]
                run("xdotool", "windowactivate", "--sync", window)
                until(lambda: capture(root)[2][sample] == external_pixel,
                      "raising the native desktop preserves uncovered X11 pixels")
                # Changing the Senin drawable's own shape clears exposed pixels
                # mid-drag. Only the enclosing Openbox frame should be clipped.
                assert b"No window shape defined" in run("xwininfo", "-id", window, "-shape")
                run("xdotool", "mousemove", "280", "220", "click", "1")
                until(lambda: run("xdotool", "getactivewindow").decode().strip() == other,
                      "clicking the exposed X11 window restores focus")
                # The uncovered pixels must already be available when Senin has yet to repaint.
                desktop.send_signal(signal.SIGSTOP)
                try:
                    run("xdotool", "windowmove", "--sync", other, "690", "130")
                    until(lambda: capture(root)[2][sample] == before,
                          "desktop pixels restored while Senin is paused", timeout=5)
                finally:
                    desktop.send_signal(signal.SIGCONT)
                width, height, _ = capture(root)
                sample = (height - 29) * width + width // 2 + 200
                run("xdotool", "windowsize", "--sync", other, "550", "420")
                run("xdotool", "windowmove", "--sync", other, str(width // 2 - 275), str(height - 420))
                run("xdotool", "mousemove", str(width // 2), str(height - 130))
                until(lambda: capture(root)[2][sample] == 0x151618, "taskbar visible above X11")
                assert mapped_taskbar() == taskbar
                # The launcher slides behind the existing bar. Reassigning
                # its XID to the launcher exposes wallpaper during the swap.
                menu = (height - 110) * width + width // 2
                original = capture(root)[2][menu]
                run("xdotool", "key", "Super_L")
                until(lambda: capture(root)[2][menu] != original, "launcher above X11")
                assert mapped_taskbar() == taskbar, "launcher replaced the taskbar"
                run("xdotool", "key", "Escape")
                until(lambda: capture(root)[2][menu] == original, "launcher dismissed")
                assert mapped_taskbar() == taskbar
                # Start, Terminal, Files, Settings and the external task.
                terminal_x = width // 2 - 44
                run("xdotool", "mousemove", str(terminal_x), str(height - 24), "click", "1")
                until(lambda: run("xdotool", "getactivewindow").decode().strip() == window,
                      "selecting Terminal raises the native desktop")
                until(lambda: capture(root)[2][(height // 2) * width + width // 2] == 0x1C1D1F,
                      "Terminal opens from the X11 overlay")
                task_x = width // 2 + 88

                def click_external_task():
                    run("xdotool", "mousemove", str(task_x), str(height - 1))
                    until(lambda: capture(root)[2][sample] < 0x555555, "dock visible")
                    run("xdotool", "mousemove", str(task_x), str(height - 24), "click", "1")

                click_external_task()
                until(lambda: run("xdotool", "getactivewindow").decode().strip() == other,
                      "external task receives focus")
                click_external_task()
                until(lambda: b"Iconic" in run("xprop", "-id", other, "WM_STATE"), "external task minimized")
                time.sleep(0.25)  # Allow the closing animation to finish.
                assert mapped_taskbar() == taskbar, "minimizing the last external task hid the bar"
                click_external_task()
                until(lambda: run("xdotool", "getactivewindow").decode().strip() == other,
                      "minimized external task restored")
                assert mapped_taskbar() == taskbar, "restoring the external task replaced the bar"
            finally:
                client.terminate()
                client.wait(timeout=8)
        run("xdotool", "windowactivate", "--sync", window)
        run("xdotool", "key", "alt+F4")
        assert desktop.wait(timeout=8) == 0 and not address.exists()
    print("PASS: X11 movement retains the desktop and the taskbar stays above the external window")


def test_native_resize_cursors(runtime):
    import ctypes as c

    class CursorImage(c.Structure):
        _fields_ = [(name, c.c_ushort) for name in ("x", "y", "w", "h", "xhot", "yhot")] + [
            ("serial", c.c_ulong)
        ]

    # Window captures exclude the X server cursor. Query its serial directly
    # so the test works with different installed pointer themes.
    x11 = c.CDLL("libX11.so.6")
    fixes = c.CDLL("libXfixes.so.3")
    x11.XOpenDisplay.restype = c.c_void_p
    fixes.XFixesGetCursorImage.restype = c.POINTER(CursorImage)
    display = c.c_void_p(x11.XOpenDisplay(None))
    assert display

    def cursor():
        image = fixes.XFixesGetCursorImage(display)
        try:
            return image.contents.serial
        finally:
            x11.XFree(image)

    home = runtime / "cursor-home"
    home.mkdir()
    with server(runtime, home=home, desktop=True) as (process, address, window):
        env = dict(os.environ, HOME=str(home), SENIN_DISPLAY=str(address),
                   XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(home / ".config"))
        width, height, _ = capture(window)
        x, y = (width - 849) * 3 // 5, (height - 44 - 557) // 3
        right, bottom = x + 848, y + 556
        mouse(window, x + 200, y + 200)
        normal = cursor()
        files = subprocess.Popen([SERVER.with_name("senin-files"), home], env=env)
        try:
            def outlined():
                return capture(window)[2][(y + 100) * width + x] == 0x404143

            until(outlined, "floating window outline")
            mouse(window, right - 62, y + 22, "click", "1")

            def edge_to_edge():
                _, _, pixels = capture(window)
                middle = height // 2 * width
                bottom_row = (height - 45) * width
                return (pixels[middle] == pixels[middle + 1] == 0x232426
                        and pixels[middle + width - 1] == pixels[middle + width - 2] == 0x1C1D1F
                        and pixels[width // 2] == pixels[bottom_row + width // 2] == 0x1C1D1F)

            until(edge_to_edge, "maximized Files fills all four edges")
            mouse(window, width - 62, 22, "click", "1")
            until(outlined, "restored window outline")
            shapes = {normal}
            for first, opposite in [
                ((x + 2, y + 100), (right - 2, y + 100)),
                ((x + 200, y + 2), (x + 200, bottom - 2)),
                ((right - 7, y + 7), (x + 7, bottom - 7)),
                ((x + 7, y + 7), (right - 7, bottom - 7)),
            ]:
                mouse(window, *first)
                until(lambda: cursor() not in shapes, "new resize cursor")
                shape = cursor()
                shapes.add(shape)
                mouse(window, x + 200, y + 200)
                until(lambda: cursor() == normal, "normal cursor over window content")
                mouse(window, *opposite)
                until(lambda: cursor() == shape, "matching cursor on opposite edge")
            # Push past the minimum size so the pointer leaves the held corner.
            run("xdotool", "mousedown", "1")
            mouse(window, x + 240, y + 180)
            time.sleep(0.15)
            assert cursor() == shape
            run("xdotool", "mouseup", "1")
            until(lambda: cursor() == normal, "restore pointer when resize ends")
            mouse(window, x + 2, y + 100)
            until(lambda: cursor() != normal, "resize cursor after shrinking")
            files.terminate()
            files.wait(timeout=8)
            until(lambda: cursor() == normal, "restore pointer when client exits")
        finally:
            run("xdotool", "mouseup", "1")
            if files.poll() is None:
                files.terminate()
                files.wait(timeout=8)
            x11.XCloseDisplay(display)
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: native window edges, rounded corners and held resize cursors")


def test_files_video_thumbnails(runtime):
    home = runtime / "video-home"
    desktop, documents = home / "Desktop", home / "Documents"
    desktop.mkdir(parents=True)
    documents.mkdir()
    clip = documents / "Clip.mkv"

    def record(color):
        run("ffmpeg", "-v", "error", "-f", "lavfi", "-i", f"color={color}:s=240x150:d=1",
            "-c:v", "mpeg4", "-threads", "1", "-y", str(clip))

    record("red")
    shutil.copyfile(clip, desktop / "Original.mkv")
    with server(runtime, home=home, desktop=True) as (process, address, window):
        env = dict(os.environ, HOME=str(home), SENIN_DISPLAY=str(address),
                   XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(home / ".config"))
        width, height, _ = capture(window)
        left, top = (width - 849) * 3 // 5, (height - 44 - 557) // 3
        x, y = left + 253, top + 130

        def channel(cx, cy, shift):
            return (capture(window)[2][cy * width + cx] >> shift) & 255

        files = subprocess.Popen([SERVER.with_name("senin-files"), documents], env=env)
        try:
            until(lambda: channel(80, 43, 16) > 245 and channel(x, y, 16) > 245,
                  "video frame in Files and on the desktop")
            time.sleep(0.25)
            pixels = capture(window)[2]
            # Both surfaces should show the same badge in the lower right.
            def badge(cx, cy):
                return [pixels[(cy + dy) * width + cx + dx]
                        for dy in range(9, 20) for dx in range(21, 33)]
            assert badge(x, y) == badge(80, 43)
            assert any(color & 255 > 200 for color in badge(x, y))
            mouse(window, x, y, "mousedown", "1")
            mouse(window, 110, 340)
            until(lambda: channel(110, 340, 16) > 200, "dragged video frame")
            run("xdotool", "key", "Escape")
            run("xdotool", "mouseup", "1")
            record("lime")
            until(lambda: channel(x, y, 8) > 245 and channel(x, y, 16) < 10,
                  "thumbnail updates when an existing video is rewritten")
            mouse(window, left + 822, top + 64, "click", "1")
            until(lambda: channel(left + 219, top + 143, 8) > 245, "list video frame")
            mouse(window, left + 219, top + 143, "mousedown", "1")
            mouse(window, 80, 316)
            until(lambda: channel(80, 316, 8) > 200, "dragged video from list")
            run("xdotool", "mouseup", "1")
            until((desktop / clip.name).is_file, "video landed")
            for _ in range(12):
                assert channel(80, 316, 8) > 200, "video flashed back to the media icon"
                time.sleep(0.025)
        finally:
            files.terminate()
            files.wait(timeout=8)
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: matching video frames, play badge, drag preview, refresh and list view")


def test_file_drag_preview(runtime):
    home = runtime / "drag-home"
    desktop, documents = home / "Desktop", home / "Documents"
    desktop.mkdir(parents=True)
    documents.mkdir()
    folder = documents / "Pictures"
    folder.mkdir()
    with server(runtime, home=home, desktop=True) as (process, address, window):
        env = dict(os.environ, HOME=str(home), SENIN_DISPLAY=str(address),
                   XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(home / ".config"))
        width, height, _ = capture(window)
        left, top = (width - 849) * 3 // 5, (height - 44 - 557) // 3
        x, y = left + 253, top + 134

        def blue_folder(pixels, cx, cy):
            # Sample both sides of the glyph, avoiding the Pictures emblem.
            for dx in (-18, 18):
                color = pixels[cy * width + cx + dx]
                if (color & 255) < 170 or (color & 255) - (color >> 16) < 50:
                    return False
            return True

        files = subprocess.Popen([SERVER.with_name("senin-files"), documents], env=env)
        try:
            until(lambda: blue_folder(capture(window)[2], x, y), "Files folder icon")
            time.sleep(0.25)  # let the window finish opening
            before = capture(window)[2]
            for cancel in (True, False):
                mouse(window, x - 12, y, "mousedown", "1")
                for cy in (260, 348):
                    mouse(window, 62, cy)
                    until(lambda: blue_folder(capture(window)[2], 74, cy),
                          "folder keeps the original off-centre grip")
                    pixels = capture(window)[2]
                    sample = (cy + 30) * width + 140
                    assert pixels[sample] == before[sample], "drag preview has no card"
                if cancel:
                    run("xdotool", "key", "Escape")
                run("xdotool", "mouseup", "1")
                if cancel:
                    until(lambda: not blue_folder(capture(window)[2], 74, 348), "cancel preview")
                    assert folder.is_dir()
            until(lambda: (desktop / folder.name).is_dir(), "folder moved to desktop")
            time.sleep(0.25)
            assert blue_folder(capture(window)[2], 80, 316), "folder landed at the drop cell"
            mouse(window, 80, 316, "mousedown", "1")
            mouse(window, left + 500, top + 340)
            until(lambda: not blue_folder(capture(window)[2], 80, 316), "lift desktop folder")
            run("xdotool", "mouseup", "1")
            until(folder.is_dir, "folder moved back into Files")
            for _ in range(5):
                assert not blue_folder(capture(window)[2], 80, 316), "source flashed back"
                time.sleep(0.04)
        finally:
            files.terminate()
            files.wait(timeout=8)
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: file drag grip, transparent preview, cancel, desktop placement and return")


def test_desktop_inline(runtime):
    home = runtime / "inline-home"
    desktop = home / "Desktop"
    archive = desktop / "Archive"
    archive.mkdir(parents=True)
    original = desktop / "MoveMe.txt"
    original.write_text("Desktop drag\n")
    renamed = desktop / "Renamed.txt"
    with server(runtime, home=home, desktop=True) as (process, address, window):
        width, height, _ = capture(window)

        def file_at(x):
            return capture(window)[2][160 * width + x] == 0xC0C0C0

        until(lambda: file_at(80), "original desktop icon")
        wallpaper_sample = 90 * width + 248
        label_sample = 200 * width + 33
        notice_sample = (height - 90) * width + 338
        _, _, desktop_pixels = capture(window)
        before = desktop_pixels[wallpaper_sample]
        before_notice = desktop_pixels[notice_sample]

        def ghost_at(x):
            _, _, pixels = capture(window)
            color = pixels[160 * width + x]
            return (pixels[160 * width + 80] != 0xC0C0C0
                    and all(abs(((color >> shift) & 255) - channel) <= 23
                            for shift, channel in ((16, 192), (8, 192), (0, 192))))

        mouse(window, 80, 160, "mousedown", "1")
        mouse(window, 129, 160)
        until(lambda: ghost_at(129), "dragged file follows the pointer between grid cells")
        mouse(window, 197, 160)
        until(lambda: ghost_at(197), "dragged file follows continued pointer motion")
        _, _, during_drag = capture(window)
        assert during_drag[wallpaper_sample] == before, "the grid stays invisible during drag"
        assert during_drag[label_sample] == desktop_pixels[label_sample], "filenames have no background panel"
        run("xdotool", "mouseup", "1")
        until(lambda: file_at(208), "desktop icon snaps to the cell on release")
        assert original.is_file() and not file_at(80)
        right_x = 80 + ((width - 20) // 128 - 1) * 128
        drag(window, 208, 160, width - 8 - 208, 73 - 160)
        until(lambda: capture(window)[2][73 * width + right_x] == 0xC0C0C0,
              "desktop icon drops at the far right edge")
        drag(window, right_x, 73, 208 - right_x, 160 - 73)
        until(lambda: file_at(208), "desktop icon dragged back from the right edge")
        run("xdotool", "key", "F2")
        until(lambda: bounds(window, 0x915F28), "inline desktop rename")
        run("xdotool", "type", renamed.name)
        def name_centered():
            _, _, pixels = capture(window)
            text = [x for x in range(167, 257) for y in range(198, 214)
                    if ((pixels[y * width + x] >> 16) & 255) >= 225]
            caret = any(pixels[205 * width + x] == 0xF7BD65 for x in range(167, 257))
            return caret and text and abs(min(text) + max(text) - 2 * 212) <= 8
        until(name_centered, "typed name centered inside the rename field")
        run("xdotool", "key", "Return")
        until(renamed.is_file, "inline rename saved")
        until(lambda: not bounds(window, 0x915F28), "inline rename field closed")
        assert capture(window)[2][notice_sample] == before_notice, "successful rename stays quiet"
        assert file_at(208) and not original.exists()
        config = home / ".config" / "senin" / "desktop-positions"
        until(lambda: b"1 1\x00Renamed.txt\x00" in config.read_bytes(), "renamed icon position saved")
        mouse(window, 150, 394, "click", "3")
        run("xdotool", "key", "Down", "Down", "Return")
        until(lambda: bounds(window, 0x915F28), "inline new folder name")
        assert (desktop / "New Folder").is_dir()
        assert capture(window)[2][notice_sample] == before_notice, "successful creation stays quiet"
        run("xdotool", "type", "Projects")
        run("xdotool", "key", "Return")
        until((desktop / "Projects").is_dir, "new folder renamed in place")
        until(lambda: not bounds(window, 0x915F28), "inline folder name field closed")
        assert capture(window)[2][(height // 2) * width + width // 2] != 0x1C1D1F, "creation and rename did not open Files"
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()

    with server(runtime, home=home, desktop=True) as (process, address, window):
        width, height, _ = capture(window)
        until(lambda: file_at(208), "desktop position restored after restart")
        mouse(window, 80, 73, "click", "1")
        run("xdotool", "key", "Return")
        left, top = (width - 900) * 3 // 5, (height - 48 - 620) // 3
        until(lambda: capture(window)[2][(top + 365) * width + left + 540] == 0x1C1D1F,
              "Files window open to Archive")
        drag(window, 208, 160, left + 540 - 208, top + 365 - 160)
        moved = archive / renamed.name
        until(moved.is_file, "file dropped from the desktop into Files")
        assert moved.read_text() == "Desktop drag\n" and not renamed.exists()
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: inline desktop naming, saved icon position and drag from desktop into Files")


def test_terminal_links(runtime):
    home = runtime / "terminal-link-home"
    home.mkdir()
    clicks = home / "clicks"
    clip = home / "demo video.mp4"
    run("ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=red:s=240x150:d=1",
        "-c:v", "mpeg4", "-threads", "1", str(clip))
    with server(runtime, home=home, desktop=True) as (process, address, window):
        env = dict(os.environ, HOME=str(home), SENIN_DISPLAY=str(address),
                   XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(home / ".config"))
        # The first label belongs to a mouse-aware TUI. The second explicitly
        # embeds a local file URI and should open Media without a PTY click.
        output = ("\x1b[?1049h\x1b[?1003h\x1b[?1006h\x1b[H"
                  "\x1b[48;2;197;30;119mWatch the updated demo\x1b[0m\r\n"
                  f"\x1b]8;;{clip.as_uri()}\x07Play video\x1b]8;;\x07").encode()
        program = ("import os,tty\ntty.setraw(0)\n"
                   f"os.write(1, {output!r})\n"
                   "with open('clicks', 'wb', buffering=0) as f:\n"
                   "    while data := os.read(0, 256): f.write(data)")
        app = subprocess.Popen([SERVER.with_name("senin-terminal"), "--exec",
                                sys.executable, "-c", program], env=env)
        try:
            until(lambda: bounds(window, 0xC51E77), "terminal link label")
            time.sleep(0.25)
            x, y, _, _ = bounds(window, 0xC51E77)
            drag(window, x + 12, y + 10, 72, 0)
            assert not clicks.read_bytes(), "text selection activated the label"
            mouse(window, x + 12, y + 10, "click", "1")
            expected = b"\x1b[<0;2;1M\x1b[<0;2;1m"
            until(lambda: clicks.read_bytes() == expected, "application received one click")
            mouse(window, x + 12, y + 33, "click", "1")
            until(lambda: any(((p >> 16) & 255) > 245 and (p & 65535) < 1024
                              for p in capture(window)[2][::100]), "video opened in Media")
            assert clicks.read_bytes() == expected
        finally:
            app.terminate()
            app.wait(timeout=8)
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: clickable terminal labels, selection, local file URI and video playback")


def test_terminal_pairs(runtime):
    home = runtime / "terminal-pairs"
    home.mkdir()
    with server(runtime, home=home) as (process, address, window):
        env = dict(os.environ, HOME=str(home), SHELL="/bin/sh", SENIN_DISPLAY=str(address),
                   XDG_RUNTIME_DIR=str(runtime), XDG_CONFIG_HOME=str(home / ".config"))
        app = subprocess.Popen([SERVER.with_name("senin-terminal")], env=env)
        try:
            def command(text):
                run("xdotool", "type", "--delay", "5", text)
                run("xdotool", "key", "Return")

            def measure(name):
                command(f"stty size > {name}; echo $$ > {name}pid")
                marker = home / (name + "pid")
                pid = until(lambda: marker.is_file() and marker.read_text().strip(), name)
                return read_terminal_size(home / name), pid

            until(lambda: bounds(window, 0x1C1D1F), "terminal mapped")
            left, top, _, _ = bounds(window, 0x1C1D1F)
            x, y = left - 1, top - 1
            stride, _, pixels = capture(window)
            # Measure an empty scanline inside the one-pixel window border.
            width = 2
            while pixels[(top + 90) * stride + x + width] == 0x1C1D1F:
                width += 1
            width += 1

            def click(dx, dy):
                mouse(window, x + dx, y + dy, "click", "1")

            original, first = measure("first")
            run("xdotool", "key", "ctrl+shift+t")
            time.sleep(.2)
            _, second = measure("second")
            assert first != second
            drag(window, x + 315, y + 22, -140, 0)
            right_size, pid = measure("right")
            assert pid == second and right_size[1] < original[1]
            click(80, 110)
            left_size, pid = measure("left")
            assert pid == first and left_size == right_size
            drag(window, x + width//2, y + 150, 90, 0)
            assert measure("wide")[0][1] > left_size[1]
            click(width - 220, 22)
            stacked, pid = measure("stacked")
            assert pid == first and stacked[0] < original[0] and stacked[1] == original[1]
            click(80, 255)
            assert measure("lower")[1] == second
            click(width - 220, 22)
            assert measure("single") == (original, second)
            run("xdotool", "key", "ctrl+shift+d")
            assert measure("again")[0] == right_size
            run("xdotool", "key", "ctrl+shift+t")
            time.sleep(.2)
            _, third = measure("third")
            run("xdotool", "key", "ctrl+shift+d")
            time.sleep(.2)
            other_size, fourth = measure("fourth")
            assert other_size == right_size and len({first, second, third, fourth}) == 4
            click(80, 110)
            assert measure("otherleft")[1] == third
            run("xdotool", "key", "ctrl+shift+w")
            assert measure("otherright") == (original, fourth)
            run("xdotool", "key", "ctrl+shift+w")
            assert measure("back") == (right_size, second)
            command("exit")
            time.sleep(.25)
            assert measure("restored") == (original, first)
            # Middle click targets the tab under the mouse, not the focused shell.
            run("xdotool", "key", "ctrl+shift+d")
            time.sleep(.2)
            split_size, survivor = measure("survivor")
            assert survivor != first and split_size == right_size
            mouse(window, x + 170, y + 100, "click", "2")
            assert measure("body") == (right_size, survivor)
            mouse(window, x + 170, y + 22, "click", "2")
            assert measure("unpaired") == (original, survivor)
            mouse(window, x + 170, y + 22, "click", "2")
            assert app.wait(timeout=5) == 0
        finally:
            if app.poll() is None:
                app.terminate()
                app.wait()
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS Terminal tab pairing, resizing, focus, split direction, shell exit and middle click")


def test_terminal(runtime):
    home = runtime / "terminal-home"
    home.mkdir()
    with server(runtime, home=home, desktop=True) as (process, address, window):
        until(lambda: capture(window)[2][0] != 0, "terminal desktop wallpaper")
        width, height, wallpaper = capture(window)
        left = (width - 900) * 3 // 5
        top = (height - 48 - 620) // 3
        sample = (top + 180) * width + left + 350
        run("xdotool", "key", "ctrl+shift+space")
        run("xdotool", "type", "terminal")
        run("xdotool", "key", "Return")
        until(lambda: capture(window)[2][sample] == 0x111719, "Senin Terminal pixels")

        def command(text):
            run("xdotool", "type", text)
            run("xdotool", "key", "Return")

        marker = home / "terminal-result"
        command(f"test -t 0 && test -t 1 && printf senin-terminal > {shlex.quote(str(marker))}")
        until(lambda: marker.is_file() and marker.read_text() == "senin-terminal", "command run on a PTY")
        command("printf '\\033[48;2;197;30;119m WIDE \\033[0m\\n'")
        until(lambda: bounds(window, 0xC51E77), "truecolor terminal output")

        ready, unexpected = home / "sleep-started", home / "sleep-finished"
        command(f": > {shlex.quote(str(ready))}; sleep 30 && : > {shlex.quote(str(unexpected))}")
        until(ready.is_file, "foreground job started")
        run("xdotool", "key", "ctrl+c")
        dimensions = home / "terminal-size"
        command(f"stty size > {shlex.quote(str(dimensions))}")
        initial = until(lambda: read_terminal_size(dimensions), "shell returned after Ctrl+C")
        assert not unexpected.exists()

        dock_sample = (height - 29) * width + (width - 368) // 2 + 7
        dock_before = capture(window)[2][dock_sample]
        assert capture(window)[2][top * width + left] == wallpaper[top * width + left], "rounded corner clips to wallpaper"
        mouse(window, left + 130, top + 22, "mousedown", "1")
        run("xdotool", "mousemove_relative", "40", "160")
        until(lambda: capture(window)[2][(top + 250) * width + left + 920] == 0x111719,
              "terminal toolbar drag follows pointer while held")
        assert capture(window)[2][dock_sample] == dock_before, "taskbar remains visible during drag"
        run("xdotool", "mousemove_relative", "--", "-40", "-160")
        until(lambda: capture(window)[2][dock_sample] == dock_before, "exposed taskbar restored during drag")
        run("xdotool", "mouseup", "1")

        mouse(window, left + 831, top + 16, "click", "1")
        until(lambda: capture(window)[2][200 * width + 18] == 0x111719, "terminal maximized")
        assert capture(window)[2][dock_sample] == dock_before, "maximized Terminal reserves taskbar"
        mouse(window, width // 2, height - 140)
        assert capture(window)[2][dock_sample] == dock_before, "taskbar remains visible away from edge"
        dimensions.unlink()
        command(f"stty size > {shlex.quote(str(dimensions))}")
        expanded = until(lambda: read_terminal_size(dimensions), "resized PTY dimensions")
        assert expanded[0] > initial[0] and expanded[1] > initial[1]

        command("exit")
        until(lambda: capture(window)[2][sample] == wallpaper[sample], "terminal closed after shell exit")
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: Senin Terminal launcher, PTY command, truecolor, Ctrl+C, PTY resize, shell exit")


def read_terminal_size(path):
    if path.is_file():
        values = path.read_text().split()
        if len(values) == 2:
            return tuple(map(int, values))
    return None


def test_editor(runtime):
    home = runtime / "editor-home"
    home.mkdir()
    note = home / "document.txt"
    with server(runtime, home=home, desktop=True) as (process, address, window):
        until(lambda: capture(window)[2][0] != 0, "editor desktop wallpaper")
        width, height, _ = capture(window)
        left, top = (width - 900) * 3 // 5, (height - 48 - 620) // 3
        run("xdotool", "key", "ctrl+shift+space")
        run("xdotool", "type", "editor")
        run("xdotool", "key", "Return")
        until(lambda: capture(window)[2][(top + 15) * width + left + 210] == 0x1E2736, "new editor window")
        def editor_path_dialog():
            return capture(window)[2][(top + 275) * width + left + 450] == 0x7BE2CE

        run("xdotool", "type", "A new document")
        mouse(window, left + 712, top + 22, "click", "1")
        until(editor_path_dialog, "toolbar Save opens the save dialog")
        run("xdotool", "type", "document.txt")
        run("xdotool", "key", "Return")
        until(lambda: note.is_file() and note.read_text() == "A new document", "new document saved")

        mouse(window, left + 623, top + 22, "click", "1")
        until(editor_path_dialog, "toolbar Open opens the file dialog")
        run("xdotool", "key", "Escape")
        until(lambda: not editor_path_dialog(), "open dialog dismissed")
        note.write_text("External change\n")
        run("xdotool", "type", "!")
        run("xdotool", "key", "ctrl+s")
        until(lambda: bounds(window, 0xF2ACA0), "visible conflict message")
        assert note.read_text() == "External change\n"
        run("xdotool", "key", "ctrl+shift+s")
        run("xdotool", "type", "copy.txt")
        run("xdotool", "key", "Return")
        copy = home / "copy.txt"
        until(lambda: copy.is_file() and copy.read_text() == "A new document!", "save a copy after conflict")
        mouse(window, left + 880, top + 22, "click", "1")
        until(lambda: capture(window)[2][(top + 15) * width + left + 210] != 0x1E2736,
              "right-side Close still works after using the toolbar")
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: Senin Editor launch, new document, external edit protected, save copy")


def test_settings(runtime):
    home = runtime / "settings-home"
    home.mkdir()
    preferences = home / ".config/senin/appearance.conf"
    preferences.parent.mkdir(parents=True)
    preferences.write_text("frame_limit=30\nunpinned_apps=2\ndock_order=3,1,0,2,4\n")

    def open_settings(window, query):
        run("xdotool", "key", "ctrl+shift+space")
        run("xdotool", "type", query)
        run("xdotool", "key", "Return")

    def locate(window, color):
        def find():
            width, height, pixels = capture(window)
            left = (width - 707) * 3 // 5
            top = (height - 44 - 527) // 3
            return (left, top) if pixels[(top + 48) * width + left + 480] == color else None
        return until(find, "Settings window and expected theme")

    def saved(*lines):
        return all(line in preferences.read_text().splitlines() for line in lines)

    with server(runtime, home=home, desktop=True) as (process, address, window):
        open_settings(window, "quick appearance")
        time.sleep(0.35)
        assert bounds(window, 0x505F68) is None, "legacy appearance panel is gone"
        run("xdotool", "key", "Escape")
        time.sleep(0.35)
        open_settings(window, "settings")
        left, top = locate(window, 0x1C1D1F)
        width, _, _ = capture(window)
        mouse(window, left + 270, top + 112, "click", "1")
        locate(window, 0xF6F6F7)
        run("xdotool", "key", "End")
        mouse(window, left + 657, top + 493, "click", "1")
        until(lambda: saved("light_theme=true", "reduce_motion=true", "unpinned_apps=226",
                            "dock_order=3,1,0,2,4,5,6,7"), "appearance preferences and existing dock order")

        mouse(window, left + 95, top + 100, "click", "1")
        mouse(window, left + 657, top + 110, "click", "1")
        mouse(window, left + 657, top + 167, "click", "1")
        until(lambda: saved("hide_desktop_items=true", "clock_24_hour=true"), "General desktop preferences")

        run("xdotool", "key", "ctrl+f")
        run("xdotool", "type", "refresh rate")
        run("xdotool", "key", "Return")
        mouse(window, left + 630, top + 200, "click", "1")
        assert "frame_limit=" not in preferences.read_text(), "obsolete frame cap removed"
        mouse(window, left + 48, top + 370, "click", "1")
        until(lambda: capture(window)[2][(top + 370) * width + left + 13] == 0xD7D8DC,
              "local Account selected from the sidebar")
        mouse(window, left + 679, top + 22, "click", "1")
        until(lambda: not bounds(window, 0xF6F6F7), "Settings window closed from its right control")
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()

    with server(runtime, home=home, desktop=True) as (process, address, window):
        open_settings(window, "appearance")
        locate(window, 0xF6F6F7)
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: Settings launcher, light theme, reduced motion, display controls and persistence")


def test_media(runtime):
    home = runtime / "media-home"
    home.mkdir()
    photo = home / "photo.png"
    clip = home / "clip.mp4"
    run("ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=960x540",
        "-frames:v", "1", "-threads", "1", str(home / "wallpaper.jpg"))
    run("ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=green:s=160x90",
        "-frames:v", "1", "-threads", "1", str(photo))
    run("ffmpeg", "-v", "error",
        "-f", "lavfi", "-i", "color=red:s=320x180:d=2:r=24",
        "-f", "lavfi", "-i", "color=blue:s=320x180:d=4:r=24",
        "-filter_complex", "[0:v][1:v]concat=n=2:v=1:a=0[v]",
        "-map", "[v]", "-c:v", "libx264", "-threads", "1", str(clip))

    with server(runtime, home=home, desktop=True) as (process, address, window):
        until(lambda: capture(window)[2][0] != 0, "media desktop wallpaper")
        width, height, _ = capture(window)
        left, top = (width - 900) * 3 // 5, (height - 48 - 620) // 3

        def launch(name):
            run("xdotool", "key", "ctrl+shift+space")
            run("xdotool", "type", name)
            run("xdotool", "key", "Return")

        launch("media")
        sample = (top + 350) * width + left + 445
        until(lambda: capture(window)[2][(top+110)*width+left+70] == 0x151B26, "Media window")
        run("xdotool", "key", "ctrl+o")
        run("xdotool", "type", photo.name)
        run("xdotool", "key", "Return")

        def channel_at(sample, channel):
            rgb = capture(window)[2][sample]
            red, green, blue = rgb >> 16, (rgb >> 8) & 255, rgb & 255
            return {"green": green > 100 and max(red, blue) < 20,
                    "red": red > 230 and max(green, blue) < 20,
                    "blue": blue > 230 and max(red, green) < 20}[channel]

        until(lambda: channel_at(sample, "green"), "PNG shown in Media")
        mouse(window, left + 880, top + 22, "click", "1")
        until(lambda: not channel_at(sample, "green"), "Media window closed")

        launch("files")
        until(lambda: (match := bounds(window, 0x151B26)) and match[2] - match[0] > 600,
              "Files window")
        def file_entries_shown():
            _, _, pixels = capture(window)
            return any(pixels[y * width + x] == 0x718C89
                       for y in range(top + 125, top + 175, 3)
                       for x in range(left + 220, left + 315, 3))

        until(file_entries_shown, "Files directory entries after thumbnail decoding", timeout=95)
        run("xdotool", "key", "Right", "Right", "Right", "Return")
        photo_left, photo_top = left + 48, top + 48

        def jpeg_shown():
            _, _, pixels = capture(window)
            margin = (photo_top + 302) * width + photo_left + 2
            colors = {
                pixels[(photo_top + y) * width + photo_left + x]
                for y in range(150, 490, 20)
                for x in range(170, 730, 20)
            }
            return pixels[margin] == 0x0D1214 and len(colors) > 25

        until(jpeg_shown, "test JPEG opened in Media from Files", timeout=65)
        mouse(window, photo_left + 880, photo_top + 22, "click", "1")
        until(lambda: not jpeg_shown(), "JPEG window closed")

        run("xdotool", "key", "Left", "Left", "Return")
        video_left, video_top = left + 72, top + 72
        video_sample = (video_top + 302) * width + video_left + 445
        until(lambda: channel_at(video_sample, "red"), "MP4 opened from Files with first frame", timeout=35)
        run("xdotool", "key", "space")
        until(lambda: channel_at(video_sample, "blue"), "Media plays successive MP4 frames")
        run("xdotool", "key", "space")
        run("xdotool", "key", "Left")
        until(lambda: channel_at(video_sample, "red"), "seek backward while paused")
        time.sleep(2.2)
        assert channel_at(video_sample, "red"), "pause holds the seeked frame"
        timeline_x = video_left + 110 + 510
        timeline_y = video_top + 620 - 63 + 32
        mouse(window, timeline_x, timeline_y, "click", "1")
        until(lambda: channel_at(video_sample, "blue"), "pointer seeks on the timeline")
        run("xdotool", "key", "alt+F4")
        assert process.wait(timeout=8) == 0 and not address.exists()
    print("PASS: Senin Media launcher, PNG, wallpaper JPEG and H.264 from Files, play, pause, keyboard and timeline seek")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as name:
        runtime = pathlib.Path(name)
        test_protocol(runtime)
        test_present_region(runtime)
        test_text_clipboard(runtime)
        test_x11_clipboard(runtime)
        test_desktop_thumbnails(runtime)
        test_files(runtime)
        test_desktop_items(runtime)
        test_files_hidden(runtime)
        test_files_home_guard(runtime)
        test_file_actions(runtime)
        test_desktop_selection(runtime)
        test_files_multi_selection(runtime)
        test_files_multi_drag(runtime)
        test_files_picker_selection(runtime)
        test_native_resize_cursors(runtime)
        test_files_video_thumbnails(runtime)
        test_file_drag_preview(runtime)
        test_desktop_inline(runtime)
        test_dock_menu(runtime)
        test_quick_settings(runtime)
        test_start_power(runtime)
        test_external_titlebar(runtime)
        test_x11_window_move(runtime)
        test_terminal_links(runtime)
        test_terminal_pairs(runtime)
        test_terminal(runtime)
        test_editor(runtime)
        test_settings(runtime)
        test_media(runtime)
