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
DEPTH = 76.0  # From the town to the outer edge.
WATER = -0.6
WATERLINE = 16.0  # d where the sand meets still water in the plain profile.
PIER_X, PIER_D = 8.0, 8.0  # The land end of the pier.
STEP = 0.25  # Metres between two samples of the height map.
SAND = 5.0  # Metres that one repetition of the sand's picture covers.

_D = np.arange(-60.0, DEPTH + 6.0, 0.05)


def _rounded(points):
    kernel = np.exp(-0.5 * (np.arange(-60, 61) * 0.05 / 0.7) ** 2)
    return np.convolve(np.pad(np.interp(_D, *zip(*points)), 60, "edge"), kernel / kernel.sum(), "valid")


# The cross-section that makes the surf work: 1 in 12 where the waves run up.
_SEA = ((26.0, WATER - 10 / 12), (40.0, -4.0), (52.0, -5.4), (DEPTH + 6, -6.4))
_PLAIN = _rounded(((-6, 0), (0, 0), (2, 0.04), (4.6, 0.40), (6.0, 0.30), (8.2, 0.05)) + _SEA)
_FACE = _rounded(((-6, 0.05), (8.2, 0.05)) + _SEA)  # Without the dune.
_DUNE = _PLAIN - _FACE

# The plan: where the water line runs. A rocky head, a wide shallow bay, a broad
# point, the small bay of the pier, a sandy spit, and a narrow bay behind it.
_LINE = ((-60, 16), (-55, 17), (-47, 23.5), (-41, 20.5), (-34, 12.5), (-26, 9.6), (-19, 11.0), (-9, 18.5), (-3, 17.5), (4, 13.2),
         (10, 13.0), (17, 16.4), (24, 22.0), (30, 27.6), (35, 26.4), (40, 18.6), (46, 11.6), (51, 10.8), (56, 14.6), (60, 16))
_X = np.arange(-HALF, HALF + 0.01, 0.1)


def inner(x):
    """0 at both ends, where the plain profile goes on."""
    return 1 - smooth(48.0, HALF - 0.5, np.abs(x))


def wave(x, length, phase):
    """Uneven to and fro, -1..1; `length` is that of one swing in metres."""
    a = np.asarray(x, float) * 2 * math.pi / length
    return 0.6 * np.sin(a + phase) + 0.4 * np.sin(a * 1.618 + 2.3 * phase + 0.7 * np.sin(a * 0.41 + phase))


def _water_line():
    xs, ds = np.array(_LINE, float).T
    i = np.clip(np.searchsorted(xs, _X, side="right") - 1, 0, len(xs) - 2)
    line = ds[i] + (ds[i + 1] - ds[i]) * smooth(0.0, 1.0, (_X - xs[i]) / (xs[i + 1] - xs[i]))
    kernel = np.exp(-0.5 * (np.arange(-80, 81) * 0.1 / 2.2) ** 2)
    line = np.convolve(np.pad(line, 80, "edge"), kernel / kernel.sum(), "valid")
    small = 0.9 * wave(_X, 17.0, 1.0) + 0.45 * wave(_X, 7.3, 2.0) + 0.16 * wave(_X, 3.4, 0.5)
    return WATERLINE + (line - WATERLINE) * (1 - smooth(HALF - 5, HALF - 0.5, np.abs(_X))) + small * inner(_X)


_L = _water_line()


def _softer(metres):
    kernel = np.exp(-0.5 * (np.arange(-300, 301) * 0.1 / metres) ** 2)
    smoother = np.convolve(np.pad(_L, 300, "edge"), kernel / kernel.sum(), "valid")
    return WATERLINE + (smoother - WATERLINE) * (1 - smooth(HALF - 12, HALF - 0.5, np.abs(_X)))


# The farther from the water line, the less the ground knows of its corners.
_LINES = np.array([_L, _softer(1.5), _softer(3.0), _softer(5.0), _softer(7.0)])
_SLANTS = np.gradient(np.array([_softer(2.5), _softer(3.0), _softer(4.0), _softer(5.0), _softer(7.0)]), _X, axis=1) * inner(_X)


