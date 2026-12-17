#!/bin/bash
# Run inside a disposable preview, with DISPLAY and SENIN_DISPLAY exported.
set -eu
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
amixer sset Master 90% unmute
xdotool search --onlyvisible --name 'Senin Desktop' windowactivate --sync
xdotool key Super_L+a
sleep 4
tone() {
    sleep 2
    amixer sget Master
    ffmpeg -loglevel error -f lavfi -i "sine=frequency=$1:duration=2:sample_rate=48000" -ac 2 "$1.wav"
    aplay "$1.wav"
}
tone 440
xdotool key --delay 220 Left Left Left Left
tone 660
xdotool key Return
tone 880
xdotool key Return
tone 1100
xdotool key Escape
ffmpeg -loglevel error -f lavfi -i color=blue:s=160x90:r=10:d=6 \
    -f lavfi -i sine=frequency=1320:duration=6:sample_rate=48000 -c:v mpeg4 -c:a aac media.mp4
/usr/local/lib/senin/current/senin-media "$PWD/media.mp4" &
media=$!
sleep 10
xdotool key space
sleep 18
kill "$media"
echo AUDIO_DONE
