"""Run only on an isolated Senin X11 desktop. Sends keys and replaces clipboard text."""
import os
from pathlib import Path
import subprocess as sp
import tempfile
import time
from contextlib import ExitStack

from nested import run, until


def key(combo):
    run("xdotool", "key", "--delay", "70", combo)
    time.sleep(0.5)


def activate(window):
    run("xdotool", "windowactivate", window)
    until(lambda: run("xdotool", "getactivewindow").strip() == window, "focused window")
    time.sleep(0.5)


def exercise(folder, stack):
    apps = Path("/usr/local/lib/senin/current")
    desktop = run("xdotool", "search", "--onlyvisible", "--name", "^Senin Desktop$").split()[0]
    source = folder / "note.txt"
    original = "Bună ziua!\nȘtiință și cafea"
    source.write_text(original)
    activate(desktop)
    editor = sp.Popen([apps / "senin-editor", source])
    stack.callback(editor.terminate)
    time.sleep(6)
    page = folder / "clipboard.html"
    page.write_text("""<!doctype html><meta charset=utf-8><title>SeninReady</title>
        <textarea autofocus style="position:fixed;inset:0;width:100%;height:100%"></textarea>
        <script>
        document.querySelector('textarea').oninput = function() {
            if (this.value === 'Bună ziua!\\nȘtiință și cafea') {
                this.value = 'Înapoi din Brave';
                document.title = 'SeninReceived';
            }
        };
        </script>""")
    env = os.environ.copy()
    env.pop("SENIN_DISPLAY", None)
    browser = sp.Popen(["brave-origin", "--ozone-platform=x11", "--no-first-run",
                        "--no-default-browser-check", f"--user-data-dir={folder / 'profile'}",
                        f"--app={page.as_uri()}"], env=env)
    stack.callback(browser.terminate)

    def find(title):
        return run("xdotool", "search", "--onlyvisible", "--name", title).split()[0]

    window = until(lambda: find("SeninReady|^Brave Origin$"), "Brave window", timeout=100)
    if run("xdotool", "getwindowname", window).strip() == b"Brave Origin":
        time.sleep(6)
        geometry = dict(line.split("=") for line in
                        run("xdotool", "getwindowgeometry", "--shell", window).decode().splitlines())
        if (geometry["WIDTH"], geometry["HEIGHT"]) == ("540", "600"):
            print("Selecting the free Linux option")
            run("xdotool", "mousemove", "--window", window, "270", "504", "click", "1")
        else:
            print("Unexpected first-run geometry", geometry)
    window = until(lambda: find("SeninReady"), "Brave test page", timeout=65)
    print("PASS Brave loaded local page")
    activate(desktop)
    time.sleep(2)
    run("xdotool", "mousemove", "--window", desktop, "800", "350", "click", "1")
    time.sleep(1)
    assert run("xdotool", "getactivewindow").strip() == desktop
    key("ctrl+a")
    key("ctrl+c")
    activate(window)
    run("xdotool", "mousemove", "--window", window, "200", "200", "click", "1")
    key("ctrl+v")
    until(lambda: find("SeninReceived") == window, "multiline paste into Brave")
    print("PASS Editor to Brave")
    key("ctrl+a")
    key("ctrl+c")
    activate(desktop)
    key("ctrl+a")
    key("ctrl+v")
    time.sleep(1)
    key("ctrl+s")
    expected = "Înapoi din Brave"
    until(lambda: source.read_text() == expected, "Brave text saved by Editor")
    print("PASS Brave to Editor")
    result = folder / "terminal.txt"
    terminal = sp.Popen([apps / "senin-terminal", "--exec", "python3", "-c",
                         "import sys; open(sys.argv[1], 'w').write(input())", result])
    stack.callback(terminal.terminate)
    time.sleep(14)
    key("ctrl+shift+v")
    time.sleep(1)
    key("Return")
    until(lambda: result.exists() and result.read_text() == expected, "Brave text in Terminal")
    print("PASS Brave to Terminal")


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        exercise(Path(tmp), stack)
