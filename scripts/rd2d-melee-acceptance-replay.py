#!/usr/bin/env python3
"""Replay M2 local-acceptance evidence offline into per-case acceptance JSON.

Inputs are the driver logs under tmp/rd2d/logs/m2-local-acceptance (each with a
'Run directory:' line naming a retained rd2d-m1-proof.sh run) plus status.txt,
which records the authoritative per-case driver exit status. For each case this
reports scenario/backend/PID/window, ordered capture labels with SHA-256,
durable teardown and trace assertions, and (for RD2D) Metal backend, local pin,
and first/continuing submit evidence from the retained stdout.log.

Diagnostic failed and missing cases are preserved in the aggregate and fail the
overall replay rather than being silently treated as passes. No screenshot is
inspected here: visual acceptance stays with the parent, and no held timing is
claimed.
"""

import argparse
import hashlib
import json
import re
import sys
from collections import Counter
from pathlib import Path


EXPECTED_CAPTURE_ORDER_NOTE = "captures follow trace.jsonl order"
STATUS_LINE = re.compile(r"^(\S+)\s+(sdl|rd2d)\s+(\d+)\s*$", re.M)
RUN_DIR = re.compile(r"Run directory:\s+(/\S+)")
UQM_PID = re.compile(r"UQM PID:\s+(\d+)")
WINDOW_ID = re.compile(r"Found window ID:\s+(\d+)")
BINARY_RECEIPT = re.compile(r"^([0-9a-f]{64})\s+(\S+)")
RD2D_INIT_PIN = re.compile(r"^RD2D_INIT:.*\bpin=(\S+)\s*$", re.M)
RD2D_ADAPTER = re.compile(r"^RD2D_ADAPTER:.*\bbackend=(\S+)\b", re.M)
RD2D_PRESENTED = re.compile(r"RD2D: presented=(\d+) submitted=(\d+)")
TEARDOWN_SCHEMA = "uqm-teardown-v1"
TEARDOWN_REQUIRED = {"terminal": "success", "game_status": 0, "process_status": 0,
                     "runtime_finalized": True, "runtime_deactivated": True,
                     "callbacks_quiescent": True, "trace_durable": True}
# The M2 acceptance matrix: ordinary local scenarios on both backends. A case in
# this matrix with no driver log or no passing evidence fails the overall replay.
EXPECTED_SCENARIOS = ("super-melee-two-local-players-v1", "super-melee-mutual-loss-v1",
                      "super-melee-replacement-v1")
EXPECTED_BACKENDS = ("sdl", "rd2d")


