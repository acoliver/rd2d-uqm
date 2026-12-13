#!/usr/bin/env python3
"""Offline regression tests for the Super Melee activation verifier."""

import json
from pathlib import Path
import re
import runpy
import unittest


SCRIPTS = Path(__file__).resolve().parent
ROOT = SCRIPTS.parent
PROOF = runpy.run_path(str(SCRIPTS / "rd2d-melee-ship-proof.py"))


def tick(frame, *, energy=16, facing=0, velocity=(0, 0), keys=(), identity=(1, 12),
         species=8, crew=12):
    ship = dict(energy=energy, facing=facing, velocity=velocity, identity=identity,
                species=species, crew=crew)
    state = dict(phase="advanced", ships=[ship, None],
                 keys=[[int(i in keys) for i in range(7)], []])
    return "UQM_BATTLE_TRACE: " + json.dumps(dict(kind="tick", frame=frame, state=state))


class SupoxProofTests(unittest.TestCase):
    def test_strafe_matches_native_fixed_point_vectors(self):
        math_source = (ROOT / "rust/crates/engine/src/math/mod.rs").read_text()
        literal = math_source.split("pub static SINE_TABLE: [i16; 64] = [", 1)[1].split("];", 1)[0]
        table = list(map(int, re.findall(r"-?\d+", literal)))
        self.assertEqual(len(table), 64)
        for facing in range(16):
            with self.subTest(facing=facing):
                angle = ((facing - 4) * 4) % 64
                velocity = [table[(angle + 16) % 64] >> 6, table[angle] >> 6]
                before = dict(velocity=[0, 0], crew=12, energy=16, facing=facing)
                self.assertTrue(PROOF["supox_strafed"](
                    before, dict(before, velocity=velocity), [0, 0, 1, 0, 0, 1, 0]))
                expected = [table[(facing * 4 + off) % 64] * (60 << 5) >> 14 for off in (16, 0)]
                self.assertEqual(PROOF["facing_velocity"](facing, 60), expected)

    def test_activation_requires_consecutive_same_ship_and_exclusive_strafe(self):
        base = [tick(120), tick(121, energy=15, keys=(4,)), tick(139)]
        strafe = dict(velocity=(-256, 0), keys=(2, 5))
        result = PROOF["activations"](base + [tick(140, **strafe)], "supox")
        self.assertEqual((result["primary_frame"], result["special_frame"]), (121, 140))
        self.assertEqual(result["special_velocity"], [[0, 0], [-256, 0]])
        invalid = {
            "opposite direction": tick(140, **dict(strafe, velocity=(256, 0))),
            "missing left": tick(140, **dict(strafe, keys=(5,))),
            "weapon held": tick(140, **dict(strafe, keys=(2, 4, 5))),
            "thrust held": tick(140, **dict(strafe, keys=(0, 2, 5))),
            "impossible facing change": tick(140, **dict(strafe, facing=15)),
            "different identity": tick(140, **dict(strafe, identity=(1, 13))),
            "no consecutive sample": tick(141, **strafe),
            "crew damage": tick(140, **dict(strafe, crew=11)),
        }
        for reason, event in invalid.items():
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, "special activation"):
                PROOF["activations"](base + [event], "supox")

    def test_routes_release_left_before_after_special_checkpoint(self):
        reference = json.loads((ROOT / "rust/scripts/super-melee-replacement-v1.json").read_text())
        for held in (True, False):
            with self.subTest(held=held):
                steps = PROOF["scenario"](reference, "supox", held)["steps"]
                start, = [i for i, step in enumerate(steps) if step.get("key") == "special"]
                self.assertEqual(steps[start - 1:start + 2], [
                    dict(action="set_player_key", key="left", value=1),
                    dict(action="tap_player_key", key="special", value=1, hold=1, settle=0),
                    dict(action="set_player_key", key="left", value=0),
                ])
                self.assertEqual(len([step for step in steps if step["action"] == "capture"]),
                                 3 if held else 0)


