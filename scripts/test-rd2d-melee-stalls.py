#!/usr/bin/env python3
"""Offline tests for correlating presentation gaps with diagnostic spans."""
import json
import runpy
import tempfile
import unittest
from pathlib import Path


STALLS = runpy.run_path(str(Path(__file__).with_name("rd2d-melee-stalls.py")))
REPORT = STALLS["report"]
ORIGIN = "UQM_LOOP_TIMING: trace_origin_us=0 threshold_us=100000"


def event(sequence, kind, elapsed_ms, present_seen=0, **fields):
    return dict(sequence=sequence, kind=kind, elapsed_ms=elapsed_ms,
                present_seen=present_seen, **fields)


def span(stage, start_us, duration_us):
    return f"UQM_LOOP_TIMING: stage={stage} start_us={start_us} duration_us={duration_us}"


class StallReportTests(unittest.TestCase):
    def setUp(self):
        self.events = [
            event(1, "presentation", 100, 1),
            event(2, "input_tick", 101, 1),
            event(3, "input_tick", 200, 1),
            event(4, "presentation", 350, 2),
            event(5, "presentation", 440, 3),
            event(6, "presentation", 900, 4),
            event(7, "run_end", 901, 4, terminal_reason="success"),
        ]

    def test_baseline_sorts_gaps_and_counts_only_intervening_input(self):
        report = REPORT(self.events)
        self.assertIsNone(report["loop_threshold_us"])
        self.assertEqual([gap["gap_ms"] for gap in report["gaps"]], [460, 250])
        later, earlier = report["gaps"]
        self.assertEqual(later["intervening_input_ticks"], 0)
        self.assertEqual(earlier["intervening_input_ticks"], 2)
        self.assertEqual(earlier["sequence"], [1, 4])
        self.assertEqual(earlier["attempts"], [1, 2])
        self.assertEqual(earlier["elapsed_ms"], [100, 350])
        self.assertEqual(earlier["overlapping_spans"], [])
        self.assertEqual(len(REPORT(self.events, minimum_ms=250)["gaps"]), 2)
        self.assertEqual(len(REPORT(self.events, minimum_ms=251)["gaps"]), 1)

    def test_presentation_sources_join_by_display_count_not_trace_counter(self):
        events = [event(1, "presentation", 100, 10, presentation={"count": 12}),
                  event(2, "presentation", 103, 11, presentation={"count": 13})]
        origin = "UQM_PRESENT_SOURCE: trace_origin_us=0"
        first = "UQM_PRESENT_SOURCE: attempt=12 source=pacing_flush boundary_us=100999"
        second = "UQM_PRESENT_SOURCE: attempt=13 source=input_loop_complete boundary_us=103000"
        parse = STALLS["presentation_sources"]
        log = chr(10).join((origin, first, second))
        self.assertEqual(parse(events, log), {
            1: dict(attempt=12, source="pacing_flush", boundary_us=100999),
            2: dict(attempt=13, source="input_loop_complete", boundary_us=103000),
        })
        for invalid, message in ((log.replace(origin, ""), "one presentation source origin"),
                                 (log.replace(first, ""), "missing presentation source"),
                                 (log + chr(10) + first, "duplicate presentation source"),
                                 (log + chr(10) + first.replace("attempt=12", "attempt=14"),
                                  "source without trace attempt 14"),
                                 (log.replace("100999", "101000"), "after its trace event")):
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                parse(events, invalid)
        duplicate = event(3, "presentation", 104, 12, presentation={"count": 13})
        with self.assertRaisesRegex(ValueError, "duplicate trace presentation attempt 13"):
            parse([*events, duplicate], log)

    def test_presentation_tail_is_split_and_validated_on_replay(self):
        events = [event(1, "presentation", 100, 10, presentation={"count": 12})]
        log = chr(10).join(("UQM_PRESENT_SOURCE: trace_origin_us=0",
                            "UQM_PRESENT_SOURCE: attempt=12 source=pacing_flush boundary_us=100990 "
                            "capture_done_us=101100 display_done_us=141100 display_restored_us=141200 "
                            "observer_done_us=201200 swap_done_us=201220"))
        parse = STALLS["presentation_sources"]
        self.assertEqual(parse(events, log)[1]["tail_us"], {
            "capture_observer": 110,
            "display_return": 40000,
            "display_restore": 100,
            "presented_observer": 60000,
            "observer_restore": 20,
        })
        for invalid, message in (
            (log.replace("display_done_us=141100", "display_done_us=101099"), "out of order"),
            (log.replace("swap_done_us=201220", ""), "invalid presentation source"),
        ):
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                parse(events, invalid)


    def test_input_phase_distinguishes_a_gap_inside_one_tick_from_a_gap_crossing_ticks(self):
        events = [
            event(1, "input_tick", 10),
            event(2, "presentation", 17, 1),
            event(3, "semantic_assertion", 18),
            event(4, "presentation", 117, 2),
            event(5, "input_tick", 119),
            event(6, "presentation", 220, 3),
            event(7, "run_end", 221, terminal_reason="success"),
        ]
        phase = STALLS["input_phases"](events, REPORT(events)["gaps"])
        self.assertEqual(phase[(2, 4)], dict(
            before=dict(input_sequence=1, present_ordinal=1, elapsed_since_input_ms=7),
            after=dict(input_sequence=1, present_ordinal=2, elapsed_since_input_ms=107),
            next_input_sequence=5, elapsed_to_next_input_ms=2,
        ))
        self.assertEqual(phase[(4, 6)], dict(
            before=dict(input_sequence=1, present_ordinal=2, elapsed_since_input_ms=107),
            after=dict(input_sequence=5, present_ordinal=1, elapsed_since_input_ms=101),
            next_input_sequence=None, elapsed_to_next_input_ms=None,
        ))

    def test_input_phase_leaves_an_unobserved_input_anchor_unknown(self):
        events = [
            event(1, "presentation", 1, 1),
            event(2, "presentation", 101, 2),
            event(3, "input_tick", 101),
            event(4, "run_end", 102, terminal_reason="success"),
        ]
        phase = STALLS["input_phases"](events, REPORT(events)["gaps"])
        self.assertEqual(phase[(1, 2)], dict(
            before=None, after=None, next_input_sequence=3, elapsed_to_next_input_ms=0,
        ))

    def test_sequence_range_excludes_gaps_crossing_either_edge(self):
        [gap] = REPORT(self.events, sequence_range=(1, 5))["gaps"]
        self.assertEqual(gap["sequence"], [1, 4])
        self.assertEqual(REPORT(self.events, sequence_range=(2, 5))["gaps"], [])
        [gap] = REPORT(self.events, sequence_range=(5, 6))["gaps"]
        self.assertEqual(gap["sequence"], [5, 6])
        with self.assertRaisesRegex(ValueError, "range must be increasing"):
            REPORT(self.events, sequence_range=(6, 5))

    def test_nested_spans_are_clipped_and_reported_separately(self):
        log = "\n".join([
            ORIGIN,
            span("ends_at_left_edge", 0, 100000),
            span("inner", 120000, 180000),
            span("outer", 50000, 350000),
            span("starts_at_right_edge", 350000, 100000),
        ])
        report = REPORT(self.events, log)
        self.assertEqual(report["loop_threshold_us"], 100000)
        self.assertEqual(report["gaps"][1]["overlapping_spans"], [
            dict(stage="outer", start_us=50000, duration_us=350000, approx_overlap_us=250000),
            dict(stage="inner", start_us=120000, duration_us=180000, approx_overlap_us=180000),
        ])
        self.assertEqual(report["gaps"][0]["overlapping_spans"][0]["approx_overlap_us"], 10000)

    def test_selected_stage_coverage_does_not_double_count_nested_or_repeated_spans(self):
        log = "\n".join([
            ORIGIN,
            span("input.frame", 0, 1000000),
            span("sound", 80000, 120000),
            span("spawn", 190000, 100000),
            span("spawn", 200000, 105000),
            span("lookup", 201000, 100000),
        ])
        [gap] = REPORT(self.events, log, sequence_range=(1, 4))["gaps"]
        coverage = STALLS["stage_coverage"](gap, ["sound", "spawn", "lookup", "music"])
        self.assertEqual(coverage, dict(
            stage_overlap_us={"sound": 100000, "spawn": 115000, "lookup": 100000, "music": 0},
            selected_overlap_us=205000, outside_selected_us=45000,
        ))

    def test_selected_stage_coverage_keeps_the_hole_between_disjoint_intervals(self):
        log = "\n".join([
            ORIGIN,
            span("simulation", 0, 210000),
            span("pacing", 300000, 120000),
        ])
        [gap] = REPORT(self.events, log, sequence_range=(1, 4))["gaps"]
        coverage = STALLS["stage_coverage"](gap, ["simulation", "pacing"])
        self.assertEqual(coverage["selected_overlap_us"], 160000)
        self.assertEqual(coverage["outside_selected_us"], 90000)

    def test_cel_buckets_are_reported_only_for_wholly_contained_loads(self):
        def cel(start, read=70000):
            return (f'UQM_CEL_TIMING: start_us={start} duration_us=120000 image_read_us={read} '
                    'png_decode_us=40000 install_us=5000 images=4 path="ship image.ani"')

        log = "\n".join((ORIGIN, cel(90000), cel(220000), cel(260000)))
        [load] = REPORT(self.events, log)["gaps"][1]["contained_cel_loads"]
        self.assertEqual(load, dict(start_us=220000, duration_us=120000, image_read_us=70000,
                                    png_decode_us=40000, install_us=5000, images=4,
                                    path="ship image.ani"))
        with self.assertRaisesRegex(ValueError, "invalid cel timing"):
            REPORT(self.events, "\n".join((ORIGIN, cel(220000, read=90000))))

    def test_cel_zip_subtotals_do_not_count_toward_outer_totals_twice(self):
        record = ('UQM_CEL_TIMING: start_us=220000 duration_us=120000 image_read_us=70000 '
                  'png_decode_us=40000 install_us=5000 images=4 zip_entries=4 '
                  'zip_open_index_us=55000 zip_inflate_validate_us=5000 path="ship.ani"')
        [row] = REPORT(self.events, ORIGIN + "\n" + record)["gaps"][1]["contained_cel_loads"]
        self.assertEqual(row["zip_entries"], 4)
        self.assertEqual(row["zip_open_index_us"], 55000)
        self.assertEqual(row["zip_inflate_validate_us"], 5000)
        for invalid in (record.replace("55000", "66000"), record.replace("zip_entries=4", "zip_entries=0")):
            with self.assertRaisesRegex(ValueError, "invalid cel timing"):
                REPORT(self.events, ORIGIN + "\n" + invalid)

    def test_cel_open_and_drain_preserve_nested_host_and_zip_timings(self):
        record = ('UQM_CEL_TIMING: start_us=220000 duration_us=120000 image_read_us=70000 '
                  'png_decode_us=40000 install_us=5000 images=4 zip_entries=1 '
                  'zip_open_index_us=12000 zip_inflate_validate_us=4000 '
                  'file_open_us=60000 host_open_us=42000 file_drain_us=8000 path="ship.ani"')
        [row] = STALLS["cel_loads"](record, 100000)
        self.assertEqual((row["file_open_us"], row["host_open_us"], row["file_drain_us"]),
                         (60000, 42000, 8000))
        for invalid in (record.replace("8000 path", "16000 path"),
                        record.replace("42000", "45000"),
                        record.replace("host_open_us=42000 ", "")):
            with self.subTest(record=invalid), self.assertRaisesRegex(ValueError, "cel timing"):
                STALLS["cel_loads"](invalid, 100000)

    def test_rejects_incomplete_captured_or_backwards_trace(self):
        for events, message in [
            (self.events[:-1], "successful trace"),
            ([*self.events[:1], event(2, "capture", 101), *self.events[2:]], "capture-free"),
            ([self.events[1], self.events[0], *self.events[2:]], "backwards"),
        ]:
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                REPORT(events)

    def test_rejects_missing_shifted_or_duplicate_origin(self):
        for log in ("", ORIGIN.replace("=0", "=10"), f"{ORIGIN}\n{ORIGIN}"):
            with self.subTest(log=log), self.assertRaisesRegex(ValueError, "one loop-timing origin"):
                REPORT(self.events, log)