def from_line(x, d):
    """Metres from the water line, positive in the sea, straight across it."""
    place = np.clip((x + HALF) / 0.1, 0, len(_X) - 1.001)
    i = place.astype(int)
    a = place - i
    level = np.clip(np.abs(d - (_LINES[2][i] + (_LINES[2][i + 1] - _LINES[2][i]) * a)) / 4.0, 0, 3.999)
    k = level.astype(int)
    b = level - k
    b = b * b * (3 - 2 * b)

    def look(table):
        return ((table[k, i] * (1 - a) + table[k, i + 1] * a) * (1 - b)
                + (table[k + 1, i] * (1 - a) + table[k + 1, i + 1] * a) * b)
    return (d - look(_LINES)) / np.hypot(1.0, look(_SLANTS))


def lean(x, d):
    """The spit is bent to the east by the waves, so it is not the same x."""
    return x - 0.26 * np.clip(d - 15.0, 0, 16) * np.exp(-((x - 32.0) / 9.0) ** 2) * inner(x)


def line(x):
    return np.interp(x, _X, _L)


def path(x):
    """1 where people walk through the dune to the pier."""
    return 1 - smooth(1.9, 5.0, np.abs(np.asarray(x, float) - PIER_X))


def height(x, d):
    """Of the sand. At x = -60 and 60 it is the plain profile, so that
    beach_outer continues it on both sides."""
    x, d = np.broadcast_arrays(np.asarray(x, float), np.asarray(d, float))
    part = inner(x)
    at = lean(x, d)
    # Across the water line the slope is the same whichever way that runs.
    near = WATERLINE + from_line(at, d)
    far = smooth(34.0, 72.0, d)
    s = near + (d - near) * far
    h = np.interp(s, _D, _FACE)

    crest = 4.6 + part * (0.055 * (line(x) - WATERLINE) + 0.8 * wave(x, 19.0, 0.3))
    size = 1 + part * (0.035 * np.clip(line(x) - WATERLINE, -9, 3) - 0.18 + 0.28 * wave(x, 13.0, 1.4))
    h = h + size * np.interp(4.6 + (d - crest) / (1 + 0.25 * part * wave(x, 23.0, 2.0)), _D, _DUNE)
    # Hollows and low mounds on the wide parts, cusps at the water line.
    dry = smooth(6.0, 8.0, d) * (1 - smooth(5.0, 9.0, s))
    more = 0.10 * dry * (0.6 + wave(x + 0.6 * d, 11.0, 0.9) * wave(d - 0.3 * x, 9.0, 2.2))
    more = more + 0.04 * np.sin(x * 0.72 + 0.4 * np.sin(x * 0.17)) * np.exp(-((s - WATERLINE) / 4.0) ** 2)
    # A bar where the sea begins, cut by channels: in the big bay, at the pier
    # and behind the spit. Waves break on it, or pass between.
    gaps = np.exp(-((x + 25.0) / 5.5) ** 2) + np.exp(-((x - 8.0) / 8.0) ** 2) + np.exp(-((x - 46.0) / 5.0) ** 2)
    ridge = 29.5 + 2.6 * wave(x, 31.0, 1.1)
    more = more + 0.62 * np.clip(1 - 1.15 * gaps, 0, 1) * np.exp(-((s - ridge) / 2.7) ** 2) * (1 - far)
    more = more - 0.55 * np.clip(gaps, 0, 1) * smooth(19.0, 25.0, s) * (1 - smooth(32.0, 42.0, s))
    more = more + 0.42 * wave(x + 0.5 * d, 37.0, 0.4) * wave(d - 0.35 * x, 27.0, 1.9) * smooth(27.0, 38.0, d) * (1 - smooth(66.0, 75.0, d))
    h = h + more * part
    h = h - path(x) * (np.maximum(h, 0) + 0.05) * (1 - smooth(9.0, 13.0, d))
    return h * smooth(0.0, 1.6, d)


