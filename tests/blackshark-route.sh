#!/bin/bash
# Exercise the startup hooks without touching real audio devices or the user bus.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d)
trap 'rm -r -- "$work"' EXIT
export PATH="$work:$PATH" LOG="$work/log"
card=$work/card88
mkdir -p "$card"/pcm0{p,c}/sub0
sed "s|/proc/asound/|$work/|g" distro/common/audio/senin-blackshark-route >"$work/hook"
cat >"$work/wpctl" <<'SCRIPT'
#!/bin/bash
case $1 in
    status) echo ' │  *   46. alsa_output.usb-Razer_Test.analog-stereo [vol: 0.25]' ;;
    inspect)
        if grep -q "^reserve " "$LOG"; then ROUTES=1; fi
        echo "    api.alsa.pcm.card = \"${CARD:-88}\""
        echo "    device.routes = \"${ROUTES:-0}\"" ;;
    *) echo unexpected >>"$LOG"; exit 1 ;;
esac
SCRIPT
cat >"$work/busctl" <<'SCRIPT'
#!/bin/bash
echo "s \"${OWNER:-WirePlumber}\""
SCRIPT
cat >"$work/pw-reserve" <<'SCRIPT'
#!/bin/bash
echo "reserve $*" >>"$LOG"
SCRIPT
cat >"$work/sleep" <<'SCRIPT'
#!/bin/bash
echo wait >>"$LOG"
if [[ -n ${RELEASE:-} ]]; then echo closed >"$RELEASE"; fi
SCRIPT
chmod +x "$work"/{wpctl,busctl,pw-reserve,sleep}
check() {
    : >"$LOG"
    bash "$work/hook" "$1"
    [[ $(grep -c '^reserve ' "$LOG" || true) == "$2" ]]
    ! grep -q unexpected "$LOG" || exit 1
}
echo closed >"$card/pcm0c/sub0/status"
echo closed >"$card/pcm0p/sub0/status"
check after 0
echo 1234:abcd >"$card/usbid"
check after 0
echo 1532:0557 >"$card/usbid"
check before 0
[[ ! -s $LOG ]]
ROUTES=1 check after 0
[[ ! -s $LOG ]]
CARD=7 check after 0
OWNER=Other check after 0
echo running >"$card/pcm0c/sub0/status"
check after 0
echo closed >"$card/pcm0c/sub0/status"
echo running >"$card/pcm0p/sub0/status"
check after 0
RELEASE="$card/pcm0p/sub0/status" check before 0
[[ $(cat "$LOG") == wait ]]
check after 1
grep -qx 'reserve -n Audio88 -p 0 -r' "$LOG"
echo "BlackShark route recovery checks passed"
