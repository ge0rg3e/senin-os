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

## Opaque pixel runs

Commit `7a38818` processes groups of 32 opaque pixels without reading the background. Mixed-alpha groups and short tails retain the scalar blend. A regression test compares every pixel with the previous calculation across group boundaries.

One instrumented session per build timed SHM import, CPU ARGB drawing and X11 upload separately with a monotonic clock. The table gives median elapsed times across the session, including setup and idle playback. Draw samples cover clips taller than 100 pixels with destination areas between 350,000 and 1,500,000 pixels. Imports cover the same range in source pixels. Upload samples cover more than 1,500,000 pixels. Each stage has its own sample count, so these medians cannot be added to estimate frame time.

| Stage | Before, µs (samples) | After, µs (samples) |
| --- | ---: | ---: |
| SHM import | 549 (887) | 580 (885) |
| Unscaled ARGB draw | 1,402 (633) | 866 (624) |
| Scaled ARGB draw | 3,341 (258) | 3,740 (263) |
| X11 upload | 2,628 (1,009) | 2,632 (1,007) |

Unscaled drawing took 38% less time in this pilot. Scaled drawing remained expensive during geometry changes. The runs used different frames and timings, so the pilot cannot establish a change in scaling performance.

With timing probes removed, [three new Wayland sessions](opaque-runs-xvfb.csv) completed all 24 actions. Brave dropped 113/988 frames during resizing (11.44%) and 201/2060 overall (9.76%). All 240 opposite-edge checks passed. One requested width differed at sampling time. The previous series had lower loss, so a second comparison repeated both builds close together on the same host.

The [control series](opaque-runs-control.csv) ran four Wayland sessions in the order old, new, new, old. Old is `0ebc5f6` and new is `7a38818`. Both used the same clip and gesture sequence above. The host also ran other applications throughout testing.

| Control series | Old | New |
| --- | ---: | ---: |
| Resize drops | 77/658 (11.70%) | 63/661 (9.53%) |
| All drops | 124/1373 (9.03%) | 105/1373 (7.65%) |
| Median of per-drag p95 paint times | 10.85 ms | 10.33 ms |

All 32 actions completed and all 320 width and anchor samples matched. The improvement in the control series came mostly from right-edge drags. With two sessions per build and variation across runs, the size of any sustained playback benefit is uncertain. Scaled drawing during resize and maximize remains a priority for profiling.

See also the [offscreen GPU measurements](local-video-gbm.md) for local video over Files using DMA-BUF.

## Scaling during resize

Commit `565a55d` packs four channels into separate 16-bit lanes during horizontal and two-axis interpolation in the CPU renderer. Vertical-only scaling retains the previous calculation. The regression test compares all 65,536 pairs of interpolation weights with the previous two-pass rounding for six color pairs, including partially transparent pixels.

In an isolated timing check, a 1200 × 820 opaque ARGB surface scaled to 1920 × 1036 in 10.04 ms versus 13.26 ms previously. Scaling to 1170 × 820 took 2.81 ms versus 3.29 ms. These are medians of 31 draws per size using an optimized standalone build of the drawing routine. They exclude client work, display upload and presentation.

The [playback comparison](scaled-argb-control.csv) used the same nested software workload above. The session order was old, new, new, old. Old used the renderer from `7a38818`, and new used `565a55d`. Each build ran 16 actions.

| Measurement | Old | New |
| --- | ---: | ---: |
| Median per-drag p95 paint time | 10.43 ms | 10.18 ms |
| Median per-maximize/restore p95 paint time | 18.73 ms | 16.82 ms |
| Resize drops | 66/663 (9.95%) | 75/659 (11.38%) |
| Maximize and restore drops | 50/435 (11.49%) | 45/434 (10.37%) |
| All drops | 119/1379 (8.63%) | 127/1373 (9.25%) |

All 320 samples matched the requested width and fixed opposite edge. The faster scaling calculation did not establish smoother playback. Resize and overall frame loss rose in this small sample. Measure the timing of client commits, callbacks and presentation alongside painting before drawing conclusions about the remaining frame loss.

## Interactive resize timing

Commit `baf432b` lets an idle, mapped Wayland client receive a new interactive size between paints. Subsequent motion updates the pending target while the compositor waits for acknowledgement. The compositor still sends frame callbacks at the start of painting.

The [timing comparison](resize-timing-control.csv) ran the same nested software workload in the order old, new, new, old. Old used `c84f058`. Each build completed 16 actions and matched all 160 width and anchor samples.

| Measurement | Old | New |
| --- | ---: | ---: |
| Resize drops | 77/660 (11.67%) | 69/658 (10.49%) |
| All drops | 122/1376 (8.87%) | 109/1374 (7.93%) |
| Resize paints / callbacks / commits | 661 / 661 / 673 | 663 / 663 / 675 |
| Resize paints awaiting acknowledgement | 313 | 340 |
| Superseded buffers during resize | 0 | 0 |
| Callback gaps over 25 ms during resize | 0 | 0 |

The driver records the first and last trace frame for each action. Counts cover all Wayland clients in that interval. Gap timing uses the starts of consecutive paints carrying callbacks within one action. At the 60 Hz target, 25 ms is about one and a half frame intervals. Acknowledgements are counted at paint start, so an earlier request can already be outstanding when the first paint begins.

The resize drop reduction was confined to left-edge drags. Right-edge drags lost 36 frames on each build. This small sample gives no evidence of long callback stalls during resizing. It leaves client processing time and physical presentation unmeasured.
