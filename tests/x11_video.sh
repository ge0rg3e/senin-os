#!/bin/bash
# Keep all input injection inside a disposable X server.
set -euo pipefail
cd "$(dirname "$0")/.."
video=$(realpath -e "${1:?pass a local video file}")
protocol=${2:-x11}
case "$protocol" in
    x11|wayland) ;;
    *) echo "expected x11 or wayland" >&2; exit 2 ;;
esac
root=$(mktemp -d /tmp/senin-x11-video-XXXXXXXX)
trap 'rm -r -- "$root"' EXIT
export HOME=$root/home XDG_RUNTIME_DIR=$root XDG_SESSION_TYPE=x11
export XDG_CONFIG_HOME=$HOME/.config XDG_DATA_HOME=$HOME/.local/share
export XDG_CACHE_HOME=$HOME/.cache XDG_STATE_HOME=$HOME/.local/state
unset DISPLAY XAUTHORITY WAYLAND_DISPLAY WAYLAND_SOCKET SENIN_DISPLAY SENIN_X11_DISPLAY DBUS_SESSION_BUS_ADDRESS
mkdir -p "$HOME"/{Desktop,Documents,Downloads}
install -Dm644 /etc/xdg/openbox/rc.xml "$root/etc/xdg/openbox/rc.xml"
bash distro/vm/senin-configure-x11 "$root"
cat >"$root/bus.conf" <<'XML'
<busconfig>
  <type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
  <policy context="default"><allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/></policy>
</busconfig>
XML
xvfb-run -a -s '-screen 0 1920x1080x24 -nolisten tcp' dbus-run-session --config-file="$root/bus.conf" -- node tests/desktop_video.mjs "$video" "$protocol"
