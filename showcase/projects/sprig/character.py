"""Print character.json using the rooftop model, its walk and five new clips."""

import json
from math import cos, hypot, radians, sin, sqrt
from pathlib import Path


def pose(
    lift=8,
    forward=0,
    *,
    sway=0,
    blink=False,
    feet=((0, 8), (0, 8)),
    arms=(-18, -18),
    spread=0,
    punch=0,
):
    """Place the torso, plant both feet and swing the arms in degrees from vertical."""
    joints = {
        "body": (0, forward, lift),
        "eyes": (0, forward - (5 if blink else 0), lift),
        "leaves": (sway, forward, lift),
    }
    for side, sign, (y, z), angle in zip("LR", (-1, 1), feet, arms):
        # Solve for the forward-bending knee between two ten-unit leg segments.
        hip = lift + 15
        length = hypot(y - forward, hip - z)
        bend = sqrt(100 - length**2 / 4) / length
        joints["hip" + side] = (8 * sign, forward, hip)
        joints["knee" + side] = (
            8 * sign,
            round((forward + y) / 2 + (hip - z) * bend),
            round((hip + z) / 2 + (y - forward) * bend),
        )
        joints["foot" + side] = (8 * sign, y, z)

        # The right forearm telescopes forward during the punch.
        x, y, z = 19 * sign, forward, lift + 24
        joints["shoulder" + side] = (x, y, z)
        reach = punch if side == "R" else 0
        wrist = angle if reach else angle + 36
        for part, size, a in (("elbow", 9, angle), ("hand", 7 + reach, wrist)):
            x += sign * size * sin(radians(spread))
            length = size * cos(radians(spread))
            y += length * sin(radians(a))
            z -= length * cos(radians(a))
            joints[part + side] = (round(x), round(y), round(z))
    return joints


def clip(frames, ms, poses, events=None):
    """Turn a few keyed poses into joint tracks. A stationary joint needs one key."""
    tracks = {}
    for frame, joints in poses.items():
        for name, xyz in joints.items():
            tracks.setdefault(name, []).append([frame, *xyz])
    for name, keys in tracks.items():
        if all(key[1:] == keys[0][1:] for key in keys):
            tracks[name] = keys[:1]
    result = {"frames": frames, "duration_ms": ms}
    if tracks:
        result["rig"] = {"period": frames, "joints": tracks}
    if events:
        result["events"] = {str(i): [event] for i, event in events.items()}
    return result


def run():
    # Contact, push-off, flight and recovery. The second foot is half a cycle behind.
    steps = [(13, 8), (3, 8), (-7, 8), (-14, 17), (-13, 22), (-7, 21), (3, 19), (12, 15)]
    swing = [-85, -56, 6, 46, 56, 28, -30, -74]
    poses = {}
    for i in range(8):
        j = (i + 4) % 8
        poses[i] = pose(
            [7, 4, 8, 12][i % 4],
            3,
            sway=[-1, 0, 1, 0][i % 4],
            feet=(steps[i], steps[j]),
            arms=(swing[i], swing[j]),
        )
    return clip(8, 55, poses, {0: "step_left", 4: "step_right"})


def character():
    ops = json.loads(Path(__file__).with_name("rooftop.json").read_text())["ops"]
    robot = next(op["arguments"] for op in ops if op["name"] == "doc_draw")
    palette = next(op["arguments"]["colors"] for op in ops if op["name"] == "doc_palette")
    # Leave room for the highest jump in every direction.
    model = {"x": 64, "y": 136, **{k: robot[k] for k in ("boxes", "colors", "rig")}}
    attack = {
        0: pose(),
        2: pose(4, -5, sway=2, arms=(35, -81)),
        3: pose(7, 6, sway=-2, feet=((0, 8), (6, 8)), arms=(-65, 86), punch=17),
        4: pose(8, 7, sway=-1, feet=((0, 8), (6, 8)), arms=(-55, 87), punch=13),
        6: pose(6, 1, feet=((0, 8), (3, 8)), arms=(-30, 14)),
        7: pose(),
    }
    jump = {
        0: pose(2, 3, arms=(-65, -65)),
        1: pose(18, feet=((-3, 15), (4, 16)), spread=43),
        2: pose(25, feet=((-5, 28), (7, 26)), spread=73),
        3: pose(18, feet=((-2, 17), (3, 16)), spread=49),
        4: pose(2, 3, sway=-2, arms=(27, 27)),
        5: pose(),
    }
    damage = {
        0: pose(9, -7, sway=2, blink=True, arms=(52, 70), spread=32),
        1: pose(10, -8, sway=-2, blink=True, arms=(28, 38), spread=50),
        2: pose(4, -2, sway=1, arms=(-26, -31)),
        3: pose(),
    }
    animations = {
        "idle": clip(4, 200, {0: pose(sway=-1), 2: pose(10, sway=1, spread=5)}),
        "walk": clip(12, 70, {}, {0: "step_left", 6: "step_right"}),
        "run": run(),
        "attack": clip(8, 70, attack, {3: "strike"}),
        "jump": clip(6, 95, jump, {1: "takeoff", 4: "land"}),
        "damage": clip(4, 80, damage, {0: "hurt"}),
    }
    # Attach hats to the top of the shell. The leaves sway independently.
    for source in [model, *animations.values()]:
        if "rig" in source:
            joints = source["rig"]["joints"]
            joints["head"] = [[t, x, y, z + 66] for t, x, y, z in joints["body"]]
    return {
        "op": "voxel_character",
        "name": "sprig",
        "width": 128,
        "height": 160,
        "palette": palette[: max(model["colors"]) + 1],
        "model": model,
        "directions": 8,
        "outline": 0,
        "sockets": {"handL": "handL", "handR": "handR", "head": "head"},
        "collision": [-16, -8, 32, 16],
        "animations": animations,
    }


def compact(obj, depth=0):
    """Keep each list of coordinates or keys on one line."""
    flat = json.dumps(obj, separators=(",", ":"))
    if len(flat) <= 120:
        return flat
    pad = "  " * depth
    if isinstance(obj, list):
        rows = [compact(item, depth + 1) for item in obj]
    else:
        rows = [f"{json.dumps(k)}: {compact(v, depth + 1)}" for k, v in obj.items()]
    body = ",\n".join(pad + "  " + row for row in rows)
    return f"{flat[0]}\n{body}\n{pad}{flat[-1]}"


if __name__ == "__main__":
    print(compact(character()))
