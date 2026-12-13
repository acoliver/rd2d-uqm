#!/usr/bin/env python3
"""Exercise stock Super Melee ships with real inputs on SDL and RD2D."""
import argparse
import json
import math
import os
from pathlib import Path
import runpy
import signal
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
PROOF = ROOT / "scripts/rd2d-m1-proof.sh"
SCRIPTS = ROOT / "rust/scripts"
# Legacy fleet ID, live species ID, primary energy cost.
SHIPS = {"arilou": (1, 1, 2), "chenjesu": (2, 24, 5), "druuge": (4, 14, 4),
         "yehat": (23, 12, 1), "mmrnmhrm": (9, 25, 1), "urquan": (20, 19, 6),
         "pkunk": (12, 5, 1), "melnorme": (8, 13, 5), "thraddash": (18, 9, 2),
         "spathi": (15, 7, 2), "vux": (22, 11, 1), "kohrah": (7, 22, 6),
         "ilwrath": (6, 15, 1), "syreen": (17, 21, 1), "zoqfotpik": (24, 20, 1),
         "supox": (16, 8, 1), "androsynth": (0, 23, 3), "orz": (11, 4, 6),
         "shofixti": (13, 6, 1), "chmmr": (3, 2, 2), "earthling": (5, 3, 9),
         "mycon": (10, 16, 20), "slylandro": (14, 17, 2),
         "umgah": (19, 18, 0), "utwig": (21, 10, 0)}
# Recharge after the sustained primary so passive recharge cannot mask the special debit.
WEAPON_SETTLE = {"chenjesu": 36, "mmrnmhrm": 16, "spathi": 76, "vux": 40, "kohrah": 36,
                 "ilwrath": 16, "syreen": 24, "zoqfotpik": 24, "supox": 16,
                 "androsynth": 16, "orz": 44, "shofixti": 16, "chmmr": 16, "earthling": 84,
                 "mycon": 104}
SPECIAL_DEBIT = {"melnorme": 20, "thraddash": 1, "spathi": 3, "vux": 2, "kohrah": 21,
                 "ilwrath": 3, "syreen": 5, "zoqfotpik": 7}
THRUST, LEFT, RIGHT, WEAPON, SPECIAL = 0, 2, 3, 4, 5  # Flight input indices.


def menu(key):
    return dict(action="tap_menu_key", key=key, value=1, hold=3, settle=6)


def player(key, hold, settle):
    return dict(action="tap_player_key", key=key, value=1, hold=hold, settle=settle)


def wait(count):
    return dict(action="wait_input_ticks", count=count)


def scenario(reference, ship, held):
    steps = reference["steps"]
    route = steps[:6] + steps[6:21] + [menu("cancel"), menu("down"), menu("select")]
    # Fifteen built-ins precede the only file staged in this config.
    route += [menu("down")] * 15 + [menu("select"), menu("up")]

    def capture(label):
        if held:
            route.extend([dict(action="capture", label=label), wait(45)])

    capture("ship-setup")
    route.extend(steps[46:52])
    route.extend([
        dict(action="assert_battle_frames", minimum=30),
        dict(action="assert_state", all=[dict(key=f"battle:ships_p{i}", op="eq", value=1)
                                         for i in (1, 2)]),
    ])
    capture("ship-in-combat")
    route.append(player("weapon", 3, WEAPON_SETTLE.get(ship, 8)))
    if ship == "supox":
        route.extend([dict(action="set_player_key", key="left", value=1),
                      player("special", 1, 0),
                      dict(action="set_player_key", key="left", value=0), wait(1)])
    elif ship == "orz":
        route.extend([dict(action="set_player_key", key="special", value=1),
                      player("weapon", 1, 0),
                      dict(action="set_player_key", key="special", value=0), wait(1)])
    elif ship == "shofixti":
        route.extend([player("special", 1, 1)] * 3)
    elif ship in ("earthling", "mycon", "slylandro"):
        # Let the special wait for objects in range or missing crew.
        route.append(player("special", 240, 1))
    else:
        route.append(player("special", 1, 10 if ship == "androsynth" else 1))
    capture("ship-after-special")
    route.extend([wait(16), dict(action="finish")])
    return dict(version=1, name=f"super-melee-{ship}-proof", seed=reference["seed"],
                budgets=dict(max_input_ticks=2500, max_presentations=6500,
                             max_wallclock_seconds=180), steps=route)


