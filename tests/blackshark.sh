#!/bin/bash
# Run with a BlackShark V2 X USB connected. No sound is played.
set -euo pipefail
cd "$(dirname "$0")/.."
for id in /proc/asound/card*/usbid; do
    [[ -f $id && $(<"$id") == 1532:0557 ]] || continue
    card=${id%/usbid}
    card=${card##*card}
    pcm=/dev/snd/pcmC${card}D0p
    # Hold the playback PCM during discovery, or use an existing stream.
    if grep -qx closed "/proc/asound/card$card/pcm0p/sub0/status"; then
        exec 3>"$pcm"
    fi
    profile="$PWD/distro/common/audio/senin-blackshark.conf"
    result=$(spa-acp-tool -c "$card" -p "device.profile-set=$profile" list 2>&1)
    grep -F 'name:"output:analog-stereo+input:analog-stereo"' <<<"$result"
    grep -F 'direction:playback name:"analog-stereo"' <<<"$result"
    grep -F 'direction:capture name:"analog-stereo"' <<<"$result"
    exit 0
done
echo "SKIP: BlackShark V2 X USB not connected" >&2
exit 77
