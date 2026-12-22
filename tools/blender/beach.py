"""The shore south of the town: sand, sea floor, their height map, and where
the things of shore.py stand.

Shore coordinates: x along the coast, d = metres from the edge of the town
towards the sea, height 0 = the ground of the town. In Blender d is -Y, in the
game +Z, so every piece is placed at (0, 0, southern edge of the town).
"""

import json
import math
import os
import random

import numpy as np
from mathutils import Vector

import kit
from kit import Model
from paint import smooth
from paint import _write as write_png

HALF = 60.0  # Half the width.
DEPTH = 76.0  # From the town to the outer edge, 60 m of it under water.
WATER = -0.6
WATERLINE = 16.0  # d where the sand meets still water, on average.
PIER_X, PIER_D = 8.0, 8.0  # The land end of the pier.
STEP = 0.25  # Metres between two samples of the height map.

_D = np.arange(-6.0, DEPTH + 6.0, 0.05)
_POINTS = ((-6, 0), (0, 0), (2, 0.04), (4.6, 0.40), (6.0, 0.30), (8.2, 0.05), (26.0, WATER - 10 / 12), (40.0, -4.0),
           (52.0, -5.4), (DEPTH + 6, -6.4))
_kernel = np.exp(-0.5 * (np.arange(-60, 61) * 0.05 / 0.7) ** 2)
_PROFILE = np.convolve(np.pad(np.interp(_D, *zip(*_POINTS)), 60, "edge"), _kernel / _kernel.sum(), "valid")


def path(x):
    """1 where people walk through the dune to the pier."""
    return 1 - smooth(1.9, 5.0, np.abs(np.asarray(x, float) - PIER_X))


def height(x, d):
    """Of the sand. At x = -60 and 60 it is the plain profile, so that
    beach_outer continues it on both sides."""
    x, d = np.broadcast_arrays(np.asarray(x, float), np.asarray(d, float))
    inner = 1 - smooth(44.0, HALF - 0.5, np.abs(x))
    wander = 1.3 * np.sin(x * 0.075 + 0.6) + 0.6 * np.sin(x * 0.21 + 2.0)
    shifted = d - wander * inner * smooth(5.0, 14.0, d) * (1 - smooth(45.0, 70.0, d))
    h = np.interp(shifted, _D, _PROFILE)
    # Hollows between the dunes, shallow cusps at the waterline, bars.
    bumps = 0.13 * np.sin(x * 0.33 + 1.1) * np.sin(x * 0.12) * np.exp(-((d - 5.0) / 2.6) ** 2)
    bumps = bumps + 0.045 * np.sin(x * 0.72 + 0.4 * np.sin(x * 0.17)) * np.exp(-((d - WATERLINE) / 4.0) ** 2)
    bumps = bumps + 0.22 * np.sin(x * 0.11 + d * 0.16) * np.sin(d * 0.21 + 1) * smooth(24.0, 38.0, d)
    h = h + bumps * inner
    h = h - path(x) * (np.maximum(h, 0) + 0.05) * (1 - smooth(9.0, 13.0, d))
    return h * smooth(0.0, 1.6, d)


def normal(x, d, e=0.15):
    a = (height(x + e, d) - height(x - e, d)) / (2 * e)
    b = (height(x, d + e) - height(x, d - e)) / (2 * e)
    return Vector((-float(a), float(b), 1.0)).normalized()  # Blender's y is -d.


def rows():
    """Closer together where it matters: dune and waterline."""
    return np.concatenate([np.arange(0, 28, 1.0), np.arange(28, 44, 2.0), np.arange(44, DEPTH + 0.1, 4.0)])


TURF = 0.03  # The grass lies this far above the sand.


def turf_depth(x):
    """How far the grass reaches; its picture is stretched to that."""
    inner = 1 - float(smooth(44.0, HALF - 0.5, abs(x)))
    reach = 5 + inner * (1.15 * math.sin(x * 0.31 + 0.8) + 0.75 * math.sin(x * 0.83 + 2.0))
    return reach / (1 + 1.6 * float(path(x)))