def facing_velocity(facing, magnitude):
    angle = (facing % 16) * math.tau / 16
    return [round(component * (1 << 14)) * (magnitude << 5) >> 14
            for component in (math.sin(angle), -math.cos(angle))]


def supox_strafed(previous, current, keys):
    if not keys[LEFT] or keys[RIGHT] or keys[THRUST] or previous["facing"] != current["facing"]:
        return False
    # The left strafe adds one 8-unit thrust impulse at facing - 4, without turning.
    expected = facing_velocity(current["facing"] - 4, 8)
    actual = [after - before for before, after in zip(previous["velocity"], current["velocity"])]
    return (previous["velocity"] == [0, 0] and actual == expected
            and current["crew"] == previous["crew"] and current["energy"] == previous["energy"])


# Blazer starts moving on the next tick, then loses a unit of energy after
# the eight-tick energy wait. Normal thrust cannot produce this coast from rest.
def androsynth_blazer(after, following):
    frame, ship, keys = after
    if keys[THRUST] or keys[LEFT] or keys[RIGHT] or ship["velocity"] != [0, 0] or ship["energy"] < 2:
        return None
    if len(following) != 9:
        return None
    velocity = facing_velocity(ship["facing"], 60)
    for offset, (later, state, inputs) in enumerate(following, 1):
        energy = ship["energy"] - (offset == 9)
        if (later != frame + offset or state["identity"] != ship["identity"]
                or state["crew"] != ship["crew"] or state["facing"] != ship["facing"]
                or state["velocity"] != velocity or state["energy"] != energy or any(inputs)):
            return None
    return dict(blazer_motion=dict(frame=frame + 1, velocity=velocity),
                blazer_drain=dict(frame=frame + 9, energy=[ship["energy"], energy]))


def shofixti_glory_device(primary, samples):
    # The stock captain switch begins at sprite 12 and detonates at 17.
    # Both press and release advance it, so three taps supply five edges.
    edges = []
    for before, after in zip(samples, samples[1:]):
        prior_frame, previous, previous_keys = before
        frame, current, keys = after
        if (frame <= primary[0] or frame != prior_frame + 1
                or previous["identity"] != current["identity"]
                or current["identity"] != primary[1]["identity"]
                or previous["crew"] != 6 or not (previous["energy"] == current["energy"] == 4)
                or any(value for index, value in enumerate(keys) if index != SPECIAL)
                or any(value for index, value in enumerate(previous_keys) if index != SPECIAL)):
            edges.clear()
            continue
        held = bool(keys[SPECIAL])
        if held != bool(previous_keys[SPECIAL]) and (edges or held):
            edges.append(frame)
        if len(edges) == 5 and held and current["crew"] == 0:
            return dict(primary_frame=primary[0], special_frame=frame,
                        special_energy=[previous["energy"], current["energy"]],
                        special_crew=[previous["crew"], current["crew"]],
                        glory_switch_frames=edges)
        if len(edges) >= 5 or current["crew"] != 6:
            break
    raise ValueError("shofixti: no matching live special activation after the primary")


