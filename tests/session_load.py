"""Run on an isolated Senin desktop with DISPLAY and SENIN_DISPLAY exported."""
import os
from pathlib import Path
import signal
import struct
import subprocess
import time
from contextlib import ExitStack

from nested import Client, run, until


APPS = Path("/usr/local/lib/senin/current")
ADDRESS = Path(os.environ["SENIN_DISPLAY"])


def memory(label, processes):
    def kib(path, field):
        return int(next(line.split()[1] for line in Path(path).read_text().splitlines()
                        if line.startswith(field + ":")))

    available = kib("/proc/meminfo", "MemAvailable")
    rss = [kib(f"/proc/{pid}/status", "VmRSS") for pid in processes]
    print(label, "available KiB", available, "compositor RSS", rss[0], "app RSS sum", sum(rss[1:]))


def probe(stack, name):
    client = stack.enter_context(Client(ADDRESS))
    client.socket.settimeout(25)
    client.send(1, struct.pack("<I", 5))
    client.send(2, name.encode())
    client.frame(bytes([92, 163, 72, 255]))
    assert client.event(17) == b"\x01"
    return client


def stop(process):
    if process.poll() is None:
        process.kill()
    process.wait(timeout=10)


def exercise(server):
    memory("baseline", [server])
    with ExitStack() as stack:
        apps = []
        for app in ["files", "editor", "terminal"] * 3 + ["editor"]:
            process = subprocess.Popen([APPS / f"senin-{app}"])
            stack.callback(stop, process)
            apps.append(process)
            time.sleep(2)
        time.sleep(35)
        assert all(app.poll() is None for app in apps)
        first = probe(stack, "First probe")
        second = probe(stack, "Second probe")
        assert first.event(17) == b"\x00"
        memory("loaded", [server] + [app.pid for app in apps])
        run("xdotool", "key", "j")
        assert struct.unpack("<IB", second.event(21)) == (ord("j"), 0)
        run("xdotool", "keydown", "alt", "key", "--repeat", "36",
            "--delay", "65", "Tab", "key", "Escape", "keyup", "alt")
        run("xdotool", "key", "m")
        assert struct.unpack("<IB", second.event(21)) == (ord("m"), 0)
        print("PASS 36 rapid switches and cancel")
        apps[-1].send_signal(signal.SIGSTOP)
        until(lambda: "State:\tT" in Path(f"/proc/{apps[-1].pid}/status").read_text(),
              "stopped editor")
        run("xdotool", "key", "--delay", "100", "alt+Tab")
        assert second.event(17) == b"\x00"
        print("PASS focus moved while Editor stopped")
        stop(apps[-1])
        recovered = probe(stack, "Recovery probe")
        run("xdotool", "key", "k")
        assert struct.unpack("<IB", recovered.event(21)) == (ord("k"), 0)
        assert all(app.poll() is None for app in apps[:-1])
        print("PASS new window, keyboard and surviving applications")
    time.sleep(6)
    memory("closed", [server])
    print("SESSION_LOAD_PASS")


if __name__ == "__main__":
    exercise(int(os.environ["SENIN_TEST_SERVER_PID"]))
