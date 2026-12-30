"""Run a short headless Brave benchmark under CPU and optional read-only I/O load."""
import argparse
from contextlib import ExitStack
import mmap
import os
from pathlib import Path
import random
import stat
import subprocess
import sys
import time


def read_load(path, done):
    # Avoid cache eviction and writes to the user's disk. One outstanding
    # 128 KiB read with a 4 ms pause limits the load to about 31 MiB/s.
    chunk = 128 * 1024
    if not path.is_file():
        raise ValueError("the read fixture must be a regular file")
    with open(path, "rb", buffering=0, opener=lambda p, f: os.open(p, f | os.O_DIRECT)) as file:
        info = os.fstat(file.fileno())
        blocks = info.st_size // chunk
        if not stat.S_ISREG(info.st_mode) or not blocks:
            raise ValueError("use a regular file of at least 128 KiB on a direct I/O filesystem")
        rng = random.Random(23)
        count = 0
        start = time.monotonic()
        with mmap.mmap(-1, chunk) as buffer:
            while not done():
                if os.preadv(file.fileno(), [buffer], rng.randrange(blocks) * chunk) != chunk:
                    raise RuntimeError("short read from pressure fixture")
                count += 1
                time.sleep(.004)
        elapsed = time.monotonic() - start
        print(f"Read {count * chunk / 1048576:.1f} MiB in {elapsed:.2f}s")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cpus", required=True, nargs=2, type=int, help="two logical CPU IDs")
    parser.add_argument("--baseline", action="store_true", help="pin the preview without adding load")
    parser.add_argument("--read-file", type=Path, help="existing local file for direct reads")
    parser.add_argument("--render-node", type=Path, default=Path("/dev/dri/renderD128"))
    parser.add_argument("--mode", choices=["move", "resize"], default="move")
    parser.add_argument("--trace", type=Path)
    args = parser.parse_args()
    cpus = set(args.cpus)
    if len(cpus) != 2 or not cpus <= os.sched_getaffinity(0):
        parser.error("select two different available CPUs")
    if args.baseline and args.read_file:
        parser.error("--baseline excludes I/O load")
    if args.trace and (args.trace.exists() or args.trace.is_symlink()):
        parser.error("choose a new path for the trace")
    # Only this process and its children inherit the limited CPU set.
    os.sched_setaffinity(0, cpus)
    command = [sys.executable, Path(__file__).with_name("wayland_browser.py"),
               "--dmabuf", "--with-files", "--render-node", args.render_node,
               "--mode", args.mode, "--seconds", "7"]
    if args.trace:
        command.extend(["--trace", args.trace])
    with ExitStack() as stack:
        if not args.baseline:
            for _ in cpus:
                load = stack.enter_context(subprocess.Popen(
                    [sys.executable, "-c", "import time\nend=time.monotonic()+15\nwhile time.monotonic()<end: pass"]))
                stack.callback(load.terminate)
        with subprocess.Popen(command) as preview:
            if args.read_file:
                read_load(args.read_file, lambda: preview.poll() is not None)
            if preview.wait():
                raise SystemExit("Wayland benchmark failed")


if __name__ == "__main__":
    main()
