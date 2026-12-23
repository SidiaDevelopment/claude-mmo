"""Pier, boats and what lies around on the shore.

Things that stand in water have their origin at the height of still water (or,
the pier, of its deck) and reach below 0: `sinks`. What is under water or gets
wet is darker, greener and shinier: `tide`.
"""

import math

import bmesh
import numpy as np
from mathutils import Matrix, Vector

import beach
from buildings import BOARDS, DARK_IRON, IRON, OLD_TIMBER, TIMBER
from kit import MATERIALS, Model, between, move, turn
from nature import TALL, SHORT, boulder, tufts
from textures import NEUTRAL

ROPE = 0xA9946C
GREY_WOOD = 0x8E8373  # Weathered by salt and sun.
WET = {"wood": "wet_wood", "rock": "wet_rock"}
ALGAE = (0.52, 0.80, 0.34)


# --- wet parts ---------------------------------------------------------------

def tide(m, first, water, reach=0.24):
    """Cuts all triangles from number `first` on at the highest place that
    waves wet, `reach` above the water, and gives what is below the wet
    material: dark, green with algae near the water line."""
    top = water + reach
    levels = (top, water + reach * 0.45, water - 0.12, water - 0.55)
    made = {}

    def split(triangle, level):
        corners, material, uvs, colors, normals, corner = triangle
        z = [m.points[i].z - level for i in corners]
        if min(z) > -1e-4 or max(z) < 1e-4:
            return [triangle]
        rows = []
        for k in range(3):
            n = (k + 1) % 3
            rows.append((corners[k], uvs[k], colors[k], normals[k], z[k]))
            if z[k] * z[n] < 0:
                a, b = (k, n) if corners[k] < corners[n] else (n, k)  # The same result from both sides.
                t = z[a] / (z[a] - z[b])
                key = (corners[a], corners[b], level)
                if key not in made:
                    made[key] = len(m.points)
                    m.points.append(m.points[corners[a]].lerp(m.points[corners[b]], t))
                blend = lambda p, q: [u + (v - u) * t for u, v in zip(p, q)]
                rows.append((made[key], tuple(blend(uvs[a], uvs[b])), blend(colors[a], colors[b]),
                             normals[a].lerp(normals[b], t).normalized(), 0.0))
        out = []
        for side in (1, -1):
            part = [r for r in rows if r[4] * side >= 0]
            for i in range(1, len(part) - 1):
                three = (part[0], part[i], part[i + 1])
                out.append(([r[0] for r in three], material, [r[1] for r in three], [list(r[2]) for r in three],
                            [r[3] for r in three], corner))
        return out
    triangles = m.triangles[first:]
    for level in levels:
        triangles = [part for t in triangles for part in split(t, level)]
    m.triangles[first:] = []
    for corners, material, uvs, colors, normals, corner in triangles:
        middle = sum(m.points[i].z for i in corners) / 3
        if middle < top and material in WET:
            material = WET[material]
            for i, c in zip(corners, colors):
                z = m.points[i].z - water
                green = max(0.0, 1 - abs(z + 0.10) / 0.34)
                dark = 0.62 if z > 0 else 0.62 - 0.16 * min(-z / 1.5, 1)
                for k in range(3):
                    c[k] *= dark * (1 + (ALGAE[k] * 1.25 - 1) * green * 0.85)
        m.triangles.append((corners, material, uvs, colors, normals, corner))


def barnacles(m, places):
    """places: (point, outward normal). A little cone each."""
    for point, out in places:
        r = m.random.uniform(0.020, 0.036)
        point, out = Vector(point), Vector(out)
        m.tube([point - out * 0.01, point + out * r * 0.9], [r, r * 0.5], "block", 0xCFC6B2, sides=5, caps=(False, True),
               soft=0, vary=0.15, corner=False)


def rope(m, points, r=0.024, color=ROPE, sides=5, **options):
    m.tube(points, [r] * len(points), "wood", color, sides=sides, **options)


def bent(points, steps=4):
    """A soft curve through the points."""
    p = [Vector(q) for q in points]
    p = [2 * p[0] - p[1]] + p + [2 * p[-1] - p[-2]]
    out = []
    for i in range(1, len(p) - 2):
        for k in range(steps):
            t = k / steps
            out.append(0.5 * (2 * p[i] + (p[i + 1] - p[i - 1]) * t + (2 * p[i - 1] - 5 * p[i] + 4 * p[i + 1] - p[i + 2]) * t * t
                              + (3 * p[i] - p[i - 1] - 3 * p[i + 1] + p[i + 2]) * t**3))
    return out + [p[-2]]


def hanging(a, b, sag, count=9):
    a, b = Vector(a), Vector(b)
    return [a.lerp(b, i / (count - 1)) - Vector((0, 0, sag * 4 * (i / (count - 1)) * (1 - i / (count - 1)))) for i in range(count)]


def wraps(m, x, y, z, r, turns=3, thick=0.026):
    """Rope around a post. Single rings: the turns of a helix would lie on
    top of each other in the light map."""
    q = r + thick * 0.6
    for turn_ in range(turns):
        tilt = m.random.uniform(-0.010, 0.010)
        rope(m, [(x + q * math.cos(a), y + q * math.sin(a), z + (turn_ + 0.5) * thick * 1.95 + tilt * math.cos(a))
                 for a in [i * math.tau / 10 for i in range(11)]], thick, caps=(False, False))


def lantern_glass(m, x, y, z):
    """The lantern of the town's lamp post (town.lamp_post), its glass around
    (x, y, z), hanging from z + 0.48. Returns the middle of the glass."""
    at = lambda dx, dy, dz: (x + dx, y + dy, z + dz)
    m.tube([at(0, 0, 0.50), at(0, 0, 0.30)], [0.014, 0.014], "dark_iron", DARK_IRON, sides=4)
    m.box("dark_iron", DARK_IRON, (0.33, 0.33, 0.14), move(*at(0, 0, 0.18)), bevel=0, taper=(0.18, 0.18))
    m.box("dark_iron", DARK_IRON, (0.29, 0.29, 0.04), move(*at(0, 0, 0.15)), bevel=0.008)
    m.box("glow", 0xFFFFFF, (0.19, 0.19, 0.30), move(*at(0, 0, -0.15)), bevel=0, taper=(1.15, 1.15), corner=False)
    for a in (-1, 1):
        for b in (-1, 1):
            m.beam(at(a * 0.105, b * 0.105, -0.16), at(a * 0.122, b * 0.122, 0.16), 0.026, 0.026, DARK_IRON,
                   material="dark_iron", bevel=0)
    m.box("dark_iron", DARK_IRON, (0.26, 0.26, 0.045), move(*at(0, 0, -0.19)), bevel=0.008)
    m.box("dark_iron", DARK_IRON, (0.10, 0.10, 0.04), move(*at(0, 0, -0.23)), bevel=0)
    return (x, y, z)