class PickerPhaseTests(unittest.TestCase):
    def setUp(self):
        def semantic(seq, stamp, label):
            return event(seq, "semantic_assertion", stamp, label=label)

        press = "player_input_observed:key=Weapon:intended=1:current=1:pulsed=1"
        release = "player_input_observed:key=Weapon:intended=0:current=0:pulsed=0"
        self.rows = [
            semantic(1, 1, press),
            event(2, "seed_application", 2, seed_application={"domain": "super_melee_battle"}),
            semantic(3, 3, press), semantic(4, 4, press), semantic(5, 5, release),
            semantic(6, 6, press),
            event(7, "presentation", 7, 1), event(8, "presentation", 665, 2),
            event(9, "input_tick", 666),
            semantic(10, 667, press), semantic(11, 668, release),
            semantic(12, 669, "state_verified|battle:ships_p1=1|battle:ships_p2=1"),
            semantic(13, 670, press), semantic(14, 671, release),
            event(15, "run_end", 700, terminal_reason="success"),
        ]

    def test_p2_uses_first_pulse_after_p1_releases(self):
        bounds = STALLS["picker_p2_range"](self.rows)
        self.assertEqual(bounds, (6, 11))
        [gap] = REPORT(self.rows, sequence_range=bounds)["gaps"]
        self.assertEqual((gap["sequence"], gap["gap_ms"]), ([7, 8], 658))

    def test_does_not_use_combat_release_when_picker_release_is_missing(self):
        rows = [row for row in self.rows if row["sequence"] != 11]
        with self.assertRaisesRegex(ValueError, "second Weapon release"):
            STALLS["picker_p2_range"](rows)

    def test_aligned_picker_gap_uses_loop_spans_only_when_requested(self):
        origin = "UQM_WINDOW_STREAM_CLOCK: before_ns=1000000000 after_ns=1000000020"
        log = "\n".join((origin, ORIGIN, span("sound.wait_sleep", 10000, 200000)))
        aligned = runpy.run_path(str(Path(__file__).with_name("rd2d-window-stream-pilot.py")))["aligned_summary"]
        with tempfile.TemporaryDirectory() as directory:
            run = Path(directory)
            (run / "evidence").mkdir()
            files = {"evidence/trace.jsonl": self.rows, "window.jsonl": [
                dict(status=0, window_server_ns=1_000_000_000, bgra_sha256="before"),
                dict(status=0, window_server_ns=1_012_000_000, bgra_sha256="inside"),
                dict(status=0, window_server_ns=1_700_000_000, bgra_sha256="after"),
            ]}
            for name, rows in files.items():
                (run / name).write_text("".join(json.dumps(row) + "\n" for row in rows))
            plain = aligned(run, log, picker_gap=True)
            self.assertEqual(plain["presentation_gap"]["overlapping_spans"], [])
            instrumented = aligned(run, log, picker_gap=True, loop_timing=True)
            self.assertEqual(instrumented["complete_samples"], 1)
            self.assertEqual(instrumented["presentation_gap"]["overlapping_spans"], [
                dict(stage="sound.wait_sleep", start_us=10000, duration_us=200000, approx_overlap_us=200000),
            ])
            with self.assertRaisesRegex(ValueError, "one loop-timing origin"):
                aligned(run, origin, picker_gap=True, loop_timing=True)


