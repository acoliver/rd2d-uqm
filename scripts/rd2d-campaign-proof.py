#!/usr/bin/env python3
"""Prove the Mars campaign slice on stock SDL and RD2D at --unfiltered.

Runs scripts/rd2d-m1-proof.sh sequentially per backend. The default scenario is
rust/scripts/real-sol-rust-planetside-smoke.json, whose raw pair already
passed; in RD2D its first Orbit screenshot landed one redraw early, so each
backend gets a held derivative that appends one 40-tick wait_input_ticks hold
after the last capture of every consecutive capture group, preserving step
order. Consecutive captures never receive a hold between them.
No fixtures are staged: the script uses only the default (or an explicit
connected-route scenario path) and inherits the harness result per backend.

Boundary: the held derivative is generated for the default scenario only. A
custom scenario (for example a campaign connected route) is validated for
capture-label compatibility with rd2d-m1-proof.sh and run as-is, without the
extra holds. --help, --dry-run, and --self-test validate offline without
launching a game.

The harness owns the wall clock via UQM_PROOF_TIMEOUT and its trap handlers
(cleanup_child in rd2d-m1-proof.sh) reap UQM on SIGTERM/SIGHUP/SIGINT. This
driver therefore never kills the harness itself: on a signal it forwards the
signal to the running harness and waits for its traps to finish cleanup, so
UQM can never be orphaned by an out-of-band kill.
"""
import argparse
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
PROOF = ROOT / "scripts/rd2d-m1-proof.sh"
DEFAULT_SCENARIO = ROOT / "rust/scripts/real-sol-rust-planetside-smoke.json"
BACKENDS = ("sdl", "rd2d")
# Guard above the scenario wall-clock budget so the harness hard stop fires
# after the scenario's own budget is allowed to complete.
TIMEOUT_GUARD_SECONDS = 15
HOLD_TICKS = 40
LABEL_RE = re.compile(r"[a-zA-Z0-9_-]+")
# Inherited diagnostic switches that must not pollute an ordinary visual run.
DIAGNOSTIC_ENV_KEYS = ("UQM_LOOP_TIMING", "UQM_MELEE_BATTLE_TRACE", "UQM_RD2D_TIMING")

ACTIVE_CHILD = None
ACTIVE_SIGNAL = None


def capture_labels(steps):
    return [step["label"] for step in steps if step["action"] == "capture"]


def validate_labels(labels):
    if len(labels) < 3 or len(set(labels)) != len(labels) \
            or any(not LABEL_RE.fullmatch(label) for label in labels):
        raise ValueError("Expected at least three unique, filename-safe capture labels")


def held_derivative(doc):
    """Append one wait_input_ticks hold after the last capture of each group.

    Consecutive captures never receive a hold between them: the hold is only
    appended after the final capture of a consecutive run, so step order is
    preserved and no hold lands directly before a capture it could blur.
    """
    steps = []
    group_has_capture = False

    def flush_group():
        nonlocal group_has_capture
        if group_has_capture:
            steps.append({"action": "wait_input_ticks", "count": HOLD_TICKS})
            group_has_capture = False

    for step in doc["steps"]:
        if step["action"] == "capture":
            steps.append(step)
            group_has_capture = True
            continue
        flush_group()
        steps.append(step)
    flush_group()
    budgets = doc["budgets"]
    budgets["max_input_ticks"] = max(
        budgets["max_input_ticks"] + len([s for s in steps if s["action"] == "wait_input_ticks"]) * HOLD_TICKS,
        sum(step.get("count", 0) for step in steps if step["action"] == "wait_input_ticks") + 1)
    doc["steps"] = steps
    return doc


def load_scenario(path, held):
    doc = json.loads(Path(path).read_text())
    validate_labels(capture_labels(doc["steps"]))
    if held:
        doc = held_derivative(doc)
    return doc


