"""Puts what the client needs of the town's design into assets/maps/town/:

    blender -b --factory-startup --python tools/blender/town_scene_export.py

layout.json   what stands where, the wall, stream and pond, which models sway
ground.png    the ground as it is drawn: town.ground.png, a little lower below the
              buildings that have a floor of their own
surface.png   what lies on it, on the same places: red is how far inside a cobbled
              place, green how far inside bare earth (128 is the edge, 32 for a metre),
              blue how far from the next thing in which no grass grows (64 for a metre)

Run it after town_layout.py. The surfaces are worked out from the design again, because
town_layout.json has only the outlines of streets and squares.
"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import numpy as np  # noqa: E402

import town_layout as tl  # noqa: E402
from paint import _write as write_png  # noqa: E402
from town_design import STREAM, TOWN_WALL, WOODS  # noqa: E402

VERSION = 1
OUT = os.path.join(tl.HERE, "..", "..", "assets", "maps", "town")
FLOORS = ("town_gate", "market_hall", "tavern", "forge", "woodcutter")
BELOW_FLOOR = 0.06
REACH = 4.0  # Metres; farther than that from an edge nothing changes any more.
# Models older than props.json: strength, flutter, height of what stands still.
SWAY = {"tree": (0.12, 0.02, 0.0), "tree_oak": (0.12, 0.02, 0.0), "tree_conifer": (0.08, 0.015, 0.0),
        "bush": (0.25, 0.015, 0.0), "grass_tall": (0.5, 0.01, 0.0), "flowers_red": (0.5, 0.01, 0.0), "flowers_blue": (0.5, 0.01, 0.0)}
# Grass grows between and below these.
THIN = ("patch_", "flower", "grass_", "bush", "shrub_", "rose_bush", "tree", "wall_foot", "ivy_", "trellis_", "cart_ruts", "cat", "chickens", "bunting", "laundry",
        "sign", "wall_", "hanging_", "fence_", "hedge", "railing_", "row_")


def distance(mask):
    """Metres from every place to the nearest one in the mask, up to REACH."""
    n = int(REACH / tl.STEP)
    out = np.full(mask.shape, REACH)
    padded = np.pad(mask, n, mode="edge")
    h, w = mask.shape
    for j in range(-n, n + 1):
        for i in range(-n, n + 1):
            d = np.hypot(i, j) * tl.STEP
            if d < REACH:
                there = padded[n + j:n + j + h, n + i:n + i + w]
                out = np.where(there & (d < out), d, out)
    return out


def inside(mask):
    """Metres from the edge of the mask, positive in it."""
    return tl.blur(distance(~mask) - distance(mask), 1.2)


def clearance(town):
    """Metres to the nearest thing in which no grass grows."""
    g = town.ground
    room = np.full((tl.H, tl.W), REACH)

    def block(s):
        r = s["r"] if "r" in s else np.hypot(s["hx"], s["hz"])
        x0, x1 = (min(max(int((v - tl.X0) / tl.STEP), 0), tl.W) for v in (s["x"] - r - REACH, s["x"] + r + REACH))
        z0, z1 = (min(max(int((v - tl.Z0) / tl.STEP), 0), tl.H) for v in (s["z"] - r - REACH, s["z"] + r + REACH))
        w = np.s_[z0:z1, x0:x1]
        if room[w].size:
            room[w] = np.minimum(room[w], tl.away(s, tl.GX[w], tl.GZ[w]))

    for s in town.solids:
        block(s)
    for t in town.things:
        name = t["model"]
        if name in tl.HOUSES:
            (x0, z0), (x1, z1) = tl.HOUSES[name]["footprint"]["min"], tl.HOUSES[name]["footprint"]["max"]
            if name.startswith("bridge") or name == "mill_sails":
                continue
        elif name.startswith(THIN) or name not in tl.PROPS or tl.PROPS[name]["min"][1] > 0.15:
            continue
        else:
            (x0, _, z0), (x1, _, z1) = tl.PROPS[name]["min"], tl.PROPS[name]["max"]
            x0, z0, x1, z1 = x0 + 0.06, z0 + 0.06, x1 - 0.06, z1 - 0.06
        k = t["scale"]
        cx, cz = tl.to_world(t["x"], t["z"], t["yaw"], (x0 + x1) / 2 * k * t["stretch"], (z0 + z1) / 2 * k)
        block({"x": cx, "z": cz, "hx": max(x1 - x0, 0.05) / 2 * k * t["stretch"], "hz": max(z1 - z0, 0.05) / 2 * k, "yaw": t["yaw"]})
    water = np.minimum(np.maximum(g.stream_away - STREAM["water_width"] / 2, 0), np.maximum(g.pond - 0.97, 0) * 5)
    return np.minimum(room, water)


def under_floors(town):
    """The heights of the ground, below the floors of buildings that have one: raised
    stones of the street would stand out of them."""
    heights = town.ground.h.copy()
    for t in town.things:
        if t["model"] in FLOORS:
            (x0, z0), (x1, z1) = (tl.HOUSES[t["model"]]["footprint"][k] for k in ("min", "max"))
            cx, cz = tl.to_world(t["x"], t["z"], t["yaw"], (x0 + x1) / 2, (z0 + z1) / 2)
            room = {"x": cx, "z": cz, "hx": (x1 - x0) / 2 - 0.2, "hz": (z1 - z0) / 2 - 0.2, "yaw": t["yaw"]}
            heights = np.where(tl.away(room, tl.GX, tl.GZ) <= 0, heights - BELOW_FLOOR, heights)
    return heights


def main():
    town = tl.Town()
    with open(os.path.join(tl.HERE, "town_layout.json"), encoding="utf-8") as f:
        layout = json.load(f)
    if len(layout["things"]) != len(town.things):
        sys.exit("town_layout.json is older than the design: run town_layout.py first")
    g = town.ground
    cobble = inside(g.surface == 2)
    earth = inside(g.surface == 1)
    # The bed of the stream, and the rim of the pond.
    earth = np.maximum(earth, np.maximum(2.05 - g.stream_away, (1.12 - g.pond) * 5))
    byte = lambda v: np.clip(np.round(v), 0, 255).astype(np.uint8)  # noqa: E731
    picture = np.stack([byte(128 + 32 * cobble), byte(128 + 32 * earth), byte(64 * clearance(town))], 2)
    os.makedirs(OUT, exist_ok=True)
    write_png(os.path.join(OUT, "surface.png"), tl.W, tl.H, 8, 2, b"".join(b"\0" + row.tobytes() for row in picture), b"")
    low, high = layout["terrain"]["height_min"], layout["terrain"]["height_max"]
    grey = np.clip(np.round((under_floors(town) - low) / (high - low) * 65535), 0, 65535).astype(">u2")
    write_png(os.path.join(OUT, "ground.png"), tl.W, tl.H, 16, 0, b"".join(b"\0" + row.tobytes() for row in grey), b"")

    models = {}
    # The game makes its own puddles, and only when it rains.
    layout["things"] = [t for t in layout["things"] if t[0] != "puddle"]
    for t in layout["things"]:
        sway = SWAY.get(t[0])
        own = (tl.PROPS.get(t[0]) or {}).get("sway")
        if own:
            sway = (own["strength"], own["flutter"], own["root"])
        models[t[0]] = {"sway": sway} if sway else {}
    # Two lines, west and east of the gate; together they go around the town, up to the sea.
    lines = []
    for x0, z0, x1, z1 in TOWN_WALL:
        if not lines or lines[-1][-1] != [x0, z0]:
            lines.append([[x0, z0]])
        lines[-1].append([x1, z1])
    if len(lines) != 2:
        sys.exit(f"the town wall has {len(lines)} parts instead of 2")
    wall = lines[0][::-1] + lines[1]
    data = {"version": VERSION, "heights": layout["terrain"], "wall": wall, "woods": WOODS, "stream": layout["stream"],
            "columns": layout["columns"], "models": dict(sorted(models.items())), "things": layout["things"]}
    text = json.dumps(tl.tidy(data), separators=(",", ":"), ensure_ascii=False)
    text = text.replace('"things":[', '\n"things":[\n').replace('"models":{', '\n"models":{\n').replace("],[", "],\n[").replace('},"', '},\n"')
    with open(os.path.join(OUT, "layout.json"), "w", encoding="utf-8", newline="\n") as f:
        f.write(text + "\n")
    print(f"WROTE {len(layout['things'])} things of {len(models)} models, wall {wall}")


if __name__ == "__main__":
    main()
