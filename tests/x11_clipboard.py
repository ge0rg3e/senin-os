"""Exercise a running Senin session on a disposable X display."""
import ctypes as c
import os
import struct

from nested import Client, until


def exchange(address):
    x = c.CDLL("libX11.so.6")
    x.XOpenDisplay.restype = c.c_void_p
    display = c.c_void_p(x.XOpenDisplay(None))
    assert display
    try:
        window = x.XCreateSimpleWindow(display, x.XDefaultRootWindow(display),
                                       0, 0, 1, 1, 0, 0, 0)
        clipboard, primary, utf8, prop = [
            x.XInternAtom(display, name, 0)
            for name in (b"CLIPBOARD", b"PRIMARY", b"UTF8_STRING", b"SENIN_TEST")
        ]
        event = (c.c_long * 24)()
        with Client(address) as client:
            client.send(1, struct.pack("<I", 5))
            client.frame(bytes([92, 163, 72, 255]))
            assert client.event(17) == b"\x01"
            text = "Bună ziua!\nȘtiință".encode()
            client.send(5, text)
            for selection in (clipboard, primary):
                until(lambda: x.XGetSelectionOwner(display, selection), "selection owner")
                x.XConvertSelection(display, selection, utf8, prop, window, 0)
                until(lambda: x.XCheckTypedEvent(display, 31, event), "SelectionNotify")
                assert event[7] == prop
                kind, fmt, count, after, data = c.c_ulong(), c.c_int(), c.c_ulong(), c.c_ulong(), c.c_void_p()
                assert x.XGetWindowProperty(display, window, prop, 0, 1024, 1, utf8,
                                            c.byref(kind), c.byref(fmt), c.byref(count),
                                            c.byref(after), c.byref(data)) == 0
                assert kind.value == utf8 and fmt.value == 8 and not after.value
                assert c.string_at(data, count.value) == text
                x.XFree(data)
            print("PASS native to X11 CLIPBOARD and PRIMARY")
            x.XSetSelectionOwner(display, clipboard, window, 0)
            assert x.XGetSelectionOwner(display, clipboard) == window
            client.send(6, b"")
            until(lambda: x.XCheckTypedEvent(display, 30, event), "SelectionRequest")
            _, requestor, selection, target, property_id, timestamp = event[4:10]
            # A native paste can overtake the history monitor's format query.
            if target == x.XInternAtom(display, b"TARGETS", 0):
                until(lambda: x.XCheckTypedEvent(display, 30, event), "paste request")
                _, requestor, selection, target, property_id, timestamp = event[4:10]
            assert selection == clipboard and target == utf8
            reply = "Răspuns din X11".encode()
            x.XChangeProperty(display, requestor, property_id, utf8, 8, 0, reply, len(reply))
            notify = (c.c_long * 24)(31, 0, 0, display.value, requestor, selection,
                                     target, property_id, timestamp)
            x.XSendEvent(display, requestor, 0, 0, notify)
            x.XFlush(display)
            assert client.event(25) == reply
            print("PASS X11 to native UTF-8")
    finally:
        x.XCloseDisplay(display)


if __name__ == "__main__":
    exchange(os.environ["SENIN_DISPLAY"])


def clipboard_png():
    """Request image/png just as an X11 paste target would."""
    x = c.CDLL("libX11.so.6")
    x.XOpenDisplay.restype = c.c_void_p
    display = c.c_void_p(x.XOpenDisplay(None))
    assert display
    try:
        window = x.XCreateSimpleWindow(display, x.XDefaultRootWindow(display),
                                       0, 0, 1, 1, 0, 0, 0)
        clipboard, png, prop = [x.XInternAtom(display, name, 0)
                                for name in (b"CLIPBOARD", b"image/png", b"SENIN_PNG")]
        x.XConvertSelection(display, clipboard, png, prop, window, 0)
        event = (c.c_long * 24)()
        until(lambda: x.XCheckTypedEvent(display, 31, event), "PNG SelectionNotify")
        if event[7] != prop:
            return None
        kind, fmt, count, after, data = c.c_ulong(), c.c_int(), c.c_ulong(), c.c_ulong(), c.c_void_p()
        assert x.XGetWindowProperty(display, window, prop, 0, 16 * 1024 * 1024, 1, png,
                                    c.byref(kind), c.byref(fmt), c.byref(count),
                                    c.byref(after), c.byref(data)) == 0
        assert kind.value == png and fmt.value == 8 and not after.value
        try:
            return c.string_at(data, count.value)
        finally:
            x.XFree(data)
    finally:
        x.XCloseDisplay(display)
