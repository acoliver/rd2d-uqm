#!/usr/bin/env python3
"""Correlate slow presentation-attempt gaps with game-thread timing spans."""
import argparse
import json
from pathlib import Path
import re


ORIGIN = re.compile(r"^UQM_LOOP_TIMING: trace_origin_us=0 threshold_us=(\d+)$", re.M)
SPAN = re.compile(r"^UQM_LOOP_TIMING: stage=(\S+) start_us=(\d+) duration_us=(\d+)$", re.M)
CEL_FIELDS = ("start_us", "duration_us", "image_read_us", "png_decode_us", "install_us", "images")
ZIP_FIELDS = ("zip_entries", "zip_open_index_us", "zip_inflate_validate_us")
FILE_FIELDS = ("file_open_us", "host_open_us", "file_drain_us")
CEL = re.compile(r"UQM_CEL_TIMING: " + " ".join(fr"{key}=(\d+)" for key in CEL_FIELDS)
                 + "(?: " + " ".join(fr"{key}=(\d+)" for key in ZIP_FIELDS)
                 + "(?: " + " ".join(fr"{key}=(\d+)" for key in FILE_FIELDS) + r')?)? path="(.*)"')


def cel_loads(log, threshold_us):
    loads = []
    for line in log.splitlines():
        if not line.startswith("UQM_CEL_TIMING:"):
            continue
        row = CEL.fullmatch(line)
        if row is None:
            raise ValueError(f"invalid cel timing record: {line}")
        *values, path = row.groups()
        load = {key: int(value) for key, value in zip(CEL_FIELDS + ZIP_FIELDS + FILE_FIELDS, values)
                if value is not None}
        load["path"] = path
        if (load["duration_us"] < threshold_us or not load["images"]
                or sum(load[key] for key in CEL_FIELDS[2:5]) > load["duration_us"]):
            raise ValueError(f"invalid cel timing totals: {line}")
        if "zip_entries" in load:
            zip_us = load["zip_open_index_us"] + load["zip_inflate_validate_us"]
            if zip_us > load["image_read_us"] or (zip_us and not load["zip_entries"]):
                raise ValueError(f"invalid cel timing ZIP subtotals: {line}")
            if "file_open_us" in load and (
                load["host_open_us"] + zip_us > load["file_open_us"]
                or load["file_open_us"] + load["file_drain_us"] > load["image_read_us"]
            ):
                raise ValueError(f"invalid cel timing file subtotals: {line}")
        loads.append(load)
    return sorted(loads, key=lambda load: load["start_us"])


def picker_p2_range(events):
    """Find the second picker tap in the two-local-players scenario trace."""
    seeds = [i for i, row in enumerate(events) if row["kind"] == "seed_application"
             and row["seed_application"]["domain"] == "super_melee_battle"]
    if len(seeds) != 1:
        raise ValueError("expected one Super Melee battle seed in the two-player trace")
    press = "player_input_observed:key=Weapon:intended=1:current=1:pulsed=1"
    release = "player_input_observed:key=Weapon:intended=0:current=0:pulsed=0"
    fleet = "state_verified|battle:ships_p1=1|battle:ships_p2=1"
    steps = iter(((press, "first Weapon press"), (release, "first Weapon release"),
                  (press, "second Weapon press"), (release, "second Weapon release"),
                  (fleet, "opening fleet assertion")))
    expected, name = next(steps)
    sequences = []
    for row in events[seeds[0] + 1:]:
        if row["kind"] != "semantic_assertion":
            continue
        label = row.get("label")
        if label == expected:
            sequences.append(row["sequence"])
            if label == fleet:
                return tuple(sequences[2:4])
            expected, name = next(steps)
        elif label == fleet:
            break
    raise ValueError(f"expected {name} in the two-player picker trace")


def reserve_range(events):
    """Use the same reserve-combat bounds as the replacement timing report."""
    steps = iter((
        ("battle_frames_verified:", "opening frame assertion"),
        ("state_reached|battle:ships_p1=1|battle:ships_p2=1", "first ship loss"),
        ("player_input_observed:key=Weapon:intended=1:current=1:pulsed=1", "reserve Weapon press"),
        ("battle_frames_reached:", "reserve frame assertion"),
        ("state_reached|battle:ships_p1=0|battle:ships_p2=1", "last ship loss"),
    ))
    prefix, stage = next(steps)
    start = None
    for event in events:
        if event["kind"] != "semantic_assertion" or not event.get("label", "").startswith(prefix):
            continue
        if stage == "reserve frame assertion":
            start = event["sequence"]
        if stage == "last ship loss":
            return start, event["sequence"]
        prefix, stage = next(steps)
    raise ValueError(f"expected {stage} in the replacement trace")


