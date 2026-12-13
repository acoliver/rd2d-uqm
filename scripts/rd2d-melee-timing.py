#!/usr/bin/env python3
"""Play the replacement/rematch or fleet reload route and report capture-free trace pacing."""
import argparse
import hashlib
import json
import math
import os
import shutil
from pathlib import Path
import signal
import statistics
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[1]
SCENARIO = ROOT / "rust/scripts/super-melee-replacement-v1.json"


def stop(_number, _frame):
    raise KeyboardInterrupt


def summarize(evidence, fleet_counts=None):
    with (evidence / "teardown-complete.json").open() as source:
        receipt = json.load(source)
    if receipt["terminal"] != "success" or receipt["process_status"] != 0:
        raise ValueError(f"Unsuccessful teardown: {receipt}")
    with (evidence / "trace.jsonl").open() as source:
        events = [json.loads(line) for line in source]
    if (events[-1].get("terminal_reason") != "success" or
            any(event["kind"] == "capture" for event in events)):
        raise ValueError("Expected an uncaptured, successful timing run")

    def after(index, predicate):
        return next(i for i in range(index + 1, len(events)) if predicate(events[i]))

    def prefix(index, text):
        return after(index, lambda event: event.get("label", "").startswith(text))

    def battle_seed(index):
        return after(index, lambda event: event.get("seed_application", {}).get("domain")
                     == "super_melee_battle")

    def since(start, end):
        return events[end]["elapsed_ms"] - events[start]["elapsed_ms"]

    def pacing(start, end):
        stamps = [event["elapsed_ms"] for event in events[start:end]
                  if event["kind"] == "presentation"]
        gaps = sorted(b - a for a, b in zip(stamps, stamps[1:]))
        return {"samples": len(gaps), "p50_ms": statistics.median(gaps),
                "p95_ms": gaps[math.ceil(len(gaps) * .95) - 1], "max_ms": gaps[-1]}

    start = battle_seed(-1)
    first = prefix(start, "battle_frames_verified:")
    if fleet_counts is not None:
        human, ai = fleet_counts
        fleet = prefix(first, f"state_verified|battle:ships_p1={human}|battle:ships_p2={ai}")
        weapon = prefix(start, "player_input_observed:key=Weapon:intended=1:current=1:pulsed=1")
        release = prefix(weapon, "player_input_observed:key=Weapon:intended=0:current=0:pulsed=0")
        return {
            "seed_to_frame_assertion_ms": since(start, first),
            "picker_weapon_to_frame_assertion_ms": since(weapon, first),
            "combat_present_attempt_intervals": pacing(release, fleet),
        }
    first_loss = prefix(first, "state_reached|battle:ships_p1=1|battle:ships_p2=1")
    reserve_weapon = prefix(first_loss, "player_input_observed:key=Weapon:intended=1:current=1:pulsed=1")
    reserve = prefix(reserve_weapon, "battle_frames_reached:")
    loss = prefix(reserve, "state_reached|battle:ships_p1=0|battle:ships_p2=1")
    setup = prefix(loss, "state_reached|activity=0")
    rematch_start = battle_seed(setup)
    rematch = prefix(rematch_start, "battle_frames_reached:")
    prefix(rematch, "state_verified|battle:ships_p1=2|battle:ships_p2=1")
    return {
        "first_seed_to_frame_assertion_ms": since(start, first),
        "reserve_weapon_to_frame_assertion_ms": since(reserve_weapon, reserve),
        "last_loss_to_setup_activity_ms_includes_script_wait": since(loss, setup),
        "rematch_seed_to_frame_assertion_ms": since(rematch_start, rematch),
        "first_fight_present_attempt_intervals": pacing(first, first_loss),
        "reserve_fight_present_attempt_intervals": pacing(reserve, loss),
    }


