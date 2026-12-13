#!/usr/bin/env python3
"""Repeat the capture-free player 2 opening pick with Metal sprites off/on/on/off."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import signal
import tempfile


SCRIPTS = Path(__file__).resolve().parent
TRIALS = tuple((f"{index}-sprites-{'on' if enabled else 'off'}", enabled)
               for index, enabled in enumerate((False, True, True, False), 1))


def validate_route(raw):
    if any(step["action"] == "capture" or "fixture" in step["action"]
           for step in json.loads(raw)["steps"]):
        raise ValueError("expected a capture-free, ordinary-input route")


def candidate_digest(binary):
    with binary.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def summarize(run, enabled, digest, deps):
    audit, timing, stalls = deps
    if (run / "binary.sha256").read_text().split(maxsplit=1)[0] != digest:
        raise ValueError(f"{run.name}: candidate digest differs from recorded binary")
    evidence = run / "evidence"
    audit["receipt"](evidence)
    log = audit["backend_log"](run / "uqm.log", "rd2d")
    if ("RD2D_GPU_COMPOSE: enabled" not in log or "RD2D_GPU_SPRITES: failed" in log
            or ("RD2D_GPU_SPRITES: enabled" in log) != enabled):
        raise ValueError(f"{run.name}: unexpected composition or sprite setting")
    events = [json.loads(line) for line in (evidence / "trace.jsonl").read_text().splitlines()]
    bounds = stalls["picker_p2_range"](events)
    return dict(sprites=enabled, summary=timing["summarize"](evidence, (1, 1)),
                picker_sequence=list(bounds), picker=stalls["report"](events, log, sequence_range=bounds))


def replay(directory, binary, deps):
    validate_route((directory / "no-capture.json").read_bytes())
    digest = candidate_digest(binary)
    report = {name: summarize(directory / name, enabled, digest, deps) for name, enabled in TRIALS}
    if json.loads((directory / "summary.json").read_text()) != report:
        raise ValueError("saved picker matrix differs from raw evidence")
    return report


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("binary", type=Path)
    mode = cli.add_mutually_exclusive_group(required=True)
    mode.add_argument("--route", type=Path, help="capture-free two-local-players scenario")
    mode.add_argument("--replay", type=Path, metavar="RUN_DIRECTORY", help="verify a saved matrix without launching")
    args = cli.parse_args()
    binary = args.binary.resolve(strict=True)
    deps = tuple(runpy.run_path(str(SCRIPTS / f"rd2d-melee-{name}.py"))
                 for name in ("audit", "timing", "stalls"))
    if args.replay:
        print(json.dumps(replay(args.replay, binary, deps), indent=2))
        return

    raw = args.route.read_bytes()
    validate_route(raw)
    digest = candidate_digest(binary)
    timing = deps[1]
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, timing["stop"])
    for key in list(os.environ):
        if key.startswith("UQM_") or key == "RUST_LOG":
            del os.environ[key]
    base = SCRIPTS.parent / "tmp/rd2d"
    base.mkdir(parents=True, exist_ok=True)
    out = Path(tempfile.mkdtemp(dir=base, prefix="opening-picker-repeat-"))
    scenario = out / "no-capture.json"
    scenario.write_bytes(raw)
    print(out, flush=True)
    os.environ["UQM_RD2D_GPU_COMPOSE"] = "1"
    results = {}
    for name, enabled in TRIALS:
        if enabled:
            os.environ["UQM_RD2D_GPU_SPRITES"] = "1"
        else:
            os.environ.pop("UQM_RD2D_GPU_SPRITES", None)
        run = out / name
        results[name] = timing["run"](
            run, scenario, "rd2d", "loop", binary=binary,
            summarize_run=lambda _evidence, _counts: summarize(run, enabled, digest, deps))
        staged = out / "summary.pending"
        staged.write_text(json.dumps(results, indent=2) + "\n")
        staged.replace(out / "summary.json")
    print(f"Verified repeated opening picker trials: {out}", flush=True)


if __name__ == "__main__":
    main()