def terrain(m, left, right, step=1.0):
    xs, ds = np.linspace(left, right, round((right - left) / step) + 1), rows()

    def sheet(material, ds, lift, place):
        points = [(x, -d, float(height(x, d)) + lift(d)) for d in ds for x in xs]
        n = len(xs)
        faces = [(j * n + i, (j + 1) * n + i, (j + 1) * n + i + 1, j * n + i + 1)
                 for j in range(len(ds) - 1) for i in range(n - 1)]
        uvs = [place(points[k][0], -points[k][1]) for f in faces for k in f]
        m.mesh(points, faces, material, 0xFFFFFF, uvs=uvs, vary=0.0, corner=False,
               normals=lambda p: normal(p.x, max(-p.y, 0.0)))
    # The grass of the town ends on the dune; at the path it ends at once. Its
    # picture is that of ground_grass and continues it: 5 m, from d = 0 on.
    sheet("sand", ds, lambda d: -TURF * (1 - float(smooth(0.0, 6.0, d))), lambda x, d: (x / 4, -d / 4))
    sheet("turf", ds[ds <= 7], lambda d: 0.0 if d == 0 else TURF,
          lambda x, d: (x / 5, 1 - min(d / turf_depth(x), 0.985)))


def piece(name, left, right, step=1.0):
    m = Model(name, 200)
    m.sinks = True
    terrain(m, left, right, step)
    return m


def beach_west():
    return piece("beach_west", -60, -20)


def beach_middle():
    return piece("beach_middle", -20, 20)


def beach_east():
    return piece("beach_east", 20, 60)


def beach_outer():
    """60 m of straight beach, to continue at x = -120..-60, 60..120 and so
    on; its middle is x = 0."""
    m = Model("beach_outer", 201)
    m.sinks = True
    global height
    real = height
    height = lambda x, d: real(np.full_like(np.asarray(x, float), HALF), d)
    try:
        terrain(m, -30, 30, 5.0)
    finally:
        height = real
    return m


# --- height map --------------------------------------------------------------

