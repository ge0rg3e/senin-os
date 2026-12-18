# Task Manager

Open **Task Manager** from Start. On the X11 desktop, **Ctrl+Shift+Esc** opens it or brings the existing window forward. **Tab** switches between Performance and Processes. The pause button freezes the display. The menu in the lower right sets a 1, 2 or 5 second sampling interval.

## Reading the graphs

- **CPU** shows total activity and one graph per logical CPU. Scroll to see additional rows. Per-process CPU is a share of the whole machine, so one busy thread on four equally loaded virtual CPUs can use about 25% of total capacity.
- **Memory** uses the kernel's available-memory estimate. Process memory is resident size, which can count shared pages more than once.
- **Storage** shows space on the root filesystem available to ordinary users and the backing device's read and write rates when accessible. Sizes use decimal units.
- **GPU** selects one DRM adapter, favoring devices with utilization and memory counters. NVIDIA cards can also supply readings through the installed `/usr/bin/nvidia-smi`. Process GPU usage shows the busiest reported DRM engine. Individual processes may lack accessible counters.
- **Network** shows the busier direction on the active interface, preferring the default IPv4 route. The chart uses bytes per second when link speed is unknown.
- A dash means no reading. Drivers, hardware sensors and access permissions determine which metrics are available. QEMU reports guest resources. Task Manager hides the GPU page and GPU and VRAM columns when no utilization, memory or temperature readings are available. An idle GPU reporting 0% remains visible.

## Processes

Search with **Ctrl+F** by name, PID or executable path. Click column headings to sort. Select a row to inspect its path. **Delete** or **End process** opens a confirmation dialog. **Esc** cancels. Confirmation sends SIGTERM to an eligible process owned by the current user. Applications can handle or ignore that signal. Task Manager protects itself and key desktop services.

## Smoke test

1. Open Task Manager from Start and press Ctrl+Shift+Esc again. Check that the same window stays open.
2. Pause, resume, change the interval and check the graphs. Compare the number of logical CPU graphs with the numbered CPU rows in `/proc/stat`.
3. In Terminal, run `sleep 180 & echo $!` and note the PID. Search for that PID in Processes and verify the executable before proceeding.
4. Cancel the confirmation once and verify the process is still present. Then confirm and verify that the test process exits.