class AndrosynthProofTests(unittest.TestCase):
    def test_blazer_requires_coast_and_followup_energy_drain(self):
        def ship_tick(frame, **updates):
            fields = dict(energy=24, crew=20, species=23)
            return tick(frame, **(fields | updates))

        start = [ship_tick(120), ship_tick(121, energy=21, keys=(4,)),
                 ship_tick(141), ship_tick(142, keys=(5,))]
        coast = [ship_tick(frame, velocity=(0, -1920), energy=24 if frame < 151 else 23)
                 for frame in range(143, 152)]
        result = PROOF["activations"](start + coast, "androsynth")
        self.assertEqual((result["primary_frame"], result["special_frame"]), (121, 142))
        self.assertEqual(result["blazer_motion"], {"frame": 143, "velocity": [0, -1920]})
        self.assertEqual(result["blazer_drain"], {"frame": 151, "energy": [24, 23]})

        invalid = {
            "motion only": coast[:-1],
            "unrelated thrust": [ship_tick(143, keys=(0,), velocity=(0, -1920))] + coast[1:],
            "wrong direction": [ship_tick(143, velocity=(0, 1920))] + coast[1:],
            "gap in samples": coast[:2] + coast[3:],
            "different ship": coast[:-1] + [ship_tick(151, identity=(1, 13), energy=23)],
        }
        for reason, samples in invalid.items():
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, "special activation"):
                PROOF["activations"](start + samples, "androsynth")


class OrzProofTests(unittest.TestCase):
    def test_marine_launch_requires_weapon_special_chord_and_crew_cost(self):
        def ship_tick(frame, **updates):
            return tick(frame, **(dict(energy=20, crew=16, species=4) | updates))

        base = [ship_tick(120), ship_tick(121, energy=14, keys=(4,)), ship_tick(168)]
        launch = dict(crew=15, keys=(4, 5))
        result = PROOF["activations"](base + [ship_tick(169, **launch)], "orz")
        self.assertEqual((result["primary_frame"], result["special_frame"]), (121, 169))
        self.assertEqual(result["special_crew"], [16, 15])
        self.assertEqual(result["special_energy"], [20, 20])

        invalid = {
            "weapon only": ship_tick(169, **(launch | dict(keys=(4,)))),
            "special only": ship_tick(169, **(launch | dict(keys=(5,)))),
            "no crew cost": ship_tick(169, **(launch | dict(crew=16))),
            "two crew lost": ship_tick(169, **(launch | dict(crew=14))),
            "cannon expenditure": ship_tick(169, **(launch | dict(energy=14))),
            "new ship": ship_tick(169, **(launch | dict(identity=(1, 13)))),
            "missing preceding tick": ship_tick(170, **launch),
        }
        for reason, event in invalid.items():
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, "special activation"):
                PROOF["activations"](base + [event], "orz")

    def test_marine_chord_releases_special_before_capture(self):
        reference = json.loads((ROOT / "rust/scripts/super-melee-replacement-v1.json").read_text())
        steps = PROOF["scenario"](reference, "orz", held=True)["steps"]
        self.assertEqual(steps[-8:-5], [
            dict(action="set_player_key", key="special", value=1),
            dict(action="tap_player_key", key="weapon", value=1, hold=1, settle=0),
            dict(action="set_player_key", key="special", value=0),
        ])


class ShofixtiProofTests(unittest.TestCase):
    def test_glory_device_requires_five_switch_edges_and_same_ship_crew_loss(self):
        def scout(frame, **updates):
            return tick(frame, **(dict(energy=4, crew=6, species=6) | updates))

        primary = [scout(120), scout(121, energy=3, keys=(4,))]
        switches = [scout(149), scout(150, keys=(5,)), scout(151),
                    scout(152, keys=(5,)), scout(153), scout(154, crew=0, keys=(5,))]
        result = PROOF["activations"](primary + switches, "shofixti")
        self.assertEqual(result["special_crew"], [6, 0])
        self.assertEqual(result["glory_switch_frames"], [150, 151, 152, 153, 154])

        invalid = {
            "early crew loss": switches[:-2] + [scout(153, crew=0)],
            "missing release sample": switches[:2] + switches[3:],
            "simultaneous Weapon": switches[:-1] + [scout(154, crew=0, keys=(4, 5))],
            "simultaneous thrust": switches[:-1] + [scout(154, crew=0, keys=(0, 5))],
            "other ship": switches[:-1] + [scout(154, crew=0, keys=(5,), identity=(1, 13))],
            "no destruction": switches[:-1] + [scout(154, keys=(5,))],
        }
        for reason, samples in invalid.items():
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, "special activation"):
                PROOF["activations"](primary + samples, "shofixti")

    def test_scenario_taps_special_three_times_before_capture(self):
        reference = json.loads((ROOT / "rust/scripts/super-melee-replacement-v1.json").read_text())
        steps = PROOF["scenario"](reference, "shofixti", held=True)["steps"]
        checkpoint = steps.index(dict(action="capture", label="ship-after-special"))
        self.assertEqual(steps[checkpoint - 3:checkpoint], [
            dict(action="tap_player_key", key="special", value=1, hold=1, settle=1),
        ] * 3)


