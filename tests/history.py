"""Run on the isolated Xvfb display created by desktop.sh."""
from nested import Client, server, run, until, pathlib, tempfile, struct
from x11_clipboard import clipboard_png
import time


def key(keys):
    run("xdotool", "key", keys, "sleep", "0.25")


def show():
    run("xdotool", "mousemove", "250", "200")
    key("Super_L+v")


def click(row, pin=False):
    run("xdotool", "mousemove", "560" if pin else "310", str(275+64*row),
        "click", "1", "sleep", "0.25")


def test_history(home):
    pins = home / ".local/state/senin/clipboard-pins"
    for restart in (False, True):
        runtime = home / str(restart)
        runtime.mkdir(mode=0o700)
        with server(runtime, "--session", home=home, desktop=True, x11_apps=True) as (_, address, window), Client(address) as c:
            c.send(1, struct.pack("<I", 5))
            c.frame(bytes([222, 110, 70, 255]))
            assert c.event(17) == b"\1"
            key("Super_L")
            key("z")
            key("Super_L")
            key("q")
            assert struct.unpack("<IB", c.event(21)) == (ord("q"), 0)
            print("PASS Super toggles Start without leaking search keys")
            if not restart:
                show()
                key("Escape")
                for value in (b"keep\nthis", b"temporary"):
                    c.send(5, value)
                    c.send(6, b"")
                    assert c.event(25) == value
                show()
                click(1, True)
                assert pins.exists() and pins.stat().st_mode & 0o077 == 0
                assert b"temporary" not in pins.read_bytes()
                click(1)
                assert c.event(25) == b"keep\nthis"
                c.send(6, b"")
                assert c.event(25) == b"keep\nthis"
                print("PASS history click inserts previous text and updates paste")
                key("Print")
                png = until(clipboard_png, "screenshot")
                show()
                click(0, True)
                key("Escape")
                saved = pins.read_bytes()
                assert png in saved
                c.send(5, b"discard me")
                c.send(6, b"")
                assert c.event(25) == b"discard me"
                show()
                run("xdotool", "mousemove", "590", "226", "click", "1", "sleep", "0.25")
                assert pins.read_bytes() == saved
                click(1)
                assert c.event(25) == b"keep\nthis"
                print("PASS Clear all removes unpinned history and retains text and PNG pins")
            else:
                show()
                click(0)
                assert until(clipboard_png, "restored image") == png
                show()
                click(1, True)
                click(1)
                assert c.event(25) == b"keep\nthis"
                assert b"keep\nthis" not in pins.read_bytes()
                print("PASS text and PNG pins survive restart, unpinned data excluded")


def test_external(home):
    try:
        import gi
        gi.require_version("Gtk", "3.0")
        from gi.repository import Gtk, Gdk, GdkPixbuf
    except (ImportError, ValueError):
        print("SKIP GTK clipboard test (requires GTK3 and PyGObject)")
        return

    def pump(seconds=0.6):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            while Gtk.events_pending():
                Gtk.main_iteration_do(False)
            time.sleep(0.01)

    runtime = home / "gtk"
    runtime.mkdir(mode=0o700)
    with server(runtime, "--session", home=home, desktop=True, x11_apps=True):
        pump(2.5)
        window = Gtk.Window(title="HistoryTarget")
        window.set_default_size(1200, 800)
        entry = Gtk.Entry()
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        box.add(entry)
        images = Gtk.TextView()
        # Gtk.TextView defaults to text paste. Accept PNG on the normal paste signal.
        def paste_image(view):
            pic = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).wait_for_image()
            if pic:
                buffer = view.get_buffer()
                buffer.insert_pixbuf(buffer.get_start_iter(), pic)

        images.connect("paste-clipboard", paste_image)
        box.add(images)
        window.add(box)
        window.show_all()
        entry.grab_focus()
        pump()
        other = run("xdotool", "search", "--name", "^HistoryTarget$").decode().split()[0]
        run("xdotool", "windowactivate", "--sync", other)
        entry.set_text("external copy")
        entry.select_region(0, -1)
        key("ctrl+c")
        pump(2)
        entry.set_text("")
        pic = GdkPixbuf.Pixbuf.new(GdkPixbuf.Colorspace.RGB, False, 8, 24, 16)
        pic.fill(0x33cc55ff)
        Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD).set_image(pic)
        pump(1.2)
        show()
        click(1)
        pump()
        assert entry.get_text() == "external copy", entry.get_text()
        entry.set_text("")
        key("ctrl+v")
        pump()
        assert entry.get_text() == "external copy"
        images.grab_focus()
        pump()
        show()
        click(1)
        pump()
        inserted = images.get_buffer().get_start_iter().get_pixbuf()
        assert inserted and inserted.get_pixels()[:3] == b"\x33\xcc\x55"
        data = until(clipboard_png, "external PNG")
        assert struct.unpack_from(">II", data, 16) == (24, 16)
        entry.grab_focus()
        entry.set_text("")
        pump()
        key("Super_L")
        key("z")
        pump()
        assert int(run("xdotool", "getactivewindow")) == int(other)
        assert not entry.get_text(), "Start search key leaked to the external app"
        key("Super_L")
        key("q")
        pump()
        assert entry.get_text() == "q", "keyboard did not return to the external app"
        window.destroy()
        print("PASS external GTK text copy, auto-paste, Ctrl+V and PNG auto-paste")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as name:
        test_history(pathlib.Path(name))
        test_external(pathlib.Path(name))
