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
    BEGIN {
        libdir = "squashfs-root/usr/lib/x86_64-linux-gnu/"
        xkb_path = libdir "libxkbcommon-x11.so.0"
    }
    $NF == "squashfs-root"     { root = ($1 == "drwxr-xr-x" && $2 == "0/0") }
    $NF == "squashfs-root/tmp" { tmp  = ($1 == "drwxrwxrwt" && $2 == "0/0") }
    $NF == "squashfs-root/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf" { emoji = ($3+0 > 0) }
    $NF == "squashfs-root/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf" { symbols = ($3+0 > 0) }
    $NF == "squashfs-root/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc" { cjk = ($3+0 > 0) }
    $NF == "squashfs-root/usr/share/fonts/opentype/PowerlineSymbols.otf" { powerline = ($3+0 > 0) }
    $NF == "squashfs-root/usr/share/nvidia/nvidia.ids" { gpu_ids = ($3+0 > 0) }
    $NF == "squashfs-root/usr/bin/lspci" { lspci = ($3+0 > 0) }
    $NF == "squashfs-root/usr/share/desktop-directories" { directories = ($1 == "drwxr-xr-x" && $2 == "0/0") }
    $NF == "squashfs-root/usr/share/applications" { applications = ($1 == "drwxr-xr-x" && $2 == "0/0") }
    $NF == "squashfs-root/usr/share/icons/hicolor" { icons = ($1 == "drwxr-xr-x" && $2 == "0/0") }
    $NF == "squashfs-root/usr/local/libexec/senin-blackshark-route" { audio_hook = ($1 == "-rwxr-xr-x" && $2 == "0/0") }
    $NF == "squashfs-root/usr/local/libexec/senin-screencast" { cast = ($1 == "-rwxr-xr-x" && $2 == "0/0") }
    $NF == libdir "obs-plugins/linux-pipewire.so" { obs_pipewire = ($1 ~ /^-/ && $3+0 > 0) }
    $NF == "squashfs-root/usr/bin/zenity" { dialog = ($1 ~ /^-..x/) }
    $NF == "squashfs-root/usr/bin/xdg-desktop-menu" { menu = ($1 ~ /^-..x/) }
    $NF == "squashfs-root/usr/bin/fastfetch" { fastfetch = ($1 ~ /^-..x/ && $3+0 > 0) }
    $NF == "squashfs-root/usr/bin/file" { file_tool = ($1 ~ /^-..x/ && $3+0 > 0) }
    $NF == "squashfs-root/usr/share/applications/senin-files.desktop" { files_desktop = ($3+0 > 0) }
    $NF == "squashfs-root/usr/bin/gnome-keyring-daemon" { keyring = ($3+0 > 0) }
    $NF == libdir "security/pam_gnome_keyring.so" { keyring_pam = ($3+0 > 0) }
    index($NF, libdir "libsecret-1.so.0.") == 1 && $1 ~ /^-/ && $3+0 > 0 { libsecret = 1 }
    index($NF, xkb_path ".") == 1 && $1 ~ /^-/ && $3+0 > 0 { libs[$NF] = 1 }
    NF >= 3 && $(NF-2) == xkb_path && $(NF-1) == "->" { xkb_target = $NF }
    END {
        keyboard = libs[libdir xkb_target]
        secrets = keyring && keyring_pam && libsecret
        registration = directories && applications && icons && menu
        if (!registration) print "Missing system menu directories or xdg-desktop-menu" > "/dev/stderr"
        if (!secrets) print "Missing keyring daemon, PAM module or libsecret" > "/dev/stderr"
        if (!keyboard) print "Missing or broken libxkbcommon-x11.so.0" > "/dev/stderr"
        if (!fastfetch) print "Missing Fastfetch executable" > "/dev/stderr"
        if (!file_tool) print "Missing file utility for directory MIME detection" > "/dev/stderr"
        if (!files_desktop) print "Missing Senin Files folder handler desktop entry" > "/dev/stderr"
        if (!gpu_ids || !lspci) print "Missing GPU detection data or pciutils" > "/dev/stderr"
        if (!emoji) print "Missing Noto Color Emoji font" > "/dev/stderr"
        if (!symbols || !cjk || !powerline) print "Missing symbol, CJK or Powerline fonts" > "/dev/stderr"
        if (!root) print "Expected root-owned / mode 0755" > "/dev/stderr"
        if (!tmp) print "Expected root-owned /tmp mode 1777" > "/dev/stderr"
        if (!audio_hook) print "Missing or non-executable BlackShark route helper" > "/dev/stderr"
        if (!cast || !dialog) print "Missing screen sharing producer or consent dialog" > "/dev/stderr"
        if (!obs_pipewire) print "Missing OBS PipeWire capture plugin" > "/dev/stderr"
        exit !(cast && dialog && obs_pipewire && audio_hook && root && tmp && registration && fastfetch && file_tool && files_desktop && emoji && symbols && cjk && powerline && gpu_ids && lspci && keyboard && secrets)
    }'
