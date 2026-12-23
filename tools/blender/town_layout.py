"""The design of the town. The game's map is made from it.

    blender -b --factory-startup --python tools/blender/town_layout.py

writes town_layout.json (everything that stands, streets, people), town.height.png
(where feet go: with the decks of the bridges and of the pier), town.ground.png (the
ground as it is drawn: open under the decks) and town.height.json (their place), checks the
design and prints a report. If it found no problem, `town_export.py` then writes the game's
files under data/maps from these. `town_plan.py` draws the pictures.

Coordinates are the game's: x east, z south towards the sea, y up, metres. The sea
begins where it always did: the town ends at z = 40 at height 0, and there the
beach's own height map (beach.py) goes on, unchanged. Yaw 0 looks along +z, 90 along +x.

The design itself, one place for every decision, is in town_design.py, the townsfolk
with their days are in town_people.py. Heights are given only for streets, squares,
walls and the stream; between them the ground is stretched like a cloth (`relax`).
A building stands as high as the ground before its door.
"""

import heapq
import json
import math
import os
import random
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import numpy as np  # noqa: E402

import beach  # noqa: E402
import town_export  # noqa: E402
from paint import _write as write_png  # noqa: E402
from town_design import (AREAS, ARRIVAL, BANK_PLANTS, EARTH_FLOORS, BOUNDS, BRIDGES, BUILDINGS, FENCES, FIELD, GATHER, LOOSE, NPCS, PORTAL, ROWS, SEA_EDGE, SIGNS, SPAWN,  # noqa: E402
                         STAIRS, STREAM, STREETS, TOWN_WALL, VERGE_PLANTS, VERGES, WALLS, WATER, WOODS)
from town_people import PEOPLE, SPOTS, build_people  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
STEP = 0.25  # Metres between two samples; the beach's own.
MAX_SLOPE = 40.0  # [terrain] of game.toml.
WADING = 0.5
STREET_LIMIT = 15.0  # Degrees, on streets.
STAIR_LIMIT = 30.0  # On the ramps under stairs.
RADIUS = 0.4  # Of a player.
HEIGHTS = (-6.5, 17.5)  # Black and white in the height maps.

with open(os.path.join(HERE, "town_buildings.json"), encoding="utf-8") as f:
    HOUSES = json.load(f)["models"]
with open(os.path.join(HERE, "props.json"), encoding="utf-8") as f:
    PROPS = {p["name"]: p for p in json.load(f)["models"]}


def _old(name, x0, z0, x1, z1, high, triangles, blocks=True, door=None):
    """Models older than the two lists."""
    HOUSES[name] = {"footprint": {"min": [x0, z0], "max": [x1, z1]}, "outline": {"min": [x0, z0], "max": [x1, z1]}, "height": high, "marks": {},
                    "doors": [{"x": door[0], "y": 0.0, "z": door[1], "yaw": 0.0}] if door else [], "old": True}


for _name in ("house", "house_stone", "house_thatched"):
    _old(_name, -5.0, -4.0, 5.0, 4.0, 6.32, 0, door=(-2.2, 4.0))
_old("well", -1.5, -1.35, 1.5, 1.35, 3.08, 4062)
for _name, _r, _box in (("tree", 0.35, 2.0), ("tree_oak", 0.45, 3.1), ("tree_conifer", 0.35, 2.2), ("bush", 0.6, 0.9), ("barrel", 0.36, 0.36),
                        ("rock", 0.8, 0.9), ("rock_flat", 1.0, 1.2), ("rock_tall", 0.75, 0.9), ("signpost", 0.15, 0.8), ("hay_bale", 0.65, 0.65),
                        ("crate", 0.42, 0.4), ("fishing_net", 0, 0.7), ("rope_coil", 0, 0.3), ("fish_crate", 0.4, 0.4), ("net_rack", 1.0, 1.0),
                        ("boat", 0, 1.0), ("boat_upturned", 1.0, 1.3), ("grass_tall", 0, 0.3), ("flowers_red", 0, 0.4), ("flowers_blue", 0, 0.4),
                        ("beach_stones", 0, 1.2), ("grass_dune", 0, 0.3)):
    PROPS[_name] = {"name": _name, "mount": "ground", "min": [-_box, 0, -_box], "max": [_box, 1.0, _box], "size": {"x": 2 * _box, "z": 2 * _box, "height": 1.0},
                    "blocks": [{"x": 0, "z": 0, "radius": _r}] if _r else [], "old": True}

PROPS["market_stall"] = {"name": "market_stall", "mount": "ground", "min": [-1.4, 0, -0.94], "max": [1.4, 2.67, 0.94], "size": {"x": 2.8, "z": 1.88, "height": 2.67},
                         "blocks": [{"x": 0.0, "z": 0.0, "width": 2.8, "depth": 1.4}], "old": True}

# What really blocks inside the footprint of buildings one can walk into: x0, z0, x1, z1.
SOLID = {
    "forge": [(-5.5, -3.75, -1.0, 3.75), (-1.0, -3.75, 5.5, -1.5), (1.35, -0.55, 2.15, 0.15), (1.2, 3.35, 1.7, 3.75), (4.9, 3.2, 5.5, 3.75), (4.2, -0.4, 5.5, 0.6)],
    "market_hall": [(x - 0.32, z - 0.32, x + 0.32, z + 0.32) for x in (-5.3, -1.77, 1.77, 5.3) for z in (-3.3, 3.3)],
    "woodcutter": [(-6.0, -4.0, 1.2, -1.4), (1.2, -4.0, 6.0, -1.0), (1.2, 1.4, 6.0, 4.0), (-5.6, 1.2, -3.3, 2.4), (-0.9, 1.6, 0.0, 2.6), (-2.2, 0.0, -1.7, 0.5)],
    "town_gate": [(-5.5, -2.5, -1.2, 2.5), (2.4, -2.5, 5.5, 2.5)],
    "churchyard_gate": [(-1.6, -0.8, -0.95, 0.8), (0.95, -0.8, 1.6, 0.8)],
    "house_corner": [(-5.5, -3.0, 5.5, 3.0), (-5.5, 3.0, -0.8, 5.5)],
    "tavern": [(-7.0, -4.5, 7.0, 4.5), (0.6, 5.0, 6.6, 7.6)],
    "town_hall": [(-6.5, -4.75, 6.5, 4.75), (-2.3, 5.9, -1.6, 6.3), (1.6, 5.9, 2.3, 6.3)],
    "boathouse": [(-3.0, -5.0, 3.0, -4.4), (-3.0, -5.0, -2.5, 5.0), (2.5, -5.0, 3.0, 5.0)],
    "church": [(-5.0, -10.6, 5.0, 10.1)],
    "bridge_stone": [], "bridge_wood": [], "tannery_vats": [(-3.0, -2.0, 3.0, 2.0)],
    "stairs_2": [(-1.6, -1.0, -1.25, 1.0), (1.25, -1.0, 1.6, 1.0)], "stairs_4": [(-1.6, -2.0, -1.25, 2.0), (1.25, -2.0, 1.6, 2.0)],
}
# Where things may lean on a wall, where that is not simply the edge of the
# footprint: side -> [(from, to, distance of the wall)].
FACES = {
    "house_corner": {"front": [(-5.3, -0.9, 5.5), (2.5, 5.3, 3.0)], "right": [(-2.9, 2.9, 5.5)], "left": [(-2.9, 5.3, 5.5)]},
    "house_stair": {"front": [(-4.2, 4.2, 4.6)], "right": [(-3.1, 3.1, 4.5)], "left": [(-3.1, 2.4, 4.5)]},
    "tavern": {"front": [(-6.8, 0.2, 4.5)], "right": [(-4.4, 4.4, 7.0)], "left": [(-4.4, 4.4, 7.0)]},
    "town_hall": {"front": [(-6.4, -2.5, 4.75), (2.5, 6.4, 4.75)], "right": [(-4.6, 4.6, 6.5)], "left": [(-4.6, 4.6, 6.5)]},
    "forge": {"front": [(-5.4, -1.1, 3.75)], "right": []},
    "church": {"front": [(-3.4, -1.0, 10.6), (1.0, 3.4, 10.6)], "left": [(-5.0, 6.0, 5.0)], "right": [(-6.0, 5.0, 5.0)]},
    "mill": {"front": [(-1.8, 1.8, 3.4)]},
}


