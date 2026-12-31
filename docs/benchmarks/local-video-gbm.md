# Local video over Files on offscreen GBM

On 31 December 2026 Brave dropped 18 of 1,526 video frames (1.18%) during continuous resizing and 5 of 1,527 (0.33%) while stationary. All three pairs showed more drops during resizing. The [six samples](local-video-gbm.csv) include a playback wait in the second resize run.

| Across three trials per mode | Stationary | Resize |
| --- | ---: | ---: |
| DMA-BUF updates / compositor paints | 1,527 / 1,527 | 1,520 / 1,525 |
| Wayland callbacks sent / deferred | 1,527 / 0 | 1,520 / 0 |
| Paints awaiting resize acknowledgement | 0 | 832 |
| Shared-memory bytes copied | 0 | 0 |
| Browser processing time, range of trial p95s | 5.3–7.3 ms | 4.8–5.7 ms |
| Observed submission gaps over 25 ms / consecutive pairs | 0 / 661 | 1 / 1,363 |
| Mean Senin CPU, one core = 100% | 6.1% | 13.4% |
| Mean Brave CPU, one core = 100% | 134.8% | 172.3% |

Brave used the software VpxVideoDecoder for 1920 × 1080 VP9 at 60 fps. Senin used accelerated EGL on a GTX 1050 Ti through the render node with NVIDIA 550.163.01. The compositor ran revision `d5abb59` at 1280 × 720 with a 60 Hz timer. The machine had a Ryzen 5 2600 and Brave 159.1.101.67. Each session mapped native Files before opening Wayland Brave. The headless resize driver moved the left edge up to 250 pixels and back every two seconds.

The browser's video callback reports processingDuration for observed frames. Submission gaps use presentationTime only when presentedFrames advances by one. JavaScript missed 430 intervening submissions while stationary and 77 during resize. Those missing observations are separate from playback drops. The decoder measurements exclude unobserved frames and cannot establish why frames dropped. No Wayland callbacks were deferred and no pending buffers were superseded during measurement.

This measures GPU composition without physical scanout. The [nested software comparison](desktop-video-xvfb.md) used different output dimensions, window sizes, gestures and timing. Its drop rate cannot quantify the benefit of enabling GPU acceleration. Repeat on the same display and workload to assess physical presentation.

## Reproduce

Use the [release build and original VP9 clip](x11-video-xvfb.md#reproduce) with Node 22+, Python 3, nvidia-smi and a working NVIDIA render node. Extend the clip without re-encoding so the browser never seeks back to the beginning during a sample.

```sh
set -e
out=$(mktemp -d target/local-gbm-XXXXXXXX)
ffmpeg -stream_loop 3 -i target/motion.webm -c copy "$out/long.webm"
export VIDEO="$out/long.webm" SECONDS_PER_RUN=8
RESULTS="$out/1" node tests/wayland_video.mjs stationary resize
RESULTS="$out/2" node tests/wayland_video.mjs resize stationary
RESULTS="$out/3" node tests/wayland_video.mjs stationary resize
```

Playback warms up for at least three seconds. The browser counters include sampler shutdown, giving approximately 8.5 seconds per trial. Each results directory contains samples.jsonl and compositor traces. Use a fresh directory for each pair to preserve the traces.
