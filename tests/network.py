"""Verify DHCP, DNS and HTTPS across a virtual cable disconnect in QEMU."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile
import time


def command(vm, operation, **arguments):
    message = {"execute": operation, "arguments": arguments}
    print(json.dumps(message), file=vm.stdin, flush=True)
    while True:
        reply = json.loads(vm.stdout.readline())
        if "error" in reply:
            raise RuntimeError(reply["error"])
        if "return" in reply:
            return


def check(vm, log):
    json.loads(vm.stdout.readline())
    command(vm, "qmp_capabilities")
    stage = 0
    for _ in range(220):
        time.sleep(1)
        data = log.read_text(errors="replace")
        if vm.poll() is not None or "NETWORK_FAILED" in data or "Failed to start kernel-command-line" in data:
            raise RuntimeError("Guest network test failed")
        if stage == 0 and "LINK_DOWN_NOW" in data:
            command(vm, "set_link", name="net0", up=False)
            stage = 1
        if stage == 1 and "LINK_UP_NOW" in data:
            command(vm, "set_link", name="net0", up=True)
            stage = 2
        if stage == 2 and "NETWORK_DONE" in data and data.count("HTTPS_OK") == 2:
            print("PASS DHCP, DNS and HTTPS before and after link loss")
            return
    raise TimeoutError("Guest network test timed out")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("--qemu", default="qemu-system-x86_64")
    parser.add_argument("--firmware")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        script = Path(tmp) / "probe.raw"
        script.write_bytes(Path(__file__).with_suffix(".sh").read_bytes().replace(
            b"\r", b"").ljust(65536, b" "))
        log = Path(tmp) / "serial.log"
        log.touch()
        cmd = [args.qemu]
        if args.firmware:
            cmd.extend(["-L", args.firmware])
        cmd.extend([
            "-m", "3072", "-smp", "2", "-accel", "tcg,thread=multi",
            "-nic", "user,model=virtio-net-pci,id=net0", "-display", "none",
            "-qmp", "stdio", "-serial", f"file:{log}", "-no-reboot",
            "-kernel", args.image / "vmlinuz", "-initrd", args.image / "initrd.img",
            "-drive", f"file={args.image / 'senin.qcow2'},format=qcow2,if=virtio,snapshot=on",
            "-drive", f"file={script},format=raw,if=virtio,readonly=on",
            "-append", "root=LABEL=senin-root rw console=ttyS0 quiet "
            "systemd.mask=serial-getty@ttyS0.service systemd.unit=kernel-command-line.target "
            'systemd.run="/bin/bash /dev/vdb" systemd.run_success_action=none '
            "systemd.run_failure_action=none",
        ])
        with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as vm:
            try:
                check(vm, log)
            except Exception:
                print(log.read_text(errors="replace")[-2000:])
                raise
            finally:
                vm.kill()


if __name__ == "__main__":
    main()