# --- the ground --------------------------------------------------------------

X0, Z0, X1, Z1 = FIELD
W, H = round((X1 - X0) / STEP) + 1, round((Z1 - Z0) / STEP) + 1
XS, ZS = np.linspace(X0, X1, W), np.linspace(Z0, Z1, H)
GX, GZ = np.meshgrid(XS, ZS)


def window(x0, z0, x1, z1):
    """The part of the grid around a rectangle."""
    i0, i1 = max(0, math.floor((x0 - X0) / STEP)), min(W, math.ceil((x1 - X0) / STEP) + 1)
    j0, j1 = max(0, math.floor((z0 - Z0) / STEP)), min(H, math.ceil((z1 - Z0) / STEP) + 1)
    return np.s_[max(j0, 0):max(j1, 0), max(i0, 0):max(i1, 0)]


def curve(points, step=0.25):
    """A smooth line through the points (any number of columns), evenly sampled in x and z."""
    p = np.array(points, float)
    if len(p) > 2:
        t = np.concatenate([[0], np.cumsum(np.sqrt(np.hypot(*(np.diff(p[:, :2], axis=0)).T)))])  # Centripetal.
        tangents = np.zeros_like(p)
        d = np.diff(p, axis=0) / np.diff(t)[:, None]
        w = np.diff(t)
        tangents[1:-1] = (d[:-1] * w[1:, None] + d[1:] * w[:-1, None]) / (w[1:] + w[:-1])[:, None]
        # Heights must not swing past their points.
        same = np.sign(d[:-1, 2:]) == np.sign(d[1:, 2:])
        tangents[1:-1, 2:] = np.where(same, tangents[1:-1, 2:], 0)
        tangents[0], tangents[-1] = d[0], d[-1]
        out = []
        for k in range(len(p) - 1):
            s = np.linspace(0, 1, 40, endpoint=False)[:, None]
            h = w[k]
            out.append((2 * s ** 3 - 3 * s ** 2 + 1) * p[k] + (s ** 3 - 2 * s ** 2 + s) * h * tangents[k]
                       + (3 * s ** 2 - 2 * s ** 3) * p[k + 1] + (s ** 3 - s ** 2) * h * tangents[k + 1])
        p = np.vstack(out + [p[-1:]])
    along = np.concatenate([[0], np.cumsum(np.hypot(*np.diff(p[:, :2], axis=0).T))])
    n = max(2, round(along[-1] / step) + 1)
    at = np.linspace(0, along[-1], n)
    return np.stack([np.interp(at, along, p[:, c]) for c in range(p.shape[1])], 1)


def near_line(line, reach):
    """Distance to a sampled line and its height there, everywhere within `reach`."""
    away, high = np.full((H, W), np.inf), np.zeros((H, W))
    for x, z, y in line:
        s = window(x - reach, z - reach, x + reach, z + reach)
        d = np.hypot(GX[s] - x, GZ[s] - z)
        better = d < away[s]
        away[s] = np.where(better, d, away[s])
        high[s] = np.where(better, y, high[s])
    return away, high


def to_world(x, z, yaw, lx, lz):
    a = math.radians(yaw)
    return x + lx * math.cos(a) + lz * math.sin(a), z - lx * math.sin(a) + lz * math.cos(a)


def to_local(x, z, yaw, gx, gz):
    a = math.radians(yaw)
    dx, dz = gx - x, gz - z
    return dx * math.cos(a) - dz * math.sin(a), dx * math.sin(a) + dz * math.cos(a)


def polygon(points):
    inside = np.zeros((H, W), bool)
    for (x0, z0), (x1, z1) in zip(points, points[1:] + points[:1]):
        if z0 != z1:
            crosses = (GZ > z0) != (GZ > z1)
            inside ^= crosses & (GX < (x1 - x0) * (GZ - z0) / (z1 - z0) + x0)
    return inside


def relax(h, fixed):
    """Fills what is not fixed with the smoothest ground between (every point is the
    mean of its neighbours), first on coarse grids, then on finer ones."""
    grids = [(h, fixed)]
    while min(grids[-1][0].shape) > 12:
        a, m = grids[-1]
        rows, columns = (a.shape[0] + 1) // 2, (a.shape[1] + 1) // 2
        total, count = np.zeros((rows, columns)), np.zeros((rows, columns))
        for dj in (0, 1):
            for di in (0, 1):
                v, k = a[dj::2, di::2], m[dj::2, di::2]
                total[: v.shape[0], : v.shape[1]] += v * k
                count[: v.shape[0], : v.shape[1]] += k
        grids.append((total / np.maximum(count, 1), count > 0))
    guess = np.zeros_like(grids[-1][0])
    for level in range(len(grids) - 1, -1, -1):
        a, m = grids[level]
        if guess.shape != a.shape:
            guess = np.repeat(np.repeat(guess, 2, 0), 2, 1)[: a.shape[0], : a.shape[1]]
        for _ in range(400 if level > 1 else 160):
            p = np.pad(np.where(m, a, guess), 1, "edge")
            guess = (p[1:-1, :-2] + p[1:-1, 2:] + p[:-2, 1:-1] + p[2:, 1:-1]) / 4
        guess = np.where(m, a, guess)
    return guess


def blur(a, sigma):
    r = math.ceil(3 * sigma)
    k = np.exp(-0.5 * (np.arange(-r, r + 1) / sigma) ** 2)
    k /= k.sum()
    for axis in (0, 1):
        p = np.pad(a, [(r, r) if i == axis else (0, 0) for i in (0, 1)], "edge")
        a = sum(w * (p[i:p.shape[0] - 2 * r + i] if axis == 0 else p[:, i:p.shape[1] - 2 * r + i]) for i, w in enumerate(k))
    return a


def wall_place(w):
    """Middle, yaw, length and lower height of a terrace wall."""
    return w["x"], w["z"], w["yaw"], w["length"], w["top"] - 1.98


