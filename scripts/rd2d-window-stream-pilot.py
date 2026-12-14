#!/usr/bin/env python3
"""Sample the RD/winit UQM window around Super Melee startup, separately from baseline pacing."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import runpy
import signal
import subprocess
import tempfile
import time

SCRIPTS = Path(__file__).resolve().parent
ROOT = SCRIPTS.parent
BASE = ROOT / "tmp/rd2d"


def find_window(child):
    deadline = time.monotonic() + 12
    while child.poll() is None and time.monotonic() < deadline:
        result = subprocess.run([str(BASE / "window-id"), str(child.pid), "1280", "960"],
                                capture_output=True, timeout=4)
        if result.returncode == 0:
            return int(result.stdout)
        if result.returncode != 1:
            raise RuntimeError(f"window finder failed: {result.stderr!r}")
        time.sleep(.1)
    raise RuntimeError(f"no live on-screen window for PID {child.pid}")


def wait_for_combat(child, collector, log):
    prefix = "UQM_BATTLE_TRACE: "
    deadline = time.monotonic() + 100
    with log.open() as source:
        while child.poll() is None and collector.poll() is None and time.monotonic() < deadline:
            cursor = source.tell()
            line = source.readline()
            if not line.endswith("\n"):
                source.seek(cursor)
                time.sleep(.1)
            elif line.startswith(prefix):
                tick = json.loads(line[len(prefix):])
                if tick["kind"] == "tick" and tick["frame"] >= 30:
                    return tick["frame"]
    raise RuntimeError(f"game or sampler stopped before frame 30; see {log.parent}")


def sample_summary(path, pid, window):
    rows = [json.loads(line) for line in path.read_text().splitlines()]
    if len(rows) < 3:
        raise ValueError(f"{path}: incomplete stream")
    start, end = rows[0], rows[-1]
    if (start.get("kind") != "start" or start.get("schema") != "uqm-window-stream-v1"
            or (start.get("pid"), start.get("window_id")) != (pid, window)):
        raise ValueError(f"{path}: stream PID/window differs from the live binding")
    samples = rows[1:-1]
    frames = [row for row in samples if row.get("status") == 0]
    if (any(row.get("kind") != "sample" or row.get("sample") != i
            for i, row in enumerate(samples, 1))
            or end != dict(kind="end", samples=len(samples), complete=len(frames), invalid=0)):
        raise ValueError(f"{path}: incomplete or invalid sample accounting")
    stamps = [row["window_server_ns"] for row in frames]
    if not stamps or stamps[0] <= 0 or any(b <= a for a, b in zip(stamps, stamps[1:])):
        raise ValueError(f"{path}: missing or unordered WindowServer timestamps")
    hashes = [row["bgra_sha256"] for row in frames]
    changed = [stamp for i, stamp in enumerate(stamps) if not i or hashes[i] != hashes[i - 1]]
    if len(changed) < 2:
        raise ValueError(f"{path}: fewer than two distinct successive sampled images")
    return dict(complete=len(frames), sampled_content_states=len(changed),
                max_changed_window_interval_ms=max(b - a for a, b in zip(changed, changed[1:])) / 1e6)


CLOCK_ORIGIN = re.compile(r"^UQM_WINDOW_STREAM_CLOCK: before_ns=(\d+) after_ns=(\d+)$", re.M)


def picker_window_summary(frames, elapsed_ms, log):
    origins = CLOCK_ORIGIN.findall(log)
    if len(origins) != 1:
        raise ValueError("expected one Darwin clock bracket for the game trace origin")
    before, after = map(int, origins[0])
    if not 0 < before <= after or after - before > 1_000_000:
        raise ValueError("invalid or wider than 1 ms Darwin clock bracket")
    press_ms, release_ms = elapsed_ms
    if not 0 <= press_ms < release_ms:
        raise ValueError("expected increasing picker times")
    press = [before + press_ms * 1_000_000, after + (press_ms + 1) * 1_000_000]
    release = [before + release_ms * 1_000_000, after + (release_ms + 1) * 1_000_000]
    if not frames or frames[0]["window_server_ns"] > press[0] or frames[-1]["window_server_ns"] < release[1]:
        raise ValueError("WindowServer samples do not cover the picker tap")
    # Trace timestamps truncate to milliseconds; omit samples that could straddle an edge.
    indices = [i for i, frame in enumerate(frames)
               if press[1] <= frame["window_server_ns"] < release[0]]
    changed = [frames[i]["window_server_ns"] for i in indices
               if i and frames[i]["bgra_sha256"] != frames[i - 1]["bgra_sha256"]]
    return dict(origin_ns=[before, after], press_ns=press, release_ns=release,
                complete_samples=len(indices), changed_samples=len(changed),
                max_changed_interval_ns=max((b - a for a, b in zip(changed, changed[1:])), default=None))


def aligned_summary(run, log, *, picker_gap=False, loop_timing=False):
    stalls = runpy.run_path(str(SCRIPTS / "rd2d-melee-stalls.py"))
    events = [json.loads(line) for line in (run / "evidence/trace.jsonl").read_text().splitlines()]
    stamps = {event["sequence"]: event["elapsed_ms"] for event in events}
    bounds = stalls["picker_p2_range"](events)
    rows = [json.loads(line) for line in (run / "window.jsonl").read_text().splitlines()]
    frames = [row for row in rows if row.get("status") == 0]
    if picker_gap:
        gaps = stalls["report"](events, loop_log=log if loop_timing else None, sequence_range=bounds)["gaps"]
        if not gaps:
            raise ValueError(f"{run}: no picker presentation-attempt gap of at least 100 ms")
        gap = gaps[0]
        result = picker_window_summary(frames, gap["elapsed_ms"], log)
        result["gap_start_ns"] = result.pop("press_ns")
        result["gap_end_ns"] = result.pop("release_ns")
        result["presentation_gap"] = gap
        return result
    return picker_window_summary(frames, tuple(stamps[seq] for seq in bounds), log)


MARKER_PROTOCOL = "UQM_WINDOW_FRAME_MARKER: protocol=1 x=8 y=8 cell=8 columns=8 rows=6"


def decode_marker(value):
    if not isinstance(value, str) or not re.fullmatch(r"d391[0-9a-f]{8}", value):
        return None
    payload = bytes.fromhex(value[4:])
    crc = 0
    for byte in payload[:3]:
        crc ^= byte
        for _ in range(8):
            crc = ((crc << 1) & 255) ^ (7 if crc & 128 else 0)
    if crc == payload[3]:
        return int.from_bytes(payload[:3], "big") or None
    return None


def join_marker_samples(frames, events):
    trace = {}
    for event in events:
        if event["kind"] == "presentation":
            attempt = event["presentation"]["count"]
            if attempt != event["present_seen"] or attempt in trace:
                raise ValueError(f"inconsistent or duplicate trace attempt {attempt}")
            trace[attempt] = event
    joined = []
    previous = 0
    for frame in frames:
        if "marker_hex" not in frame:
            raise ValueError(f"sample {frame['sample']}: missing marker field")
        attempt = decode_marker(frame["marker_hex"])
        row = dict(sample=frame["sample"], window_server_ns=frame["window_server_ns"], attempt=attempt)
        if attempt is not None:
            if attempt not in trace:
                raise ValueError(f"sample {row['sample']}: attempt {attempt} absent from trace")
            if attempt < previous:
                raise ValueError(f"sample {row['sample']}: attempt regressed from {previous} to {attempt}")
            previous = attempt
            row.update(trace_sequence=trace[attempt]["sequence"], trace_elapsed_ms=trace[attempt]["elapsed_ms"])
        joined.append(row)
    return joined


def marker_interval(joined, start_ns, end_ns):
    rows = [row for row in joined if start_ns <= row["window_server_ns"] < end_ns]
    attempts = [row["attempt"] for row in rows if row["attempt"] is not None]
    return dict(complete_samples=len(rows), matched_samples=len(attempts),
                unmatched_samples=len(rows) - len(attempts), attempts=list(dict.fromkeys(attempts)))


def marker_replay(run, log, picker, gap):
    rows = [json.loads(line) for line in (run / "window.jsonl").read_text().splitlines()]
    if log.splitlines().count(MARKER_PROTOCOL) != 1 or rows[0].get("marker_protocol") != 1:
        raise ValueError(f"{run}: collector and game must both use marker protocol 1")
    frames = [row for row in rows if row.get("status") == 0]
    events = [json.loads(line) for line in (run / "evidence/trace.jsonl").read_text().splitlines()]
    joined = join_marker_samples(frames, events)
    overall = marker_interval(joined, joined[0]["window_server_ns"], joined[-1]["window_server_ns"] + 1)
    tap = marker_interval(joined, picker["press_ns"][1], picker["release_ns"][0])
    if len(tap["attempts"]) < 2:
        raise ValueError(f"{run}: fewer than two matched presentation attempts in the picker tap")
    images = []
    for row in joined[255::256]:
        path = Path("marker-images") / f"sample-{row['sample']}.png"
        if not (run / path).is_file():
            raise ValueError(f"{run}: missing review image {path}")
        images.append(dict(path=str(path), **row))
    result = dict(complete_samples=overall["complete_samples"], matched_samples=overall["matched_samples"],
                  unmatched_samples=overall["unmatched_samples"], distinct_attempts=len(overall["attempts"]),
                  picker_tap=tap, review_images=images)
    if gap:
        result["picker_gap"] = marker_interval(joined, gap["gap_start_ns"][1], gap["gap_end_ns"][0])
    return result


def replay(directory, digest, timing, audit, *, picker_gap=False):
    saved = json.loads((directory / "summary.json").read_text())
    # An archived pilot holds an SDL stream next to the RD one; a new pilot holds RD only.
    if set(saved) not in ({"rd2d"}, {"sdl", "rd2d"}):
        raise ValueError(f"{directory}: expected the RD stream, with the archived SDL one at most")
    report = {}
    for backend in sorted(saved, reverse=True):
        run = directory / backend
        binding = json.loads((run / "binding.json").read_text())
        if binding["binary_sha256"] != digest:
            raise ValueError(f"{run}: candidate digest differs from recorded binding")
        evidence = run / "evidence"
        audit["receipt"](evidence)
        log = audit["backend_log"](run / "uqm.log", backend)
        summary = dict(timing=timing["summarize"](evidence, (1, 1)),
                       window=sample_summary(run / "window.jsonl", binding["pid"], binding["window_id"]))
        if binding.get("align_clock"):
            summary["picker_window"] = aligned_summary(run, log)
        if summary != saved[backend]:
            raise ValueError(f"{run}: summary differs from raw traces")
        report[backend] = dict(binding=binding, summary=summary)
        gap = None
        if picker_gap:
            if not binding.get("align_clock"):
                raise ValueError(f"{run}: --picker-gap requires a clock-aligned pilot")
            gap = aligned_summary(run, log, picker_gap=True,
                                  loop_timing=binding.get("loop_timing", False))
            report[backend]["picker_gap"] = gap
        if binding.get("frame_marker"):
            if binding["frame_marker"] != 1 or not binding.get("align_clock"):
                raise ValueError(f"{run}: invalid frame marker binding")
            report[backend]["frame_marker"] = marker_replay(run, log, summary["picker_window"], gap)
    if "sdl" in report:
        sdl, rd2d = (report[backend]["binding"] for backend in ("sdl", "rd2d"))
        for key, name in (("scenario", "scenarios"), ("frame_marker", "marker modes"),
                          ("loop_timing", "loop timing modes")):
            if sdl.get(key) != rd2d.get(key):
                raise ValueError(f"{directory}: SDL and RD2D used different {name}")
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("scenario", type=Path, nargs="?")
    parser.add_argument("--sampler", type=Path, default=BASE / "window-stream")
    parser.add_argument("--align-clock", action="store_true", help="require the opt-in game clock diagnostic")
    parser.add_argument("--frame-marker", action="store_true",
                        help="collect frame markers and review images in a separate pilot")
    parser.add_argument("--loop-timing", action="store_true",
                        help="collect opt-in game-thread spans for the picker-gap replay")
    parser.add_argument("--replay", type=Path, metavar="PILOT_DIRECTORY",
                        help="verify a completed pair without launching the game")
    parser.add_argument("--picker-gap", action="store_true",
                        help="on replay, count window samples inside the longest picker attempt gap")
    args = parser.parse_args()
    if (args.scenario is None) == (args.replay is None):
        parser.error("provide either a scenario or --replay PILOT_DIRECTORY")
    if args.picker_gap and not args.replay:
        parser.error("--picker-gap requires --replay")
    if args.frame_marker and (args.replay or not args.align_clock):
        parser.error("--frame-marker requires a live --align-clock run")
    if args.loop_timing and (args.replay or not args.align_clock):
        parser.error("--loop-timing requires a live --align-clock run")
    binary = args.binary.resolve(strict=True)
    with binary.open("rb") as source:
        digest = hashlib.file_digest(source, "sha256").hexdigest()
    timing = runpy.run_path(str(SCRIPTS / "rd2d-melee-timing.py"))
    audit = runpy.run_path(str(SCRIPTS / "rd2d-melee-audit.py"))
    if args.replay:
        print(json.dumps(replay(args.replay, digest, timing, audit, picker_gap=args.picker_gap), indent=2))
        return
    scenario, sampler = (p.resolve(strict=True) for p in (args.scenario, args.sampler))
    if any(step["action"] == "capture" or "fixture" in step["action"]
           for step in json.loads(scenario.read_text())["steps"]):
        parser.error("expected an ordinary-input scenario without game captures")
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, timing["stop"])
    prefix = "window-stream-marker-" if args.frame_marker else "window-stream-pilot-"
    output = Path(tempfile.mkdtemp(prefix=prefix, dir=BASE))
    print(output, flush=True)
    results = {}
    for backend in ("rd2d",):
        if subprocess.run(["pgrep", "-x", "uqm"], stdout=subprocess.DEVNULL).returncode != 1:
            raise RuntimeError("cannot confirm the desktop has no existing UQM process")
        run = output / backend
        config, temp, evidence = (run / name for name in ("config", "tmp", "evidence"))
        config.mkdir(parents=True)
        temp.mkdir()
        env = {k: v for k, v in os.environ.items() if not k.startswith("UQM_") and k != "RUST_LOG"}
        env["TMPDIR"] = str(temp)
        env["UQM_MELEE_BATTLE_TRACE"] = "1"
        if args.align_clock:
            env["UQM_WINDOW_STREAM_CLOCK"] = "1"
        if args.frame_marker:
            env["UQM_WINDOW_FRAME_MARKER"] = "1"
        if args.loop_timing:
            env["UQM_LOOP_TIMING"] = "1"
        env.update(UQM_RD2D_GPU_COMPOSE="1")
        command = [str(binary), "--contentdir", str(ROOT / "sc2/content"), "--configdir", str(config),
                   "--windowed", "--res=1280x960", "--scale=none", "--automation-script", str(scenario),
                   "--automation-output", str(evidence)]
        stream = run / "window.jsonl"
        with (run / "uqm.log").open("w") as log:
            child = subprocess.Popen(command, cwd=ROOT, env=env, stdin=subprocess.DEVNULL,
                                     stdout=log, stderr=subprocess.STDOUT)
            try:
                window = find_window(child)
                binding = dict(pid=child.pid, window_id=window, binary_sha256=digest,
                               scenario=str(scenario), align_clock=args.align_clock)
                if args.frame_marker:
                    binding["frame_marker"] = 1
                if args.loop_timing:
                    binding["loop_timing"] = True
                binding_path = run / "binding.json"
                binding_path.write_text(json.dumps(binding) + "\n")
                with stream.open("w") as samples, (run / "window.log").open("w") as errors:
                    collect = [str(sampler), str(child.pid), str(window), "110"]
                    if args.frame_marker:
                        marker_images = run / "marker-images"
                        marker_images.mkdir()
                        collect.append(str(marker_images))
                    collector = subprocess.Popen(collect,
                                                 stdout=samples, stderr=errors)
                    try:
                        binding["stop_at_battle_frame"] = wait_for_combat(child, collector, run / "uqm.log")
                        binding_path.write_text(json.dumps(binding) + "\n")
                        collector.send_signal(signal.SIGINT)
                        if collector.wait(timeout=10) != 0:
                            raise RuntimeError(f"{backend}: sampler exited {collector.returncode}")
                    finally:
                        if collector.poll() is None:
                            collector.kill()
                            collector.wait()
                if child.wait(timeout=45) != 0:
                    raise RuntimeError(f"{backend}: UQM exited {child.returncode}")
            finally:
                if child.poll() is None:
                    child.terminate()
                    try:
                        child.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        child.kill()
                        child.wait()
        audit["receipt"](evidence)
        log = audit["backend_log"](run / "uqm.log")
        results[backend] = dict(timing=timing["summarize"](evidence, (1, 1)),
                                window=sample_summary(stream, child.pid, window))
        if args.align_clock:
            results[backend]["picker_window"] = aligned_summary(run, log)
        (output / "summary.json").write_text(json.dumps(results, indent=2) + "\n")
        print(backend, json.dumps(results[backend]), flush=True)


if __name__ == "__main__":
    main()
