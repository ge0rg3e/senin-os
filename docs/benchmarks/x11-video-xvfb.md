# Local Brave video over Files on virtual X11

The [paired comparison](desktop-video-xvfb.md) uses updated gesture timings. The current driver reproduces those timings. The numbers below describe the earlier X11 run.

On 31 December 2026, three isolated X11 sessions completed two rounds each of left-edge resizing, right-edge resizing, maximize and restore, and switching to Files and back. Brave reported 20 dropped video frames across the 24 actions. Fifteen occurred during maximize and restore.

| Action | Runs | Dropped / total video frames | Loss |
| --- | ---: | ---: | ---: |
| Left edge with reversals | 6 | 4 / 450 | 0.89% |
| Right edge with reversals | 6 | 0 / 448 | 0% |
| Maximize and restore | 6 | 15 / 244 | 6.15% |
| Alt+Tab to Files and back | 6 | 1 / 273 | 0.37% |

The [per-action CSV](x11-video-xvfb.csv) records Brave's playback counters, elapsed time and window bounds. Frame counts include the short waits for the window manager during each action. The script starts left-edge drags first in every round, so this sample cannot establish a systematic difference between edges.

## What was measured

- Senin release binary from `ddb6afd`, CPU/X11, Openbox with Senin bindings, native Files and Brave 159.1.101.67 under Xvfb 2:21.1.16-1.3+deb13u4.
- AMD Ryzen 5 2600, Linux 6.12.122+deb13u4, 1920 × 1080 at scale 1. Xvfb reported 0.00 Hz. Senin logged its 60 Hz fallback timer. Physical refresh and VRR were unavailable.
- The six-second 1080p60 VP9 clip played on loop with Brave's software VpxVideoDecoder. GPU compositing and accelerated video decoding were disabled according to Brave. The [fixture](../../tests/video_fixture.html) places a frame counter in every corner and draws cyan and yellow borders.
- The driver verified a native Files frame, checked the borders in a root-window capture before timing and confirmed that video advanced during each action. It sampled window geometry after each of 20 pointer moves per drag, including rapid reversals. The opposite edge stayed fixed in all 240 samples. Each drag reached a minimum width of 960 and returned to 1200 × 820 at (320, 100). Maximization reached 1920 × 1036.

These are short functional checks. The capture does not inspect every frame for stale strips. Browser drop counters cannot measure display tearing, physical presentation or input latency. The [installed X11 benchmark](x11-video.md) used different media, acceleration and continuous resizing. A physical comparison requires the same clip, driver, monitor, input sequence and measurement intervals on X11 and direct Wayland.

## Reproduce

Run from the repository root as an unprivileged user with Node 22+, Brave in `/opt/brave.com/brave`, FFmpeg, Openbox, Xvfb, xauth, xdotool, x11-utils, x11-apps, x11-xserver-utils and dbus-daemon installed. The wrapper creates a temporary home, private session bus, X server and browser profile. It uses the project release binaries and does not change the installed login session.

```sh
cargo build --locked --release -p senin-compositor -p senin-files --features gbm-backend
ffmpeg -f lavfi -i testsrc2=size=1920x1080:rate=60 -t 6 -c:v libvpx-vp9 -threads 4 -row-mt 1 -deadline realtime -cpu-used 7 -b:v 5M target/motion.webm
for trial in 1 2 3; do
    bash tests/x11_video.sh target/motion.webm
done
```

Each run creates a new directory under `target/x11-video/` with environment details, the compositor trace and JSON lines containing per-action results and pointer samples. The clip used here had SHA-256 `1abcacfb9b0a553858645f1593f8a7e9fb1a0f61721426874497499083935f11`.
