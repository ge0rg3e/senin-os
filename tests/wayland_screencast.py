"""Interactive Senin Wayland portal test. Frames go to a local discard sink."""
import argparse
import secrets
import subprocess
import time

from gi.repository import Gio, GLib

BROKER = "org.freedesktop.portal.Desktop"
DESKTOP = "/org/freedesktop/portal/desktop"
CAST = "org.freedesktop.portal.ScreenCast"
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--window", action="store_true", help="request a single window")
window = parser.parse_args().window
source_type = 2 if window else 1
bus = Gio.bus_get_sync(Gio.BusType.SESSION)
responses = {}


def response(conn, sender, path, interface, signal, params):
    responses[path] = params.unpack()


bus.signal_subscribe(BROKER, "org.freedesktop.portal.Request", "Response",
                     None, None, Gio.DBusSignalFlags.NONE, response)


def request(method, signature, *args):
    args[-1]["handle_token"] = GLib.Variant("s", "req" + secrets.token_hex(8))
    path, = bus.call_sync(BROKER, DESKTOP, CAST, method,
                          GLib.Variant(signature, args), None, 0, 5000).unpack()
    deadline = time.monotonic() + 70
    while path not in responses:
        if time.monotonic() >= deadline:
            raise TimeoutError(method)
        GLib.MainContext.default().iteration(False)
        time.sleep(0.01)
    return responses.pop(path)


def start():
    code, data = request("CreateSession", "(a{sv})", {
        "session_handle_token": GLib.Variant("s", "senin" + secrets.token_hex(8))})
    assert code == 0, data
    session = data["session_handle"]
    code, data = request("SelectSources", "(oa{sv})", session, {
        "types": GLib.Variant("u", source_type), "cursor_mode": GLib.Variant("u", 2)})
    assert code == 0, data
    code, data = request("Start", "(osa{sv})", session, "", {})
    return session, code, data


print("Cancel the first request.", flush=True)
_, code, data = start()
assert code == 1 and not data.get("streams"), (code, data)
print("Choose a test window and share it." if window else
      "Approve the second request to test three frames of the entire desktop.", flush=True)
session, code, data = start()
assert code == 0, data
try:
    (node, properties), = data["streams"]
    assert properties["source_type"] == source_type, properties
    subprocess.run(["gst-launch-1.0", "-q", "pipewiresrc", f"path={node}",
                    "num-buffers=3", "!", "video/x-raw,format=BGRx", "!", "fakesink"],
                   check=True, timeout=10)
    print("Received three frames", properties)
finally:
    bus.call_sync(BROKER, session, "org.freedesktop.portal.Session", "Close",
                  None, None, 0, 3000)
