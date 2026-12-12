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
        w, h, _ = capture(window)
        sample = (h//2-13)*w+w//2-58
        run("xdotool", "keydown", "alt", "key", "Tab")
        until(lambda: capture(window)[2][sample] == 0x358BFF, "selected icon")
        run("xdotool", "key", "Escape", "keyup", "alt", "key", "x")
        assert struct.unpack("<IB", b.event(21)) == (ord("x"), 0)
        run("xdotool", "key", "alt+Tab", "key", "y")
        assert struct.unpack("<IB", a.event(21)) == (ord("y"), 0)
    print("PASS switcher preview, cancel and selection")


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


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as name:
        test_spaces(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_switcher(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_screenshot(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_recording(pathlib.Path(name))