# --- pier --------------------------------------------------------------------

LENGTH, WIDTH = 22.0, 3.0


def pier():
    """The deck is the rectangle x = -1.5..1.5, 22 m from the origin (middle of
    the land end) towards the front; its top is height 0."""
    m = Model("pier", 301)
    m.sinks = True
    water = beach.WATER
    floor = lambda x, y: float(beach.height(beach.PIER_X + x, beach.PIER_D - y))
    r = m.random
    y = 0.0
    while y > -LENGTH + 0.05:  # Boards.
        w = min(r.uniform(0.215, 0.285), LENGTH + y)
        if LENGTH + y - w < 0.12:
            w = LENGTH + y
        end = [r.uniform(-0.035, 0.03) for _ in range(2)]
        m.box("wood", GREY_WOOD, (WIDTH + end[0] + end[1], w - 0.018, 0.06),
              move((end[0] - end[1]) / 2, y - w / 2, -0.06 - r.uniform(0, 0.006)) @ turn(z=r.uniform(-0.25, 0.25)),
              bevel=0.012, vary=0.17)
        for x in (-1.18, 1.18):  # Nails.
            m.box("dark_iron", DARK_IRON, (0.035, 0.035, 0.012), move(x + r.uniform(-0.02, 0.02), y - w / 2, -0.004), bevel=0,
                  corner=False)
        y -= w
    for x in (-1.2, 0.0, 1.2):
        for i in range(4):
            a, b = -0.03 - 5.485 * i, -0.03 - 5.485 * (i + 1) + 0.01
            m.beam((x, a, -0.15), (x, b, -0.15), 0.13, 0.17, TIMBER, vary=0.10)
    first = len(m.triangles)
    bays = [-0.45 - 3.51 * i for i in range(7)]
    posts = {}
    for k, y in enumerate(bays):
        for x in (-1.32, 1.32):
            low = floor(x, y) - 0.35
            lean = (r.uniform(-0.05, 0.05), r.uniform(-0.05, 0.05))
            zs = [-0.42, water + 0.02, low] if low < water - 0.2 else [-0.42, low]
            size = r.uniform(0.125, 0.145)
            path = [(x + lean[0] * (1 - (z - low) / (-0.42 - low)), y + lean[1] * (1 - (z - low) / (-0.42 - low)), z) for z in zs]
            m.tube(path[::-1], [size] * len(path), "wood", OLD_TIMBER, sides=9, caps=(False, False), wobble=0.03, vary=0.12)
            posts[k, x] = (size, low)
        m.beam((-1.62, y, -0.325), (1.62, y, -0.325), 0.17, 0.19, TIMBER, vary=0.10)
    for k in range(3, 7):  # Cross bracing, where it is deep enough.
        y = bays[k]
        low = max(posts[k, -1.32][1] + 0.6, -2.2)
        m.beam((-1.36, y - 0.16, -0.40), (1.36, y - 0.16, low), 0.05, 0.13, OLD_TIMBER, up=(0, 1, 0), vary=0.1)
        m.beam((1.36, y + 0.16, -0.40), (-1.36, y + 0.16, low), 0.05, 0.13, OLD_TIMBER, up=(0, 1, 0), vary=0.1)
        if k < 6:
            for x in (-1.49, 1.49):
                a, b = (y, bays[k + 1]) if k % 2 else (bays[k + 1], y)
                m.beam((x, a, -0.42), (x, b, low + 0.2), 0.05, 0.13, OLD_TIMBER, up=(1, 0, 0), vary=0.1)
    # Posts beside the deck: for ropes, and two that carry lanterns.
    moorings = [(-1.67, -10.6, 0.78), (-1.67, -16.0, 0.82), (1.67, -16.6, 0.80), (1.67, -21.45, 0.78)]
    lanterns = [(1.67, -9.9, -1), (-1.67, -21.45, 1)]
    for x, y, top in moorings + [(x, y, 2.75) for x, y, _ in lanterns]:
        tall = top > 2
        size = 0.115 if tall else 0.15
        low = floor(x, y) - 0.35
        m.tube([(x, y, z) for z in (low, water + 0.02, 0.05, top - 0.05, top)], [size, size, size, size * 0.96, size * 0.72],
               "wood", OLD_TIMBER, sides=9, caps=(False, True), wobble=0.03, vary=0.1)
        m.beam((x * 0.82, y, -0.325), (x * 1.02, y, -0.325), 0.15, 0.17, TIMBER)
    # The ladder, on the right, from above the deck to below the water.
    ly, lx = -18.9, 1.60
    for dy in (-0.23, 0.23):
        m.beam((lx, ly + dy, -2.0), (lx - 0.02, ly + dy, 0.72), 0.075, 0.075, OLD_TIMBER, up=(0, 1, 0), bevel=0.014)
    for i in range(8):
        z = -1.80 + 0.30 * i
        m.beam((lx, ly - 0.27, z), (lx, ly + 0.27, z), 0.055, 0.055, BOARDS, bevel=0.012, vary=0.12)
    tide(m, first, water)
    for (k, x), (size, low) in posts.items():
        if low > water - 0.5 or r.random() < 0.25:
            continue
        around, z0 = r.uniform(0, math.tau), water + r.uniform(-0.12, 0.02)
        spots = []
        for _ in range(9):
            a = around + r.gauss(0, 0.5)
            out = Vector((math.cos(a), math.sin(a), 0))
            spots.append((Vector((x, bays[k], z0 + r.gauss(0, 0.07))) + out * size, out))
        barnacles(m, spots)
    for i, (x, y, top) in enumerate(moorings):
        wraps(m, x, y, top - 0.36, 0.147, 3 + i % 2)
        side = 1 if x > 0 else -1
        m.marks[f"moor_{i + 1}"] = (x, y, top - 0.28)
        # The end of the rope hangs down outside, onto the edge of the deck.
        rope(m, bent([(x - side * 0.02, y - 0.17, top - 0.32), (x - side * 0.03, y - 0.20, top - 0.50),
                 (x - side * 0.10, y - 0.22, 0.10), (x - side * 0.24, y - 0.25, 0.028), (x - side * 0.52, y - 0.14, 0.026),
                 (x - side * 0.62, y - 0.36, 0.026)], 3), 0.024)
    for i, (x, y, side) in enumerate(lanterns):
        m.box("wood", TIMBER, (0.80, 0.09, 0.10), move(x + side * 0.22, y, 2.52), bevel=0.02)
        m.beam((x, y, 2.10), (x + side * 0.40, y, 2.53), 0.075, 0.085, TIMBER)
        m.marks[f"lantern_{i + 1}"] = lantern_glass(m, x + side * 0.52, y, 2.04)
    return m


