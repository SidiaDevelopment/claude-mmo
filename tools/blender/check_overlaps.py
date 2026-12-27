"""Finds faces that lie in the same plane, on each other and in sight: they flicker,
because which of them is nearer changes from pixel to pixel and from frame to frame.

    blender -b --factory-startup --python tools/blender/check_overlaps.py [-- OPTIONS]

--only NAME,NAME   only these models (and what they touch in the town)
--models           only within the models, not between those that stand in the town

First within each model of the town, then between the things of
data/maps/town.map as they stand there. Nothing is reported that looks the
same on both faces (same material, colour and place in the picture), that lies in the
ground or inside something else, or that faces the ground. Ends with an error if it
finds something.
"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import bpy  # noqa: E402
import numpy as np  # noqa: E402
from mathutils import Vector  # noqa: E402
from mathutils.bvhtree import BVHTree  # noqa: E402

import coplanar  # noqa: E402
import surface  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
ASSETS = os.path.join(HERE, "..", "..", "assets")
MODELS = os.path.join(ASSETS, "models")
MAPS = os.path.join(HERE, "..", "..", "data", "maps")
WORTH = 0.004  # Square metres, all overlaps of two parts together: 6 x 6 cm.


def picture(path):
    """The first channel of a picture, from 0 to 1, the first row first."""
    image = bpy.data.images.load(os.path.abspath(path))
    image.colorspace_settings.name = "Non-Color"
    width, height = image.size
    return np.array(image.pixels[:]).reshape(height, width, -1)[::-1, :, 0]


class Shape:
    """The triangles of a model."""

    def __init__(self, name):
        _, parts = surface.read(os.path.join(MODELS, name + ".gltf"))
        self.name = name
        points, uvs, colors, materials = [], [], [], []
        for part in parts:
            corners = part.indices.reshape(-1, 3)
            points.append(part.arrays["POSITION"][corners].astype(float))
            uvs.append(part.arrays["TEXCOORD_0"][corners].astype(float))
            color = part.arrays["COLOR_0"]
            colors.append(color[corners][..., :3] / (np.iinfo(color.dtype).max if color.dtype.kind == "u" else 1.0))
            materials += [part.material] * len(corners)
        self.points, self.uvs, self.colors = (np.concatenate(v) for v in (points, uvs, colors))
        self.materials = np.array(materials)
        self.tree = BVHTree.FromPolygons([tuple(p) for p in self.points.reshape(-1, 3)],
                                         [(i, i + 1, i + 2) for i in range(0, 3 * len(self.points), 3)])


class Thing:
    """A model that stands somewhere, as `Thing::transform` in the client has it."""

    def __init__(self, shape, x=0.0, y=0.0, z=0.0, yaw=0.0, scale=1.0, slope=0.0, stretch=1.0):
        s, c = np.sin(np.radians(yaw)), np.cos(np.radians(yaw))
        climb = np.eye(3)
        climb[1, 0] = slope
        self.shape = shape
        self.turned = np.array([[c, 0, s], [0, 1, 0], [-s, 0, c]]) @ climb @ np.diag([scale * stretch, scale, scale])
        self.place = np.array([x, y, z], float)
        self.back = np.linalg.inv(self.turned)
        self.points = shape.points @ self.turned.T + self.place
        self.low, self.high = self.points.min((0, 1)), self.points.max((0, 1))
        self.normals, areas = coplanar.facing(self.points)
        self.usable = (areas > coplanar.SMALLEST) & ~np.isin(shape.materials, coplanar.SOFT)

    def look(self, triangle, at):
        return coplanar.look(self.points[triangle], self.shape.uvs[triangle], self.shape.colors[triangle], at)

    def blocks(self, start, way):
        a, b = Vector(self.back @ (np.array(start) - self.place)), Vector(self.back @ np.array(way))
        return self.shape.tree.ray_cast(a, b.normalized(), coplanar.FREE * b.length)[0] is not None


def component(name, known={}):
    if name not in known:
        with open(os.path.join(MAPS, "components", name + ".component"), encoding="utf-8") as f:
            known[name] = json.load(f)
    return known[name]


class Town:
    """The map and what stands on it, worked out as `place` in crates/gamedata/src/map does."""

    def __init__(self, load=picture):
        with open(os.path.join(MAPS, "town.map"), encoding="utf-8") as f:
            self.map = json.load(f)
        t = self.map["terrain"]
        self.low, self.high = np.array(t["min"], float), np.array(t["max"], float)
        self.feet, self.ground = (t["low"] + load(os.path.join(MAPS, f"town.{name}.png")) * (t["high"] - t["low"])
                                  for name in ("height", "ground"))

    def place(self, x, z, heights):
        size = np.array(heights.shape[::-1]) - 1
        return np.clip((np.array([x, z]) - self.low) / (self.high - self.low), 0, 1) * size

    def at(self, x, z):
        i, j = self.place(x, z, self.ground)
        return self.ground[int(round(j)), int(round(i))]

    def foot(self, x, z):
        """Between the four samples round a place."""
        i, j = self.place(x, z, self.feet)
        i0, j0 = min(int(i), self.feet.shape[1] - 2), min(int(j), self.feet.shape[0] - 2)
        a, b = i - i0, j - j0
        rows = [self.feet[j0 + k, i0] * (1 - a) + self.feet[j0 + k, i0 + 1] * a for k in (0, 1)]
        return rows[0] * (1 - b) + rows[1] * b

    def things(self):
        """(model, x, y, z, yaw, scale, slope, stretch) of everything that is drawn."""
        waiting = []
        for t in self.map["things"]:
            x, z = t["at"]
            model = t.get("set", {}).get("model") or component(t["is"]).get("model")
            waiting.append((t["is"], model, x, self.foot(x, z) + t.get("lift", 0), z, t.get("yaw", 0), t.get("scale", 1), t.get("slope", 0),
                            t.get("stretch", 1)))
        for name, model, x, y, z, yaw, scale, slope, stretch in waiting:
            if model:
                yield os.path.splitext(os.path.basename(model))[0], x, y, z, yaw, scale, slope, stretch
            s, c = np.sin(np.radians(yaw)), np.cos(np.radians(yaw))
            for part in component(name).get("parts", ()):
                px, pz = part["at"][0] * scale * stretch, part["at"][1] * scale
                waiting.append((part["is"], component(part["is"]).get("model"), x + c * px + s * pz,
                                y + part.get("lift", 0) * scale + px * slope, z - s * px + c * pz, yaw + part.get("yaw", 0),
                                scale * part.get("scale", 1), 0, 1))


def overlaps(a, b, around, ground=None):
    """{(material, material): [area, a place, ...]} of what two things share and show."""
    both = (a,) if a is b else (a, b)
    low, high = np.maximum(a.low, b.low) - coplanar.CLOSE, np.minimum(a.high, b.high) + coplanar.CLOSE
    some = [np.flatnonzero(t.usable & (t.points.min(1) <= high).all(1) & (t.points.max(1) >= low).all(1)) for t in both]
    found = {}
    for i, j, area, corners in coplanar.shared(*(v for t, k in zip(both, some) for v in (t.points[k], t.normals[k]))):
        i, j = some[0][i], some[-1][j]
        middle, n = corners.mean(0), a.normals[i]
        floor = coplanar.floor(a.low[1]) if ground is None else ground.at(middle[0], middle[2])
        if middle[1] < floor - 0.02 or (n[1] < -0.9 and middle[1] < floor + 0.3):
            continue
        materials = a.shape.materials[i], b.shape.materials[j]
        if materials[0] == materials[1] and coplanar.same_look(a.look(i, middle), b.look(j, middle)):
            continue
        seen = coplanar.in_sight(corners, n, 1, floor - 0.02, lambda start, way: any(t.blocks(start, way) for t in around))
        if not seen:
            continue
        entry = found.setdefault(materials, [0.0, middle, 0.0])
        entry[0] += area * seen
        if area > entry[2]:
            entry[1:] = middle, area
    return {k: v for k, v in found.items() if v[0] > WORTH}


def report(what, found):
    for (first, second), (area, place, _) in sorted(found.items(), key=lambda f: -f[1][0]):
        where = ", ".join(f"{v:.2f}" for v in place)
        print(f"OVERLAP {what}: {first} on {second}, {area * 1e4:.0f} cm2, at {where}")
    return len(found)


def main(options):
    town = Town()
    standing = list(town.things())
    only = set(options[options.index("--only") + 1].split(",")) if "--only" in options else None
    names = sorted({t[0] for t in standing})
    shapes = {name: Shape(name) for name in names}
    count = 0
    for name in names:
        if only and name not in only:
            continue
        thing = Thing(shapes[name])
        count += report(name, overlaps(thing, thing, [thing]))
    print(f"{len(only or names)} models, {count} overlaps in them")
    if "--models" not in options:
        things = [Thing(shapes[name], *numbers) for name, *numbers in standing]
        lows, highs = np.array([t.low for t in things]), np.array([t.high for t in things])
        before = count
        for i, a in enumerate(things):
            touching = np.flatnonzero((lows <= a.high + coplanar.CLOSE).all(1) & (highs >= a.low - coplanar.CLOSE).all(1))
            for j in touching[touching > i]:
                b = things[j]
                if only and not only & {a.shape.name, b.shape.name}:
                    continue
                low, high = np.maximum(a.low, b.low) - 1, np.minimum(a.high, b.high) + 1
                around = [things[k] for k in np.flatnonzero((lows <= high).all(1) & (highs >= low).all(1))]
                count += report(f"{a.shape.name} + {b.shape.name}", overlaps(a, b, around, town))
        print(f"{len(things)} things in the town, {count - before} overlaps between them")
    return count


if __name__ == "__main__":
    arguments = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    sys.exit(1 if main(arguments) else 0)
