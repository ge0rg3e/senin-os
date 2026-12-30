"""Run the release desktop under a private Xvfb host and drive Senin's launcher."""
import os
from pathlib import Path
import signal
import struct
import subprocess
import sys
import tempfile
import time

from nested import Client, capture, mouse, run, until
from wayland_browser import MOTION, samples


def check_site_info(window):
    """Brave places this panel on a wl_subsurface, outside xdg_popup handling."""
    from http.server import BaseHTTPRequestHandler, HTTPServer
    from threading import Thread

    class Page(BaseHTTPRequestHandler):
        def do_GET(self):
            self.send_response(200)
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            color = "815b94" if self.path == "/next" else "57849b"
            self.wfile.write(f"<body style='background:#{color}'>Site info</body>".encode())

        def log_message(self, *args):
            pass

    with HTTPServer(("127.0.0.1", 0), Page) as server:
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            run("xdotool", "key", "ctrl+l")
            run("xdotool", "type", "http://127.0.0.1:" + str(server.server_port) + "/")
            run("xdotool", "key", "Return")

            def page_visible(y, color=0x57849b):
                width, _, pixels = capture(window)
                return pixels[width * y + 604] == color

            until(lambda: page_visible(364), "site info test page")
            mouse(window, 388, 102, "click", "1")
            until(lambda: not page_visible(364), "site info panel")
            time.sleep(.45)
            # Cookies and site data opens a shorter panel. A click delivered
            # to the underlying page would close both panels.
            mouse(window, 480, 369, "click", "1")
            until(lambda: page_visible(364) and not page_visible(235), "site data submenu")
            time.sleep(.4)
            mouse(window, 673, 153, "click", "1")
            until(lambda: page_visible(235), "site info close button")
            run("xdotool", "key", "ctrl+l")
            run("xdotool", "type", f"http://127.0.0.1:{server.server_port}/next")
            run("xdotool", "key", "Return")
            until(lambda: page_visible(364, 0x815b94), "second browser page")
            mouse(window, 604, 364, "click", "8")
            until(lambda: page_visible(364), "Brave mouse back")
            mouse(window, 604, 364, "click", "9")
            until(lambda: page_visible(364, 0x815b94), "Brave mouse forward")
        finally:
            server.shutdown()


def check_incoming_drop(window, root, address, wait_width):
    """Use a GTK drag source without accessing the user's desktop or bus."""
    home = address.parent / "home"
    src = root / "example #%ä.txt"
    src.write_bytes(b"test data")
    dest = home / src.name
    env = dict(os.environ, HOME=str(home), WAYLAND_DISPLAY="wayland-" + address.stem,
               XDG_RUNTIME_DIR=str(address.parent), GDK_BACKEND="wayland",
               DBUS_SESSION_BUS_ADDRESS="unix:path=" + str(address.parent / "bus"))
    env.pop("WAYLAND_SOCKET", None)
    with subprocess.Popen([sys.executable, "tests/wayland_drop_source.py", str(src)],
                          env=env, stdout=subprocess.PIPE) as gtk:
        try:
            wait_width(900)
            # Resize from the left to expose the Home directory underneath.
            mouse(window, 206, 290, "mousedown", "1")
            time.sleep(.2)
            mouse(window, 600, 290)
            time.sleep(.25)
            run("xdotool", "mouseup", "1")
            wait_width(506)
            for cancel in (True, False):
                mouse(window, 780, 250, "mousedown", "1")
                time.sleep(.15)
                for i in range(1, 21):
                    mouse(window, 780 - i * 13, 250 + i * 12)
                    time.sleep(.05)
                time.sleep(.3)
                assert not dest.exists()
                if cancel:
                    run("xdotool", "key", "Escape")
                    time.sleep(.15)
                run("xdotool", "mouseup", "1")
                if cancel:
                    time.sleep(.5)
                    assert not dest.exists()
            until(dest.exists, "GTK drop into Senin Files", timeout=5)
            assert src.read_bytes() == dest.read_bytes() == b"test data"
        finally:
            gtk.terminate()
            output, _ = gtk.communicate(timeout=5)
        assert output == b"sent\n", output
    wait_width(849)


