#!/bin/bash
set -euo pipefail

if [[ $# != 1 ]]; then
    echo 'Usage: bash distro/iso/installer/stage.sh INSTALLER_OVERLAY' >&2
    exit 2
fi

output=$1
installer=$(realpath "$(dirname "$0")")
repo=$(realpath "$installer/../../..")
graphics=$output/usr/share/graphics

install -d "$graphics" "$output/usr/lib/senin"
gtk_cflags=$(pkg-config --cflags gtk+-2.0)
gtk_libs=$(pkg-config --libs gtk+-2.0)
cc -shared -fPIC -O2 -Wall -Wextra -Wno-deprecated-declarations \
    $gtk_cflags "$installer/shell.c" "$installer/artwork.c" \
    $gtk_libs -o "$output/usr/lib/senin/installer-shell.so"
cc -O2 -Wall -Wextra -Wno-deprecated-declarations \
    $gtk_cflags "$installer/welcome.c" "$installer/artwork.c" \
    $gtk_libs -o "$output/usr/lib/senin/installer-welcome"
install -m 644 "$repo/icons/logo.png" "$graphics/senin-symbol.png"
install -Dm 644 /usr/share/fonts/truetype/dejavu/DejaVuSans.ttf \
    "$output/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"
install -Dm 644 /usr/share/doc/fonts-dejavu-core/copyright \
    "$output/usr/share/doc/fonts-dejavu-core/copyright"

# Rasterize the desktop wallpaper for the installer's PNG loader.
{
    printf '%s' '<svg xmlns="http://www.w3.org/2000/svg" width="1120" height="630"><image width="1120" height="630" href="data:image/png;base64,'
    base64 -w0 "$repo/distro/common/background.png"
    printf '%s' '"/></svg>'
} | rsvg-convert > "$graphics/senin-wallpaper.png"

rsvg-convert --page-width=420 --page-height=62 --width=127 --left=28 --top=14 \
    --background-color='#0d1017' "$repo/.github/logo.svg" > "$graphics/logo_debian.png"
rsvg-convert --page-width=420 --page-height=58 --width=144 --left=26 --top=10 \
    --background-color='#181b20' "$repo/.github/logo.svg" > "$graphics/logo_debian_dark.png"
