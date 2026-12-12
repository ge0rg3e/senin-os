"""Use python3-dbus and a private session bus to exercise the tray host."""
import ctypes
import os
import pathlib
import tempfile

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from nested import bounds, mouse, run, server, until


ITEM = "org.kde.StatusNotifierItem"
WATCHER = "org.kde.StatusNotifierWatcher"


class Probe(dbus.service.Object):
    status = "Active"
    clicked = False
    menu = False

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        assert interface == ITEM
        image = dbus.ByteArray(bytes([255, 227, 41, 125]) * 16)
        return {"Title": "Tray probe", "Status": self.status,
                "IconPixmap": dbus.Array([(4, 4, image)], signature="(iiay)")}

    @dbus.service.method(ITEM, in_signature="ii", out_signature="")
    def Activate(self, x, y):
        self.clicked = True

    @dbus.service.method(ITEM, in_signature="ii", out_signature="")
    def ContextMenu(self, x, y):
        self.menu = True

    @dbus.service.signal(ITEM, signature="s")
    def NewStatus(self, value):
        self.status = value


def test_tray(runtime):
    DBusGMainLoop(set_as_default=True)
    bus = dbus.SessionBus(private=True)
    bus.set_exit_on_disconnect(False)
    glib = ctypes.CDLL("libglib-2.0.so.0")

    def pump():
        while glib.g_main_context_iteration(None, 0):
            pass
        return True

    with server(runtime, home=runtime, desktop=True) as (_, _, window):
        until(lambda: bus.name_has_owner(WATCHER), "tray watcher")
        proxy = bus.get_object(WATCHER, "/StatusNotifierWatcher")
        watcher = dbus.Interface(proxy, WATCHER)
        probe = Probe(bus, "/StatusNotifierItem")
        try:
            watcher.RegisterStatusNotifierItem(WATCHER)
        except dbus.DBusException as error:
            assert error.get_dbus_name() == "org.freedesktop.DBus.Error.InvalidArgs"
        else:
            raise AssertionError("accepted another process's service")

        def icon():
            pump()
            return bounds(window, 0xE3297D)

        service = "org.kde.StatusNotifierItem.TrayProbe"
        bus.request_name(service)
        watcher.RegisterStatusNotifierItem(service)
        until(icon, "icon registered by bus name")
        bus.release_name(service)
        until(lambda: not icon(), "icon removed after name release")
        watcher.RegisterStatusNotifierItem("/StatusNotifierItem")
        watcher.RegisterStatusNotifierItem("/StatusNotifierItem")
        x, y, right, bottom = until(icon, "application icon")
        assert len(proxy.Get(WATCHER, "RegisteredStatusNotifierItems",
                             dbus_interface=dbus.PROPERTIES_IFACE)) == 1
        assert (right - x, bottom - y) == (19, 19)
        mouse(window, x+8, y+8, "click", "1")
        until(lambda: pump() and probe.clicked, "primary activation")
        mouse(window, x+8, y+8, "click", "3")
        until(lambda: pump() and probe.menu, "application context menu")
        probe.clicked = False
        run("xdotool", "key", "ctrl+shift+space")
        run("xdotool", "type", "tray probe")
        run("xdotool", "key", "Return")
        until(lambda: pump() and probe.clicked, "activation from Start")
        probe.NewStatus("Passive")
        until(lambda: not icon(), "hidden passive icon")
        probe.NewStatus("Active")
        until(icon, "restored icon")
        bus.close()
        until(lambda: not icon(), "icon removed after disconnect")
    print("PASS tray registration, activation, context menu, status and disconnect")


if __name__ == "__main__":
    os.environ["SENIN_TEST_TRAY"] = "1"
    with tempfile.TemporaryDirectory() as name:
        test_tray(pathlib.Path(name))