class Ground:
    def __init__(self):
        fixed, h = np.zeros((H, W), bool), np.zeros((H, W))
        self.street = np.zeros((H, W), bool)  # Paved or beaten ground.
        self.lines = {name: curve(s["points"]) for name, s in STREETS.items()}
        # The macro shape between everything else.
        for x, z, y in ROWS:
            s = window(x - 0.5, z - 0.5, x + 0.5, z + 0.5)
            fixed[s], h[s] = True, y
        # Streets: where two meet, the nearer one counts more.
        total, weight = np.zeros((H, W)), np.zeros((H, W))
        self.surface = np.zeros((H, W), np.int8)  # 1 dirt, 2 cobble
        for name, s in STREETS.items():
            away, y = near_line(self.lines[name], s["width"] / 2 + 1.5)
            on = away <= s["width"] / 2 + 0.35
            w = np.where(on, 1 / (away ** 2 + 0.15), 0)
            total += w * y
            weight += w
            self.street |= away <= s["width"] / 2
            kind = {"dirt": 1, "cobble": 2, "sand": 0}[s["surface"]]
            self.surface = np.where(away <= s["width"] / 2, np.maximum(self.surface, kind), self.surface)
        on = weight > 0
        h[on], fixed[on] = (total / np.maximum(weight, 1e-9))[on], True
        for a in AREAS.values():
            on = polygon(a["points"])
            if a.get("slope"):  # Falls evenly: from one point to another.
                (xa, za, ya), (xb, zb, yb) = a["slope"]
                t = np.clip(((GX - xa) * (xb - xa) + (GZ - za) * (zb - za)) / ((xb - xa) ** 2 + (zb - za) ** 2), 0, 1)
                h[on] = (ya + t * (yb - ya))[on]
            else:
                h[on] = a["y"]
            fixed |= on
            self.street |= on & (a["surface"] != "grass")
            self.surface = np.where(on, {"grass": 0, "dirt": 1, "cobble": 2}[a["surface"]], self.surface)
        # The stream: its bed, and banks that start on both sides of it.
        self.stream = curve(STREAM["points"])
        away, y = near_line(self.stream, 6)
        self.stream_away = away
        bed = away <= STREAM["width"] / 2
        h[bed], fixed[bed] = (y + 0.12 * (away / (STREAM["width"] / 2)) ** 2)[bed], True
        self.surface[bed] = 0
        self.street &= ~bed
        p = STREAM["pond"]
        r = np.hypot((GX - p["x"]) / p["rx"], (GZ - p["z"]) / p["rz"])
        on = r < 1
        h[on], fixed[on] = (p["bed"] + (p["rim"] - p["bed"]) * r ** 3)[on], True
        self.pond = r
        # The land under the bridges' ends.
        for b in BRIDGES:
            lx, lz = to_local(b["x"], b["z"], b["yaw"], GX, GZ)
            half = HOUSES[b["model"]]["size"][0] / 2
            end = (np.abs(lx) >= half - b["foot"]) & (np.abs(lx) <= half + 0.8) & (np.abs(lz) <= 1.6)
            h[end], fixed[end] = b["y"], True
            under = (np.abs(lx) < half - b["foot"]) & (np.abs(lz) <= 2.2) & ~bed
            fixed[under] = False
            self.street &= ~under
            self.surface[under] = 0
        for s in STAIRS:
            self.ramp(s, h, fixed)
        self.hard = np.zeros((H, W), bool)
        for w in WALLS.values():
            x, z, yaw, length, low = wall_place(w)
            lx, lz = to_local(x, z, yaw, GX, GZ)
            on = np.abs(lx) <= length / 2
            for a, b, y in ((0.0, w.get("before", 1.0), low), (-w.get("behind", 1.0), 0.0, low + 1.98)):
                part = on & (lz > a) & (lz <= b) if a == 0.0 else on & (lz > a) & (lz <= b)
                part &= ~self.stairs_mask
                h[part], fixed[part] = y, True
            self.hard |= (np.abs(lx) <= length / 2 + 0.3) & (np.abs(lz) <= 1.2)
        sea = GZ >= SEA_EDGE
        h[sea], fixed[sea] = beach.height(np.clip(GX[sea], -beach.HALF, beach.HALF), np.clip(GZ[sea] - SEA_EDGE, 0, beach.DEPTH)), True
        self.hard |= sea
        self.h, self.fixed = relax(h, fixed), fixed
        self.base = self.h.copy()

    stairs_mask = np.zeros((H, W), bool)

    def ramp(self, s, h, fixed):
        """The ground under stairs, a little below the treads."""
        for (x0, z0, y0), (x1, z1, y1) in zip(s["points"], s["points"][1:]):
            long = math.hypot(x1 - x0, z1 - z0)
            t = ((GX - x0) * (x1 - x0) + (GZ - z0) * (z1 - z0)) / long
            off = np.abs((GX - x0) * (z1 - z0) - (GZ - z0) * (x1 - x0)) / long
            on = (t >= -0.01) & (t <= long + 0.01) & (off <= 1.5)
            h[on], fixed[on] = (y0 + (y1 - y0) * np.clip(t / long, 0, 1))[on], True
            self.stairs_mask = self.stairs_mask | on
            self.street |= on
            self.surface[on] = 2

    def pads(self, buildings):
        """Levels the ground under and before the buildings."""
        h, fixed = self.h, self.fixed
        for b in buildings:
            note = HOUSES[b["model"]]
            if b.get("free"):
                continue
            (x0, z0), (x1, z1) = note["footprint"]["min"], note["footprint"]["max"]
            lx, lz = to_local(b["x"], b["z"], b["yaw"], GX, GZ)
            m = 0.5
            under = (lx > x0 - m) & (lx < x1 + m) & (lz > z0 - m) & (lz < z1 + m)
            level = np.zeros_like(under)
            for d in note["doors"]:
                if d["y"] < 1 and (d["yaw"] == 0 or b.get("flat") or b["model"] == "house_stair"):
                    ax, az = to_world(d["x"], d["z"], d["yaw"], 0, 1.0)
                    level |= np.hypot(lx - ax, lz - az) < 1.5
            if b["model"] == "house_stair":
                level |= np.hypot(lx + 5.0, lz - 4.0) < 1.2
            level |= under & (lz > z1 - 2.0)
            if b.get("flat"):
                level |= under
            free = ~self.street & ~self.hard & ~self.stairs_mask
            some = under & free
            if b["id"] in EARTH_FLOORS:
                self.surface[(lx > x0) & (lx < x1) & (lz > z0) & (lz < z1)] = 1
            h[some] = (b["y"] + np.clip(self.base - b["y"], -0.9, 0.15))[some]
            h[level & free] = b["y"]
            fixed |= some | (level & free)
        # What was only loosely held before stays movable, so that the banks spread.
        self.h = relax(h, fixed)
        soft = blur(self.h, 1.6)
        keep = blur(self.hard.astype(float), 0.8) > 0.02
        mix = np.where(keep, 0.0, 1.0)
        level = self.h
        self.h = np.where(GZ >= SEA_EDGE, self.h, self.h + (soft - self.h) * mix)
        self.shoulders(level, mix, buildings)
        self.no_posts()

    def shoulders(self, level, mix, buildings):
        """Keeps banks beside streets off them: a street is smoothed only with itself,
        and for the next 0.75 m the ground falls or rises gently."""
        on = self.street & (GZ < SEA_EDGE)
        alone = blur(level * on, 1.6) / np.maximum(blur(on.astype(float), 1.6), 1e-9)
        on &= ~self.stairs_mask
        built = np.zeros((H, W), bool)  # Close to a house its own level counts.
        for b in buildings:
            (x0, z0), (x1, z1) = HOUSES[b["model"]]["footprint"]["min"], HOUSES[b["model"]]["footprint"]["max"]
            lx, lz = to_local(b["x"], b["z"], b["yaw"], GX, GZ)
            built |= (lx > x0 - 0.15) & (lx < x1 + 0.15) & (lz > z0 - 0.15) & (lz < z1 + 0.15)
        self.h = np.where(on, level + (alone - level) * mix, self.h)
        beside, known = np.where(on, self.h, 0.0), on
        for ring in range(1, 4):
            total, count = np.zeros((H, W)), np.zeros((H, W))
            for dj in (-1, 0, 1):
                for di in (-1, 0, 1):
                    k = np.roll(known, (dj, di), (0, 1))
                    total += np.where(k, np.roll(beside, (dj, di), (0, 1)), 0.0)
                    count += k
            new = ~known & (count > 0)
            beside = np.where(new, total / np.maximum(count, 1), beside)
            known = known | new
            free = new & ~built & ~self.hard & ~self.stairs_mask & (self.stream_away > STREAM["width"] / 2)
            room = 0.5 * STEP * ring
            self.h = np.where(free, np.clip(self.h, beside - room, beside + room), self.h)

    def no_posts(self):
        """Smooths single steep squares: nobody would see what stops them there."""
        for _ in range(40):
            steep = steepness(self.h) > math.tan(math.radians(MAX_SLOPE - 1))
            around = np.zeros((H, W), bool)
            for spots in clusters(steep):
                if len(spots) <= 12:
                    j0, i0 = spots.min(0)
                    j1, i1 = spots.max(0)
                    around[max(j0 - 1, 0):j1 + 3, max(i0 - 1, 0):i1 + 3] = True
            around &= ~self.hard & ~self.stairs_mask
            if not around.any():
                break
            self.h = np.where(around, blur(self.h, 1.0), self.h)

    def decks(self):
        """The ground for feet: with bridges and pier."""
        walk = self.h.copy()
        for b in BRIDGES:
            lx, lz = to_local(b["x"], b["z"], b["yaw"], GX, GZ)
            half = HOUSES[b["model"]]["size"][0] / 2
            on = (np.abs(lx) <= half) & (np.abs(lz) <= b["deck"] / 2 + 0.13)
            rise = b["rise"] * (1 - (lx / half) ** 2)
            walk[on] = (b["y"] + rise)[on]
        on = (GX >= beach.PIER_X - 1.62) & (GX <= beach.PIER_X + 1.62) & (GZ >= SEA_EDGE + beach.PIER_D) & (GZ <= SEA_EDGE + beach.PIER_D + 22)
        walk[on] = 0.0
        # Its land end lies a little above the sand: no step at the corners.
        deck = np.argwhere(on)
        (j0, i0), (_, i1) = deck.min(0), deck.max(0)
        for j, i in [(j0 - 1, i) for i in range(i0 - 1, i1 + 2)] + [(j, i) for j in range(j0, j0 + 3) for i in (i0 - 1, i1 + 1)]:
            walk[j, i] /= 2
        return walk

    def at(self, x, z, h=None):
        h = self.h if h is None else h
        i, j = min(max((x - X0) / STEP, 0), W - 1.001), min(max((z - Z0) / STEP, 0), H - 1.001)
        a, b = int(i), int(j)
        u, v = i - a, j - b
        return float((h[b, a] * (1 - u) + h[b, a + 1] * u) * (1 - v) + (h[b + 1, a] * (1 - u) + h[b + 1, a + 1] * u) * v)


