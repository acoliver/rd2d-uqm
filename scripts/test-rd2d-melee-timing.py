#!/usr/bin/env python3
"""Offline tests for the optional --binary/--sha256 pinning in the timing runner."""

import argparse
import contextlib
import hashlib
import io
from pathlib import Path
import runpy
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parent
TIMING = runpy.run_path(str(SCRIPTS / "rd2d-melee-timing.py"))
CANDIDATE = b"candidate"
DIGEST = hashlib.sha256(CANDIDATE).hexdigest()


def executable(root, name="uqm", payload=CANDIDATE):
    path = root / name
    path.write_bytes(payload)
    path.chmod(0o755)
    return path


class FakeChild:
    """Stand-in for the launched game process so run() never touches a window."""

    def __init__(self, command, **_kwargs):
        self.command = [str(argument) for argument in command]

    def wait(self, **_kwargs):
        (Path(self.command[self.command.index("--automation-output") + 1]).parent.parent
         / "uqm.log").write_text("RD2D_FIRST_SUBMIT\n")
        return 0

    def poll(self):
        return 0

    def terminate(self):
        pass

    def kill(self):
        pass


class CandidateTests(unittest.TestCase):
    def test_candidate_requires_an_executable_regular_file(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            binary = executable(root)
            self.assertEqual(TIMING["candidate"](binary), binary.resolve())
            plain = root / "plain"
            plain.write_bytes(CANDIDATE)
            for missing in (root / "absent", plain):
                with self.subTest(missing=missing), self.assertRaises(SystemExit) as raised:
                    TIMING["candidate"](missing)
                self.assertIn("executable regular file", str(raised.exception))


class PairedArgumentTests(unittest.TestCase):
    def setUp(self):
        self.parser = argparse.ArgumentParser()
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.binary = executable(Path(self.directory.name))

    def test_omitting_both_preserves_the_default_binary(self):
        self.assertEqual(TIMING["paired_binary_args"](self.parser, None, None), (None, None))

    def test_half_a_pair_is_rejected(self):
        for binary, digest in ((self.binary, None), (None, DIGEST)):
            stderr = io.StringIO()
            with self.subTest(binary=binary, digest=digest), contextlib.redirect_stderr(stderr):
                with self.assertRaises(SystemExit) as raised:
                    TIMING["paired_binary_args"](self.parser, binary, digest)
            self.assertEqual(raised.exception.code, 2)
            self.assertIn("must be given together", stderr.getvalue())

    def test_a_pinned_pair_validates_the_digest_before_any_run(self):
        resolved, expected = TIMING["paired_binary_args"](self.parser, self.binary, DIGEST)
        self.assertEqual((resolved, expected), (self.binary.resolve(), DIGEST))
        self.assertEqual(TIMING["paired_binary_args"](self.parser, self.binary, DIGEST.upper()),
                         (self.binary.resolve(), DIGEST))
        with self.assertRaises(SystemExit) as raised:
            TIMING["paired_binary_args"](self.parser, self.binary, "0" * 64)
        self.assertIn("--sha256 mismatch", str(raised.exception))


class ReceiptTests(unittest.TestCase):
    def test_receipt_must_record_the_expected_digest(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            (work / "binary.sha256").write_text(DIGEST + "  uqm\n")
            TIMING["verify_receipt"](work, DIGEST)
            with self.assertRaisesRegex(RuntimeError, "does not match --sha256"):
                TIMING["verify_receipt"](work, "0" * 64)


class RunSeamTests(unittest.TestCase):
    def test_run_uses_the_pinned_binary_and_records_a_matching_receipt(self):
        real_subprocess = TIMING["run"].__globals__["subprocess"]
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory) / "run"
            binary = executable(work.parent)
            calls = []

            def fake(command, **kwargs):
                calls.append(command)
                if command[0] == "pgrep":
                    return argparse.Namespace(returncode=1)
                kwargs["stdout"].write(DIGEST + f"  {binary}\n")
                return argparse.Namespace(returncode=0)

            launched = []
            def fake_popen(command, **kwargs):
                launched.append([str(argument) for argument in command])
                child = FakeChild(command, **kwargs)
                kwargs["stdout"].write("RD2D_FIRST_SUBMIT\n")
                return child
            fake_subprocess = argparse.Namespace(
                run=fake, Popen=fake_popen, DEVNULL=real_subprocess.DEVNULL,
                STDOUT=real_subprocess.STDOUT)
            TIMING["run"].__globals__["subprocess"] = fake_subprocess
            try:
                summary = TIMING["run"](work, work / "absent-scenario.json", None,
                                        binary=binary,
                                        summarize_run=lambda _evidence, _counts: "ok")
            finally:
                TIMING["run"].__globals__["subprocess"] = real_subprocess
            self.assertEqual(summary, "ok")
            self.assertEqual(len(launched), 1)
            self.assertEqual(launched[0][0], str(binary))
            self.assertNotIn("rust/target/debug/uqm", launched[0])
            TIMING["verify_receipt"](work, DIGEST)


if __name__ == "__main__":
    unittest.main()