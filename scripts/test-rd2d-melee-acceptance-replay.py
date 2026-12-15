#!/usr/bin/env python3
"""Offline regression tests for the M2 local-acceptance replay."""

import hashlib
import json
from pathlib import Path
import runpy
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parent
REPLAY = runpy.run_path(str(SCRIPTS / "rd2d-melee-acceptance-replay.py"))
BINARY = b"candidate-uqm-binary"
SHA256 = hashlib.sha256(BINARY).hexdigest()


def build_run(root, *, backend="rd2d", labels=("one", "two"), trace_terminal="success",
              drop_capture=None, drop_teardown=False, drop_trace=False,
              sha256=SHA256):
    """Create a retained proof-run directory with valid M1-style evidence."""
    run_dir = root / f"run-{backend}"
    evidence = run_dir / "evidence" / "captures"
    logs = run_dir / "logs"
    evidence.mkdir(parents=True)
    logs.mkdir(parents=True)
    events = [{"kind": "run_start", "sequence": 0}]
    for index, label in enumerate(labels):
        events.append({"kind": "capture", "sequence": 10 * (index + 1),
                       "label": f"{label}_gen{index + 1}"})
        if label != drop_capture:
            (evidence / f"{label}.png").write_bytes(f"png-{label}".encode())
    events.append({"kind": "semantic_assertion", "sequence": 50, "label": "battle_frames_verified:count=30"})
    events.append({"kind": "run_end", "sequence": 99, "terminal_reason": trace_terminal})
    if not drop_trace:
        (evidence.parent / "trace.jsonl").write_text(
            "".join(json.dumps(event) + "\n" for event in events))
    if not drop_teardown:
        (evidence.parent / "teardown-complete.json").write_text(json.dumps({
            "schema": "uqm-teardown-v1", "terminal": "success", "game_status": 0,
            "process_status": 0, "runtime_finalized": True, "runtime_deactivated": True,
            "callbacks_quiescent": True, "trace_durable": True}))
    (logs / "binary.sha256").write_text(f"{sha256}  {root}/uqm\n")
    stdout = ["RD2D_INIT: flags=0x100 (256) width=1280 height=960 "
              "pin=57e96002a6a917d5122fedc7f1c031149d0b47fb+local-patch",
              "RD2D_ADAPTER: Apple M4 Max backend=Metal driver=\"\""]
    stdout.append("RD2D_FIRST_SUBMIT: first successful RD submit")
    stdout.extend(f"RD2D: presented={n * 60} submitted={n * 60 - 1}" for n in (1, 5, 30))
    (logs / "stdout.log").write_text("\n".join(stdout) + "\n")
    return run_dir


def build_log_dir(root, *, scenarios=("super-melee-two-local-players-v1",),
                  backends=("rd2d",), completed=True, exit_status=0,
                  runs=None):
    """Create driver logs plus a status.txt in the m2-local-acceptance layout."""
    log_dir = root / "logs"
    log_dir.mkdir(parents=True)
    statuses = []
    for scenario in scenarios:
        for backend in backends:
            run_dir = (runs or {}).get((scenario, backend)) or build_run(
                root / f"{scenario}-{backend}", backend=backend)
            tail = ("[03:42:31] Capture checks passed. Inspect the retained OS images."
                    if completed else "[03:42:31] (log ends without completion)")
            (log_dir / f"{scenario}-{backend}.log").write_text(
                f"[03:40:31] Run directory: {run_dir}\n"
                "[03:40:32] UQM PID: 47537\n"
                "[03:40:37] Found window ID: 12668\n"
                + tail + "\n")
            statuses.append(f"{scenario} {backend} {exit_status}\n")
    (log_dir / "status.txt").write_text("".join(statuses))
    return log_dir


def replay_summary(root, *, scenarios=("super-melee-two-local-players-v1",),
                   backends=("rd2d",), runs=None, completed=True,
                   exit_status=0, log_dir=None):
    """Replay with the acceptance matrix narrowed to the scenarios/backends under test,
    so partial synthetic fixtures fail only on their own evidence, not on the
    default full M2 matrix."""
    log_dir = log_dir or build_log_dir(root, scenarios=scenarios, backends=backends,
                                       runs=runs, completed=completed,
                                       exit_status=exit_status)
    return REPLAY["replay"](log_dir, SHA256, scenarios=scenarios, backends=backends)


