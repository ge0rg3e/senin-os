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
export XDG_RUNTIME_DIR=$work/runtime WAYLAND_DISPLAY=test SENIN_STEAM_CEF_GPU=1 SENIN_ETS2_SYSMOUSE=1
export PATH="$root/usr/local/bin:$root/usr/bin:$PATH"
cat > "$root/usr/bin/xauth" <<'AUTH'
#!/bin/bash
set -eu
read -r action display protocol cookie
[[ $action == add && $display == "$DISPLAY" && $protocol == . && -n $cookie ]]
printf '%s\n' "$cookie" > "$XAUTHORITY"
AUTH
chmod +x "$root/usr/bin/xauth"
cat > "$root/usr/bin/xprop" <<'MANAGER'
#!/bin/bash
[[ $* == "-root _NET_SUPPORTING_WM_CHECK" && -e $XAUTHORITY.ready ]] || exit 1
echo '_NET_SUPPORTING_WM_CHECK(WINDOW): window id # 0x200005'
MANAGER
chmod +x "$root/usr/bin/xprop"
cat > "$root/usr/bin/xdpyinfo" <<'PROBE'
#!/bin/bash
[[ $DISPLAY =~ ^:[0-9]+$ && -s $XAUTHORITY ]]
PROBE
cat > "$root/usr/bin/xrdb" <<'RESOURCE'
#!/bin/bash
set -eu
[[ $* == "-nocpp -merge" ]]
cat > "$XAUTHORITY.resources"
RESOURCE
chmod +x "$root/usr/bin/xrdb"
cat > "$bridge/xwayland-satellite" <<'SERVER'
#!/bin/bash
if [[ ! -e $XAUTHORITY.first ]]; then
    touch "$XAUTHORITY.first"
    exit 1
fi
touch "$XAUTHORITY.ready"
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
printf '%s\0' "$@" >> "$STEAM_ARGUMENTS"
if [[ $DISPLAY != :17 ]]; then
    [[ -e $XAUTHORITY.ready && -s $XAUTHORITY && $DISPLAY =~ ^:[0-9]+$ ]]
    [[ $XCURSOR_THEME == "$EXPECTED_THEME" && $XCURSOR_SIZE == "$EXPECTED_SIZE" ]]
    grep -Fxq "Xcursor.theme: $EXPECTED_THEME" "$XAUTHORITY.resources"
    grep -Fxq "Xcursor.size: $EXPECTED_SIZE" "$XAUTHORITY.resources"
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
    export STEAM_ARGUMENTS=$work/args
    : > "$STEAM_ARGUMENTS"
    DISPLAY=:17 steam steam://open/games 'two words'
    DISPLAY=:17 steam steam://rungameid/227300
    DISPLAY=:17 steam -applaunch 227300 'two words'
    DISPLAY=:17 steam -applaunch 227300 -sysmouse -nointro
    DISPLAY=:17 steam steam://rungameid/730
    DISPLAY=:17 steam steam://run/227300//-nointro
    DISPLAY=:17 SENIN_ETS2_SYSMOUSE=0 steam steam://rungameid/227300
    DISPLAY= XCURSOR_THEME= XCURSOR_SIZE= EXPECTED_THEME=default EXPECTED_SIZE=24 steam steam://open/games 'two words'
    DISPLAY= XCURSOR_THEME=Adwaita XCURSOR_SIZE=32 EXPECTED_THEME=Adwaita EXPECTED_SIZE=32 steam steam://run/227300
    printf '%s\0' steam://open/games 'two words' \
        -applaunch 227300 -sysmouse \
        -applaunch 227300 'two words' -sysmouse \
        -applaunch 227300 -sysmouse -nointro \
        steam://rungameid/730 steam://run/227300//-nointro steam://rungameid/227300 \
        steam://open/games 'two words' -applaunch 227300 -sysmouse | cmp - "$STEAM_ARGUMENTS"
    test -z "$(ls -A "$XDG_RUNTIME_DIR")"
    rm "$client" "$entry"
    "$bridge/desktop"
    test ! -f "$local_entry"
done