def resolve_timeout(budget_seconds):
    """Return the UQM_PROOF_TIMEOUT value the harness should receive.

    With no environment override the value is the scenario wall-clock budget
    plus a small guard. An explicit UQM_PROOF_TIMEOUT is used exactly as
    given and must be a positive integer.
    """
    raw = os.environ.get("UQM_PROOF_TIMEOUT")
    if raw is None:
        return int(budget_seconds) + TIMEOUT_GUARD_SECONDS
    try:
        seconds = int(raw)
    except ValueError:
        raise ValueError(f"UQM_PROOF_TIMEOUT must be an integer number of seconds: {raw!r}")
    if seconds <= 0:
        raise ValueError(f"UQM_PROOF_TIMEOUT must be a positive integer: {seconds}")
    return seconds


def run_backend(backend, script, work, timeout):
    global ACTIVE_CHILD, ACTIVE_SIGNAL
    env = os.environ.copy()
    for key in DIAGNOSTIC_ENV_KEYS:
        env.pop(key, None)
    env.update(TMPDIR=str(work / "tmp"), UQM_PROOF_TIMEOUT=str(timeout))
    args = ["bash", str(PROOF), "--unfiltered"]
    if backend == "sdl":
        args.append("--sdl")
    args.append(str(script))
    log = work / f"{backend}.log"
    print(f"{backend}: {log}", flush=True)
    with log.open("w") as stream:
        with subprocess.Popen(args, stdout=stream, stderr=subprocess.STDOUT,
                              env=env, stdin=subprocess.DEVNULL) as child:
            ACTIVE_CHILD = child
            ACTIVE_SIGNAL = None
            try:
                # No outer timeout. The harness enforces UQM_PROOF_TIMEOUT and
                # its traps reap UQM; killing the harness from here could skip
                # cleanup and orphan the game.
                code = child.wait()
            except BaseException:
                # On interrupt/exception, forward any already-delivered signal
                # so the harness traps can reap UQM. Never kill it directly.
                if ACTIVE_SIGNAL is not None and child.poll() is None:
                    try:
                        child.send_signal(ACTIVE_SIGNAL)
                    except OSError:
                        pass
                raise
            finally:
                ACTIVE_CHILD = None
                ACTIVE_SIGNAL = None
    return dict(status="pass" if code == 0 else "fail", exit_code=code, log=str(log))


def interrupted(signum, _frame):
    global ACTIVE_SIGNAL
    ACTIVE_SIGNAL = signum
    if ACTIVE_CHILD is not None and ACTIVE_CHILD.poll() is None:
        # Forward the signal to the harness first. Its cleanup_child trap
        # reaps UQM before it exits, which is what unblocks child.wait().
        try:
            ACTIVE_CHILD.send_signal(signum)
        except OSError:
            pass
    raise KeyboardInterrupt(signum)


