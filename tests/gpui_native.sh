#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked -p senin-compositor
export SENIN_RENDERER=egl
exec timeout 90 xvfb-run -a -s '-screen 0 1600x1000x24 -nolisten tcp' dbus-run-session -- sh -ec '
    openbox &
    wm=$!
    trap '\''kill "$wm" 2>/dev/null || true'\'' EXIT
    until xprop -root _NET_SUPPORTING_WM_CHECK | grep -q "window id"; do sleep 0.1; done
    python3 tests/gpui_native.py
'
