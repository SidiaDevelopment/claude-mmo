"""The buildings of the rebuilt town, and walls, stairs and bridges for sloping
ground. See "The town's buildings" in README.md.

Height 0 is the floor. Everything has a foundation that goes on to FOUND below
it, so on a slope the floor belongs at the height of the ground at the door.
Building them prints footprints and doors, for their components (data/maps/components).
"""

import json
import math
import os

from mathutils import Matrix, Vector
from mathutils.geometry import tessellate_polygon

import buildings
from buildings import (BOARDS, BRASS, DARK_IRON, IRON, OLD_TIMBER, RED_TILES, SHUTTER_BLUE, SHUTTER_GREEN, SLATE, STONE, TIMBER,
                       Gable, gable_wall, rafters, stone, tiled_roof, timber)
from kit import MODELS, Model, move, turn
from nature import BLUE_YELLOW, RED_WHITE
from shore import lantern_glass

FOUND = -1.6
CREAM, WHITE, OCHRE, ROSE, PALE_BLUE = 0xF0E0BE, 0xEFE7D6, 0xC9A06C, 0xC9957E, 0xA2B4BE
GREY_BOARDS, TAR, PLANK = 0x8D8272, 0x54483C, 0xA57748
LIGHT_STONE = 0xB9AE9C
NONE = Matrix.Identity(4)
LIMITS = {}  # name: most triangles, for check.py.


def model(limit):
    """Marks a function as the maker of the model of the same name."""
    def wrap(make):
        def made():
            m = Model(make.__name__, 400 + len(make.__name__) * 7 + sum(map(ord, make.__name__)) % 97)
            m.sinks = True
            m.doors, m.foot, m.note = [], None, ""
            make(m)
            m.at = NONE
            # Nobody sees the foundation from below.
            low = min(p.z for p in m.points)
            m.triangles = [t for t in m.triangles if not all(m.points[i].z < low + 0.01 for i in t[0])]
            assert m.foot, m.name
            _tell(m)
            return m
        made.__name__ = make.__name__
        LIMITS[make.__name__] = limit
        ALL.append(made)
        return made
    return wrap


ALL = []


def notes():
    """What there is to say about the exported buildings, in the game's axes: {name:
    `outline` (with roof and everything that juts out), `height`, `below` and `marks`}."""
    return {make.__name__: _measure(make.__name__) for make in ALL if os.path.exists(os.path.join(MODELS, make.__name__ + ".gltf"))}


def _measure(name):
    with open(os.path.join(MODELS, name + ".gltf"), encoding="utf-8") as f:
        data = json.load(f)
    corners = [data["accessors"][p["attributes"]["POSITION"]] for p in data["meshes"][0]["primitives"]]
    low = [min(a["min"][i] for a in corners) for i in range(3)]
    high = [max(a["max"][i] for a in corners) for i in range(3)]
    return {"outline": {"min": [low[0], low[2]], "max": [high[0], high[2]]}, "height": high[1], "below": low[1],
            "marks": {n["name"]: n["translation"] for n in data["nodes"] if "mesh" not in n}}


def _tell(m):
    """What a new component (data/maps/components) needs to know, in the game's axes."""
    x0, y0, x1, y1 = m.foot
    r = lambda v: round(float(v), 2) + 0.0
    doors = [{"at": [r(x), r(-y)], "floor": r(z), "yaw": r(yaw)} for x, y, z, yaw in m.doors]
    print(f"MADE {m.name}: solid x {r(x0)}..{r(x1)}, z {r(-y1)}..{r(-y0)}; doors {json.dumps(doors)}; {m.note}", flush=True)


def mark(m, kind, x, y, z, number=True):
    """An empty node `kind_1`, `kind_2` ..."""
    p = m.at @ Vector((x, y, z))
    if number:
        kind = f"{kind}_{1 + sum(n.rsplit('_', 1)[0] == kind for n in m.marks)}"
    m.marks[kind] = tuple(p)


# --- walls and roofs ----------------------------------------------------------

class Body:
    """A box-shaped part. `side` is the frame of a wall: X along it, -Y
    outwards, y = 0 the outside of the footprint."""

    def __init__(self, m, hx, hy, cx=0.0, cy=0.0):
        self.m, self.hx, self.hy, self.cx, self.cy = m, hx, hy, cx, cy

    def side(self, name):
        angle = {"front": 0, "right": 90, "back": 180, "left": -90}[name]
        return move(self.cx, self.cy) @ turn(z=angle) @ move(0, -(self.hy if name in ("front", "back") else self.hx))

    def half(self, name):
        return self.hx if name in ("front", "back") else self.hy

    def box(self, material, color, low, high, inset=0.0, bevel=0.05, cells=2.0, **options):
        self.m.at = NONE
        self.m.box(material, color, (2 * (self.hx - inset), 2 * (self.hy - inset), high - low), move(self.cx, self.cy, low), bevel=bevel,
                   cells=cells, offset=(0.0, 0.05), vary=0.0, grain="x", **options)

    def foundation(self, top, color=STONE, out=0.0):
        self.box("stone", color, FOUND, top, -out)

    def walls(self, low, high, material="plaster", color=CREAM, inset=0.10):
        self.box(material, color, low, high, inset, 0.0)

    def corners(self, low, high, wide=0.27, color=TIMBER):
        self.m.at = NONE
        for sx in (-1, 1):
            for sy in (-1, 1):
                self.m.box("wood", color, (wide, wide, high - low),
                           move(self.cx + sx * (self.hx - wide / 2 + 0.01), self.cy + sy * (self.hy - wide / 2 + 0.01), low), bevel=0.03)

    def corner_stones(self, low, high, color=0xBDB3A0):
        self.m.at = NONE
        for sx in (-1, 1):
            for sy in (-1, 1):
                z, i = low, 0
                while z < high - 0.12:
                    a, b = (0.62, 0.40) if i % 2 else (0.40, 0.62)
                    stone(self.m, color, (a, b, min(0.48, high - z) - 0.02),
                          move(self.cx + sx * (self.hx + 0.03 - a / 2), self.cy + sy * (self.hy + 0.03 - b / 2), z), "z", 0.035, vary=0.10, grain="x")
                    z, i = z + 0.48, i + 1

    def framing(self, low, high, posts, rail=None, braces=True, color=TIMBER, sides=("front", "right", "back", "left")):
        """Half-timbering. posts: side -> places along it."""
        m = self.m
        self.corners(low, high, color=color)
        for side in sides:
            m.at, half = self.side(side), self.half(side)
            timber(m, (-half + 0.02, low + 0.09), (half - 0.02, low + 0.09), 0.19, 0.02, color)
            timber(m, (-half + 0.02, high - 0.10), (half - 0.02, high - 0.10), 0.22, 0.03, color)
            for x in posts.get(side, ()):
                timber(m, (x, low + 0.15), (x, high - 0.15), 0.19, 0.0, color)
            if rail:
                timber(m, (-half + 0.2, rail), (half - 0.2, rail), 0.15, -0.02, color)
            if braces:
                reach = min(1.5, high - low - 0.5)
                for s in (-1, 1):
                    timber(m, (s * (half - 0.85), low + 0.18), (s * (half - 0.15), low + 0.18 + reach), 0.16, 0.0, color)
        m.at = NONE

    def boards(self, low, high, color=GREY_BOARDS, sides=("front", "right", "back", "left"), width=0.30, back=True):
        """Upright boards."""
        if back:
            self.box("wood", 0x3A2C20, low, high, 0.13, 0.0, None)
        for side in sides:
            self.m.at, half = self.side(side), self.half(side)
            planking(self.m, -half + 0.06, half - 0.06, low, lambda x: high, color, width)
        self.m.at = NONE

    def roof(self, eaves, pitch=0.8, axis="x", over=0.5, ends=0.45, color=RED_TILES, sag=0.07, tails=True):
        """Roof tiles on two slopes; `eaves` is the top of the wall."""
        m = self.m
        along, wide = (self.hx, self.hy) if axis == "x" else (self.hy, self.hx)
        depth = wide + over
        drop, t = pitch * depth, wide / depth
        gable = Gable(along + ends, depth, eaves + 0.05 + drop * (t + 0.22 * t * (1 - t)), drop, sag, 0.22)
        gable.wide, gable.along, gable.axis, gable.eaves = wide, along, axis, eaves
        gable.frame = move(self.cx, self.cy) @ (NONE if axis == "x" else turn(z=90))
        m.at = gable.frame
        board = min(0.22, 0.10 + 0.015 * depth)
        tiled_roof(m, gable, max(3, round(math.hypot(depth, drop) / 0.40)), color, segments=max(3, round(2 * gable.length / 1.25)),
                   ridge_tiles=max(3, round(2 * gable.length / 0.95)), board=board)
        if tails:
            rafters(m, gable, max(3, round(2 * gable.length / 1.1)), wide)
        m.at = NONE
        return gable

    def gables(self, roof, material="plaster", color=CREAM, frame=TIMBER, which=(0, 1), window=False, boards=False, posts=True, light=False, inset=0.10):
        """The triangles under the roof. which: 0 is the left or front one."""
        m = self.m
        names = ("left", "right") if roof.axis == "x" else ("front", "back")
        for i in which:
            m.at = self.side(names[i])
            wide, z = roof.wide, roof.eaves
            top = roof.height(0, roof.along)
            if boards:
                planking(m, -wide + 0.1, wide - 0.1, z - 0.02, lambda x: roof.height(x, roof.along) - 0.05, color)
                timber(m, (-wide + 0.05, z), (wide - 0.05, z), 0.2, 0.03, frame)
                continue
            m.at = m.at @ move(0, inset)
            gable_wall(m, roof, roof.along, wide - 0.06, z - (0.02 if inset == 0.10 else 0.0), material, color)
            m.at = m.at @ move(0, -inset)
            if not frame:
                continue
            timber(m, (-wide + 0.05, z), (wide - 0.05, z), 0.22, 0.03, frame)
            high = top - z
            collar = z + high * 0.52
            reach = next(y for y in [wide * k / 40 for k in range(40, 0, -1)] if roof.height(y, roof.along) - 0.12 > collar)
            timber(m, (-reach, collar), (reach, collar), 0.17, 0.01, frame)
            if posts:
                for s in (-1, 1):
                    timber(m, (s * reach * 0.62, z), (s * reach * 0.62, collar), 0.16, 0.0, frame)
                    timber(m, (s * wide * 0.80, z + 0.05), (s * reach * 0.72, collar - 0.08), 0.14, 0.0, frame)
                    timber(m, (s * reach * 0.62, collar), (s * 0.08, min(collar + high * 0.30, top - 0.3)), 0.13, 0.0, frame)
            timber(m, (0, collar if window else z), (0, top - 0.15), 0.18, 0.0, frame)
            if window:
                win(m, 0, z + 0.22, min(1.0, reach * 0.9), min(0.95, collar - z - 0.42), shutters=None, light=light)
        m.at = NONE


def planking(m, left, right, low, top, color, width=0.30):
    count = max(1, round((right - left) / width))
    w = (right - left) / count
    for i in range(count):
        a, b = left + i * w, left + (i + 1) * w
        ha, hb = top(a), top(b)
        if min(ha, hb) < low + 0.05:
            ha, hb = max(ha, low + 0.03), max(hb, low + 0.03)
        y = 0.055 + (0.02 if i % 2 else 0.0) + m.random.uniform(0, 0.008)
        if a < -1e-6 < 1e-6 < b:  # Under a ridge.
            m.prism([(a, low), (b, low), (b, hb), (0, top(0)), (a, ha)], 0.05, "wood", color, move(0, y), grain="z", vary=0.13)
        else:
            m.prism([(a, low), (b, low), (b, hb), (a, ha)], 0.05, "wood", color, move(0, y), grain="z", vary=0.13)


def stepped(m, corners, n, rows, color=SLATE, flat=True, wide=2.0):
    """Tiles on a roof with n sides around a point or a ridge. corners(t) are
    its corners, from the top (t = 0) down to the eaves (1)."""
    for side in range(n):
        shift = m.random.random()
        points, faces, uvs = [], [], []
        for row in range(rows):
            t0, t1 = max(row / rows - 0.01, 0), (row + 1) / rows
            a0, b0 = (Vector(corners(t0)[(side + k) % n]) for k in (0, 1))
            a1, b1 = (Vector(corners(t1)[(side + k) % n]) for k in (0, 1))
            count = max(1, round((b1 - a1).length / 1.6))
            v0, v1 = 1 - (row % 6) / 6 - 0.001, 1 - (row % 6 + 1) / 6 + 0.001
            across = (b1 - a1).normalized()
            u = lambda p: p.dot(across) / wide + shift
            up, lift = Vector((0, 0, 0.02)), Vector((0, 0, 0.09))
            for k in range(count):
                q = [a0.lerp(b0, k / count) + up, a1.lerp(b1, k / count) + lift, a1.lerp(b1, (k + 1) / count) + lift, a0.lerp(b0, (k + 1) / count) + up]
                low = [q[1], q[1] - Vector((0, 0, 0.085)), q[2] - Vector((0, 0, 0.085)), q[2]]
                for quad, v in ((q, (v0, v1, v1, v0)), (low, (v1 + 0.03, v1 + 0.004, v1 + 0.004, v1 + 0.03))):
                    start = len(points)
                    points += quad
                    faces.append(tuple(range(start, start + 4)))
                    uvs += [(u(p), w) for p, w in zip(quad, v)]
        m.mesh(points, faces, "roof", color, uvs=uvs, soft=0 if flat else 60, vary=0.06)
        # A row of tiles over each edge.
        path = [Vector(corners(t)[side]) + Vector((0, 0, 0.06)) for t in (0.0, 0.33, 0.67, 1.0)]
        m.tube(path, [0.09] * 4, "block", color, sides=6, across=1, vary=0.08)
    eaves = [Vector(p) for p in corners(1.0)]
    m.mesh(eaves, [tuple(range(n))[::-1]], "wood", TIMBER, vary=0.0)
    for k in range(n):
        m.beam(eaves[k] - Vector((0, 0, 0.05)), eaves[(k + 1) % n] - Vector((0, 0, 0.05)), 0.07, 0.13, TIMBER, bevel=0)


def hipped(m, hx, hy, low, high, ridge=(0.0, 0.0), rows=8, color=SLATE, cast=0.18):
    """Four sides, a little flatter at the eaves."""
    def corners(t):
        z = high - (high - low) * (t + cast * t * (1 - t) * 2)
        x, y = ridge[0] + (hx - ridge[0]) * t, ridge[1] + (hy - ridge[1]) * t
        return [(-x, -y, z), (x, -y, z), (x, y, z), (-x, y, z)]
    stepped(m, corners, 4, rows, color)


def cone(m, r, low, high, sides=12, rows=7, color=SLATE, cast=0.1):
    def corners(t):
        z = high - (high - low) * (t + cast * t * (1 - t) * 2)
        return [(r * t * math.cos(a), r * t * math.sin(a), z) for a in [k * math.tau / sides for k in range(sides)]]
    stepped(m, corners, sides, rows, color, flat=False)


