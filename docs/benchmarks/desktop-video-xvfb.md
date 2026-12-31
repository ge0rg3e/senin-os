# Brave video over Files on X11 and nested Wayland

On 31 December 2026, Brave dropped 102 of 992 video frames (10.28%) during nested Wayland resizing and 6 of 989 (0.61%) on X11. Playback advanced and the original bounds returned in all 48 actions.

| Action | X11 dropped / total | Nested Wayland dropped / total | Wayland shared memory, MB/s |
| --- | ---: | ---: | ---: |
| Left edge | 3 / 495 (0.61%) | 42 / 495 (8.48%) | 191.0 |
| Right edge | 3 / 494 (0.61%) | 60 / 497 (12.07%) | 189.8 |
| Maximize and restore | 15 / 645 (2.33%) | 46 / 644 (7.14%) | 282.0 |
| Switch to Files and back | 3 / 426 (0.70%) | 10 / 421 (2.38%) | 193.8 |
| All actions | 24 / 2060 (1.17%) | 158 / 2057 (7.68%) | 219.8 |

The [per-action CSV](desktop-video-xvfb.csv) includes six observations per action per protocol. During maximize and restore, Senin's 95th percentile paint time ranged from 18.0 to 19.1 ms per Wayland action, exceeding the 16.7 ms frame interval. Shared-memory handling and painting warrant profiling. The measurements alone cannot attribute the drops to copying.

## Test conditions

- Senin release build with geometry tracing from `18a9ead` and driver from `19abcdb`. AMD Ryzen 5 2600, Linux 6.12.122+deb13u4, Brave 159.1.101.67, software compositing and VpxVideoDecoder with a looping six-second 1080p60 VP9 clip.
- Xvfb at 1920 × 1080, scale 1, reported 0 Hz. Both sessions used Senin's 60 Hz fallback timer and CPU/X11 output. Openbox managed a separate X11 Brave window in the control. In the nested session Senin managed native Files and Wayland Brave without DISPLAY in either client.
- Each of three pairs ran X11 first, then Wayland. Each session repeated the table order twice. The driver aligned Brave to 1200 × 820 at (320, 100), checked the video borders in a capture, rewound and waited 500 ms. Each drag used 20 moves at 50 ms intervals with reversals. Maximize to 1920 × 1036 and restore had 900 ms each. Each Alt+Tab had 600 ms.
- The opposite edge held in all 240 samples per protocol. About 40 ms into each step the driver read X11 geometry or the latest focused Wayland geometry in the compositor trace. One Wayland right-edge sample differed from the requested width. These samples cannot show when the pixels reached the display.

The X11 trace excludes Brave's separate window paints. Compare browser playback counters across sessions and use Senin paint and shared-memory counters only within a session type. Fixed action order, software rendering and nesting limit generalization. Browser counters cannot measure tearing, missed physical refreshes or input latency. Direct GPU presentation on the same monitor remains unverified.

## Reproduce

Follow the [build and clip preparation steps](x11-video-xvfb.md#reproduce), then run the paired loop from the repository root.

```sh
set -e
out=$(mktemp -d target/paired-video-XXXXXXXX)
for trial in 1 2 3; do
    for mode in x11 wayland; do
        RESULTS="$out/$mode-$trial" bash tests/x11_video.sh target/motion.webm "$mode"
    done
done
```

Each directory contains environment.json, session.log and samples.jsonl. Sum dropped and total video frames separately across actions before computing percentages. Divide summed shmBytes by summed milliseconds and then by 1000 for decimal MB/s.