def check_file_drops(window, root, address, trace, wait_width):
    # A local drop zone reads the exact filename and bytes. Never upload.
    original = address.parent / "home" / "Desktop" / "Senin #1%.txt"
    original.write_text("test data")
    drop = root / "drop.html"
    drop.write_text("""<!doctype html><body>Drop here<script>
      document.ondragover = e => { e.preventDefault(); e.dataTransfer.dropEffect = 'copy'; };
      document.ondrop = async e => {
        e.preventDefault();
        const file = e.dataTransfer.files[0];
        document.body.innerText = file.name + ':' + await file.text();
        document.body.style.background = '#238b57';
      };
      </script></body>""")
    run("xdotool", "key", "ctrl+l")
    run("xdotool", "type", "--delay", "10", drop.as_uri())
    run("xdotool", "key", "Return")
    time.sleep(1.2)

    def drag_file(x, y, end_x, end_y, cancel=False):
        mouse(window, x, y, "mousedown", "1")
        time.sleep(.15)
        for i in range(1, 13):
            mouse(window, x + (end_x - x) * i // 12, y + (end_y - y) * i // 12)
            time.sleep(.04)
        time.sleep(.15)
        if cancel:
            run("xdotool", "key", "Escape")
            time.sleep(.15)
        run("xdotool", "mouseup", "1")

    def assert_drop():
        until(lambda: capture(window)[2][710 + 340 * 1200] == 0x238b57, "drop into Brave", timeout=5)
        mouse(window, 710, 340, "click", "1")
        run("xdotool", "key", "ctrl+a", "ctrl+c")
        time.sleep(.3)
        with Client(address) as reader:
            reader.send(1, struct.pack("<I", 5))
            reader.frame(bytes([92, 163, 72, 255]))
            assert reader.event(17) == b"\x01"
            reader.send(6, b"")
            result = reader.event(25)
            assert result.strip() == b"Senin #1%.txt:test data", result
        assert original.read_text() == "test data"
        wait_width(900)

    drag_file(74, 80, 690, 380, cancel=True)
    time.sleep(.5)
    assert capture(window)[2][710 + 340 * 1200] != 0x238b57
    drag_file(74, 80, 690, 380)
    assert_drop()
    run("xdotool", "key", "ctrl+r")
    time.sleep(.8)
    env = dict(os.environ, HOME=str(original.parents[1]), SENIN_DISPLAY=str(address),
               XDG_RUNTIME_DIR=str(address.parent), XDG_CONFIG_HOME=str(original.parents[1] / ".config"))
    with subprocess.Popen(["target/release/senin-files", str(original.parent)], env=env) as files:
        try:
            wait_width(849)
            left = int(samples(trace)[-1]["x"])
            # Windows cascade. Locate the white document icon in the first
            # column and use whichever side of Brave is still exposed.
            width, _, pixels = capture(window)
            x = left + 253
            y = next(y for y in range(150, 280)
                     if all(pixels[row * width + x] > 0xb00000 for row in range(y, y + 12)))
            dest = 230 if left > 245 else 1080
            drag_file(x, y + 12, dest, 300)
            until(lambda: capture(window)[2][dest + 340 * width] == 0x238b57,
                  "Files drop into Brave", timeout=5)
        finally:
            files.terminate()
    time.sleep(.4)
    assert_drop()


def check_terminal_image(address, root, codex):
    """Optional integration check with a local, configured Codex CLI. Never submit."""
    env = dict(os.environ, SENIN_DISPLAY=str(address), XDG_RUNTIME_DIR=str(address.parent),
               WAYLAND_DISPLAY="wayland-" + address.stem, TMPDIR=str(root))
    env.pop("DISPLAY", None)
    env.pop("WAYLAND_SOCKET", None)
    with subprocess.Popen(["target/release/senin-terminal", "--exec", codex,
                           "--no-daemon", "--no-alt-screen"], env=env) as terminal:
        try:
            time.sleep(5)
            run("xdotool", "key", "ctrl+v")

            def pasted():
                return any(path.read_bytes()[16:24] == struct.pack(">II", 37, 23)
                           for path in root.glob("codex-clipboard-*.png"))

            until(pasted, "Wayland image paste into Codex", timeout=8)
        finally:
            terminal.terminate()
    time.sleep(.5)


def smoke(root, gtk_only=False):
    trace = root / "desktop.trace"
    with subprocess.Popen([sys.executable, "tests/wayland_browser.py", "--desktop",
                           "--trace", str(trace)], stdout=subprocess.PIPE, text=True) as preview:
        try:
            window = until(lambda: run("xdotool", "search", "--onlyvisible", "--name",
                                       "^Senin Desktop$").decode().split()[0], "desktop")
            run("xdotool", "windowfocus", window)

            def wait_width(width, height=None):
                def ready():
                    if preview.poll() is not None:
                        raise AssertionError(trace.read_text()[-1500:])
                    rows = samples(trace)
                    return (rows and int(rows[-1]["width"]) == width
                            and (height is None or int(rows[-1]["height"]) == height))
                until(ready, f"focused window width {width}")
                time.sleep(.35)

            def launch(name):
                run("xdotool", "key", "Super_L")
                time.sleep(.35)
                run("xdotool", "type", "--delay", "60", name)
                run("xdotool", "key", "Return")

            wait_width(0)
            run("xdotool", "windowfocus", window)
            launch("files")
            wait_width(849)
            address = Path(preview.stdout.readline().strip().removeprefix("SENIN_DISPLAY="))
            assert address.is_socket()
            if gtk_only:
                check_incoming_drop(window, root, address, wait_width)
                return
            launch("brave")
            wait_width(900)
            assert any(int(row["native_bytes"]) for row in samples(trace))
            assert any(int(row["shm_bytes"]) for row in samples(trace))
            def wait_popup(count):
                until(lambda: int(samples(trace)[-1]["popups"]) == count,
                      f"{count} mapped Wayland popups", timeout=6)
                assert int(samples(trace)[-1]["width"]) == 900

            # Open Brave's application menu and choose New Tab. Escape closes
            # the page context menu. Neither menu should replace the toplevel.
            mouse(window, 1084, 102, "click", "1")
            wait_popup(1)
            mouse(window, 790, 140, "click", "1")
            wait_popup(0)
            time.sleep(.4)
            mouse(window, 715, 352, "click", "3")
            wait_popup(1)
            run("xdotool", "key", "Escape")
            wait_popup(0)
            # F11 must reach Brave so the browser can request the complete
            # output and restore its previous geometry on the next press.
            run("xdotool", "key", "F11")
            def check_fullscreen():
                wait_width(1200, 720)
                for _ in range(32):
                    time.sleep(.25)
                    current = samples(trace)[-1]
                    assert (current["width"], current["height"]) == ("1200", "720"), current

            check_fullscreen()
            run("xdotool", "key", "F11")
            wait_width(900, 620)
            # A hidden animated tab should only refresh its preview, even
            # while other windows continue to produce frames.
            animation = root / "minimize.html"
            animation.write_text(MOTION)
            run("xdotool", "key", "ctrl+l")
            run("xdotool", "type", "--delay", "10", animation.as_uri())
            run("xdotool", "key", "Return")

            def browser_updates(start):
                return sum(int(row["shm_bytes"]) > 0 for row in samples(trace)[start:])

            start = len(samples(trace))
            until(lambda: browser_updates(start) >= 15, "animated Brave tab")
            mouse(window, 688, 698, "click", "1")
            mouse(window, 5, 6)
            wait_width(849)
            start = len(samples(trace))
            time.sleep(2)
            hidden = browser_updates(start)
            assert hidden <= 3, f"minimized Brave produced {hidden} buffers in two seconds"
            mouse(window, 688, 698, "click", "1")
            mouse(window, 5, 6)
            wait_width(900)
            start = len(samples(trace))
            until(lambda: browser_updates(start) >= 15, "restored Brave animation", timeout=4)
            for width in [849, 900]:
                run("xdotool", "key", "alt+Tab")
                wait_width(width)
            text = "Bună Senin 🚀".encode()
            with Client(address) as sender:
                sender.send(1, struct.pack("<I", 5))
                sender.frame(bytes([92, 163, 72, 255]))
                assert sender.event(17) == b"\x01"
                sender.send(5, text)
                sender.send(6, b"")
                assert sender.event(25) == text
            wait_width(900)
            # Edit the pasted text so a stale native selection cannot pass.
            # Keep the query in the address bar without navigating.
            for key in ["ctrl+l", "ctrl+v", "End", "x", "ctrl+a", "ctrl+c"]:
                run("xdotool", "key", key)
                time.sleep(.2)
            with Client(address) as reader:
                reader.send(1, struct.pack("<I", 5))
                reader.frame(bytes([92, 163, 72, 255]))
                assert reader.event(17) == b"\x01"
                reader.send(6, b"")
                result = reader.event(25)
                assert result == text + b"x", result
            wait_width(900)
            video = root / "fullscreen.html"
            video.write_text("""<!doctype html><video muted autoplay></video>
                <script>
                const canvas = document.createElement('canvas');
                const ctx = canvas.getContext("2d");
                setInterval(() => { ctx.fillStyle = "blue"; ctx.fillRect(0,0,300,150); }, 80);
                const player = document.querySelector("video");
                player.srcObject = canvas.captureStream();
                document.onclick = () => player.requestFullscreen();
                </script>""")
            run("xdotool", "key", "ctrl+l")
            run("xdotool", "type", "--delay", "10", video.as_uri())
            run("xdotool", "key", "Return")
            time.sleep(.8)
            mouse(window, 715, 352, "click", "1")
            check_fullscreen()
            run("xdotool", "key", "Escape")
            wait_width(900, 620)
            # Real page selection, without a JS clipboard handler.
            article = root / "article.html"
            article.write_text("""<!doctype html>
                <body style="margin-left:100px;font:32px/300px monospace">Senin clipboard test</body>""")
            run("xdotool", "key", "ctrl+l")
            run("xdotool", "type", "--delay", "10", article.as_uri())
            run("xdotool", "key", "Return")
            time.sleep(.8)
            # Ctrl can go down before the mouse comes up during selection.
            mouse(window, 262, 300, "mousedown", "1")
            time.sleep(.1)
            mouse(window, 850, 300)
            time.sleep(.15)
            run("xdotool", "keydown", "Control_L", "mouseup", "1", "key", "c",
                "keyup", "Control_L")
            time.sleep(.2)
            with Client(address) as reader:
                reader.send(1, struct.pack("<I", 5))
                reader.frame(bytes([92, 163, 72, 255]))
                assert reader.event(17) == b"\x01"
                reader.send(6, b"")
                result = reader.event(25)
                assert result.strip() == b"Senin clipboard test", result
            wait_width(900)
            # A local page supplies known pixels with a real user gesture.
            page = root / "clipboard.html"
            page.write_text("""<!doctype html><canvas width="37" height="23"></canvas>
                <script>
                const canvas = document.querySelector("canvas");
                const ctx = canvas.getContext("2d");
                ctx.fillStyle = "#123456";
                ctx.fillRect(0, 0, 37, 23);
                document.onclick = () => canvas.toBlob(blob =>
                    navigator.clipboard.write([new ClipboardItem({"image/png": blob})]));
                let result = "paste missing";
                document.onwheel = e => { result = e.deltaY > 0 ? "down" : "up"; };
                document.onpaste = async e => {
                    const image = await createImageBitmap(e.clipboardData.files[0]);
                    ctx.clearRect(0, 0, 37, 23);
                    ctx.drawImage(image, 0, 0);
                    result = [image.width, image.height, ...ctx.getImageData(1,1,1,1).data].join(",");
                };
                document.oncopy = e => {
                    e.preventDefault();
                    e.clipboardData.setData("text/plain", result);
                };
                </script>""")
            run("xdotool", "key", "ctrl+l")
            run("xdotool", "type", "--delay", "15", page.as_uri())
            run("xdotool", "key", "Return")
            time.sleep(.8)
            mouse(window, 715, 352, "click", "1")
            time.sleep(.5)
            run("xdotool", "key", "Super_L+v")
            time.sleep(.7)
            run("xdotool", "key", "Return")
            png = address.with_suffix(".png")
            until(lambda: address.with_suffix(".files-clipboard").exists(), "image file selection", timeout=4)
            assert struct.unpack(">II", png.read_bytes()[16:24]) == (37, 23)
            if codex := os.environ.get("SENIN_TEST_CODEX"):
                check_terminal_image(address, root, codex)
            time.sleep(.3)
            run("xdotool", "key", "alt+Tab")
            wait_width(849)
            run("xdotool", "key", "ctrl+v")
            pasted = address.parent / "home" / png.name
            until(lambda: pasted.is_file() and pasted.read_bytes() == png.read_bytes(),
                  "Files paste of the selected PNG", timeout=5)
            run("xdotool", "key", "alt+Tab")
            wait_width(900)
            for key in ["ctrl+v", "ctrl+c"]:
                run("xdotool", "key", key)
                time.sleep(.4)
            with Client(address) as reader:
                reader.send(1, struct.pack("<I", 5))
                reader.frame(bytes([92, 163, 72, 255]))
                assert reader.event(17) == b"\x01"
                reader.send(6, b"")
                result = reader.event(25)
                assert result == b"37,23,18,52,86,255", result
                assert not address.with_suffix(".files-clipboard").exists()
                run("xdotool", "key", "Super_L+v")
                time.sleep(.5)
                run("xdotool", "key", "Return")
                assert reader.event(25) == result
            for button, expected in [("5", b"down"), ("4", b"up")]:
                wait_width(900)
                mouse(window, 715, 352, "click", button)
                time.sleep(.3)
                run("xdotool", "key", "ctrl+c")
                time.sleep(.3)
                with Client(address) as reader:
                    reader.send(1, struct.pack("<I", 5))
                    reader.frame(bytes([92, 163, 72, 255]))
                    assert reader.event(17) == b"\x01"
                    reader.send(6, b"")
                    result = reader.event(25)
                    assert result == expected, (expected, result)
            wait_width(900)
            # Middle click should open a background tab and close it on the tab strip.
            link = root / "link.html"
            link.write_text('<a style="display:block;height:400px" href="article.html">Open</a>')
            run("xdotool", "key", "ctrl+l")
            run("xdotool", "type", "--delay", "10", link.as_uri())
            run("xdotool", "key", "Return")
            time.sleep(.8)
            mouse(window, 715, 352, "click", "2")
            time.sleep(.7)

            def read_url():
                run("xdotool", "key", "ctrl+l", "ctrl+c")
                time.sleep(.25)
                with Client(address) as reader:
                    reader.send(1, struct.pack("<I", 5))
                    reader.frame(bytes([92, 163, 72, 255]))
                    assert reader.event(17) == b"\x01"
                    reader.send(6, b"")
                    url = reader.event(25)
                wait_width(900)
                return url

            url = read_url()
            assert url.endswith(b"/link.html"), url
            run("xdotool", "key", "ctrl+9")
            time.sleep(.4)
            url = read_url()
            assert url.endswith(b"/article.html"), url
            mouse(window, 790, 65, "click", "2")
            time.sleep(.4)
            url = read_url()
            assert url.endswith(b"/link.html"), url
            check_site_info(window)
            check_file_drops(window, root, address, trace, wait_width)
            print("Files and Wayland Brave passed launcher, popup, fullscreen, middle click, taskbar, Alt+Tab, scrolling, clipboard and file drop checks")
        finally:
            if preview.poll() is None:
                preview.send_signal(signal.SIGINT)
                preview.wait(timeout=12)


if __name__ == "__main__":
    if len(sys.argv) == 1:
        subprocess.run(["xvfb-run", "-a", "-s", "-screen 0 1280x800x24",
                        sys.executable, __file__, "--inside-xvfb"], check=True)
    elif sys.argv[1:] == ["--inside-xvfb"]:
        if os.environ.get("SENIN_TEST_GTK"):
            with tempfile.TemporaryDirectory() as directory:
                smoke(Path(directory), gtk_only=True)
        with tempfile.TemporaryDirectory() as directory:
            smoke(Path(directory))
