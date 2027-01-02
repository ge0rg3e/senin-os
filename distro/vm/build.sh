#!/bin/bash
# Run as root inside a disposable Debian 13 builder. Only a new disk file is formatted.
set -euo pipefail
binary=$(realpath "${1:?pass the built Linux senin-compositor}")
out=$(realpath -m "${2:?pass a new output directory}")
test -x "$binary"
binary_dir=$(dirname "$binary")
assets=$(realpath "$(dirname "$0")/../..")
applications=(senin-files senin-terminal senin-editor senin-media senin-settings senin-task-manager senin-calendar senin-calculator senin-software senin-update)
for app in "${applications[@]}"; do test -x "$binary_dir/$app"; done
mkdir "$out"
work=$(mktemp -d /var/tmp/senin-vm.XXXXXXXX)
root=$work/root
mkdir "$root"
cleanup() {
    if [ -f "$root/debootstrap/debootstrap.log" ]; then
        cp "$root/debootstrap/debootstrap.log" "$out/bootstrap.log"
    fi
    if mountpoint -q "$root"; then umount -R "$root" || return 1; fi
    rm -rf -- "$work"
}
trap cleanup EXIT
disk=$work/root.raw
truncate -s 8G "$disk"
mkfs.ext4 -q -L senin-root "$disk"
mount -o loop "$disk" "$root"
packages=linux-image-amd64,initramfs-tools,systemd-sysv,libpam-systemd,polkitd,keyd,sudo,adduser,passwd,udisks2,bluez,cups,cups-client,libglib2.0-bin,desktop-file-utils,xss-lock,xsecurelock,dbus-user-session,espeak-ng,xserver-xorg-core,xserver-xorg-input-libinput,xdotool,xinit,xauth,x11-xkb-utils,libxkbcommon-x11-0,qt6-svg-plugins,xkb-data,xdg-user-dirs,fontconfig,fonts-dejavu-core,fonts-noto-color-emoji,iproute2,systemd-resolved,ca-certificates,ffmpeg,gstreamer1.0-libav,alsa-utils,pipewire-audio,pipewire-bin,wireplumber,zenity,libegl1,libegl-mesa0,libgles2,libgl1-mesa-dri,libglib2.0-0t64,greetd,plymouth,plymouth-themes
packages+=,libseat1,libinput10,libgbm1,libxkbcommon0
# Debian keeps the PipeWire source in a separate recommended OBS package.
packages+=,obs-plugins
packages+=,fonts-noto-cjk,fonts-noto-core,fonts-powerline
packages+=,curl,openssl,e2fsprogs,pciutils,nvidia-detect,libnvidia-encode1,fastfetch
packages+=,gnome-keyring,libpam-gnome-keyring,libsecret-1-0
debootstrap --variant=minbase --components=main,contrib,non-free,non-free-firmware --include=ca-certificates trixie "$root" https://deb.debian.org/debian
mount -t proc proc "$root/proc"
mount -t sysfs -o ro sysfs "$root/sys"
printf '#!/bin/sh\nexit 101\n' > "$root/usr/sbin/policy-rc.d"
chmod 755 "$root/usr/sbin/policy-rc.d"
"$assets/distro/common/steam/install" "$root" "$binary_dir"
chroot "$root" /tmp/senin-steam-dependencies
rm "$root/tmp/senin-steam-dependencies"
chroot "$root" env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends ${packages//,/ } dbus
bash "$(dirname "$0")/senin-install-browser" "$root"
rm "$root/usr/sbin/policy-rc.d"
chroot "$root" apt-get clean
chroot "$root" useradd -m -c Senin -s /bin/bash -G audio,sudo senin
chroot "$root" runuser -u senin -- env HOME=/home/senin LANG=C.UTF-8 xdg-user-dirs-update
SENIN_COMPOSITOR="$binary" bash "$assets/distro/common/desktop.sh" "$binary_dir" "$root"
"$assets/distro/common/screencast/build" "$work/senin-screencast"
"$assets/distro/common/screencast/install" "$root" "$work/senin-screencast"
install -Dm644 "$assets/distro/common/fastfetch.jsonc" "$root/etc/xdg/fastfetch/config.jsonc"
install -Dm644 "$assets/distro/common/senin-refresh.service" "$root/usr/lib/systemd/system/senin-refresh.service"
install -Dm644 "$assets/distro/common/50-senin-refresh.rules" "$root/usr/share/polkit-1/rules.d/50-senin-refresh.rules"
install -Dm 644 "$assets/distro/common/background.png" "$root/usr/local/share/senin/wallpaper.png"
install -d "$root/usr/local/share/senin/wallpapers"
install -m 644 "$assets/distro/common/depth/"{*.jpg,CREDITS.md} "$root/usr/local/share/senin/wallpapers/"
install -Dm 644 "$assets/icons/logo.png" "$root/usr/local/share/pixmaps/senin.png"
bash "$(dirname "$0")/senin-install-login" "$root"
sh "$assets/distro/common/senin-system-identity" "$root"
umount "$root/sys" "$root/proc"
printf 'senin-preview\n' > "$root/etc/hostname"
printf '127.0.1.1\tsenin-preview\n' >> "$root/etc/hosts"
# Make the Bluetooth D-Bus service activatable even without a USB adapter.
install -d "$root/etc/modules-load.d"
printf 'bluetooth\n' > "$root/etc/modules-load.d/senin-bluetooth.conf"
install -Dm755 "$(dirname "$0")/senin-preview-cache" "$root/usr/local/libexec/senin-preview-cache"
printf 'LABEL=senin-root / ext4 defaults 0 1\n' > "$root/etc/fstab"
mkdir -p "$root/etc/systemd/network"
printf '[Match]\nName=en* eth*\n[Network]\nDHCP=yes\n' > "$root/etc/systemd/network/20-wired.network"
systemctl --root="$root" enable systemd-networkd systemd-resolved
ln -sf /run/systemd/resolve/stub-resolv.conf "$root/etc/resolv.conf"
truncate -s 0 "$root/etc/machine-id"
kernels=("$root"/boot/vmlinuz-*)
test "${#kernels[@]}" = 1
version=${kernels[0]##*/vmlinuz-}
cp "${kernels[0]}" "$out/vmlinuz"
cp "$root/boot/initrd.img-$version" "$out/initrd.img"
sync -f "$root"
fstrim "$root"
umount "$root"
udevadm settle
mount -o loop,ro "$disk" "$root"
cmp "$(dirname "$0")/senin-xclient" "$root/usr/local/bin/senin-xclient"
bash "$assets/tests/openbox-config.sh" < "$root/etc/xdg/senin/openbox.xml"
test -x "$root/usr/bin/fastfetch"
test -s "$root/usr/lib/x86_64-linux-gnu/obs-plugins/linux-pipewire.so"
test -x "$root/usr/local/libexec/senin-screencast"
test -x "$root/usr/bin/zenity"
grep -qF 'org.freedesktop.impl.portal.ScreenCast;' "$root/usr/share/xdg-desktop-portal/portals/senin.portal"
grep -qxF 'org.freedesktop.impl.portal.ScreenCast=senin' "$root/usr/share/xdg-desktop-portal/senin-portals.conf"
test -x "$root/usr/bin/file"
test -d "$root/usr/share/desktop-directories"
test -d "$root/usr/share/applications"
test -d "$root/usr/share/icons/hicolor"
test -x "$root/usr/bin/xdg-desktop-menu"
grep -qxF 'inode/directory=senin-files.desktop;' "$root/etc/xdg/mimeapps.list"
test -f "$root/usr/share/applications/senin-files.desktop"
grep -qxF 'Exec=senin-compositor --open-folder %f' "$root/usr/share/applications/senin-files.desktop"
grep -qxF 'MimeType=inode/directory;' "$root/usr/share/applications/senin-files.desktop"
cmp "$assets/distro/common/fastfetch.jsonc" "$root/etc/xdg/fastfetch/config.jsonc"
test -s "$root/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf"
test -s "$root/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf"
test -s "$root/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"
test -s "$root/usr/share/fonts/opentype/PowerlineSymbols.otf"
cmp "$assets/distro/common/background.png" "$root/usr/local/share/senin/wallpaper.png"
cmp "$assets/icons/logo.png" "$root/usr/local/share/pixmaps/senin.png"
cmp "$binary" "$root/usr/local/bin/senin-compositor"
for app in "${applications[@]}"; do cmp "$binary_dir/$app" "$root/usr/local/bin/$app"; done
umount "$root"
e2fsck -fn "$disk"
qemu-img convert -c -O qcow2 "$disk" "$out/senin.qcow2"
touch "$out/senin-boot-v1"
(cd "$out" && sha256sum vmlinuz initrd.img senin.qcow2 senin-boot-v1 > SHA256SUMS)
