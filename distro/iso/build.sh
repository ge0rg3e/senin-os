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
applications=(senin-compositor senin-files senin-terminal senin-editor senin-media senin-settings senin-task-manager senin-calendar senin-calculator senin-software senin-update)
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
live_args='boot=live components username=senin hostname=senin live-config.noautologin'
# Prefer senin over DHCP names. The ?= form keeps the hostname prompt editable.
installer_args='netcfg/hostname=senin netcfg/get_hostname?=senin'
lb config \
    --ignore-system-defaults \
    --distribution trixie \
    --architecture amd64 \
    --binary-image iso-hybrid \
    --image-name senin \
    --iso-volume 'SeninOS amd64' \
    --iso-publisher 'SeninOS' \
    --iso-application 'SeninOS Installer' \
    --bootloaders 'grub-pc grub-efi' \
    --uefi-secure-boot enable \
    --debian-installer live \
    --debian-installer-gui true \
    --archive-areas 'main contrib non-free non-free-firmware' \
    --firmware-binary true \
    --firmware-chroot true \
    --apt-recommends false \
    --chroot-squashfs-compression-type zstd \
    --checksums sha256 \
    --bootappend-install "$installer_args" \
    --bootappend-live "$live_args quiet splash loglevel=0 systemd.show_status=false vt.global_cursor_default=0 udev.log_level=3" \
    --bootappend-live-failsafe "$live_args nomodeset" \
    --mirror-bootstrap https://deb.debian.org/debian \
    --mirror-chroot-security https://deb.debian.org/debian-security \
    --mirror-binary-security https://deb.debian.org/debian-security

# List the live packages for removal after Debian Installer copies the system.
mv config/package-lists/live.list.chroot config/package-lists/live.list.chroot_live
cp -a --no-preserve=mode,ownership "$iso_dir/config/." config/
# The Senin GTK module styles Debian Installer's graphical frontend.
bash "$iso_dir/installer/stage.sh" config/includes.installer
sh "$iso_dir/installer/location/stage" config/includes.installer
install -Dm755 "$iso_dir/installer/senin-efi" \
    config/includes.installer/usr/lib/post-base-installer.d/90senin-efi
live=config/includes.binary/senin
install -Dm644 "$iso_dir/installer/live/prepare-debian" "$live/prepare"
install -m644 "$iso_dir/installer/live/installer.desktop" "$live/"
root=$work/config/includes.chroot
# The installer copies these directory modes to the target. APT verifies
# the mirror as an unprivileged user before the first boot.
chmod 0755 "$root"
install -d -m 1777 "$root/tmp"
bins=$root/usr/local/bin
"$repo/distro/common/steam/install" "$root" "$binary_dir"
bash "$repo/distro/common/desktop.sh" "$binary_dir" "$root" -s
"$repo/distro/common/screencast/build" "$work/senin-screencast"
"$repo/distro/common/screencast/install" "$root" "$work/senin-screencast"
install -Dm644 "$repo/distro/common/fastfetch.jsonc" "$root/etc/xdg/fastfetch/config.jsonc"
install -Dm644 "$repo/distro/common/senin-refresh.service" "$root/usr/lib/systemd/system/senin-refresh.service"
install -Dm644 "$repo/distro/common/50-senin-refresh.rules" "$root/usr/share/polkit-1/rules.d/50-senin-refresh.rules"
install -m 755 "$repo/distro/vm/senin-session" "$repo/distro/vm/senin-xclient" "$repo/distro/common/senin-dev" "$bins/"
install -Dm 644 "$repo/distro/common/background.png" "$root/usr/local/share/senin/wallpaper.png"
install -d "$root/usr/local/share/senin/wallpapers"
install -m 644 "$repo/distro/common/depth/"{*.jpg,CREDITS.md} "$root/usr/local/share/senin/wallpapers/"
install -Dm 644 "$repo/icons/logo.png" "$root/usr/local/share/pixmaps/senin.png"
install -Dm 644 "$repo/distro/vm/greetd.toml" "$root/etc/greetd/config.toml"
theme=$root/usr/share/plymouth/themes/senin
install -d "$theme"
install -m 644 "$repo/distro/vm/boot/"* "$theme/"
install -m 644 "$repo/icons/logo.png" "$theme/logo.png"
install -d "$root/tmp/senin-display"
install -m 755 "$repo/distro/vm"/senin-display* "$repo/distro/vm/senin-install-display" "$root/tmp/senin-display/"
install -Dm 755 "$repo/distro/vm/senin-configure-x11" "$root/tmp/senin-configure-x11"
install -Dm 755 "$repo/distro/common/senin-system-identity" "$root/tmp/senin-system-identity"
chmod 755 config/hooks/normal/*.hook.chroot

rsvg-convert --page-width=800 --page-height=600 --width=286 --left=76 --top=153 \
    --background-color='#181b20' "$repo/.github/logo.svg" \
    > config/bootloaders/grub-pc/splash.png

lb build
built=$work/senin-amd64.hybrid.iso
test -s "$built"
bash "$repo/tests/iso-payload.sh" "$built"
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
