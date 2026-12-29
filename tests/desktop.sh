#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
for command_name in openbox Xvfb xdotool xprop xmessage xwininfo xwd ffmpeg xdg-desktop-menu xdg-icon-resource; do
    command -v "$command_name" >/dev/null 2>&1 || {
        printf 'missing headless X11 dependency: %s\nInstall with: sudo apt-get install openbox xvfb xdotool x11-utils x11-apps ffmpeg xdg-utils\n' "$command_name" >&2
        exit 2
    }
done
bash tests/application-menu.sh
cargo +stable build --locked -p senin-compositor -p senin-settings -p senin-files
# Exercise the same shortcut and click-to-focus bindings as the installed desktop.
install -Dm644 /etc/xdg/openbox/rc.xml target/desktop-root/etc/xdg/openbox/rc.xml
bash distro/vm/senin-configure-x11 target/desktop-root
bash tests/openbox-config.sh < target/desktop-root/etc/xdg/senin/openbox.xml
export PATH="$PWD/target/debug:$PATH"
export XDG_DATA_DIRS="$PWD/target/desktop-root/usr/share:${XDG_DATA_DIRS:-/usr/local/share:/usr/share}"
exec xvfb-run -a -s '-screen 0 1600x1000x24 -nolisten tcp' sh -ec '
    openbox --config-file "$PWD/target/desktop-root/etc/xdg/senin/openbox.xml" &
    until xprop -root _NET_SUPPORTING_WM_CHECK | grep -q "window id"; do sleep 0.1; done
    dbus-run-session -- python3 tests/history.py
    dbus-run-session -- env SENIN_TEST_NOTIFICATIONS=1 python3 tests/desktop.py
    if python3 -c "import dbus, dbus.mainloop.glib" 2>/dev/null; then
        dbus-run-session -- python3 tests/tray.py
    fi
'
