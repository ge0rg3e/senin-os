# SeninOS X11 video benchmark, 28 December 2026

**Continuous resizing was the worst case.** Brave reported 3,505 dropped video frames out of 5,566 during repeated left-edge resizes. The same two clips lost no frames in six stationary runs. The result measures the installed X11 session. Use it as a comparison point for the [native renderer](../NATIVE_RENDERING.md).

## Playback and resource use

| Window | Dropped / total | Loss | Brave CPU | Senin CPU | Xorg CPU | Openbox CPU | GPU busy | VRAM |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Stationary | 0 / 5,565 | 0% | 220.3% | 0.9% | 0.9% | 0.0% | 18.1% | 415 MiB |
| Moving | 145 / 5,565 | 2.61% | 220.0% | 21.9% | 18.1% | 0.9% | 20.2% | 408 MiB |
| Resizing | 3,505 / 5,566 | 62.97% | 322.7% | 21.6% | 26.8% | 0.8% | 19.4% | 457 MiB |

Process CPU uses 100% per logical CPU. Brave includes its child processes. Each resource figure is an unweighted mean of the six runs per condition. GPU busy and VRAM cover the entire GPU. The largest increase during resize was in Brave, roughly one additional CPU core. The combined CPU cost of Senin, Xorg and Openbox also rose by about half a core. These measurements do not identify which stage blocked the next video frame.

Senin used 299–311 MiB of proportional memory across playback runs. The temporary Brave profile used 781–1,134 MiB. These are snapshots near the start of each sample. Xorg proportional memory was unavailable. The measurements do not establish peak RAM consumption or a memory leak.

| YouTube source | Stationary | Moving | Resizing |
| --- | ---: | ---: | ---: |
| [Steel Vengeance front row, Cedar Point](https://www.youtube.com/watch?v=nx3bxwcEfv4&t=71s) | 0.00% | 4.02% | 66.52% |
| [Les Arcs ski run, French Alps](https://www.youtube.com/watch?v=MJUeEMIGgco&t=113s) | 0.00% | 1.19% | 59.42% |

All six resize trials dropped between 53.61% and 69.26% of video frames. One moving trial lost 10.68%, while the other five lost 0.32–1.41%. The player reported no waiting events in these 18 trials. Both streams used Brave's dav1d software AV1 decoder. NVIDIA decoder utilization averaged 0%. The browser and Senin both reported GPU acceleration for graphics.

## Method and limitations

- Installed local build `0.0.1+local.1798472362806728346`, Ryzen 5 2600 with 12 logical CPUs, GTX 1050 Ti, NVIDIA 550.163.01, HDMI 1920 × 1080 at 59.94 Hz. Brave 159.1.101.67 used X11 and a temporary muted profile.
- Three passes per clip, rotating the order of conditions. Each resource sample lasted 15 seconds. The browser counters covered approximately 15.5 seconds including sampler shutdown. Playback advanced about 60 frames per second with the decoded stream verified at 1920 × 1080. The video element was scaled inside the window.
- X11 move/resize requests followed a two-second sinusoid. The 1,280 × 800 window moved horizontally or varied from 800 to 1,680 px wide at a fixed right edge. The first stationary coaster trial was maximized. Both subsequent windowed stationary trials also lost zero frames. Request generation was capped at 120/s. Actual resize requests averaged 53.5/s. The page received 4.8 resize events/s on average. Browser and X11 event coalescing affect these counts.
- This is a scripted window stress test. It bypasses physical pointer input. The [video frame counters](https://developer.mozilla.org/en-US/docs/Web/API/VideoPlaybackQuality/totalVideoFrames) measure the browser's video pipeline. The [callback gaps](https://developer.mozilla.org/en-US/docs/Web/API/HTMLVideoElement/requestVideoFrameCallback) in the CSV also depend on JavaScript scheduling. Neither measures physical display refreshes or input-to-photon latency.
- Process time comes from Linux process accounting, memory from smaps_rollup and GPU counters from nvidia-smi at 500 ms intervals. Other desktop activity was possible. The 30-second pretest sample showed 1.93% Senin CPU, 1.06% Xorg CPU and 25.4% whole-GPU busy. Treat it as a live-session reference, not a clean idle power test.
- [Per-run CSV](x11-video.csv) includes paused controls and rejected attempts. Use valid primary playback rows to reproduce the first table. The fps field counts all source frames including drops. Request counts are measured separately from X11 geometry observations. CPU sampling can miss short-lived processes.

## Whole-machine CPU and resize rate

This second session used the same installed build, GPU and display mode. One 12-second resource sample per condition used the coaster clip. Machine CPU is busy time across all 12 logical CPUs from /proc/stat, excluding idle and I/O wait. Available memory is the Linux MemAvailable estimate at the start and end. The control session had different background activity, so compare its rows with each other. Blank CSV fields mean the counter was unavailable or inapplicable.

| Condition | Actual requests/s | Video loss | Machine CPU | GPU busy | Available memory, GiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Before test browser | — | — | 10.17% | 7.5% | 12.04 → 12.09 |
| Stationary | 0.0 | 0.0% | 24.56% | 7% | 11.05 → 11.11 |
| Resizing (cap 15/s) | 15.0 | 8.02% | 35.28% | 14.2% | 11.26 → 10.96 |
| Resizing (cap 30/s) | 30.0 | 23.8% | 36.59% | 12% | 10.92 → 10.89 |
| Resizing (cap 60/s) | 59.6 | 25.53% | 39.25% | 18.6% | 10.91 → 10.88 |
| Resizing (cap 120/s) | 97.0 | 38.15% | 40.21% | 21.3% | 10.89 → 10.85 |
| Moving | 102.3 | 0.0% | 26.91% | 11% | 10.86 → 11.21 |
| Resizing paused video | 98.5 | — | 28.86% | 20.9% | 11.26 → 10.95 |

Even with playback paused, resizing used 28.86% of the machine. With playback running, 97 requests/s coincided with 38.15% loss. This differs from the primary series, so the exact percentage is sensitive to session and workload. The repeated finding is that resizing is substantially worse than leaving the window still.

The request cap is a maximum. The harness also queried X11 geometry synchronously, so contention could reduce the achieved request rate. A rate cap affects both how often the client redraws and how far the edge jumps per request. These single runs are exploratory.

## Retest on the new renderer

Repeat the 800–1,680 px left-edge trajectory with the same clip, codec and output. Record compositor input, configure, commit and page-flip timestamps alongside browser counters. Add an equivalent paused and playing local clip to separate network and decode from window management. Compare on physical hardware with a fixed input trace and verify visual correctness before interpreting lower CPU or GPU usage as an improvement.
