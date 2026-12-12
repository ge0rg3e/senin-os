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


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as name:
        test_spaces(pathlib.Path(name))