def normal(x, d, e=0.15):
    a = (height(x + e, d) - height(x - e, d)) / (2 * e)
    b = (height(x, d + e) - height(x, d - e)) / (2 * e)
    return Vector((-float(a), float(b), 1.0)).normalized()  # Blender's y is -d.


def where(x, level, most=60.0):
    """How far out the sand is this high, seen from the sea."""
    ds = np.arange(0.0, most, 0.05)
    above = np.nonzero(height(x, ds) >= level)[0]
    return float(ds[above[-1]]) if len(above) else 0.0


def rows():
    """Closer together where it matters: from the dune to the end of the spit."""
    return np.concatenate([np.arange(0, 34, 1.0), np.arange(34, 46, 2.0), np.arange(46, DEPTH + 0.1, 5.0)])


TURF = 0.03  # The grass lies this far above the sand.


def turf_depth(x):
    """How far the grass reaches; its picture is stretched to that."""
    part = float(inner(x))
    reach = 5 + part * (0.17 * (float(line(x)) - WATERLINE) + 1.5 * float(wave(x, 21.0, 0.7)) + 1.0 * float(wave(x, 6.1, 1.9)))
    return min(max(reach, 1.6), 9.5) / (1 + 1.6 * float(path(x)))


def sand_place(x, d):
    """The ripples follow the water line, and wander, so that one does not see
    where the picture repeats."""
    part = float(inner(x) * (1 - smooth(34.0, 60.0, d)))
    u = x + part * (1.5 * float(wave(x + 0.4 * d, 23.0, 0.2)) + 1.1 * float(wave(d - 0.5 * x, 15.0, 1.3)))
    v = d + part * (1.6 * float(wave(x - 0.3 * d, 19.0, 2.4)) + 0.9 * float(wave(d + 0.8 * x, 13.0, 0.9)) - 0.55 * (float(line(x)) - WATERLINE))
    return u / SAND, -v / SAND


def sand_light(p):
    """Paler and darker patches, larger than the picture."""
    x, d = p.x, -p.y
    part = float(inner(x))
    f = 0.955 + part * 0.045 * float(wave(x + 0.5 * d, 17.0, 0.6) + 0.7 * wave(d - 0.6 * x, 10.0, 1.7)) / 1.7
    grey = part * math.exp(-((x + 47) / 7.5) ** 2) * float(smooth(6.0, 12.0, d))  # Grit between the rocks.
    return f * (1 - 0.13 * grey), f * (1 - 0.10 * grey), f * (1 - 0.03 * grey)


def terrain(m, left, right, step=1.0, reach=turf_depth):
    xs, ds = np.linspace(left, right, round((right - left) / step) + 1), rows()

    def sheet(material, xs, ds, lift, place, shade, wanted=lambda x, d: True):
        points = [(x, -d, float(height(x, d)) + lift(d)) for d in ds for x in xs]
        n = len(xs)
        faces = [(j * n + i, (j + 1) * n + i, (j + 1) * n + i + 1, j * n + i + 1)
                 for j in range(len(ds) - 1) for i in range(n - 1) if wanted((xs[i], xs[i + 1]), ds[j])]
        uvs = [place(points[k][0], -points[k][1]) for f in faces for k in f]
        m.mesh(points, faces, material, 0xFFFFFF, uvs=uvs, vary=0.0, corner=False, shade=shade,
               normals=lambda p: normal(p.x, max(-p.y, 0.0)))
    # The grass of the town ends on the dune; at the path it ends at once. Its
    # picture is that of ground_grass and continues it: 5 m, from d = 0 on.
    sheet("sand", xs, ds, lambda d: -TURF * (1 - float(smooth(0.0, 6.0, d))), sand_place, sand_light)
    fine = np.linspace(left, right, round(right - left) + 1)
    sheet("turf", fine, ds[ds <= 10], lambda d: 0.0 if d == 0 else TURF,
          lambda x, d: (x / 5, 1 - min(d / reach(x), 0.985)), None,
          lambda pair, d: d < max(map(reach, pair)))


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


