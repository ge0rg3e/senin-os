#!/bin/bash
# Run as root inside a disposable Debian 13 builder. Only a new disk file is formatted.
set -euo pipefail
binary=$(realpath "${1:?pass the built Linux senin-compositor}")
out=$(realpath -m "${2:?pass a new output directory}")
test -x "$binary"
binary_dir=$(dirname "$binary")
assets=$(realpath "$(dirname "$0")/../..")
applications=(senin-files senin-terminal senin-editor senin-media)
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
truncate -s 6G "$disk"
mkfs.ext4 -q -L senin-root "$disk"
mount -o loop "$disk" "$root"
packages=linux-image-amd64,initramfs-tools,systemd-sysv,libpam-systemd,dbus-user-session,xserver-xorg-core,xserver-xorg-input-libinput,xdotool,xinit,xauth,x11-xkb-utils,xkb-data,xdg-user-dirs,fonts-dejavu-core,iproute2,systemd-resolved,ca-certificates,ffmpeg,alsa-utils,libegl1,libegl-mesa0,libgles2,libgl1-mesa-dri,libglib2.0-0t64
debootstrap --variant=minbase --include=ca-certificates trixie "$root" https://deb.debian.org/debian
mount -t proc proc "$root/proc"
mount -t sysfs -o ro sysfs "$root/sys"
printf '#!/bin/sh\nexit 101\n' > "$root/usr/sbin/policy-rc.d"
chmod 755 "$root/usr/sbin/policy-rc.d"
chroot "$root" apt-get update
chroot "$root" env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends ${packages//,/ } dbus
bash "$(dirname "$0")/senin-install-browser" "$root"
rm "$root/usr/sbin/policy-rc.d"
chroot "$root" apt-get clean
umount "$root/sys" "$root/proc"
chroot "$root" useradd -m -s /bin/bash -G audio senin
chroot "$root" runuser -u senin -- env HOME=/home/senin LANG=C.UTF-8 xdg-user-dirs-update
install -m 755 "$binary" "$root/usr/local/bin/senin-compositor"
for app in "${applications[@]}"; do install -m 755 "$binary_dir/$app" "$root/usr/local/bin/$app"; done
install -m 755 "$(dirname "$0")/senin-session" "$root/usr/local/bin/senin-session"
install -m 755 "$(dirname "$0")/senin-xclient" "$root/usr/local/bin/senin-xclient"
install -Dm 644 "$assets/wallpaper.jpg" "$root/usr/local/share/senin/wallpaper.jpg"
install -Dm 644 "$assets/icons/logo.png" "$root/usr/local/share/pixmaps/senin.png"
mkdir -p "$root/etc/systemd/system/getty@tty1.service.d"
cat > "$root/etc/systemd/system/getty@tty1.service.d/preview.conf" <<'EOF'
[Service]
ExecStart=
ExecStart=-/sbin/agetty --autologin senin --noclear %I linux
EOF
cat > "$root/home/senin/.bash_profile" <<'EOF'
if [ "$(tty)" = /dev/tty1 ]; then
    senin-session
    printf '\nSenin session ended. Run senin-session to reopen it.\n'
fi
EOF
printf 'senin-preview\n' > "$root/etc/hostname"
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
cmp "$assets/wallpaper.jpg" "$root/usr/local/share/senin/wallpaper.jpg"
cmp "$assets/icons/logo.png" "$root/usr/local/share/pixmaps/senin.png"
cmp "$binary" "$root/usr/local/bin/senin-compositor"
for app in "${applications[@]}"; do cmp "$binary_dir/$app" "$root/usr/local/bin/$app"; done
umount "$root"
e2fsck -fn "$disk"
qemu-img convert -c -O qcow2 "$disk" "$out/senin.qcow2"
(cd "$out" && sha256sum vmlinuz initrd.img senin.qcow2 > SHA256SUMS)
