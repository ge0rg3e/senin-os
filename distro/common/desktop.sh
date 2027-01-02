#!/bin/bash
set -euo pipefail
umask 022
source_dir=$1
root=$2
version=${SENIN_VERSION:-0.0.0}
[[ $version =~ ^(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})\.(0|[1-9][0-9]{0,8})$ ]] || {
    echo "Expected a numeric desktop version X.Y.Z" >&2
    exit 1
}
base=$root/usr/local/lib/senin
for notice in README.md CREDITS.md LICENSE; do
    install -Dm644 "$(dirname "$0")/../../icons/conflux/$notice" "$root/usr/share/doc/senin-conflux/$notice"
done
# xdg-desktop-menu checks both directories even for a standalone launcher.
install -d "$root/usr/share/desktop-directories" "$root/usr/share/applications" "$root/usr/share/icons/hicolor"
cat > "$root/usr/share/applications/senin-installer.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Package Installer
NoDisplay=true
Icon=system-software-install
Exec=senin-compositor --open-deb %f
MimeType=application/vnd.debian.binary-package;
EOF
# Files already has a built-in launcher in the shell.
cat > "$root/usr/share/applications/senin-files.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Senin Files
NoDisplay=true
Exec=senin-compositor --open-folder %f
MimeType=inode/directory;
EOF
install -d "$base/$version" "$root/usr/local/bin"
install -d "$base/$version/sounds" "$root/usr/local/share/senin/sounds"
install -m 644 "$(dirname "$0")"/sounds/*.wav "$base/$version/sounds/"
install -m 644 "$(dirname "$0")"/sounds/*.wav "$root/usr/local/share/senin/sounds/"
install -Dm644 "$(dirname "$0")/audio/senin-blackshark.conf" \
    "$root/usr/share/alsa-card-profile/mixer/profile-sets/senin-blackshark.conf"
install -Dm644 "$(dirname "$0")/audio/60-senin-blackshark.conf" \
    "$root/etc/wireplumber/wireplumber.conf.d/60-senin-blackshark.conf"
install -Dm755 "$(dirname "$0")/audio/senin-blackshark-route" \
    "$root/usr/local/libexec/senin-blackshark-route"
install -Dm644 "$(dirname "$0")/audio/60-senin-blackshark-route.conf" \
    "$root/etc/systemd/user/wireplumber.service.d/60-senin-blackshark-route.conf"
for app in senin-{compositor,files,terminal,editor,media,settings,task-manager,calendar,calculator,software,update}; do
    source_file=$source_dir/$app
    if [[ $app == senin-compositor ]]; then
        source_file=${SENIN_COMPOSITOR:-$source_file}
    fi
    install -m 755 "${@:3}" "$source_file" "$base/$version/$app"
    ln -s "../lib/senin/current/$app" "$root/usr/local/bin/$app"
done
ln -s "$version" "$base/current"
if [[ -n ${SENIN_UPDATE_PUBLIC_KEY:-} ]]; then
    printf '%s\n' "$SENIN_UPDATE_PUBLIC_KEY" > "$base/public.pem"
elif [[ -f $(dirname "$0")/senin-update-public.pem ]]; then
    install -m644 "$(dirname "$0")/senin-update-public.pem" "$base/public.pem"
fi
if [[ -f "$base/public.pem" ]]; then
    openssl pkey -pubin -in "$base/public.pem" -noout
fi