def steepness(h):
    """Of every cell, as gamedata's `steepest_squared`: a tangent."""
    dx, dz = np.diff(h, axis=1) / STEP, np.diff(h, axis=0) / STEP
    return np.sqrt(np.maximum(dx[:-1] ** 2, dx[1:] ** 2) + np.maximum(dz[:, :-1] ** 2, dz[:, 1:] ** 2))


def clusters(mask):
    """Squares that touch, also at corners: an array of (row, column) for each."""
    left = {(int(j), int(i)) for j, i in np.argwhere(mask)}
    while left:
        todo = [left.pop()]
        for j, i in todo:  # Grows meanwhile.
            for n in ((j + a, i + b) for a in (-1, 0, 1) for b in (-1, 0, 1)):
                if n in left:
                    left.remove(n)
                    todo.append(n)
        yield np.array(todo)


# --- what stands on it -------------------------------------------------------

class Town:
    def __init__(self):
        self.problems, self.things, self.solids = [], [], []
        self.ground = Ground()
        self.buildings = []
        for name, b in BUILDINGS.items():
            b = dict(b, id=name)
            if HOUSES[b["model"]].get("old"):
                b["flat"] = True  # The older houses have no foundation below the floor.
            if "y" not in b:
                doors = [d for d in HOUSES[b["model"]]["doors"] if d["y"] < 1 and d["yaw"] == 0]
                z1 = HOUSES[b["model"]]["footprint"]["max"][1]
                lx, lz = (doors[0]["x"], doors[0]["z"] + 1.4) if doors else (0, z1 + 1.0)
                if b["model"] == "house_stair":
                    lx, lz = -5.0, 4.0  # Its stair begins there.
                b["y"] = round(self.ground.at(*to_world(b["x"], b["z"], b["yaw"], lx, lz)) + b.get("raise", 0.02), 2)
            self.buildings.append(b)
        for b in self.buildings:
            if b["model"] == "mill_sails":
                b["y"] = next(m["y"] for m in self.buildings if m["model"] == "mill") + HOUSES["mill"]["marks"]["pivot"][1]
        self.ground.pads(self.buildings)
        self.by_id = {b["id"]: b for b in self.buildings}
        for b in self.buildings:
            self.put(b["model"], b["x"], b["z"], b["yaw"], y=b["y"], group="building", owner=b["id"])
        self.walls()
        for name, f in FENCES.items():
            self.fence(name, **f)
        self.dress()
        for p in LOOSE:
            self.put(p[0], *p[1:4], **(p[4] if len(p) > 4 else {}))
        self.lamps()
        self.signs()
        self.verges()
        self.wall_feet()

    def put(self, model, x, z, yaw=0.0, y=None, scale=1.0, slope=0.0, stretch=1.0, group="prop", owner="", up=0.0):
        note = PROPS.get(model)
        if y is None:
            y = self.ground.at(x, z)
            if note and note["blocks"] and slope == 0:
                # Stands on the lower side rather than in the air.
                (x0, _, z0), (x1, _, z1) = note["min"], note["max"]
                around = [self.ground.at(*to_world(x, z, yaw, a * 0.8 * scale, b * 0.8 * scale)) for a in (x0, x1) for b in (z0, z1)]
                if group in ("prop", "dress") and max(around) - min(around) > 0.45 and not model.startswith(("tree", "rock", "bush", "shrub", "hay_rick", "hay_sh", "beehives")):
                    self.problems.append(f"{model} at ({x:.1f}, {z:.1f}) stands on ground that differs by {max(around) - min(around):.2f} m")
                y = (y + sum(around) / 4) / 2 if max(around) - min(around) < 0.12 else y * 0.4 + min(around) * 0.6
        t = {"model": model, "x": x, "y": y + up, "z": z, "yaw": yaw, "scale": scale, "slope": slope, "stretch": stretch, "group": group, "owner": owner}
        self.things.append(t)
        high = 2.0
        if group == "building":
            foot = HOUSES[model]["footprint"]
            boxes = SOLID.get(model, [(*foot["min"], *foot["max"])])
            for x0, z0, x1, z1 in boxes:
                cx, cz = to_world(x, z, yaw, (x0 + x1) / 2, (z0 + z1) / 2)
                self.solids.append({"x": cx, "z": cz, "hx": (x1 - x0) / 2, "hz": (z1 - z0) / 2, "yaw": yaw, "height": HOUSES[model]["height"], "of": owner or model, "model": model, "group": group})
        elif note:
            # The open leaf of a gate does not block, or the way beside it is too narrow.
            for b in note["blocks"][:2] if model.endswith("_gate") else note["blocks"]:
                cx, cz = to_world(x, z, yaw, b["x"] * scale * stretch, b["z"] * scale)
                if "radius" in b:
                    self.solids.append({"x": cx, "z": cz, "r": b["radius"] * scale, "height": high, "of": model, "model": model, "group": group})
                else:
                    self.solids.append({"x": cx, "z": cz, "hx": b["width"] / 2 * scale * stretch, "hz": b["depth"] / 2 * scale, "yaw": yaw, "height": high, "of": model, "model": model, "group": group})
        return t

    def walls(self):
        for name, w in WALLS.items():
            x, z, yaw, length, low = wall_place(w)
            n4, rest = divmod(round(length), 4)
            pieces = ["terrace_wall_4"] * n4 + ["terrace_wall_2"] * (rest // 2)
            at = -length / 2
            for p in pieces:
                size = 4 if p.endswith("4") else 2
                self.put(p, *to_world(x, z, yaw, at + size / 2, 0), yaw, y=low, group="building", owner=name)
                at += size
            for end in w.get("pillars", (-1, 1)):
                self.put("terrace_wall_end", *to_world(x, z, yaw, end * (length / 2 + 0.25), 0), yaw, y=low, group="building", owner=name)
        for s in STAIRS:
            for model, x, z, yaw, y in s["flights"]:
                self.put(model, x, z, yaw, y=y, group="building", owner=s["name"])
        for x0, z0, x1, z1 in TOWN_WALL:
            long = math.hypot(x1 - x0, z1 - z0)
            n = round(long / 4)
            yaw = math.degrees(math.atan2(-(z1 - z0), x1 - x0))
            for k in range(n):
                t = (k + 0.5) / n
                x, z = x0 + (x1 - x0) * t, z0 + (z1 - z0) * t
                ends = [self.ground.at(x0 + (x1 - x0) * (k + e) / n, z0 + (z1 - z0) * (k + e) / n) for e in (0, 0.5, 1)]
                y = min(ends) * 0.5 + max(ends) * 0.5
                self.put("town_wall", x, z, yaw, y=round(y, 2), stretch=long / n / 4, group="building", owner="town_wall")

    def fence(self, name, kind, points, gates=(), closed=False, ends=True, open_gates=False):
        """Rows of 2 m sections (4 m for the churchyard's wall), sheared to follow the ground."""
        yard = kind == "churchyard_wall"
        size = 4.0 if yard else 2.0
        chain = points + points[:1] if closed else points
        rng = random.Random(name)
        for e, ((x0, z0), (x1, z1)) in enumerate(zip(chain, chain[1:])):
            long = math.hypot(x1 - x0, z1 - z0)
            n = max(1, round(long / size))
            yaw = math.degrees(math.atan2(-(z1 - z0), x1 - x0))
            for k in range(n):
                a, b = ((x0 + (x1 - x0) * t / n, z0 + (z1 - z0) * t / n) for t in (k, k + 1))
                ya, yb = self.ground.at(*a), self.ground.at(*b)
                slope = (yb - ya) / (long / n)
                if (e, k) in gates:
                    if yard or kind == "wall_dry" or open_gates:  # Simply open, with a post at both sides.
                        if not yard:
                            self.put(kind + "_post", *a, yaw, group="fence", owner=name, y=ya)
                        continue
                    self.put(f"{kind}_gate", *a, yaw, y=(ya + yb) / 2, stretch=long / n / 2, group="fence", owner=name)
                elif yard:
                    self.put(kind, (a[0] + b[0]) / 2, (a[1] + b[1]) / 2, yaw, y=(ya + yb) / 2, slope=slope, stretch=long / n / 4, group="building", owner=name)
                else:
                    model = kind + ("_b" if rng.random() < 0.14 and kind != "railing_iron" else "")
                    self.put(model, *a, yaw, y=ya, slope=slope, stretch=long / n / 2, group="fence", owner=name)
            if not yard:
                if e > 0 or closed:
                    self.put(f"{kind}_corner", x0, z0, yaw, group="fence", owner=name, y=self.ground.at(x0, z0))
                if e == len(chain) - 2 and not closed and ends:
                    self.put(f"{kind}_post", x1, z1, yaw, group="fence", owner=name, y=self.ground.at(x1, z1))

    def side(self, b, side):
        """The free stretches of a wall: (from, to, distance), and its yaw."""
        note = HOUSES[b["model"]]
        (x0, z0), (x1, z1) = note["footprint"]["min"], note["footprint"]["max"]
        turn = {"front": 0, "right": 90, "back": 180, "left": -90}[side]
        plain = {"front": (x0, x1, z1), "right": (-z1, -z0, x1), "back": (-x1, -x0, -z0), "left": (z0, z1, -x0)}[side]
        parts = FACES.get(b["model"], {}).get(side, [(plain[0] + 0.1, plain[1] - 0.1, plain[2])])
        for d in note["doors"]:
            t, out = to_local(0, 0, turn, d["x"], d["z"])
            cut = []
            for a, c, wall in parts:
                if abs(out - wall) < 1.0 and a < t + 0.95 and c > t - 0.95 and d["y"] < 1:
                    cut += [(a, t - 0.95, wall), (t + 0.95, c, wall)]
                else:
                    cut.append((a, c, wall))
            parts = [p for p in cut if p[1] - p[0] > 0.3]
        return parts, turn

    def dress(self):
        for b in self.buildings:
            for side in ("front", "right", "back", "left"):
                names = b.get(side, "").split()
                if not names:
                    continue
                parts, turn = self.side(b, side)
                left = names
                for a, c, wall in parts:
                    row, room = [], c - a
                    while left:
                        name = left[0]
                        if name == "|":  # The rest belongs beyond the door.
                            left = left[1:]
                            break
                        wide = 1.0 if name == "_" else PROPS[name]["max"][0] - PROPS[name]["min"][0]
                        if wide > room + 0.05:
                            break
                        row.append((name, wide))
                        room -= wide
                        left = left[1:]
                    gap = max(room, 0) / (len(row) + 1)
                    t = a
                    for name, wide in row:
                        t += gap
                        if name != "_":
                            p = PROPS[name]
                            wall_thing = p["mount"] == "wall"
                            back = {"ladder": 0.55, "garden_tools": 0.3, "wheel_broken": 0.15, "anchor_leaning": 0.35}.get(name)
                            out = wall + (0.03 if wall_thing else back if back else 0.12 - p["min"][2])
                            lx, lz = to_world(0, 0, turn, t - p["min"][0], out)
                            x, z = to_world(b["x"], b["z"], b["yaw"], lx, lz)
                            self.put(name, x, z, b["yaw"] + turn, y=min(b["y"], self.ground.at(x, z)) if wall_thing else None, group="dress", owner=b["id"])
                        t += wide
                if left:
                    self.problems.append(f"no room at the {side} of {b['id']} for {' '.join(left)}")

    def signs(self):
        for owner, sign, side, t, high in SIGNS:
            b = self.by_id[owner]
            parts, turn = self.side(b, side)
            wall = next((w for a, c, w in parts if a - 1.5 <= t <= c + 1.5), parts[0][2])
            x, z = to_world(b["x"], b["z"], b["yaw"], *to_world(0, 0, turn, t, wall + b.get("jut", 0.0)))
            yaw = b["yaw"] + turn
            if sign.startswith(("wall_", "hanging")):
                if sign.startswith("hanging"):
                    self.put("sign_bracket", x, z, yaw, y=b["y"] + high, group="dress", owner=owner)
                    x, z = to_world(x, z, yaw, 0, 0.52)
                self.put(sign, x, z, yaw, y=b["y"] + high - (0.02 if sign.startswith("hanging") else 0), group="dress", owner=owner)
                continue
            self.put("sign_bracket", x, z, yaw, y=b["y"] + high, group="dress", owner=owner)
            hx, hy, hz = PROPS["sign_bracket"]["empties"]["hang"]
            x, z = to_world(x, z, yaw, hx, hz)
            self.put(sign, x, z, yaw + 90, y=b["y"] + high + hy, group="dress", owner=owner)

    def lamps(self):
        """Lamps along the streets, every so many metres, on changing sides."""
        for name, s in STREETS.items():
            every, model = s.get("lamps", (0, ""))
            if not every:
                continue
            line = self.ground.lines[name]
            long = STEP * (len(line) - 1)
            side = s.get("lamp_side", 1)
            for k in range(int(long // every)):
                for shift in (0, 1.5, -1.5, 3, -3):
                    i = int(min(max((k + 0.5) * every + shift, 1), long - 1) / STEP)
                    a, b = line[i - 1], line[min(i + 1, len(line) - 1)]
                    dx, dz = (b - a)[:2] / math.hypot(*(b - a)[:2])
                    off = s["width"] / 2 + 0.25
                    x, z = line[i][0] - dz * off * side, line[i][1] + dx * off * side
                    beside = all(min(np.hypot(l[:, 0] - x, l[:, 1] - z)) > STREETS[o]["width"] / 2 + 0.2 for o, l in self.ground.lines.items())
                    if beside and self.clear(x, z, 0.75) and not any(polygon_has(a["points"], x, z) for a in AREAS.values()) and self.ground.stream_away[round((z - Z0) / STEP), round((x - X0) / STEP)] > 3:
                        self.put(model, x, z, math.degrees(math.atan2(dx, dz)) + 90, group="lamp", owner=name)
                        break
                side = -side

    def verges(self):
        rng = random.Random(11)
        for name, every in VERGES.items():
            bank = name == "stream"
            line = self.ground.stream if bank else self.ground.lines[name]
            for k in range(int(STEP * len(line) // every)):
                for _ in range(8):
                    i = min(max(int((k + rng.uniform(0.2, 0.8)) * every / STEP), 2), len(line) - 3)
                    dx, dz = (line[i + 2] - line[i - 2])[:2] / math.hypot(*(line[i + 2] - line[i - 2])[:2])
                    off = (rng.uniform(1.7, 2.6) if bank else STREETS[name]["width"] / 2 + rng.uniform(1.0, 2.6)) * rng.choice((-1, 1))
                    x, z = line[i][0] - dz * off, line[i][1] + dx * off
                    j, c = round((z - Z0) / STEP), round((x - X0) / STEP)
                    if self.ground.surface[max(j - 3, 0):j + 4, max(c - 3, 0):c + 4].any() or self.ground.stream_away[j, c] < (1.6 if bank else 3) or self.ground.pond[j, c] < 1.1 or not self.clear(x, z, 1.0):
                        continue
                    if any(math.hypot(t["x"] - x, t["z"] - z) < 1.8 for t in self.things if t["group"] in ("dress", "prop", "verge")):
                        continue
                    self.put(rng.choice(BANK_PLANTS if bank else VERGE_PLANTS), x, z, rng.uniform(0, 360), scale=rng.uniform(0.35, 0.8) if bank else 1.0, group="verge", owner=name)
                    break

    def wall_feet(self):
        """Sprigs where walls meet grass."""
        rng = random.Random(12)
        for b in self.buildings:
            if b.get("free") or b["model"] in ("town_gate", "woodcutter", "market_hall"):
                continue
            for side in ("front", "right", "back", "left"):
                parts, turn = self.side(b, side)
                for a, c, wall in parts:
                    for k in range(int((c - a + 0.2) // 2)):
                        if rng.random() < 0.3:
                            continue
                        t = a + 1 + 2 * k
                        p = [to_world(b["x"], b["z"], b["yaw"], *to_world(0, 0, turn, t + e, wall + 0.04)) for e in (-1, 0, 1)]
                        ys = [self.ground.at(*q) for q in p]
                        x, z = p[1]
                        if self.ground.surface[round((z - Z0) / STEP), round((x - X0) / STEP)]:
                            continue
                        self.put("wall_foot", x, z, b["yaw"] + turn, y=ys[1], slope=(ys[2] - ys[0]) / 2, group="verge", owner=b["id"])

    def clear(self, x, z, r):
        for b in self.buildings:
            for d in HOUSES[b["model"]]["doors"]:
                ax, az = to_world(b["x"], b["z"], b["yaw"], *to_world(d["x"], d["z"], d["yaw"], 0, 0.8))
                if math.hypot(ax - x, az - z) < 1.3:
                    return False
        return all(away(s, x, z) > r for s in self.solids)


def polygon_has(points, x, z):
    inside = False
    for (x0, z0), (x1, z1) in zip(points, points[1:] + points[:1]):
        if (z > z0) != (z > z1) and x < (x1 - x0) * (z - z0) / (z1 - z0) + x0:
            inside = not inside
    return inside


def away(s, x, z):
    """Distance from a solid."""
    if "r" in s:
        return max(np.hypot(x - s["x"], z - s["z"]) - s["r"], 0) if np.isscalar(x) else np.maximum(np.hypot(x - s["x"], z - s["z"]) - s["r"], 0)
    lx, lz = to_local(s["x"], s["z"], s["yaw"], x, z)
    return np.hypot(np.maximum(np.abs(lx) - s["hx"], 0), np.maximum(np.abs(lz) - s["hz"], 0))


# --- the check ---------------------------------------------------------------

class Check:
    """Works on cells of 0.25 m, whose middles are the places."""

    def __init__(self, town):
        self.town, g = town, town.ground
        self.walk = np.round((g.decks() - HEIGHTS[0]) / (HEIGHTS[1] - HEIGHTS[0]) * 65535) / 65535 * (HEIGHTS[1] - HEIGHTS[0]) + HEIGHTS[0]
        self.slope = steepness(self.walk)
        lowest = np.minimum(np.minimum(self.walk[:-1, :-1], self.walk[1:, :-1]), np.minimum(self.walk[:-1, 1:], self.walk[1:, 1:]))
        self.cx, self.cz = np.meshgrid(XS[:-1] + STEP / 2, ZS[:-1] + STEP / 2)
        ok = (self.slope <= math.tan(math.radians(MAX_SLOPE))) & (lowest >= WATER - WADING)
        # Where feet cannot go because of the ground, seen by the middle of a character.
        self.ground_ok = ok
        near = ~ok
        for _ in range(1):
            p = np.pad(near, 1)
            near = p[1:-1, 1:-1] | p[:-2, 1:-1] | p[2:, 1:-1] | p[1:-1, :-2] | p[1:-1, 2:]
        self.room = np.full(ok.shape, 9.0)  # Distance to the nearest solid thing.
        self.room[near] = 0.3
        (bx0, bz0), (bx1, bz1) = BOUNDS
        edge = np.minimum(np.minimum(self.cx - bx0, bx1 - self.cx), np.minimum(self.cz - bz0, bz1 - self.cz))
        self.room = np.minimum(self.room, np.maximum(edge, 0))
        for s in town.solids:
            r = s["r"] if "r" in s else math.hypot(s["hx"], s["hz"])
            w = self.cells(s["x"] - r - 2, s["z"] - r - 2, s["x"] + r + 2, s["z"] + r + 2)
            self.room[w] = np.minimum(self.room[w], away(s, self.cx[w], self.cz[w]))
        for x0, z0, x1, z1 in WOODS:
            w = self.cells(x0, z0, x1, z1)
            self.room[w] = 0
        self.free = self.room >= RADIUS
        self.reached = self.flood(SPAWN)

    def cells(self, x0, z0, x1, z1):
        n, m = self.room.shape
        i = [min(max(round((v - X0) / STEP), 0), m) for v in (x0, x1)]
        j = [min(max(round((v - Z0) / STEP), 0), n) for v in (z0, z1)]
        return np.s_[j[0]:j[1], i[0]:i[1]]

    def cell(self, x, z):
        return min(max(int((z - Z0) / STEP), 0), H - 2), min(max(int((x - X0) / STEP), 0), W - 2)

    def flood(self, start):
        out = np.zeros_like(self.free)
        todo = [self.cell(*start)]
        out[todo[0]] = True
        free = self.free
        while todo:
            j, i = todo.pop()
            for a, b in ((j + 1, i), (j - 1, i), (j, i + 1), (j, i - 1)):
                if 0 <= a < H - 1 and 0 <= b < W - 1 and free[a, b] and not out[a, b]:
                    out[a, b] = True
                    todo.append((a, b))
        return out

    def nearest(self, x, z, within=3.0):
        """The nearest reachable place and how far it is."""
        s = self.cells(x - within, z - within, x + within, z + within)
        d = np.where(self.reached[s], np.hypot(self.cx[s] - x, self.cz[s] - z), np.inf)
        k = np.unravel_index(np.argmin(d), d.shape)
        return (float(self.cx[s][k]), float(self.cz[s][k])), float(d[k])

    def run(self):
        t, g, bad = self.town, self.town.ground, list(self.town.problems)
        facts = []
        # Doors.
        self.doors = []
        for b in t.buildings:
            if b["model"] in ("mill_sails", "boathouse", "woodcutter", "harbour_light"):
                continue
            for d in HOUSES[b["model"]]["doors"]:
                lx, lz = to_world(d["x"], d["z"], d["yaw"], 0, 0.55)
                if b["model"] == "house_stair" and d["y"] > 1:
                    lx, lz = -5.0, 4.0  # The foot of its stair.
                if b["model"] == "town_gate" and d["yaw"] == 0:
                    lz += 0.2
                before = to_world(b["x"], b["z"], b["yaw"], lx, lz)
                (_, far) = self.nearest(*before)
                self.doors.append({"building": b["id"], "at": before})
                if far > 0.6:
                    bad.append(f"door of {b['id']} is {far:.1f} m from walkable ground")
                y = g.at(*to_world(b["x"], b["z"], b["yaw"], lx, lz))
                if abs(y - b["y"]) > 0.2:
                    bad.append(f"door of {b['id']}: ground {y - b['y']:+.2f} m against the floor")
        facts.append(f"{len(self.doors)} doors checked from the spawn point")
        # Footprints against each other and against streets.
        solid = [b for b in t.buildings if b["model"] not in ("mill_sails",)]
        for i, a in enumerate(solid):
            pa = corners(a)
            for b in solid[i + 1:]:
                if math.hypot(a["x"] - b["x"], a["z"] - b["z"]) < 25 and overlap(pa, corners(b)) > 0.03:
                    bad.append(f"{a['id']} and {b['id']} overlap by {overlap(pa, corners(b)):.2f} m")
            if a.get("free") or a["model"] == "town_gate":
                continue
            lx, lz = to_local(a["x"], a["z"], a["yaw"], GX, GZ)
            (x0, z0), (x1, z1) = HOUSES[a["model"]]["footprint"]["min"], HOUSES[a["model"]]["footprint"]["max"]
            on = (lx > x0) & (lx < x1) & (lz > z0) & (lz < z1) & g.street
            if on.any():
                bad.append(f"{a['id']} covers {on.sum() * STEP * STEP:.1f} m2 of street")
            # Buried or in the air.
            edge = (lx > x0 - 0.1) & (lx < x1 + 0.1) & (lz > z0 - 0.1) & (lz < z1 + 0.1) & ~((lx > x0 + 0.3) & (lx < x1 - 0.3) & (lz > z0 + 0.3) & (lz < z1 - 0.3))
            low, top = float((g.h[edge] - a["y"]).min()), float((g.h[edge] - a["y"]).max())
            if low < -1.5 or top > a.get("buried", 0.45):
                bad.append(f"ground around {a['id']} is {low:+.2f} .. {top:+.2f} m against its floor")
        # Slopes.
        for name, s in STREETS.items():
            line = g.lines[name]
            worst = [(self.slope[self.cell(x, z)], x, z) for x, z, _ in line if not self.on_deck(x, z)]
            v, x, z = max(worst)
            limit = s.get("limit", STREET_LIMIT)
            facts.append(f"{s['title']}: {STEP * (len(line) - 1):.0f} m long, {line[0][2]:.1f} to {line[-1][2]:.1f} m, steepest {math.degrees(math.atan(v)):.1f} degrees")
            if math.degrees(math.atan(v)) > limit:
                bad.append(f"{name} is {math.degrees(math.atan(v)):.1f} degrees steep at ({x:.1f}, {z:.1f})")
            tight = [(self.room[self.cell(x, z)], x, z) for x, z, _ in line[6:-6] if not self.on_deck(x, z) and "sand" != s["surface"]]
            v, x, z = min(tight, default=(9, 0, 0))
            if v < 0.7:
                bad.append(f"{name} is narrow at ({x:.1f}, {z:.1f}): {v:.2f} m to the side")
        cells = g.street[:-1, :-1] & self.ground_ok & ~g.stairs_mask[:-1, :-1]
        steep = cells & (self.slope > math.tan(math.radians(STREET_LIMIT + 3)))
        facts.append(f"street ground steeper than {STREET_LIMIT + 3:.0f} degrees: {steep.sum() * STEP * STEP:.1f} m2 of {cells.sum() * STEP * STEP:.0f} m2")
        for s in STAIRS:
            for (x0, z0, y0), (x1, z1, y1) in zip(s["points"], s["points"][1:]):
                a = math.degrees(math.atan(abs(y1 - y0) / math.hypot(x1 - x0, z1 - z0)))
                if a > STAIR_LIMIT:
                    bad.append(f"{s['name']} is {a:.0f} degrees steep")
        # Pockets.
        closed = self.free & ~self.reached
        pockets = []
        while closed.any():
            j, i = np.argwhere(closed)[0]
            one = np.zeros_like(closed)
            todo = [(j, i)]
            one[j, i] = True
            while todo:
                a, b = todo.pop()
                for c, d in ((a + 1, b), (a - 1, b), (a, b + 1), (a, b - 1)):
                    if 0 <= c < H - 1 and 0 <= d < W - 1 and closed[c, d] and not one[c, d]:
                        one[c, d] = True
                        todo.append((c, d))
            closed &= ~one
            area = one.sum() * STEP * STEP
            if area > 0.75:
                k = np.argwhere(one).mean(0)
                pockets.append((area, X0 + k[1] * STEP, Z0 + k[0] * STEP))
        self.pockets = sorted(pockets, reverse=True)
        for area, x, z in self.pockets:
            if z > SEA_EDGE or not polygon_has([(w[0], w[1]) for w in TOWN_WALL[:7]] + [TOWN_WALL[6][2:]] + [w[2:] for w in TOWN_WALL[:6:-1]] + [TOWN_WALL[7][:2]], x, z):
                facts.append(f"outside the town, closed and meant to be: {area:.0f} m2 around ({x:.0f}, {z:.0f})")
                continue
            bad.append(f"closed pocket of {area:.1f} m2 around ({x:.1f}, {z:.1f})")
        # People and arrival.
        for what, (x, z), r in [("spawn", SPAWN, 3.0), ("arrival from the meadow", ARRIVAL, 1.0)] + [(n["npc"], n["at"], 0.5) for n in NPCS]:
            s = self.cells(x - r, z - r, x + r, z + r)
            slope = math.degrees(math.atan(float(self.slope[s].max())))
            if slope > 6 or not self.free[self.cell(x, z)]:
                bad.append(f"{what} at ({x:.1f}, {z:.1f}): slope {slope:.1f} degrees, free: {bool(self.free[self.cell(x, z)])}")
        x, z = PORTAL["at"]
        if not self.reached[self.cell(x, z)]:
            bad.append("the portal cannot be reached")
        s = self.cells(GATHER[0] - 12, GATHER[1] - 12, GATHER[0] + 12, GATHER[1] + 12)
        open_ground = self.reached[s] & (np.hypot(self.cx[s] - GATHER[0], self.cz[s] - GATHER[1]) < GATHER[2])
        facts.append(f"gathering place: {open_ground.sum() * STEP * STEP:.0f} m2 free of {math.pi * GATHER[2] ** 2:.0f} m2, radius {GATHER[2]} m")
        end = self.nearest(beach.PIER_X, SEA_EDGE + 29.0)
        if end[1] > 1:
            bad.append("the end of the pier cannot be reached")
        land = GZ[:-1, :-1] < SEA_EDGE
        inside = land & (self.cz > -100) & (np.abs(self.cx) < BOUNDS[1][0])
        facts.append(f"land heights {g.h[:, :][(GZ < SEA_EDGE) & (GZ > -100) & (np.abs(GX) < BOUNDS[1][0])].min():.1f} .. {g.h[(GZ < SEA_EDGE) & (GZ > -100) & (np.abs(GX) < BOUNDS[1][0])].max():.1f} m; "
                     f"{self.reached[inside].sum() * STEP * STEP:.0f} m2 of {inside.sum() * STEP * STEP:.0f} m2 inside the walls can be walked on")
        return facts, bad

    def on_deck(self, x, z):
        for b in BRIDGES:
            lx, lz = to_local(b["x"], b["z"], b["yaw"], x, z)
            if abs(lx) < HOUSES[b["model"]]["size"][0] / 2 + 0.5 and abs(lz) < 3:
                return True
        return False


def corners(b):
    foot = HOUSES[b["model"]]["footprint"]
    (x0, z0), (x1, z1) = foot["min"], foot["max"]
    return [to_world(b["x"], b["z"], b["yaw"], *p) for p in ((x0, z0), (x1, z0), (x1, z1), (x0, z1))]


def overlap(a, b):
    """How deep two convex outlines reach into each other, 0 if they do not."""
    least = math.inf
    for p in (a, b):
        for (x0, z0), (x1, z1) in zip(p, p[1:] + p[:1]):
            n = np.array([z1 - z0, x0 - x1]) / math.hypot(x1 - x0, z1 - z0)
            u, v = [np.dot(q, n) for q in a], [np.dot(q, n) for q in b]
            least = min(least, max(u) - min(v), max(v) - min(u))
    return max(least, 0.0)


# --- files -------------------------------------------------------------------

def save_map(name, h):
    low, high = HEIGHTS
    assert low <= h.min() and h.max() <= high, (h.min(), h.max())
    data = np.round((h - low) / (high - low) * 65535).astype(">u2")
    write_png(os.path.join(HERE, name), W, H, 16, 0, b"".join(b"\0" + row.tobytes() for row in data), b"")


def tidy(v):
    if isinstance(v, float):
        return round(v, 3)
    if isinstance(v, dict):
        return {k: tidy(x) for k, x in v.items()}
    return [tidy(x) for x in v] if isinstance(v, (list, tuple)) else v


def triangles(things):
    from collections import Counter
    count, total = Counter(t["model"] for t in things), 0
    for name, n in count.items():
        with open(os.path.join(beach.kit.MODELS, name + ".gltf"), encoding="utf-8") as f:
            g = json.load(f)
        total += n * sum(g["accessors"][p["indices"]]["count"] // 3 for m in g["meshes"] for p in m["primitives"])
    return total, count


def save(town, check, people, report):
    g = town.ground
    save_map("town.height.png", g.decks())
    save_map("town.ground.png", g.h)
    terrain = {"min": [X0, Z0], "max": [X1, Z1], "height_min": HEIGHTS[0], "height_max": HEIGHTS[1], "water_level": WATER}
    with open(os.path.join(HERE, "town.height.json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump({"version": 1, "image": "town.height.png", "drawn": "town.ground.png", "size": [W, H], "axes": ["x", "z"], **terrain,
                   "height": "height_min + value / 65535 * (height_max - height_min)",
                   "note": "`image` is for walking: the decks of the bridges and the pier are in it. `drawn` is the same ground without them. "
                           "From z = 40 on both hold the beach of assets/models/beach.height.png."}, f, indent=1)
        f.write("\n")
    marks = []
    for t in town.things:  # Lamps and lit places, for the client's lights.
        empties = (PROPS.get(t["model"]) or {}).get("empties") or HOUSES.get(t["model"], {}).get("marks", {})
        for name, p in empties.items():
            if name.split("_")[0] in ("lantern", "fire"):
                x, z = to_world(t["x"], t["z"], t["yaw"], p[0], p[2])
                marks.append([name.split("_")[0], x, t["y"] + p[1], z, t["model"]])
    solids = [{k: v for k, v in s.items()} for s in town.solids]
    data = {
        "version": 1,
        "axes": "the game's: x, y up, z to the sea; metres; yaw in degrees, 0 looks along +z, 90 along +x",
        "bounds": {"min": BOUNDS[0], "max": BOUNDS[1]}, "terrain": terrain, "sea_edge": SEA_EDGE,
        "spawn": {"at": SPAWN, "y": g.at(*SPAWN), "radius": 3.0}, "gather": {"at": GATHER[:2], "radius": GATHER[2]},
        "arrival": {"at": ARRIVAL, "y": g.at(*ARRIVAL)}, "portal": {**PORTAL, "y": g.at(*PORTAL["at"])},
        "npcs": [{**n, "fixed": True, "y": g.at(*n["at"])} for n in NPCS],
        "streets": {k: {"title": s["title"], "width": s["width"], "surface": s["surface"], "line": g.lines[k][::8].tolist() + [g.lines[k][-1].tolist()]} for k, s in STREETS.items()},
        "areas": {k: {"title": a["title"], "surface": a["surface"], "points": a["points"]} for k, a in AREAS.items()},
        "earth_floors": EARTH_FLOORS,
        "stairs": [{"name": s["name"], "title": s["title"], "points": s["points"]} for s in STAIRS],
        "stream": {"line": g.stream[::8].tolist(), "width": STREAM["water_width"], "depth": STREAM["depth"], "pond": STREAM["pond"]},
        "buildings": [{"id": b["id"], "title": b["title"], "model": b["model"], "x": b["x"], "y": b["y"], "z": b["z"], "yaw": b["yaw"]} for b in town.buildings],
        "doors_note": "where one stands before each door", "doors": check.doors,
        "columns": ["model", "x", "y", "z", "yaw", "scale", "slope", "stretch", "group", "owner"],
        "columns_note": "slope: metres up per metre along the model's own +x (y += x * slope); stretch: factor along its own x",
        "things": [[t["model"], t["x"], t["y"], t["z"], t["yaw"], t["scale"], t["slope"], t["stretch"], t["group"], t["owner"]] for t in town.things],
        "lights": marks, "obstacles": solids, "woods": WOODS, "people": people, "report": report}
    text = json.dumps(tidy(data), separators=(",", ":"), ensure_ascii=False)
    for key in ('"things":[', '"obstacles":[', '"lights":[', '"people":{', '"spots":{', '"cast":[', '"meeting":[', '"buildings":[', '"doors":['):
        text = text.replace(key, "\n" + key + "\n")
    for a, b in (("],[", "],\n["), ("},{", "},\n{")):
        text = text.replace(a, b)
    with open(os.path.join(HERE, "town_layout.json"), "w", encoding="utf-8", newline="\n") as f:
        f.write(text + "\n")


def design():
    town = Town()
    check = Check(town)
    return town, check


def main():
    town, check = design()
    facts, bad = check.run()
    people, more, worse = build_people(town, check)
    facts, bad = facts + more, bad + worse
    total, count = triangles(town.things)
    facts.append(f"{len(town.things)} objects of {len(count)} models, {total} triangles")
    print("REPORT")
    for f in facts:
        print("  ", f)
    print(f"PROBLEMS {len(bad)}")
    for b in bad:
        print("  !", b)
    save(town, check, people, {"facts": facts, "problems": bad})
    if not bad:
        town_export.main()
    sys.stdout.flush()


if __name__ == "__main__":
    main()