class GoodEvidenceTests(unittest.TestCase):
    def test_good_two_local_case_passes_with_ordered_capture_digests(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            summary = replay_summary(root, scenarios=("super-melee-two-local-players-v1",),
                                     backends=("rd2d",))
            case = summary["cases"][0]
            self.assertTrue(case["passed"], case["errors"])
            self.assertEqual(case["scenario"], "super-melee-two-local-players-v1")
            self.assertEqual(case["backend"], "rd2d")
            self.assertEqual(case["pid"], 47537)
            self.assertEqual(case["window_id"], 12668)
            self.assertEqual(case["driver_status"], 0)
            self.assertEqual([capture["label"] for capture in case["captures"]],
                             ["one", "two"])
            self.assertTrue(all(len(c["sha256"]) == 64 for c in case["captures"]))
            self.assertTrue(summary["overall_passed"])

    def test_rd2d_case_asserts_metal_pin_and_continuing_submits(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            summary = replay_summary(root, scenarios=("super-melee-two-local-players-v1",),
                                     backends=("rd2d",))
            case = summary["cases"][0]
            self.assertTrue(case["passed"], case["errors"] + [case["assertions"]])
            self.assertTrue(case["assertions"]["rd2d_metal_backend"])
            self.assertTrue(case["assertions"]["rd2d_local_pin"])
            self.assertTrue(case["assertions"]["rd2d_first_submit"])
            self.assertTrue(case["assertions"]["rd2d_continuing_submits"])

    def test_durable_teardown_assertion_reads_receipt_fields(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            summary = replay_summary(root, scenarios=("super-melee-two-local-players-v1",),
                                     backends=("rd2d",))
            case = summary["cases"][0]
            self.assertTrue(case["assertions"]["durable_successful_teardown"])
            self.assertTrue(case["assertions"]["trace_terminal_success"])
            self.assertTrue(case["assertions"]["binary_sha_matches_expected"])


class RejectedEvidenceTests(unittest.TestCase):
    def test_mismatched_binary_sha_fails_case_and_overall(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            run = build_run(root / "run-rd2d", sha256="0" * 64)
            summary = replay_summary(root, scenarios=("super-melee-two-local-players-v1",),
                                     backends=("rd2d",), runs={("super-melee-two-local-players-v1", "rd2d"): run})
            case = summary["cases"][0]
            self.assertFalse(case["passed"])
            self.assertFalse(case["assertions"]["binary_sha_matches_expected"])
            self.assertFalse(summary["overall_passed"])

    def test_failed_trace_terminal_reason_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            run = build_run(root / "run-rd2d", trace_terminal="timeout")
            summary = replay_summary(root, scenarios=("super-melee-two-local-players-v1",),
                                     backends=("rd2d",), runs={("super-melee-two-local-players-v1", "rd2d"): run})
            case = summary["cases"][0]
            self.assertFalse(case["passed"])
            self.assertFalse(case["assertions"]["trace_terminal_success"])
            self.assertFalse(summary["overall_passed"])

    def test_missing_capture_file_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            run = build_run(root / "run-rd2d", drop_capture="two")
            summary = replay_summary(root, scenarios=("super-melee-two-local-players-v1",),
                                     backends=("rd2d",), runs={("super-melee-two-local-players-v1", "rd2d"): run})
            case = summary["cases"][0]
            self.assertFalse(case["passed"])
            self.assertFalse(case["assertions"]["ordered_captures_with_sha256"])
            self.assertTrue(any("capture file missing" in error for error in case["errors"]))

    def test_missing_teardown_receipt_fails(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            run = build_run(root / "run-rd2d", drop_teardown=True)
            summary = replay_summary(root, scenarios=("super-melee-two-local-players-v1",),
                                     backends=("rd2d",), runs={("super-melee-two-local-players-v1", "rd2d"): run})
            case = summary["cases"][0]
            self.assertFalse(case["passed"])
            self.assertFalse(case["assertions"]["durable_successful_teardown"])

    def test_driver_nonzero_status_is_preserved_not_passed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            summary = replay_summary(root, scenarios=("super-melee-two-local-players-v1",),
                                     backends=("rd2d",), exit_status=1)
            case = summary["cases"][0]
            self.assertFalse(case["passed"])
            self.assertEqual(summary["failed_cases"], [case["case"]])
            self.assertFalse(summary["overall_passed"])

    def test_incomplete_driver_log_is_preserved_not_passed(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            summary = replay_summary(root, scenarios=("super-melee-two-local-players-v1",),
                                     backends=("rd2d",), completed=False)
            case = summary["cases"][0]
            self.assertFalse(case["passed"])
            self.assertFalse(summary["overall_passed"])

    def test_missing_driver_log_stays_in_aggregate_and_fails_overall(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            log_dir = build_log_dir(root, scenarios=("super-melee-two-local-players-v1",),
                                    backends=("rd2d",))
            summary = REPLAY["replay"](log_dir, SHA256,
                                       scenarios=("super-melee-mutual-loss-v1",))
            # The mutual-loss matrix cell has no driver log at all.
            missing_case = next(case for case in summary["cases"]
                                if case["scenario"] == "super-melee-mutual-loss-v1")
            self.assertFalse(missing_case["passed"])
            self.assertTrue(any("driver log missing" in error
                                for error in missing_case["errors"]))
            self.assertFalse(summary["overall_passed"])

    def test_failed_case_does_not_mask_passing_sibling(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            good = build_run(root / "run-good")
            bad = build_run(root / "run-bad", drop_trace=True)
            summary = replay_summary(
                root, scenarios=("super-melee-two-local-players-v1",
                                 "super-melee-mutual-loss-v1"),
                runs={("super-melee-two-local-players-v1", "rd2d"): good,
                      ("super-melee-mutual-loss-v1", "rd2d"): bad})
            self.assertEqual(summary["passed_cases"],
                             ["super-melee-two-local-players-v1-rd2d"])
            self.assertEqual(summary["failed_cases"],
                             ["super-melee-mutual-loss-v1-rd2d"])
            self.assertFalse(summary["overall_passed"])


if __name__ == "__main__":
    unittest.main()