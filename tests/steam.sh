#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
root=$work/root
mkdir -p "$root/usr/"{bin,games,share/applications} "$work/release" "$work/runtime"
touch "$work/release/"xwayland-satellite{,.LICENSE}
distro/common/steam/install "$root" "$work/release"
bridge=$root/usr/local/lib/senin-steam
test -x "$root/tmp/senin-steam-dependencies"
test -x "$bridge/xwayland-satellite"
# Redirect system paths into the fixture.
sed -i "s|^client=/usr|client=$root/usr|;s|then client=/usr|then client=$root/usr|" "$root/usr/local/bin/steam"
sed -i "s|^source=/usr|source=$root/usr|;s|^target=/usr|target=$root/usr|" "$bridge/desktop"
export XDG_RUNTIME_DIR=$work/runtime WAYLAND_DISPLAY=test SENIN_STEAM_CEF_GPU=1
export PATH="$root/usr/local/bin:$root/usr/bin:$PATH"
cat > "$root/usr/bin/xdpyinfo" <<'PROBE'
#!/bin/bash
[[ $DISPLAY =~ ^:[0-9]+$ && -s $XAUTHORITY ]]
PROBE
cat > "$bridge/xwayland-satellite" <<'SERVER'
#!/bin/bash
exec sleep 30
SERVER
chmod +x "$root/usr/bin/xdpyinfo"
entry=$root/usr/share/applications/steam.desktop
local_entry=$root/usr/local/share/applications/steam.desktop
for dir in bin games; do
    client=$root/usr/$dir/steam
    cat > "$client" <<'CLIENT'
#!/bin/bash
set -eu
[[ $# == 2 && $1 == steam://open/games && $2 == 'two words' ]]
if [[ $DISPLAY != :17 ]]; then
    [[ -s $XAUTHORITY && $DISPLAY =~ ^:[0-9]+$ ]]
fi
CLIENT
    chmod +x "$client"
    cat > "$entry" <<DESKTOP
[Desktop Entry]
Name=Steam
Exec=/usr/$dir/steam %U
[Desktop Action Library]
Exec=/usr/$dir/steam steam://open/games
DESKTOP
    "$bridge/desktop"
    grep -Fxq 'Exec=/usr/local/bin/steam %U' "$local_entry"
    grep -Fxq 'Exec=/usr/local/bin/steam steam://open/games' "$local_entry"
    DISPLAY=:17 steam steam://open/games 'two words'
    DISPLAY= steam steam://open/games 'two words'
    test -z "$(ls -A "$XDG_RUNTIME_DIR")"
    rm "$client" "$entry"
    "$bridge/desktop"
    test ! -f "$local_entry"
done
