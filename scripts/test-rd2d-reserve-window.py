#!/usr/bin/env python3
"""Verify bounded reserve evidence without launching UQM."""
import hashlib
import json
from pathlib import Path
import runpy
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parent
WINDOW = runpy.run_path(str(SCRIPTS / "rd2d-reserve-window.py"))
STALLS = runpy.run_path(str(SCRIPTS / "rd2d-melee-stalls.py"))


class ReserveWindowTests(unittest.TestCase):
    def test_longer_sample_preserves_the_route_and_validates_the_retained_wait(self):
        fleet = {"action": "assert_state", "all": [
            {"key": key, "op": "eq", "value": 1} for key in ("battle:ships_p1", "battle:ships_p2")
        ]}
        prefix = [{"action": "tap_menu_key"}, {"action": "wait_for_battle_frames", "minimum": 300}, fleet]
        route = {"steps": [*prefix, {"action": "wait_for_state"}]}
        sample = WINDOW["sample_scenario"](route, 1200)
        self.assertEqual(sample["steps"], [*prefix, {"action": "wait_input_ticks", "count": 1200},
                                          fleet, {"action": "finish"}])
        self.assertEqual(WINDOW["sample_ticks"](sample), 1200)
        self.assertEqual(route["steps"][-1], {"action": "wait_for_state"})
        for invalid in (0, -1, True, 12.5):
            with self.subTest(invalid=invalid), self.assertRaisesRegex(ValueError, "positive integer"):
                WINDOW["sample_scenario"](route, invalid)
        sample["steps"][-2] = {"action": "finish"}
        with self.assertRaisesRegex(ValueError, "reserve sample ending"):
            WINDOW["sample_ticks"](sample)

    def test_replay_binds_binary_and_reports_two_disjoint_phases(self):
        fleet = WINDOW["FLEET"]
        rows = [
            dict(kind="semantic_assertion", label="state_reached|battle:ships_p1=1|battle:ships_p2=1"),
            dict(kind="presentation", present_seen=1),
            dict(kind="presentation", present_seen=2),
            dict(kind="semantic_assertion", label="battle_frames_reached:count=800:minimum=300"),
            dict(kind="semantic_assertion", label=fleet, input_seen=900),
            dict(kind="presentation", present_seen=3),
            dict(kind="presentation", present_seen=4),
            dict(kind="semantic_assertion", label=fleet, input_seen=1260),
            dict(kind="run_end", terminal_reason="success"),
        ]
        for i, row in enumerate(rows):
            row.update(sequence=i, elapsed_ms=i * 150)
            if row["kind"] == "presentation":
                row["presentation"] = {"count": row["present_seen"]}
        audit = dict(receipt=lambda _: None, backend_log=lambda path, _: path.read_text())
        with tempfile.TemporaryDirectory() as directory:
            out = Path(directory)
            run = out / "rd2d"
            evidence = run / "evidence"
            evidence.mkdir(parents=True)
            (evidence / "trace.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
            (run / "uqm.log").write_text("UQM_LOOP_TIMING: trace_origin_us=0 threshold_us=100000\n")
            binary = out / "uqm"
            binary.write_bytes(b"candidate")
            (run / "binary.sha256").write_text(hashlib.sha256(b"candidate").hexdigest() + "  uqm\n")
            scenario = out / "scenario.json"
            route = {"steps": [{"action": "wait_for_battle_frames", "minimum": 300},
                               {"action": "assert_state", "all": [
                                   {"key": key, "op": "eq", "value": 1}
                                   for key in ("battle:ships_p1", "battle:ships_p2")
                               ]}, {"action": "wait_for_state"}]}
            scenario.write_text(json.dumps(WINDOW["sample_scenario"](route)))
            receipt = out / "reserve-replay.json"
            receipt.write_text(json.dumps(WINDOW["summarize"](run, audit, STALLS)))
            report = WINDOW["replay"](out, binary, audit, STALLS)
            for phase, bounds, gap in (("transition", [0, 4], [1, 2]), ("reserve", [4, 7], [5, 6])):
                self.assertEqual(report[phase]["sequence"], bounds)
                self.assertEqual([g["sequence"] for g in report[phase]["gaps"]], [gap])
            with self.assertRaisesRegex(ValueError, "missing presentation source evidence"):
                WINDOW["replay"](out, binary, audit, STALLS, require_source=True)
            sidecar = evidence / "presentation-source.log"
            origin = "UQM_PRESENT_SOURCE: trace_origin_us=0\n"
            tag = "UQM_PRESENT_SOURCE: attempt={} source=pacing_flush boundary_us={}\n"
            complete = origin + "".join(tag.format(row["present_seen"], row["elapsed_ms"] * 1000)
                                         for row in rows if row["kind"] == "presentation")
            sidecar.write_text(origin + tag.format(1, 150000))
            with self.assertRaisesRegex(ValueError, "missing presentation source for attempt 2"):
                WINDOW["replay"](out, binary, audit, STALLS)
            sidecar.write_text(complete)
            self.assertEqual(WINDOW["replay"](out, binary, audit, STALLS, require_source=True), report)
            with (run / "uqm.log").open("a") as log:
                log.write(complete)
            with self.assertRaisesRegex(ValueError, "both inline and separate"):
                WINDOW["replay"](out, binary, audit, STALLS)
            sidecar.unlink()
            scenario.write_text(json.dumps(WINDOW["sample_scenario"](route, 1200)))
            with self.assertRaisesRegex(ValueError, "did not cover the requested input ticks"):
                WINDOW["replay"](out, binary, audit, STALLS)
            scenario.write_text(json.dumps(WINDOW["sample_scenario"](route)))
            receipt.write_text("{}")
            with self.assertRaisesRegex(ValueError, "differs from raw evidence"):
                WINDOW["replay"](out, binary, audit, STALLS)
            binary.write_bytes(b"unrelated")
            with self.assertRaisesRegex(ValueError, "candidate digest"):
                WINDOW["replay"](out, binary, audit, STALLS)


if __name__ == "__main__":
    unittest.main()
