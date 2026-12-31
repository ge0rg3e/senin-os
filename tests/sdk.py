"""Build an external SDK app and check its first frame on an isolated Senin desktop."""
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from wayland_browser import headless_session


def check(compositor):
    generator = Path("senin-new").resolve()
    app_id = "org.example.SdkDemo"
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        project = root / app_id
        for name in ("../escape", app_id, app_id):
            exists = project.exists()
            result = subprocess.run([generator, name], cwd=root, capture_output=True)
            assert (result.returncode == 0) == (name == app_id and not exists), result.stderr
        entry = (project / f"{app_id}.desktop").read_text()
        assert "Exec=org-example-sdkdemo\n" in entry
        build_env = dict(os.environ, CARGO_TARGET_DIR=str(root / "target"))
        subprocess.run(["cargo", "build", "--manifest-path", project / "Cargo.toml"],
                       env=build_env, check=True)
        binary = root / "target/debug/org-example-sdkdemo"
        assert "StartupWMClass=org-example-sdkdemo\n" in entry
        assert "X-Senin-Native=true\n" in entry
        check_native(compositor, binary)


def check_native(compositor, binary):
    with tempfile.TemporaryDirectory() as directory, headless_session(Path(directory)) as env:
        run = subprocess.run([
            compositor, "--headless", "--", "env", "-u", "WAYLAND_DISPLAY",
            "-u", "WAYLAND_SOCKET", "-u", "DISPLAY", "timeout", "4", binary,
        ], env=env, check=True, timeout=15, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, text=True)
    assert re.search(r"native_bytes=[1-9]\d* shm_bytes=0 .*wayland_commits=0", run.stdout), run.stdout[-2000:]
    print("PASS native Senin frame without Wayland or X11")


if __name__ == "__main__":
    check(sys.argv[1] if len(sys.argv) > 1 else "target/debug/senin-compositor")
