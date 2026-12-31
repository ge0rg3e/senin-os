"""Native desktop shortcut tests. Run under Xvfb with Openbox."""
import subprocess
from nested import Client, bounds, capture, pathlib, run, server, struct, tempfile, until


def test_adaptive_corners(runtime):
    color = 0xDE6E46
    rgba = bytes([222, 110, 70, 255])
    with server(runtime, home=runtime, desktop=True) as (_, address, window), Client(address) as client:
        client.send(1, struct.pack("<I", 2))  # Native client decorations
        client.send(2, b"Corners")
        fw, fh = client.frame(rgba)
        width, height, _ = capture(window)

        def matches(x, y, w, h, square, border=1):
            area = (x + border, y + border, x + w - 1 - border, y + h - 1 - border)
            if bounds(window, color) != area:
                return False
            _, _, pixels = capture(window)
            left, top, right, bottom = area
            return tuple(pixels[row * width + col] == color
                         for row in (top, bottom) for col in (left, right)) == square

        floating = ((width - fw) * 3 // 5, (height - 44 - fh) // 3, fw, fh, (False,) * 4)
        until(lambda: matches(*floating), "rounded floating window")
        run("xdotool", "key", "super+Right")
        w, h = client.frame(rgba)
        until(lambda: matches(width - w, 0, w, h, (False, True, False, True)), "exposed right half")
        run("xdotool", "key", "super+ctrl+Up")
        w, h = client.frame(rgba)
        until(lambda: matches(width - w, 0, w, h, (True, True, False, True)), "exposed upper right quarter")
        run("xdotool", "key", "super+Left")
        w, h = client.frame(rgba)
        exposed = (True, False, True, False)
        until(lambda: matches(0, 0, w, h, exposed), "exposed left half")
        with Client(address) as neighbor:
            neighbor.send(1, struct.pack("<I", 2))
            neighbor.send(2, b"Neighbor")
            other = bytes([59, 146, 223, 255])
            neighbor.frame(other)
            until(lambda: bounds(window, 0x3B92DF), "second window mapped")
            run("xdotool", "key", "super+Right")
            neighbor.frame(other)
            until(lambda: matches(0, 0, w, h, (True,) * 4), "full shared edge")
            run("xdotool", "key", "super+ctrl+Up")
            neighbor.frame(other)
            until(lambda: matches(0, 0, w, h, (True, True, True, False)), "only upper edge shared")
            run("xdotool", "key", "super+ctrl+Down")
            # Moving between equal-sized quarters sends no resize configure.
            until(lambda: matches(0, 0, w, h, (True, False, True, True)), "only lower edge shared")
        until(lambda: matches(0, 0, w, h, exposed), "corners restored after neighbor closes")
        run("xdotool", "key", "super+Up")
        w, h = client.frame(rgba)
        until(lambda: matches(0, 0, w, h, (True,) * 4, 0), "square maximized window")
        # Sending F11 by name can synthesize Alt on Xvfb's multi-level keymap.
        f11 = "95"
        run("xdotool", "key", f11)
        client.frame(rgba)
        until(lambda: matches(0, 0, width, height, (True,) * 4, 0), "borderless fullscreen")
        run("xdotool", "key", f11)
        client.frame(rgba)
        until(lambda: matches(0, 0, w, h, (True,) * 4, 0), "maximized after fullscreen")
        run("xdotool", "key", "super+Down")
        client.frame(rgba)
        until(lambda: matches(*floating), "rounded corners restored")
    print("PASS adaptive native corners during tiling, fullscreen and restore")


def test_file_picker(runtime):
    import os
    import time
    from nested import SERVER

    with server(runtime, "--session", home=runtime, desktop=True, x11_apps=True) as (_, address, window):
        root = run("xwininfo", "-root").decode().split("Window id: ")[1].split()[0]
        width, height, _ = capture(root)

        def above():
            return b"_NET_WM_STATE_ABOVE" in run("xprop", "-id", window, "_NET_WM_STATE")

        def buttons():
            pixels = capture(root)[2]
            return [pixels[y*width+width//2-100:y*width+width//2+100].tobytes()
                    for y in range(height-42, height-2)]

        until(lambda: len(set(b"".join(buttons()))) > 80, "taskbar icons painted")
        time.sleep(0.5)
        before = buttons()
        env = dict(os.environ, HOME=str(runtime), SENIN_DISPLAY=str(address))
        picker = subprocess.Popen([SERVER.with_name("senin-files"), "--pick-file", runtime], env=env)
        try:
            until(above, "picker raised above X11 apps")
            time.sleep(0.5)
            assert buttons() == before, "picker changed the taskbar"
            with Client(address) as native:
                native.send(1, struct.pack("<I", 1))
                native.frame(bytes.fromhex("de6e46ff"))
                until(lambda: bounds(root, 0xDE6E46), "native window behind picker")
                assert capture(root)[2][320*width+740] != 0xDE6E46
            app = subprocess.Popen(["xmessage", "-title", "Picker backdrop", "-bg", "#229977",
                                    "-geometry", "900x480+320+190", "External window"])
            try:
                other = until(lambda: run("xdotool", "search", "--onlyvisible", "--name",
                                          "^Picker backdrop$").decode().strip(), "external task")
                run("xdotool", "windowactivate", "--sync", other)
                time.sleep(0.5)
                assert capture(root)[2][320*width+740] != 0x229977
                picker.terminate()
                picker.wait(timeout=5)
                until(lambda: not above() and capture(root)[2][320*width+740] == 0x229977,
                      "external window exposed after picker closes")
            finally:
                app.terminate()
                app.wait()
        finally:
            picker.terminate()
            picker.wait()
    print("PASS file picker stays on top without a taskbar entry")


def test_single_desktop(runtime):
    with server(runtime, "--session", home=runtime, desktop=True, x11_apps=True) as (_, address, window), Client(address) as client:
        until(lambda: int(run("xdotool", "get_num_desktops")) == 1, "one X11 desktop")
        client.send(1, struct.pack("<I", 1))
        client.frame(bytes.fromhex("de6e46ff"))
        original = until(lambda: bounds(window, 0xDE6E46), "native window")
        for key in ("super+ctrl+Right", "super+ctrl+shift+Right", "ctrl+alt+Right"):
            run("xdotool", "key", key)
            assert bounds(window, 0xDE6E46) == original
            assert int(run("xdotool", "get_desktop")) == 0
    print("PASS single desktop for native and X11 windows")


def test_switcher(runtime):
    with server(runtime, home=runtime, desktop=True) as (_, address, window), Client(address) as a, Client(address) as b:
        for index, client in enumerate((a, b)):
            client.send(1, struct.pack("<I", 1))
            client.send(2, f"Window {index}".encode())
            client.frame(bytes([222, 110, 70 + index, 255]))
            until(lambda: bounds(window, 0xDE6E46 + index), "mapped window")
        # Neither direction of Super+Tab should cycle or deliver Tab to the client.
        for chord in ("super+Tab", "super+shift+Tab"):
            run("xdotool", "key", chord, "key", "q")
            assert struct.unpack("<IB", b.event(21)) == (ord("q"), 0)
        # A window title must yield no Start result. Enter keeps search open,
        # so only the key after Escape should reach the focused client.
        run("xdotool", "key", "ctrl+shift+space")
        run("xdotool", "type", "window 1")
        run("xdotool", "key", "Return", "key", "z", "key", "Escape", "key", "q")
        assert struct.unpack("<IB", b.event(21)) == (ord("q"), 0)
        run("xdotool", "key", "Super_L", "key", "z", "key", "Super_L", "key", "q")
        assert struct.unpack("<IB", b.event(21)) == (ord("q"), 0)
        w, h, _ = capture(window)

        def cards(selected):
            _, _, pixels = capture(window)
            for i, center in enumerate((w//2 - 137, w//2 + 137)):
                # Both windows overlap on the desktop. Each thumbnail must
                # show its own client, including the one behind the other.
                if pixels[(h//2 - 15)*w + center] != 0xDE6E46 + i:
                    return False
                if (pixels[(h//2 - 99)*w + center] == 0xF7BD65) != (i == selected):
                    return False
                caption = (pixels[row*w+col] for row in range(h//2-89, h//2-65)
                           for col in range(center-86, center+80))
                if not any((color & 0xC0C0C0) == 0xC0C0C0 for color in caption):
                    return False
            return True

        run("xdotool", "keydown", "alt", "key", "Tab")
        until(lambda: cards(0), "two titled window previews and first selection")
        run("xdotool", "key", "shift+Tab")
        until(lambda: cards(1), "backwards selection highlight")
        run("xdotool", "key", "Escape", "keyup", "alt", "key", "x")
        assert struct.unpack("<IB", b.event(21)) == (ord("x"), 0)
        run("xdotool", "key", "alt+Tab", "key", "y")
        assert struct.unpack("<IB", a.event(21)) == (ord("y"), 0)
        from nested import mouse
        run("xdotool", "keydown", "alt", "key", "Tab")
        until(lambda: cards(1), "keyboard selection")
        mouse(window, w//2 - 137, h//2)
        until(lambda: cards(0), "pointer moves the selection border")
        mouse(window, w//2 + 137, h//2)
        until(lambda: cards(1), "pointer moves back to second card")
        run("xdotool", "key", "Tab")
        until(lambda: cards(0), "keyboard retakes selection with pointer stationary")
        run("xdotool", "click", "1")
        until(lambda: not cards(0) and not cards(1), "click dismisses switcher before Alt release", timeout=3)
        run("xdotool", "keyup", "alt", "key", "j")
        assert struct.unpack("<IB", b.event(21)) == (ord("j"), 0)
        run("xdotool", "keydown", "alt", "key", "Tab")
        until(lambda: cards(0), "stationary pointer preserves keyboard selection")
        mouse(window, w//2 + 130, h//2)
        until(lambda: cards(1), "hover before releasing Alt")
        run("xdotool", "keyup", "alt", "key", "k")
        assert struct.unpack("<IB", b.event(21)) == (ord("k"), 0)
        run("xdotool", "keydown", "alt", "key", "Tab")
        until(lambda: cards(0), "switcher reopened for close")
        close_x, close_y = w//2 + 137 + 110, h//2 - 77
        mouse(window, close_x, close_y)
        def red_button():
            return capture(window)[2][(close_y - 6)*w + close_x] == 0xC4353D
        until(red_button, "red close button on the second card")
        run("xdotool", "mousedown", "1")
        mouse(window, w//2 + 137, h//2, "mouseup", "1")
        until(lambda: not red_button() and cards(1), "dragging off close cancels")
        mouse(window, close_x, close_y, "click", "1")
        assert b.event(22) == b""
        run("xdotool", "keyup", "alt")
    print("PASS Start search and Alt+Tab keyboard, hover, selection and close")


def test_external_switch_order(runtime):
    from nested import mouse
    with server(runtime, "--session", home=runtime, desktop=True, x11_apps=True) as (_, address, window), \
            Client(address) as first, Client(address) as second:
        root = run("xwininfo", "-root").decode().split("Window id: ")[1].split()[0]
        width, height, _ = capture(root)
        for i, client in enumerate((first, second)):
            client.send(1, struct.pack("<I", 1))
            client.send(2, f"Native {i}".encode())
            client.frame(bytes([222, 110, 70 + i, 255]))
            until(lambda: bounds(root, 0xDE6E46 + i), "native window mapped")
        # Sample the overlap and the strip of the second client beyond the first.
        x, y, right, _ = bounds(root, 0xDE6E47)
        overlap = (y + 90) * width + x + 120
        strip = (y + 90) * width + right - 8

        def visible():
            pixels = capture(root)[2]
            return pixels[overlap], pixels[strip]

        external = subprocess.Popen(["xmessage", "-title", "Stack test", "-bg", "#229977",
                                     "-geometry", "650x430+120+100", "External window"])
        try:
            other = until(lambda: run("xdotool", "search", "--onlyvisible", "--name",
                                      "^Stack test$").decode().strip(), "external window")
            run("xdotool", "windowactivate", "--sync", other)
            left, top, _, _ = until(lambda: bounds(root, 0x229977), "external window painted")
            mouse(root, left + 150, top - 12, "click", "--repeat", "2", "--delay", "70", "1")
            until(lambda: visible() == (0x229977, 0x229977), "maximized external window")
            for _ in range(2):
                run("xdotool", "key", "alt+Tab")
                until(lambda: visible() == (0xDE6E46, 0x229977), "only the selected native window raised")
                run("xdotool", "key", "x")
                assert struct.unpack("<IB", first.event(21)) == (ord("x"), 0)
                # The exposed strip must still receive clicks in the external app.
                mouse(root, right - 8, y + 90, "click", "1")
                until(lambda: visible() == (0x229977, 0x229977), "external window reactivated")
            run("xdotool", "key", "alt+Tab")
            until(lambda: visible() == (0xDE6E46, 0x229977), "native window selected again")
            # The X11 client is the third card. Confirm focus before releasing Alt.
            run("xdotool", "keydown", "alt", "key", "Tab")
            center = width//2 + 274
            until(lambda: capture(root)[2][(height//2-15)*width+center] == 0x229977,
                  "external thumbnail above native window")
            mouse(root, center, height//2)
            until(lambda: capture(root)[2][(height//2-99)*width+center] == 0xF7BD65,
                  "external card hover border")
            run("xdotool", "click", "1")
            until(lambda: run("xdotool", "getactivewindow").decode().strip() == other,
                  "click activates external window while holding Alt", timeout=4)
            run("xdotool", "keyup", "alt", "key", "alt+Tab")
            until(lambda: visible() == (0xDE6E46, 0x229977), "native activation after mouse switch")
            first.socket.close()
            until(lambda: run("xdotool", "getactivewindow").decode().strip() == other,
                  "closing the selected window restores external focus")
            assert visible() == (0x229977, 0x229977)
        finally:
            external.terminate()
            external.wait()
        until(lambda: visible() == (0xDE6E47, 0xDE6E47), "background native window still open")
        until(lambda: run("xdotool", "getactivewindow").decode().strip() == window,
              "native keyboard focus restored")
        run("xdotool", "key", "y")
        assert struct.unpack("<IB", second.event(21)) == (ord("y"), 0)
    print("PASS switching to one native window above a maximized external app")


def test_external_native_exposure(runtime):
    import os
    import signal
    import time

    with server(runtime, "--session", home=runtime, desktop=True, x11_apps=True) as (desktop, address, _), Client(address) as client:
        root = run("xwininfo", "-root").decode().split("Window id: ")[1].split()[0]
        client.send(1, struct.pack("<I", 1))
        client.frame(bytes.fromhex("de6e46ff"))
        width, _, _ = capture(root)
        samples = [320 * width + x for x in (560, 840)]

        def covered_by(color):
            pixels = capture(root)[2]
            return all(pixels[i] == color for i in samples)

        until(lambda: covered_by(0xDE6E46), "native pixels behind both edges")
        app = subprocess.Popen(["xmessage", "-title", "Exposure test", "-bg", "#229977",
                                "-geometry", "520x300+460+200", "External window"])
        try:
            other = until(lambda: run("xdotool", "search", "--onlyvisible", "--name",
                                      "^Exposure test$").decode().strip(), "external window")
            run("xdotool", "windowactivate", "--sync", other)
            until(lambda: covered_by(0x229977), "X11 window over native content")
            time.sleep(0.4)  # Let the opening animation and stacking updates settle.
            # Freeze presentation so a later desktop redraw cannot hide a stale cutout.
            desktop.send_signal(signal.SIGSTOP)
            try:
                assert os.WIFSTOPPED(os.waitpid(desktop.pid, os.WUNTRACED)[1])
                # A click outside the external frame must wait for Senin
                # to install its cutouts, even if a frame takes a long time.
                run("xdotool", "mousemove", "90", "320", "click", "1")
                assert covered_by(0x229977), "Openbox raised the unprepared desktop"
                run("xdotool", "windowsize", "--sync", other, "230", "300")
                pixels = capture(root)[2]
                assert pixels[samples[1]] == 0xDE6E46, "resize exposed a hole in the native window"
                assert pixels[samples[0]] == 0x229977
                run("xdotool", "windowmove", "--sync", other, "1100", "200")
                assert covered_by(0xDE6E46), "move exposed a hole in the native window"
            finally:
                desktop.send_signal(signal.SIGCONT)
        finally:
            app.terminate()
            app.wait(timeout=8)
    print("PASS native pixels survive X11 resize and movement without a desktop repaint")


def test_external_menus(runtime):
    from nested import mouse
    with server(runtime, "--session", home=runtime, desktop=True, x11_apps=True) as (_, address, window), Client(address) as client:
        root = run("xwininfo", "-root").decode().split("Window id: ")[1].split()[0]
        client.send(1, struct.pack("<I", 1))
        client.send(2, b"Native test")
        client.frame(bytes([222, 110, 70, 255]))
        width, height, _ = capture(root)

        def pixel(x, y):
            return capture(root)[2][y * width + x]

        # Sample the overlap above Start, where only the two clients can paint.
        until(lambda: pixel(560, 320) == 0xDE6E46, "native window")
        app = subprocess.Popen(["xmessage", "-title", "Menu test", "-bg", "#229977",
                                "-geometry", "790x480+245+118", "External window"])
        try:
            other = until(lambda: run("xdotool", "search", "--onlyvisible", "--name",
                                      "^Menu test$").decode().strip(), "external window")
            run("xdotool", "windowactivate", "--sync", other)
            until(lambda: pixel(560, 320) == 0x229977, "external window above native client")

            def check_front():
                assert run("xdotool", "getactivewindow").decode().strip() == other
                assert pixel(560, 320) == 0x229977, "native desktop raised over external app"

            # The right side of the native 250 px menu reaches past Openbox's
            # old client menu. It must leave the external client focused.
            import time
            time.sleep(1)  # Wait for the opening animation to release the frame.
            mouse(root, 300, 137, "click", "3")
            until(lambda: pixel(517, 229) == 0x232426, "Senin title bar menu")
            check_front()
            run("xdotool", "key", "Escape")
            until(lambda: pixel(517, 229) == 0x229977, "window menu dismissed")
            run("xdotool", "key", "alt+space")
            until(lambda: pixel(517, 229) == 0x232426, "keyboard window menu")
            run("xdotool", "key", "Down", "Down", "Return")
            def maximized():
                return b"MAXIMIZED_VERT" in run("xprop", "-id", other, "_NET_WM_STATE")
            until(maximized, "maximize from window menu")
            run("xdotool", "key", "alt+space")
            until(lambda: pixel(517, 229) == 0x232426, "maximized window menu")
            run("xdotool", "key", "Down", "Down", "Return")
            until(lambda: not maximized() and pixel(517, 229) == 0x229977, "restore from menu")

            # Start, three default pins, native test window and external test window.
            start = width // 2 - 110
            bar = height - 22
            for name, action, x, y in [
                ("Super", ("key", "Super_L"), 800, 805),
                ("Start button", ("mousemove", str(start), str(bar), "click", "1"), 800, 805),
                ("taskbar menu", ("mousemove", "40", str(bar), "click", "3"), 92, 909),
                ("desktop menu", ("mousemove", "45", "185", "click", "3"), 70, 210),
            ]:
                before = pixel(x, y)
                run("xdotool", *action)
                until(lambda: pixel(x, y) != before, name)
                check_front()
                if name == "Start button":
                    mouse(root, 320, 320, "click", "1")
                else:
                    run("xdotool", "key", "Escape")
                until(lambda: pixel(x, y) == before, name + " dismissed")
                check_front()

            # An explicit menu selection should still activate its native window.
            native = start + 4 * 44
            before = pixel(native + 20, bar - 85)
            mouse(root, native, bar, "click", "3")
            until(lambda: pixel(native + 20, bar - 85) != before, "native task menu")
            check_front()
            mouse(root, native + 20, bar - 85, "click", "1")
            until(lambda: pixel(560, 320) == 0xDE6E46, "selected native window raised")
            mouse(root, 320, 320, "click", "3")
            until(lambda: pixel(560, 320) == 0x229977, "regular X11 right-click activation")
        finally:
            app.terminate()
            app.wait()
    print("PASS shell menus preserve external focus and stacking until an app is selected")


def test_external_taskbar_order(home):
    from nested import drag, mouse
    applications = home / ".local/share/applications"
    applications.mkdir(parents=True)
    (applications / "menu-test.desktop").write_text(
        "[Desktop Entry]\nType=Application\nName=Menu test\nExec=/usr/bin/true\nStartupWMClass=Xmessage\n"
    )
    settings = home / ".config/senin/appearance.conf"
    for restart in (False, True):
        runtime = home / str(restart)
        runtime.mkdir(mode=0o700)
        with server(runtime, "--session", home=home, desktop=True, x11_apps=True):
            root = run("xwininfo", "-root").decode().split("Window id: ")[1].split()[0]
            width, height, _ = capture(root)
            # Five buttons including Start. Move the last one ahead of Terminal.
            first, last, y = width // 2 - 44, width // 2 + 88, height - 22
            app = subprocess.Popen(["xmessage", "-title", "Drag test", "-bg", "#229977",
                                    "-geometry", "360x220+20+20", "External window"])
            try:
                other = until(lambda: run("xdotool", "search", "--onlyvisible", "--name",
                                          "^Drag test$").decode().strip(), "external task")
                run("xdotool", "windowactivate", "--sync", other)

                def active_at(x):
                    return capture(root)[2][(height - 5) * width + x] == 0xF7BD65

                until(lambda: active_at(first if restart else last), "active external task button")
                if not restart:
                    drag(root, last, y, first - last, 0)
                    until(lambda: active_at(first), "external task moved before Terminal")
                    assert run("xdotool", "getactivewindow").decode().strip() == other
                mouse(root, first, y, "click", "1")
                until(lambda: bounds(root, 0x229977) is None, "minimize from moved icon")
                mouse(root, first, y, "click", "1")
                until(lambda: bounds(root, 0x229977), "restore from moved icon")
                if not restart:
                    mouse(root, first, y, "click", "3")
                    run("xdotool", "key", "Down", "Down", "Return")
                    until(lambda: settings.exists() and "external_pin=menu-test" in settings.read_text(),
                          "pin external task in place")
            finally:
                app.terminate()
                app.wait()
            if restart:
                until(lambda: bounds(root, 0x229977) is None and not active_at(first), "closed pinned app")
                drag(root, first, y, last - first, 0)
                until(lambda: "external_slots=5" in settings.read_text().splitlines(),
                      "closed external launcher moved after Settings")
    print("PASS running and closed external task drag, minimize, restore and pin persistence")


def test_snap_preview(runtime):
    import re
    import time

    with server(runtime, "--session", home=runtime, desktop=True, x11_apps=True) as (_, address, _):
        root = run("xwininfo", "-root").decode().split("Window id: ")[1].split()[0]
        w, h, _ = capture(root)
        h -= 44

        def border(x, y):
            return capture(root)[2][y * w + x] == 0xA9D2FF

        app = subprocess.Popen(
            [
                "xmessage",
                "-title",
                "Snap test",
                "-bg",
                "#229977",
                "-geometry",
                "550x320+90+80",
                "External window",
            ]
        )
        try:
            other = until(
                lambda: run("xdotool", "search", "--onlyvisible", "--name", "^Snap test$")
                .decode()
                .split()[0],
                "external window",
            )
            run("xdotool", "windowactivate", "--sync", other)
            time.sleep(0.65)
            info = run("xwininfo", "-id", other).decode()
            x, y = map(int, re.findall(r"Absolute upper-left [XY]:\s+(-?\d+)", info))
            run(
                "xdotool",
                "mousemove",
                str(x + 120),
                str(y - 10),
                "mousedown",
                "1",
                "mousemove_relative",
                "12",
                "1",
            )
            time.sleep(0.18)
            run("xdotool", "mousemove", "1", "400")
            until(lambda: border(w // 2 - 6, 100), "left snap on X11", timeout=4)
            run("xdotool", "mousemove", "550", "400")
            until(lambda: not border(w // 2 - 6, 100), "clear on exit", timeout=4)
            run("xdotool", "mousemove", str(w - 1), "1")
            until(lambda: border(w // 2 + 5, h // 2 - 6), "corner on X11", timeout=4)
            run("xdotool", "mousemove", str(w // 2), "1")
            until(lambda: border(5, h - 10), "maximize on X11", timeout=4)
            run("xdotool", "mouseup", "1")
            until(
                lambda: b"_NET_WM_STATE_MAXIMIZED_VERT" in run("xprop", "-id", other, "_NET_WM_STATE"),
                "maximize after release",
                timeout=4,
            )
            until(lambda: not border(5, h - 10), "clear after release", timeout=4)
            time.sleep(0.5)
            with Client(address) as client:
                client.send(1, struct.pack("<I", 1))
                client.frame(bytes.fromhex("de6e46ff"))
                time.sleep(0.65)
                if not bounds(root, 0xDE6E46):
                    run("xdotool", "key", "alt+Tab")
                until(lambda: bounds(root, 0xDE6E46), "native on top", timeout=5)
                time.sleep(0.5)
                x, y, _, _ = bounds(root, 0xDE6E46)
                run(
                    "xdotool",
                    "mousemove",
                    str(x + 120),
                    str(y - 15),
                    "mousedown",
                    "1",
                    "mousemove_relative",
                    "20",
                    "5",
                )
                time.sleep(0.2)
                run("xdotool", "mousemove", str(w - 1), "400")
                until(lambda: border(w // 2 + 5, 100), "native on maximized X11", timeout=4)
                run("xdotool", "mouseup", "1")
                client.frame(bytes.fromhex("de6e46ff"))
                until(lambda: not border(w // 2 + 5, 100), "native clear", timeout=4)
        finally:
            run("xdotool", "mouseup", "1")
            app.terminate()
            app.wait()
    print("PASS snap previews for X11 and native windows")


def test_external_placement(runtime):
    import re
    import time
    with server(runtime, "--session", home=runtime, desktop=True, x11_apps=True):
        app = subprocess.Popen(["xmessage", "-title", "Placement test", "-geometry",
                                "550x320+90+80", "External window"])
        try:
            window = until(lambda: run("xdotool", "search", "--onlyvisible", "--name",
                                       "^Placement test$").decode().split()[0], "external window")
            run("xdotool", "windowactivate", "--sync", window)
            def frame():
                info = run("xwininfo", "-id", window).decode()
                x, y, w, h = map(int, re.findall(r"(?:Absolute upper-left [XY]|Width|Height):\s+(-?\d+)", info))
                borders = run("xprop", "-id", window, "_NET_FRAME_EXTENTS").split(b"=")[1]
                l, r, t, b = map(int, borders.split(b","))
                return x-l, y-t, w+l+r, h+t+b

            w, h = map(int, run("xdotool", "getdisplaygeometry").split())
            h -= 44
            original = frame()
            time.sleep(.25)
            for key, target in [
                ("super+Left", (0, 0, w//2, h)),
                ("super+ctrl+Down", (0, h//2, w//2, h-h//2)),
                ("super+Right", (w//2, 0, w-w//2, h)),
                ("super+ctrl+Up", (w//2, 0, w-w//2, h//2)),
                ("super+Down", original),
                ("super+Up", (0, 0, w, h)),
                ("super+Left", (0, 0, w//2, h)),
                ("super+Up", (0, 0, w, h)),
            ]:
                run("xdotool", "key", key)
                until(lambda: frame() == target, f"external {key} {target}", timeout=4)
            run("xdotool", "mousemove", str(w//2), "10", "mousedown", "1",
                "mousemove_relative", "9", "2")
            until(lambda: frame()[2:] == original[2:], "restore on title drag", timeout=4)
            run("xdotool", "mousemove", str(w//2+100), "180")
            until(lambda: frame()[1] > 120, "follow pointer after restore", timeout=4)
            run("xdotool", "mouseup", "1")
            released = frame()
            run("xdotool", "mousemove", "44", "200")
            time.sleep(.12)
            assert frame() == released
            run("xdotool", "key", "super+Down")
            until(lambda: b"_NET_WM_STATE_HIDDEN" in run("xprop", "-id", window, "_NET_WM_STATE"),
                  "minimize external window", timeout=4)
        finally:
            run("xdotool", "mouseup", "1")
            app.terminate()
            app.wait()
    print("PASS external halves, quarters, maximize, restore, drag and minimize")


def test_external_preview(runtime):
    with server(runtime, "--session", home=runtime, desktop=True, x11_apps=True):
        root = run("xwininfo", "-root").decode().split("Window id: ")[1].split()[0]
        app = subprocess.Popen(["xmessage", "-title", "Preview test", "-bg", "#229977",
                                "-geometry", "360x220+20+20", "External window"])
        try:
            other = until(lambda: run("xdotool", "search", "--onlyvisible", "--name",
                                      "^Preview test$").decode().split()[0], "external window")
            run("xdotool", "windowactivate", "--sync", other)
            until(lambda: bounds(root, 0x229977), "external window painted")
            w, h, _ = capture(root)
            run("xdotool", "keydown", "alt", "key", "Tab")
            # The real X11 window is far from the center of the output.
            until(lambda: capture(root)[2][(h//2-15)*w+w//2] == 0x229977, "X11 preview")
        finally:
            run("xdotool", "key", "Escape", "keyup", "alt")
            app.terminate()
            app.wait()
    print("PASS external X11 window preview")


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


def test_capture_shortcuts(runtime):
    from x11_clipboard import clipboard_png
    directory = runtime / "Pictures/Screenshots"
    with server(runtime, "--session", home=runtime, desktop=True, x11_apps=True):
        def screenshots():
            return set(directory.glob("*.png"))

        def check(before, size):
            path = until(lambda: next(iter(screenshots() - before), None), "new screenshot")
            until(lambda: path.stat().st_size > 32, "screenshot data")
            assert struct.unpack_from(">II", path.read_bytes(), 16) == size
            assert path.stat().st_mode & 0o077 == 0
            until(lambda: clipboard_png() == path.read_bytes(), "clipboard matches screenshot")
            return path

        full = tuple(map(int, run("xdotool", "getdisplaygeometry").split()))
        run("xdotool", "key", "Print")
        first = check(set(), full)
        run("xdotool", "key", "Super_L+Shift_L+s", "sleep", "0.2",
            "mousemove", "400", "300", "mousedown", "1",
            "mousemove", "100", "150", "mouseup", "1")
        crop = check({first}, (300, 150))
        run("xdotool", "key", "Super_L+Shift_L+s", "sleep", "0.2",
            "mousemove", "100", "150", "mousedown", "1", "mousemove", "250", "200",
            "key", "Escape", "mouseup", "1", "sleep", "0.3")
        assert screenshots() == {first, crop}
        assert clipboard_png() == crop.read_bytes()
    print("PASS Print Screen, reverse region drag, PNG clipboard and cancellation")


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
    def quiet_icon(window, count):
        w, h, pixels = capture(window)
        y = h - 60 - 274 - 52 - 63 * max(count, 1) + 31
        return any(pixels[row*w+x] == 0xF7BD65
                   for row in range(y-9, y+10) for x in range(w-53, w-34))

    apps = runtime / ".local/share/applications"
    apps.mkdir(parents=True, exist_ok=True)
    opened = runtime / "opened"
    (apps / "notice-test.desktop").write_text(
        f"[Desktop Entry]\nType=Application\nName=Notice Test\nExec=/usr/bin/touch {opened}\nX-Senin-Native=true\n")
    with server(runtime, home=runtime, desktop=True) as (_, _, window):
        w, h, _ = capture(window)
        sample = 45*w+w-201
        pixel = lambda: capture(window)[2][sample]
        before = until(pixel, "initial wallpaper")
        assert until(notify, "notification service").startswith(b"u ")
        capabilities = run("busctl", "--user", "call", "org.freedesktop.Notifications",
                           "/org/freedesktop/Notifications", "org.freedesktop.Notifications",
                           "GetCapabilities")
        assert b"body" in capabilities and b"actions" in capabilities
        until(lambda: pixel() != before, "banner")
        run("xdotool", "key", "super+n", "key", "d")
        until(lambda: quiet_icon(window, 1), "Do Not Disturb enabled")
        run("xdotool", "key", "Escape")
        until(lambda: pixel() == before, "closed center")
        notify()
        time.sleep(.35)
        assert pixel() == before
        run("xdotool", "key", "super+n")
        until(lambda: quiet_icon(window, 2), "two items")
        run("xdotool", "key", "Delete")
        until(lambda: quiet_icon(window, 0), "cleared history")
        row = lambda: capture(window)[2][(h-365)*w+w-385:(h-365)*w+w-100]
        empty = row()
        run("busctl", "--user", "call", "org.freedesktop.Notifications",
            "/org/freedesktop/Notifications", "org.freedesktop.Notifications",
            "Notify", "susssasa{sv}i", "Test", "0", "", "Message", "Open me",
            "0", "1", "desktop-entry", "s", "notice-test", "5000")
        until(lambda: row() != empty, "new history row")
        run("xdotool", "mousemove", "--window", window, str(w-200), str(h-365), "click", "1")
        until(opened.exists, "launch notification sender from history", timeout=5)
        until(lambda: (runtime / ".config/senin/appearance.conf").exists(), "saved setting")
    restart = runtime / "restart"
    restart.mkdir(mode=0o700)
    with server(restart, home=runtime, desktop=True) as (_, _, window):
        run("xdotool", "key", "super+n")
        until(lambda: quiet_icon(window, 1), "restored Do Not Disturb")
    print("PASS application notifications, history and persistent Do Not Disturb")


def test_taskbar(runtime):
    from nested import mouse
    with server(runtime, home=runtime, desktop=True) as (_, _, window):
        run("xdotool", "key", "ctrl+shift+space")
        run("xdotool", "type", "settings")
        run("xdotool", "key", "Return")
        w, h, _ = capture(window)
        x, y = (w-707)*3//5, (h-44-527)//3
        until(lambda: capture(window)[2][(y+250)*w+x+480] == 0x1C1D1F, "Settings")
        mouse(window, x+564, y+199, "click", "1")
        path = runtime / ".config/senin/appearance.conf"
        until(lambda: path.exists() and "accent=1" in path.read_text(), "accent preference")
        run("xdotool", "key", "End")
        mouse(window, x+658, y+359, "click", "1")
        until(lambda: "large_text=1" in path.read_text(), "larger labels")
        mouse(window, x+565, y+314, "click", "1")
        until(lambda: "compact=1" in path.read_text(), "compact spacing")
        mouse(window, x+671, y+449, "click", "1")
        until(lambda: "liquid_glass=true" in path.read_text(), "enable transparency")
        mouse(window, x+671, y+449, "click", "1")
        until(lambda: "liquid_glass=false" in path.read_text(), "restore opaque taskbar")
        mouse(window, 20, 20)
        until(lambda: capture(window)[2][(h-15)*w+90] == 0x151618, "fixed taskbar")
        run("xdotool", "key", "ctrl+f")
        run("xdotool", "type", "regional")
        run("xdotool", "key", "Return")
        mouse(window, x+606, y+166, "click", "1")
        run("xdotool", "type", "romania")
        run("xdotool", "key", "Return")
        until(lambda: "date_format=1" in path.read_text(), "Romanian date format")
        mouse(window, x+657, y+110, "click", "1")
        until(lambda: "clock_24_hour=true" in path.read_text(), "24-hour taskbar clock")
        run("xdotool", "key", "ctrl+f")
        run("xdotool", "type", "shortcuts")
        run("xdotool", "key", "Return")
        mouse(window, x+658,y+166,"click","1")
        run("xdotool", "key", "Down", "Return")
        until(lambda: "shortcut_notifications=1" in path.read_text(), "shortcut saved")
        baseline = capture(window)[2][(h-92)*w+w-60]
        run("xdotool", "key", "super+shift+n")
        until(lambda: capture(window)[2][(h-92)*w+w-60] != baseline, "remapped Notification Center")
        run("xdotool", "key", "Escape")
        # Check each panel's own header, independent of devices on the host.
        for query in ["printers", "default apps", "bluetooth", "removable", "users", "sound"]:
            run("xdotool", "key", "ctrl+f")
            run("xdotool", "type", query)
            run("xdotool", "key", "Return")
            def badge_visible():
                pixels = capture(window)[2]
                return any(0x76D4B8 in pixels[row*w+x+229:row*w+x+269]
                           for row in range(y+100, y+140))
            until(badge_visible, query)
        mouse(window, x+679, y+22, "click", "1")
        until(lambda: capture(window)[2][(y+250)*w+x+480] != 0x1C1D1F, "Settings closed")
    print("PASS Settings taskbar, accent preferences and service panels")


def test_wallpaper(runtime):
    from nested import mouse
    picture = runtime / "Desktop/Red.jpg"
    picture.parent.mkdir()
    run("ffmpeg", "-v", "error", "-f", "lavfi", "-i", "color=c=red:s=64x64", "-frames:v", "1", str(picture))
    with server(runtime, home=runtime, desktop=True) as (_, _, window):
        before = until(lambda: capture(window)[2][0], "initial background")
        mouse(window, 70,80,"click","3")
        run("xdotool", "key", "Down", "Down", "Down", "Return")
        until(lambda: capture(window)[2][0] >> 16 > 245, "red wallpaper")
        picture.unlink()
        mouse(window, 380,230,"click","3")
        # Reset wallpaper precedes the Icon size submenu.
        run("xdotool", "key", "Up", "Up", "Return")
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
        test_adaptive_corners(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_file_picker(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_single_desktop(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_switcher(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_external_switch_order(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_external_native_exposure(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_external_menus(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_external_taskbar_order(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_external_preview(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_external_placement(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_snap_preview(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_screenshot(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_capture_shortcuts(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_recording(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_notifications(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_taskbar(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_wallpaper(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_keyboard(pathlib.Path(name))
    with tempfile.TemporaryDirectory() as name:
        test_zoom(pathlib.Path(name))
