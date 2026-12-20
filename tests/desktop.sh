#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
for command_name in openbox Xvfb xdotool xprop xmessage xwininfo ffmpeg; do
    command -v "$command_name" >/dev/null 2>&1 || {
        printf 'missing headless X11 dependency: %s\nInstall with: sudo apt-get install openbox xvfb xdotool x11-utils ffmpeg\n' "$command_name" >&2
        exit 2
    }
done
cargo +stable build --locked -p senin-compositor -p senin-settings
# Match the installed Openbox bindings, leaving Alt+Tab for the native desktop.
sed -e '/<keybind key="Print">/,/<\/keybind>/d' -e 's/key="A-Tab"/key="W-Tab"/;s/key="A-S-Tab"/key="W-S-Tab"/;s/key="A-Escape"/key="W-Escape"/' \
    /etc/xdg/openbox/rc.xml > target/desktop-rc.xml
exec xvfb-run -a -s '-screen 0 1600x1000x24 -nolisten tcp' sh -ec '
    openbox --config-file "$PWD/target/desktop-rc.xml" &
    until xprop -root _NET_SUPPORTING_WM_CHECK | grep -q "window id"; do sleep 0.1; done
    dbus-run-session -- python3 tests/history.py
    dbus-run-session -- env SENIN_TEST_NOTIFICATIONS=1 python3 tests/desktop.py
    if python3 -c "import dbus, dbus.mainloop.glib" 2>/dev/null; then
        dbus-run-session -- python3 tests/tray.py
    fi
'