# What the trace telemetry proves per ship (primary + special energy observed
# in consecutive UQM_BATTLE_TRACE tick samples):
#   arilou    - teleport: energy drops 3, ship moves, velocity becomes [0,0] within 6 ticks
#   chenjesu  - special: energy drops 30 -> 0
#   druuge    - special: crew count decreases by 1, energy recharges
#   yehat     - shield: energy drops 3 (or net 1 when special_counter > 0 absorbs +2 recharge)
#   mmrnmhrm  - transform: energy drops 10 -> 0
#   urquan    - special: energy drops 8, one or two crew spent
#   pkunk     - special: energy gains 1-2 (cap can truncate +2), crew unchanged
def activations(lines, name):
    _, species, cost = SHIPS[name]
    prefix = "UQM_BATTLE_TRACE: "
    linked_prefix = "UQM_PRIMARY_LINKED: "
    samples = []
    linked = set()
    linked_samples = set()
    for line in lines:
        if cost == 0 and linked_prefix in line:
            linked.add(tuple(map(int, line.split(linked_prefix, 1)[1].split())))
            continue
        if line.startswith(prefix):
            event = json.loads(line[len(prefix):])
            state = event["state"]
            if event["kind"] == "tick" and state["phase"] == "advanced":
                ship = state["ships"][0]
                if ship and ship["species"] == species and (ship["crew"] or name == "shofixti"):
                    samples.append((event["frame"], ship, state["keys"][0]))
                    if (0, *ship["identity"], species) in linked:
                        linked_samples.add(len(samples) - 1)
                # Link events are emitted during simulation, before its advanced sample.
                linked.clear()
    pairs = [(index, a, b) for index, (a, b) in enumerate(zip(samples, samples[1:]), 1)
             if b[0] == a[0] + 1 and a[1]["identity"] == b[1]["identity"]]
    for index, before, after in pairs:
        frame, current, keys = after
        linked_primary = (index in linked_samples
                          and not any(value for key, value in enumerate(keys) if key != WEAPON))
        if (frame >= 50 and keys[WEAPON] and not keys[SPECIAL]
                and before[1]["energy"] - current["energy"] == cost and (cost or linked_primary)):
            primary = after
            break
    else:
        raise ValueError(f"{name}: no live primary weapon expenditure")
    if name == "shofixti":
        return shofixti_glory_device(primary, samples)
    for index, before, after in pairs:
        extra = {}
        frame, current, keys = after
        if frame <= primary[0] or not keys[SPECIAL] or bool(keys[WEAPON]) != (name == "orz"):
            continue
        previous = before[1]
        if previous["identity"] != primary[1]["identity"]:
            continue
        if name == "arilou":
            # Teleport moves the ship after the activation frame, with zero velocity.
            fired = previous["energy"] - current["energy"] == 3 and any(
                frame < later <= frame + 6 and ship["identity"] == current["identity"]
                and ship["position"] != current["position"] and ship["velocity"] == [0, 0]
                for later, ship, _ in samples)
        elif name == "chenjesu":
            fired = (previous["energy"], current["energy"]) == (30, 0)
        elif name == "yehat":
            # Shield costs 3 energy and sets special_counter.
            # Detect via energy drop of 3; allow simultaneous +2 recharge
            # (net drop 1) only when special_counter is nonzero in the sample.
            drop = previous["energy"] - current["energy"]
            sc = current.get("special_counter", 0)
            fired = drop == 3 or (drop == 1 and sc > 0)
        elif name == "mmrnmhrm":
            # Transform drains energy 10 -> 0 on successful activation.
            fired = (previous["energy"], current["energy"]) == (10, 0)
        elif name == "urquan":
            # Special drains 8 energy and spends one or two crew per activation.
            fired = (previous["energy"] - current["energy"] == 8
                     and previous["crew"] - current["crew"] in (1, 2))
        elif name == "pkunk":
            # Special restores 2 energy; the cap can truncate it to +1, and
            # pkunk has no passive regen, so any gain here is the special.
            fired = (current["energy"] - previous["energy"] in (1, 2)
                     and current["crew"] == previous["crew"])
        elif name == "supox":
            fired = supox_strafed(previous, current, keys)
        elif name == "androsynth":
            extra = androsynth_blazer(after, samples[index + 1:index + 10])
            fired = extra is not None
        elif name == "orz":
            # The turret launches a marine before debiting one crew, without firing the cannon.
            fired = (previous["crew"] > 1 and previous["crew"] - current["crew"] == 1
                     and previous["energy"] == current["energy"] == 20
                     and not (keys[THRUST] or keys[LEFT] or keys[RIGHT]))
        elif name == "chmmr":
            # The debit precedes target selection. This proves activation, not a pull.
            fired = ((previous["energy"], current["energy"]) == (42, 41)
                     and current["crew"] == previous["crew"]
                     and not any(before[2])
                     and not any(value for index, value in enumerate(keys) if index != SPECIAL))
        elif name == "earthling":
            # The callback charges only after it finds an eligible object in range.
            fired = ((previous["energy"], current["energy"]) == (18, 14)
                     and current["crew"] == previous["crew"]
                     and not any(value for index, value in enumerate(keys) if index != SPECIAL))
        elif name == "mycon":
            # Passive recharge can supply the final unit before the 40-unit debit.
            missing = 20 - previous["crew"]
            fired = (previous["energy"] in (39, 40) and current["energy"] == 0
                     and missing > 0 and current["crew"] - previous["crew"] == min(4, missing)
                     and not any(value for index, value in enumerate(keys) if index != SPECIAL))
        elif name == "slylandro":
            # Only harvesting restores battery on the Probe; it has no passive recharge.
            fired = (previous["energy"] < current["energy"] == 20
                     and previous["crew"] == current["crew"]
                     and not any(value for index, value in enumerate(keys) if index != SPECIAL))
        elif name in ("umgah", "utwig"):
            fired = (previous["energy"] - current["energy"] == 1
                     and previous["crew"] == current["crew"]
                     and not any(value for index, value in enumerate(keys) if index != SPECIAL))
        elif name in SPECIAL_DEBIT:
            fired = (previous["energy"] - current["energy"] == SPECIAL_DEBIT[name]
                     and current["crew"] == previous["crew"])
        elif name == "druuge":
            fired = (current["crew"] == previous["crew"] - 1
                     and current["energy"] > previous["energy"])
        else:
            raise ValueError(f"{name}: missing special activation rule")
        if fired:
            result = dict(primary_frame=primary[0], special_frame=frame,
                          special_energy=[previous["energy"], current["energy"]],
                          special_crew=[previous["crew"], current["crew"]])
            if name == "supox":
                result.update(special_facing=current["facing"],
                              special_velocity=[previous["velocity"], current["velocity"]])
            return dict(result, **extra)
    raise ValueError(f"{name}: no matching live special activation after the primary")


