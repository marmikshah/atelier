"""Optional helper to select one fixed view of the native Sprig walk cycle."""
import argparse
import json
from pathlib import Path


def walk(angle):
    scene = json.loads(Path(__file__).with_name("rooftop.json").read_text())
    if angle is not None:
        edits = [op["arguments"] for op in scene["ops"]]
        robot = next(edit for edit in edits if edit.get("op") == "voxel")
        del robot["period"]
        robot["angle_deg"] = angle
        last = robot["rig"]["period"] - 1
        for edit in edits:
            if "frame_to" in edit:
                edit["frame_to"] = last
            if "copy_from" in edit:
                edit["count"] = last
            if edit.get("name") == "walk":
                edit["to"] = last
    return scene


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--angle", type=float, help="Camera angle in degrees for a single stride")
    print(json.dumps(walk(parser.parse_args().angle), allow_nan=False))
