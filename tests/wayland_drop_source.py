"""Small GTK3 drag source for the isolated Wayland desktop test."""
import ctypes as c
from pathlib import Path
import sys


class Target(c.Structure):
    _fields_ = [("target", c.c_char_p), ("flags", c.c_uint), ("info", c.c_uint)]


def main(path):
    gtk = c.CDLL("libgtk-3.so.0")
    pointer = c.c_void_p
    gtk.gtk_window_new.restype = pointer
    gtk.gtk_init(None, None)
    window = pointer(gtk.gtk_window_new(0))
    gtk.gtk_window_set_decorated(window, 0)
    target = Target(b"text/uri-list", 0, 1)
    # GDK_BUTTON1_MASK, one target, GDK_ACTION_COPY.
    gtk.gtk_drag_source_set(window, 1 << 8, c.byref(target), 1, 2)

    @c.CFUNCTYPE(None, pointer, pointer, pointer, c.c_uint, c.c_uint, pointer)
    def send(widget, context, selection, info, time, data):
        uris = (c.c_char_p * 2)(path.as_uri().encode(), None)
        gtk.gtk_selection_data_set_uris(pointer(selection), uris)
        print("sent", flush=True)

    gtk.g_signal_connect_data(window, b"drag-data-get", send, None, None, 0)
    gtk.gtk_widget_show_all(window)
    gtk.gtk_main()


if __name__ == "__main__":
    main(Path(sys.argv[1]))