# --- boats -------------------------------------------------------------------

class Hull:
    """t = 0 at the stern, 1 at the bow (towards -Y); u = 0 at the keel, 1 at
    the gunwale. Height 0 is the water line."""
    length, draught = 4.4, 0.20
    strakes = 6

    def __init__(self):
        self.shift = 0.0
        ts = np.linspace(0, 1, 80)
        area = []
        for t in ts:
            us = np.linspace(0, 1, 60)
            p = np.array([self.at(t, u)[::2] for u in us])
            under = np.minimum(p[:, 1], 0)
            area.append(2 * np.trapezoid(p[:, 0] * (p[:, 1] < 0), under))
        area = np.array(area)
        self.volume = float(np.trapezoid(area, ts) * self.length)
        self.shift = -float((area * [self.at(t, 0)[1] for t in ts]).sum() / area.sum())  # Centre of buoyancy to y = 0.

    def at(self, t, u):
        beam = 0.50 + 0.27 * math.sin(math.pi / 2 * t / 0.45) if t < 0.45 else 0.77 * (1 - ((t - 0.45) / 0.55) ** 2.3) + 0.035
        front, back = max(t - 0.45, 0) / 0.55, max(0.45 - t, 0) / 0.45
        top = 0.36 + 0.24 * front**2 + 0.09 * back**2
        keel = -self.draught + 0.07 * back**3 + 0.20 * (max(t - 0.72, 0) / 0.28) ** 2
        a = u * math.pi / 2
        rake = 0.16 * u * front**4  # The stem leans forward.
        return Vector((beam * math.sin(a) ** 0.85, self.length * (0.5 - t) - rake + self.shift,
                       keel + (top - keel) * (1 - math.cos(a)) ** 0.82))

    def out(self, t, u):
        """Outward normal of the section."""
        a, b = self.at(t, max(u - 0.03, 0)), self.at(t, min(u + 0.03, 1))
        d = b - a
        return Vector((d.z, 0, -d.x)).normalized()

    def width(self, t, z):
        """Half the width inside at a height."""
        us = np.linspace(0, 1, 60)
        p = [self.at(t, u) for u in us]
        return max(float(np.interp(z, [q.z for q in p], [q.x for q in p])) - 0.035, 0.0)


def band(m, low, high, material, color, flip, **options):
    """Quads between two rows of points."""
    n = len(low)
    faces = [(i, n + i, n + i + 1, i + 1) for i in range(n - 1)]
    if flip:
        faces = [f[::-1] for f in faces]
    m.mesh(list(low) + list(high), faces, material, color, grain="y", **options)


def hull(m, stripe, inside=0x92745A, planks=0x8C6A4A, tar=0x4A3A2E, rowlocks=True):
    """Clinker planks, keel, stem, transom, ribs, gunwales, thwarts."""
    h = Hull()
    ts = [0, 0.08, 0.17, 0.27, 0.37, 0.47, 0.57, 0.66, 0.74, 0.81, 0.87, 0.92, 0.96, 1.0]
    r = m.random
    worn = lambda p: (lambda f: (f, f, f))(0.90 + 0.10 * math.sin(p.x * 9 + p.y * 5.3) * math.sin(p.y * 3.1 + p.z * 11 + 1))
    chipped = lambda p: (lambda f: (f, f, f))(0.88 + 0.12 * math.sin(p.y * 17 + 1) * math.sin(p.y * 6.7 + p.z * 23))
    us = [0, 0.20, 0.37, 0.53, 0.69, 0.84, 1.0]
    lap = 0.024
    for side in (1, -1):
        flip = side < 0
        mirror = lambda p: Vector((p.x * side, p.y, p.z))
        for k in range(h.strakes):
            a, b = us[k], us[k + 1]
            under = max(a - 0.035, 0)  # Each plank covers the upper edge of the one below.
            low = [mirror(h.at(t, under) + h.out(t, under) * (lap if k else 0.012)) for t in ts]
            high = [mirror(h.at(t, b) + h.out(t, b) * 0.004) for t in ts]
            painted = k == h.strakes - 1
            color = stripe if painted else tar if k < 3 else planks
            band(m, low, high, "paint" if painted else "wood", color, flip, soft=35, vary=0.10,
                 shade=chipped if painted else worn)
            if k:
                edge = [mirror(h.at(t, under) + h.out(t, under) * 0.002) for t in ts]
                band(m, edge, low, "wood", color if not painted else stripe, flip, soft=35, vary=0.0)
            band(m, [mirror(h.at(t, a) - h.out(t, a) * 0.012) for t in ts], [mirror(h.at(t, b) - h.out(t, b) * 0.012) for t in ts],
                 "wood", inside, not flip, soft=35, vary=0.12, shade=worn)
        # Gunwale.
        rail = [mirror(h.at(t, 1) + Vector((-0.004, 0, 0.012))) for t in ts]
        for i in range(len(rail) - 1):
            m.beam(rail[i], rail[i + 1], 0.075, 0.055, TIMBER, bevel=0, corner=True, vary=0.03)
    # Transom, a little thicker than the planks.
    section = [h.at(0, u) for u in us]
    outline = [(-p.x, p.z) for p in section[::-1]] + [(p.x, p.z) for p in section[1:]]
    m.prism(outline[::-1] if _clockwise(outline) else outline, 0.05, "wood", planks,
            move(0, section[0].y - 0.02), bevel=0.0, grain="x")
    m.box("paint", stripe, (section[-1].x * 1.72, 0.02, 0.085), move(0, section[0].y + 0.028, section[-1].z - 0.16), bevel=0.006)
    # Keel and stem in one sweep.
    line = [h.at(t, 0) for t in ts[:-1]] + [h.at(1, u) for u in (0, 0.3, 0.6, 0.85, 1.0)]
    line = [Vector((0, p.y, p.z)) for p in line]
    line.append(line[-1] + Vector((0, -0.03, 0.13)))
    for a, b in zip(line, line[1:]):
        d = (b - a).normalized()
        m.beam(a - d * 0.012, b + d * 0.012, 0.062, 0.095, TIMBER, up=(1, 0, 0) if abs(d.z) > 2 else (0, 0, 1), bevel=0, vary=0.03)
    for t in (0.14, 0.29, 0.44, 0.59, 0.73, 0.85):  # Ribs.
        half = [h.at(t, u) - h.out(t, u) * 0.035 for u in (0.0, 0.25, 0.5, 0.75, 0.97)]
        half[0].x = 0.0
        m.tube([Vector((-p.x, p.y, p.z)) for p in half[:0:-1]] + half, [0.026] * 9, "wood", OLD_TIMBER, sides=4, caps=(True, True))
    # A closed floor above the water line, so that no water shows inside.
    z = 0.075
    cuts = [0.012, 0.10, 0.2, 0.32, 0.45, 0.57, 0.68, 0.78, 0.86, 0.91]
    y = lambda t: h.at(t, 0.3).y
    left = [Vector((-h.width(t, z) - 0.03, y(t), z)) for t in cuts]
    right = [Vector((h.width(t, z) + 0.03, y(t), z)) for t in cuts]
    band(m, left, right, "wood", 0x7A5534, True)
    for x in (-0.36, -0.12, 0.12, 0.36):
        start, end = 0.09, (0.70 if abs(x) > 0.2 else 0.80)
        m.box("wood", BOARDS, (0.215, y(start) - y(end), 0.03), move(x, (y(start) + y(end)) / 2, z + 0.002), bevel=0.006, vary=0.12)
    for t, wide in ((0.09, 0.30), (0.40, 0.25), (0.68, 0.24)):  # Thwarts.
        m.box("wood", BOARDS, (h.width(t, 0.24) * 2 + 0.02, wide, 0.042), move(0, y(t), 0.235), bevel=0.012, vary=0.08)
    # Rowlocks.
    for side in (1, -1) if rowlocks else ():
        p = h.at(0.50, 1)
        m.box("wood", TIMBER, (0.07, 0.26, 0.045), move(side * (p.x - 0.005), p.y, p.z + 0.036), bevel=0.01)
        for dy in (-0.055, 0.055):
            m.tube([(side * p.x, p.y + dy * 0.7, p.z + 0.07), (side * p.x, p.y + dy * 1.2, p.z + 0.17)], [0.013, 0.013], "iron", IRON, sides=5)
    # The mooring ring on the stem, with a bolt.
    top = h.at(1, 0.9)
    ring = Vector((0, top.y - 0.085, top.z - 0.02))
    m.tube([(0, top.y + 0.02, ring.z + 0.05), (0, ring.y, ring.z + 0.05)], [0.018, 0.018], "iron", IRON, sides=5)
    circle = [ring + Vector((0.052 * math.sin(a), -0.012, 0.052 * math.cos(a))) for a in [i * math.tau / 10 for i in range(11)]]
    m.tube(circle, [0.013] * 11, "iron", IRON, sides=5, caps=(False, False))
    return h, ring


