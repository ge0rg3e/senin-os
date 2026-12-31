"""Linux Wayland preview and headless benchmark using a disposable browser profile."""
import argparse
import contextlib
import html
import os
import re
from pathlib import Path
import signal
import statistics
import subprocess
import tempfile
import time
from urllib.parse import quote

FIREFOX = ("firefox", "firefox-esr")

MOTION = """<!doctype html><meta charset=utf-8><title>Senin frame test</title>
<style>
body { margin: 0; overflow: hidden }
div { width: 200vw; height: 100vh;
  background: repeating-linear-gradient(45deg,#205688 0 24px,#fdbc51 24px 48px);
  animation: slide 2s linear infinite alternate }
@keyframes slide { to { transform: translateX(-50%) } }
</style><div></div>"""


def snapshot(pid):
    fields = Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    memory = Path(f"/proc/{pid}/smaps_rollup").read_text().split("\nPss:")[1]
    return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK"), int(memory.split()[0])


def browser_sample(session):
    result = {}
    for stat in Path("/proc").glob("[0-9]*/stat"):
        try:
            fields = stat.read_text().rsplit(")", 1)[1].split()
            if fields[0] != "Z" and int(fields[3]) == session:
                pid = int(stat.parent.name)
                result[pid] = snapshot(pid)
        except (OSError, IndexError, ValueError):
            continue
    return result