def held_run(work, script, backend, fleet, name, binary=None):
    env = os.environ.copy()
    env.pop("UQM_LOOP_TIMING", None)
    env.pop("UQM_RD2D_TIMING", None)
    env.update(TMPDIR=str(work / "tmp"), UQM_PROOF_TIMEOUT="185", UQM_MELEE_BATTLE_TRACE="1")
    if SHIPS[name][2] == 0:
        env["RUST_LOG"] = f"{env.get('RUST_LOG') or 'info'},uqm_melee_primary=debug"
    args = ["bash", str(PROOF), "--unfiltered", "--fleet-file", str(fleet), str(script)]
    if binary is not None:
        args[2:2] = ["--binary", str(binary)]
    if backend == "sdl":
        args.insert(2, "--sdl")
    log = work / f"{name}-{backend}.log"
    with log.open("w") as stream:
        with subprocess.Popen(args, stdout=stream, stderr=subprocess.STDOUT, env=env) as child:
            try:
                code = child.wait()
            finally:
                if child.poll() is None:
                    child.terminate()
                    child.wait()
    if code:
        raise RuntimeError(f"{name} {backend} proof exited {code}; see {log}")
    run = next(Path(line.split("Run directory: ", 1)[1])
               for line in log.read_text().splitlines() if "Run directory: " in line)
    with (run / "logs/stdout.log").open() as lines:
        proof = activations(lines, name)
    return dict(run=str(run), **proof)


def interrupted(_number, _frame):
    raise KeyboardInterrupt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--timing", action="store_true", help="run without screenshots or diagnostics")
    parser.add_argument("--binary", type=Path, help="use an isolated test binary instead of rust/target/debug/uqm")
    parser.add_argument("ships", nargs="*", choices=tuple(SHIPS), metavar="SHIP")
    options = parser.parse_args()
    if options.binary is not None:
        options.binary = options.binary.resolve()
        if not options.binary.is_file() or not os.access(options.binary, os.X_OK):
            parser.error("--binary must point to an executable file")
    for sig in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(sig, interrupted)
    reference = json.loads((SCRIPTS / "super-melee-replacement-v1.json").read_text())
    timing = runpy.run_path(str(ROOT / "scripts/rd2d-melee-timing.py"))["run"] if options.timing else None
    base = ROOT / "tmp/rd2d"
    base.mkdir(parents=True, exist_ok=True)
    work = Path(tempfile.mkdtemp(prefix="ship-timing-" if timing else "ship-proof-", dir=base))
    (work / "tmp").mkdir()
    print(work, flush=True)
    results = {}
    for name in options.ships or SHIPS:
        fleet = work / f"{name}.mle"
        fleet.write_bytes(bytes([SHIPS[name][0]] + [255] * 13) + name.capitalize().encode().ljust(55, b"\0"))
        script = work / f"{name}.json"
        script.write_text(json.dumps(scenario(reference, name, held=not timing), indent=2) + "\n")
        for backend in ("sdl", "rd2d"):
            case = f"{name}-{backend}"
            print(case, flush=True)
            results[case] = (timing(work / case, script, backend, None, fleet_file=fleet,
                                    fleet_counts=(1, 1), binary=options.binary) if timing else
                             held_run(work, script, backend, fleet, name, binary=options.binary))
            (work / "summary.json").write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