def report(events, loop_log=None, minimum_ms=100, sequence_range=None):
    if minimum_ms <= 0:
        raise ValueError("minimum gap must be positive")
    if sequence_range is not None and sequence_range[0] >= sequence_range[1]:
        raise ValueError("sequence range must be increasing")
    if not events or events[-1].get("terminal_reason") != "success":
        raise ValueError("expected a completed successful trace")
    if any(event["kind"] == "capture" for event in events):
        raise ValueError("expected a capture-free trace")
    stamps = [event["elapsed_ms"] for event in events]
    if stamps != sorted(stamps):
        raise ValueError("trace clock moved backwards")

    threshold_us = None
    spans = []
    loads = []
    if loop_log is not None:
        origins = ORIGIN.findall(loop_log)
        if len(origins) != 1:
            raise ValueError("expected one loop-timing origin aligned with the trace")
        threshold_us = int(origins[0])
        for stage, start, duration in SPAN.findall(loop_log):
            spans.append((stage, int(start), int(duration)))
        loads = cel_loads(loop_log, threshold_us)

    indices = [i for i, row in enumerate(events) if row["kind"] == "presentation"]
    gaps = []
    for left, right in zip(indices, indices[1:]):
        before, after = events[left], events[right]
        if sequence_range is not None:
            start_seq, end_seq = sequence_range
            if not start_seq <= before["sequence"] < after["sequence"] <= end_seq:
                continue
        gap = after["elapsed_ms"] - before["elapsed_ms"]
        if gap < minimum_ms:
            continue
        start_us, end_us = before["elapsed_ms"] * 1000, after["elapsed_ms"] * 1000
        overlapping = []
        for stage, start, duration in spans:
            overlap = min(end_us, start + duration) - max(start_us, start)
            if overlap > 0:
                overlapping.append(dict(stage=stage, start_us=start, duration_us=duration,
                                        approx_overlap_us=overlap))
        overlapping.sort(key=lambda row: (-row["approx_overlap_us"], row["start_us"], row["stage"]))
        gaps.append(dict(gap_ms=gap, sequence=[before["sequence"], after["sequence"]],
                         attempts=[before["present_seen"], after["present_seen"]],
                         elapsed_ms=[before["elapsed_ms"], after["elapsed_ms"]],
                         intervening_input_ticks=sum(row["kind"] == "input_tick"
                                                     for row in events[left + 1:right]),
                         overlapping_spans=overlapping))
        # Bucket totals span the whole load, so they cannot be clipped by time.
        contained = [load for load in loads if start_us <= load["start_us"]
                     and load["start_us"] + load["duration_us"] <= end_us]
        if contained:
            gaps[-1]["contained_cel_loads"] = contained
    gaps.sort(key=lambda row: -row["gap_ms"])
    return dict(loop_threshold_us=threshold_us, gap_threshold_ms=minimum_ms, gaps=gaps)


def input_phases(events, gaps):
    """Anchor gap endpoints to recorded input ticks, not inferred game frames."""
    pairs = [tuple(gap["sequence"]) for gap in gaps]
    endpoints = {sequence for pair in pairs for sequence in pair}
    endings = {right for _, right in pairs}
    anchors = {}
    following = {}
    pending = []
    tick = None
    ordinal = 0
    for event in events:
        if event["kind"] == "input_tick":
            for sequence, elapsed_ms in pending:
                following[sequence] = (event["sequence"], event["elapsed_ms"] - elapsed_ms)
            pending.clear()
            tick = event
            ordinal = 0
        elif event["kind"] == "presentation":
            ordinal += 1
            sequence = event["sequence"]
            if sequence in endpoints:
                anchors[sequence] = None if tick is None else dict(
                    input_sequence=tick["sequence"], present_ordinal=ordinal,
                    elapsed_since_input_ms=event["elapsed_ms"] - tick["elapsed_ms"],
                )
            if sequence in endings:
                pending.append((sequence, event["elapsed_ms"]))
    phases = {}
    for left, right in pairs:
        sequence, elapsed_ms = following.get(right, (None, None))
        phases[left, right] = dict(before=anchors[left], after=anchors[right],
                                   next_input_sequence=sequence, elapsed_to_next_input_ms=elapsed_ms)
    return phases