def save_height_map():
    """beach.height.png: 16 bits, grey, linear. beach.height.json: its place.
    To change the format, change only this function."""
    w, h = round(2 * HALF / STEP) + 1, round(DEPTH / STEP) + 1
    x, d = np.meshgrid(np.linspace(-HALF, HALF, w), np.linspace(0, DEPTH, h))
    values = height(x, d)
    low, high = math.floor(values.min() * 10) / 10, math.ceil(values.max() * 10) / 10
    data = np.round((values - low) / (high - low) * 65535).astype(">u2")
    body = b"".join(b"\0" + row.tobytes() for row in data)
    write_png(os.path.join(kit.MODELS, "beach.height.png"), w, h, 16, 0, body, b"")
    about = {"version": 1, "image": "beach.height.png", "size": [w, h],
             "min": [-HALF, 0.0], "max": [HALF, DEPTH], "axes": ["x", "z"],
             "origin": "land edge of the beach: add the position of the beach models",
             "samples": "on the corners: pixel (i, j) is at min + (i, j) / (size - 1) * (max - min); row 0 is the land",
             "height_min": low, "height_max": high, "height": "height_min + value / 65535 * (height_max - height_min)",
             "water_level": WATER}
    with open(os.path.join(kit.MODELS, "beach.height.json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(about, f, indent=1)
        f.write("\n")
    print(f"HEIGHT {w} x {h}, {low} .. {high} m, one step is {(high - low) / 65535 * 1000:.2f} mm", flush=True)


# --- where things stand ------------------------------------------------------

def layout():
    """[model, x, height, d, degrees about the vertical axis, scale]"""
    r = random.Random(12)
    out = []

    def put(name, x, d, angle=0.0, scale=1.0, on="sand", lift=0.0):
        z = {"sand": float(height(x, d)), "water": WATER, "zero": 0.0}[on] + lift
        out.append([name, round(x, 2), round(z, 3), round(d, 2), round(angle, 1), round(scale, 2)])
    for name in ("beach_west", "beach_middle", "beach_east"):
        put(name, 0, 0, on="zero")
    for x in (-90, 90):
        put("beach_outer", x, 0, on="zero")
    put("pier", PIER_X, PIER_D, on="zero")
    deck = lambda name, x, y, angle=0.0, scale=1.0: put(name, PIER_X + x, PIER_D + y, angle, scale, "zero")
    deck("crate", -1.0, 13.2, 12)
    deck("crate", -0.95, 14.1, -20, 0.8)
    deck("fish_crate", 0.95, 14.6, 85)
    deck("fishing_net", 0.75, 17.0, 30, 0.8)
    deck("rope_coil", -1.0, 19.3, 0)
    deck("barrel", 1.12, 11.2)
    put("boat", PIER_X - 2.9, PIER_D + 16.6, 6, on="water")
    put("boat_sail", PIER_X + 3.0, PIER_D + 19.0, 176, on="water")
    put("boat_upturned", -9.5, 9.6, 83)
    put("net_rack", -17.5, 8.6, 8)
    put("fishing_net", -15.0, 10.6, 100)
    put("rope_coil", -12.6, 9.0, 40)
    put("fish_crate", -14.2, 8.4, 20)
    put("shore_posts", 23.0, 21.5, 10, on="water")
    put("shore_posts", -6.0, 23.0, 200, on="water")
    for i in range(5):  # From the sand into the sea at the eastern end.
        put("breakwater", 50.0 + (0.4 if i % 2 else -0.3), 16.0 + 5.6 * i, 180 * (i % 2) + r.uniform(-5, 5), on="water")
    for x, d, name, s in ((-33, 19.5, "sea_rock", 1.1), (-35.5, 21.6, "sea_rock_flat", 1.2), (-30.4, 22.5, "sea_rock_flat", 0.9),
                          (-50, 20.0, "sea_rock", 1.4), (-52.5, 24.0, "sea_rock", 1.0), (-47.5, 18.0, "sea_rock_flat", 1.1),
                          (33.0, 20.5, "sea_rock_flat", 1.0), (35.0, 22.8, "sea_rock", 0.9), (46.0, 17.5, "sea_rock_flat", 0.9)):
        put(name, x, d, r.uniform(0, 360), s, "water")
    for x, d, s in ((-56, 9, 1.2), (-43, 12, 0.7), (57, 9.5, 1.1), (39, 11.5, 0.6)):
        put("rock_flat", x, d, r.uniform(0, 360), s, lift=-0.05)
    for x, d, a in ((-24, 9.4, 15), (17, 9.8, -25), (31, 9.0, 160), (-40, 8.8, -8)):
        put("driftwood", x, d, a, r.uniform(0.85, 1.15))
    for i in range(46):
        put(r.choice(["beach_pebbles", "beach_pebbles", "beach_shells"]), -58 + 2.55 * i + r.uniform(-0.8, 0.8),
            r.uniform(12.6, 16.2), r.uniform(0, 360), r.uniform(0.8, 1.3), lift=-0.005)
    for i in range(22):
        put("seaweed_washed", -56 + 5.2 * i + r.uniform(-2, 2), r.uniform(12.6, 14.2), r.uniform(0, 360), r.uniform(0.7, 1.2))
    for i in range(44):
        x, d, scale = r.uniform(-58, 58), r.uniform(26.5, 37), r.uniform(0.8, 1.4)
        if WATER - float(height(x, d)) > 0.9 * scale:  # Its tips stay under water.
            put("seaweed", x, d, r.uniform(0, 360), scale)
    for i in range(120):
        x, d = r.uniform(-59, 59), r.triangular(3.0, 9.0, 5.2)
        if float(path(x)) < 0.2 and not -19.5 < x < -7 or d < 4.5 and float(path(x)) < 0.2:
            put("grass_dune", x, d, r.uniform(0, 360), r.uniform(0.7, 1.25), lift=-0.01)
    return out


def save_layout():
    file = os.path.join(os.path.dirname(os.path.abspath(__file__)), "shore_layout.json")
    with open(file, "w", encoding="utf-8", newline="\n") as f:
        f.write('{\n"version": 1,\n"columns": ["model", "x", "y", "z", "degrees", "scale"],\n"things": [\n'
                + ",\n".join(json.dumps(row) for row in layout()) + "\n]\n}\n")


ALL = [beach_west, beach_middle, beach_east, beach_outer]
