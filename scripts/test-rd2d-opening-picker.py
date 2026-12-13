#!/usr/bin/env python3
"""Exercise capture-free opening picker matrix verification without launching UQM."""
import hashlib
import json
from pathlib import Path
import runpy
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parent
PICKER = runpy.run_path(str(SCRIPTS / "rd2d-opening-picker.py"))


class OpeningPickerTests(unittest.TestCase):
    def test_complete_matrix_rebuilds_receipt_and_checks_sprite_settings(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            binary = root / "uqm"
            binary.write_bytes(b"candidate")
            digest = hashlib.sha256(binary.read_bytes()).hexdigest()
            (root / "no-capture.json").write_text(json.dumps({"steps": [{"action": "finish"}]}))
            audit = dict(receipt=lambda _: None, backend_log=lambda path, _: path.read_text())
            timing = dict(summarize=lambda _, counts: {"fleet": list(counts)})
            stalls = dict(picker_p2_range=lambda _: (1, 3),
                          report=lambda _, log, sequence_range: {"gaps": [622]})
            deps = (audit, timing, stalls)
            expected = {}
            for index, enabled in enumerate((False, True, True, False), 1):
                name = f"{index}-sprites-{'on' if enabled else 'off'}"
                run = root / name
                evidence = run / "evidence"
                evidence.mkdir(parents=True)
                (evidence / "trace.jsonl").write_text("{}\n")
                (run / "binary.sha256").write_text(digest + "  uqm\n")
                (run / "uqm.log").write_text("RD2D_GPU_COMPOSE: enabled\n" +
                                             ("RD2D_GPU_SPRITES: enabled\n" if enabled else ""))
                expected[name] = dict(sprites=enabled, summary={"fleet": [1, 1]},
                                      picker_sequence=[1, 3], picker={"gaps": [622]})
            saved = root / "summary.json"
            saved.write_text(json.dumps(expected))
            self.assertEqual(PICKER["replay"](root, binary, deps), expected)
            first_log = root / "1-sprites-off/uqm.log"
            original_log = first_log.read_text()
            first_log.write_text(original_log + "RD2D_GPU_SPRITES: enabled\n")
            with self.assertRaisesRegex(ValueError, "sprite setting"):
                PICKER["replay"](root, binary, deps)
            first_log.write_text(original_log)
            saved.write_text("{}")
            with self.assertRaisesRegex(ValueError, "differs from raw evidence"):
                PICKER["replay"](root, binary, deps)
            binary.write_bytes(b"unrelated")
            with self.assertRaisesRegex(ValueError, "candidate digest"):
                PICKER["replay"](root, binary, deps)

    def test_rejects_capture_and_fixture_routes(self):
        for action in ("capture", "battle_fixture"):
            with self.subTest(action=action), self.assertRaisesRegex(ValueError, "capture-free"):
                PICKER["validate_route"](json.dumps({"steps": [{"action": action}]}))


if __name__ == "__main__":
    unittest.main()