def outer_turf(x):
    """As far at both ends, so that it goes on."""
    a = (x + 30) * math.pi / 30
    return 5 + 1.5 * math.sin(a + 0.5) - 1.5 * math.sin(0.5) + 0.9 * math.sin(3 * a) + 0.7 * math.sin(7 * a)


def beach_outer():
    """60 m of straight beach, to continue at x = -120..-60, 60..120 and so
    on; its middle is x = 0."""
    m = Model("beach_outer", 201)
    m.sinks = True
    global height
    real = height
    height = lambda x, d: real(np.full_like(np.asarray(x, float), HALF), d)
    try:
        terrain(m, -30, 30, 5.0, outer_turf)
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
    low, high = -6.5, 0.5  # The engine's demo knows them, too.
    assert low <= values.min() and values.max() <= high, (values.min(), values.max())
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
        d = float(d)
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
    put("boat_upturned", -7.5, 9.8, 80)
    put("net_rack", -14.6, 7.2, 14)
    put("fishing_net", -12.6, 9.9, 100)
    put("rope_coil", -10.7, 10.7, 40)
    put("fish_crate", -12.3, 7.6, 20)
    put("shore_posts", 20.0, line(20.0) + 5.0, 22, on="water")
    put("shore_posts", -4.5, line(-4.5) + 6.0, 200, on="water")

    # The rocky head in the west, and the mole that goes on from it, bending
    # towards the pier.
    for x, d, name, turn, s in ((-48.6, 20.6, "rock_ledge", 20, 1.0), (-42.6, 20.4, "rock_ledge", 205, 0.85),
                                (-51.5, 14.2, "rock_ledge", 110, 0.62), (54.6, 15.6, "rock_ledge", 300, 0.6)):
        put(name, x, d, turn, s, "water")
    x, d = -45.6, 23.4
    for i, turn in enumerate((4, 12, 24, 38, 52)):
        a = math.radians(turn)
        x, d = x + 2.8 * math.sin(a), d + 2.8 * math.cos(a)
        put("breakwater", x, d, 180 * (i % 2) + turn + r.uniform(-3, 3), on="water")
        x, d = x + 2.8 * math.sin(a), d + 2.8 * math.cos(a)
    for x, out_, name, s in ((-54.5, 2.5, "sea_rock", 1.3), (-52.6, 5.5, "sea_rock_flat", 1.2), (-50.4, 4.0, "sea_rock", 1.0),
                             (-55.8, 6.5, "sea_rock_flat", 0.9), (-41.0, 3.0, "sea_rock", 1.2), (-38.6, 1.6, "sea_rock_flat", 1.1),
                             (-39.4, 5.4, "sea_rock", 0.8), (-35.8, 2.6, "sea_rock_flat", 0.8), (-46.9, 1.0, "sea_rock_flat", 1.0),
                             (36.4, 3.2, "sea_rock_flat", 0.9), (52.3, 2.6, "sea_rock", 0.8), (56.6, 3.0, "sea_rock_flat", 1.0),
                             (57.5, 5.6, "sea_rock", 1.1), (-74, 3.0, "sea_rock", 1.4), (-77, 5.5, "sea_rock_flat", 1.3),
                             (81, 3.0, "sea_rock_flat", 1.3), (84, 5.0, "sea_rock", 1.2)):
        put(name, x, line(x) + out_, r.uniform(0, 360), s, "water")
    for x, d, name, s in ((-44.8, 14.0, "rock", 0.9), (-49.5, 11.0, "rock_flat", 1.0), (-39.5, 13.6, "rock_flat", 0.7), (-54.0, 9.2, "rock", 0.7),
                          (-46.0, 9.6, "rock_flat", 0.6), (51.0, 7.0, "rock_flat", 0.7), (57.0, 10.0, "rock", 0.8), (-73, 9.0, "rock_flat", 1.3),
                          (82, 9.6, "rock_flat", 1.2), (26.5, 13.5, "rock_flat", 0.5)):
        put(name, x, d, r.uniform(0, 360), s, lift=-0.05)
    # Stones where the head is, fewer towards its sides; a few at the small one.
    placed = []
    for middle, wide, count in ((-46.5, 6.2, 46), (55.0, 3.0, 9), (-24.0, 4.0, 5)):
        for _ in range(count * 6):
            x = r.gauss(middle, wide * 0.75)
            d = float(line(x)) + r.triangular(-9.0, 3.5, -1.5)
            if d > 7 and abs(x) < 59 and all(math.hypot(x - a, d - b) > 1.55 for a, b in placed) and count > 0:
                placed.append((x, d))
                count -= 1
                put("beach_stones", x, d, r.uniform(0, 360), r.uniform(0.75, 1.25), lift=-0.02)

    for x, d, a in ((-28.0, 6.4, 12), (18.5, 11.0, -35), (27.5, 19.5, 150), (-33.0, 9.2, -20), (47.5, 6.0, 5), (38.5, 9.0, 60)):
        put("driftwood", x, d, a, r.uniform(0.85, 1.2))
    # What the waves leave lies in heaps along the line that the last tide
    # reached, not evenly.
    def washed(count, low, high):
        while count:
            x = r.uniform(-59, 59)
            if float(wave(x, 13.0, 0.8 + 3 * low)) < r.uniform(-0.7, 0.9) or abs(x - PIER_X) < 1.0:
                continue
            count -= 1
            yield x, where(x, WATER + r.uniform(low, high))
    for x, d in washed(52, -0.03, 0.24):
        put(r.choice(["beach_pebbles", "beach_pebbles", "beach_shells"]), x, d, r.uniform(0, 360), r.uniform(0.7, 1.35), lift=-0.005)
    for x, d in washed(28, 0.12, 0.34):
        put("seaweed_washed", x, d, r.uniform(0, 360), r.uniform(0.65, 1.25))
    for x, d in washed(12, 0.35, 0.55):
        put("beach_shells", x, d, r.uniform(0, 360), r.uniform(0.8, 1.2), lift=-0.005)
    for _ in range(110):
        x, scale = r.uniform(-58, 58), r.uniform(0.8, 1.5)
        d = float(line(x)) + r.uniform(9, 24)
        if WATER - float(height(x, d)) > 0.9 * scale and wave(x + 0.4 * d, 14.0, 1.2) > 0.05 and abs(x - PIER_X) > 5:
            put("seaweed", x, d, r.uniform(0, 360), scale)  # Its tips stay under water.
    # Dune grass in clumps: around where the lawn ends, and scattered beyond.
    count = 0
    while count < 230:
        x = r.uniform(-59.5, 59.5)
        reach, wide = turf_depth(x), float(line(x))
        d = reach + r.triangular(-2.5, min(9.0, 0.55 * wide), 0.3)
        if (d < 1.2 or float(path(x)) > 0.15 or float(height(x, d)) < -0.12 or wave(x + 0.7 * d, 8.0, 2.6) < r.uniform(-0.9, 0.7)
                or -17.5 < x < -4.5 and d > 5.0):
            continue
        count += 1
        put("grass_dune", x, d, r.uniform(0, 360), r.uniform(0.65, 1.35), lift=-0.01)
    return out


def save_layout():
    file = os.path.join(os.path.dirname(os.path.abspath(__file__)), "shore_layout.json")
    with open(file, "w", encoding="utf-8", newline="\n") as f:
        f.write('{\n"version": 1,\n"columns": ["model", "x", "y", "z", "degrees", "scale"],\n"things": [\n'
                + ",\n".join(json.dumps(row) for row in layout()) + "\n]\n}\n")


ALL = [beach_west, beach_middle, beach_east, beach_outer]
