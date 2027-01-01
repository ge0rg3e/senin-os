"""Use python3-dbus and a private session bus to exercise the tray host."""
import ctypes
import os
import pathlib
import tempfile

import dbus
import dbus.service
from dbus.mainloop.glib import DBusGMainLoop
from nested import bounds, capture, drag, mouse, run, server, until


ITEM = "org.kde.StatusNotifierItem"
WATCHER = "org.kde.StatusNotifierWatcher"
MENU = "com.canonical.dbusmenu"


class Menu(dbus.service.Object):
    enabled = False
    extra = False

    def __init__(self, bus):
        super().__init__(bus, "/Menu")
        self.shown = []
        self.layouts = []
        self.events = []

    @dbus.service.method(MENU, in_signature="i", out_signature="b")
    def AboutToShow(self, parent):
        self.shown.append(parent)
        return True

    @dbus.service.method(MENU, in_signature="iias", out_signature="u(ia{sv}av)")
    def GetLayout(self, parent, depth, keys):
        assert depth == 1 and "label" in keys
        self.layouts.append(parent)

        def node(index, **properties):
            return dbus.Struct((dbus.Int32(index), dbus.Dictionary(properties, signature="sv"),
                                dbus.Array([], signature="v")), variant_level=1)

        if parent == 0:
            children = [dbus.String("malformed child", variant_level=1),
                        node(1, label="_Hidden", visible=False),
                        node(2, label="_Disabled", enabled=self.enabled),
                        node(3, type="separator"),
                        node(4, label="_More", **{"children-display": "submenu"})]
            if self.extra:
                children.append(node(5, label="Extra"))
        else:
            assert parent == 4
            children = [node(7, label="Run__task")]
        return 2, (parent, {}, dbus.Array(children, signature="v"))

    @dbus.service.method(MENU, in_signature="isvu", out_signature="")
    def Event(self, index, name, data, timestamp):
        self.events.append((int(index), str(name)))

    @dbus.service.signal(MENU, signature="a(ia{sv})a(ias)")
    def ItemsPropertiesUpdated(self, updated, removed):
        pass

    @dbus.service.signal(MENU, signature="ui")
    def LayoutUpdated(self, revision, parent):
        pass


