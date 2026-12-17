"""Check QEMU stereo PCM output from tests/audio.sh without third-party modules."""
import array
import io
from pathlib import Path
import statistics
import sys
import wave


def check(samples, rate):
    # Estimate frequency from rising zero crossings over 100 ms of a sine wave.
    size = rate // 10
    tones = {hz: [] for hz in (440, 660, 880, 1100, 1320)}
    silence = []
    for pos in range(0, len(samples) - size + 1, size):
        block = samples[pos:pos + size]
        peak = max(map(abs, block))
        if peak == 0:
            silence.append(pos)
            continue
        hz = 10 * sum(a <= 0 < b for a, b in zip(block, block[1:]))
        for tone, values in tones.items():
            if abs(hz - tone) <= 10 and peak > 100:
                values.append((pos, peak))
    for hz, values in tones.items():
        if hz == 880:
            if values:
                raise ValueError("Mute leaked the 880 Hz tone")
        elif len(values) < (30 if hz == 1320 else 10):
            raise ValueError(f"Insufficient {hz} Hz playback")
    if sum(tones[660][-1][0] < pos < tones[1100][0][0] for pos in silence) < 10:
        raise ValueError("Missing silent interval")
    loud, quiet, restored = [
        statistics.median(peak for _, peak in tones[hz]) for hz in (440, 660, 1100)
    ]
    if quiet >= loud * 0.95 or abs(restored - quiet) > quiet * 0.1:
        raise ValueError(f"Unexpected peaks {loud}, {quiet}, {restored}")
    print(f"PASS peaks {loud}, {quiet}, muted, {restored} and AAC playback")


if __name__ == "__main__":
    data = bytearray(Path(sys.argv[1]).read_bytes())
    # A stopped VM may leave the WAV length fields unset.
    if data[:8] == b"RIFF\0\0\0\0" and data[36:44] == b"data\0\0\0\0":
        data[4:8] = (len(data) - 8).to_bytes(4, "little")
        data[40:44] = (len(data) - 44).to_bytes(4, "little")
    with wave.open(io.BytesIO(data)) as capture:
        if capture.getnchannels() != 2 or capture.getsampwidth() != 2:
            raise ValueError("Expected stereo 16-bit PCM")
        pcm = array.array("h", capture.readframes(capture.getframerate() * 240))
        if sys.byteorder == "big":
            pcm.byteswap()
        for channel in (0, 1):
            check(pcm[channel::2], capture.getframerate())
