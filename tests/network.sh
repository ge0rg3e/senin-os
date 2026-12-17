#!/bin/bash
# Run by network.py in a disposable Senin preview with one virtio NIC.
set -Eeu
exec >/dev/ttyS0 2>&1
trap 'echo NETWORK_FAILED' ERR
systemctl is-enabled --quiet systemd-networkd systemd-resolved
systemctl start dbus.socket systemd-networkd systemd-resolved

probe() {
    for i in {1..30}; do
        if ip -4 route show default | grep -q 'proto dhcp'; then break; fi
        sleep 1
    done
    ip -4 route show default | grep 'proto dhcp'
    systemctl kill --kill-whom=main --signal=SIGUSR2 systemd-resolved
    getent ahostsv4 example.com | grep -m1 STREAM
    python3 - <<'PY'
from pathlib import Path
from urllib.request import urlopen

with urlopen("https://example.com/", timeout=20) as response:
    path = Path("/run/senin-net.html")
    path.write_bytes(response.read(65536))
    if response.status != 200 or b"Example Domain" not in path.read_bytes():
        raise ValueError("Unexpected HTTPS response")
    print("HTTPS_OK", response.status, path.stat().st_size)
PY
}

probe
echo LINK_DOWN_NOW
for i in {1..20}; do
    if [[ -z $(ip -4 route show default) ]]; then break; fi
    sleep 1
done
[[ -z $(ip -4 route show default) ]]
echo LINK_UP_NOW
probe
echo NETWORK_DONE
exit 0