"${image[@]}" -cat "$iso" usr/share/xdg-desktop-portal/portals/senin.portal | grep -F "org.freedesktop.impl.portal.ScreenCast;"
"${image[@]}" -cat "$iso" usr/share/xdg-desktop-portal/senin-portals.conf | grep -Fx "org.freedesktop.impl.portal.ScreenCast=senin"
repo=$(dirname "$0")/..
for file in usr/share/alsa-card-profile/mixer/profile-sets/senin-blackshark.conf \
            etc/wireplumber/wireplumber.conf.d/60-senin-blackshark.conf \
            usr/local/libexec/senin-blackshark-route \
            etc/systemd/user/wireplumber.service.d/60-senin-blackshark-route.conf; do
    "${image[@]}" -cat "$iso" "$file" | cmp "$repo/distro/common/audio/${file##*/}" -
done
"${image[@]}" -cat "$iso" etc/xdg/fastfetch/config.jsonc | cmp "$repo/distro/common/fastfetch.jsonc" -
"${image[@]}" -cat "$iso" etc/xdg/mimeapps.list | cmp "$repo/distro/iso/config/includes.chroot/etc/xdg/mimeapps.list" -
entry=$("${image[@]}" -cat "$iso" usr/share/applications/senin-files.desktop)
grep -qxF 'Exec=senin-compositor --open-folder %f' <<<"$entry"
grep -qxF 'MimeType=inode/directory;' <<<"$entry"
"${image[@]}" -cat "$iso" usr/local/bin/senin-xclient | cmp "$repo/distro/vm/senin-xclient" -
"${image[@]}" -cat "$iso" etc/xdg/senin/openbox.xml | bash "$repo/tests/openbox-config.sh"
for unit in senin-display.service senin-display-failed.service; do
    "${image[@]}" -cat "$iso" "etc/systemd/system/$unit" | cmp "$repo/distro/vm/$unit" -
done
for file in etc/grub.d/11_senin etc/apt/apt.conf.d/90senin-nvidia \
            etc/systemd/journald.conf.d/60-senin.conf usr/local/sbin/senin-check-nvidia; do
    "${image[@]}" -cat "$iso" "$file" | cmp "$repo/distro/iso/config/includes.chroot/$file" -
done
# A driver can disable Nouveau even if DKMS skipped the build. Check the
# actual headers for each shipped kernel, including security updates.
kernels=$("${image[@]}" -ls "$iso" boot | sed -n 's|^squashfs-root/boot/vmlinuz-||p')
test -n "$kernels"
for kernel in $kernels; do
    "${image[@]}" -cat "$iso" "usr/src/linux-headers-$kernel/include/config/kernel.release" |
        grep -Fx "$kernel"
done
echo "Senin directory modes, emoji and symbol fonts, X11 keyboard library, login keyring, display recovery, driver checks and kernel headers verified."