def run(work, scenario, backend, diagnostics, fleet_file=None, fleet_counts=None, binary=None,
        *, summarize_run=summarize, content_dir=ROOT / "sc2/content"):
    existing = subprocess.run(["pgrep", "-x", "uqm"], stdout=subprocess.DEVNULL,
                              timeout=5, check=False)
    if existing.returncode != 1:
        raise RuntimeError("Cannot confirm the desktop has no existing UQM process")
    config = work / "config"
    config.mkdir(parents=True)
    if fleet_file is not None:
        (config / "teams").mkdir()
        shutil.copyfile(fleet_file, config / "teams" / fleet_file.name)
    (work / "tmp").mkdir()
    evidence = work / "evidence"
    env = os.environ.copy()
    for key in ("UQM_RD2D", "UQM_MELEE_BATTLE_TRACE", "UQM_RD2D_TIMING", "UQM_LOOP_TIMING"):
        env.pop(key, None)
    if diagnostics == "battle":
        env["UQM_MELEE_BATTLE_TRACE"] = "1"
    if diagnostics == "loop":
        env["UQM_LOOP_TIMING"] = "1"
    env["TMPDIR"] = str(work / "tmp")
    if backend == "rd2d":
        env["UQM_RD2D"] = "1"
        if diagnostics in ("metal", "loop"):
            env["UQM_RD2D_TIMING"] = "1"
    if binary is not None:
        with (work / "binary.sha256").open("w") as digest:
            subprocess.run(["shasum", "-a", "256", str(binary)], stdout=digest, check=True)
    cmd = [str(binary or ROOT / "rust/target/debug/uqm"), "--contentdir", str(content_dir),
           "--configdir", str(work / "config"), "--windowed", "--res=1280x960", "--scale=none",
           "--automation-script", str(scenario), "--automation-output", str(evidence)]
    print(f"{backend}: {work}", flush=True)
    with (work / "uqm.log").open("w") as log:
        child = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=log,
                                 stderr=subprocess.STDOUT, env=env, cwd=ROOT)
        try:
            code = child.wait(timeout=435)
        finally:
            if child.poll() is None:
                child.terminate()
                try:
                    child.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()
    if code:
        raise RuntimeError(f"{backend} exited {code}; see {work / 'uqm.log'}")
    required = ["RD2D_FIRST_SUBMIT"] if backend == "rd2d" else []
    if diagnostics == "battle":
        required.append("UQM_BATTLE_TRACE:")
    if diagnostics == "loop":
        required.append("UQM_LOOP_TIMING: trace_origin_us=")
    if diagnostics in ("metal", "loop") and backend == "rd2d":
        required.append("RD2D_TIMING:")
    with (work / "uqm.log").open() as log:
        for line in log:
            required = [marker for marker in required if not line.startswith(marker)]
            if not required:
                break
    if required:
        raise ValueError(f"{backend} missing log markers: {required}")
    return summarize_run(evidence, fleet_counts)


def candidate(binary):
    """Resolve an explicitly supplied --binary before any run starts (fail fast, no fallback)."""
    resolved = binary.resolve()
    if not resolved.is_file() or not os.access(resolved, os.X_OK):
        raise SystemExit(f"--binary must point to an executable regular file: {binary}")
    return resolved


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def paired_binary_args(parser, binary, digest):
    """--binary and --sha256 are one pair; both are required together when either is given."""
    if (binary is None) != (digest is None):
        parser.error("--binary and --sha256 must be given together")
    if binary is None:
        return None, None
    resolved = candidate(binary)
    actual = sha256(resolved)
    if actual != digest.lower():
        raise SystemExit(f"--sha256 mismatch: {resolved} is {actual}, expected {digest}")
    return resolved, actual


def verify_receipt(work, expected):
    """Fail after a pinned run unless the retained run recorded the expected binary digest."""
    receipt = (work / "binary.sha256").read_text().split(maxsplit=1)
    if receipt[0] != expected:
        raise RuntimeError(f"{work}: binary receipt {receipt[0]} does not match --sha256 {expected}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pairs", type=int, default=1, choices=(1, 2))
    parser.add_argument("--diagnostics", choices=("battle", "metal", "loop"),
                        help="collect battle, Metal, or game-loop diagnostics separately from baseline")
    parser.add_argument("--fleet-files", nargs=2, type=Path, metavar=("SDL", "RD2D"),
                        help="time the fleet reload scenario with one exported team per backend")
    parser.add_argument("--binary", type=Path,
                        help="use this executable instead of rust/target/debug/uqm (requires --sha256)")
    parser.add_argument("--sha256", metavar="DIGEST",
                        help="expected SHA-256 of --binary; every retained receipt must match")
    options = parser.parse_args()
    binary, expected = paired_binary_args(parser, options.binary, options.sha256)
    fleet_files = dict(zip(("sdl", "rd2d"), options.fleet_files or ()))
    if fleet_files:
        if options.diagnostics:
            parser.error("--fleet-files is a separate, uninstrumented pacing run")
        for path in fleet_files.values():
            if path.suffix != ".mle" or not path.is_file():
                parser.error(f"expected a saved fleet file: {path}")
    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGHUP, stop)
    base = ROOT / "tmp/rd2d"
    base.mkdir(parents=True, exist_ok=True)
    prefix = "fleet-timing-" if fleet_files else f"rematch-{options.diagnostics or 'timing'}-"
    out = Path(tempfile.mkdtemp(prefix=prefix, dir=base))
    scenario = out / "unheld-no-capture.json"
    source = SCENARIO.with_name("super-melee-fleet-reload-v1.json") if fleet_files else SCENARIO
    doc = json.loads(source.read_text())
    steps = iter(doc["steps"])
    unheld = []
    for step in steps:
        if step["action"] != "capture":
            unheld.append(step)
        elif fleet_files:
            # Remove the explicit hold attached to each fleet screenshot, not gameplay waits.
            hold = next(steps)
            if hold != {"action": "wait_input_ticks", "count": 60}:
                raise ValueError(f"Expected a screenshot hold after {step['label']}")
    doc["steps"] = unheld
    scenario.write_text(json.dumps(doc, indent=2) + "\n")
    results = {}
    for pair in range(options.pairs):
        backends = ("sdl", "rd2d") if pair == 0 else ("rd2d", "sdl")
        for backend in backends:
            name = f"{backend}-{pair + 1}"
            results[name] = run(out / name, scenario, backend, options.diagnostics,
                                fleet_file=fleet_files.get(backend),
                                fleet_counts=(2, 1) if fleet_files else None, binary=binary)
            if binary is not None:
                verify_receipt(out / name, expected)
            (out / "summary.json").write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