def _clockwise(outline):
    return sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(outline, outline[1:] + outline[:1])) < 0


def oar(m, a, b, color):
    """Handle at a, blade at b."""
    a, b = Vector(a), Vector(b)
    d = (b - a).normalized()
    m.tube([a, a + d * 0.16, a + d * 0.18, b - d * 0.45, b], [0.021, 0.021, 0.030, 0.026, 0.018], "wood", 0xA57748, sides=6)
    place = between(b - d * 0.52, b + d * 0.06, up=(1, 0, 0))
    m.box("wood", 0xA57748, (0.15, 0.028, 0.60), place, bevel=0.009, taper=(1.15, 0.8), grain="z")
    m.box("paint", color, (0.180, 0.032, 0.13), place @ move(0, 0, 0.42), bevel=0.006)


def float_marks(m, h, ring):
    for name, t, side in (("float_fl", 0.80, 1), ("float_fr", 0.80, -1), ("float_bl", 0.10, 1), ("float_br", 0.10, -1)):
        m.marks[name] = (side * (h.width(t, 0.0) + 0.035), h.at(t, 0.3).y, 0.0)
    m.marks["moor"] = tuple(ring)
    print(f"BOAT {m.name}: displaces {h.volume:.2f} m3 below the water line", flush=True)


def boat():
    """A clinker-built rowing boat, bow to the front."""
    m = Model("boat", 311)
    m.sinks = True
    h, ring = hull(m, 0x4C7391)
    for x, turned in ((-0.26, 0.07), (0.27, -0.05)):
        oar(m, (x + turned, 1.55 + h.shift, 0.315), (x - turned, -1.05 + h.shift, 0.315), 0x4C7391)
    coil(m, 0.0, -1.42 + h.shift, 0.12, 0.17, 3, 0.022)
    bucket(m, move(0.12, 1.05 + h.shift, 0.11))
    float_marks(m, h, ring)
    return m


def boat_sail():
    """The same hull in red with a short mast, a furled sail and a net."""
    m = Model("boat_sail", 312)
    m.sinks = True
    h, ring = hull(m, 0xA8432F, planks=0x96765A, tar=0x3F3A38)
    y = h.at(0.68, 0).y
    m.tube([(0, y, -0.02), (0, y, 0.5), (0, y + 0.02, 2.3), (0, y + 0.03, 3.05)], [0.055, 0.055, 0.045, 0.030], "wood", 0xA57748, sides=8)
    a, b = Vector((0, y - 0.10, 1.05)), Vector((0, y + 2.35, 1.28))  # The boom, sail rolled around it.
    m.beam(a, b, 0.05, 0.05, BOARDS, bevel=0.01)
    count = 9
    path = [a.lerp(b, 0.05 + 0.88 * i / (count - 1)) + Vector((0, 0, 0.09)) for i in range(count)]
    m.tube(path, [0.05, 0.10, 0.125, 0.115, 0.13, 0.11, 0.12, 0.095, 0.05], "plaster", 0xE2D3B4, sides=8, wobble=0.07, soft=70)
    for i in (1, 3, 5, 7):
        p = path[i]
        rope(m, [p + Vector((0.137 * math.cos(q), 0, 0.137 * math.sin(q) - 0.02)) for q in [j * math.tau / 8 for j in range(9)]],
             0.014, sides=4, caps=(False, False))
    bow, stern = h.at(1, 1), h.at(0.02, 1)
    rope(m, [(0, y + 0.03, 2.95), (0, bow.y + 0.05, bow.z + 0.06)], 0.012, sides=4)
    for side in (-1, 1):
        p = h.at(0.52, 1)
        rope(m, [(0, y + 0.03, 2.90), (side * p.x, p.y, p.z + 0.03)], 0.012, sides=4)
    rope(m, [b, (0.0, b.y + 0.02, 0.85), (0.22, stern.y - 0.25, 0.29)], 0.012, sides=4)
    net_heap(m, move(0.08, 0.95 + h.shift, 0.11), 0.36, 0.24)
    float_marks(m, h, ring)
    return m


