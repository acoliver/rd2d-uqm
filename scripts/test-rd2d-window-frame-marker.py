#!/usr/bin/env python3
"""Offline checks for matching window marker bytes to game trace events."""
from pathlib import Path
import runpy
import unittest


PILOT = runpy.run_path(str(Path(__file__).with_name("rd2d-window-stream-pilot.py")))


def frame(index, marker):
    return dict(sample=index, marker_hex=marker, window_server_ns=100 + index)


def event(count, sequence):
    return dict(kind="presentation", presentation={"count": count},
                present_seen=count, sequence=sequence, elapsed_ms=sequence + 20)


class WindowMarkerTests(unittest.TestCase):
    def test_sync_crc_and_nonzero_payload_are_required(self):
        decode = PILOT["decode_marker"]
        self.assertEqual(decode("d391abcdef23"), 0xabcdef)
        self.assertEqual(decode("d39100000107"), 1)
        for bad in (None, "d390abcdef23", "d391abcdef22", "d39100000000", "d391abcd", "g" * 12):
            with self.subTest(bad=bad):
                self.assertIsNone(decode(bad))

    def test_repeat_and_undecodable_sample_do_not_fill_missing_attempts(self):
        frames = [frame(1, "d39100000107"), frame(2, None),
                  frame(3, "d39100000107"), frame(4, "d39100000309")]
        joined = PILOT["join_marker_samples"](frames, [event(1, 5), event(2, 7), event(3, 8)])
        self.assertEqual([row["attempt"] for row in joined], [1, None, 1, 3])
        self.assertEqual([row.get("trace_sequence") for row in joined], [5, None, 5, 8])
        self.assertEqual(PILOT["marker_interval"](joined, 102, 105),
                         dict(complete_samples=3, matched_samples=2, unmatched_samples=1, attempts=[1, 3]))

    def test_unknown_reversed_or_ambiguous_attempts_fail(self):
        tests = [([frame(1, "d39100000309")], [event(1, 5)], "absent"),
                 ([frame(1, "d39100000309"), frame(2, "d39100000107")],
                  [event(1, 5), event(3, 8)], "regressed"),
                 ([frame(1, "d39100000107")], [event(1, 5), event(1, 6)], "duplicate"),
                 ([dict(sample=1, window_server_ns=101)], [event(1, 5)], "missing marker field")]
        for frames, events, error in tests:
            with self.subTest(error=error), self.assertRaisesRegex(ValueError, error):
                PILOT["join_marker_samples"](frames, events)


if __name__ == "__main__":
    unittest.main()
