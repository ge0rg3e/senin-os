"""Sample compositor and disposable browser session CPU/PSS and machine-wide GPU usage."""
import json
import statistics
import subprocess
import sys
import time
from wayland_browser import snapshot, browser_sample

server, browser, seconds = map(int, sys.argv[1:])
gpu = subprocess.Popen(['nvidia-smi', '--query-gpu=utilization.gpu,utilization.decoder,memory.used',
                        '--format=csv,noheader,nounits', '-lms', '500'], stdout=subprocess.PIPE, text=True)
try:
    before = browser_sample(browser)
    cpu, pss = snapshot(server)
    start = time.monotonic()
    print('ready', flush=True)
    time.sleep(seconds)
    end, _ = snapshot(server)
    after = browser_sample(browser)
    elapsed = time.monotonic() - start
finally:
    gpu.terminate()
    lines = gpu.communicate()[0].splitlines()
stats = [list(map(float, line.split(','))) for line in lines if line.count(',') == 2]
if not stats or not before.keys() & after.keys():
    raise RuntimeError("Missing GPU or Brave session counters")
browser_cpu = sum(after[p][0] - before[p][0] for p in before.keys() & after.keys())
print(json.dumps(dict(senin_cpu=100*(end-cpu)/elapsed, senin_pss=pss/1024,
                      browser_cpu=100*browser_cpu/elapsed,
                      browser_pss=sum(v[1] for v in before.values())/1024,
                      gpu=[statistics.mean(values) for values in zip(*stats)])))