class ChmmrProofTests(unittest.TestCase):
    def test_scenario_allows_full_recharge_after_three_laser_ticks(self):
        reference = json.loads((ROOT / "rust/scripts/super-melee-replacement-v1.json").read_text())
        for held in (False, True):
            with self.subTest(held=held):
                steps = PROOF["scenario"](reference, "chmmr", held)["steps"]
                special, = [i for i, step in enumerate(steps) if step.get("key") == "special"]
                primary = steps[special - 1]
                self.assertEqual((primary["key"], primary["hold"]), ("weapon", 3))
                # Three shots spend six units, recovered one unit every two ticks.
                self.assertGreaterEqual(primary["settle"], 12)

    def test_tractor_activation_requires_full_charge_and_exclusive_special(self):
        def avatar(frame, **updates):
            return tick(frame, **(dict(energy=42, crew=42, species=2) | updates))

        primary = [avatar(120), avatar(121, energy=40, keys=(4,))]
        ready = avatar(130)
        special = dict(energy=41, keys=(5,))
        result = PROOF["activations"](primary + [ready, avatar(131, **special)], "chmmr")
        self.assertEqual((result["primary_frame"], result["special_frame"]), (121, 131))
        self.assertEqual(result["special_energy"], [42, 41])

        invalid = {
            "not charged": [avatar(130, energy=41), avatar(131, energy=40, keys=(5,))],
            "no cost": [ready, avatar(131, keys=(5,))],
            "other input": [ready, avatar(131, **(special | dict(keys=(0, 5))))],
            "already held": [avatar(130, keys=(5,)), avatar(131, **special)],
            "different ship": [ready, avatar(131, **(special | dict(identity=(1, 13))))],
        }
        for reason, samples in invalid.items():
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, "special activation"):
                PROOF["activations"](primary + samples, "chmmr")


class EarthlingProofTests(unittest.TestCase):
    def test_point_defense_requires_a_paid_pulse_not_just_held_special(self):
        def cruiser(frame, **updates):
            return tick(frame, **(dict(energy=18, crew=18, species=3) | updates))

        primary = [cruiser(120), cruiser(121, energy=9, keys=(4,))]
        held = [cruiser(215), cruiser(216, keys=(5,)), cruiser(217, keys=(5,))]
        result = PROOF["activations"](primary + held + [cruiser(218, energy=14, keys=(5,))],
                                      "earthling")
        self.assertEqual((result["primary_frame"], result["special_frame"]), (121, 218))
        self.assertEqual(result["special_energy"], [18, 14])

        invalid = {
            "no target cost": cruiser(218, keys=(5,)),
            "wrong cost": cruiser(218, energy=15, keys=(5,)),
            "released": cruiser(218, energy=14),
            "weapon chord": cruiser(218, energy=14, keys=(4, 5)),
            "thrust chord": cruiser(218, energy=14, keys=(0, 5)),
            "other ship": cruiser(218, energy=14, keys=(5,), identity=(1, 13)),
        }
        for reason, event in invalid.items():
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, "special activation"):
                PROOF["activations"](primary + held + [event], "earthling")

    def test_ordinary_route_recharges_and_holds_special_for_multiple_ticks(self):
        reference = json.loads((ROOT / "rust/scripts/super-melee-replacement-v1.json").read_text())
        for held in (False, True):
            steps = PROOF["scenario"](reference, "earthling", held)["steps"]
            special, = [i for i, step in enumerate(steps) if step.get("key") == "special"]
            self.assertGreaterEqual(steps[special - 1]["settle"], 81)
            self.assertGreater(steps[special]["hold"], 1)


