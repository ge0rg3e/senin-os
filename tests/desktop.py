"""Native desktop shortcut tests. Run under Xvfb with Openbox."""
from nested import Client, bounds, capture, pathlib, run, server, struct, tempfile, until


def test_spaces(runtime):
    color = 0xDE6E46
    with server(runtime, home=runtime, desktop=True) as (_, address, window), Client(address) as client:
        client.send(1, struct.pack("<I", 1))
        client.send(2, b"Spaces")
        client.frame(bytes([222, 110, 70, 255]))
        original = until(lambda: bounds(window, color), "first desktop")
        run("xdotool", "key", "super+ctrl+Right")
        until(lambda: bounds(window, color) is None, "empty second desktop")
        run("xdotool", "key", "super+ctrl+Left")
        until(lambda: bounds(window, color) == original, "window restored")
        run("xdotool", "key", "super+ctrl+shift+Right")
        w, h, _ = capture(window)
        until(lambda: capture(window)[2][(h//2+12)*w+w//2-19] == 0x358BFF, "second desktop indicator")
        run("xdotool", "key", "x")
        assert struct.unpack("<IB", client.event(21)) == (ord("x"), 0)
        run("xdotool", "key", "super+ctrl+Left")
        until(lambda: bounds(window, color) is None, "original desktop now empty")
    print("PASS spaces, moving a window and preserving focus")


def test_switcher(runtime):
    with server(runtime, home=runtime, desktop=True) as (_, address, window), Client(address) as a, Client(address) as b:
        for index, client in enumerate((a, b)):
            client.send(1, struct.pack("<I", 1))
            client.send(2, f"Window {index}".encode())
            client.frame(bytes([222, 110, 70 + index, 255]))
            until(lambda: bounds(window, 0xDE6E46 + index), "mapped window")
        # A window title must yield no Start result. Enter keeps search open,
        # so only the key after Escape should reach the focused client.
        run("xdotool", "key", "ctrl+shift+space")
        run("xdotool", "type", "window 1")
        run("xdotool", "key", "Return", "key", "z", "key", "Escape", "key", "q")
        assert struct.unpack("<IB", b.event(21)) == (ord("q"), 0)
        w, h, _ = capture(window)
        sample = (h//2-13)*w+w//2-58
        run("xdotool", "keydown", "alt", "key", "Tab")
        until(lambda: capture(window)[2][sample] == 0x358BFF, "selected icon")
        run("xdotool", "key", "Escape", "keyup", "alt", "key", "x")
        assert struct.unpack("<IB", b.event(21)) == (ord("x"), 0)
        run("xdotool", "key", "alt+Tab", "key", "y")
        assert struct.unpack("<IB", a.event(21)) == (ord("y"), 0)
    print("PASS Start excludes window titles, Alt+Tab preview, cancel and selection")


def test_screenshot(runtime):
    directory = runtime / "Pictures/Screenshots"
    with server(runtime, home=runtime, desktop=True) as (_, address, window), Client(address) as client:
        client.send(1, struct.pack("<I", 1))
        client.send(2, b"Capture")
        client.frame(bytes([222, 110, 70, 255]))
        left, top, right, bottom = until(lambda: bounds(window, 0xDE6E46), "capture window")
        width, height, _ = capture(window)
        for key, size in (("3", (width, height)), ("4", (right-left+11, bottom-top+40))):
            existing = set(directory.glob("*.png"))
            run("xdotool", "key", "super+shift+" + key)
            path = until(lambda: next(iter(set(directory.glob("*.png"))-existing), None), "PNG file")
            until(lambda: path.stat().st_size > 32, "PNG header")
            assert struct.unpack_from(">II", path.read_bytes(), 16) == size
            assert path.stat().st_mode & 0o077 == 0
            rgb = run("ffmpeg", "-v", "error", "-i", str(path), "-vf", "crop=1:1", "-f", "rawvideo", "-pix_fmt", "rgb24", "-")
            assert rgb == bytes([222, 110, 70])
    print("PASS desktop and window PNG size, color and file permissions")


def test_recording(runtime):
    import time
    with server(runtime, home=runtime, desktop=True) as (_, _, window):
        run("xdotool", "key", "super+shift+5")
        until(lambda: bounds(window, 0xF03546), "recording badge")
        time.sleep(1.2)
        run("xdotool", "key", "super+shift+5")
        until(lambda: bounds(window, 0xF03546) is None, "recording stopped")
        video = until(lambda: next((runtime / "Videos").glob("*.mkv"), None), "recording")
        def frames():
            count = run("ffprobe", "-v", "error", "-count_frames", "-show_entries",
                        "stream=nb_read_frames", "-of", "csv=p=0", str(video))
            return count.strip().isdigit() and int(count) >= 2
        until(frames, "decodable frames")
    print("PASS video recording, indicator and stop")


def test_notifications(runtime):
    import time
    def notify():
        return run("busctl", "--user", "call", "org.freedesktop.Notifications",
                   "/org/freedesktop/Notifications", "org.freedesktop.Notifications",
                   "Notify", "susssasa{sv}i", "Senin", "0", "", "Hello", "Test message", "0", "0", "5000")
    with server(runtime, home=runtime, desktop=True) as (_, _, window):
        w, _, _ = capture(window)
        sample = 45*w+w-201
        pixel = lambda: capture(window)[2][sample]
        before = pixel()
        capture_before = capture(window)[2][215*w+w-201]
        assert until(notify, "notification service").startswith(b"u ")
        assert b"body" in run("busctl", "--user", "call", "org.freedesktop.Notifications",
                              "/org/freedesktop/Notifications", "org.freedesktop.Notifications",
                              "GetCapabilities")
        until(lambda: pixel() != before, "banner")
        run("xdotool", "key", "super+n", "key", "d")
        until(lambda: bounds(window, 0x358BFF), "Do Not Disturb enabled")
        run("xdotool", "key", "Escape")
        until(lambda: pixel() == before, "closed center")
        notify()
        time.sleep(.35)
        assert pixel() == before
        run("xdotool", "key", "super+n")
        until(lambda: capture(window)[2][215*w+w-201] != capture_before, "two items")
        run("xdotool", "key", "Delete")
        until(lambda: capture(window)[2][215*w+w-201] == capture_before, "cleared history")
        until(lambda: (runtime / ".config/senin/appearance.conf").exists(), "saved setting")
    restart = runtime / "restart"
    restart.mkdir(mode=0o700)
    with server(restart, home=runtime, desktop=True) as (_, _, window):
        run("xdotool", "key", "super+n")
        until(lambda: bounds(window, 0x358BFF), "restored Do Not Disturb")
    print("PASS application notifications, history and persistent Do Not Disturb")


def test_dock(runtime):
    from nested import mouse
    with server(runtime, home=runtime, desktop=True) as (_, _, window):
        run("xdotool", "key", "ctrl+shift+space")
        run("xdotool", "type", "settings")
        run("xdotool", "key", "Return")
        w, h, _ = capture(window)
        x, y = (w-900)*3//5, (h-74-710)//3
        until(lambda: capture(window)[2][(y+250)*w+x+480] == 0x171717, "Settings")
        mouse(window, x+846, y+220, "click", "1")
        path = runtime / ".config/senin/appearance.conf"
        until(lambda: path.exists() and "accent=4" in path.read_text(), "accent preference")
        run("xdotool", "key", "super+ctrl+Left")
        until(lambda: capture(window)[2][(h//2+12)*w+w//2-57] == 0x27BC9C, "green desktop indicator")
        mouse(window, x+90, y+146, "click", "1")
        mouse(window, x+840,y+205,"click","1")
        until(lambda: "large_text=1" in path.read_text(), "larger labels")
        mouse(window, x+90, y+214, "click", "1")
        mouse(window, x+840, y+205, "click", "1")
        until(lambda: path.exists() and "keep_dock=1" in path.read_text(), "dock visibility")
        run("xdotool", "key", "ctrl+f")
        run("xdotool", "type", "regional")
        run("xdotool", "key", "Return")
        mouse(window, x+840, y+203, "click", "1")
        until(lambda: "date_format=1" in path.read_text(), "Romanian date format")
        mouse(window, x+840, y+90, "click", "1")
        until(lambda: "clock_24_hour=true" in path.read_text(), "24-hour dock clock")
        run("xdotool", "key", "ctrl+f")
        run("xdotool", "type", "shortcuts")
        run("xdotool", "key", "Return")
        mouse(window, x+844,y+147,"click","1")
        until(lambda: "shortcut_notifications=1" in path.read_text(), "shortcut saved")
        baseline = capture(window)[2][70*w+w-60]
        run("xdotool", "key", "super+shift+n")
        until(lambda: capture(window)[2][70*w+w-60] != baseline, "remapped Notification Center")
        run("xdotool", "key", "Escape")
        # Check each panel's own header, independent of devices on the host.
        for query, color in [("printers", 0x687D98), ("default apps", 0x7754D7),
                             ("bluetooth", 0x107FF1), ("removable", 0x148B82),
                             ("users", 0x5367CF)]:
            run("xdotool", "key", "ctrl+f")
            run("xdotool", "type", query)
            run("xdotool", "key", "Return")
            until(lambda: capture(window)[2][(y+89)*w+x+266] == color, query)
        mouse(window, x+880, y+22, "click", "1")
        until(lambda: capture(window)[2][(y+250)*w+x+480] != 0x171717, "Settings closed")
    print("PASS Settings dock, accent preferences and service panels")


def test_wallpaper(runtime):
    from nested import mouse
    picture = runtime / "Desktop/Red.jpg"
    picture.parent.mkdir()
    run("ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=c=red:s=64x64", "-frames:v", "1", str(picture))
    with server(runtime, home=runtime, desktop=True) as (_, _, window):
        before = until(lambda: capture(window)[2][0], "initial background")
        mouse(window, 70,80,"click","3")
        run("xdotool", "key", "Up", "Return")
        until(lambda: capture(window)[2][0] >> 16 > 245, "red wallpaper")
        picture.unlink()
        mouse(window, 380,230,"click","3")
        run("xdotool", "key", "Up", "Return")
        until(lambda: capture(window)[2][0] == before, "restored default background")
    print("PASS custom JPEG wallpaper and reset")


def test_keyboard(runtime):
    from nested import mouse
    with server(runtime, home=runtime, desktop=True) as (_, address, window), Client(address) as client:
        client.send(1, struct.pack("<I", 1))
        client.send(2, b"Keyboard")
        client.frame(bytes([222, 110, 70, 255]))
        until(lambda: bounds(window, 0xDE6E46), "focused window")
        w, h, _ = capture(window)
        x, y = w//2-352, h-275
        run("xdotool", "key", "super+k")
        until(lambda: capture(window)[2][y*w+x] != 0xDE6E46, "keyboard")
        mouse(window, x,y+126,"click","1")
        mouse(window, x,y+84,"click","1")
        assert struct.unpack("<IB", client.event(21)) == (ord("A"), 1)
        mouse(window, x,y+84,"click","1")
        assert struct.unpack("<IB", client.event(21)) == (ord("a"), 0)
        mouse(window, x+704,y+168,"click","1")
        until(lambda: capture(window)[2][y*w+x] == 0xDE6E46, "keyboard dismissed")
    print("PASS on-screen keyboard, Shift, preserved focus and Hide")


def test_zoom(runtime):
    from nested import mouse
    with server(runtime, home=runtime, desktop=True) as (_, address, window), Client(address) as client:
        client.send(1, struct.pack("<I", 1))
        client.send(2, b"Zoom")
        client.frame(bytes([222, 110, 70, 255]))
        left, top, *_ = until(lambda: bounds(window, 0xDE6E46), "focused window")
        w, h, _ = capture(window)
        mouse(window, left+100, top+100)
        run("xdotool", "key", "super+alt+z")
        until(lambda: capture(window)[2][(h-50)*w+w-65] == 0xDE6E46, "magnified pixels")
        mouse(window, w-1, h-1)
        until(lambda: capture(window)[2][18*w+100] == 0xDCE9FE, "lens follows pointer")
        run("xdotool", "key", "super+alt+z")
        until(lambda: capture(window)[2][18*w+100] != 0xDCE9FE, "lens dismissed")
    print("PASS magnification, pointer tracking and dismissal")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as name:
        test_spaces(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_switcher(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_screenshot(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_recording(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_notifications(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_dock(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_wallpaper(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_keyboard(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_zoom(pathlib.Path(name))
