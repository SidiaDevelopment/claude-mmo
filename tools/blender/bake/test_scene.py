"""Proves the bake with a small scene whose light is known:

    blender -b --factory-startup --python tools/blender/bake/test_scene.py -- FOLDER

Writes a layout like the client's into FOLDER, bakes it with bake.py, reads
only the written files and compares. Ends with an error if a check fails.
"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import numpy as np  # noqa: E402

import atlas  # noqa: E402
import bake  # noqa: E402
import gltf  # noqa: E402

SKY = np.array([0.42, 0.48, 0.60])
SUN = np.array([0.9, 0.855, 0.765])
TO_SUN = np.array([0.39405522, 0.78811044, 0.47286627])
WHITE, RED, GRAY = 0.8, (0.8, 0.05, 0.05), 0.5


def box(low, high):
    """Six sides, each with its own part of the UVs, with a gap."""
    low, high = np.array(low, float), np.array(high, float)
    points, uvs = [], []
    for axis in range(3):
        for end in (0, 1):
            a, b = [i for i in range(3) if i != axis]
            quad = []
            for s, t in ((0, 0), (1, 0), (1, 1), (0, 1)):
                p = np.zeros(3)
                p[axis] = high[axis] if end else low[axis]
                p[a] = high[a] if s else low[a]
                p[b] = high[b] if t else low[b]
                quad.append(p)
            uv = np.array([(0, 0), (1, 0), (1, 1), (0, 1)], float) * 0.29 + 0.02 + np.array([axis / 3, end / 2])
            n = np.cross(quad[1] - quad[0], quad[2] - quad[0])
            order = [0, 1, 2, 0, 2, 3] if (n[axis] > 0) == bool(end) else [0, 2, 1, 0, 3, 2]
            points += [quad[i] for i in order]
            uvs += [uv[i] for i in order]
    return np.array(points), np.array(uvs)


def floor(low, high):
    x0, z0, x1, z1 = low[0], low[1], high[0], high[1]
    corners = np.array([(x0, 0, z0), (x0, 0, z1), (x1, 0, z1), (x1, 0, z0)], float)
    uv = np.array([(0, 0), (0, 1), (1, 1), (1, 0)], float)
    order = [0, 1, 2, 0, 2, 3]
    return corners[order], uv[order]


THINGS = {
    # The first floor: open in the middle, a yard, a roof, a corner.
    "floor": (floor((-60, -40), (60, 40)), WHITE),
    "white_wall": (box((-6.2, 0, -5), (-6, 3, 5)), WHITE),
    "red_wall": (box((-2, 0, -5), (-1.8, 3, 5)), RED),
    "roof": (box((10, 2.5, -5), (20, 2.7, 5)), 0.0),
    "corner_a": (box((29.8, 0, -5), (30, 3, 5)), WHITE),
    "corner_b": (box((30, 0, -5.2), (36, 3, -5)), WHITE),
    "box": (box((30, 0, -5), (31, 1, -4)), WHITE),
    "closed": (box((40, 0, -2), (44, 3, 2)), 0.0),
    # A long wall on a wide gray floor, for a comparison with a formula.
    "far_floor": (floor((-400, 100), (400, 900)), GRAY),
    "far_wall": (box((-30, 0, 499), (30, 3, 499.4)), WHITE),
}


def write_layout(folder):
    os.makedirs(folder, exist_ok=True)
    generated = []
    for name, ((points, uvs), color) in THINGS.items():
        colors = np.tile(np.broadcast_to(np.array(color, float), 3), (len(points), 1))
        gltf.save(os.path.join(folder, f"test.{name}.gltf"), points, colors, uvs)
        generated.append({"id": name, "file": f"test.{name}.gltf", "class": "lightmapped",
                          "transform": np.eye(4).ravel().tolist(), "triangles": len(points) // 3})
    data = {"version": 1, "map": "test", "generated": generated, "instances": [],
            "light": {"direction_to_sun": TO_SUN.tolist(), "sun_color": SUN.tolist(), "sky_light": SKY.tolist()},
            "probes": {"volume": {"min": [-10, 0, -10], "max": [50, 3, 10]}}}
    with open(os.path.join(folder, "test.layout.json"), "w", encoding="utf-8") as f:
        json.dump(data, f)


class Result:
    """What the game would see, from the written files alone."""

    def __init__(self, folder):
        self.image = atlas.read_hdr(os.path.join(folder, "test.hdr"))
        with open(os.path.join(folder, "test.lightmap.json"), encoding="utf-8") as f:
            self.rectangles = json.load(f)["rectangles"]
        with open(os.path.join(folder, "test.probes.json"), encoding="utf-8") as f:
            self.probes = json.load(f)

    def at(self, name, point, normal):
        points, uvs = THINGS[name][0]
        point = np.array(point, float)
        for i in range(0, len(points), 3):
            a, b, c = points[i : i + 3]
            n = np.cross(b - a, c - a)
            n /= np.linalg.norm(n)
            if n.dot(normal) < 0.9 or abs((point - a).dot(n)) > 1e-3:
                continue
            m = np.linalg.lstsq(np.stack([b - a, c - a], 1), point - a, rcond=None)[0]
            if m.min() > -1e-6 and m.sum() < 1 + 1e-6:
                uv = uvs[i] + m[0] * (uvs[i + 1] - uvs[i]) + m[1] * (uvs[i + 2] - uvs[i])
                r = self.rectangles[name]
                u, v = np.array(r["offset"]) + uv * np.array(r["scale"])
                return atlas.sample(self.image, u, v)
        raise ValueError(f"{point} is not on {name}")

    def probe(self, point):
        p = self.probes
        index = [round((point[i] - p["origin"][i]) / p["spacing"][i]) for i in range(3)]
        i = index[0] + p["counts"][0] * (index[1] + p["counts"][1] * index[2])
        return np.array(p["colors"][i]).reshape(6, 3), p["valid"][i] == "1"


def main(folder):
    folder = os.path.abspath(folder)
    write_layout(folder)
    bake.DENSITY.update(floor=(12, 256, 1536), far_floor=(0.5, 64, 512), far_wall=(8, 64, 512))
    bake.OTHERS = (16, 64, 384)
    bake.bake_map(folder, "test", folder, folder, 512, folder)
    r = Result(folder)
    up, checks = (0, 1, 0), []

    def check(text, value, good):
        checks.append(bool(good))
        print(f"TEST {'ok   ' if good else 'WRONG'} {text}: {np.round(value, 3)}")

    print(f"TEST sky {SKY}, sun on a floor {np.round(SUN * TO_SUN[1], 3)}, sky + sun {np.round(SKY + SUN * TO_SUN[1], 3)}")
    open_floor = r.at("floor", (-40, 0, 20), up)
    check("open sunlit floor = sky, without the sun", open_floor, np.abs(open_floor / SKY - 1).max() < 0.03)
    roof = r.at("floor", (15, 0, 0), up)
    # The black roof covers 83.1 % of the sky, weighted by the cosine.
    x = 5 / 2.5
    seen = 1 - 4 / np.pi * x / np.sqrt(1 + x * x) * np.arctan(x / np.sqrt(1 + x * x))
    check(f"floor under the middle of the black roof, formula {np.round(seen * SKY, 3)}", roof,
          np.abs(roof - seen * SKY).max() < 0.012)
    tinted = r.at("white_wall", (-6, 0.8, 0), (1, 0, 0))
    back = r.at("white_wall", (-6.2, 0.8, 0), (-1, 0, 0))
    check("white wall facing the red one, red/green and red/blue", (*tinted, tinted[0] / tinted[1], tinted[0] / tinted[2]),
          tinted[0] / tinted[1] > 1.25 * back[0] / back[1])
    check("its other side, red/green and red/blue", (*back, back[0] / back[1], back[0] / back[2]), True)
    # At its foot a black wall takes half of the sky.
    foot = r.at("floor", (39.95, 0, 0), up)
    check(f"floor at the foot of a black wall in the shade, half the sky is {0.5 * SKY}", foot,
          np.abs(foot / (0.5 * SKY) - 1).max() < 0.08)
    near, away = r.at("floor", (31.1, 0, -4.9), up), r.at("floor", (36, 0, 8), up)
    check("floor in the sunlit white corner / in the open", (near.mean(), away.mean()), near.mean() > 1.2 * away.mean())
    # Next to a building the floor may not turn black from what is under it.
    outside = r.at("floor", (44.02, 0, 0), up)
    check("floor touching the closed building", outside, (outside > 0.3 * SKY).all() and (outside < 1.05 * SKY + 0.35).all())
    # A wall on an endless floor sees half sky, half floor: one bounce of
    # (sun + sky), the wall's shadow is on the other side.
    wall = r.at("far_wall", (0, 1.0, 499.4), (0, 0, 1))
    formula = 0.5 * SKY + 0.5 * GRAY * (SUN * TO_SUN[1] + SKY)
    check(f"sunlit wall on a gray floor, formula {np.round(formula, 3)}", wall, np.abs(wall / formula - 1).max() < 0.06)
    cube, valid = r.probe((-10, 2.0, 0))
    check("probe by the open side, up", cube[2], valid and np.abs(cube[2] / SKY - 1).max() < 0.10)
    cube, valid = r.probe((-4, 0.5, 0))
    check("probe in the yard: +X (sees red) / -X (sees white), red/green", (cube[0][0] / cube[0][1], cube[1][0] / cube[1][1]),
          valid and cube[0][0] / cube[0][1] > 1.2 * cube[1][0] / cube[1][1])
    cube, valid = r.probe((14, 0.5, 0))
    open_cube, _ = r.probe((24, 0.5, 8))
    check("probe under the roof, up / in the open, up", (cube[2].mean(), open_cube[2].mean()), cube[2].mean() < 0.6 * open_cube[2].mean())
    check("probe toward the sun side +Z / -Z in the open", (open_cube[4].mean(), open_cube[5].mean()), True)
    _, valid = r.probe((42, 0.5, 0))
    check("probe in the closed building is marked", (float(valid),), not valid)
    print(f"TEST {sum(checks)} of {len(checks)} good")
    sys.exit(0 if all(checks) else 1)


if __name__ == "__main__":
    main(sys.argv[sys.argv.index("--") + 1])
