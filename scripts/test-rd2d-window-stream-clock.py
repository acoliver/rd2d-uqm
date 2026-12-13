#!/usr/bin/env python3
"""Offline checks for aligning WindowServer samples with picker-tap bounds."""
from pathlib import Path
import runpy
import unittest


PICKER = runpy.run_path(str(Path(__file__).with_name("rd2d-window-stream-pilot.py")))["picker_window_summary"]
ORIGIN = "UQM_WINDOW_STREAM_CLOCK: before_ns=1000000000 after_ns=1000000020"


def frame(stamp, image):
    return dict(window_server_ns=stamp, bgra_sha256=image)


class WindowClockTests(unittest.TestCase):
    def setUp(self):
        self.frames = [
            frame(1_009_999_999, "initial"),
            frame(1_010_000_001, "uncertain press"),
            frame(1_011_000_020, "first inside"),
            frame(1_012_000_000, "first inside"),
            frame(1_013_000_000, "second inside"),
            frame(1_020_000_000, "uncertain release"),
            frame(1_021_000_020, "after release"),
        ]

    def test_excludes_uncertain_edges_and_collapses_unchanged_samples(self):
        report = PICKER(self.frames, (10, 20), ORIGIN)
        self.assertEqual(report, dict(origin_ns=[1_000_000_000, 1_000_000_020],
                                      press_ns=[1_010_000_000, 1_011_000_020],
                                      release_ns=[1_020_000_000, 1_021_000_020],
                                      complete_samples=3, changed_samples=2,
                                      max_changed_interval_ns=1_999_980))

    def test_missing_or_duplicated_origin_is_rejected(self):
        for log in ("", f"{ORIGIN}\n{ORIGIN}"):
            with self.subTest(log=log), self.assertRaisesRegex(ValueError, "expected one"):
                PICKER(self.frames, (10, 20), log)

    def test_reversed_or_wide_origin_is_rejected(self):
        for after in ("999999999", "1001000001"):
            log = ORIGIN.replace("1000000020", after)
            with self.subTest(after=after), self.assertRaisesRegex(ValueError, "clock bracket"):
                PICKER(self.frames, (10, 20), log)

    def test_stream_must_cover_both_edges(self):
        for frames in (self.frames[1:], self.frames[:-1]):
            with self.subTest(frames=frames), self.assertRaisesRegex(ValueError, "do not cover"):
                PICKER(frames, (10, 20), ORIGIN)

    def test_static_window_does_not_report_a_change_interval(self):
        frames = [frame(row["window_server_ns"], "same") for row in self.frames]
        report = PICKER(frames, (10, 20), ORIGIN)
        self.assertEqual(report["changed_samples"], 0)
        self.assertIsNone(report["max_changed_interval_ns"])


if __name__ == "__main__":
    unittest.main()