class MyconProofTests(unittest.TestCase):
    def test_regeneration_requires_missing_crew_and_full_battery_spend(self):
        def podship(frame, **updates):
            return tick(frame, **(dict(energy=40, crew=20, species=16) | updates))

        primary = [podship(120), podship(121, energy=20, keys=(4,))]
        for energy, crew, healed in ((40, 13, 17), (40, 18, 20), (39, 12, 16)):
            before = podship(249, energy=energy, crew=crew, keys=(5,))
            after = podship(250, energy=0, crew=healed, keys=(5,))
            result = PROOF["activations"](primary + [before, after], "mycon")
            self.assertEqual(result["special_crew"], [crew, healed])
            self.assertEqual(result["special_energy"], [energy, 0])

        before = podship(249, crew=18)
        invalid = {
            "no healing": (before, podship(250, energy=0, crew=18, keys=(5,))),
            "not enough even with recharge": (podship(249, energy=38, crew=18), podship(250, energy=0, keys=(5,))),
            "no spend": (before, podship(250, keys=(5,))),
            "crew already full": (podship(249), podship(250, energy=0, keys=(5,))),
            "overstated heal": (podship(249, crew=13), podship(250, energy=0, crew=18, keys=(5,))),
            "other input": (before, podship(250, energy=0, keys=(0, 5))),
            "different ship": (before, podship(250, energy=0, keys=(5,), identity=(1, 13))),
            "gap in samples": (before, podship(251, energy=0, keys=(5,))),
        }
        for reason, (pre, post) in invalid.items():
            with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, "special activation"):
                PROOF["activations"](primary + [pre, post], "mycon")


class SlylandroProofTests(unittest.TestCase):
    def test_harvest_requires_exclusive_special_and_full_refill(self):
        def probe(frame, **updates):
            return tick(frame, **(dict(energy=20, crew=12, species=17) | updates))

        base = [probe(120), probe(121, energy=18, keys=(4,)), probe(142, energy=18)]
        result = PROOF["activations"](base + [probe(143, keys=(5,))], "slylandro")
        self.assertEqual(result["primary_frame"], 121)
        self.assertEqual(result["special_frame"], 143)
        self.assertEqual(result["special_energy"], [18, 20])

        for invalid in (
            probe(143, energy=19, keys=(5,)),
            probe(143),
            probe(143, keys=(4, 5)),
            probe(143, keys=(5,), identity=(1, 13)),
            probe(143, keys=(5,), crew=11),
            probe(144, keys=(5,)),
        ):
            with self.subTest(invalid=invalid), self.assertRaisesRegex(ValueError, "special activation"):
                PROOF["activations"](base + [invalid], "slylandro")


class ZeroCostPrimaryProofTests(unittest.TestCase):
    def test_primary_requires_linked_weapon_between_adjacent_ship_samples(self):
        for name, species, energy, crew in (("utwig", 10, 10, 20), ("umgah", 18, 30, 10)):
            with self.subTest(ship=name):
                def sample(frame, **updates):
                    return tick(frame, **(dict(species=species, energy=energy, crew=crew) | updates))

                before = sample(120)
                fired = sample(121, keys=(4,))
                linked = f"[DEBUG uqm_melee_primary] UQM_PRIMARY_LINKED: 0 1 12 {species}"
                after = [sample(139), sample(140, energy=energy - 1, keys=(5,))]
                result = PROOF["activations"]([before, linked, fired, *after], name)
                self.assertEqual((result["primary_frame"], result["special_frame"]), (121, 140))
                self.assertEqual(result["special_energy"], [energy, energy - 1])

                invalid = {
                    "no linked weapon": [before, fired],
                    "old marker": [linked, before, fired],
                    "late marker": [before, fired, linked],
                    "other side": [before, linked.replace(": 0 ", ": 1 "), fired],
                    "other species": [before, f"UQM_PRIMARY_LINKED: 0 1 12 {species + 1}", fired],
                    "other generation": [before, linked.replace(" 12 ", " 13 "), fired],
                    "gap": [before, linked, sample(122, keys=(4,))],
                    "same-frame debit": [before, linked, sample(121, energy=energy - 1, keys=(4,))],
                    "chorded primary": [before, linked, sample(121, keys=(2, 4))],
                }
                for reason, events in invalid.items():
                    with self.subTest(reason=reason), self.assertRaisesRegex(ValueError, "live primary"):
                        PROOF["activations"]([*events, *after], name)


if __name__ == "__main__":
    unittest.main()