def percentile(ordered, percent):
    """Nearest rank for a nonempty sorted sample, including short runs."""
    return ordered[(percent * len(ordered) - 1) // 100]


def update_times(frames):
    return [int(row["start_us"]) for row in frames
            if int(row["shm_bytes"]) or int(row.get("dma_frames", 0))]


def startup_summary(warmup, first_update):
    """Include the gap crossing into the sample without changing sample statistics."""
    times = update_times(warmup)
    if not times:
        return "3 s warmup: no browser buffer updates recorded"
    longest = max(b - a for a, b in zip(times, times[1:] + [first_update]))
    return (f"3 s warmup: {len(times)} paints with browser updates, "
            f"max gap through first measured update {longest / 1000:.2f} ms")


def update_phases(frames):
    """Report consecutive update gaps, including the one crossing the 5 s boundary."""
    previous = None
    boundary = int(frames[0]["start_us"]) + 5_000_000
    for label, rows in (("first 5 s", [f for f in frames if int(f["start_us"]) < boundary]),
                        ("after 5 s", [f for f in frames if int(f["start_us"]) >= boundary])):
        if not rows:
            continue
        gaps = []
        updates = 0
        for row in rows:
            if not (int(row["shm_bytes"]) or int(row.get("dma_frames", 0))):
                continue
            updates += 1
            now = int(row["start_us"])
            if previous is not None:
                gaps.append((now - previous) / 1000)
            previous = now
        longest = f"{max(gaps):.2f} ms" if gaps else "unavailable"
        text = (f"{label}: {updates}/{len(rows)} paints with updates, "
                f"max gap {longest}, {sum(g > 25 for g in gaps)} over 25 ms")
        if all("callbacks" in row for row in rows):
            sent = sum(int(row["callbacks"]) for row in rows)
            deferred = sum(int(row["deferred"]) > 0 for row in rows)
            waiting = sum(int(row["waiting_ack"]) > 0 for row in rows)
            text += (f", {sent} callbacks sent, {deferred} paints with deferred callbacks, "
                     f"{waiting} awaiting resize ack")
        yield text


def samples(log):
    # The compositor and client share stderr. A live read can end halfway
    # through a frame or include a client diagnostic between fields.
    rows = []
    with log.open(errors="replace") as stream:
        for line in stream:
            if not line.startswith("frame=") or not line.endswith("\n"):
                continue
            fields = line.split()
            if any("=" not in field for field in fields):
                continue
            row = dict(field.split("=", 1) for field in fields)
            if row.get("width", "").isdigit():
                rows.append(row)
    return rows


def stop(process):
    if process.poll() is None:
        # Debian's Brave launcher is a shell that can exit before the browser.
        # Each subprocess owns a new process group, isolated from the host session.
        os.killpg(process.pid, signal.SIGTERM)
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()


def check_console(env):
    # Keep the controlling VT for libseat and Console. The compositor handles
    # SIGTERM and restores the terminal when the preview times out.
    if not os.isatty(0) or not re.fullmatch(r"/dev/tty[0-9]+", os.ttyname(0)):
        raise SystemExit("Direct display requires an active Linux text console. "
                         "For a windowed test, omit --drm.")
    active = Path("/sys/class/tty/tty0/active").read_text().strip()
    if os.ttyname(0) != "/dev/" + active or env.get("DISPLAY") or env.get("WAYLAND_DISPLAY"):
        raise SystemExit("Use an active text console outside any graphical session.")


def summarize_kms(path):
    # The initial modeset has no page-flip event. Measure the kernel events
    # independently from the compositor's optional, lossy frame trace.
    timings = {
        "wait_us": "Flip submission to event processing",
        "present_us": "Flip submission to KMS timestamp",
        "delivery_us": "KMS timestamp to event processing",
        "motion_us": "Latest pointer motion dispatch to KMS timestamp",
        "interval_us": "Interval between KMS flips (includes idle time)",
    }
    samples = {key: [] for key in timings}
    previous = None
    flips = 0
    imports = copies = retries = 0
    with path.open(errors="replace") as trace:
        for line in trace:
            if line.startswith("frame="):
                fields = dict(pair.split("=", 1) for pair in line.split() if "=" in pair)
                imports += int(fields.get("dma_frames", 0))
                copies += int(fields.get("shm_bytes", 0))
            elif "KMS page flip completed" in line:
                flips += 1
                plain = re.sub(r"\x1b\[[0-9;]*m", "", line)
                fields = dict(re.findall(r"\b(\w+_us)=(\d+)", plain))
                for key in samples.keys() & fields.keys():
                    samples[key].append(int(fields[key]))
                # Drivers may report a constant zero sequence. Use successive
                # timestamps only within a run of valid, increasing values.
                current = int(fields.get("kms_us", 0))
                if previous and current > previous:
                    samples["interval_us"].append(current - previous)
                previous = current
            elif "deferring busy KMS page flip" in line:
                retries += 1
    print(f"{flips} completed KMS flips, {retries} retries, "
          f"{imports} DMA-BUF updates, {copies} SHM bytes")
    for key, label in timings.items():
        values = sorted(samples[key])
        if values:
            p95 = values[(95 * len(values) - 1) // 100]
            p99 = values[(99 * len(values) - 1) // 100]
            print(f"{label}, median {statistics.median(values)/1000:.2f} ms, "
                  f"p95 {p95/1000:.2f} ms, p99 {p99/1000:.2f} ms ({len(values)} samples)")


def direct_preview(command, env, log, duration):
    if log is not None:
        env["RUST_LOG"] = "warn,senin_compositor::backend::direct=info,senin_compositor::backend::direct::scanout=trace"
    with subprocess.Popen(command, env=env, stderr=log) as preview:
        try:
            if preview.wait(timeout=duration) != 0:
                raise RuntimeError("direct preview failed, check the trace")
        except (KeyboardInterrupt, subprocess.TimeoutExpired):
            preview.terminate()
            preview.wait(timeout=10)


def temporary_home(env, root):
    home = root / "home"
    for folder in ["Desktop", "Documents", "Downloads"]:
        (home / folder).mkdir(parents=True)
    env.update(HOME=str(home), XDG_CONFIG_HOME=str(home / ".config"),
               XDG_CACHE_HOME=str(home / ".cache"), XDG_DATA_HOME=str(home / ".local/share"),
               XDG_STATE_HOME=str(home / ".local/state"))
    for key in ["SENIN_X11_APPS", "SENIN_X11_DISPLAY", "WAYLAND_DISPLAY",
                "WAYLAND_SOCKET", "SENIN_DISPLAY", "DBUS_SESSION_BUS_ADDRESS"]:
        env.pop(key, None)


@contextlib.contextmanager
def headless_session(root):
    # Both browser-only runs and the desktop with Files need the same isolation.
    env = dict(os.environ, XDG_RUNTIME_DIR=str(root), XDG_SESSION_TYPE="wayland",
               SENIN_FRAME_TRACE="1", RUST_LOG="warn")
    temporary_home(env, root)
    for key in ("DISPLAY", "XAUTHORITY", "GDK_BACKEND", "QT_QPA_PLATFORM",
                "SESSION_MANAGER", "AT_SPI_BUS_ADDRESS",
                "DBUS_STARTER_ADDRESS", "DBUS_STARTER_BUS_TYPE", "SENIN_HEADLESS_DRAG",
                "SENIN_RENDER_NODE"):
        env.pop(key, None)

    # No service directories. A connection to the test bus must not start
    # installed desktop portals, keyrings or a second session manager.
    config = root / "bus.conf"
    config.write_text(f"""<busconfig>
  <type>session</type>
  <listen>unix:path={quote(str(root / 'bus'))}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
    <allow own="*"/>
  </policy>
</busconfig>""")
    with subprocess.Popen(["dbus-daemon", "--nofork", "--print-address=1",
                           f"--config-file={config}"], env=env, stdout=subprocess.PIPE,
                          text=True, start_new_session=True) as bus:
        try:
            address = bus.stdout.readline().strip()
            if not address:
                raise RuntimeError("private D-Bus session failed to start")
            env["DBUS_SESSION_BUS_ADDRESS"] = address
            yield env
        finally:
            stop(bus)


def add_desktop(command):
    wallpaper = Path("/usr/local/share/senin/wallpaper-session.jpg")
    if not wallpaper.is_file():
        wallpaper = Path("distro/common/background.png").resolve(strict=True)
    command.extend(["--desktop", str(wallpaper)])


def browser_command(browser, root, url, env):
    profile = root / "profile"
    if Path(browser).name in FIREFOX:
        profile.mkdir()
        (profile / "user.js").write_text(
            'user_pref("browser.shell.checkDefaultBrowser", false);\n'
            'user_pref("browser.aboutwelcome.enabled", false);\n'
            'user_pref("browser.startup.homepage_override.mstone", "ignore");\n'
        )
        # A fresh Firefox profile maximizes on the 1280x720 test output.
        # Start floating so a left-edge drag hits the resize grip.
        (profile / "xulstore.json").write_text(
            '{"chrome://browser/content/browser.xhtml":{"main-window":'
            '{"width":"900","height":"600","sizemode":"normal"}}}'
        )
        env["MOZ_ENABLE_WAYLAND"] = "1"
        return [browser, "--no-remote", "--profile", str(profile), url]
    command = [browser, f"--user-data-dir={profile}", "--no-first-run",
               "--no-default-browser-check", "--disable-sync", "--ozone-platform=wayland"]
    if url == "about:blank":
        return [*command, url]
    return [*command, "--disable-background-networking", "--mute-audio", f"--app={url}"]


def interactive(args, root):
    if args.render_node or args.mode != "stationary" or args.video:
        raise ValueError("the interactive preview picks the host GPU and uses manual input")
    command = [args.compositor, "--wayland"]
    if args.dmabuf:
        command.append("--dmabuf")
    if args.drm:
        command.append("--drm")
    env = dict(os.environ, XDG_RUNTIME_DIR=str(root))
    if args.desktop:
        # The nested host still needs Xauthority after changing HOME.
        if env.get("DISPLAY"):
            env.setdefault("XAUTHORITY", str(Path.home() / ".Xauthority"))
        temporary_home(env, root)
        env["DBUS_SESSION_BUS_ADDRESS"] = f"unix:path={root / 'bus'}"
        add_desktop(command)
    else:
        command.extend(["--", *browser_command(args.browser, root, "about:blank", env)])
    if args.drm:
        # Preserve the last real KMS trace on a failed console check.
        check_console(env)
    if args.trace:
        env["SENIN_FRAME_TRACE"] = "1"
    with args.trace.open("w") if args.trace else contextlib.nullcontext() as log:
        if args.drm:
            try:
                return direct_preview(command, env, log, args.drm_timeout)
            finally:
                if args.trace:
                    summarize_kms(args.trace)
        preview = subprocess.Popen(command, env=env, stderr=log, start_new_session=True)
        try:
            if preview.wait() != 0:
                raise RuntimeError("preview failed to start or exited with an error")
        except KeyboardInterrupt:
            pass
        finally:
            stop(preview)
            for _ in range(100):
                if not browser_sample(preview.pid):
                    break
                time.sleep(.05)


def run(args, root, env):
    fixture = root / "motion.html"
    if args.video:
        url = html.escape(args.video.resolve(strict=True).as_uri())
        fixture.write_text(f'<video style="width:100%" autoplay muted loop src="{url}"></video>')
    else:
        fixture.write_text(MOTION)
    if args.dmabuf and not args.render_node:
        raise ValueError("headless --dmabuf requires --render-node")
    if args.render_node:
        env["SENIN_RENDER_NODE"] = str(args.render_node)
    if args.mode != "stationary":
        env["SENIN_HEADLESS_DRAG"] = args.mode
    log = root / "frames.log"
    with log.open("w") as trace:
        command = [args.compositor, "--headless"]
        if args.dmabuf:
            command.append("--dmabuf")
        files = None
        if args.with_files:
            add_desktop(command)
        server = subprocess.Popen(command, env=env, stdout=subprocess.DEVNULL,
                                  stderr=trace, text=True, start_new_session=True)
        try:
            env["WAYLAND_DISPLAY"] = f"wayland-senin-{server.pid}"
            for _ in range(100):
                if (root / env["WAYLAND_DISPLAY"]).is_socket():
                    break
                if server.poll() is not None:
                    raise RuntimeError(log.read_text())
                time.sleep(.05)
            else:
                raise RuntimeError("compositor did not create its socket")
            if args.with_files:
                native_env = dict(env, SENIN_DISPLAY=str(root / f"senin-{server.pid}.sock"))
                files = subprocess.Popen([Path(args.compositor).with_name("senin-files")],
                                         env=native_env, start_new_session=True)
                for _ in range(160):
                    if any(int(r["native_bytes"]) > 0 for r in samples(log)):
                        break
                    if files.poll() is not None or server.poll() is not None:
                        raise RuntimeError("Files or the compositor exited during desktop startup")
                    time.sleep(.05)
                else:
                    raise RuntimeError("Files did not present a native frame")
            command = browser_command(args.browser, root, fixture.as_uri(), env)
            if args.firefox_offline:
                command.insert(1, "--offline")
                print("Firefox offline control with a disposable profile")
            browser = subprocess.Popen(command, env=env, start_new_session=True)
            try:
                time.sleep(3)
                initial = browser_sample(browser.pid)
                start = time.monotonic()
                before, _ = snapshot(server.pid)
                warmup = samples(log)
                time.sleep(args.seconds)
                after, pss = snapshot(server.pid)
                elapsed = time.monotonic() - start
                frames = samples(log)[len(warmup):]
                final = browser_sample(browser.pid)
                browser_cpu = sum(final[p][0] - initial[p][0] for p in final.keys() & initial.keys())
                browser_pss = sum(v[1] for v in final.values())
                if browser.poll() is not None or server.poll() is not None:
                    raise RuntimeError("browser or compositor exited during the sample")
                if files is not None and files.poll() is not None:
                    raise RuntimeError("Files exited during the browser sample")
                copies = [int(f["shm_bytes"]) for f in frames if int(f["shm_bytes"])]
                imported = sum(int(f.get("dma_frames", 0)) for f in frames)
                if args.dmabuf and imported < 2:
                    raise RuntimeError("no sustained DMA-BUF stream")
                if len(copies) + imported < 2:
                    raise RuntimeError("no sustained Wayland buffer stream")
                if args.mode != "stationary":
                    field = "width" if args.mode == "resize" else "x"
                    if len({f[field] for f in frames}) < 10:
                        raise RuntimeError(f"window did not {args.mode}")
                # Movement can repaint a stale client texture at full refresh.
                # Measure the gaps between actual client buffer updates separately.
                updates = update_times(frames)
                gaps = sorted((b - a) / 1000 for a, b in zip(updates, updates[1:]))
                if not gaps:
                    raise RuntimeError("no consecutive client updates during sample")
                paint = sorted(int(f["paint_us"]) / 1000 for f in frames)
                uploads = sum(int(f["upload_bytes"]) for f in frames)
                print(startup_summary(warmup, updates[0]))
                if args.seconds > 5:
                    for summary in update_phases(frames):
                        print(summary)
                print(f"{frames[0]['renderer']} {args.mode} {elapsed:.2f}s, {len(frames)} paints, {len(copies)} with SHM updates, {imported} DMA-BUF updates, "
                      f"{sum(copies)/elapsed/1e6:.1f} MB/s copied, {uploads/elapsed/1e6:.1f} MB/s uploaded, "
                      f"median paint {statistics.median(paint):.2f} ms, "
                      f"paint p95 {percentile(paint, 95):.2f} ms, p99 {percentile(paint, 99):.2f} ms, max {paint[-1]:.2f} ms, "
                      f"client gaps p95 {percentile(gaps, 95):.2f} ms, p99 {percentile(gaps, 99):.2f} ms, max {gaps[-1]:.2f} ms, "
                      f"{sum(gap > 25 for gap in gaps)} over 25 ms, "
                      f"Senin CPU {100*(after-before)/elapsed:.1f}%, PSS {pss/1024:.1f} MiB, "
                      f"browser CPU {100*browser_cpu/elapsed:.1f}%, PSS {browser_pss/1024:.1f} MiB")
            finally:
                stop(browser)
                for _ in range(100):
                    if not browser_sample(browser.pid):
                        break
                    time.sleep(.05)
        finally:
            if files is not None:
                stop(files)
            stop(server)
            if args.trace:
                args.trace.write_bytes(log.read_bytes())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--mode", choices=["stationary", "move", "resize"], default="stationary")
    parser.add_argument("--interactive", action="store_true", help="open the browser in a nested Senin window until closed")
    parser.add_argument("--with-files", action="store_true", help="benchmark the browser over Files on the headless desktop")
    parser.add_argument("--desktop", action="store_true", help="open the Senin desktop with a temporary home")
    parser.add_argument("--drm", action="store_true", help="use a separate active Linux VT for interactive KMS output")
    parser.add_argument("--drm-timeout", type=int, default=60, help="stop direct preview after this many seconds")
    parser.add_argument("--dmabuf", action="store_true", help="enable and verify client GPU buffer imports")
    parser.add_argument("--render-node", type=Path, help="use GBM/EGL on a DRM render node")
    parser.add_argument("--browser", default="brave-browser", help="Chromium-based executable, firefox or firefox-esr")
    parser.add_argument("--firefox-offline", action="store_true",
                        help="run a local headless Firefox benchmark with --offline")
    parser.add_argument("--compositor", default="target/release/senin-compositor")
    parser.add_argument("--video", type=Path, help="optional local clip instead of CSS motion")
    parser.add_argument("--seconds", type=int, default=5)
    parser.add_argument("--trace", type=Path)
    args = parser.parse_args()
    if args.desktop:
        args.interactive = True
    if args.firefox_offline and (args.interactive or Path(args.browser).name not in FIREFOX):
        parser.error("--firefox-offline requires a headless run with --browser firefox or firefox-esr")
    if args.with_files and args.interactive:
        parser.error("--with-files is for headless benchmarks. Open Files from Start with --desktop.")
    if args.drm and (not args.interactive or args.drm_timeout < 1):
        parser.error("--drm requires --interactive and a positive timeout")
    with tempfile.TemporaryDirectory(prefix="senin-wayland-") as directory:
        if args.interactive:
            interactive(args, Path(directory))
        else:
            with headless_session(Path(directory)) as env:
                run(args, Path(directory), env)
