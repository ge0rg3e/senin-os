#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --workspace --locked
exec timeout 480 xvfb-run -a -s '-screen 0 1600x1000x24 -nolisten tcp' sh -ec '
    openbox &
    wm=$!
    trap '\''kill "$wm" 2>/dev/null || true'\'' EXIT
    until xprop -root _NET_SUPPORTING_WM_CHECK | grep -q "window id"; do sleep 0.1; done
    python3 tests/nested.py
'
