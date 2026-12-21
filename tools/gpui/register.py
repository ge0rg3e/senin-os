#!/usr/bin/env python3
"""Install a rebuilt GPUI app for this user, preserving the original outside Senin."""
import argparse
import os
from pathlib import Path
import re
import shlex
import shutil
import tempfile

TOOLS = Path(__file__).resolve().parent
BUILD = TOOLS.parents[1] / "target/gpui-native"
DATA = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
CONFIG = Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")


def replace(path, source, mode):
    path.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        staged = Path(tmp) / path.name
        if isinstance(source, Path):
            shutil.copyfile(source, staged)
        else:
            staged.write_text(source)
        staged.chmod(mode)
        staged.replace(path)


def entry(source, runner, name):
    lines = source.read_text().splitlines()
    start = lines.index("[Desktop Entry]") + 1
    end = next((i for i in range(start, len(lines)) if lines[i].startswith("[")), len(lines))
    main = lines[start:end]
    if "DBusActivatable=true" in main:
        raise SystemExit(f"{source} uses D-Bus activation instead of Exec")
    prefix = f'"{runner}" '
    for i, line in enumerate(main):
        if line.startswith("Exec="):
            command = line[5:].removeprefix(prefix)
            if Path(shlex.split(command)[0]).name != name:
                raise SystemExit(f"Expected {name} as the executable in {source}")
            main[i] = f"Exec={prefix}{command}"
            break
    else:
        raise SystemExit(f"Missing Exec in {source}")
    main = [line for line in main if not line.startswith("X-Senin-Native=")]
    main.insert(0, "X-Senin-Native=true")
    return "\n".join(lines[:start] + main + lines[end:]) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--remove", action="store_true", help="restore the original launch commands")
    parser.add_argument("name", help="executable and desktop ID without .desktop")
    args = parser.parse_args()
    name = args.name
    if not re.fullmatch(r"[a-zA-Z0-9_][a-zA-Z0-9_.-]*", name):
        parser.error("invalid application name")
    binary = BUILD / "build/release" / name
    base = DATA / "senin/gpui" / name
    if not base.is_absolute() or any(c in str(base) for c in '"$%\\\n`'):
        parser.error("unsupported XDG data path for desktop Exec")
    filename = name + ".desktop"
    user = DATA / "applications" / filename
    auto = CONFIG / "autostart" / filename
    runner = base / "run"
    if args.remove:
        for path in (user, auto):
            if not path.is_file():
                continue
            content = path.read_text()
            prefix = f'Exec="{runner}" '
            if prefix not in content:
                continue
            restored = content.replace(prefix, "Exec=", 1).replace("X-Senin-Native=true\n", "", 1)
            backup = base / (path.parent.name + ".original")
            if path == user and not backup.exists():
                # This registration created an override of a system entry.
                path.unlink()
            else:
                replace(path, restored, path.stat().st_mode & 0o777)
            print(path)
        return
    if not binary.is_file():
        parser.error(f"build {name} with tools/gpui/build.sh first")
    roots = os.environ.get("XDG_DATA_DIRS") or "/usr/local/share:/usr/share"
    candidates = [user] + [Path(root) / "applications" / filename for root in roots.split(":") if root]
    source = next((p for p in candidates if p.is_file()), None)
    if not source:
        parser.error(f"could not find {filename}")
    entries = [(user, entry(source, runner, name))]
    if auto.is_file():
        entries.append((auto, entry(auto, runner, name)))
    replace(base / "bin" / name, binary, 0o755)
    replace(runner, TOOLS / "run", 0o755)
    manifest = BUILD / "vulkan/usr/share/vulkan/icd.d/nvidia_icd.json"
    if manifest.is_file():
        replace(base / "nvidia_icd.json", manifest, 0o644)
    for path, content in entries:
        backup = base / (path.parent.name + ".original")
        if path.exists() and not backup.exists():
            shutil.copy2(path, backup)
        replace(path, content, path.stat().st_mode & 0o777 if path.exists() else 0o644)
        print(path)


if __name__ == "__main__":
    main()