def self_test():
    """Offline checks of the hold derivation and timeout resolution rules."""
    failures = []

    def check(name, condition):
        if condition:
            print(f"  ok: {name}")
        else:
            failures.append(name)
            print(f"  FAIL: {name}")

    # A single hold lands after the last capture of a consecutive group, not
    # between the first two captures.
    doc = {"budgets": {"max_input_ticks": 100, "max_presentations": 10, "max_wallclock_seconds": 60},
           "steps": [
               {"action": "capture", "label": "a"},
               {"action": "capture", "label": "b"},
               {"action": "capture", "label": "c"},
               {"action": "finish"}]}
    derived = held_derivative(json.loads(json.dumps(doc)))
    actions = [s["action"] for s in derived["steps"]]
    labels = [s.get("label") for s in derived["steps"] if s["action"] == "capture"]
    check("capture order preserved", labels == ["a", "b", "c"])
    # Exactly one hold, immediately after the last capture ('c'), before finish.
    check("one hold total", actions.count("wait_input_ticks") == 1)
    check("hold follows last capture of group",
          actions == ["capture", "capture", "capture", "wait_input_ticks", "finish"])
    check("hold count", derived["steps"][3]["count"] == HOLD_TICKS)

    # Two separate groups get one hold each.
    doc2 = {"budgets": {"max_input_ticks": 100, "max_presentations": 10, "max_wallclock_seconds": 60},
            "steps": [
                {"action": "capture", "label": "a"},
                {"action": "tap", "key": "x"},
                {"action": "capture", "label": "b"},
                {"action": "capture", "label": "c"},
                {"action": "finish"}]}
    d2 = held_derivative(json.loads(json.dumps(doc2)))
    a2 = [s["action"] for s in d2["steps"]]
    check("two groups -> two holds", a2 == ["capture", "wait_input_ticks", "tap",
                                             "capture", "capture", "wait_input_ticks", "finish"])

    # Trailing capture group (no following non-capture step) still gets a hold.
    doc3 = {"budgets": {"max_input_ticks": 100, "max_presentations": 10, "max_wallclock_seconds": 60},
            "steps": [
                {"action": "capture", "label": "a"},
                {"action": "capture", "label": "b"}]}
    d3 = held_derivative(json.loads(json.dumps(doc3)))
    a3 = [s["action"] for s in d3["steps"]]
    check("trailing group gets hold", a3 == ["capture", "capture", "wait_input_ticks"])

    # Timeout: default is budget + guard.
    saved = os.environ.pop("UQM_PROOF_TIMEOUT", None)
    try:
        check("default timeout = budget + guard", resolve_timeout(60) == 60 + TIMEOUT_GUARD_SECONDS)
        check("default timeout budget 600", resolve_timeout(600) == 615)
        os.environ["UQM_PROOF_TIMEOUT"] = "42"
        check("explicit timeout exact", resolve_timeout(600) == 42)
        for bad in ("0", "-5", "abc", ""):
            os.environ["UQM_PROOF_TIMEOUT"] = bad
            try:
                resolve_timeout(60)
                check(f"rejects {bad!r}", False)
            except ValueError:
                check(f"rejects {bad!r}", True)
    finally:
        if saved is None:
            os.environ.pop("UQM_PROOF_TIMEOUT", None)
        else:
            os.environ["UQM_PROOF_TIMEOUT"] = saved

    if failures:
        print(f"self-test: {len(failures)} failure(s): {failures}")
        return 1
    print("self-test: all passed")
    return 0


def main():
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("scenario", nargs="?", type=Path, default=None,
                        help=f"scenario JSON for a connected route "
                             f"(default: {DEFAULT_SCENARIO})")
    parser.add_argument("--dry-run", action="store_true",
                        help="validate the scenario and derived holds without launching UQM")
    parser.add_argument("--self-test", action="store_true",
                        help="run offline self-checks of hold derivation and timeout rules")
    options = parser.parse_args()
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, interrupted)

    if options.self_test:
        return self_test()

    path = options.scenario or DEFAULT_SCENARIO
    if not path.is_file():
        parser.error(f"scenario not found: {path}")
    default_run = options.scenario is None

    doc = json.loads(path.read_text())
    labels = capture_labels(doc["steps"])
    validate_labels(labels)
    timeout = resolve_timeout(doc["budgets"]["max_wallclock_seconds"])

    base = ROOT / "tmp/rd2d"
    base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="campaign-proof-", dir=base))
    (work / "tmp").mkdir()

    if default_run:
        held_path = work / "held.json"
        held_path.write_text(json.dumps(held_derivative(json.loads(path.read_text())), indent=2) + "\n")
        script = held_path
        print(f"held derivative: {held_path}", flush=True)
    else:
        # Custom routes run as-is: the hold pattern was tuned against the
        # default scenario's step sequence and does not generalize blindly.
        script = path
        print(f"scenario: {script} (no derived holds)", flush=True)
    print(f"capture labels: {labels}", flush=True)

    if options.dry_run:
        print(json.dumps({"scenario": str(script), "timeout_seconds": timeout,
                          "labels": labels}, indent=2))
        return 0

    print(work, flush=True)
    results = {}
    for backend in BACKENDS:
        try:
            results[backend] = run_backend(backend, script, work, timeout)
        except RuntimeError as error:
            results[backend] = dict(status="error", exit_code=None, detail=str(error))
        (work / "summary.json").write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(results, indent=2))
    return 0 if all(result["status"] == "pass" for result in results.values()) else 1


if __name__ == "__main__":
    sys.exit(main())