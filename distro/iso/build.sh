#!/bin/bash
set -euo pipefail
export LC_ALL=C
umask 022

if [[ $# != 2 || $EUID != 0 || $(dpkg --print-architecture) != amd64 ]]; then
    echo 'Usage on a Debian 13 amd64 builder: sudo bash distro/iso/build.sh BINARY_DIRECTORY OUTPUT_DIRECTORY' >&2
    exit 2
fi

binary_dir=$(realpath "$1")
output=$(realpath -m "$2")
iso_dir=$(realpath "$(dirname "$0")")
repo=$(realpath "$iso_dir/../..")
applications=(senin-compositor senin-files senin-terminal senin-editor senin-media senin-settings)
for app in "${applications[@]}"; do
    if [[ ! -x "$binary_dir/$app" ]] || ! readelf -h "$binary_dir/$app" | grep -q 'X86-64'; then
        echo "Expected a Linux amd64 executable at $binary_dir/$app" >&2
        exit 1
    fi
done

if [[ -e "$output" || -L "$output" ]]; then
    echo "The output directory already exists. Use a new directory." >&2
    exit 1
fi
mkdir -p "$(dirname "$output")"

work=$(mktemp -d "${TMPDIR:-/var/tmp}/senin-iso.XXXXXXXX")
printf 'Build directory: %s\n' "$work"
staged=
cleanup() {
    local status=$?
    if [[ -n "$staged" && -d "$staged" ]]; then
        rm -f -- "$staged/senin-amd64.iso" "$staged/SHA256SUMS"
        rmdir -- "$staged"
    fi
    if ((status != 0)); then
        printf 'Build files kept in %s\n' "$work" >&2
    fi
}
trap cleanup EXIT
cd "$work"
# greetd starts the live desktop. Disable live-config's separate X11 autologin.
live_args='boot=live components username=senin-live hostname=senin-live live-config.noautologin'
lb config \
    --ignore-system-defaults \
    --distribution trixie \
    --architecture amd64 \
    --binary-image iso-hybrid \
    --image-name senin \
    --iso-volume 'Senin OS amd64' \
    --iso-publisher 'Senin OS' \
    --iso-application 'Senin OS Installer' \
    --bootloaders 'grub-pc grub-efi' \
    --uefi-secure-boot enable \
    --debian-installer live \
    --debian-installer-gui true \
    --archive-areas 'main non-free-firmware' \
    --firmware-binary true \
    --firmware-chroot true \
    --apt-recommends false \
    --chroot-squashfs-compression-type zstd \
    --checksums sha256 \
    --bootappend-live "$live_args quiet splash" \
    --bootappend-live-failsafe "$live_args nomodeset" \
    --mirror-bootstrap https://deb.debian.org/debian \
    --mirror-chroot-security https://deb.debian.org/debian-security \
    --mirror-binary-security https://deb.debian.org/debian-security

# List the live packages for removal after Debian Installer copies the system.
mv config/package-lists/live.list.chroot config/package-lists/live.list.chroot_live
cp -a --no-preserve=mode,ownership "$iso_dir/config/." config/
root=$work/config/includes.chroot
bins=$root/usr/local/bin
install -d "$bins"
for app in "${applications[@]}"; do
    install -m 755 -s "$binary_dir/$app" "$bins/$app"
done
install -m 755 "$repo/distro/vm/senin-session" "$repo/distro/vm/senin-xclient" "$bins/"
install -Dm 644 "$repo/wallpaper.jpg" "$root/usr/local/share/senin/wallpaper.jpg"
install -Dm 644 "$repo/icons/logo.png" "$root/usr/local/share/pixmaps/senin.png"
install -Dm 644 "$repo/distro/vm/greetd.toml" "$root/etc/greetd/config.toml"
theme=$root/usr/share/plymouth/themes/senin
install -d "$theme"
install -m 644 "$repo/distro/vm/boot/"* "$theme/"
install -m 644 "$repo/icons/logo.png" "$theme/logo.png"
install -Dm 755 "$repo/distro/vm/senin-configure-x11" "$root/tmp/senin-configure-x11"
chmod 755 config/hooks/normal/*.hook.chroot

graphics=config/includes.installer/usr/share/graphics
install -d "$graphics"
rsvg-convert --height=58 --background-color='#eef1f5' "$repo/.github/logo-dark.svg" \
    > "$graphics/logo_debian.png"
rsvg-convert --height=58 --background-color='#181b20' "$repo/.github/logo.svg" \
    > "$graphics/logo_debian_dark.png"
rsvg-convert --page-width=800 --page-height=600 --width=286 --left=76 --top=153 \
    --background-color='#181b20' "$repo/.github/logo.svg" \
    > config/bootloaders/grub-pc/splash.png

lb build
built=$work/senin-amd64.hybrid.iso
test -s "$built"
staged=$(mktemp -d "$(dirname "$output")/.senin-iso.XXXXXXXX")
install -m 644 "$built" "$staged/senin-amd64.iso"
(cd "$staged" && sha256sum senin-amd64.iso > SHA256SUMS && sha256sum -c SHA256SUMS)
chmod 755 "$staged"
mv -T --no-clobber -- "$staged" "$output"
if [[ -d "$staged" ]]; then
    echo "The output directory was created during the build. Use a new directory." >&2
    exit 1
fi
lb clean --all
cd /
rm -rf -- "$work"
