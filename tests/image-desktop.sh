#!/bin/bash
# Smoke test the two staging modes without root or a running graphical session.
set -euo pipefail
cd "$(dirname "$0")/.."
release=${1:-target/release}
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export HOME=$work/home XDG_RUNTIME_DIR=$work/run
mkdir -m 700 "$HOME" "$XDG_RUNTIME_DIR"
unset WAYLAND_DISPLAY DISPLAY SENIN_DISPLAY
for image in iso vm; do
    root=$work/$image
    if [[ $image == iso ]]; then
        grep -qxF obs-plugins distro/iso/config/package-lists/senin.list.chroot
        bash distro/common/desktop.sh "$release" "$root" -s
    else
        grep -Eq '^packages[+]?=(.*,)?obs-plugins(,|$)' distro/vm/build.sh
        SENIN_COMPOSITOR="$release/senin-compositor" bash distro/common/desktop.sh "$release" "$root"
        cmp "$release/senin-compositor" "$root/usr/local/bin/senin-compositor"
    fi
    binary=$root/usr/local/bin/senin-compositor
    grep -aqF 'org.freedesktop.impl.portal.ScreenCast' "$binary"
    grep -aqF 'obs-plugins' "$root/usr/local/bin/senin-software"
    timeout 10 "$binary" --headless -- /bin/true > "$work/$image.log"
    grep '^WAYLAND_DISPLAY=.' "$work/$image.log"
done
