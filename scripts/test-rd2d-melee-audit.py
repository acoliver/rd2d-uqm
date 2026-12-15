#!/usr/bin/env python3
"""Exercise the RD log audit and its read-only access to archived SDL logs."""
from pathlib import Path
import runpy
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parent
AUDIT = runpy.run_path(str(SCRIPTS / "rd2d-melee-audit.py"))

RD_LOG = "RD2D_ADAPTER: name=Apple backend=Metal\nRD2D_FIRST_SUBMIT: frame=1\n"
SDL_LOG = "RUST_GFX_INIT: Success\n"


class BackendLogTests(unittest.TestCase):
    def read(self, text, backend=None):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "uqm.log"
            path.write_text(text)
            if backend is None:
                return AUDIT["backend_log"](path)
            return AUDIT["backend_log"](path, backend)

    def test_a_new_run_must_show_rd_submission_on_metal(self):
        self.assertEqual(self.read(RD_LOG), RD_LOG)
        with self.assertRaisesRegex(ValueError, "submission marker"):
            self.read(SDL_LOG)
        with self.assertRaisesRegex(ValueError, "Metal adapter"):
            self.read("RD2D_FIRST_SUBMIT: frame=1\n")

    def test_an_archived_sdl_log_is_read_as_sdl_and_never_as_rd(self):
        self.assertEqual(self.read(SDL_LOG, "sdl"), SDL_LOG)
        with self.assertRaisesRegex(ValueError, "submission marker"):
            self.read(RD_LOG, "sdl")


if __name__ == "__main__":
    unittest.main()
