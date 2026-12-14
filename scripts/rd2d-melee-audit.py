#!/usr/bin/env python3
"""Audit paired Super Melee activation artifacts and optional capture-free pacing."""
import argparse
import json
from pathlib import Path
import re
import runpy

SCRIPTS = Path(__file__).resolve().parent
LABELS = ("ship-setup", "ship-in-combat", "ship-after-special")
PNG = b"\x89PNG\r\n\x1a\n"
TIMING_DIAGNOSTICS = ("UQM_BATTLE_TRACE:", "UQM_PRIMARY_LINKED:", "UQM_LOOP_TIMING:", "RD2D_TIMING:")


def require(condition, path, message):
    if not condition:
        raise ValueError(f"{path}: {message}")


def candidate_digest(path):
    row = re.fullmatch(r"([0-9a-f]{64})  .+\n?", path.read_text())
    require(row, path, "invalid candidate SHA-256 receipt")
    return row[1]


def receipt(evidence):
    path = evidence / "teardown-complete.json"
    status = json.loads(path.read_text())
    require(status["schema"] == "uqm-teardown-v1" and status["terminal"] == "success"
            and status["game_status"] == status["process_status"] == 0
            and all(status[k] is True for k in (
                "runtime_finalized", "runtime_deactivated", "callbacks_quiescent", "trace_durable")),
            path, "teardown did not complete successfully")


def backend_log(path, backend="rd2d"):
    """Require RD submission evidence. `backend="sdl"` only reads archived SDL logs."""
    text = path.read_text()
    require(("RD2D_FIRST_SUBMIT:" in text) == (backend == "rd2d"), path,
            f"submission marker does not match {backend}")
    if backend == "rd2d":
        require(re.search(r"^RD2D_ADAPTER: .*\bbackend=Metal\b", text, re.M), path,
                "no Metal adapter marker")
    return text


def held_artifacts(run, case_log, backend):
    evidence = run / "evidence"
    receipt(evidence)
    result_path = run / "result.txt"
    result = result_path.read_text()
    binding = re.search(r"^UQM PID: (\d+)\nWindow ID: (\d+)$", result, re.M)
    require(binding and f"\nBackend: {backend}\nExit Code: 0\n" in result, result_path,
            "missing window identity or successful backend result")
    pid, window = binding.groups()
    harness = case_log.read_text()
    require(all(f"{line}\n" in harness for line in (
        f"Run directory: {run}", f"UQM PID: {pid}", f"Found window ID: {window}")),
        case_log, "run or PID/window identity does not match the harness log")
    captures = re.findall(r"Checkpoint ([\w-]+) detected, capturing OS screenshot \(window (\d+)\)", harness)
    require(captures == [(label, window) for label in LABELS], case_log,
            "OS captures are out of order or bound to the wrong window")
    trace_path = evidence / "trace.jsonl"
    with trace_path.open() as stream:
        trace = [json.loads(line) for line in stream]
    require(trace and trace[-1]["kind"] == "run_end" and trace[-1]["terminal_reason"] == "success",
            trace_path, "trace did not finish successfully")
    labels = [e["label"].rsplit("_gen", 1)[0] for e in trace if e["kind"] == "capture"]
    require(labels == list(LABELS), trace_path, "capture labels do not match the proof scenario")
    shots = [evidence / f"{label}.os.png" for label in LABELS]
    require(set(shots) == set(evidence.glob("*.os.png")), evidence, "OS screenshot set differs")
    for shot in shots:
        with shot.open("rb") as stream:
            require(stream.read(len(PNG)) == PNG, shot, "invalid PNG signature")
    return dict(run=str(run), pid=int(pid), window=int(window), screenshots=list(map(str, shots)))


def audit(ship, proof, timing=None, candidate=None):
    expected_digest = candidate_digest(candidate) if candidate is not None else None
    activation = runpy.run_path(str(SCRIPTS / "rd2d-melee-ship-proof.py"))["activations"]
    summaries = json.loads((proof / "summary.json").read_text())
    if timing:
        pacing = runpy.run_path(str(SCRIPTS / "rd2d-melee-timing.py"))["summarize"]
        timing_summaries = json.loads((timing / "summary.json").read_text())
    result = {}
    # Archived proofs hold an SDL case next to the RD one; a new proof holds RD only.
    for backend in [name for name in ("sdl", "rd2d") if f"{ship}-{name}" in summaries]:
        case = f"{ship}-{backend}"
        reported = summaries[case]
        run = Path(reported["run"])
        record = held_artifacts(run, proof / f"{case}.log", backend)
        if expected_digest is not None:
            digest_path = run / "logs/binary.sha256"
            require(candidate_digest(digest_path) == expected_digest, digest_path,
                    "held binary differs from the candidate build")
            record["binary_sha256"] = expected_digest
        observed = activation(backend_log(run / "logs/stdout.log", backend).splitlines(), ship)
        require(observed == {k: v for k, v in reported.items() if k != "run"}, run,
                "raw activation differs from the stored summary")
        record.update(observed)
        if timing:
            folder = timing / case
            evidence = folder / "evidence"
            receipt(evidence)
            log = backend_log(folder / "uqm.log", backend)
            if expected_digest is not None:
                digest_path = folder / "binary.sha256"
                require(candidate_digest(digest_path) == expected_digest, digest_path,
                        "timing binary differs from the candidate build")
            require(not any(marker in log for marker in TIMING_DIAGNOSTICS)
                    and not any(evidence.rglob("*.png")), folder,
                    "timing run contains battle diagnostics or screenshots")
            raw = pacing(evidence, fleet_counts=(1, 1))
            require(raw == timing_summaries[case], folder, "raw pacing differs from the stored summary")
            record["pacing"] = raw
        result[backend] = record
    require("rd2d" in result, proof, "the proof holds no RD case")
    return result


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("ship")
    cli.add_argument("proof", type=Path)
    cli.add_argument("--timing", type=Path)
    cli.add_argument("--candidate", type=Path, help="require the build's SHA-256 receipt in every run")
    args = cli.parse_args()
    print(json.dumps(audit(args.ship, args.proof, args.timing, args.candidate), indent=2))
