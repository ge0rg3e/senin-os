"""Direct preview timing checks without taking over a display."""
import contextlib
import io
from pathlib import Path
import tempfile
import unittest

from wayland_browser import summarize_kms


class KmsSummary(unittest.TestCase):
    def summary(self, trace):
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "preview.log"
            path.write_text(trace)
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                summarize_kms(path)
            return output.getvalue()

    def test_motion_is_optional_and_sequence_can_be_zero(self):
        report = self.summary(
            "frame=1 dma_frames=2 shm_bytes=100\n"
            "KMS page flip completed sequence=0 kms_us=10000 \x1b[2mwait_us\x1b[0m=9000 "
            "present_us=8000 delivery_us=1000 motion_us=12500\n"
            "deferring busy KMS page flip\n"
            "KMS page flip completed sequence=0 kms_us=26667 wait_us=11000 "
            "present_us=9000 delivery_us=2000\n"
        )
        self.assertIn("2 completed KMS flips, 1 retries, 2 DMA-BUF updates, 100 SHM bytes", report)
        self.assertIn("Flip submission to event processing, median 10.00 ms", report)
        self.assertIn("Flip submission to KMS timestamp, median 8.50 ms", report)
        self.assertIn("KMS timestamp to event processing, median 1.50 ms", report)
        self.assertIn("motion dispatch to KMS timestamp, median 12.50 ms", report)
        self.assertIn("p95 16.67 ms, p99 16.67 ms (1 samples)", report)

    def test_legacy_and_missing_timestamps_do_not_invent_delays(self):
        report = self.summary("".join(
            f"KMS page flip completed kms_us={stamp} wait_us=5000\n"
            for stamp in [50000, 0, 90000, 10000, 10000]
        ))
        self.assertIn("5 completed KMS flips", report)
        self.assertIn("median 5.00 ms", report)
        self.assertNotIn("Interval between", report)
        self.assertNotIn("KMS timestamp", report)


if __name__ == "__main__":
    unittest.main()
