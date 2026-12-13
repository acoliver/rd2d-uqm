#!/usr/bin/env python3
"""Time a bounded reserve fight without requiring a particular winner."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import runpy
import signal
import tempfile


SCRIPTS = Path(__file__).resolve().parent
FLEET = "state_verified|battle:ships_p1=1|battle:ships_p2=1"
DEFAULT_TICKS = 360
FLEET_CHECK = {"action": "assert_state", "all": [
    {"key": key, "op": "eq", "value": 1} for key in ("battle:ships_p1", "battle:ships_p2")
]}


def positive_ticks(ticks):
    if type(ticks) is not int or ticks <= 0:
        raise ValueError("reserve sample length must be a positive integer")
    return ticks


def sample_scenario(doc, ticks=DEFAULT_TICKS):
    positive_ticks(ticks)
    steps = doc["steps"]
    position = next(i for i, step in enumerate(steps)
                    if step["action"] == "wait_for_battle_frames" and step["minimum"] == 300)
    entry, until_loss = steps[position + 1:position + 3]
    if entry != FLEET_CHECK or until_loss["action"] != "wait_for_state":
        raise ValueError("expected the reserve fleet check and subsequent wait in the archived route")
    prefix = steps[:position + 2]
    if any(step["action"] == "capture" or "fixture" in step["action"] for step in prefix):
        raise ValueError("expected a capture-free, ordinary-input route")
    return {**doc, "steps": [*prefix, {"action": "wait_input_ticks", "count": ticks}, entry,
                              {"action": "finish"}]}


def sample_ticks(doc):
    ending = doc["steps"][-4:]
    if (len(ending) != 4 or ending[0] != FLEET_CHECK or ending[2] != FLEET_CHECK
            or ending[1].get("action") != "wait_input_ticks" or ending[3] != {"action": "finish"}):
        raise ValueError("expected the reserve sample ending with both fleet checks")
    return positive_ticks(ending[1].get("count"))


def sample_bounds(events, ticks=DEFAULT_TICKS):
    frame = next(i for i, event in enumerate(events)
                 if event.get("label", "").startswith("battle_frames_reached:")
                 and event["label"].endswith(":minimum=300"))
    entry, finish = [event for event in events[frame + 1:] if event.get("label") == FLEET]
    if finish["input_seen"] - entry["input_seen"] < ticks:
        raise ValueError("reserve sample did not cover the requested input ticks")
    first_loss = next(event for event in events[:frame]
                      if event.get("label") == "state_reached|battle:ships_p1=1|battle:ships_p2=1")
    return (first_loss["sequence"], entry["sequence"]), (entry["sequence"], finish["sequence"])


def summarize(run, audit, stalls, ticks=DEFAULT_TICKS, *, require_source=False):
    evidence = run / "evidence"
    audit["receipt"](evidence)
    log = audit["backend_log"](run / "uqm.log", "rd2d")
    events = [json.loads(line) for line in (evidence / "trace.jsonl").read_text().splitlines()]
    source = evidence / "presentation-source.log"
    inline = any(line.startswith("UQM_PRESENT_SOURCE:") for line in log.splitlines())
    if source.exists():
        if inline:
            raise ValueError("found both inline and separate presentation sources")
        stalls["presentation_sources"](events, source.read_text())
    elif inline:
        stalls["presentation_sources"](events, log)
    elif require_source:
        raise ValueError("missing presentation source evidence")
    transition, reserve = sample_bounds(events, ticks)
    return {phase: dict(sequence=bounds, **stalls["report"](events, log, sequence_range=bounds))
            for phase, bounds in (("transition", transition), ("reserve", reserve))}


def replay(directory, binary, audit, stalls, *, require_source=False):
    run = directory / "rd2d"
    with binary.open("rb") as source:
        sha256 = hashlib.file_digest(source, "sha256").hexdigest()
    if (run / "binary.sha256").read_text().split(maxsplit=1)[0] != sha256:
        raise ValueError("candidate digest differs from recorded binary")
    ticks = sample_ticks(json.loads((directory / "scenario.json").read_text()))
    fresh = summarize(run, audit, stalls, ticks, require_source=require_source)
    report = json.loads(json.dumps(fresh))
    if json.loads((directory / "reserve-replay.json").read_text()) != report:
        raise ValueError("saved reserve report differs from raw evidence")
    return report


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("binary", type=Path)
    cli.add_argument("route", type=Path, nargs="?", help="archived capture-free replacement/rematch scenario")
    cli.add_argument("--replay", type=Path, metavar="RUN_DIRECTORY", help="verify a saved sample without launching")
    cli.add_argument("--ticks", type=int, help=f"minimum reserve input ticks (default: {DEFAULT_TICKS})")
    cli.add_argument("--present-source", action="store_true",
                     help="record caller evidence live or require it when replaying")
    args = cli.parse_args()
    if (args.route is None) == (args.replay is None):
        cli.error("provide either a route or --replay RUN_DIRECTORY")
    if args.ticks is not None:
        if args.replay:
            cli.error("--replay reads the tick count from the retained scenario")
        if args.ticks <= 0:
            cli.error("--ticks must be a positive integer")
    ticks = DEFAULT_TICKS if args.ticks is None else args.ticks
    binary = args.binary.resolve(strict=True)
    audit = runpy.run_path(str(SCRIPTS / "rd2d-melee-audit.py"))
    stalls = runpy.run_path(str(SCRIPTS / "rd2d-melee-stalls.py"))
    if args.replay:
        report = replay(args.replay, binary, audit, stalls, require_source=args.present_source)
        print(json.dumps(report, indent=2))
        return
    doc = sample_scenario(json.loads(args.route.read_text()), ticks)
    timing = runpy.run_path(str(SCRIPTS / "rd2d-melee-timing.py"))
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, timing["stop"])
    for key in list(os.environ):
        if key.startswith("UQM_") or key == "RUST_LOG":
            del os.environ[key]
    if args.present_source:
        os.environ["UQM_PRESENT_SOURCE"] = "1"
    out = Path(tempfile.mkdtemp(prefix="reserve-window-", dir=SCRIPTS.parent / "tmp/rd2d"))
    scenario = out / "scenario.json"
    scenario.write_text(json.dumps(doc, indent=2) + "\n")
    run = out / "rd2d"

    report = timing["run"](run, scenario, "rd2d", "loop", binary=binary,
                           summarize_run=lambda _evidence, _counts: summarize(
                               run, audit, stalls, ticks, require_source=args.present_source))
    (out / "reserve-replay.json").write_text(json.dumps(report, indent=2) + "\n")
    print(f"Verified bounded reserve sample: {out}", flush=True)


if __name__ == "__main__":
    main()