class ReservePhaseTests(unittest.TestCase):
    def setUp(self):
        def semantic(seq, label):
            return event(seq, "semantic_assertion", seq * 100, label=label)

        self.events = [
            semantic(1, "battle_frames_verified:30"),
            semantic(2, "state_reached|battle:ships_p1=1|battle:ships_p2=1"),
            semantic(3, "battle_frames_reached:50"),
            semantic(4, "player_input_observed:key=Weapon:intended=1:current=1:pulsed=1"),
            semantic(5, "battle_frames_reached:80"),
            event(6, "presentation", 600, 10), event(7, "presentation", 700, 11),
            semantic(8, "state_reached|battle:ships_p1=0|battle:ships_p2=1"),
            event(9, "presentation", 900, 12),
            event(10, "run_end", 1000, terminal_reason="success"),
        ]

    def test_starts_after_reserve_weapon_and_excludes_gaps_crossing_last_loss(self):
        bounds = STALLS["reserve_range"](self.events)
        self.assertEqual(bounds, (5, 8))
        [gap] = REPORT(self.events, sequence_range=bounds)["gaps"]
        self.assertEqual(gap["sequence"], [6, 7])

    def test_requires_reserve_weapon(self):
        with self.assertRaisesRegex(ValueError, "reserve Weapon press"):
            STALLS["reserve_range"]([e for e in self.events if e["sequence"] != 4])


if __name__ == "__main__":
    unittest.main()
