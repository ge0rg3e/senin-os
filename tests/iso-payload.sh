#!/bin/bash
# Check the actual live filesystem copied by Debian Installer, without mounting it.
set -euo pipefail
export LC_ALL=C
iso=$(realpath -- "${1:?pass the Senin ISO path}")
[[ -f $iso ]] || exit 1
# Senin uses one contiguous ISO extent for filesystem.squashfs.
lba=$(xorriso -indev "$iso" -find /live/filesystem.squashfs -exec report_lba -- |
      awk -F, '/^File data lba:/ {print $2+0}')
[[ $lba =~ ^[1-9][0-9]*$ ]] || { echo "Expected a single SquashFS extent" >&2; exit 1; }
image=(unsquashfs -offset "$((lba * 2048))")
"${image[@]}" -lln "$iso" | awk '
    $NF == "squashfs-root"     { root = ($1 == "drwxr-xr-x" && $2 == "0/0") }
    $NF == "squashfs-root/tmp" { tmp  = ($1 == "drwxrwxrwt" && $2 == "0/0") }
    END {
        if (!root) print "Expected root-owned / mode 0755" > "/dev/stderr"
        if (!tmp) print "Expected root-owned /tmp mode 1777" > "/dev/stderr"
        exit !(root && tmp)
    }'
"${image[@]}" -cat "$iso" etc/systemd/system/senin-display.service |
    cmp "$(dirname "$0")/../distro/vm/senin-display.service" -
echo "Installed directory modes and display service match the expected payload."