def presentation_sources(events, log):
    """Bind opt-in caller tags to the display counter in each trace record."""
    origin = "UQM_PRESENT_SOURCE: trace_origin_us=0"
    checkpoints = ("capture_done", "display_done", "display_restored", "observer_done", "swap_done")
    stages = ("capture_observer", "display_return", "display_restore", "presented_observer",
              "observer_restore")
    pattern = re.compile(r"UQM_PRESENT_SOURCE: attempt=(\d+) source=([a-z_]+) boundary_us=(\d+)"
                         + "(?:" + "".join(fr" {name}_us=(\d+)" for name in checkpoints) + ")?")
    tags = {}
    origins = 0
    for line in log.splitlines():
        if line == origin:
            origins += 1
        elif line.startswith("UQM_PRESENT_SOURCE:"):
            match = pattern.fullmatch(line)
            if match is None:
                raise ValueError(f"invalid presentation source: {line}")
            count, source, boundary_us, *tail = match.groups()
            attempt = int(count)
            if attempt in tags:
                raise ValueError(f"duplicate presentation source for attempt {attempt}")
            tag = dict(attempt=attempt, source=source, boundary_us=int(boundary_us))
            if tail[0] is not None:
                stamps = [tag["boundary_us"], *map(int, tail)]
                if stamps != sorted(stamps):
                    raise ValueError(f"presentation source checkpoints out of order for attempt {attempt}")
                tag["tail_us"] = dict(zip(stages, (b - a for a, b in zip(stamps, stamps[1:]))))
            tags[attempt] = tag
    if origins != 1:
        raise ValueError("expected one presentation source origin aligned with the trace")
    joined = {}
    seen = set()
    for event in events:
        if event["kind"] != "presentation":
            continue
        attempt = event["presentation"]["count"]
        if attempt in seen:
            raise ValueError(f"duplicate trace presentation attempt {attempt}")
        seen.add(attempt)
        if attempt not in tags:
            raise ValueError(f"missing presentation source for attempt {attempt}")
        tag = tags[attempt]
        if tag["boundary_us"] >= (event["elapsed_ms"] + 1) * 1000:
            raise ValueError(f"presentation source for attempt {attempt} occurs after its trace event")
        joined[event["sequence"]] = tag
    if unmatched := tags.keys() - seen:
        raise ValueError(f"presentation source without trace attempt {min(unmatched)}")
    return joined


def union_duration(intervals):
    total = end = 0
    for left, right in sorted(intervals):
        total += max(0, right - max(left, end))
        end = max(end, right)
    return total


def stage_coverage(gap, stages):
    """Measure selected span coverage without counting intersecting intervals twice."""
    start, end = (milliseconds * 1000 for milliseconds in gap["elapsed_ms"])
    intervals = {stage: [] for stage in stages}
    for span in gap["overlapping_spans"]:
        if span["stage"] in intervals:
            left = max(start, span["start_us"])
            right = min(end, span["start_us"] + span["duration_us"])
            intervals[span["stage"]].append((left, right))
    selected = union_duration(interval for spans in intervals.values() for interval in spans)
    return dict(
        stage_overlap_us={stage: union_duration(spans) for stage, spans in intervals.items()},
        selected_overlap_us=selected,
        outside_selected_us=end - start - selected,
    )


def main():
    cli = argparse.ArgumentParser(description=__doc__, epilog=(
        "Overlap is approximate because trace times are in milliseconds. Spans can nest; "
        "do not add overlaps or infer a blocked operation from their absence."))
    cli.add_argument("trace", type=Path, help="capture-free evidence/trace.jsonl")
    cli.add_argument("--loop-log", type=Path, help="uqm.log from the same run with loop timing enabled")
    cli.add_argument("--attribute-stage", action="append", metavar="STAGE",
                     help="include this exact stage in gap coverage; repeat for multiple stages")
    cli.add_argument("--input-phase", action="store_true",
                     help="locate each gap's presentation attempts relative to recorded input ticks")
    cli.add_argument("--present-source", action="store_true",
                     help="join caller tags in the old inline log format from --loop-log")
    cli.add_argument("--present-source-log", type=Path,
                     help="join caller tags from the durable presentation-source.log")
    cli.add_argument("--minimum-ms", type=int, default=100)
    bounds = cli.add_mutually_exclusive_group()
    bounds.add_argument("--sequence-range", type=int, nargs=2, metavar=("START", "END"),
                        help="include only gaps wholly inside these inclusive trace sequence bounds")
    bounds.add_argument("--picker-p2", action="store_true",
                        help="scope to the second Weapon tap in the two-local-players trace")
    bounds.add_argument("--reserve", action="store_true",
                        help="scope to reserve combat in the replacement/rematch trace")
    args = cli.parse_args()
    if args.present_source and args.present_source_log:
        cli.error("choose either --present-source or --present-source-log")
    if (args.attribute_stage or args.present_source) and args.loop_log is None:
        cli.error("--attribute-stage and --present-source require --loop-log")
    with args.trace.open() as source:
        events = [json.loads(line) for line in source]
    sequence_range = picker_p2_range(events) if args.picker_p2 else args.sequence_range
    if args.reserve:
        sequence_range = reserve_range(events)
    log = args.loop_log.read_text() if args.loop_log else None
    result = report(events, log, args.minimum_ms, sequence_range)
    if args.picker_p2:
        result["picker_p2_sequence"] = sequence_range
    if args.reserve:
        result["reserve_sequence"] = sequence_range
    if args.attribute_stage:
        for gap in result["gaps"]:
            gap["selected_stage_coverage"] = stage_coverage(gap, args.attribute_stage)
    if args.input_phase:
        phases = input_phases(events, result["gaps"])
        for gap in result["gaps"]:
            gap["input_phase"] = phases[tuple(gap["sequence"])]
    if args.present_source or args.present_source_log:
        source_log = args.present_source_log.read_text() if args.present_source_log else log
        sources = presentation_sources(events, source_log)
        for gap in result["gaps"]:
            gap["presentation_sources"] = [sources[sequence] for sequence in gap["sequence"]]
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