def curve(r, spring, pointed=False, n=8):
    """The upper edge of an arched opening, from left to right."""
    if not pointed:
        return [(-r * math.cos(math.pi * k / n), spring + r * math.sin(math.pi * k / n)) for k in range(n + 1)]
    wide = 1.75 * r  # Two arcs that meet in a point.
    end = math.acos((wide - r) / wide)
    half = [(wide - r - wide * math.cos(end * k / (n // 2)), spring + wide * math.sin(end * k / (n // 2))) for k in range(n // 2 + 1)]
    return half + [(-x, z) for x, z in half[-2::-1]]


def cut(m, outline, depth, material, color, place=NONE, **options):
    """Like Model.prism, for outlines with hollows (which prism closes)."""
    n = len(outline)
    points = [(x, 0, z) for x, z in outline] + [(x, depth, z) for x, z in outline]
    faces = []
    for a, b, c in tessellate_polygon([[Vector((x, z, 0)) for x, z in outline]]):
        (ax, az), (bx, bz), (cx, cz) = outline[a], outline[b], outline[c]
        if (bx - ax) * (cz - az) - (bz - az) * (cx - ax) < 0:
            b, c = c, b
        faces += [(a, b, c), (a + n, c + n, b + n)]
    faces += [((i + 1) % n, i, i + n, (i + 1) % n + n) for i in range(n)]
    m.mesh(points, faces, material, color, place=place, **options)


def pierced(m, half, low, high, r, spring, depth, material, color, place=NONE, pointed=False, **options):
    """A wall with an arched way through it."""
    arch = curve(r, spring, pointed)
    cut(m, [(-half, low), (-r, low)] + arch + [(r, low), (half, low), (half, high), (-half, high)], depth, material, color, place, **options)


def arch_stones(m, r, spring, low, y=-0.06, deep=0.26, wide=0.28, color=LIGHT_STONE, pointed=False, n=8, legs=True, course=0.42):
    """Dressed stones around an opening."""
    inner = curve(r, spring, pointed, n)
    middle = Vector((0, spring - 0.1 * r))
    outer = [p + (p - middle).normalized() * wide for p in map(Vector, inner)]
    outer[0], outer[-1] = Vector((-r - wide, spring)), Vector((r + wide, spring))
    for k in range(n):
        quad = [Vector(inner[k]), Vector(inner[k + 1]), outer[k + 1], outer[k]]
        c = sum(quad, Vector((0, 0))) / 4
        m.prism([tuple(c + (p - c) * 0.98) for p in quad], deep, "block", color, move(0, y), bevel=0.02, vary=0.10)
    if legs:
        count = max(1, round((spring - low) / course))
        h = (spring - low) / count
        for s in (-1, 1):
            for i in range(count):
                reach = wide + (0.10 if (i + (s > 0)) % 2 else 0.0)
                m.box("block", color, (reach, deep, h - 0.015), move(s * (r + reach / 2), y + deep / 2, low + i * h), bevel=0.025, vary=0.10, grain="x")


def lancet(m, x, z, r, tall, light=True, color=0x7E9BB0, pointed=True):
    """A tall window in stone with leaded glass; z is its foot."""
    keep = m.at
    m.at = keep @ move(x, 0, z)
    spring = tall - r * (1.45 if pointed else 1.0)
    m.prism([(-r, 0), (r, 0)] + curve(r, spring, pointed)[::-1], 0.06, "paint", color, move(0, 0.045), vary=0.03, corner=False)
    arch_stones(m, r, spring, 0.0, -0.03, 0.22, 0.17, 0xC4BAA8, pointed, 6, course=0.8)
    m.box("block", 0xC4BAA8, (2 * r + 0.55, 0.32, 0.14), move(0, 0.02, -0.14), bevel=0.03)
    m.box("dark_iron", DARK_IRON, (0.045, 0.04, tall - 0.06), move(0, 0.03), bevel=0)
    for k in range(1, max(2, round(tall / 0.62))):
        m.box("dark_iron", DARK_IRON, (2 * r, 0.035, 0.03), move(0, 0.03, min(k * 0.62, spring)), bevel=0)
    if light:
        mark(m, "window", 0, -0.15, tall * 0.5)
    m.at = keep


def win(m, x, z, w=1.0, h=1.2, light=True, **options):
    options.setdefault("out", 0.02)
    buildings.window(m, x, z, w, h, **options)
    if light:
        mark(m, "window", x, -0.15, z + h / 2)


def door(m, x, width=1.15, height=2.45, lamp=0, **options):
    """A door at floor level, in front of a foundation. lamp: -1 or 1 hangs a
    lantern on that side."""
    keep = m.at
    m.at = keep @ move(0, -0.07)
    buildings.door(m, x, width, height, **options)
    m.box("block", 0xAEA492, (width + 0.55, 0.50, 0.05 - FOUND), move(x, -0.10, FOUND), bevel=0.03)  # Under the step, for slopes.
    if lamp:
        at = x + lamp * (width / 2 + 0.62)
        buildings.lantern(m, at, 1.95)
        mark(m, "lantern", at, -0.26, 2.14)
    m.at = keep
    way(m, x)


def way(m, x, z=0.0):
    """Notes where a door is."""
    p = m.at @ Vector((x, 0, z))
    out = m.at.to_3x3() @ Vector((0, -1, 0))
    m.doors.append((p.x, p.y, p.z, math.degrees(math.atan2(out.x, -out.y))))
    mark(m, "door", x, 0, z)


def gate(m, x, w, h, color=BOARDS, low=0.05, note=True, frame=TIMBER, z=0.0):
    """Two leaves of boards with braces, for carts and goods."""
    keep = m.at
    m.at = keep @ move(x, -0.05, z)
    for s in (-1, 1):
        count = max(2, round(w / 2 / 0.26))
        for i in range(count):
            b = (w / 2 - 0.015) / count
            m.box("wood", color, (b - 0.012, 0.06, h - low), move(s * (0.015 + b * (i + 0.5)), 0.05, low), bevel=0.01, vary=0.12)
        a, b = 0.06, w / 2 - 0.06
        for v in (0.18, 0.80):
            m.box("wood", frame, (b - a, 0.05, 0.15), move(s * (a + b) / 2, 0.0, low + (h - low) * v), bevel=0.012)
        m.beam((s * b, -0.0, low + (h - low) * 0.20 + 0.08), (s * a, -0.0, low + (h - low) * 0.80 + 0.05), 0.045, 0.13, frame, up=(0, -1, 0), bevel=0.01)
        for v in (0.18, 0.80):
            m.box("iron", IRON, (0.34, 0.03, 0.06), move(s * (b - 0.12), -0.035, low + (h - low) * v + 0.045), bevel=0.008)
        m.box("wood", frame, (0.20, 0.22, h + 0.1), move(s * (w / 2 + 0.10), 0.05), bevel=0.025)
    m.box("wood", frame, (w + 0.66, 0.26, 0.24), move(0, 0.04, h + 0.02), bevel=0.03)
    m.at = keep
    if note:
        way(m, x, z)


def stack(m, x, y, base, top, size=(0.95, 0.95), pots=2, color=STONE):
    """A chimney; its smoke rises from the mark."""
    m.box("stone", color, (*size, top - 0.34 - base), move(x, y, base), bevel=0.04, cells=2, taper=(0.90, 0.90), grain="x")
    m.box("block", 0xB5AB99, (size[0] + 0.16, size[1] + 0.16, 0.15), move(x, y, top - 0.36), bevel=0.04, grain="x")
    for i in range(pots):
        at = x + (i - (pots - 1) / 2) * 0.42
        m.tube([(at, y, top - 0.23), (at, y, top)], [0.155, 0.125], "paint", 0xA5583B, sides=8, caps=(False, False))
        m.tube([(at, y, top), (at, y, top - 0.02)], [0.125, 0.09], "paint", 0x2A2420, sides=8, caps=(False, True), corner=False)
    mark(m, "smoke", x, y, top + 0.05)


def dormer(m, roof, x, y, w=1.3, h=1.24, wall=CREAM, color=RED_TILES, light=True, back=2.2):
    """A window with its own roof on the slope towards the front; y < 0."""
    keep = m.at
    m.at = keep @ roof.frame @ move(x, y, roof.height(y, x) - 0.35)
    m.box("plaster", wall, (w, back, h), move(0, back / 2), bevel=0)
    for s in (-1, 1):
        m.box("wood", TIMBER, (0.15, 0.15, h), move(s * (w / 2 - 0.03), 0.03), bevel=0.02)
    rise = w * 0.43
    m.prism([(-w / 2, h - 0.04), (w / 2, h - 0.04), (0, h + rise)], back, "plaster", wall, move(0, 0.01))
    m.box("wood", TIMBER, (w + 0.1, 0.14, 0.13), move(0, 0, h - 0.08), bevel=0.02)
    win(m, 0, 0.50, w * 0.55, h - 0.64, light, shutters=None)
    small = Gable(back / 2 + 0.17, w / 2 + 0.27, h + rise + 0.16, (w / 2 + 0.27) * 0.92, sag=0.0, flare=0.15)
    m.at = m.at @ move(0, back / 2 - 0.05, 0) @ turn(z=90)
    tiled_roof(m, small, 3, color, segments=3, ridge_tiles=4, board=0.13)
    m.at = keep


def posts(m, places, low, high, size=0.24, brace=0.7, along="x", color=TIMBER, foot=True, span=(-99, 99)):
    """Free posts on stones; braces to both sides at the top."""
    for x, y in places:
        if foot:
            m.box("block", LIGHT_STONE, (size + 0.20, size + 0.20, 0.24 - FOUND), move(x, y, FOUND), bevel=0.04, vary=0.10)
        m.box("wood", color, (size, size, high - low - 0.2), move(x, y, low + 0.2), bevel=0.03, vary=0.08)
        if brace:
            for s in (-1, 1):
                if not span[0] < x + s * brace < span[1]:
                    continue
                d = Vector((s, 0, 0)) if along == "x" else Vector((0, s, 0))
                m.beam(Vector((x, y, high - brace)), Vector((x, y, high - 0.04)) + d * brace, 0.12, 0.12, color, bevel=0.012)


def log(m, a, b, r, color=(0.95, 0.9, 0.85), sides=8):
    m.tube([a, b], [r, r * 0.94], "bark", color, sides=sides, caps=(False, False), vary=0.1)
    a, b = Vector(a), Vector(b)
    d = (b - a).normalized()
    for p, q, radius in ((a, -d, r), (b, d, r * 0.94)):
        m.tube([p - q * 0.02, p + q * 0.004], [radius * 0.99, radius * 0.93], "wood", 0xC79B66, sides=sides, caps=(False, True), scale=0.6, vary=0.08)


def log_pile(m, x, y, z, length, r, rows, wide, axis="x"):
    """Logs lying along X (or Y) in a heap; `wide` of them at the bottom."""
    for row in range(rows):
        for i in range(wide - row):
            off = (i - (wide - row - 1) / 2) * r * 2.02
            q = r * m.random.uniform(0.88, 1.0)
            h = z + r + row * r * 1.74
            e = [m.random.uniform(-0.12, 0.12) for _ in range(2)]
            if axis == "x":
                log(m, (x - length / 2 + e[0], y + off, h), (x + length / 2 + e[1], y + off, h), q)
            else:
                log(m, (x + off, y - length / 2 + e[0], h), (x + off, y + length / 2 + e[1], h), q)


def steps(m, x, y, z0, count, wide, rise=0.17, run=0.32, color=LIGHT_STONE, solid=FOUND):
    """Up along +X from (x, y), y the middle of their width."""
    for i in range(count):
        m.box("block", color, (run + 0.03, wide, 0.15), move(x + run * (i + 0.5), y, z0 + rise * (i + 1) - 0.15), bevel=0.025, vary=0.08, grain="y")
    m.at = m.at @ move(0, y + wide / 2 - 0.03)
    outline = [(x + 0.03, solid), (x + run * count, solid), (x + run * count, z0 + rise * count - 0.06)]
    for i in range(count - 1, -1, -1):
        outline += [(x + 0.03 + run * i, z0 + rise * (i + 1) - 0.06)] + ([(x + 0.03 + run * i, z0 + rise * i - 0.06)] if i else [])
    m.at = m.at @ move(0, -(wide - 0.06))
    cut(m, outline, wide - 0.06, "stone", STONE)


def bench(m, place, length=1.8):
    keep = m.at
    m.at = keep @ place
    for y in (-0.10, 0.10):
        m.box("wood", BOARDS, (length, 0.18, 0.055), move(0, y, 0.42), bevel=0.012, vary=0.1)
    for s in (-1, 1):
        m.box("wood", TIMBER, (0.08, 0.32, 0.42), move(s * (length / 2 - 0.22), 0), bevel=0.012)
    m.at = keep


def table(m, place, length=1.9):
    keep = m.at
    m.at = keep @ place
    for i in range(3):
        m.box("wood", PLANK, (length, 0.24, 0.06), move(0, (i - 1) * 0.25, 0.76), bevel=0.012, vary=0.1)
    for s in (-1, 1):
        for y in (-1, 1):
            m.beam((s * (length / 2 - 0.25), y * 0.34, 0.0), (s * (length / 2 - 0.25), -y * 0.18, 0.77), 0.08, 0.08, TIMBER)
    m.beam((-length / 2 + 0.25, 0, 0.36), (length / 2 - 0.25, 0, 0.36), 0.07, 0.09, TIMBER)
    bench(m, move(0, -0.72), length)
    bench(m, move(0, 0.72), length)
    m.at = keep


def bracket(m, x, z, reach=1.15):
    """An iron arm on a wall from which the sign hangs (mark `sign`: where its
    upper edge belongs, the sign lies in the plane across the wall)."""
    m.beam((x, 0.05, z), (x, -reach, z), 0.05, 0.06, DARK_IRON, material="dark_iron", bevel=0)
    path = [Vector((x, -0.03 - reach * 0.8 * math.sin(a), z - 0.62 + 0.58 * (1 - math.cos(a)))) for a in [k * math.pi / 12 for k in range(7)]]
    m.tube(path, [0.022] * 7, "dark_iron", DARK_IRON, sides=5)
    m.box("dark_iron", DARK_IRON, (0.10, 0.04, 0.82), move(x, 0.02, z - 0.72), bevel=0)
    for y in (-0.38, -reach + 0.12):
        m.tube([(x, y, z), (x, y, z - 0.14)], [0.014, 0.014], "dark_iron", DARK_IRON, sides=4)
    mark(m, "sign", x, -(0.38 + reach - 0.12) / 2, z - 0.14, number=False)


def clock(m, y, z, r):
    ring = lambda q, a, b: m.tube([(0, a, z), (0, b, z)], [q, q], "wood", TIMBER, sides=16, caps=(False, True))
    ring(r, y + 0.08, y - 0.05)
    m.tube([(0, y, z), (0, y - 0.07, z)], [r * 0.86] * 2, "paint", 0xEFE6CF, sides=16, caps=(False, True), vary=0)
    for k in range(12):
        a = k * math.tau / 12
        m.box("dark_iron", DARK_IRON, (0.05 * r, 0.02, 0.16 * r), move(0, y - 0.078, z) @ turn(y=math.degrees(a)) @ move(0, 0, r * 0.64), bevel=0)
    for a, long in ((-52, 0.42), (58, 0.62)):
        m.box("dark_iron", DARK_IRON, (0.08 * r, 0.02, long * r), move(0, y - 0.095, z) @ turn(y=a), bevel=0)


def vane(m, x, y, z, cross=False):
    if cross:
        m.box("iron", BRASS, (0.11, 0.11, 1.5), move(x, y, z - 0.1), bevel=0.015)
        m.box("iron", BRASS, (0.78, 0.11, 0.11), move(x, y, z + 0.88), bevel=0.015)
        m.blob("iron", BRASS, (0.17, 0.17, 0.17), move(x, y, z + 0.06), detail=1, soft=80)
        return
    m.tube([(x, y, z - 0.1), (x, y, z + 0.95)], [0.03, 0.02], "dark_iron", DARK_IRON, sides=5)
    m.blob("iron", BRASS, (0.10, 0.10, 0.10), move(x, y, z + 0.18), detail=1, soft=80)
    cut(m, [(-0.42, 0.62), (-0.20, 0.56), (0.20, 0.60), (0.46, 0.70), (0.20, 0.82), (-0.12, 0.76), (-0.42, 0.88)], 0.03, "iron", BRASS, move(x, y - 0.015, z))


def small_boat(m, place, color=0x4C7391):
    """An upturned hull is in shore.py; this is a plain dinghy on its keel."""
    rings, sides = [(-1.6, 0.28, 0.40), (-1.0, 0.56, 0.06), (0.0, 0.66, 0.0), (1.0, 0.50, 0.08), (1.65, 0.05, 0.42)], 6
    keep = m.at
    m.at = keep @ place
    for inner in (False, True):
        pts, faces = [], []
        for y, w, low in rings:
            w = max(w - 0.04, 0.015) if inner else w
            low = low + (0.05 if inner else 0)
            for k in range(sides + 1):
                a = math.pi * k / sides
                pts.append((-w * math.cos(a) * (1 if k not in (0, sides) else 1.05), y, low + (0.62 - low) * (1 - math.sin(a) ** 0.8)))
        n = sides + 1
        for j in range(len(rings) - 1):
            for k in range(sides):
                f = (j * n + k, j * n + k + 1, (j + 1) * n + k + 1, (j + 1) * n + k)
                faces.append(f if inner else f[::-1])
        m.mesh(pts, faces, "wood", 0x92745A if inner else color, soft=60, grain="y")
    m.prism([(-0.27, 0.42), (0.27, 0.42), (0.27, 0.62), (-0.27, 0.62)], 0.04, "wood", BOARDS, move(0, -1.62))
    for y in (-0.6, 0.45):
        m.box("wood", BOARDS, (1.1, 0.22, 0.04), move(0, y, 0.40), bevel=0)
    m.at = keep


# --- church -------------------------------------------------------------------

@model(25500)
def church(m):
    m.foot, m.note = (-5.0, -10.6, 5.0, 10.6), "tallest building; the tower is at the front"
    nave, tower, choir = Body(m, 4.6, 6.0, 0, 1.0), Body(m, 2.7, 2.7, 0, -7.4), Body(m, 3.1, 1.9, 0, 8.6)
    pale, dressed = 0xBDB7AC, 0xCCC5B8
    for body, top in ((nave, 5.6), (choir, 4.4)):
        body.foundation(0.55, 0x978D7E, 0.12)
        body.walls(0.5, top, "stone", pale)
        body.corner_stones(0.55, top, dressed)
    tower.foundation(0.75, 0x978D7E, 0.14)
    tower.walls(0.7, 9.6, "stone", pale)
    tower.corner_stones(0.75, 9.5, dressed)
    roof = nave.roof(5.6, 1.02, "y", 0.45, 0.25, SLATE)
    nave.gables(roof, "stone", pale, None)
    low = choir.roof(4.4, 1.0, "y", 0.4, 0.25, SLATE)
    choir.gables(low, "stone", pale, None, which=(1,))
    for side in ("left", "right"):
        m.at = nave.side(side)
        for x in (-4.1, -1.4, 1.4, 4.1):
            lancet(m, x, 1.75, 0.46, 2.7)
        for x in (-5.72, -2.75, 0, 2.75, 5.72):  # Buttresses.
            m.box("stone", pale, (0.62, 0.95, 3.2 - FOUND), move(x, -0.25, FOUND), bevel=0.04, vary=0.03, grain="x")
            m.prism([(0, 0), (0.92, 0), (0.92, 0.85)], 0.70, "block", dressed, move(x + 0.35, -0.75, 3.2) @ turn(z=90), bevel=0.03)
        m.at = choir.side(side)
        lancet(m, 0.2, 1.7, 0.38, 2.0)
    m.at = choir.side("back")
    lancet(m, 0, 1.7, 0.72, 3.1)
    # The tower: door, windows, bands, an open belfry and a spire.
    m.at = tower.side("front")
    m.prism([(-0.95, 0.12), (0.95, 0.12)] + curve(0.95, 2.05, True)[::-1], 0.08, "wood", 0x6E4A2B, move(0, 0.0), grain="z")
    for x in (-0.48, 0.0, 0.48):
        m.box("wood", 0x4C3320, (0.03, 0.02, 2.5), move(x, -0.01, 0.12), bevel=0)
    for s in (-1, 1):
        for z in (0.6, 1.75):
            m.box("iron", IRON, (0.74, 0.03, 0.10), move(s * 0.50, -0.012, z), bevel=0.008)
    arch_stones(m, 0.95, 2.05, 0.0, -0.18, 0.34, 0.34, dressed, True)
    m.box("block", 0xAEA492, (2.9, 1.3, 0.12 - FOUND), move(0, -0.45, FOUND), bevel=0.035)
    way(m, 0)
    for s in (-1, 1):
        buildings.lantern(m, s * 1.95, 2.1)
        mark(m, "lantern", s * 1.95, -0.26, 2.29)
    for side in ("front", "left", "right"):
        m.at = tower.side(side)
        lancet(m, 0, 5.0, 0.40, 2.2, side == "front")
    m.at = NONE
    for z, out in ((4.35, 0.10), (9.45, 0.16)):
        tower.box("block", dressed, z, z + 0.24, -out, 0.05, 1.3)
    for side in ("front", "right", "back", "left"):
        m.at = tower.side(side)
        pierced(m, 2.6, 9.65, 13.2, 0.82, 11.35, 0.55, "stone", pale, move(0, 0.10), True)
        arch_stones(m, 0.82, 11.35, 9.95, 0.02, 0.25, 0.22, dressed, True)
        m.box("block", dressed, (1.9, 0.68, 0.28), move(0, 0.34, 9.68), bevel=0.03)
    tower.corner_stones(9.7, 13.1, dressed)
    tower.box("block", dressed, 13.1, 13.36, -0.18, 0.05, 1.3)
    m.at = NONE
    y = tower.cy
    m.box("wood", TIMBER, (4.3, 0.26, 0.28), move(0, y, 12.1), bevel=0.02)
    m.tube([(0, y, 12.1), (0, y, 11.98), (0, y, 11.72), (0, y, 11.1), (0, y, 10.86), (0, y, 10.78)], [0.10, 0.30, 0.42, 0.50, 0.70, 0.74],
           "iron", BRASS, sides=14, caps=(True, False), soft=60)
    m.tube([(0, y, 10.78), (0, y, 11.7)], [0.70, 0.36], "iron", BRASS, sides=14, caps=(False, True))
    m.blob("iron", IRON, (0.12, 0.12, 0.16), move(0, y, 10.76), detail=1)
    mark(m, "bell", 0, y, 11.4, number=False)
    m.at = move(0, y)
    hipped(m, 3.05, 3.05, 13.34, 21.4, rows=14, color=SLATE, cast=0.22)
    vane(m, 0, 0, 21.4, cross=True)
    m.at = NONE
    vane(m, 0, 7.1, roof.height(0) + 0.05, cross=True)


@model(3000)
def churchyard_wall(m):
    m.foot, m.note = (-2.0, -0.22, 2.0, 0.22), "4 m along x, one every 4 m"
    m.box("stone", 0xA69C8C, (4.0, 0.40, 0.95 - FOUND), move(0, 0, FOUND), bevel=0, cells=2, grain="x")
    for i in range(6):
        w = 4.0 / 6
        stone(m, LIGHT_STONE, (w - 0.012, 0.56, 0.17 + m.random.uniform(-0.01, 0.01)), move(-2 + w * (i + 0.5), 0, 0.93), "x", 0.04, taper=(0.99, 0.72), vary=0.14)


@model(6000)
def churchyard_gate(m):
    m.foot, m.note = (-1.6, -0.8, 1.6, 0.8), "a roofed gate in the same line as churchyard_wall; the way is 1.8 m wide"
    for s in (-1, 1):
        m.box("stone", 0xA69C8C, (0.62, 1.5, 0.95 - FOUND), move(s * 1.28, 0, FOUND), bevel=0.04, grain="x")
        m.box("block", LIGHT_STONE, (0.72, 1.6, 0.14), move(s * 1.28, 0, 0.94), bevel=0.03)
        for y in (-0.55, 0.55):
            m.box("wood", TIMBER, (0.17, 0.17, 1.52), move(s * 1.22, y, 1.05), bevel=0.02)
            m.beam((s * 1.22, y, 1.95), (s * 0.70, y, 2.50), 0.10, 0.10, TIMBER)
        # The leaves stand open.
        for i in range(4):
            m.box("wood", BOARDS, (0.05, 0.17, 1.0), move(s * 0.92, 0.12 + i * 0.20, 0.12), bevel=0.01, vary=0.1)
        for z in (0.3, 0.85):
            m.box("wood", TIMBER, (0.05, 0.80, 0.09), move(s * 0.88, 0.42, z), bevel=0.01)
    m.at = NONE
    Body(m, 1.38, 0.62).roof(2.55, 0.95, "x", 0.45, 0.40, SLATE)
    for y in (-0.55, 0.55):
        m.box("wood", TIMBER, (2.9, 0.17, 0.17), move(0, y, 2.43), bevel=0.02)
    m.box("block", 0xAEA492, (1.9, 1.5, 0.05 - FOUND), move(0, 0, FOUND), bevel=0.02)
    way(m, 0)


def _grave(m, wide):
    m.foot = (-wide, -0.3, wide, 0.3)
    m.blob("rock", 0x8F8A80, (wide + 0.12, 0.30, 0.12), move(0, 0.02, 0.0), detail=1, rough=0.1)


@model(600)
def gravestone_round(m):
    _grave(m, 0.36)
    m.prism([(-0.33, -0.3), (0.33, -0.3)] + curve(0.33, 0.62)[::-1], 0.15, "block", 0xA8A090, move(0, -0.07) @ turn(x=-3, y=2), bevel=0.025)
    m.box("block", 0x857D70, (0.34, 0.02, 0.05), move(0, -0.085, 0.60), bevel=0)
    m.box("block", 0x857D70, (0.40, 0.02, 0.05), move(0.01, -0.08, 0.46), bevel=0)


@model(600)
def gravestone_cross(m):
    _grave(m, 0.36)
    m.box("block", 0xADA594, (0.56, 0.36, 0.5), move(0, 0, -0.3), bevel=0.03)
    m.box("block", 0xB8AF9E, (0.18, 0.15, 1.12), move(0, 0, 0.18) @ turn(y=-2), bevel=0.025)
    m.box("block", 0xB8AF9E, (0.66, 0.15, 0.17), move(-0.02, 0, 0.82) @ turn(y=-2), bevel=0.025)


@model(600)
def gravestone_slab(m):
    _grave(m, 0.36)
    m.prism([(-0.36, -0.3), (0.36, -0.3), (0.35, 0.72), (0.16, 0.90), (-0.12, 0.86), (-0.33, 0.66)], 0.17, "block", 0x99917F, move(0, -0.08) @ turn(x=5, y=-4), bevel=0.03)


# --- trades -------------------------------------------------------------------

@model(16000)
def forge(m):
    m.foot, m.note = (-5.5, -3.75, 5.5, 3.75), "the work area (x > -1) is open to the front and the right"
    home, yard = Body(m, 2.25, 3.75, -3.25), Body(m, 3.25, 3.75, 2.25)
    dark = 0x8F877B
    home.foundation(0.5, 0x7F776A)
    home.walls(0.45, 2.95, "stone", dark)
    home.corner_stones(0.5, 2.9)
    yard.foundation(0.0, 0x7F776A)
    m.at = NONE
    yard.box("cobble", 0xD8CFC4, -0.05, 0.06, 0.02, 0, 2)
    whole = Body(m, 5.5, 3.75)
    roof = whole.roof(2.95, 0.80, "x", 0.5, 0.4, 0x72604F, sag=0.12)
    whole.gables(roof, "plaster", 0xDCCBA8, which=(0,), window=True, light=True)
    whole.gables(roof, color=0x7A5B40, which=(1,), boards=True)
    m.at = home.side("front")
    door(m, 0.35, lamp=-1, color=0x6B4A30)
    m.at = home.side("left")
    win(m, 0, 1.25, 1.1, 1.1, shutters=0x7E4233)
    m.at = NONE
    posts(m, [(5.2, -3.45), (2.1, -3.45), (5.2, 0.0)], 0, 2.72, 0.28, 0.75, span=(-1, 5.4))
    m.box("wood", TIMBER, (6.6, 0.26, 0.28), move(2.25, -3.45, 2.70), bevel=0.03)
    m.box("wood", TIMBER, (0.26, 7.2, 0.28), move(5.2, 0, 2.68), bevel=0.03)
    # A back wall of stone, the hearth before it and its chimney.
    m.box("stone", dark, (6.4, 0.45, 2.95 - FOUND), move(2.3, 3.45, FOUND), bevel=0.03, cells=2, grain="x")
    m.box("stone", 0x857C70, (2.3, 1.5, 0.86), move(1.7, 2.5, 0.0), bevel=0.05, grain="x")
    m.box("block", LIGHT_STONE, (2.45, 1.62, 0.12), move(1.7, 2.48, 0.86), bevel=0.03)
    for s in (-1, 1):
        m.box("stone", 0x857C70, (0.36, 1.3, 0.95), move(1.7 + s * 0.95, 2.62, 0.98), bevel=0.04, grain="x")
    m.box("stone", 0x857C70, (2.3, 1.5, 1.5), move(1.7, 2.5, 1.90), bevel=0.05, taper=(0.55, 0.75), grain="x")
    stack(m, 1.7, 2.45, 3.2, 7.7, (1.2, 1.1), 2, 0x857C70)
    for i in range(16):  # The coals.
        a, q = i * 2.4, 0.5 * math.sqrt(i / 16)
        hot = q < 0.33
        m.blob("glow" if hot else "rock", 0xFFFFFF if hot else 0x3A342F, (0.11, 0.11, 0.08), move(1.7 + q * math.cos(a), 2.25 + 0.7 * q * math.sin(a), 1.02),
               detail=1, rough=0.2, soft=0, corner=False)
    mark(m, "fire", 1.7, 2.2, 1.25)
    mark(m, "sparks", 1.7, 2.2, 1.15)
    # Bellows beside it.
    for s in (-1, 1):
        m.prism([(-0.20, 0), (0.2, 0), (0.42, 0.55), (0.42, 1.0), (0.2, 1.25), (-0.2, 1.25), (-0.42, 1.0), (-0.42, 0.55)], 0.05, "wood", BOARDS,
                move(3.0, 2.5, 1.05 + s * 0.20) @ turn(z=90) @ turn(x=-90 + s * 9), bevel=0.012)
    m.tube([(3.15, 2.5, 1.05), (3.5, 2.5, 1.05), (4.0, 2.5, 1.05), (4.2, 2.5, 1.05)], [0.10, 0.27, 0.33, 0.2], "wood", 0x7A4F30, sides=10, across=1)
    m.tube([(2.55, 2.5, 1.06), (3.2, 2.5, 1.05)], [0.05, 0.09], "iron", IRON, sides=8)
    for x in (3.35, 4.1):
        m.box("wood", TIMBER, (0.12, 0.7, 0.75), move(x, 2.5, 0.05), bevel=0.015)
    # Anvil on its block.
    m.tube([(1.75, 0.2, 0.05), (1.75, 0.2, 0.58)], [0.36, 0.33], "bark", (0.9, 0.85, 0.8), sides=10, caps=(False, False))
    m.tube([(1.75, 0.2, 0.56), (1.75, 0.2, 0.585)], [0.33, 0.31], "wood", 0xC09262, sides=10, caps=(False, True))
    m.box("iron", IRON, (0.42, 0.30, 0.12), move(1.75, 0.2, 0.58), bevel=0.02)
    m.box("iron", IRON, (0.24, 0.20, 0.14), move(1.75, 0.2, 0.69), bevel=0.02)
    m.box("iron", 0xD6D8DC, (0.66, 0.26, 0.17), move(1.70, 0.2, 0.82), bevel=0.02)
    m.tube([(2.0, 0.2, 0.92), (2.22, 0.2, 0.94), (2.44, 0.2, 0.96)], [0.10, 0.075, 0.02], "iron", 0xD6D8DC, sides=8)
    m.beam((1.45, 0.1, 1.02), (1.95, 0.28, 1.02), 0.04, 0.04, BOARDS)
    m.box("iron", IRON, (0.10, 0.22, 0.10), move(1.47, 0.11, 0.99) @ turn(z=20), bevel=0.012)
    mark(m, "anvil", 1.75, 0.2, 0.99, number=False)
    # The quench trough, a tool rack, bars, a grindstone.
    m.box("wood", 0x7A5230, (1.5, 0.62, 0.55), move(3.9, 0.35, 0.05), bevel=0.02)
    m.box("paint", 0x2F5563, (1.34, 0.46, 0.02), move(3.9, 0.35, 0.585), bevel=0, corner=False)
    for s in (-1, 1):
        m.box("iron", IRON, (0.06, 0.66, 0.5), move(3.9 + s * 0.5, 0.35, 0.08), bevel=0)
        m.box("wood", 0x7A5230, (1.5, 0.07, 0.07), move(3.9, 0.35 + s * 0.28, 0.58), bevel=0.01)
    m.box("wood", TIMBER, (0.10, 2.2, 0.14), move(-0.93, 0.6, 1.75), bevel=0.015)
    for i in range(6):
        y = -0.3 + i * 0.36
        m.box("wood", BOARDS, (0.045, 0.045, 0.62), move(-0.84, y, 1.15), bevel=0)
        if i % 3 == 0:
            m.box("iron", IRON, (0.10, 0.26, 0.12), move(-0.84, y, 1.10), bevel=0.012)
        elif i % 3 == 1:
            m.tube([(-0.84, y - 0.06, 0.72), (-0.84, y + 0.02, 0.98), (-0.84, y, 1.2)], [0.018] * 3, "iron", IRON, sides=5)
            m.tube([(-0.84, y + 0.06, 0.72), (-0.84, y - 0.02, 0.98), (-0.84, y, 1.2)], [0.018] * 3, "iron", IRON, sides=5)
        else:
            ring = [(-0.82, y + 0.11 * math.cos(a), 1.12 + 0.13 * math.sin(a)) for a in [k * math.tau * 0.8 / 8 - 1 for k in range(9)]]
            m.tube(ring, [0.022] * 9, "iron", IRON, sides=5)
    for i in range(5):
        m.beam((4.6 + i * 0.09, 3.1, 0.06), (4.7 + i * 0.09, 3.2, 1.9 + 0.1 * (i % 3)), 0.04, 0.04, 0xD6D8DC, material="iron", bevel=0)
    m.tube([(4.35, -2.35, 0.72), (4.53, -2.35, 0.72)], [0.40, 0.40], "block", 0xB3A890, sides=16, soft=40)
    for x in (4.18, 4.7):
        for s in (-1, 1):
            m.beam((x, -2.35 + s * 0.35, 0.05), (x, -2.35, 0.78), 0.07, 0.07, TIMBER)
    m.at = yard.side("front")
    bracket(m, -3.1, 2.62)
    m.at = NONE


@model(14000)
def woodcutter(m):
    m.foot, m.note = (-6.0, -4.0, 6.0, 4.0), "an open shed on the left and at the back, the yard to the right"
    base = Body(m, 6.0, 4.0)
    base.foundation(-0.02, 0x7F776A)
    base.box("cobble", 0xC9B79C, -0.05, 0.04, 0.05, 0, 2)
    shed = Body(m, 3.6, 2.3, -2.3, 1.6)
    roof = shed.roof(2.85, 0.62, "x", 0.55, 0.4, 0x8A6B4C, sag=0.12)
    shed.gables(roof, color=0x8A6748, which=(0, 1), boards=True)
    places = [(-2.3 + x, y) for x in (-3.4, 0.0, 3.4) for y in (-0.55, 3.75)]
    posts(m, places, 0, 2.65, 0.26, 0.7, foot=False, span=(-5.9, 1.3))
    for y in (-0.55, 3.75):
        m.box("wood", TIMBER, (7.2, 0.24, 0.26), move(-2.3, y, 2.62), bevel=0.03)
    for x in (-5.7, -2.3, 1.1):
        m.box("wood", TIMBER, (0.22, 4.4, 0.24), move(x, 1.6, 2.64), bevel=0.02)
    m.at = shed.side("back")
    planking(m, -3.5, 3.5, 0.05, lambda x: 2.7, 0x8A6748)
    m.at = shed.side("left")
    planking(m, -2.2, 2.2, 0.05, lambda x: 2.7, 0x8A6748)
    m.at = NONE
    # Under it: a pit saw frame with a log and the long saw.
    for x in (-4.6, -1.4):
        for y in (0.75, 1.65):
            m.beam((x, y + (0.35 if y > 1.2 else -0.35), 0.03), (x, y, 1.15), 0.13, 0.13, TIMBER, up=(1, 0, 0))
        m.box("wood", TIMBER, (0.16, 1.5, 0.15), move(x, 1.2, 1.12), bevel=0.02)
    log(m, (-5.2, 1.2, 1.52), (-0.7, 1.2, 1.50), 0.27, sides=10)
    m.box("iron", 0xD6D8DC, (0.02, 0.24, 1.75), move(-2.9, 1.2, 0.55), bevel=0)
    for z in (0.50, 2.28):
        m.tube([(-2.9, 0.85, z), (-2.9, 1.55, z)], [0.035, 0.035], "wood", BOARDS, sides=6)
    m.blob("paint", 0xD9B47C, (1.0, 0.6, 0.16), move(-2.9, 1.2, 0.03), detail=2, rough=0.08, soft=70)
    # Stacked planks with sticks between.
    for k, (x, y, turned) in enumerate(((3.6, 3.0, 0), (3.7, 1.7, 3))):
        for layer in range(5 - k):
            z = 0.12 + layer * 0.14
            for j in range(4):
                m.box("wood", PLANK if (layer + j) % 3 else 0xC49A66, (3.6, 0.25, 0.07), move(x, y + (j - 1.5) * 0.27, z) @ turn(z=turned + m.random.uniform(-1, 1)), bevel=0, vary=0.12)
            for s in (-1.3, 0, 1.3):
                m.box("wood", TIMBER, (0.08, 1.1, 0.07), move(x + s, y, z - 0.07), bevel=0)
    log_pile(m, 3.9, -2.9, 0.04, 3.5, 0.21, 4, 5)
    for s in (-1.2, 1.2):  # Stakes keep the heap together.
        for y in (-4.0 + 0.09, -1.86):
            m.box("wood", OLD_TIMBER, (0.12, 0.12, 1.2 - FOUND * 0.3), move(3.9 + s, y, FOUND * 0.3), bevel=0.015)
    # A sawhorse with a branch, the chopping block and what was split.
    for x in (-0.55, 0.55):
        for s in (-1, 1):
            m.beam((-3.3 + x, -2.2 + s * 0.40, 0.03), (-3.3 + x, -2.2 - s * 0.28, 1.0), 0.09, 0.09, OLD_TIMBER, up=(1, 0, 0))
    m.beam((-4.0, -2.2, 0.50), (-2.6, -2.2, 0.50), 0.08, 0.08, OLD_TIMBER)
    log(m, (-4.35, -2.2, 0.84), (-2.2, -2.2, 0.84), 0.13)
    log(m, (0.4, -2.3, 0.03), (0.4, -2.3, 0.60), 0.40, sides=11)
    m.beam((0.42, -2.25, 0.66), (0.98, -2.55, 1.20), 0.045, 0.055, 0xB08652, bevel=0.01)
    m.prism([(-0.05, -0.10), (0.05, -0.12), (0.07, 0.12), (-0.05, 0.10)], 0.24, "iron", IRON, move(0.36, -2.12, 0.66) @ turn(y=40, z=-28), bevel=0.01)
    for i in range(16):
        a, q = i * 2.4, 0.75 + 0.5 * math.sqrt(i / 16)
        m.prism([(-0.09, 0), (0.09, 0), (0, 0.14)], 0.42, "wood", 0xC79B66, move(0.4 + q * math.cos(a), -2.3 + q * math.sin(a) * 0.8, 0.05) @ turn(z=a * 40), vary=0.14)
    # Fire wood along the back wall.
    for row in range(4):
        for i in range(12):
            log(m, (-0.8 + 0.17 * i - 0.3 + 0.08 * (row % 2), 2.95, 0.14 + row * 0.15), (-0.8 + 0.17 * i - 0.3 + 0.08 * (row % 2), 3.55, 0.14 + row * 0.15), 0.08, sides=5)
    way(m, 0)


@model(14000)
def tannery(m):
    m.foot, m.note = (-5.5, -3.25, 5.5, 3.25), "low; belongs near water. Frames and vats are models of their own"
    b = Body(m, 5.5, 3.25)
    b.foundation(0.95, 0x8D8577)
    b.walls(0.9, 2.45, "plaster", 0xDCC59B)
    b.framing(0.95, 2.45, {"front": (-3.6, -0.9, 1.3, 3.4), "back": (-2.7, 0, 2.7), "left": (0,), "right": (0,)}, color=OLD_TIMBER)
    roof = b.roof(2.45, 0.72, "x", 0.75, 0.55, 0x8B5E4B, sag=0.14)
    b.gables(roof, color=0x86684B, boards=True)
    # A vent along the ridge.
    vent = Body(m, 2.0, 0.55)
    top = roof.height(0, 0)
    for s in (-1, 1):
        for i in range(8):
            m.box("wood", 0x86684B, (0.10, 0.06, 0.75), move(-1.75 + i * 0.5, s * 0.5, top - 0.35), bevel=0)
    vent.box("paint", 0x2A2420, top - 0.4, top + 0.38, 0.12, 0, None)
    vent.roof(top + 0.38, 0.62, "x", 0.25, 0.2, 0x8B5E4B, tails=False)
    m.at = b.side("front")
    door(m, 0.2, 1.35, 2.15, lamp=-1, surround="wood", color=0x7A4F30)
    for x in (-2.3, 2.4):
        win(m, x, 1.15, 1.0, 0.85, shutters=0x86684B, frame=OLD_TIMBER)
    m.at = b.side("back")
    for x in (-3.9, 1.3):
        win(m, x, 1.15, 0.9, 0.8, shutters=None, frame=OLD_TIMBER)
    # Hides hung under the eaves.
    m.at = b.side("front")
    m.beam((2.0, -0.45, 2.02), (5.4, -0.45, 2.02), 0.07, 0.07, OLD_TIMBER)
    for x in (3.35, 4.05, 4.75):
        hide(m, move(x, -0.47, 2.0), 0.34, 1.15, (0x8A5D36, 0xB08652, 0x9C6F48)[int(x) % 3])
    m.at = NONE
    stack(m, -3.6, 1.2, 2.9, 5.7, (0.9, 0.9), 1)


def hide(m, place, w, h, color):
    """A skin, hung up by its upper edge or tied into a frame."""
    outline = [(-0.30, -1.0), (-0.12, -0.86), (0.12, -0.86), (0.32, -1.0), (0.62, -0.92), (0.55, -0.66), (0.72, -0.5), (0.68, -0.28),
               (1.0, -0.14), (0.9, 0.0), (0.3, -0.03), (-0.3, -0.03), (-0.9, 0.0), (-1.0, -0.14), (-0.68, -0.28), (-0.72, -0.5), (-0.55, -0.66), (-0.62, -0.92)]
    cut(m, [(x * w, z * h) for x, z in outline], 0.025, "paint", color, place, vary=0.08)


@model(5000)
def tannery_frames(m):
    m.foot, m.note = (-2.6, -0.6, 2.6, 0.6), "hides tied into drying frames, 5.2 m along x"
    for k, (x, color) in enumerate(((-1.75, 0xC59A66), (0.0, 0x9C6F48), (1.75, 0xB48555))):
        place = move(x, 0) @ turn(x=-9, z=m.random.uniform(-6, 6))
        m.at = place
        for s in (-1, 1):
            m.box("wood", OLD_TIMBER, (0.10, 0.10, 2.15 + 0.35), move(s * 0.75, 0, -0.35), bevel=0.012)
            m.box("wood", OLD_TIMBER, (1.75, 0.09, 0.10), move(0, 0, 1.08 + s * 0.88), bevel=0.012)
        hide(m, move(0, -0.02, 1.86), 0.60, 1.52, color)
        for z in (0.45, 0.95, 1.45):
            for s in (-1, 1):
                m.tube([(s * 0.42, 0, z), (s * 0.73, 0, z + 0.08)], [0.012, 0.012], "wood", 0xCDB583, sides=4, caps=(False, False))
        m.beam((0, 0.03, 1.75), (0, 1.0, -0.25), 0.08, 0.08, OLD_TIMBER)
    m.at = NONE


@model(7000)
def tannery_vats(m):
    m.foot, m.note = (-3.0, -2.0, 3.0, 2.0), "a paved place with four pits and two tubs"
    m.box("cobble", 0xC9BFB2, (6.0, 4.0, 0.12 - FOUND), move(0, 0, FOUND), bevel=0, cells=2)
    for i, (x, y) in enumerate(((-1.95, -0.85), (-0.35, -0.85), (-1.95, 0.85), (-0.35, 0.85))):
        for s in (-1, 1):
            m.box("wood", TIMBER, (1.45, 0.14, 0.30), move(x, y + s * 0.66, 0.08), bevel=0.02)
            m.box("wood", TIMBER, (0.14, 1.2, 0.30), move(x + s * 0.65, y, 0.08), bevel=0.02)
        m.box("paint", (0x5A3A22, 0x6E4A2A, 0x8A8468, 0x4A2E1E)[i], (1.2, 1.2, 0.02), move(x, y, 0.24), bevel=0, corner=False)
    hide(m, move(-0.35, -1.48, 0.42) @ turn(x=-8), 0.4, 0.45, 0x9C6F48)
    m.tube([(-1.95, 0.6, 0.2), (-1.6, 0.0, 1.35)], [0.03, 0.03], "wood", OLD_TIMBER, sides=6)
    for x, y, color in ((1.35, 0.95, 0x5A3A22), (2.2, -0.35, 0x7A6A48)):
        m.at = move(x, y, 0.1)
        m.tube([(0, 0, 0), (0, 0, 0.85)], [0.58, 0.68], "wood", 0x8A6240, sides=14, caps=(True, False), across=4)
        m.tube([(0, 0, 0.85), (0, 0, 0.6)], [0.62, 0.60], "wood", 0x6B4729, sides=14, caps=(False, False), across=4)
        ring = [(q * math.cos(k * math.tau / 14), q * math.sin(k * math.tau / 14), 0.85) for q in (0.68, 0.62) for k in range(14)]
        m.mesh(ring, [(k, (k + 1) % 14, 14 + (k + 1) % 14, 14 + k) for k in range(14)], "wood", 0x8A6240)
        m.tube([(0, 0, 0.60), (0, 0, 0.70)], [0.6, 0.6], "paint", color, sides=14, caps=(False, True), corner=False)
        for z, q in ((0.15, 0.605), (0.65, 0.665)):
            m.tube([(0, 0, z), (0, 0, z + 0.05)], [q, q + 0.004], "iron", IRON, sides=14, caps=(False, False))
        m.at = NONE
    m.box("wood", TIMBER, (0.12, 0.12, 1.6), move(1.1, -1.75, 0), bevel=0.015)
    m.box("wood", TIMBER, (0.12, 0.12, 1.6), move(2.85, -1.75, 0), bevel=0.015)
    m.beam((0.95, -1.75, 1.5), (3.0, -1.75, 1.5), 0.09, 0.09, OLD_TIMBER)
    for x, c in ((1.55, 0xB08652), (2.35, 0x8A5D36)):
        hide(m, move(x, -1.80, 1.48), 0.34, 1.05, c)


@model(26000)
def tavern(m):
    m.foot, m.note = (-7.0, -7.6, 7.0, 4.5), "the house is z -4.5..4.5; tables stand on a terrace in front of its right half"
    b = Body(m, 7.0, 4.5)
    b.foundation(0.45, 0x8D8577)
    b.walls(0.4, 3.0, "stone", 0xB3A996)
    b.corner_stones(0.45, 2.75)
    up = Body(m, 7.25, 4.85)
    up.walls(3.0, 5.6, "plaster", OCHRE, 0.10)
    up.framing(3.05, 5.6, {"front": (-4.6, -2.3, 0.2, 2.6, 4.9), "back": (-3.5, 0, 3.5), "left": (-1.6, 1.6), "right": (-1.6, 1.6)})
    for side in ("front", "back"):  # The ends of the beams that carry it.
        m.at = up.side(side)
        for i in range(12):
            m.box("wood", TIMBER, (0.20, 0.55, 0.22), move(-6.6 + i * 1.2, 0.30, 2.82), bevel=0.025)
    roof = up.roof(5.6, 0.86, "x", 0.55, 0.45, RED_TILES, sag=0.12)
    up.gables(roof, color=OCHRE, window=True, light=False)
    m.at = NONE
    for x in (-4.4, 4.4):
        dormer(m, roof, x, -3.4, 1.5, 1.35, OCHRE, light=False, back=2.4)
    m.at = b.side("front")
    door(m, -0.9, 1.5, 2.55, lamp=1, color=0x4F6B55)
    bracket(m, -2.2, 2.72, 1.35)
    for x in (-5.55, -3.35):
        win(m, x, 1.05, 0.9, 1.25, shutters=0x7E4233, flowers=RED_WHITE)
    for x in (2.6, 5.0):
        win(m, x, 1.05, 1.35, 1.25, shutters=None)
    m.at = up.side("front")
    for x in (-5.8, -3.45, -1.05, 1.4, 3.75, 6.0):
        win(m, x, 3.95, 0.9, 1.05, light=x in (-3.45, 1.4, 3.75), shutters=None, flowers=BLUE_YELLOW if x in (-1.05, 3.75) else None)
    m.at = b.side("back")
    door(m, 3.6, 1.1, 2.35, surround="wood")
    for x in (-4.5, -1.5, 1.4):
        win(m, x, 1.2, 0.95, 1.1, shutters=0x7E4233, light=False)
    m.at = up.side("back")
    for x in (-5.2, -1.75, 1.75, 5.2):
        win(m, x, 3.95, 0.9, 1.05, shutters=None, light=False)
    for side in ("left", "right"):
        m.at = b.side(side)
        for x in (-2, 2):
            win(m, x, 1.15, 0.95, 1.15, shutters=0x7E4233, light=False)
        m.at = up.side(side)
        win(m, 0, 3.95, 1.0, 1.05, shutters=None, light=False)
    m.at = NONE
    stack(m, -5.0, 1.6, 6.8, 11.6, (1.35, 1.0), 3)
    stack(m, 5.2, 1.6, 6.8, 11.2, (1.0, 1.0), 2)
    # The terrace.
    m.box("stone", 0x8D8577, (6.6, 2.95, 0.02 - FOUND), move(3.65, -6.1, FOUND), bevel=0.03, cells=2, grain="x")
    m.box("cobble", 0xD2C8BA, (6.5, 2.85, 0.08), move(3.65, -6.1, -0.02), bevel=0, cells=2)
    table(m, move(2.2, -6.1, 0.05) @ turn(z=4))
    table(m, move(5.2, -6.0, 0.05) @ turn(z=-6))
    for x in (0.5, 6.8):
        m.box("wood", TIMBER, (0.13, 0.13, 2.55), move(x, -7.4, 0.02), bevel=0.02)
    m.tube([(0.5, -7.4, 2.5), (2.1, -7.42, 2.28), (3.65, -7.42, 2.2), (5.2, -7.42, 2.28), (6.8, -7.4, 2.5)], [0.014] * 5, "wood", 0xB99A5B, sides=4)
    for i, x in enumerate((1.2, 2.1, 3.0, 3.9, 4.8, 5.7)):  # Pennants.
        z = 2.2 + 0.30 * ((x - 3.65) / 3.15) ** 2
        m.prism([(-0.20, 0), (0, -0.42), (0.20, 0)], 0.015, "paint", (0xB5402F, 0xD9B45C, 0x4C7391)[i % 3], move(x, -7.42, z))
    for x, z in ((6.4, -5.2), (6.35, -6.9)):
        m.tube([(x, z, 0.04), (x, z, 0.25), (x, z, 0.6), (x, z, 0.8)], [0.26, 0.33, 0.33, 0.26], "wood", 0x9A6A40, sides=10, across=2)


@model(15000)
def mill(m):
    m.foot, m.note = (-3.4, -3.4, 3.4, 3.4), "windmill; put mill_sails at the mark `pivot`, it turns about its z axis"
    sides = 12
    m.at = turn(z=15)
    ring = lambda z: 3.35 - 0.115 * z
    m.tube([(0, 0, z) for z in (FOUND, 0.0, 1.3)], [3.4, 3.35, ring(1.3) + 0.06], "stone", 0x9C9384, sides=sides, soft=20, across=10, caps=(False, True))
    m.tube([(0, 0, z) for z in (1.3, 3.2, 5.4, 7.6, 9.6)], [ring(z) for z in (1.3, 3.2, 5.4, 7.6, 9.6)], "plaster", WHITE, sides=sides, soft=20, caps=(False, True))
    for z in (1.30, 5.3, 9.4):
        m.tube([(0, 0, z), (0, 0, z + 0.2)], [ring(z) + 0.07, ring(z) + 0.05], "wood", TIMBER, sides=sides, soft=20, across=8)
    m.tube([(0, 0, 9.6), (0, 0, 9.95), (0, 0, 10.4)], [2.55, 2.62, 2.45], "wood", BOARDS, sides=sides, soft=20, across=6)
    cone(m, 2.85, 10.35, 13.2, sides, 7, 0x7E4233, cast=-0.18)
    # A gallery around the tower.
    for k in range(sides):
        a = (k + 0.5) * math.tau / sides
        m.at = turn(z=math.degrees(a)) @ move(0, -(ring(3.0) + 0.45))
        w = 2 * (ring(3.0) + 1.0) * math.tan(math.pi / sides)
        m.mesh([(-w / 2, -0.55, 3.08), (w / 2, -0.55, 3.08), (w * 0.36, 0.72, 3.08), (-w * 0.36, 0.72, 3.08),
                (-w / 2, -0.55, 2.98), (w / 2, -0.55, 2.98), (w * 0.36, 0.72, 2.98), (-w * 0.36, 0.72, 2.98)],
               [(0, 1, 2, 3), (7, 6, 5, 4), (4, 5, 1, 0)], "wood", PLANK, vary=0.12)
        m.box("wood", TIMBER, (0.10, 0.10, 0.95), move(-w / 2, -0.48, 3.08), bevel=0.012)
        m.box("wood", TIMBER, (w, 0.07, 0.08), move(0, -0.48, 3.95), bevel=0.01)
        m.box("wood", TIMBER, (w, 0.05, 0.06), move(0, -0.48, 3.52), bevel=0)
        m.beam((0, 0.42, 2.1), (0, -0.42, 2.96), 0.11, 0.11, TIMBER)
    m.at = move(0, -ring(1.0) + 0.05)
    door(m, 0, 1.2, 2.15, lamp=1, surround="stone", color=0x4C7391)
    m.at = turn(z=0) @ move(0, -ring(5.9) * math.cos(math.pi / 12) - 0.06, 0)
    win(m, 0, 5.9, 0.8, 1.0, shutters=None)
    m.at = turn(z=90) @ move(0, -ring(5.9) * math.cos(math.pi / 12) - 0.06, 0)
    win(m, 0, 5.9, 0.8, 1.0, shutters=None)
    m.at = turn(z=-90) @ move(0, -ring(7.6) * math.cos(math.pi / 12) - 0.06, 0)
    win(m, 0, 7.4, 0.8, 1.0, shutters=None, light=False)
    m.at = NONE
    m.tube([(0, 0.5, 10.15), (0, -3.35, 10.15)], [0.22, 0.20], "wood", TIMBER, sides=10)
    m.box("wood", TIMBER, (1.0, 0.5, 1.0), move(0, -2.45, 9.65), bevel=0.03)
    for s in (-1, 1):  # The pole that turns the cap.
        m.beam((s * 0.9, 2.2, 9.9), (0, 4.4, 4.2), 0.13, 0.13, OLD_TIMBER)
    mark(m, "pivot", 0, -3.35, 10.15, number=False)


@model(4000)
def mill_sails(m):
    m.foot, m.note = (-6.0, -0.4, 6.0, 0.4), "hangs in the air: origin in the hub, turns about z"
    m.floats = True
    m.tube([(0, 0.05, 0), (0, -0.55, 0)], [0.36, 0.30], "wood", TIMBER, sides=10)
    m.tube([(0, -0.55, 0), (0, -0.66, 0)], [0.24, 0.10], "iron", IRON, sides=10)
    for k in range(4):
        m.at = turn(y=90 * k + 20) @ move(0, -0.16 - 0.10 * (k % 2))
        m.box("wood", TIMBER, (0.20, 0.17, 5.9), move(0, 0, 0.0), bevel=0.02, taper=(0.55, 0.6))
        place = move(0.1, 0.0, 0) @ turn(z=-14)
        for i in range(8):
            m.box("wood", BOARDS, (1.35, 0.05, 0.07), place @ move(0.60, 0, 1.15 + i * 0.64), bevel=0)
        for x in (0.62, 1.24):
            m.box("wood", BOARDS, (0.06, 0.05, 4.62), place @ move(x, 0.02, 1.13), bevel=0)
        # The cloth, a little blown out.
        n = 6
        for lift, flip in ((-0.035, False), (-0.05, True)):
            pts = [(x, lift - 0.10 * math.sin(math.pi * j / n) * math.sin(math.pi * (i + 0.5) / 4), 1.2 + 4.4 * j / n) for j in range(n + 1) for i, x in enumerate((0.05, 0.45, 0.85, 1.25))]
            faces = [(j * 4 + i, j * 4 + i + 1, j * 4 + i + 5, j * 4 + i + 4) for j in range(n) for i in range(3)]
            m.mesh(pts, faces if flip else [f[::-1] for f in faces], "plaster", 0xE2D3B4, place=place, soft=80, vary=0.03)


# --- the square ---------------------------------------------------------------

@model(13000)
def market_hall(m):
    m.foot, m.note = (-6.0, -4.0, 6.0, 4.0), "open on all sides between the posts, 3 m high inside; give the posts boxes of their own, not the hall"
    base = Body(m, 6.0, 4.0)
    base.foundation(0.05, 0x8D8577)
    base.box("cobble", 0xD8CFC2, 0.0, 0.14, 0.18, 0, 2)
    places = [(x, y) for x in (-5.3, -1.77, 1.77, 5.3) for y in (-3.3, 3.3)]
    for x, y in places:
        m.box("block", LIGHT_STONE, (0.62, 0.62, 0.62), move(x, y, 0.1), bevel=0.05, taper=(0.86, 0.86), vary=0.08)
        m.box("wood", TIMBER, (0.34, 0.34, 2.5), move(x, y, 0.70), bevel=0.04)
        for d in ((1, 0), (-1, 0), (0, -y / abs(y))):
            if abs(x + d[0]) < 5.5:
                m.beam((x, y, 2.35), (x + d[0] * 0.95, y + d[1] * 0.95, 3.2), 0.17, 0.17, TIMBER, bevel=0.02)
    for y in (-3.3, 3.3):
        m.box("wood", TIMBER, (11.5, 0.32, 0.34), move(0, y, 3.15), bevel=0.035)
    for x in (-5.3, -1.77, 1.77, 5.3):
        m.box("wood", TIMBER, (0.28, 6.7, 0.30), move(x, 0, 3.40), bevel=0.03)
        m.box("wood", TIMBER, (0.22, 0.22, 2.3), move(x, 0, 3.7), bevel=0.02)
        for s in (-1, 1):
            m.beam((x, s * 1.7, 3.7), (x, 0, 5.2), 0.15, 0.15, TIMBER)
    top = Body(m, 5.6, 3.6)
    roof = top.roof(3.60, 0.88, "x", 0.75, 0.5, RED_TILES, sag=0.14)
    top.gables(roof, color=CREAM, posts=True)
    # A lantern turret in the middle of the ridge.
    ridge = roof.height(0, 0)
    turret(m, 0, 0, ridge - 0.7, 1.7, 0.62, RED_TILES, bell=True)
    m.at = NONE
    for x in (-3.5, 3.5):
        m.tube([(x, 0, 3.45), (x, 0, 2.95)], [0.014, 0.014], "dark_iron", DARK_IRON, sides=4)
        lantern_glass(m, x, 0, 2.55)
        mark(m, "lantern", x, 0, 2.55)
    for y in (-2.6, 2.6):
        bench(m, move(0, y, 0.14), 2.6)


def turret(m, x, y, z, high, half, color, bell=False, clocks=False):
    """An open or a closed little tower on a roof."""
    keep = m.at
    m.at = keep @ move(x, y, z)
    if bell:
        m.box("wood", 0x86684B, (2 * half, 2 * half, high * 0.45), bevel=0.02)
        for sx in (-1, 1):
            for sy in (-1, 1):
                m.box("wood", TIMBER, (0.15, 0.15, high * 0.62), move(sx * (half - 0.07), sy * (half - 0.07), high * 0.42), bevel=0.015)
        m.tube([(0, 0, high * 0.98), (0, 0, high * 0.9), (0, 0, high * 0.66), (0, 0, high * 0.60)], [0.08, 0.17, 0.23, 0.29], "iron", BRASS, sides=10, soft=60)
    else:
        m.box("plaster", CREAM, (2 * half - 0.1, 2 * half - 0.1, high), bevel=0)
        for sx in (-1, 1):
            for sy in (-1, 1):
                m.box("wood", TIMBER, (0.2, 0.2, high), move(sx * (half - 0.09), sy * (half - 0.09)), bevel=0.02)
    inner = m.at
    if clocks:
        for a in range(0, 360, 90):
            m.at = inner @ turn(z=a) @ move(0, -half)
            clock(m, 0.0, high - half * 0.92, half * 0.74)
            m.at = inner
    hipped(m, half + 0.28, half + 0.28, high, high + half * 2.7, rows=max(4, round(half * 6)), color=color, cast=0.25)
    vane(m, 0, 0, high + half * 2.7)
    m.at = keep


@model(24000)
def town_hall(m):
    m.foot, m.note = (-6.5, -6.3, 6.5, 4.75), "the body is z -4.75..4.75, the porch in the middle of the front reaches farther"
    b = Body(m, 6.5, 4.75)
    b.foundation(0.6, 0x978D7E, 0.05)
    b.walls(0.55, 3.55, "stone", 0xC0B5A1)
    b.corner_stones(0.6, 3.35, 0xCDC3B0)
    b.box("block", 0xCDC3B0, 3.45, 3.68, -0.08, 0.05, 1.4)
    b.walls(3.6, 6.6, "plaster", WHITE)
    b.framing(3.66, 6.6, {"front": (-5.0, -3.4, -1.75, 1.75, 3.4, 5.0), "back": (-3.9, -1.3, 1.3, 3.9), "left": (-1.6, 1.6), "right": (-1.6, 1.6)}, braces=False)
    roof = b.roof(6.6, 0.92, "x", 0.5, 0.4, SLATE, sag=0.08)
    b.gables(roof, color=WHITE, window=True, light=False)
    # The middle of the front: a porch on arches, a gable with the clock.
    porch = Body(m, 1.95, 1.0, 0, -5.3)
    m.at = NONE
    m.box("block", 0xAEA492, (4.3, 2.2, 0.05 - FOUND), move(0, -5.35, FOUND), bevel=0.04)
    m.at = porch.side("front")
    pierced(m, 1.95, 0.0, 3.55, 1.05, 1.75, 0.5, "stone", 0xC0B5A1)
    arch_stones(m, 1.05, 1.75, 0.05, -0.06, 0.30, 0.30, 0xCDC3B0)
    for side in ("left", "right"):
        m.at = porch.side(side)
        pierced(m, 1.0, 0.0, 3.55, 0.55, 1.75, 0.45, "stone", 0xC0B5A1)
    porch.box("block", 0xCDC3B0, 3.45, 3.68, -0.08, 0.05, 1.4)
    porch.walls(3.6, 6.9, "plaster", WHITE)
    porch.framing(3.66, 6.9, {"front": (-0.95, 0.95)}, braces=False)
    front = Body(m, 1.95, 2.6, 0, -3.7)
    peak = front.roof(6.9, 1.15, "y", 0.4, 0.4, SLATE)
    front.gables(peak, color=WHITE, which=(0,), posts=False)
    m.at = front.side("front")
    clock(m, -0.02, 7.62, 0.62)
    m.at = porch.side("front")
    win(m, 0, 4.35, 1.5, 1.75, shutters=None, flowers=RED_WHITE)
    m.at = b.side("front")
    door(m, 0, 1.7, 2.9, color=0x4C6A80)
    for s in (-1, 1):
        for x in (3.05, 5.15):
            win(m, s * x, 1.3, 1.1, 1.55, shutters=None)
        for x in (2.6, 4.2, 5.75):
            win(m, s * x, 4.45, 0.95, 1.45, shutters=None, light=x == 4.2, flowers=BLUE_YELLOW if x == 4.2 else None)
    m.at = porch.side("front")
    for s in (-1, 1):
        buildings.lantern(m, s * 1.62, 2.3)
        mark(m, "lantern", s * 1.62, -0.26, 2.49)
    m.at = b.side("back")
    door(m, 0, 1.2, 2.5, surround="stone")
    for x in (-4.4, -2.2, 2.2, 4.4):
        win(m, x, 1.3, 1.0, 1.5, shutters=None, light=False)
    for x in (-5.2, -2.6, 0, 2.6, 5.2):
        win(m, x, 4.45, 0.95, 1.4, shutters=None, light=False)
    for side in ("left", "right"):
        m.at = b.side(side)
        for x in (-2.8, 0, 2.8):
            win(m, x, 1.3, 1.0, 1.5, shutters=None, light=False)
            win(m, x, 4.45, 0.95, 1.4, shutters=None, light=False)
    m.at = NONE
    ridge = roof.height(0, 0)
    turret(m, 0, 0, ridge - 0.95, 2.7, 0.95, SLATE, clocks=True)
    stack(m, -4.9, 1.4, 8.0, 12.2, (1.15, 0.95), 2)
    stack(m, 4.9, 1.4, 8.0, 12.2, (1.15, 0.95), 2)


# --- harbour ------------------------------------------------------------------

@model(20000)
def warehouse(m):
    m.foot, m.note = (-4.5, -6.5, 4.5, 6.5), "the gable with the hoist (mark `hoist`) is the front"
    b = Body(m, 4.5, 6.5)
    b.foundation(0.7, 0x8D8577)
    b.walls(0.65, 3.4, "stone", 0xA39A8B)
    b.corner_stones(0.7, 3.2)
    b.boards(3.4, 6.3, 0x7C5A40)
    b.corners(3.4, 6.3)
    for side in ("front", "right", "back", "left"):
        m.at, half = b.side(side), b.half(side)
        timber(m, (-half, 3.42), (half, 3.42), 0.28, 0.07, thick=0.24)
    roof = b.roof(6.3, 1.0, "y", 0.5, 0.45, 0x8F5644, sag=0.12)
    b.gables(roof, color=0x7C5A40, boards=True)
    m.at = b.side("front")
    gate(m, 0, 2.6, 2.75, 0x55705F)
    buildings.lantern(m, 1.95, 2.1)
    mark(m, "lantern", 1.95, -0.26, 2.29)
    for z, w, h in ((3.95, 1.7, 1.95), (6.85, 1.5, 1.75)):
        gate(m, 0, w, h, 0x55705F, note=False, z=z)
        m.box("wood", TIMBER, (w + 0.5, 0.55, 0.12), move(0, -0.18, z - 0.12), bevel=0.02)
    for s in (-1, 1):
        win(m, s * 3.1, 1.4, 0.8, 1.0, shutters=0x55705F)
        win(m, s * 2.6, 4.4, 0.8, 0.95, shutters=None, light=False)
    z = roof.height(0, 6.5) - 0.75
    m.beam((0, 0.6, z), (0, -1.75, z), 0.22, 0.24, TIMBER)
    m.beam((0, 0.02, z - 0.95), (0, -1.0, z - 0.05), 0.13, 0.13, TIMBER)
    m.tube([(-0.07, -1.5, z - 0.30), (0.07, -1.5, z - 0.30)], [0.19, 0.19], "wood", BOARDS, sides=12)
    m.tube([(0, -1.68, z - 0.3), (0, -1.68, 3.2)], [0.022, 0.022], "wood", 0xCDB583, sides=5)
    m.tube([(0, -1.68, 3.2), (0.0, -1.60, 3.05), (0, -1.68, 2.94), (0, -1.78, 3.02)], [0.03] * 4, "iron", IRON, sides=5)
    mark(m, "hoist", 0, -1.68, 2.95, number=False)
    for side in ("left", "right"):
        m.at = b.side(side)
        for x in (-4, 0, 4):
            win(m, x, 1.5, 0.8, 0.95, shutters=None, light=False)
            win(m, x, 4.4, 0.8, 0.95, shutters=0x55705F, light=False)
    m.at = b.side("back")
    door(m, 0, 1.3, 2.4, surround="stone", color=0x55705F)


@model(9000)
def fisher_hut(m):
    m.foot, m.note = (-2.75, -2.25, 2.75, 2.25), "drying fish on the left side"
    b = Body(m, 2.75, 2.25)
    b.foundation(0.35, 0x8D8577)
    b.boards(0.35, 2.45, 0x74909B)
    b.corners(0.35, 2.45, 0.2, OLD_TIMBER)
    roof = b.roof(2.45, 0.95, "y", 0.45, 0.4, 0x6E5B4A, sag=0.10)
    b.gables(roof, color=0x74909B, boards=True)
    m.at = b.side("front")
    door(m, -0.75, 1.05, 2.2, lamp=1, surround="wood", color=0xD8CBB0)
    win(m, 1.45, 1.15, 0.85, 0.9, shutters=0xD8CBB0, frame=0xCFC2A6)
    m.at = b.side("right")
    win(m, 0, 1.15, 0.9, 0.9, shutters=None, frame=0xCFC2A6)
    m.tube([(1.2, -0.10, 0.02), (1.45, -0.02, 2.1)], [0.035, 0.03], "wood", OLD_TIMBER, sides=6)  # An oar.
    m.prism([(-0.09, 0), (0.09, 0), (0.11, 0.55), (0.04, 0.72), (-0.04, 0.72), (-0.11, 0.55)], 0.03, "wood", 0xB5402F, move(1.45, -0.035, 1.75) @ turn(y=6))
    m.at = b.side("left")
    for x in (-1.6, 1.6):
        m.beam((x, 0.05, 2.0), (x, -0.55, 2.05), 0.08, 0.08, OLD_TIMBER)
    m.beam((-1.8, -0.48, 2.0), (1.8, -0.48, 2.0), 0.05, 0.05, OLD_TIMBER)
    for i in range(9):
        x = -1.4 + i * 0.35
        m.tube([(x, -0.48, 1.98), (x, -0.48, 1.9), (x, -0.48, 1.72), (x, -0.48, 1.52), (x, -0.48, 1.46), (x, -0.48, 1.36)],
               [0.02, 0.05, 0.075, 0.03, 0.025, 0.08], "paint", 0xA9B4B8 if i % 3 else 0xC0A890, sides=6, across=1)
    m.at = b.side("back")
    win(m, 0, 1.2, 0.8, 0.8, shutters=None, frame=0xCFC2A6, light=False)
    m.at = NONE
    # A crooked stove pipe.
    m.tube([(1.5, 1.0, 3.0), (1.5, 1.0, 4.45), (1.62, 1.0, 4.75), (1.62, 1.0, 5.1)], [0.12] * 4, "iron", IRON, sides=8, caps=(False, False))
    m.tube([(1.62, 1.0, 5.1), (1.62, 1.0, 5.25)], [0.24, 0.02], "iron", IRON, sides=8)
    mark(m, "smoke", 1.62, 1.0, 5.2)


@model(12000)
def boathouse(m):
    m.foot, m.note = (-3.0, -5.0, 3.0, 5.0), "open to the front, which belongs at the water; the slip goes 4 m on and 1.2 m down"
    b = Body(m, 3.0, 5.0)
    b.foundation(0.0, 0x8D8577)
    b.box("wood", 0x7C6A55, -0.05, 0.05, 0.1, 0, None)
    for side in ("left", "right", "back"):
        m.at, half = b.side(side), b.half(side)
        m.box("stone", 0x8D8577, (2 * half - 0.05, 0.35, 0.55), move(0, 0.2, 0.0), bevel=0.03, grain="x")
        planking(m, -half + 0.06, half - 0.06, 0.5, lambda x: 2.9, GREY_BOARDS)
        m.box("wood", 0x6B5B49, (2 * half - 0.3, 0.05, 2.4), move(0, 0.13, 0.5), bevel=0, grain="z")
        for x in (-half * 0.5, half * 0.5) if side != "back" else (0,):
            win(m, x, 1.35, 0.85, 0.85, shutters=None, frame=0xCFC2A6, light=False)
    b.corners(0.0, 2.9, 0.26, OLD_TIMBER)
    roof = b.roof(2.9, 0.85, "y", 0.45, 0.45, 0x5E6F6A, sag=0.12)
    b.gables(roof, color=GREY_BOARDS, boards=True)
    m.at = b.side("front")
    m.box("wood", TIMBER, (5.9, 0.28, 0.28), move(0, 0.12, 2.66), bevel=0.03)
    for s in (-1, 1):
        m.beam((s * 2.75, 0.12, 1.9), (s * 1.95, 0.12, 2.68), 0.15, 0.15, TIMBER)
        # The leaves stand open.
        m.at = b.side("front") @ move(s * 2.9, 0) @ turn(z=s * 115)
        for i in range(9):
            m.box("wood", 0x4C7391, (0.27, 0.05, 2.4), move(-s * (0.17 + i * 0.28), 0, 0.12), bevel=0, vary=0.10)
        for z in (0.45, 2.0):
            m.box("wood", OLD_TIMBER, (2.4, 0.12, 0.14), move(-s * 1.27, 0, z), bevel=0.01)
        m.at = b.side("front")
    buildings.lantern(m, 2.45, 2.45)
    mark(m, "lantern", 2.45, -0.26, 2.64)
    m.at = NONE
    for s in (-0.55, 0.55):  # Two rails and sleepers.
        m.beam((s, 3.6, 0.14), (s, -5.0, 0.14), 0.16, 0.16, TIMBER)
        m.beam((s, -4.95, 0.14), (s, -9.0, -1.1), 0.16, 0.16, TIMBER)
    for i in range(7):
        t = i / 6
        m.box("wood", OLD_TIMBER, (2.0, 0.22, 0.16), move(0, -5.2 - 3.6 * t, -0.08 - 1.12 * t), bevel=0.02, vary=0.1)
    small_boat(m, move(0, 0.4, 0.24))
    way(m, 0)


@model(9000)
def smokehouse(m):
    m.foot, m.note = (-2.0, -2.0, 2.0, 2.0), "smokes fish; tall and narrow, smoke comes from the ridge"
    b = Body(m, 2.0, 2.0)
    b.foundation(1.1, 0x857C70)
    b.boards(1.1, 4.3, TAR)
    b.corners(1.1, 4.3, 0.2, TIMBER)
    roof = b.roof(4.3, 1.25, "x", 0.4, 0.35, 0x6E5B4A)
    b.gables(roof, color=TAR, boards=True)
    top = roof.height(0, 0)
    vent = Body(m, 0.9, 0.4)
    vent.box("paint", 0x2A2420, top - 0.5, top + 0.35, 0.1, 0, None)
    for s in (-1, 1):
        for i in range(5):
            m.box("wood", TIMBER, (0.09, 0.06, 0.85), move(-0.8 + i * 0.4, s * 0.37, top - 0.5), bevel=0)
    vent.roof(top + 0.35, 0.8, "x", 0.25, 0.2, 0x6E5B4A, tails=False)
    mark(m, "smoke", 0, 0, top + 0.4)
    m.at = b.side("front")
    door(m, 0, 1.0, 2.1, surround="wood", color=0x7C5A40)
    for z in (2.6, 3.4):
        m.box("wood", 0x3A2C20, (1.3, 0.05, 0.30), move(0, 0.03, z), bevel=0)
        for k in range(3):
            m.box("wood", OLD_TIMBER, (1.4, 0.10, 0.05), move(0, 0.0, z + k * 0.12) @ turn(x=-30), bevel=0)
    m.at = b.side("right")
    log_pile(m, 0, -0.35, 0.0, 2.2, 0.12, 3, 3)


@model(7000)
def harbour_crane(m):
    m.foot, m.note = (-1.5, -1.5, 1.5, 1.5), "the arm reaches 4.4 m out of the front, 5.5 m high; mark `hook`"
    m.box("stone", 0x978D7E, (3.0, 3.0, 0.3 - FOUND), move(0, 0, FOUND), bevel=0.06, cells=2, grain="x")
    for a in range(4):
        m.at = turn(z=45 + 90 * a)
        m.beam((0, -1.75, 0.36), (0, 1.75, 0.36), 0.24, 0.24, TIMBER) if a < 2 else None
        m.beam((0, -1.6, 0.45), (0, -0.12, 2.5), 0.17, 0.17, TIMBER)
    m.at = NONE
    m.box("wood", TIMBER, (0.42, 0.42, 5.6), move(0, 0, 0.3), bevel=0.05)
    m.beam((0, 1.9, 3.6), (0, -4.4, 6.1), 0.30, 0.34, TIMBER, bevel=0.03)
    for s in (-1, 1):
        m.beam((s * 0.20, 0, 2.6), (s * 0.20, -2.6, 5.25), 0.13, 0.17, TIMBER)
        m.beam((s * 0.16, 1.75, 3.75), (s * 0.16, 0.1, 5.8), 0.07, 0.10, OLD_TIMBER)
    m.box("block", 0x8D8577, (0.9, 0.7, 0.75), move(0, 1.75, 2.75), bevel=0.05)  # The counterweight.
    for s in (-1, 1):
        m.box("iron", IRON, (0.05, 0.10, 1.0), move(s * 0.46, 1.75, 2.72), bevel=0)
    m.tube([(-0.65, -0.62, 1.55), (0.65, -0.62, 1.55)], [0.17, 0.17], "wood", BOARDS, sides=10)
    m.tube([(-0.30, -0.62, 1.55), (0.30, -0.62, 1.55)], [0.23, 0.23], "wood", 0xCDB583, sides=10, scale=0.5)
    for s in (-1, 1):
        for k in range(4):
            a = k * math.pi / 4 + 0.3
            m.beam((s * 0.68, -0.62 - 0.6 * math.cos(a), 1.55 - 0.6 * math.sin(a)), (s * 0.68, -0.62 + 0.6 * math.cos(a), 1.55 + 0.6 * math.sin(a)), 0.05, 0.06, OLD_TIMBER, bevel=0)
        m.beam((s * 0.5, -0.62, 1.55), (s * 0.16, 0, 1.75), 0.12, 0.12, TIMBER)
    m.tube([(0, -0.8, 1.6), (0, -4.1, 6.15), (0, -4.35, 6.0), (0, -4.38, 1.9)], [0.022] * 4, "wood", 0xCDB583, sides=5)
    m.tube([(-0.05, -4.2, 5.98), (0.05, -4.2, 5.98)], [0.22, 0.22], "iron", IRON, sides=12)
    m.box("wood", TIMBER, (0.14, 0.2, 0.3), move(0, -4.38, 1.72), bevel=0.02)
    m.tube([(0, -4.38, 1.72), (0, -4.28, 1.55), (0, -4.38, 1.42), (0, -4.5, 1.52)], [0.03] * 4, "iron", IRON, sides=6)
    mark(m, "hook", 0, -4.38, 1.45, number=False)


@model(9000)
def harbour_light(m):
    m.foot, m.note = (-2.0, -2.0, 2.0, 2.0), "for the end of the mole; `fire_1` is the light"
    sides = 12
    r = lambda z: 1.95 - 0.10 * z
    m.at = turn(z=15)
    m.tube([(0, 0, FOUND), (0, 0, 0.9)], [2.05, 2.0], "stone", 0x8D8577, sides=sides, soft=20, across=6, caps=(False, True))
    m.tube([(0, 0, z) for z in (0.9, 3.0, 5.0, 6.6)], [r(z) for z in (0.9, 3.0, 5.0, 6.6)], "plaster", WHITE, sides=sides, soft=20, caps=(False, True))
    m.tube([(0, 0, 3.2), (0, 0, 4.6)], [r(3.2) + 0.03, r(4.6) + 0.03], "plaster", 0xB5503F, sides=sides, soft=20, caps=(True, True))
    m.tube([(0, 0, 6.5), (0, 0, 6.75), (0, 0, 6.9)], [1.35, 1.75, 1.75], "block", LIGHT_STONE, sides=sides, soft=20)
    for k in range(sides):
        a, b = (Vector((1.62 * math.cos(q), 1.62 * math.sin(q), 0)) for q in ((k + d) * math.tau / sides for d in (0, 1)))
        m.box("dark_iron", DARK_IRON, (0.05, 0.05, 0.85), move(a.x, a.y, 6.9), bevel=0)
        for z in (7.3, 7.72):
            m.beam(a + Vector((0, 0, z)), b + Vector((0, 0, z)), 0.04, 0.04, DARK_IRON, material="dark_iron", bevel=0)
        if k % 2 == 0:
            q = k * math.tau / sides
            m.box("dark_iron", DARK_IRON, (0.08, 0.08, 1.35), move(0.80 * math.cos(q), 0.80 * math.sin(q), 6.9), bevel=0)
    m.tube([(0, 0, 6.9), (0, 0, 7.2)], [0.78, 0.78], "block", LIGHT_STONE, sides=sides, soft=20)
    m.tube([(0, 0, 7.2), (0, 0, 8.2)], [0.62, 0.62], "glow", sides=sides, soft=20, caps=(False, False), corner=False)
    cone(m, 1.15, 8.2, 9.5, sides, 4, 0x7E4233)
    m.blob("iron", BRASS, (0.13, 0.13, 0.13), move(0, 0, 9.6), detail=1)
    mark(m, "fire", 0, 0, 7.7)
    m.at = NONE
    m.box("block", LIGHT_STONE, (1.75, 0.8, 2.45 - FOUND), move(0, -1.68, FOUND), bevel=0.04)
    m.at = move(0, -2.08)
    door(m, 0, 1.0, 2.1, color=0x4C7391)
    m.at = move(0, -r(5.2) * 0.966 - 0.02)
    win(m, 0, 5.1, 0.6, 0.8, shutters=None, light=False)


# --- houses -------------------------------------------------------------------

@model(11000)
def cottage(m):
    m.foot, m.note = (-3.6, -2.9, 3.6, 2.9), "small, thatched, blue shutters"
    b = Body(m, 3.6, 2.9)
    b.foundation(0.42, 0x9C9282)
    b.walls(0.4, 2.55, "plaster", WHITE, 0.08)
    b.framing(0.42, 2.5, {"front": (-0.95, 0.95), "back": (0,), "left": (), "right": ()}, color=OLD_TIMBER)
    m.at = move(0, 0, 0.12) @ Matrix.Diagonal((0.72, 0.72, 0.86, 1))
    buildings.thatched_roof(m)
    m.at = b.side("front")
    door(m, 0, 1.05, 2.15, surround="wood", color=0x4C7391)
    for x in (-2.2, 2.2):
        win(m, x, 1.05, 0.9, 0.95, shutters=SHUTTER_BLUE, flowers=RED_WHITE if x > 0 else BLUE_YELLOW, frame=OLD_TIMBER)
    m.at = b.side("back")
    for x in (-1.8, 1.8):
        win(m, x, 1.05, 0.85, 0.9, shutters=None, frame=OLD_TIMBER, light=False)
    m.at = b.side("left")
    win(m, 0, 1.05, 0.85, 0.9, shutters=SHUTTER_BLUE, frame=OLD_TIMBER)
    m.at = NONE
    m.box("stone", STONE, (0.75, 1.5, 2.3 - FOUND), move(3.6 - 0.2, 0, FOUND), bevel=0.04, cells=2, grain="x")
    stack(m, 3.42, 0, 2.2, 5.9, (0.75, 0.95), 1)


@model(16000)
def house_tall(m):
    m.foot, m.note = (-3.5, -3.75, 3.5, 3.75), "narrow, two storeys and a gable to the street; the upper storey juts out 0.35 m"
    b, up = Body(m, 3.5, 3.75), Body(m, 3.6, 4.1)
    b.foundation(0.5, 0x8D8577)
    b.walls(0.45, 2.8, "stone", 0xADA18E)
    b.corner_stones(0.5, 2.6)
    up.walls(2.8, 5.35, "plaster", ROSE)
    up.framing(2.85, 5.35, {"front": (-1.2, 1.2), "back": (-1.2, 1.2), "left": (-1.4, 1.4), "right": (-1.4, 1.4)})
    for side in ("front", "back"):
        m.at = up.side(side)
        for i in range(6):
            m.box("wood", TIMBER, (0.19, 0.6, 0.20), move(-3.1 + i * 1.24, 0.32, 2.63), bevel=0.025)
    roof = up.roof(5.35, 1.18, "y", 0.45, 0.4, 0x96533F)
    up.gables(roof, color=ROSE, window=True)
    m.at = b.side("front")
    door(m, -1.6, 1.15, 2.4, lamp=1, color=0x8A3F30)
    win(m, 1.75, 1.05, 1.5, 1.2, shutters=None, flowers=BLUE_YELLOW)
    m.at = up.side("front")
    for x in (-2.25, 0, 2.25):
        win(m, x, 3.75, 0.95, 1.1, shutters=None, light=x == 0, flowers=RED_WHITE if x == 0 else None)
    m.at = b.side("back")
    win(m, 0, 1.2, 1.0, 1.1, shutters=0x8A3F30, light=False)
    for side in ("left", "right"):
        m.at = b.side(side)
        win(m, 0.8, 1.2, 0.95, 1.1, shutters=0x8A3F30, light=False)
        m.at = up.side(side)
        for x in (-2.4, 0, 2.4):
            win(m, x, 3.75, 0.85, 1.05, shutters=None, light=False)
    m.at = NONE
    stack(m, 1.9, 1.7, 5.6, 9.9, (0.95, 0.95), 2)


@model(18000)
def house_stair(m):
    m.foot, m.note = (-4.5, -4.6, 4.5, 3.25), "the walls are z -3.25..3.25; the stair to the upper door runs along the front. Store below, home above"
    b = Body(m, 4.5, 3.25)
    b.foundation(0.4, 0x8D8577)
    b.walls(0.35, 2.55, "stone", 0xA99E8D)
    b.corner_stones(0.4, 2.45)
    b.walls(2.55, 5.05, "plaster", OCHRE)
    b.framing(2.6, 5.05, {"front": (-2.4, 0.4, 2.4), "back": (-1.5, 1.5), "left": (0,), "right": (0,)})
    roof = b.roof(5.05, 0.92, "x", 0.6, 0.45, 0x9B5A45)
    b.gables(roof, color=OCHRE, window=True, light=False)
    m.at = NONE
    dormer(m, roof, -2.2, -2.35, 1.25, 1.2, OCHRE, back=2.0, light=False)
    # Stair: 15 steps up to the landing at 2.62 m.
    rise, run = 2.62 / 15, 0.29
    steps(m, -3.45, -3.25 - 0.62, 0.0, 15, 1.2, rise, run)
    m.at = NONE
    m.box("stone", 0xA99E8D, (3.35, 1.2, 2.5 - FOUND), move(-3.45 + 15 * run + 1.68, -3.87, FOUND), bevel=0.03, cells=2, grain="x")
    m.box("block", LIGHT_STONE, (3.45, 1.32, 0.13), move(-3.45 + 15 * run + 1.70, -3.87, 2.49), bevel=0.03)
    for k in range(4):
        x = -3.35 + k * 1.42
        z = min(max(0.0, (x + 3.45) / run * rise), 2.62)
        m.box("wood", TIMBER, (0.11, 0.11, 1.0), move(x, -4.40, z - 0.05), bevel=0.012)
    m.beam((-3.4, -4.40, 0.98), (0.95, -4.40, 3.55), 0.09, 0.09, TIMBER)
    for x in (2.6, 4.22):
        m.box("wood", TIMBER, (0.13, 0.13, 2.35), move(x, -4.38, 2.6), bevel=0.02)
        m.beam((x, -4.38, 4.3), (x, -3.2, 4.8), 0.1, 0.1, TIMBER)
    m.beam((0.95, -4.40, 3.55), (4.25, -4.40, 3.55), 0.09, 0.09, TIMBER)
    m.beam((4.22, -4.40, 3.55), (4.22, -3.3, 3.55), 0.09, 0.09, TIMBER)
    for i in range(7):  # A small roof over the upper door.
        m.prism([(-0.13, 0), (0.13, 0), (0.13, 0.05), (-0.13, 0.05)], 1.45, "wood", 0x7E5B40, move(2.55 + i * 0.29, -4.62, 4.86) @ turn(x=14), vary=0.12)
    m.at = b.side("front")
    keep = m.at
    m.at = keep @ move(0, 0, 2.62)
    door(m, 3.35, 1.05, 2.05, surround="wood", color=0x4F7F62)
    m.at = keep
    win(m, -0.95, 3.5, 1.0, 1.05, flowers=RED_WHITE)
    win(m, -3.35, 3.5, 0.95, 1.05)
    m.at = b.side("left")
    gate(m, 0.2, 2.0, 2.1, 0x7C5A40)
    win(m, 1.6, 3.5, 0.9, 1.05, light=False)
    win(m, -1.6, 3.5, 0.9, 1.05, light=False)
    m.at = b.side("right")
    for x in (-1.6, 1.6):
        win(m, x, 3.5, 0.9, 1.05)
    win(m, 0, 1.1, 0.8, 0.8, shutters=None, light=False)
    m.at = b.side("back")
    for x in (-3, 0, 3):
        win(m, x, 3.5, 0.9, 1.05, light=False)
        win(m, x, 1.1, 0.7, 0.7, shutters=None, light=False)
    m.at = NONE
    stack(m, 2.9, 1.2, 5.6, 9.0, (0.95, 0.95), 2)


def _terrace(m, wall, shutter, leaf, tiles, first, flowers, bay):
    m.foot, m.note = (-3.0, -4.0, 3.0, 4.0), "one of a row: 6 m along x, side by side without a gap; free sides are plain plaster"
    b = Body(m, 3.0, 4.0)
    b.foundation(0.5, 0x8D8577)
    b.walls(0.45, 5.3, "plaster", wall, 0.03)
    if first:
        b.walls(0.45, 2.75, "stone", 0xADA18E, 0.0)
    m.at = NONE
    for side in ("front", "back"):
        m.at = b.side(side) @ move(0, -0.07 if side == "front" else -0.07)
        for z, w in ((2.8, 0.26), (5.2, 0.22)):
            timber(m, (-2.98, z), (2.98, z), w, 0.02)
        for x in (-2.87, -1.0, 1.0, 2.87) if side == "front" else (-2.87, 0, 2.87):
            timber(m, (x, 2.9), (x, 5.1), 0.2)
            if not first:
                timber(m, (x, 0.5), (x, 2.7), 0.2) if abs(x) > 2 else None
        for s in (-1, 1):
            timber(m, (s * 1.95, 2.92), (s * 2.78, 4.2), 0.14)
    roof = b.roof(5.3, 0.86, "x", 0.5, -0.03, tiles, sag=0.0)
    b.gables(roof, color=wall, frame=None, inset=0.03)
    m.at = NONE
    dormer(m, roof, 0.3, -2.9, 1.35, 1.25, wall, tiles, back=2.2, light=False)
    m.at = b.side("front") @ move(0, -0.07)
    door(m, -1.55 if bay else 1.55, 1.1, 2.4, lamp=0, color=leaf, surround="stone" if first else "wood")
    if bay:  # A shop window.
        m.box("wood", TIMBER, (2.5, 0.55, 0.14), move(1.2, -0.12, 0.88), bevel=0.025)
        for x in (0.0, 0.6, 1.2, 1.8, 2.4):
            m.box("wood", TIMBER, (0.10, 0.10, 1.35), move(x, -0.30, 1.0), bevel=0.012)
        m.box("paint", 0x86A9B4, (2.35, 0.04, 1.3), move(1.2, -0.25, 1.02), bevel=0, corner=False)
        m.box("wood", TIMBER, (2.6, 0.62, 0.12), move(1.2, -0.12, 2.32), bevel=0.02)
        for s in (0.0, 2.4):
            m.box("wood", leaf, (0.05, 0.36, 1.3), move(s, -0.10, 1.02), bevel=0)
        mark(m, "window", 1.2, -0.45, 1.65)
        bracket(m, -0.45, 2.62, 1.0)
    else:
        win(m, -1.1, 1.1, 1.5, 1.15, shutters=shutter, flowers=flowers)
    for x in (-1.95, 0, 1.95):
        win(m, x, 3.55, 0.85, 1.05, shutters=None, light=x == 0, flowers=flowers if x == 0 else None, out=0.0)
    m.at = b.side("back") @ move(0, -0.07)
    door(m, 1.5, 1.0, 2.3, surround="wood")
    win(m, -1.3, 1.2, 0.9, 1.05, shutters=shutter, light=False)
    for x in (-1.4, 1.4):
        win(m, x, 3.55, 0.85, 1.05, shutters=None, light=False)
    m.at = NONE
    stack(m, -2.45 if bay else 2.45, 1.0, 6.4, 9.6, (0.85, 1.1), 1 if bay else 2)


@model(14000)
def house_terrace_a(m):
    _terrace(m, PALE_BLUE, SHUTTER_BLUE, 0x3F6076, 0x9B5A45, False, RED_WHITE, False)


@model(14000)
def house_terrace_b(m):
    _terrace(m, 0xC8A585, SHUTTER_GREEN, 0x7E4233, 0x6E5F5A, True, BLUE_YELLOW, True)


@model(20000)
def house_corner(m):
    m.foot, m.note = (-5.5, -5.5, 5.5, 3.0), "an L: main part z -3..3, the wing at the left reaches to z 5.5; the yard at the right is free"
    b, wing = Body(m, 5.5, 3.0), Body(m, 2.4, 2.8, -3.1, -2.7)
    for body in (b, wing):
        body.foundation(0.55, 0x8D8577)
        body.walls(0.5, 2.95 if body is b else 2.75, "plaster", CREAM)
    b.framing(0.55, 2.95, {"front": (0.0, 2.2), "back": (-2.7, 0, 2.7), "left": (0.9,), "right": (0,)})
    wing.framing(0.55, 2.75, {"front": (), "left": (0,), "right": ()}, sides=("front", "left", "right"))
    roof = b.roof(2.95, 0.98, "x", 0.5, 0.45, SLATE)
    b.gables(roof, window=True)
    low = wing.roof(2.75, 1.02, "y", 0.45, 0.4, SLATE)
    wing.gables(low, which=(0,), window=True)
    m.at = NONE
    dormer(m, roof, 2.6, -2.1, 1.3, 1.24, CREAM, SLATE)
    m.at = b.side("front")
    door(m, 1.1, 1.1, 2.35, lamp=0, surround="wood", color=0xA0563A)
    win(m, 3.7, 1.2, 1.1, 1.1, shutters=0xA0563A, flowers=RED_WHITE)
    m.at = wing.side("front")
    win(m, 0, 1.15, 1.35, 1.1, shutters=0xA0563A, flowers=BLUE_YELLOW)
    m.at = wing.side("left")
    win(m, 1.25, 1.2, 0.9, 1.05, shutters=None, light=False)
    m.at = b.side("left")
    win(m, -1.2, 1.2, 0.9, 1.05, shutters=0xA0563A, light=False)
    m.at = b.side("right")
    win(m, -1.4, 1.2, 0.9, 1.05, shutters=0xA0563A)
    win(m, 1.4, 1.2, 0.9, 1.05, shutters=0xA0563A, light=False)
    m.at = b.side("back")
    for x in (-4, -1.35, 1.35, 4):
        win(m, x, 1.2, 0.9, 1.05, shutters=None, light=False)
    m.at = NONE
    stack(m, 0.4, 0.8, 4.4, 7.6, (1.1, 0.95), 2)
    # A porch over the door, in the corner of the L.
    for x in (0.2, 2.0):
        m.box("block", LIGHT_STONE, (0.34, 0.34, 0.2 - FOUND), move(x, -4.3, FOUND), bevel=0.03)
        m.box("wood", TIMBER, (0.16, 0.16, 2.1), move(x, -4.3, 0.2), bevel=0.02)
    m.beam((0.0, -4.3, 2.35), (2.2, -4.3, 2.35), 0.16, 0.16, TIMBER)
    for i in range(8):
        m.prism([(-0.14, 0), (0.14, 0), (0.14, 0.05), (-0.14, 0.05)], 1.75, "wood", 0x6A5644, move(0.05 + i * 0.30, -4.65, 2.42) @ turn(x=14), vary=0.12)
    m.box("block", 0xAEA492, (2.2, 1.4, 0.06 - FOUND), move(1.1, -3.75, FOUND), bevel=0.03)


@model(13000)
def bakehouse(m):
    m.foot, m.note = (-5.4, -3.0, 4.0, 3.0), "the oven stands at the left end; `fire_1` is in its mouth, which faces the front"
    b = Body(m, 4.0, 3.0)
    b.foundation(0.5, 0x8D8577)
    b.walls(0.45, 2.8, "plaster", 0xCBAA80)
    b.framing(0.5, 2.8, {"front": (-2.4, 0.0, 1.9), "back": (0,), "left": (), "right": (0,)})
    roof = b.roof(2.8, 0.95, "x", 0.55, 0.45, RED_TILES)
    b.gables(roof, color=0xCBAA80, window=True, light=False)
    m.at = b.side("front")
    door(m, -1.2, 1.15, 2.35, lamp=1, surround="stone", color=0x7E4233)
    win(m, 1.0, 1.05, 1.2, 1.15, shutters=None)
    win(m, 3.0, 1.05, 0.85, 1.15, shutters=None)
    m.box("wood", PLANK, (3.3, 0.55, 0.07), move(1.9, -0.26, 0.92), bevel=0.015)  # The counter, with loaves.
    for i in range(7):
        m.blob("paint", (0xC48A4A, 0xB37A3C, 0xD29A58)[i % 3], (0.19, 0.12, 0.09), move(0.6 + i * 0.42, -0.36, 1.05) @ turn(z=25 * i), detail=1, soft=80)
    for x in (0.5, 3.3):
        m.beam((x, 0.02, 0.45), (x, -0.45, 0.92), 0.08, 0.08, TIMBER)
    bracket(m, -2.65, 2.55, 1.0)
    m.at = b.side("back")
    for x in (-2, 2):
        win(m, x, 1.15, 0.9, 1.05, shutters=0x7E4233, light=False)
    m.at = b.side("right")
    win(m, -1.3, 1.15, 0.9, 1.05, shutters=0x7E4233, light=False)
    m.at = NONE
    # The oven: a base, a dome, a chimney.
    x = -4.45
    m.box("stone", 0x9C8F80, (1.9, 3.0, 0.95 - FOUND), move(x, 0.2, FOUND), bevel=0.05, cells=2, grain="x")
    points, faces, sides = [], [], 12
    for j in range(5):
        a = j * math.pi / 8
        points += [(x + 0.90 * math.cos(a) * math.cos(k * math.tau / sides), 0.2 + 1.4 * math.cos(a) * math.sin(k * math.tau / sides), 0.94 + 1.25 * math.sin(a)) for k in range(sides)]
    faces = [(j * sides + k, j * sides + (k + 1) % sides, (j + 1) * sides + (k + 1) % sides, (j + 1) * sides + k) for j in range(4) for k in range(sides)]
    m.mesh(points, faces, "plaster", 0xC98B68, soft=70)
    m.at = move(x, -1.25)
    m.prism([(-0.42, 0.98), (0.42, 0.98)] + curve(0.42, 1.25)[::-1], 0.1, "paint", 0x2A1A12, corner=False)
    arch_stones(m, 0.42, 1.25, 0.98, -0.08, 0.4, 0.2, 0xA9725A)
    for k in range(6):
        m.blob("glow", 0xFFFFFF, (0.08, 0.05, 0.06), move(-0.25 + 0.10 * k, -0.02, 1.02 + 0.03 * (k % 2)), detail=1, corner=False)
    mark(m, "fire", 0, -0.15, 1.2)
    m.at = NONE
    stack(m, x + 0.35, 1.0, 1.2, 5.4, (0.75, 0.75), 1, 0x9C8F80)


@model(14000)
def stable(m):
    m.foot, m.note = (-5.0, -2.75, 5.0, 2.75), "three boxes with half doors, a hay loft; `door_1` is the middle one"
    b = Body(m, 5.0, 2.75)
    b.foundation(0.55, 0x8D8577)
    b.boards(0.55, 2.75, 0x8A6748)
    b.corners(0.55, 2.75)
    roof = b.roof(2.75, 0.85, "x", 0.85, 0.5, 0x7C6550, sag=0.14)
    b.gables(roof, color=0x8A6748, boards=True)
    m.at = b.side("front") @ move(0, -0.05)
    for x in (0, -3.1, 3.1):
        m.box("paint", 0x241A12, (1.4, 0.04, 2.3), move(x, 0.05, 0.05), bevel=0, corner=False)
        for i in range(5):
            m.box("wood", 0x9A6A40, (0.265, 0.06, 1.15), move(x - 0.54 + i * 0.27, 0.0, 0.08), bevel=0.01, vary=0.12)
        m.beam((x - 0.62, -0.05, 0.25), (x + 0.62, -0.05, 1.05), 0.05, 0.12, TIMBER, up=(0, -1, 0))
        m.box("wood", TIMBER, (1.5, 0.12, 0.10), move(x, 0, 1.22), bevel=0.015)
        for i in range(5):  # The upper half is open.
            m.box("wood", 0x9A6A40, (0.265, 0.05, 0.95), move(x + 0.80, -0.03) @ turn(z=-28) @ move(0.14 + i * 0.27, 0, 1.38), bevel=0, vary=0.12)
        for s in (-1, 1):
            m.box("wood", TIMBER, (0.18, 0.22, 2.42), move(x + s * 0.80, 0.03), bevel=0.02)
        m.box("wood", TIMBER, (1.9, 0.24, 0.2), move(x, 0.03, 2.38), bevel=0.02)
        way(m, x)
    for x in (-1.55, 1.55):
        m.tube([(x, -0.02, 1.75)] + [(x + 0.10 * math.sin(a), -0.05, 1.68 - 0.10 * math.cos(a)) for a in [k * math.tau / 10 for k in range(11)]], [0.015] * 12, "iron", IRON, sides=4)
    buildings.lantern(m, 1.55, 2.1)
    mark(m, "lantern", 1.55, -0.26, 2.29)
    m.at = b.side("right")
    gate(m, 0, 1.3, 1.25, 0x9A6A40, note=False, z=2.95)
    m.at = NONE
    m.box("wood", 0x7A5230, (1.5, 0.5, 0.42), move(-1.55, -3.05, 0.02), bevel=0.02)  # Trough, just outside.
    m.box("paint", 0x3F6E80, (1.36, 0.36, 0.02), move(-1.55, -3.05, 0.43), bevel=0, corner=False)


@model(13000)
def barn(m):
    m.foot, m.note = (-4.0, -5.0, 4.0, 5.0), "small; the big doors face the front"
    b = Body(m, 4.0, 5.0)
    b.foundation(0.8, 0x978D7E)
    b.boards(0.8, 3.5, 0x94503C)
    b.corners(0.8, 3.5, 0.28, 0xCFC0A0)
    roof = b.roof(3.5, 1.02, "y", 0.5, 0.45, 0x7D6A55, sag=0.16)
    b.gables(roof, color=0x94503C, boards=True, frame=0xCFC0A0)
    m.at = b.side("front")
    gate(m, 0, 3.0, 2.95, 0x7F4333, frame=0xCFC0A0)
    gate(m, 0, 1.2, 1.3, 0x7F4333, note=False, frame=0xCFC0A0, z=4.35)
    z = roof.height(0, 5.0) - 0.5
    m.beam((0, 0.5, z), (0, -1.2, z), 0.17, 0.2, TIMBER)
    mark(m, "hoist", 0, -1.05, z - 0.1, number=False)
    buildings.lantern(m, 2.2, 2.4)
    mark(m, "lantern", 2.2, -0.26, 2.59)
    m.at = b.side("back")
    door(m, 0, 1.2, 2.3, surround="wood", color=0x7F4333)
    for side in ("left", "right"):
        m.at = b.side(side)
        for x in (-2.6, 2.6):
            win(m, x, 1.7, 0.85, 0.85, shutters=None, frame=0xCFC0A0, light=False)
        m.box("wood", 0xCFC0A0, (9.7, 0.08, 0.16), move(0, 0.02, 3.3), bevel=0.015)


# --- stone and wood for squares, slopes and the stream -------------------------

@model(9000)
def fountain(m):
    m.foot, m.note = (-2.1, -2.1, 2.1, 2.1), "for a square; water falls from `spout_1..4` into the basin (surface at 0.52 m)"
    n = 8
    def ring(r, z0, z1, wide, color, bevel=0.04):
        for k in range(n):
            place = turn(z=(k + 0.5) * 360 / n) @ move(0, -(r - wide / 2), z0)
            stone(m, color, (2 * r * math.tan(math.pi / n) - 0.012, wide, z1 - z0), place, "x", bevel, vary=0.10, grain="x")
    m.tube([(0, 0, FOUND), (0, 0, 0.14)], [2.25, 2.25], "block", 0xA69C8C, sides=n, soft=0, across=6)
    m.at = turn(z=0)
    ring(1.85, 0.14, 0.58, 0.30, 0xB5AB99)
    ring(1.95, 0.58, 0.72, 0.46, 0xC6BCA9, 0.03)
    m.at = turn(z=22.5)
    m.tube([(0, 0, 0.42), (0, 0, 0.52)], [1.62, 1.62], "paint", 0x4F93AE, sides=n, caps=(False, True), corner=False, vary=0)
    m.at = NONE
    m.tube([(0, 0, z) for z in (0.14, 0.75, 0.85, 1.0, 1.75, 1.85)], [0.42, 0.38, 0.30, 0.24, 0.20, 0.30], "block", 0xBDB3A0, sides=10, soft=35)
    m.tube([(0, 0, z) for z in (1.82, 1.95, 2.10, 2.16)], [0.30, 0.62, 0.80, 0.80], "block", 0xC6BCA9, sides=14, soft=40, caps=(True, False))
    m.tube([(0, 0, 2.16), (0, 0, 2.05)], [0.80, 0.68], "block", 0xAEA492, sides=14, soft=30, caps=(False, False))
    m.tube([(0, 0, 2.02), (0, 0, 2.10)], [0.7, 0.72], "paint", 0x5C9FB8, sides=14, caps=(False, True), corner=False, vary=0)
    m.tube([(0, 0, z) for z in (2.05, 2.5, 2.6, 2.7)], [0.16, 0.12, 0.2, 0.17], "block", 0xBDB3A0, sides=10, soft=40)
    m.blob("block", 0xC6BCA9, (0.20, 0.20, 0.24), move(0, 0, 2.88), detail=2, soft=80)
    m.tube([(0, 0, 3.08), (0, 0, 3.32)], [0.05, 0.012], "iron", BRASS, sides=8)
    for k in range(4):
        m.at = turn(z=90 * k)
        m.tube([(0, -0.20, 1.45), (0, -0.42, 1.42)], [0.05, 0.04], "iron", BRASS, sides=8)
        m.blob("block", 0xAEA492, (0.13, 0.10, 0.14), move(0, -0.22, 1.45), detail=1, soft=70)
        mark(m, "spout", 0, -0.44, 1.42)


@model(9000)
def bridge_stone(m):
    m.foot, m.note = (-6.0, -2.0, 6.0, 2.0), "12 m along x, the way on it is 3 m wide and rises 0.7 m; the arch is 6.4 m wide, its foot at -1.6; the ends are at floor height"
    way_ = lambda x: 0.7 * (0.5 + 0.5 * math.cos(math.pi * min(abs(x) / 6, 1)))
    n = 12
    xs = [-6 + 12 * k / n for k in range(n + 1)]
    r, spring, deep = 3.2, FOUND, 1.75
    arch = [(-r * math.cos(math.pi * k / 12), spring + deep * math.sin(math.pi * k / 12)) for k in range(13)]
    outline = [(-6, FOUND - 0.6), (-r, FOUND - 0.6)] + arch + [(r, FOUND - 0.6), (6, FOUND - 0.6)] + [(x, way_(x)) for x in xs[::-1]]
    cut(m, outline, 3.6, "stone", 0xADA290, move(0, -1.8), vary=0)
    top = [(x, y, way_(x) + 0.03) for x in xs for y in (-1.5, 1.5)]
    m.mesh(top, [(2 * k, 2 * k + 2, 2 * k + 3, 2 * k + 1) for k in range(n)], "cobble", 0xD8CFC2, vary=0)
    for s in (-1, 1):
        for k in range(n):
            a, b = xs[k], xs[k + 1]
            m.at = move(0, s * 1.75 - 0.2)
            m.prism([(a, way_(a) - 0.1), (b, way_(b) - 0.1), (b, way_(b) + 0.72), (a, way_(a) + 0.72)], 0.4, "stone", 0xADA290, vary=0)
            m.at = NONE
            slope = math.degrees(math.atan2(way_(b) - way_(a), b - a))
            m.box("block", LIGHT_STONE, (math.hypot(b - a, way_(b) - way_(a)) - 0.01, 0.54, 0.16), move((a + b) / 2, s * 1.75, (way_(a) + way_(b)) / 2 + 0.70) @ turn(y=-slope), bevel=0.03, vary=0.12)
        for x in (-6.0 + 0.3, 5.7):
            m.box("block", LIGHT_STONE, (0.62, 0.62, 1.15 - FOUND), move(x, s * 1.75, FOUND), bevel=0.04)
            m.box("block", 0xC6BCA9, (0.74, 0.74, 0.2), move(x, s * 1.75, 1.12), bevel=0.05, taper=(0.7, 0.7))
        # The ring of the arch.
        for k in range(12):
            quad = [Vector(arch[k]), Vector(arch[k + 1])]
            centre = Vector((0, spring - 1.4))
            out = [p + (p - centre).normalized() * 0.42 for p in quad]
            m.prism([tuple(quad[0]), tuple(quad[1]), tuple(out[1]), tuple(out[0])], 0.22, "block", 0xBDB3A0, move(0, -1.88 if s < 0 else 1.66), bevel=0.02, vary=0.12)


@model(5000)
def bridge_wood(m):
    m.foot, m.note = (-4.0, -1.0, 4.0, 1.0), "8 m along x, 1.6 m wide between the rails, level with the floor at both ends"
    for y in (-0.7, 0.7):
        m.beam((-4.0, y, -0.20), (4.0, y, -0.20), 0.24, 0.28, TIMBER, bevel=0.025)
    count = 34
    for i in range(count):
        w = 8.0 / count
        m.box("wood", PLANK, (w - 0.02, 1.95 + m.random.uniform(-0.06, 0.06), 0.06), move(-4 + w * (i + 0.5), m.random.uniform(-0.02, 0.02), -0.05), bevel=0, vary=0.14)
    for x in (-2.0, 2.0):
        for y in (-0.8, 0.8):
            m.tube([(x, y * 1.15, -2.6), (x, y, -0.3)], [0.13, 0.12], "wood", OLD_TIMBER, sides=8)
        m.beam((x, -1.05, -0.45), (x, 1.05, -0.45), 0.20, 0.22, TIMBER)
        m.beam((x, -0.95, -1.9), (x, 0.8, -0.6), 0.09, 0.12, OLD_TIMBER)
    for y in (-0.92, 0.92):
        for x in (-3.8, -1.9, 0, 1.9, 3.8):
            m.box("wood", TIMBER, (0.12, 0.12, 1.35), move(x, y, -0.32), bevel=0.015, vary=0.08)
        m.beam((-3.95, y, 0.98), (3.95, y, 0.98), 0.10, 0.10, OLD_TIMBER)
        m.beam((-3.9, y, 0.50), (3.9, y, 0.50), 0.05, 0.10, OLD_TIMBER)
    for x in (-4.0, 4.0):
        m.box("stone", 0x978D7E, (0.7, 2.3, -0.07 - FOUND), move(x * 0.93, 0, FOUND), bevel=0.04, grain="x")


WALL = 2.0  # Height of the retaining walls and of the long stairs.


def _retaining(m, length):
    m.foot, m.note = (-length / 2, -0.4, length / 2, 0.4), f"{length:g} m along x; the lower ground is at 0 before it, the upper one at 2 m behind it"
    m.box("stone", 0xA69C8C, (length, 0.62, WALL - 0.14 - FOUND), move(0, 0.05, FOUND), bevel=0, cells=2, offset=(0.0, 0.05), grain="x")
    count = round(length / 0.67)
    for i in range(count):
        w = length / count
        stone(m, LIGHT_STONE, (w - 0.012, 0.80, 0.16), move(-length / 2 + w * (i + 0.5), 0.02, WALL - 0.15), "x", 0.03, vary=0.12)


@model(1000)
def terrace_wall_2(m):
    _retaining(m, 2.0)


@model(1500)
def terrace_wall_4(m):
    _retaining(m, 4.0)


@model(1000)
def terrace_wall_end(m):
    m.foot, m.note = (-0.45, -0.45, 0.45, 0.45), "a pillar for the ends and corners of terrace_wall, 2.55 m high"
    m.box("stone", 0x9C9282, (0.84, 0.84, 2.2 - FOUND), move(0, 0, FOUND), bevel=0.05, cells=2, grain="x")
    m.box("block", LIGHT_STONE, (1.0, 1.0, 0.15), move(0, 0, 2.2), bevel=0.04)
    m.box("block", 0xC6BCA9, (0.78, 0.78, 0.20), move(0, 0, 2.35), bevel=0.05, taper=(0.4, 0.4))


def _stairs(m, count):
    """Up from the front; every step is 1/6 m high and 1/3 m deep."""
    long, high = count / 3, count / 6
    m.foot, m.note = (-1.6, -long / 2, 1.6, long / 2), f"climbs {high:g} m from the front (z {long / 2:g}) to the back; 2.5 m wide between the walls"
    m.at = move(0, -long / 2) @ turn(z=90)  # Now +X goes up.
    steps(m, 0, 0, 0.0, count, 2.5, 1 / 6, 1 / 3)
    m.at = NONE
    for s in (-1, 1):
        m.at = move(s * 1.42 + (0.17 if s > 0 else 0.17), -long / 2) @ turn(z=90)
        cut(m, [(0, FOUND), (long, FOUND), (long, high + 0.32), (0.32, 0.45), (0, 0.45)], 0.34, "stone", 0xA69C8C, vary=0)
        m.at = move(s * 1.42, -long / 2) @ turn(z=90)
        slope = math.degrees(math.atan2(high - 0.13, long - 0.32))
        pieces = max(2, round(long / 0.9))
        run = math.hypot(high - 0.13, long - 0.32) / pieces
        for i in range(pieces):
            m.box("block", LIGHT_STONE, (run - 0.01, 0.46, 0.13), move(0.32, 0, 0.43) @ turn(y=-slope) @ move(run * (i + 0.5), 0, 0), bevel=0.03, vary=0.12)
        m.box("block", 0xC6BCA9, (0.50, 0.50, 0.62 - FOUND), move(0.16, 0, FOUND), bevel=0.05)
    m.at = NONE


@model(2500)
def stairs_2(m):
    _stairs(m, 6)


@model(4000)
def stairs_4(m):
    _stairs(m, 12)


@model(18000)
def town_gate(m):
    m.foot, m.note = (-5.5, -2.5, 5.5, 2.5), "the way through is x -1.2..2.4 and 4.2 m high, along z; town walls join at the middle of both ends. Give each side of the way its own box"
    pale, dressed = 0xA99E8D, 0xBDB3A0
    tower, main = Body(m, 2.15, 2.5, -3.35), Body(m, 3.35, 2.2, 2.15)
    tower.foundation(0.6, 0x8D8577, 0.12)
    tower.walls(0.55, 8.6, "stone", pale, 0.0)
    tower.corner_stones(0.6, 8.4, dressed)
    middle = 0.6
    m.at = move(middle, main.cy - 2.2)
    # The arch: a wall from the tower to the right end with the way in it.
    arch = curve(1.8, 2.4)
    cut(m, [(-1.9, FOUND), (-1.8, FOUND)] + arch + [(1.8, FOUND), (4.9, FOUND), (4.9, 5.6), (-1.9, 5.6)], 4.4, "stone", pale, vary=0)
    arch_stones(m, 1.8, 2.4, 0.0, -0.10, 0.35, 0.38, dressed, n=10)
    m.at = move(middle, 2.2) @ turn(z=180)
    arch_stones(m, 1.8, 2.4, 0.0, -0.10, 0.35, 0.38, dressed, n=10)
    m.at = NONE
    m.box("cobble", 0xCFC5B8, (3.7, 4.9, 0.03 - FOUND), move(middle, 0, FOUND), bevel=0, cells=2)
    # Its open leaves inside the way, and the grating drawn up.
    for s in (-1, 1):
        for i in range(6):
            m.box("wood", BOARDS, (0.08, 0.28, 2.5), move(middle + s * 1.68, -0.95 + i * 0.29, 0.06), bevel=0, vary=0.12)
        for z in (0.6, 2.0):
            m.box("iron", IRON, (0.04, 1.6, 0.10), move(middle + s * 1.62, -0.22, z), bevel=0)
    for i in range(7):
        x = -1.5 + i * 0.5
        m.box("wood", OLD_TIMBER, (0.12, 0.10, 0.9), move(middle + x, -1.6, 3.15 + 0.25), bevel=0)
        m.box("iron", IRON, (0.10, 0.08, 0.22), move(middle + x, -1.6, 3.38) @ turn(x=180), taper=(0.1, 0.1), bevel=0)
    m.box("wood", OLD_TIMBER, (3.2, 0.12, 0.12), move(middle, -1.6, 3.62), bevel=0)
    # A guard room of timber over the arch.
    room = Body(m, 3.45, 2.45, 2.15)
    room.walls(5.6, 7.7, "plaster", CREAM)
    room.framing(5.62, 7.7, {"front": (-1.2, 1.2), "back": (-1.2, 1.2), "right": (0,)}, sides=("front", "back", "right"))
    for side in ("front", "back"):
        m.at = room.side(side)
        for i in range(6):
            m.box("wood", TIMBER, (0.2, 0.5, 0.22), move(-3.0 + i * 1.2, 0.2, 5.4), bevel=0.02)
        for x in (-2.2, 0, 2.2):
            win(m, x, 6.3, 0.8, 0.9, shutters=None, light=side == "front" and x == 0)
    roof = room.roof(7.7, 0.95, "x", 0.45, 0.35, SLATE)
    room.gables(roof, which=(1,))
    # The tower's top.
    tower.box("block", dressed, 8.5, 8.75, -0.22, 0.05, 1.3)
    tower.box("stone", pale, 8.75, 9.6, -0.15, 0.03)
    m.at = move(-3.35, 0)
    for side in range(4):
        m.at = move(-3.35, 0) @ turn(z=90 * side)
        half, across = (2.65, 2.30) if side % 2 == 0 else (2.30, 2.65)
        for x in (-1.75, -0.6, 0.6, 1.75):
            m.box("stone", pale, (0.62, 0.42, 0.75), move(x * across / 2.3 * 0.98, -half + 0.21, 9.55), bevel=0.03, grain="x")
            m.box("block", dressed, (0.70, 0.50, 0.10), move(x * across / 2.3 * 0.98, -half + 0.21, 10.28), bevel=0.02)
    m.at = move(-3.35, 0)
    hipped(m, 1.95, 2.3, 10.4, 13.4, rows=8, color=SLATE)
    for sx in (-1, 1):
        for sy in (-1, 1):
            m.box("wood", TIMBER, (0.2, 0.2, 0.95), move(sx * 1.6, sy * 1.95, 9.55), bevel=0.02)
    vane(m, 0, 0, 13.4)
    m.at = tower.side("front") @ move(0, -0.02)
    lancet(m, 0, 4.4, 0.26, 1.4, pointed=False)
    lancet(m, 0, 6.8, 0.26, 1.2, light=False, pointed=False)
    m.at = tower.side("back")
    door(m, 0, 1.0, 2.2)
    m.at = tower.side("left") @ move(0, -0.02)
    lancet(m, 0, 5.4, 0.26, 1.4, light=False, pointed=False)
    for frame, name in ((move(middle, -2.2), "f"), (move(middle, 2.2) @ turn(z=180), "b")):
        m.at = frame
        for s in (-1, 1):
            m.at = frame @ move(0, -0.32 if (s < 0) == (name == "f") else 0)  # The tower stands out farther.
            buildings.lantern(m, s * 2.45, 2.4)
            mark(m, "lantern", s * 2.45, -0.26, 2.59)
    m.at = NONE
    m.doors.insert(0, (middle, -2.2, 0.0, 0.0))
    mark(m, "gate", middle, 0, 0, number=False)


@model(2500)
def town_wall(m):
    m.foot, m.note = (-2.0, -0.6, 2.0, 0.6), "4 m along x, 3.6 m high, joins the gate"
    m.box("stone", 0xA99E8D, (4.0, 1.1, 2.8 - FOUND), move(0, 0, FOUND), bevel=0, cells=2, grain="x")
    m.box("block", 0xBDB3A0, (4.0, 1.3, 0.16), move(0, 0, 2.8), bevel=0)
    for x in (-1.33, 0, 1.33):
        m.box("stone", 0xA99E8D, (0.72, 0.42, 0.62), move(x, -0.40, 2.94), bevel=0.02, grain="x")
        m.box("block", 0xBDB3A0, (0.82, 0.52, 0.10), move(x, -0.40, 3.55), bevel=0.02)