class Probe(dbus.service.Object):
    status = "Active"
    app_id = "probe"
    color = (227, 41, 125)
    clicked = False
    menu = False
    export_menu = False

    @dbus.service.method(dbus.PROPERTIES_IFACE, in_signature="s", out_signature="a{sv}")
    def GetAll(self, interface):
        assert interface == ITEM
        image = dbus.ByteArray(bytes([255, *self.color]) * 16)
        props = {"Id": self.app_id, "Title": "Tray probe", "Status": self.status,
                 "IconPixmap": dbus.Array([(4, 4, image)], signature="(iiay)")}
        if self.export_menu:
            props.update(Menu=dbus.ObjectPath("/Menu"), ItemIsMenu=True)
        return props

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

        def check_status_group(right):
            width, _, pixels = capture(window)
            row = pixels[(y+9)*width:(y+10)*width]
            assert row[right+12] == 0xF0F0F0

        check_status_group(right)
        second = Probe(bus, "/SecondIndicator")
        second.app_id = "second"
        second.color = (43, 216, 99)
        watcher.RegisterStatusNotifierItem("/SecondIndicator")

        def ordered(first, other):
            return (icon() == (first, y, first+19, bottom)
                    and bounds(window, 0x2BD863) == (other, y, other+19, bottom))

        until(lambda: ordered(x-30, x), "two adjacent tray icons")
        check_status_group(right)
        drag(window, x+9, y+9, -30, 0)
        until(lambda: ordered(x, x-30), "drag right tray icon to the left")
        config = runtime / ".config/senin/appearance.conf"
        until(lambda: config.exists() and "tray_item=0:second" in config.read_text(),
              "tray order saved")
        assert not probe.clicked and not second.clicked
        second.NewStatus("Passive")
        until(lambda: icon() == (x, y, right, bottom) and not bounds(window, 0x2BD863),
              "single tray icon restored")
        second.NewStatus("Active")
        until(lambda: ordered(x, x-30), "saved order after status update")
        drag(window, x-21, y+9, 30, 0)
        until(lambda: ordered(x-30, x), "drag left tray icon to the right")
        mouse(window, x+9, y+9, "click", "1")
        until(lambda: pump() and second.clicked, "click follows the moved icon")
        assert not probe.clicked
        second.NewStatus("Passive")
        until(lambda: icon() == (x, y, right, bottom), "single tray icon restored")

        def panel_pixel(start=False):
            width, height, pixels = capture(window)
            return pixels[(height-110)*width + (width//2 if start else x-80)]

        desktop = panel_pixel()
        mouse(window, right+12, y+9, "click", "1")
        until(lambda: panel_pixel() != desktop, "network opens Quick Settings")
        run("xdotool", "key", "Escape")
        until(lambda: panel_pixel() == desktop, "Quick Settings dismissed")
        mouse(window, right, y+9, "click", "1")
        until(lambda: pump() and probe.clicked, "primary activation")
        mouse(window, x+8, y+8, "click", "3")
        until(lambda: pump() and probe.menu, "application context menu")
        probe.clicked = False
        desktop = panel_pixel(True)
        run("xdotool", "key", "ctrl+shift+space")
        until(lambda: panel_pixel(True) != desktop, "Start opened")
        assert icon() == (x, y, right, bottom), "tray icon duplicated in Start"
        run("xdotool", "type", "tray probe")
        run("xdotool", "key", "Return")
        # A match would activate the indicator and close Start. With no
        # results the panel stays open until the user dismisses it.
        run("xdotool", "key", "Escape")
        until(lambda: panel_pixel(True) == desktop, "Start dismissed")
        probe.NewStatus("Passive")
        until(lambda: not icon(), "hidden passive icon")
        assert not probe.clicked, "Start search activated a tray indicator"
        menu = Menu(bus)
        probe.export_menu = True
        probe.NewStatus("Active")
        until(icon, "restored icon")
        width, height, _ = capture(window)
        # The menu is clamped to the right viewport inset, so its label
        # starts to the left of the tray icon. Two rows plus separator and padding.
        left = width - 6 - 250
        top = height - 44 - 7 - 86

        def pixel(y):
            pump()
            return capture(window)[2][y * width + x + 120]

        def wait_for_layout(parent):
            # Service AboutToShow and GetLayout before capturing the frame.
            until(lambda: pump() and menu.layouts, "DBusMenu layout request")
            assert menu.layouts.pop(0) == parent

        background = pixel(top + 10)
        above = pixel(top - 10)
        mouse(window, x+8, y+8, "click", "3")
        wait_for_layout(0)
        until(lambda: pixel(top+10) != background, "native menu")
        assert menu.shown == [0]
        mouse(window, x+90, top+19, "click", "1")
        run("xdotool", "key", "Down", "key", "Right")
        wait_for_layout(4)
        assert menu.shown == [0, 4]
        assert not menu.events
        run("xdotool", "key", "Left")
        assert menu.shown == [0, 4]  # The parent stays open.
        until(lambda: pixel(top+10) != background, "restored root")
        menu.extra = True
        menu.LayoutUpdated(3, 0)
        wait_for_layout(0)
        until(lambda: pixel(top-10) != above, "new row in open menu")

        def label_visible(pixels, center, color):
            return any(color in pixels[row*width+left+12:row*width+left+98]
                       for row in range(center-10, center+11))

        def first_label(color):
            pump()
            # Adding a third row moves the menu up by one row.
            return label_visible(capture(window)[2], top-34+6+17, color)

        until(lambda: first_label(0x88898B), "disabled row label")
        menu.enabled = True
        menu.ItemsPropertiesUpdated([(2, {"enabled": True})], [])
        wait_for_layout(0)
        until(lambda: first_label(0xF1F0EB), "enabled row label")
        mouse(window, x+90, top-8)
        until(lambda: pixel(top-8) == 0x323335, "enabled row highlight")
        mouse(window, x+90, top-8, "click", "1")
        until(lambda: pump() and menu.events == [(2, "clicked")], "clicked enabled action")
        until(lambda: pixel(top+10) == background, "dismiss after event")
        mouse(window, x+8, y+8, "click", "1")
        wait_for_layout(0)
        until(lambda: pixel(top-10) != above, "ItemIsMenu primary click")
        mouse(window, x+90, top+25, "click", "1")
        wait_for_layout(4)

        def action_visible():
            # The child opens to the left of More while the parent remains visible.
            pump()
            pixels = capture(window)[2]
            return (pixels[(top-10)*width+x+120] != above and
                    any(0xF1F0EB in pixels[row*width+left-240:row*width+left-135]
                        for row in range(top+19, top+40)))

        until(action_visible, "submenu action rendered beside parent")
        run("xdotool", "key", "Up")
        until(lambda: capture(window)[2][(top+29)*width+left-120] == 0x323335,
              "nested action selected")
        run("xdotool", "key", "Return")
        until(lambda: pump() and menu.events[-1] == (7, "clicked"), "nested action")
        mouse(window, x+8, y+8, "click", "3")
        run("xdotool", "key", "Escape")
        wait_for_layout(0)
        until(lambda: pixel(top+10) == background, "Escape during loading")
        mouse(window, x+8, y+8, "click", "3")
        wait_for_layout(0)
        until(lambda: pixel(top-10) != above, "reopened menu")
        bus.close()
        until(lambda: not icon(), "icon removed after disconnect")
        until(lambda: pixel(top+10) == background, "menu removed after disconnect")
    print("PASS tray drag reordering, persistence and activation at the new position")
    print("PASS tray registration, activation, context menu, status and disconnect")
    print("PASS DBusMenu submenus, keyboard, disabled items, live updates and dismissal")


if __name__ == "__main__":
    os.environ["SENIN_TEST_TRAY"] = "1"
    with tempfile.TemporaryDirectory() as name:
        test_tray(pathlib.Path(name))
