#!/bin/bash
# Test postinst-style menu registration against a clean image, without root.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export HOME=$work/home XDG_DATA_DIRS=$work/root/usr/share XDG_CONFIG_DIRS=$work/root/etc/xdg
export XDG_DATA_HOME=$HOME/.local/share XDG_CONFIG_HOME=$HOME/.config XDG_CACHE_HOME=$HOME/.cache
mkdir -p "$HOME" "$work/bin"
for app in senin-{compositor,files,terminal,editor,media,settings,task-manager,calendar,calculator,software,update}; do
    ln -s /bin/true "$work/bin/$app"
done
bash distro/common/desktop.sh "$work/bin" "$work/root"
export PATH="$work/root/usr/local/bin:$PATH"
install -Dm644 distro/iso/config/includes.chroot/etc/xdg/mimeapps.list "$XDG_CONFIG_DIRS/mimeapps.list"
desktop-file-validate "$XDG_DATA_DIRS/applications/senin-files.desktop"
desktop-file-validate "$XDG_DATA_DIRS/applications/senin-installer.desktop"
LC_ALL=C gio mime application/vnd.debian.binary-package | grep '^Default application for .*: senin-installer[.]desktop$'
LC_ALL=C gio mime inode/directory | grep '^Default application for .*: senin-files[.]desktop$'
cat > "$work/player.desktop" <<'ENTRY'
[Desktop Entry]
Type=Application
Name=Example Player
Exec=/bin/true %U
Icon=player-client
StartupWMClass=player
Categories=AudioVideo;Player;
ENTRY
xdg-icon-resource install --mode system --noupdate --size 64 icons/logo.png player-client
cmp icons/logo.png "$XDG_DATA_DIRS/icons/hicolor/64x64/apps/player-client.png"
xdg-desktop-menu install --mode system --noupdate --novendor "$work/player.desktop"
cmp "$work/player.desktop" "$XDG_DATA_DIRS/applications/player.desktop"
xdg-desktop-menu uninstall --mode system --noupdate --novendor "$work/player.desktop"
test ! -e "$XDG_DATA_DIRS/applications/player.desktop"
echo "PASS: system menu registration and removal in a fresh desktop image"
