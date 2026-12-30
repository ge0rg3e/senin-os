# Wayland under CPU and storage load

## Reproduce

Build the [GBM preview](gbm.md) and Senin Files. The script runs Brave with a temporary profile over Files on a headless output. Pick two available logical CPUs with `taskset -pc $$`. Use a regular file on the SSD for the read test. The filesystem must support direct I/O.

```sh
cargo build --locked --release -p senin-compositor --features gbm-backend
cargo build --locked --release -p senin-files
for mode in move resize
do
    python3 tests/wayland_pressure.py --cpus 4 5 --mode "$mode" --baseline
    python3 tests/wayland_pressure.py --cpus 4 5 --mode "$mode"
    python3 tests/wayland_pressure.py --cpus 4 5 --mode "$mode" --read-file /opt/brave.com/brave/brave
done
```

All three runs restrict the preview and its children to the chosen CPU pair. The baseline adds no workload. The CPU test starts two competing processes on those CPUs for up to 15 seconds. The combined test adds random 128 KiB direct reads with a four-millisecond pause after each read. This bounds throughput to about 31 MiB/s. The benchmark never writes to the fixture or drops the machine's page cache.

## Measurements on 30 December 2026

Ryzen 5 2600, GTX 1050 Ti, NVIDIA 550.163.01, logical CPUs 4 and 5, one seven-second sample per case after three seconds of startup. A local CSS animation drives updates. The gaps measure how often Senin samples new Brave buffers. CPU percentages use one logical CPU as 100%.

| Load | Action | Updates | Gap p95 (ms) | Max (ms) | Gaps >25 ms | Senin CPU | Brave CPU |
|---|---|---:|---:|---:|---:|---:|---:|
| Baseline | move | 420 | 16.71 | 18.52 | 0 | 6.0% | 31.7% |
| Baseline | resize | 421 | 16.70 | 18.00 | 0 | 8.3% | 61.6% |
| CPU | move | 421 | 17.13 | 20.64 | 0 | 2.7% | 26.4% |
| CPU | resize | 421 | 18.20 | 22.02 | 0 | 6.4% | 57.3% |
| CPU + SSD | move | 421 | 17.03 | 20.29 | 0 | 2.3% | 26.4% |
| CPU + SSD | resize | 419 | 18.22 | 33.36 | 1 | 6.2% | 58.1% |

All six runs used DMA-BUF with no measured SHM frame copies. The headless output does not exercise physical page flips or prove input-to-display latency. These short trials do not simulate swapping, write saturation, a full VM workload or a hung GPU.

## Minimized browser

In a separate 1200×720 nested software preview, an animated Brave window continued delivering 121 SHM updates in two seconds after minimization. Senin used 22% of a CPU core. With minimized surface trees limited to one sample per second, the same test delivered two updates and used 1% of a core. Restoring the window delivered 121 updates in two seconds. The taskbar test in `tests/wayland_desktop.py` checks that the animation runs before and after minimization and that hidden updates stay bounded.
