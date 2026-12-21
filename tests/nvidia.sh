#!/bin/bash
# Exercise the packaged APT check without loading a driver or changing /boot.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
base=distro/iso/config/includes.chroot
packages=distro/iso/config/package-lists/senin.list.chroot
grep -Fxq linux-headers-amd64 "$packages"
grep -Fxq build-essential "$packages"
grep -Fxq nvidia-detect "$packages"
grep -Fxq pciutils "$packages"
grep -Fq -- "--archive-areas 'main contrib non-free non-free-firmware'" distro/iso/build.sh
for area in contrib non-free non-free-firmware; do
    grep -Fxq "d-i apt-setup/$area boolean true" distro/iso/config/includes.installer/preseed.cfg
done
grep -Fq 'senin-check-nvidia --apt' "$base/etc/apt/apt.conf.d/90senin-nvidia"
grep -Fxq 'Storage=persistent' "$base/etc/systemd/journald.conf.d/60-senin.conf"
sed -e "s|^export PATH=|export PATH=$work:|" -e "s|/lib/modules/|$work/modules/|" \
    "$base/usr/local/sbin/senin-check-nvidia" > "$work/check"
cat > "$work/dpkg-query" <<'STUB'
#!/bin/sh
case "$scenario" in
    absent) exit 1 ;;
    partial) echo 'half-configured 550.1-2'; exit 0 ;;
esac
echo 'installed 550.1-2'
STUB
cat > "$work/readlink" <<'STUB'
#!/bin/sh
[ "$scenario" != no_kernel ] || exit 1
echo /boot/vmlinuz-next
STUB
cat > "$work/dkms" <<'STUB'
#!/bin/sh
[ "$*" = 'status -m nvidia-current -v 550.1 -k next' ] || exit 1
case "$scenario" in
    skipped) exit 0 ;;
    built) echo 'nvidia-current/550.1, next, x86_64: built' ;;
    *) echo 'nvidia-current/550.1, next, x86_64: installed' ;;
esac
STUB
cat > "$work/modinfo" <<'STUB'
#!/bin/sh
[ "$2" = next ] || exit 1
case "$scenario:$4:$5" in
    missing:vermagic:nvidia-current-drm) exit 1 ;;
    stale:vermagic:nvidia-current-modeset) echo 'old SMP' ;;
    mismatch:version:nvidia-current-uvm) echo '535.1' ;;
    *:vermagic:*) echo 'next SMP' ;;
    *:version:*) echo '550.1' ;;
    *) exit 1 ;;
esac
STUB
chmod +x "$work"/{dpkg-query,readlink,dkms,modinfo}
export scenario
expect_warning() {
    if sh "$work/check" --apt > "$work/out" 2>&1; then
        echo "Expected failure for $scenario" >&2
        exit 1
    fi
    grep -Fq 'Do not reboot' "$work/out"
}
scenario=absent
sh "$work/check" --apt
scenario=headers
expect_warning
mkdir -p "$work/modules/next/build"
touch "$work/modules/next/build/Makefile"
for scenario in partial no_kernel skipped built missing stale mismatch; do
    expect_warning
done
scenario=ok
sh "$work/check" --apt > "$work/out" 2>&1
test ! -s "$work/out"
sh "$work/check" | grep -Fx 'NVIDIA 550.1 modules match next.'

# Generate the entries with a synthetic Debian GRUB menu and no root access.
cat > "$work/linux" <<'STUB'
#!/bin/sh
echo "menuentry 'Debian' {
    linux /boot/vmlinuz-next root=UUID=fixture ro $GRUB_CMDLINE_LINUX_DEFAULT
    initrd /boot/initrd.img-next
}"
STUB
chmod +x "$work/linux"
sed "s|/etc/grub.d/10_linux|$work/linux|" "$base/etc/grub.d/11_senin" > "$work/grub"
GRUB_CMDLINE_LINUX_DEFAULT='quiet splash' sh "$work/grub" > "$work/menu"
grep -Fq 'senin-gpu-recovery' "$work/menu"
grep -Fq 'systemd.unit=multi-user.target plymouth.enable=0 nomodeset module_blacklist=nouveau,nvidia,nvidia_modeset,nvidia_drm,nvidia_uvm,nvidia_peermem' "$work/menu"
test "$(grep -c module_blacklist "$work/menu")" = 1
test "$(grep -c 'root=UUID=fixture ro' "$work/menu")" = 4
if command -v grub-script-check >/dev/null; then grub-script-check "$work/menu"; fi