def boat_upturned():
    """On the sand, keel up, leaning on one gunwale; old and pale."""
    m = Model("boat_upturned", 313)
    m.at = move(0, 0, 0.42) @ turn(y=180 + 7)
    hull(m, 0x6E8C78, inside=0x857059, planks=0xA08A6C, tar=0x7C6A54, rowlocks=False)
    low = min(p.z for p in m.points)
    m.points = [p - Vector((0, 0, low + 0.04)) for p in m.points]  # The rails lie a little in the sand.
    m.at = Matrix.Identity(4)
    oar(m, (1.18, 1.2, 0.05), (1.02, -1.3, 0.04), 0x6E8C78)
    return m


# --- small things ------------------------------------------------------------

def coil(m, x, y, z, radius, turns, thick, layers=2):
    points = []
    for layer in range(layers):
        for i in range(turns * 12 + 1):
            a = i * math.tau / 12
            inward = i / (turns * 12)
            q = radius - inward * turns * thick * 1.9 if layer % 2 == 0 else radius - (1 - inward) * turns * thick * 1.9
            points.append((x + q * math.cos(a), y + q * math.sin(a), z + thick * 0.95 + layer * thick * 1.7))
    rope(m, points, thick)


def rope_coil():
    m = Model("rope_coil", 321)
    coil(m, 0, 0, 0, 0.36, 4, 0.030, layers=3)
    rope(m, bent([(0.35, 0.02, 0.03), (0.44, -0.12, 0.03), (0.40, -0.36, 0.03), (0.55, -0.50, 0.03)]), 0.030)
    return m


def bucket(m, place):
    m.tube([(0, 0, 0), (0, 0, 0.24)], [0.10, 0.13], "wood", BOARDS, place=place, sides=9, caps=(True, False))
    ring = lambda q, z: [(q * math.cos(k * math.tau / 9), q * math.sin(k * math.tau / 9), z) for k in range(9)]
    m.mesh(ring(0.13, 0.24) + ring(0.108, 0.24) + ring(0.095, 0.05),
           [(k, (k + 1) % 9, 9 + (k + 1) % 9, 9 + k) for k in range(9)]
           + [(9 + k, 9 + (k + 1) % 9, 18 + (k + 1) % 9, 18 + k) for k in range(9)] + [tuple(range(18, 27))],
           "wood", BOARDS, place=place)
    m.tube([(0, 0, 0.15), (0, 0, 0.18)], [0.125, 0.128], "iron", IRON, place=place, sides=9, caps=(False, False))


def cork(m, x, y, z, color=0xB5603F, size=0.07):
    m.blob("paint", color, (size, size, size * 0.72), move(x, y, z) @ turn(m.random.uniform(-25, 25), m.random.uniform(-25, 25)),
           detail=1, soft=80, vary=0.12)


def net_heap(m, place, radius, height):
    """A pile of net: a dark core, two loose layers of net above it, the rope
    of its edge and cork floats."""
    r = m.random
    waves = [(r.uniform(3, 6), r.uniform(0, 6), r.uniform(0.5, 1)) for _ in range(3)]

    def lie(a, q, lift):
        wave = sum(w * math.sin(f * a + p) for f, p, w in ((round(f), p, w) for f, p, w in waves)) / 3
        return Vector((q * radius * math.cos(a) * (1 + 0.14 * wave), q * radius * math.sin(a) * (1 + 0.14 * wave),
                       max(height * (1 - q**2.2) * (1 + 0.35 * wave * q), 0.0) + lift))
    sides, rings = 16, 5
    for scale, lift, material in ((0.93, 0.0, "plaster"), (1.0, 0.018, "net"), (1.10, 0.036, "net")):
        points = [lie(0, 0, lift)] + [lie(k * math.tau / sides, (i + 1) / rings * 1.0, lift) for i in range(rings) for k in range(sides)]
        points = [Vector((p.x * scale, p.y * scale, p.z)) for p in points]
        faces = [(0, 1 + k, 1 + (k + 1) % sides) for k in range(sides)]
        faces += [(1 + i * sides + k, 1 + (i + 1) * sides + k, 1 + (i + 1) * sides + (k + 1) % sides, 1 + i * sides + (k + 1) % sides)
                  for i in range(rings - 1) for k in range(sides)]
        uvs = None if material != "net" else [(points[i].x * 1.1 + lift * 9, points[i].y * 1.1 + points[i].z * 0.8) for f in faces for i in f]
        m.mesh(points, faces, material, 0x6A5A40 if material == "plaster" else 0xFFFFFF, uvs=uvs, place=place, soft=80, vary=0.0,
               corner=material == "plaster")
    old, m.at = m.at, m.at @ place
    rope(m, [lie(k * math.tau / 20, 0.98 + 0.12 * math.sin(k * 1.9), 0.03) for k in range(21)], 0.018, caps=(False, False))
    for k in range(6):
        p = lie(k * 1.05 + 0.3, 0.95 if k % 2 else 0.55, 0.075)
        cork(m, p.x, p.y, p.z, size=0.062)
    m.at = old


def fishing_net():
    m = Model("fishing_net", 322)
    net_heap(m, Matrix.Identity(4), 0.62, 0.34)
    return m