def sha256_file(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def parse_status_file(log_dir):
    """Parse status.txt into {(scenario, backend): exit_code}; missing file yields {}."""
    path = log_dir / "status.txt"
    if not path.is_file():
        return {}
    return {(scenario, backend): int(code)
            for scenario, backend, code in STATUS_LINE.findall(path.read_text())}


def parse_driver_log(log_path):
    """Extract the Run directory, PID, window, and completion markers from one driver log."""
    content = log_path.read_text()
    return {
        "run_dir": (match := RUN_DIR.search(content)) and match.group(1),
        "pid": (match := UQM_PID.search(content)) and int(match.group(1)),
        "window_id": (match := WINDOW_ID.search(content)) and int(match.group(1)),
        "driver_completed": "Capture checks passed" in content,
    }


def load_trace(evidence_dir):
    """Load trace.jsonl, returning (events, error). Events keep durable file order."""
    path = evidence_dir / "trace.jsonl"
    if not path.is_file():
        return [], "missing trace.jsonl"
    events = []
    with path.open() as source:
        for line in source:
            if line.strip():
                events.append(json.loads(line))
    return events, None


def rd2d_evidence(run_dir):
    """Collect RD2D init/adapter/submit markers from the retained stdout.log."""
    path = run_dir / "logs" / "stdout.log"
    if not path.is_file():
        return {"error": "missing stdout.log"}
    content = path.read_text()
    submits = [(int(presented), int(submitted))
              for presented, submitted in RD2D_PRESENTED.findall(content)]
    return {
        "pin": (match := RD2D_INIT_PIN.search(content)) and match.group(1),
        "adapter_backend": (match := RD2D_ADAPTER.search(content)) and match.group(1),
        "first_submit": "RD2D_FIRST_SUBMIT: first successful RD submit" in content,
        "continuing_submits": bool(submits) and max(
            submitted for _, submitted in submits) >= 10,
        "present_submit_samples": submits[:3],
    }


def case_identity(log_path):
    """Derive (scenario, backend) from a driver log filename like super-melee-two-local-players-v1-sdl.log."""
    stem = log_path.stem
    if stem.endswith("-rd2d"):
        return stem.removesuffix("-rd2d"), "rd2d"
    if stem.endswith("-sdl"):
        return stem.removesuffix("-sdl"), "sdl"
    raise ValueError(f"driver log name must end in -sdl or -rd2d: {log_path.name}")


def load_case(log_path, statuses):
    """Build the per-case acceptance record for one driver log, never raising on
    missing evidence: absent pieces become errors that keep the case failed."""
    scenario, backend = case_identity(log_path)
    driver = parse_driver_log(log_path)
    key = (scenario, backend)
    case = {
        "case": log_path.stem,
        "scenario": scenario,
        "backend": backend,
        "driver_log": str(log_path),
        "pid": driver["pid"],
        "window_id": driver["window_id"],
        "driver_status": statuses.get(key),
        "driver_completed": driver["driver_completed"],
        "run_dir": driver["run_dir"],
        "captures": [],
        "binary_sha256": None,
        "teardown": None,
        "trace": None,
        "rd2d": None,
        "assertions": {},
        "errors": [],
        "passed": False,
    }
    errors = case["errors"]

    if driver["run_dir"] is None:
        errors.append("driver log has no 'Run directory:' line")
    if case["driver_status"] is None:
        errors.append(f"no status.txt entry for {key[0]} {key[1]}")
    elif case["driver_status"] != 0:
        errors.append(f"driver status.txt exit {case['driver_status']}")
    if not driver["driver_completed"]:
        errors.append("driver log lacks the 'Capture checks passed' completion marker "
                      "(run may be incomplete)")

    run_dir = Path(driver["run_dir"]) if driver["run_dir"] else None
    if run_dir is None or not run_dir.is_dir():
        errors.append(f"run directory missing: {driver['run_dir']}")
        return case

    receipt_path = run_dir / "logs" / "binary.sha256"
    if receipt_path.is_file():
        match = BINARY_RECEIPT.match(receipt_path.read_text().strip())
        case["binary_sha256"] = match and match.group(1)
    if not case["binary_sha256"]:
        errors.append(f"binary receipt missing or malformed: {receipt_path}")

    evidence_dir = run_dir / "evidence"
    events, trace_error = load_trace(evidence_dir)
    if trace_error:
        errors.append(trace_error)
    run_ends = [event for event in events if event.get("kind") == "run_end"]
    terminals = [event.get("terminal_reason") for event in run_ends]
    case["trace"] = {
        "event_kinds": dict(Counter(event.get("kind") for event in events)),
        "run_end_reasons": terminals,
        "semantic_assertion_labels": [event.get("label") for event in events
                                      if event.get("kind") == "semantic_assertion"],
    }
    if terminals != ["success"]:
        errors.append(f"expected one successful run_end in trace, got {terminals!r}")

    teardown_path = evidence_dir / "teardown-complete.json"
    if teardown_path.is_file():
        case["teardown"] = json.loads(teardown_path.read_text())
        if case["teardown"].get("schema") != TEARDOWN_SCHEMA:
            errors.append(f"teardown schema is not {TEARDOWN_SCHEMA}")
    else:
        errors.append("missing teardown-complete.json")

    captures_dir = evidence_dir / "captures"
    for event in events:
        if event.get("kind") != "capture":
            continue
        label = event["label"].rsplit("_gen", 1)[0]
        capture_path = captures_dir / f"{label}.png"
        entry = {"label": label, "sequence": event["sequence"],
                 "generation": event["label"].rsplit("_gen", 1)[-1]}
        if capture_path.is_file():
            entry["sha256"] = sha256_file(capture_path)
        else:
            errors.append(f"capture file missing for label {label}: {capture_path}")
        case["captures"].append(entry)
    if not case["captures"]:
        errors.append("no capture events in trace")

    if case["backend"] == "rd2d":
        case["rd2d"] = rd2d_evidence(run_dir)

    case["passed"] = not errors
    return case


def check_case(case, expected_binary_sha):
    """Evaluate durable assertions for one loaded case; return the updated case."""
    assertions = case["assertions"]
    teardown = case["teardown"] or {}
    assertions["binary_sha_matches_expected"] = (
        case["binary_sha256"] is not None
        and (expected_binary_sha is None or case["binary_sha256"] == expected_binary_sha))
    if expected_binary_sha is not None and case["binary_sha256"] != expected_binary_sha:
        case["errors"].append(
            f"binary receipt {case['binary_sha256']} does not match expected {expected_binary_sha}")
    assertions["durable_successful_teardown"] = (
        teardown.get("schema") == TEARDOWN_SCHEMA
        and all(teardown.get(name) == value for name, value in TEARDOWN_REQUIRED.items()))
    trace = case["trace"] or {}
    assertions["trace_terminal_success"] = trace.get("run_end_reasons") == ["success"]
    assertions["ordered_captures_with_sha256"] = bool(case["captures"]) and all(
        "sha256" in capture for capture in case["captures"])
    if case["backend"] == "rd2d":
        rd2d = case["rd2d"] or {}
        assertions["rd2d_metal_backend"] = rd2d.get("adapter_backend") == "Metal"
        pin = rd2d.get("pin") or ""
        assertions["rd2d_local_pin"] = pin.endswith("+local-patch") or pin.endswith("+local")
        assertions["rd2d_first_submit"] = rd2d.get("first_submit") is True
        assertions["rd2d_continuing_submits"] = rd2d.get("continuing_submits") is True
    case["passed"] = (not case["errors"]
                      and all(assertions.values()))
    return case


def expected_matrix(statuses, logged, scenarios, backends):
    """Expected (scenario, backend) matrix minus what is already logged."""
    return [(scenario, backend)
            for scenario in scenarios for backend in backends
            if (scenario, backend) not in logged]


def replay(log_dir, expected_binary_sha, *, scenarios=EXPECTED_SCENARIOS,
           backends=EXPECTED_BACKENDS):
    """Load, check, and aggregate every driver case under log_dir, failing overall
    if any case is missing, incomplete, or diagnostically failed. The scenarios
    and backends parameters let a caller narrow the acceptance matrix; defaults
    cover the M2 local matrix (two-local, mutual-loss, replacement/rematch)."""
    statuses = parse_status_file(log_dir)
    log_paths = sorted(path for path in log_dir.glob("*.log")
                       if path.stem.endswith(("-sdl", "-rd2d")))
    cases = [check_case(load_case(path, statuses), expected_binary_sha)
             for path in log_paths]
    logged = {(case["scenario"], case["backend"]) for case in cases}

    # A status.txt entry with no driver log, and any matrix cell with neither,
    # are missing cases; they stay in the aggregate and fail the overall replay.
    for scenario, backend in expected_matrix(statuses, logged, scenarios, backends):
        cases.append({
            "case": f"{scenario}-{backend}",
            "scenario": scenario,
            "backend": backend,
            "driver_status": statuses.get((scenario, backend)),
            "errors": [f"driver log missing for {scenario} {backend}"],
            "assertions": {},
            "passed": False,
        })

    passed = [case["case"] for case in cases if case["passed"]]
    return {
        "schema": "rd2d-m2-acceptance-replay-v1",
        "note": EXPECTED_CAPTURE_ORDER_NOTE + "; visual inspection and held timing "
                "are out of scope for this replay",
        "expected_binary_sha256": expected_binary_sha,
        "total_cases": len(cases),
        "passed_cases": passed,
        "failed_cases": [case["case"] for case in cases if not case["passed"]],
        "overall_passed": len(cases) > 0 and len(passed) == len(cases),
        "cases": cases,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log_dir", type=Path,
                        help="directory with driver logs and status.txt (tmp/rd2d/logs/m2-local-acceptance)")
    parser.add_argument("--sha256", metavar="DIGEST",
                        help="expected SHA-256 of the candidate binary; every receipt must match")
    parser.add_argument("--output", type=Path, help="write the aggregate JSON here")
    options = parser.parse_args()

    summary = replay(options.log_dir, options.sha256.lower() if options.sha256 else None)
    text = json.dumps(summary, indent=2) + "\n"
    if options.output:
        options.output.write_text(text)
    print(text, end="")
    return 0 if summary["overall_passed"] else 1


if __name__ == "__main__":
    sys.exit(main())