def fish_crate():
    """A flat open box with fish."""
    m = Model("fish_crate", 323)
    w, d = 0.80, 0.52
    m.box("wood", 0x8F6239, (w - 0.04, d - 0.04, 0.05), move(), bevel=0)
    for s in (-1, 1):
        for i in range(2):
            m.box("wood", 0xA57748, (w, 0.035, 0.115), move(0, s * d / 2, 0.02 + i * 0.13), bevel=0.01, vary=0.14)
            m.box("wood", 0xA57748, (0.035, d, 0.115), move(s * w / 2, 0, 0.02 + i * 0.13), bevel=0.01, vary=0.14)
        for t in (-1, 1):
            m.box("wood", 0x8F6239, (0.05, 0.05, 0.25), move(s * (w / 2 - 0.04), t * (d / 2 - 0.04), 0.01), bevel=0)
    for i in range(15):
        place = (move(m.random.uniform(-0.17, 0.17), -0.18 + 0.36 * (i % 5) / 4, 0.09 + 0.055 * (i // 5))
                 @ turn(z=m.random.uniform(-22, 22) + 180 * (i % 2), x=m.random.uniform(-15, 15)))
        color = (0x8FA3AE, 0xA9B4B8, 0x7D93A6)[i % 3]
        belly = lambda p: (1, 1, 1)
        m.tube([(-0.19, 0, 0), (-0.13, 0, 0.004), (-0.02, 0, 0.008), (0.09, 0, 0.002), (0.135, 0, 0)],
               [0.012, 0.036, 0.047, 0.026, 0.012], "paint", color, sides=6, place=place @ Matrix.Diagonal((1, 0.6, 1, 1)), shade=belly,
               vary=0.10, soft=80)
        tail = [(0.125, 0.004, 0), (0.205, 0.004, 0.055), (0.185, 0.004, 0), (0.205, 0.004, -0.055)]
        m.mesh(tail, [(0, 1, 2), (0, 2, 3)], "paint", color, place=place)
        m.mesh([(x, -y, z) for x, y, z in tail], [(2, 1, 0), (3, 2, 0)], "paint", color, place=place)
    return m


def net_rack():
    """3.6 m long: two trestles, two bars, nets hung up to dry."""
    m = Model("net_rack", 324)
    for x in (-1.6, 1.6):
        for y in (-1, 1):
            m.beam((x + 0.03 * y, y * 0.62, -0.02), (x + 0.03 * y, -y * 0.13, 1.98), 0.085, 0.085, OLD_TIMBER, up=(1, 0, 0), vary=0.12)
        m.beam((x - 0.06, -0.44, 0.60), (x - 0.06, 0.44, 0.60), 0.05, 0.09, OLD_TIMBER)
        wraps(m, x, 0, 1.62, 0.12, 2, 0.018)
    bars = ((0.0, 1.79, 1.95), (-0.40, 0.66, 1.90))
    m.beam((-1.95, 0, 1.79), (1.95, 0, 1.76), 0.075, 0.075, GREY_WOOD, bevel=0.015)
    m.beam((-1.85, -0.44, 0.70), (1.85, -0.44, 0.70), 0.055, 0.055, GREY_WOOD, bevel=0.012)

    def drape(x0, x1, y, top, drop, seed):
        nx, nz = 14, 6
        points = []
        for j in range(nz + 1):
            for i in range(nx + 1):
                s, t = i / nx, j / nz
                gather = math.sin(s * 14 + seed) * 0.034 * (0.35 + t)
                length = drop * (1 - 0.20 * math.sin(s * math.pi * 2.5 + seed) ** 2)
                points.append(Vector((x0 + (x1 - x0) * (s + 0.02 * math.sin(t * 5 + seed)), y - 0.05 - 0.34 * t * t * (y <= 0) + 0.30 * t * (y > 0) + gather,
                                      top - length * t - 0.03 * abs(math.sin(s * 16)))))
        n = nx + 1
        front = [(j * n + i, (j + 1) * n + i, (j + 1) * n + i + 1, j * n + i + 1) for j in range(nz) for i in range(nx)]
        uv = lambda k: ((k % n) / nx * (x1 - x0) * 1.15, 1 - (k // n) / nz * drop * 1.05)
        m.mesh(points, front, "net", uvs=[uv(k) for f in front for k in f], vary=0.0, corner=False,
               normals=lambda p: Vector((0, -1, 0.45)))  # A net has no dark side.
        back = [f[::-1] for f in front]
        m.mesh([p + Vector((0, 0.004, 0)) for p in points], back, "net", uvs=[uv(k) for f in back for k in f], vary=0.0,
               corner=False, normals=lambda p: Vector((0, 1, 0.45)))
        edge = [points[nz * n + i] for i in range(n)]
        rope(m, edge, 0.016, sides=4)
        for i in range(1, nx, 3):
            cork(m, edge[i].x, edge[i].y - 0.02, edge[i].z, size=0.060)
        rope(m, [points[i] + Vector((0, 0.01, 0.02)) for i in range(n)], 0.016, sides=4)
    drape(-1.45, 0.35, 0.0, 1.79, 1.45, 0.4)
    drape(0.45, 1.48, 0.08, 1.77, 1.15, 2.1)
    for x, y in ((-0.3, 0.16), (0.02, 0.22)):  # A basket of floats underneath.
        cork(m, x, y, 0.05)
    return m


def shore_posts():
    """Three old stakes in the shallows, 1.5 m into the depth."""
    m = Model("shore_posts", 325)
    m.sinks = True
    first = len(m.triangles)
    for x, y, top, lean in ((-0.75, 0.1, 0.95, (3, -5)), (0.15, -0.25, 0.62, (-4, 3)), (0.95, 0.2, 1.10, (2, 6))):
        place = move(x, y, 0) @ turn(*lean)
        r = m.random.uniform(0.10, 0.13)
        m.tube([(0, 0, -1.6), (0, 0, 0), (0, 0, top - 0.09), (0.01, 0, top)], [r, r, r * 0.93, r * 0.55], "wood", GREY_WOOD, sides=8,
               place=place, caps=(False, True), wobble=0.05, vary=0.14)
    tide(m, first, 0.0)
    wraps(m, 0.95 + 0.07, 0.2, 0.62, 0.125, 2, 0.022)
    rope(m, hanging((0.93, 0.12, 0.66), (-0.72, 0.0, 0.70), 0.42), 0.020)
    for x, y in ((-0.75, 0.1), (0.15, -0.25)):
        barnacles(m, [((x + 0.115 * math.cos(a), y + 0.115 * math.sin(a), z), (math.cos(a), math.sin(a), 0))
                      for a, z in [(m.random.gauss(-1.6, 0.6), m.random.uniform(-0.12, 0.08)) for _ in range(9)]])
    return m


# --- rocks, wood, weed -------------------------------------------------------

def wet_boulders(name, seed, stones):
    m = Model(name, seed)
    m.sinks = True
    first = len(m.triangles)
    for radii, (x, y, z), cuts, tilt, color in stones:
        boulder(m, radii, move(x, y, z), cuts=cuts, sink=0.12, tilt=tilt, color=color)
    tide(m, first, 0.0, 0.20)
    return m


def sea_rock():
    """Origin at the water line; 1.2 m under water."""
    return wet_boulders("sea_rock", 331, [((0.95, 0.85, 1.05), (0, 0, -1.2), 22, (6, -8, 0), 0x8F8B84),
                                          ((0.62, 0.55, 0.62), (0.95, -0.45, -1.1), 16, (0, 10, 40), 0x99948A),
                                          ((0.42, 0.40, 0.50), (-0.80, -0.50, -1.0), 14, (0, 0, 80), 0x86827C)])


def sea_rock_flat():
    return wet_boulders("sea_rock_flat", 332, [((1.15, 0.85, 0.62), (0, 0, -0.80), 20, (4, 5, 10), 0x969188),
                                               ((0.55, 0.50, 0.45), (1.05, 0.45, -0.75), 14, (0, 0, 50), 0x88847D)])


def rock_ledge():
    """An outcrop, 7 x 5 m, tilted slabs up to 2 m above the water, where the
    sand gives way to rock. Origin at the water line; 1.6 m deep."""
    m = Model("rock_ledge", 336)
    m.sinks = True
    first = len(m.triangles)
    for radii, (x, y, z), cuts, tilt, color in (
            ((1.75, 1.25, 1.70), (-0.6, 0.3, -1.6), 26, (10, -12, 15), 0x938E85), ((1.45, 1.15, 1.35), (1.3, 0.7, -1.6), 24, (8, -14, 40), 0x8A857E),
            ((1.30, 0.95, 1.10), (-2.2, -0.4, -1.6), 22, (6, -10, 70), 0x9C968A), ((1.35, 1.00, 0.95), (0.5, -1.3, -1.5), 22, (-6, -9, 5), 0x857F79),
            ((0.95, 0.80, 0.90), (2.7, -0.3, -1.5), 18, (0, -12, 60), 0x989286), ((0.80, 0.70, 0.75), (-1.3, -1.7, -1.4), 16, (5, 0, 20), 0x8E8982),
            ((0.70, 0.60, 0.70), (2.0, -1.7, -1.4), 16, (0, 8, 80), 0x99948A), ((0.75, 0.65, 0.80), (-3.1, 0.9, -1.4), 16, (0, 6, 35), 0x87827B),
            ((0.85, 0.70, 0.80), (0.4, 1.9, -1.4), 16, (4, 4, 10), 0x958F84)):
        boulder(m, radii, move(x, y, z), cuts=cuts, sink=0.10, tilt=tilt, color=color)
    tide(m, first, 0.0, 0.24)
    return m


def beach_stones():
    """Rounded stones between a fist and a bucket, lying close together."""
    m = Model("beach_stones", 337)
    m.sinks = True  # The larger ones outside, where a slope would leave them in the air.
    sizes = sorted(m.random.choice((0.07, 0.10, 0.13, 0.17, 0.24)) * m.random.uniform(0.8, 1.2) for _ in range(26))
    for i, size in enumerate(sizes):
        a, q = i * 2.399963, 1.15 * math.sqrt((i + 0.4) / 26)
        m.blob("rock", (0x918C84, 0xA39A8A, 0x7E8084, 0xAEA595, 0x86796B)[i % 5], (size, size * m.random.uniform(0.65, 0.95), size * 0.62),
               move(q * math.cos(a) + m.random.uniform(-0.1, 0.1), 0.85 * q * math.sin(a) + m.random.uniform(-0.1, 0.1), size * 0.10)
               @ turn(z=m.random.uniform(0, 180)), detail=1, rough=0.09, soft=50, vary=0.12, scale=0.8)
    return m


def breakwater():
    """6 m of a mole along the way into the sea (Y), 5.6 m from one to the
    next; the crest is 0.8 m above the water, the foot 2.4 m below."""
    m = Model("breakwater", 333)
    m.sinks = True
    first = len(m.triangles)
    r = m.random
    # A dark core, so that nothing shows between the boulders.
    m.prism([(-2.2, -2.4), (2.2, -2.4), (0.55, 0.05), (-0.55, 0.05)], 5.4, "rock", 0x6B665F, move(0, -2.7, 0), corner=False)
    for level, (z, half, size, count) in enumerate(((-2.4, 2.35, 0.95, 5), (-1.35, 1.65, 0.92, 5), (-0.55, 0.85, 0.85, 5))):
        for side in (-1, 1):
            for i in range(count):
                s = size * r.uniform(0.85, 1.15)
                y = -2.45 + 4.9 * (i + 0.5 * (level % 2) * 0.6) / (count - 1) * 0.94 + r.uniform(-0.12, 0.12)
                boulder(m, (s * r.uniform(0.8, 1.0), s * r.uniform(0.7, 0.9), s * r.uniform(0.62, 0.78)),
                        move(side * (half + r.uniform(-0.12, 0.12)), y, z), cuts=12, sink=0.10, bevel=0.05,
                        tilt=(r.uniform(-15, 15), r.uniform(-15, 15), r.uniform(0, 180)),
                        color=(0x9A958C, 0x8C8780, 0xA49D90, 0x86837E)[r.randrange(4)])
    for i in range(4):
        s = r.uniform(0.72, 0.88)
        boulder(m, (s, s * 0.85, s * 0.72), move(r.uniform(-0.22, 0.22), -2.2 + 1.45 * i, -0.12), cuts=14, sink=0.15, bevel=0.05,
                tilt=(r.uniform(-10, 10), r.uniform(-10, 10), r.uniform(0, 180)), color=(0xA39C8F, 0x928D85)[i % 2])
    tide(m, first, 0.0, 0.26)
    return m


def settled(m):
    """Lies on the ground, pressed in by a centimetre."""
    low = min(p.z for p in m.points) + 0.01
    m.points = [Vector((p.x, p.y, max(p.z - low, 0.0))) for p in m.points]
    return m


def pebble(m, x, y, size, color):
    m.blob("rock", color, (size, size * m.random.uniform(0.65, 0.95), size * 0.55), move(x, y, size * 0.25) @ turn(z=m.random.uniform(0, 180)),
           detail=1, rough=0.07, soft=60, vary=0.12, scale=0.8)


def beach_pebbles():
    m = Model("beach_pebbles", 341)
    for i in range(17):
        a, q = i * 2.399963, 0.85 * math.sqrt((i + 0.4) / 17)
        pebble(m, q * math.cos(a) + m.random.uniform(-0.09, 0.09), 0.7 * q * math.sin(a) + m.random.uniform(-0.09, 0.09),
               m.random.choice((0.045, 0.055, 0.07, 0.10)), (0x9A958C, 0xB4A892, 0x7E8288, 0xC2B8A4, 0x8A7A68)[i % 5])
    return settled(m)


def scallop(m, x, y, size, color, angle, tilt=12):
    """A ribbed fan, round side up."""
    n = 10
    points = [(0, 0, 0.10 * size)]
    for ring, (q, z) in enumerate(((0.62, 0.30), (1.0, 0.02))):
        for i in range(n + 1):
            a = math.radians(-68 + 136 * i / n)
            reach = q * (1 - 0.10 * abs(i / n - 0.5) * 2) * (1.0 if i % 2 else 0.94)
            points.append((size * reach * math.sin(a), size * reach * math.cos(a), size * (z + (0.07 if i % 2 else 0.0))))
    faces = [(0, 2 + i, 1 + i) for i in range(n)] + [(1 + i, 2 + i, n + 3 + i, n + 2 + i) for i in range(n)]
    place = move(x, y, 0.004) @ turn(x=tilt * 0.3, z=angle)
    m.mesh(points, faces, "paint", color, place=place, soft=35, vary=0.08)
    m.box("paint", color, (size * 0.42, size * 0.16, size * 0.10), place @ move(0, -0.02 * size, 0), bevel=0)


def beach_shells():
    m = Model("beach_shells", 342)
    for x, y, s, color, a in ((-0.35, 0.05, 0.085, 0xE8CDB2, 20), (0.10, -0.22, 0.070, 0xD9A08A, 140), (0.42, 0.16, 0.090, 0xEADCC4, 250),
                              (-0.08, 0.32, 0.060, 0xC98E7C, 80), (0.62, -0.28, 0.065, 0xE4D3BE, 310)):
        scallop(m, x, y, s, color, a)
    for x, y, a in ((-0.62, -0.20, 30), (0.28, 0.42, 200)):  # Pointed snails.
        d = Vector((math.cos(a), math.sin(a), 0.0))
        p = Vector((x, y, 0.035))
        m.tube([p, p + d * 0.02, p + d * 0.05, p + d * 0.08, p + d * 0.13], [0.022, 0.036, 0.030, 0.021, 0.004], "paint", 0xD8BE9C,
               sides=7, wobble=0.10, soft=60)
    for i in range(6):
        pebble(m, m.random.uniform(-0.7, 0.7), m.random.uniform(-0.4, 0.4), m.random.uniform(0.03, 0.055), (0x9A958C, 0xC2B8A4)[i % 2])
    return settled(m)


def driftwood():
    """A bleached trunk with the stump of its roots, 2.6 m."""
    m = Model("driftwood", 343)
    pale = 0xA8987F
    m.tube([(-1.30, 0.05, 0.09), (-0.8, 0.0, 0.13), (-0.1, -0.06, 0.14), (0.6, 0.02, 0.15), (1.05, 0.10, 0.20), (1.22, 0.14, 0.24)],
           [0.05, 0.10, 0.125, 0.14, 0.17, 0.12], "wood", pale, sides=8, wobble=0.10, soft=60, scale=1.0)
    for a, b, r in (((1.10, 0.12, 0.22), (1.42, 0.34, 0.52), 0.060), ((1.12, 0.10, 0.22), (1.50, -0.12, 0.34), 0.055),
                    ((1.05, 0.14, 0.20), (1.30, 0.42, 0.10), 0.055), ((1.05, 0.05, 0.24), (1.20, -0.14, 0.58), 0.045),
                    ((-0.25, -0.05, 0.18), (-0.55, 0.30, 0.55), 0.045), ((-0.70, 0.0, 0.14), (-1.05, -0.34, 0.24), 0.038)):
        a, b = Vector(a), Vector(b)
        middle = (a + b) / 2 + Vector((0.03, -0.02, 0.05))
        m.tube([a, middle, b], [r * 1.15, r * 0.85, r * 0.35], "wood", pale, sides=6, wobble=0.08, soft=60, vary=0.1)
    m.tube([(-0.9, 0.62, 0.04), (-0.2, 0.55, 0.05), (0.45, 0.66, 0.04)], [0.025, 0.045, 0.02], "wood", 0x9A8A72, sides=6, wobble=0.1)
    return settled(m)


def weed(m, corners, region, place=Matrix.Identity(4), color=0xFFFFFF):
    m.card("seaweed", color, corners, region, place=place, normals=lambda p: Vector((0, 0, 1)))


def seaweed():
    """Wrack that stands in the water, about 0.8 m high."""
    m = Model("seaweed", 351)
    for x, y, w, h, angle in ((0, 0, 0.62, 0.85, 10), (0.03, 0.02, 0.58, 0.72, 74), (-0.03, 0.0, 0.60, 0.80, 131)):
        lean = m.random.uniform(-0.12, 0.12)
        weed(m, [(-w / 2, 0, 0), (w / 2, 0, 0), (w / 2, lean, h), (-w / 2, lean, h)], (0.01, 0.01, 0.49, 0.999), move(x, y) @ turn(z=angle))
    return m


def seaweed_washed():
    """A tangle on the sand, 1.1 x 0.7 m, humped a little."""
    m = Model("seaweed_washed", 352)
    for lift, scale, angle in ((0.012, 1.0, 0), (0.030, 0.72, 65)):
        nx, ny = 4, 3
        points, uvs = [], []
        for j in range(ny + 1):
            for i in range(nx + 1):
                s, t = i / nx, j / ny
                hump = math.sin(math.pi * s) * math.sin(math.pi * t)
                points.append(((s - 0.5) * 1.3 * scale, (t - 0.5) * 0.85 * scale, lift + hump * 0.085 + m.random.uniform(0, 0.014) * (hump > 0)))
        n = nx + 1
        faces = [(j * n + i, j * n + i + 1, (j + 1) * n + i + 1, (j + 1) * n + i) for j in range(ny) for i in range(nx)]
        uv = lambda k: (0.505 + (k // n) / ny * 0.49, 0.02 + (k % n) / nx * 0.96)
        m.mesh(points, faces, "seaweed", uvs=[uv(k) for f in faces for k in f], place=turn(z=angle), vary=0.0, corner=False,
               normals=lambda p: Vector((0, 0, 1)))
    m.floats = True  # Its cards hang a centimetre above the sand.
    return m


def grass_dune():
    """Pale, stiff grass of the dunes."""
    m = Model("grass_dune", 353)
    dry = (1.0, 0.93, 0.66)
    first = len(m.triangles)
    tufts(m, [(0, 0, 0.66, 0.74, 20, TALL), (0.04, 0.02, 0.62, 0.66, 85, TALL), (-0.03, 0.03, 0.60, 0.46, 145, SHORT)])
    for t in m.triangles[first:]:
        for c in t[3]:
            for k in range(3):
                c[k] *= dry[k]
    return m


ALL = [pier, boat, boat_sail, boat_upturned, rope_coil, fishing_net, fish_crate, net_rack, shore_posts, sea_rock, sea_rock_flat,
       rock_ledge, beach_stones, breakwater, beach_pebbles, beach_shells, driftwood, seaweed, seaweed_washed, grass_dune]
