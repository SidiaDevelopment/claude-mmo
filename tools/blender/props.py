"""What makes the town lived in: fences, carts, vessels, garden plants, market,
street and harbour things, paving.

    blender -b --factory-startup --python tools/blender/build.py -- --props [NAME,NAME]

builds the models and writes `props.json`, the list for whoever lays out the
town. Each model is one `add(name, category, draw, ...)`; `draw` puts the pieces
into the Model it is given. Axes as everywhere: Z up, front to -Y.

Fences are sections from x = 0 to x = 2 with a post at x = 0 only, so that they
chain; `NAME_post` closes a row. Everything that stands in the ground reaches
0.5 m below it, so sections may be sheared (z += x * slope) along a hill;
`NAME_up` and `NAME_down` are ready for a slope of 1 in 5.
"""

import json
import math
import os
import zlib

from mathutils.geometry import tessellate_polygon
from mathutils import Matrix, Vector

import kit
from buildings import BOARDS, BRASS, DARK_IRON, IRON, OLD_TIMBER, RED_TILES, SLATE, STONE, TIMBER, bucket, stone
from kit import Model, between, linear, move, turn
from nature import SHORT, boulder, crown, tufts
from shore import GREY_WOOD, ROPE, bent, coil, cork, hanging, lantern_glass, net_heap, oar, rope, wraps
from textures import GARDEN, NEUTRAL
from town import staves

TAU = math.tau
UP = Vector((0, 0, 1))
DEEP = 0.5  # How far posts go into the ground.
SLOPE = 0.2

LIGHT_WOOD = 0xA57748
WHITEWASH = 0xCFC4AE
LINEN = 0xE2D3B4
CLAY = 0xB5674A
CLAY_LIGHT = 0xC98A63
RED, GREEN, BLUE, OCHRE, PLUM = 0xB5402F, 0x4F7F62, 0x4C7391, 0xC2913F, 0x7A4A68
WATER = 0x4E8296
SOIL = (0.52, 0.44, 0.40)
STRAW = (1.0, 0.97, 0.88)

CATEGORIES = ("fences", "carts", "vessels", "plants", "market", "harbour", "paving")
SPECS = {}
ALL = []

# How the plants of a model move, for engine::Sway. Only cutout materials do.
FLOWER, BUSH, TREE, STILL = (0.5, 0.01), (0.25, 0.015), (0.12, 0.02), (0.0, 0.01)


def add(name, category, draw, *arguments, blocks=None, limit=800, mount="ground", sway=None, root=0.0, note="", **options):
    """blocks: None (walk through it), "all" (its whole footprint), a radius,
    or a list of rectangles (x0, y0, x1, y1).
    mount: ground, wall (back at y = 0, the wall), sill, or hung (the origin is
    where it hangs)."""
    assert name not in SPECS and category in CATEGORIES, name
    SPECS[name] = {"category": category, "blocks": blocks, "limit": limit, "mount": mount, "sway": sway, "root": root, "note": note}

    def make():
        m = Model(name, zlib.crc32(name.encode()) % 100000)
        m.sinks = mount != "ground"
        if mount in ("wall", "sill") and "corner" not in name:
            m.front_of = -0.012 if mount == "wall" else -0.004  # No leaf goes into the wall.
        draw(m, *arguments, **options)
        if not m.sinks:  # On the ground, not a hair above it.
            low = min(p.z for p in m.points)
            assert low < 0.05, f"{name} stands at {low}"
            if low > 0:
                m.points = [p - UP * low for p in m.points]
        return m
    make.__name__ = name
    ALL.append(make)


# --- helpers -----------------------------------------------------------------

class at:
    """`with at(m, place):` puts everything below into that place."""

    def __init__(self, m, place):
        self.m, self.place = m, place

    def __enter__(self):
        self.old, self.m.at = self.m.at, self.m.at @ self.place

    def __exit__(self, *_):
        self.m.at = self.old


def ring(r, z, sides, start=0.0):
    return [(r * math.cos(start + k * TAU / sides), r * math.sin(start + k * TAU / sides), z) for k in range(sides)]


def lathe(m, profile, material, color, sides=12, place=Matrix.Identity(4), wobble=0.0, repeat=None, closed=False, **options):
    """Turned on a wheel: profile = [(radius, z)...], outside upwards, then
    inside downwards. Radius 0 closes it. closed: the last joins the first."""
    size = options.pop("scale", None) or kit.MATERIALS[material][1]
    turned = m.random.random()
    profile = list(profile) + ([profile[0]] if closed else [])
    rows = len(profile) - (1 if closed else 0)
    points = []
    for r, z in profile[:rows]:
        for k in range(sides):
            q = r * (1 + m.random.uniform(-wobble, wobble))
            points.append((q * math.cos(k * TAU / sides), q * math.sin(k * TAU / sides), z))
    along = [0.0]
    for a, b in zip(profile, profile[1:]):
        along.append(along[-1] + math.hypot(b[0] - a[0], b[1] - a[1]))
    repeat = repeat or max(1, round(TAU * max(r for r, _ in profile) / size))
    faces, uvs = [], []
    for i in range(len(profile) - 1):
        for k in range(sides):
            j = (k + 1) % sides
            quad = [(i, k, k), (i, j, k + 1), (i + 1, j, k + 1), (i + 1, k, k)]
            if profile[i][0] < 1e-4:
                quad = [quad[0], quad[2], quad[3]]
            elif profile[i + 1][0] < 1e-4:
                quad = quad[:3]
            faces.append([(a % rows) * sides + b for a, b, _ in quad])
            uvs += [((c / sides * repeat + turned, along[a] / size + turned) if material != "wood" else
                     (along[a] / size + turned, c / sides * repeat + turned)) for a, _, c in quad]
    m.mesh(points, faces, material, color, uvs=uvs, place=place, **options)


def plank(m, a, b, width, thick, color=BOARDS, up=(0, 0, 1), bevel=0.008, **options):
    m.beam(a, b, width, thick, color, up=up, bevel=bevel, **{"vary": 0.12, **options})


def floor(m, x0, x1, y0, y1, z, count, color=BOARDS, along="y", thick=0.035, bevel=0.0):
    """Boards beside each other, their top at z."""
    for i in range(count):
        gap = 0.008
        if along == "y":
            w = (x1 - x0) / count
            size, place = (w - gap, y1 - y0, thick), move(x0 + w * (i + 0.5), (y0 + y1) / 2, z - thick)
        else:
            w = (y1 - y0) / count
            size, place = (x1 - x0, w - gap, thick), move((x0 + x1) / 2, y0 + w * (i + 0.5), z - thick)
        m.box("wood", color, size, place, bevel=bevel, vary=0.14)


def heap(m, place, rx, ry, h, material, color, sides=12, rings=4, square=2.0, rough=0.08, steep=2.2, **options):
    """A lumpy dome on z = 0; square > 2: towards a rectangle."""
    points = [(0, 0, h)]
    for i in range(1, rings + 1):
        q = i / rings
        for k in range(sides):
            a = (k + 0.5 * (i % 2)) * TAU / sides
            c, s = math.cos(a), math.sin(a)
            f = (abs(c) ** square + abs(s) ** square) ** (-1 / square) * (1 + m.random.uniform(-rough, rough))
            z = h * (1 - q**steep) * (1 + m.random.uniform(-rough, rough))
            points.append((rx * q * c * f, ry * q * s * f, max(z, 0)))
    faces = [(0, 1 + k, 1 + (k + 1) % sides) for k in range(sides)]
    for i in range(rings - 1):
        for k in range(sides):
            a, b = 1 + i * sides, 1 + (i + 1) * sides
            j = (k + 1) % sides
            if i % 2 == 0:  # The next ring is turned back by half a step.
                faces += [(a + k, b + j, a + j), (a + k, b + k, b + j)]
            else:
                faces += [(a + k, b + k, a + j), (a + j, b + k, b + j)]
    m.mesh(points, faces, material, color, place=place, soft=70, **{"vary": 0.0, **options})


def sheet(m, shape, nx, ny, colors, thick=0.012, place=Matrix.Identity(4), material="plaster"):
    """Cloth seen from both sides. shape(s, t) -> point, s to the right and t
    down as seen from the front; colors: one per column, repeated."""
    points = [Vector(shape(i / nx, j / ny)) for j in range(ny + 1) for i in range(nx + 1)]
    n = nx + 1
    out = []
    for j in range(ny + 1):
        for i in range(nx + 1):
            a, b = points[j * n + max(i - 1, 0)], points[j * n + min(i + 1, nx)]
            c, d = points[max(j - 1, 0) * n + i], points[min(j + 1, ny) * n + i]
            out.append((d - c).cross(b - a).normalized())
    # The far edges keep their distance, so no cloth ends in a knife.
    behind = [p - o * thick for p, o in zip(points, out)]
    size = kit.MATERIALS[material][1]
    uv = lambda q: (q[0] * (points[nx] - points[0]).length / size, 1 - q[1] * (points[ny * n] - points[0]).length / size)
    for back in (False, True):
        faces, uvs = [], []
        for j in range(ny):
            for i in range(nx):
                quad = [(i, j), (i, j + 1), (i + 1, j + 1), (i + 1, j)]
                quad = [quad[0], *quad[:0:-1]] if back else quad  # Split along the same diagonal, or the back shows through.
                faces.append([b * n + a for a, b in quad])
                uvs += [uv((a / nx, b / ny)) for a, b in quad]
        first = len(m.triangles)
        m.mesh(behind if back else points, faces, material, colors[0], uvs=uvs, place=place, soft=80, vary=0.0)
        if len(colors) > 1 and len(m.triangles) - first == 2 * nx * ny:
            tints = [[min(1.0, v / NEUTRAL) for v in linear(c)] for c in colors]
            for k, t in enumerate(m.triangles[first:]):
                for corner in t[3]:
                    corner[:] = tints[k // 2 % nx % len(colors)]


def region(kind, inset=0.0015):
    u, v, w, h = GARDEN[kind]
    return (u / 8 + inset, v / 8 + inset, (u + w) / 8 - inset, (v + h) / 8 - 0.0004)


def grow(m, kind, x, y, width, angle, z=0.0, tint=0xFFFFFF, lean=None, sink=0.0):
    """An upright card with a plant from the garden atlas."""
    _, _, w, h = GARDEN[kind]
    height = width * h / w
    lean = m.random.uniform(-0.08, 0.08) * height if lean is None else lean
    half = width / 2
    m.card("garden", tint, [(-half, 0, -sink), (half, 0, -sink), (half, lean, height - sink), (-half, lean, height - sink)], region(kind),
           place=move(x, y, z) @ turn(z=angle), normals=lambda p: UP)


def tuft(m, kind, x, y, size, z=0.0, cards=3, tint=0xFFFFFF, sink=0.0):
    """Crossed cards around one place."""
    start = m.random.uniform(0, 180)
    for i in range(cards):
        grow(m, kind, x + m.random.uniform(-0.03, 0.03), y + m.random.uniform(-0.03, 0.03), size * m.random.uniform(0.9, 1.06),
             start + i * 180 / cards + m.random.uniform(-8, 8), z, tint, sink=sink)


def spray(m, kind, place, out, size, spin=None, material="garden", both=True, tint=0xFFFFFF, normals=None):
    """A card that faces `out`, turned by `spin` degrees (None: any way)."""
    place, out = Vector(place), Vector(out).normalized()
    side = UP.cross(out) if abs(out.z) < 0.98 else Vector((1, 0, 0))
    side.normalize()
    rise = out.cross(side)
    a = math.radians(m.random.uniform(0, 360) if spin is None else spin)
    side, rise = side * math.cos(a) + rise * math.sin(a), rise * math.cos(a) - side * math.sin(a)
    h = size / 2
    if material == "garden":
        where = region(kind)
    else:  # One of the three clusters of the leaves of trees.
        q = m.random.randrange(3)
        where = (0.5 * (q % 2) + 0.004, 0.5 * (q // 2) + 0.004, 0.5 * (q % 2) + 0.496, 0.5 * (q // 2) + 0.496)
    corners = [place - side * h - rise * h, place + side * h - rise * h, place + side * h + rise * h, place - side * h + rise * h]
    limit = getattr(m, "front_of", None)
    if limit is not None:  # Moved as a whole: a bent card would show its dark back.
        away = Vector((0, max(0.0, max(c.y for c in corners) - limit), 0))
        corners = [c - away for c in corners]
    m.card(material, tint, corners, where, both=both, normals=normals or (lambda p, n=(out + UP * 0.6).normalized(): n))


def soil(m, x0, x1, y0, y1, z, hump=0.04, nx=5, ny=2, tint=SOIL):
    """The earth of a bed or box, slightly humped."""
    points = []
    for j in range(ny + 1):
        for i in range(nx + 1):
            inner = 0 < i < nx and 0 < j < ny
            points.append((x0 + (x1 - x0) * i / nx, y0 + (y1 - y0) * j / ny, z + (hump * m.random.uniform(0.6, 1.3) if inner else 0)))
    n = nx + 1
    m.mesh(points, [(j * n + i, j * n + i + 1, (j + 1) * n + i + 1, (j + 1) * n + i) for j in range(ny) for i in range(nx)],
           "dirt", tint, soft=80, vary=0.05)


def sheared(m, slope):
    m.points = [Vector((p.x, p.y, p.z + p.x * slope)) for p in m.points]
    for i, (a, b, c, d, normals, f) in enumerate(m.triangles):
        m.triangles[i] = (a, b, c, d, [Vector((n.x - slope * n.z, n.y, n.z)).normalized() for n in normals], f)


def cask(m, place, scale=1.0, sides=10, color=0x9A6A40):
    with at(m, place @ Matrix.Diagonal((scale, scale, scale, 1))):
        staves(m, [(0.0, 0.275), (0.20, 0.335), (0.48, 0.358), (0.76, 0.335), (0.95, 0.275)], color, sides=sides,
               hoops=((0.13, 0.324), (0.80, 0.330)))


def box_of_boards(m, place, w, d, h, color=LIGHT_WOOD, open_=True, boards=2):
    """A light crate, w x d x h."""
    with at(m, place):
        m.box("wood", color, (w - 0.05, d - 0.05, 0.03), move(0, 0, 0.0 if open_ else 0.02), bevel=0)
        step = h / boards
        for i in range(boards):
            for s in (-1, 1):
                m.box("wood", color, (w, 0.025, step - 0.015), move(0, s * (d / 2 - 0.0125), i * step + 0.005), bevel=0, vary=0.14)
                m.box("wood", color, (0.025, d - 0.052, step - 0.015), move(s * (w / 2 - 0.0125), 0, i * step + 0.005), bevel=0, vary=0.14)
        for s in (-1, 1):
            for t in (-1, 1):
                m.box("wood", 0x8F6239, (0.045, 0.045, h - 0.01), move(s * (w / 2 - 0.045), t * (d / 2 - 0.045), 0.004), bevel=0)
        if not open_:
            floor(m, -w / 2, w / 2, -d / 2, d / 2, h + 0.02, 3, color, along="x", thick=0.025)


def sack(m, place, r=0.21, h=0.52, color=0xC9B187, sides=8, full=None):
    """Tied, or open and `full` of (material, colour)."""
    if full:
        lathe(m, [(r * 0.86, 0), (r * 1.06, h * 0.25), (r * 0.98, h * 0.62), (r * 1.10, h * 0.76), (r * 0.99, h * 0.80), (r * 0.88, h * 0.66)],
              "plaster", color, sides, place, wobble=0.05, soft=75)
        heap(m, place @ move(0, 0, h * 0.66), r * 0.93, r * 0.93, h * 0.17, *full, sides=sides, rings=2, rough=0.04)
    else:
        m.tube([(0, 0, 0), (0, 0, h * 0.26), (0, 0, h * 0.66), (0, 0, h * 0.84), (r * 0.12, 0, h)],
               [r * 0.85, r * 1.05, r * 0.9, r * 0.33, r * 0.5], "plaster", color, sides=sides, wobble=0.06, soft=75, across=1, place=place)


def fruits(m, x, y, z, w, d, size, colors, nx, ny, layers=1):
    for layer in range(layers):
        for i in range(nx - layer):
            for j in range(ny - layer):
                m.blob("paint", colors[m.random.randrange(len(colors))], (size / 2, size / 2, size * 0.46),
                       move(x + (i - (nx - layer - 1) / 2) * w / nx + m.random.uniform(-0.01, 0.01),
                            y + (j - (ny - layer - 1) / 2) * d / ny + m.random.uniform(-0.01, 0.01), z + size * 0.4 + layer * size * 0.62)
                       @ turn(z=m.random.uniform(0, 90)), vary=0.15, soft=80, corner=False)


def fish(m, place, color=0x8FA3AE, size=1.0):
    place = place @ Matrix.Diagonal((size, size * 0.62, size, 1))
    m.tube([(-0.19, 0, 0), (-0.12, 0, 0.004), (-0.01, 0, 0.008), (0.135, 0, 0)], [0.012, 0.040, 0.046, 0.012], "paint", color, sides=5, place=place,
           vary=0.12, soft=80)
    tail = [(0.125, 0.004, 0), (0.215, 0.004, 0.058), (0.19, 0.004, 0), (0.215, 0.004, -0.058)]
    m.mesh(tail, [(2, 1, 0), (3, 2, 0)], "paint", color, place=place)
    m.mesh([(x, -y, z) for x, y, z in tail], [(0, 1, 2), (0, 2, 3)], "paint", color, place=place)


def loaf(m, place, long=0.30, wide=0.13, color=0xC48A4A):
    m.blob("paint", color, (long / 2, wide / 2, wide * 0.45), place @ move(0, 0, wide * 0.38), soft=80, vary=0.12)


def cabbage(m, x, y, z, size=0.32, color=0x9DBB84):
    """A head with loose leaves around it."""
    m.blob("paint", color, (size * 0.30, size * 0.30, size * 0.28), move(x, y, z + size * 0.24), soft=80, vary=0.08, corner=False)
    start = m.random.uniform(0, 360)
    for i in range(5):
        with at(m, move(x, y, z) @ turn(z=start + i * 72)):
            w = size * 0.40
            m.card("garden", 0xFFFFFF, [(-w, -size * 0.16, 0.0), (w, -size * 0.16, 0.0), (w, -size * 0.62, size * 0.52), (-w, -size * 0.62, size * 0.52)],
                   region("cabbage"), normals=lambda p: UP)


def wheel(m, place, r, spokes=8, sides=16, width=0.07, color=OLD_TIMBER, tyre=True, gone=()):
    """In its local X-Y plane, the hub around Z."""
    with at(m, place):
        w = width / 2
        lathe(m, [(r, -w), (r, w), (r * 0.84, w), (r * 0.84, -w)], "wood", color, sides, closed=True, soft=40, repeat=2, vary=0.0)
        if tyre:
            q = r + 0.012
            lathe(m, [(r * 0.985, -w * 0.72), (q, -w * 0.72), (q, w * 0.72), (r * 0.985, w * 0.72)], "iron", IRON, sides, soft=40)
        m.tube([(0, 0, -width * 1.15), (0, 0, width * 1.15)], [r * 0.17, r * 0.15], "wood", TIMBER, sides=8)
        for i in range(spokes):
            if i in gone:
                continue
            a = (i + 0.5) * TAU / spokes
            d = Vector((math.cos(a), math.sin(a), 0))
            m.beam(d * r * 0.13, d * r * 0.86, 0.036, 0.045, color, up=(0, 0, 1), bevel=0, vary=0.12)


# --- fences ------------------------------------------------------------------

def picket_run(m, x0, x1, worn=False, color=WHITEWASH):
    for z in (0.26, 0.70):
        m.box("wood", color, (x1 - x0, 0.045, 0.09), move((x0 + x1) / 2, 0.0, z), bevel=0, vary=0.08)
    count = round((x1 - x0) / 0.2)
    for i in range(count):
        if worn and i == 6:
            continue
        x = x0 + (i + 0.5) * (x1 - x0) / count
        h = 0.92 + (0.05 if i % 2 else 0) - (0.34 if worn and i == 2 else 0)
        tilt = m.random.uniform(-1.5, 1.5) + (9 if worn and i == 7 else 0)
        top = [(0.055, h), (0, h + 0.075), (-0.055, h)] if not (worn and i == 2) else [(0.055, h), (0.01, h - 0.07), (-0.055, h + 0.05)]
        m.prism([(-0.055, 0.07), (0.055, 0.07)] + top, 0.03, "wood", color, move(x, -0.055) @ turn(y=tilt), grain="z", vary=0.10)


def picket_post(m, x, stout=False):
    w, h = (0.17, 1.18) if stout else (0.12, 1.02)
    m.box("wood", WHITEWASH, (w, w, h + DEEP), move(x, 0, -DEEP), bevel=0.012, vary=0.05)
    if stout:
        m.box("wood", WHITEWASH, (w + 0.05, w + 0.05, 0.035), move(x, 0, h), bevel=0)
        m.blob("wood", WHITEWASH, (0.075, 0.075, 0.075), move(x, 0, h + 0.09), soft=80)
    else:
        m.box("wood", WHITEWASH, (w + 0.03, w + 0.03, 0.09), move(x, 0, h), bevel=0, taper=(0.1, 0.1))


def rail_run(m, x0, x1, worn=False):
    for i, z in enumerate((0.36, 0.72, 1.05)):
        a, b = Vector((x0 - 0.04, 0.02, z)), Vector((x1 + 0.04, 0.02, z))
        middle = [a.lerp(b, t) + Vector((0, m.random.uniform(-0.04, 0.04), m.random.uniform(-0.03, 0.03))) for t in (0.33, 0.67)]
        if worn and i == 1:  # Its end has come out and lies on the ground.
            b = Vector((x1 - 0.12, -0.32, 0.05))
            middle = [a.lerp(b, 0.5)]
        path = [a, *middle, b]
        m.tube(path, [0.055 * m.random.uniform(0.85, 1.12) for _ in path], "wood", GREY_WOOD if i % 2 else OLD_TIMBER, sides=6, wobble=0.06,
               soft=60, vary=0.12)


def rail_post(m, x, stout=False):
    r, h = (0.125, 1.42) if stout else (0.09, 1.22)
    m.tube([(x, 0, -DEEP), (x, 0, 0.4), (x + 0.01, 0, h - 0.05), (x + 0.01, 0, h)], [r, r * 0.97, r * 0.92, r * 0.6], "wood", OLD_TIMBER, sides=7,
           wobble=0.05, soft=45, vary=0.1)
    if stout:
        wraps(m, x, 0, 0.95, r * 0.94, 2, 0.02)


def wattle_run(m, x0, x1, worn=False):
    """Rods woven around stakes, one every third of a metre."""
    count = round((x1 - x0) / (1 / 3))
    count += count % 2
    step = (x1 - x0) / count
    for i in range(1, count):
        x = x0 + i * step
        h = m.random.uniform(0.98, 1.10)
        m.tube([(x, 0, -DEEP), (x + m.random.uniform(-0.015, 0.015), 0, h)], [0.03, 0.022], "wood", OLD_TIMBER, sides=5, vary=0.15)
    rows = 9
    for row in range(rows):
        z, side = 0.07 + 0.098 * row, 1 if row % 2 else -1
        last = count
        if worn and row > 5:
            last = count - 3 + row % 2
        path = [(x0 + i * step - (0.02 if i == 0 else 0) + (0.02 if i == count else 0), side * (0.046 if i % 2 else -0.046),
                 z + (m.random.uniform(-0.014, 0.014) if 0 < i < count else 0)) for i in range(last + 1)]
        m.tube(path, [0.045] * len(path), "wood", (0x8E7049, 0x7A5C3C, 0x9C8158)[row % 3], sides=4, soft=70, vary=0.14, caps=(True, True))


def wattle_post(m, x, stout=False):
    r, h = (0.085, 1.30) if stout else (0.055, 1.14)
    m.tube([(x, 0, -DEEP), (x, 0, h - 0.03), (x, 0, h)], [r, r * 0.9, r * 0.6], "wood", OLD_TIMBER, sides=6, wobble=0.05, vary=0.1)


def cope(m, x, z, thick, wide=0.44, high=0.23):
    m.box("block", 0xA79C8A, (thick - 0.012, wide * m.random.uniform(0.9, 1.06), high * m.random.uniform(0.85, 1.2)), move(x, 0, z - 0.02)
          @ turn(y=m.random.uniform(-7, 7)), bevel=0.03, wobble=0.012, vary=0.20)


def dry_body(m, x0, x1, top):
    m.box("stone", STONE, (x1 - x0, 0.56, top + DEEP), move((x0 + x1) / 2, 0, -DEEP), bevel=0, taper=(1.0, 0.74), offset=(x0 / 2, 0.31), vary=0.0,
          cells=0.8)


def dry_run(m, x0, x1, worn=False):
    """A dry-stone wall: masonry with upright stones on top."""
    parts = [(x0, x1, 0.74)] if not worn else [(x0, x0 + 0.72, 0.74), (x0 + 0.72, x0 + 1.02, 0.52), (x0 + 1.02, x1 - 0.5, 0.34), (x1 - 0.5, x1, 0.74)]
    for a, b, top in parts:
        dry_body(m, a, b, top)
        if top == 0.74:
            count = max(1, round((b - a) / 0.245))
            for i in range(count):
                cope(m, a + (i + 0.5) * (b - a) / count, top, (b - a) / count)
    if worn:
        for x, y, r in ((0.95, -0.44, 0.15), (1.28, -0.52, 0.12), (1.12, -0.70, 0.09), (1.22, 0.46, 0.13), (1.15, 0.0, 0.14)):
            boulder(m, (r, r * 0.85, r * 0.8), move(x0 + x, y, 0.34 if y == 0 else 0), cuts=9, sink=0.2, bevel=0.02, tilt=(0, 0, x * 200), color=0xA0978A)


def dry_post(m, x, stout=False):
    """The end of the wall: a pier of squared stones."""
    w = 0.66 if stout else 0.52
    rows, high = (4, 0.27) if stout else (3, 0.29)
    m.box("block", 0x8F8676, (w, w, DEEP), move(x, 0, -DEEP), bevel=0)
    for i in range(rows):
        stone(m, 0xA89D8B, (w * m.random.uniform(0.95, 1.03), w * m.random.uniform(0.95, 1.03), high), move(x, 0, i * high) @ turn(z=m.random.uniform(-3, 3)),
              "z", 0.035, vary=0.16)
    m.box("block", 0xB9AE9B, (w + 0.10, w + 0.10, 0.10), move(x, 0, rows * high), bevel=0.025, taper=(0.9, 0.9))


def greenery(m, low, high, size=0.46, density=8.5, kind=None, ends=True, dark=0.70, deep=DEEP):
    """A clipped block of leaves: a closed dark core with cards on it."""
    low, high = Vector(low), Vector(high)
    middle, half = (low + high) / 2, (high - low) / 2
    middle_low = Vector((middle.x, middle.y, low.z + (high.z - low.z) * 0.35))

    def outward(p):
        d = p - middle_low
        n = Vector((d.x / max(half.x, 0.3) if ends else 0, d.y / half.y, d.z / half.z))
        return n.normalized() + UP * 0.45

    def light(p):
        f = dark + (1 - dark) * min(max((p.z - low.z) / (high.z - low.z), 0), 1)
        return (f * 0.96, f, f * 0.95)
    inset = 0.07
    a, b = low + Vector((inset if ends else 0, inset, 0)), high - Vector((inset if ends else 0, inset, inset))
    a.z = -deep  # On a slope no light shows under it.
    cells = [max(1, round((b[i] - a[i]) / 0.55)) for i in range(3)]
    for axis in range(3):
        u, v = [(1, 2), (0, 2), (0, 1)][axis]
        for side in (-1, 1):
            if axis == 2 and side < 0:
                continue
            points, faces, uvs = [], [], []
            for j in range(cells[v]):
                for i in range(cells[u]):
                    start = len(points)
                    for s, t in ((0, 0), (1, 0), (1, 1), (0, 1)):
                        p = Vector()
                        p[axis] = b[axis] if side > 0 else a[axis]
                        p[u] = a[u] + (b[u] - a[u]) * (i + s) / cells[u]
                        p[v] = a[v] + (b[v] - a[v]) * (j + t) / cells[v]
                        points.append(p)
                        uvs.append((0.504 + 0.492 * s, 0.004 + 0.492 * t))
                    order = [start, start + 1, start + 2, start + 3]
                    if (side > 0) == (axis == 1):
                        order = order[::-1]
                        uvs[-4:] = uvs[-4:][::-1]
                    faces.append(order)
            m.mesh(points, faces, "leaves", uvs=uvs, normals=outward, shade=lambda p: tuple(c * 0.74 for c in light(p)), corner=False, vary=0.0)
            wide, tall = high[u] - low[u], high[v] - low[v]
            if axis == 0 and not ends:
                continue
            count = max(1, round(wide * tall * density))
            for i in range(count):
                s, t = (i + 0.5) / count, (i * 0.618034 + 0.31) % 1.0
                p = Vector()
                p[axis] = (high[axis] if side > 0 else low[axis]) - side * 0.045
                p[u] = low[u] + wide * (s if ends else 0.03 + 0.94 * s)
                p[v] = low[v] + tall * (0.12 + 0.86 * t if axis != 2 else t)
                n = Vector()
                n[axis] = side
                n += Vector([m.random.uniform(-0.42, 0.42) for _ in range(3)])
                bright = m.random.uniform(0.86, 1.0)
                bloom = kind and i % 3 == 0
                spray(m, kind, p, n, size * m.random.uniform(0.85, 1.12) * (0.9 if bloom else 1), material="garden" if bloom else "leaves",
                      tint=(bright, bright, bright * 0.97), normals=outward)


def hedge_run(m, x0, x1, worn=False):
    greenery(m, (x0, -0.34, -0.06), (x1, 0.34, 1.14), ends=False, kind="rose_cream" if worn else None)
    for x in (x0 + 0.5, x1 - 0.5):
        m.tube([(x, 0, -DEEP), (x, 0, 0.2)], [0.05, 0.04], "bark", sides=5, caps=(False, False), corner=False)


def hedge_post(m, x, stout=False):
    if stout:
        greenery(m, (x - 0.42, -0.42, -0.06), (x + 0.42, 0.42, 1.24))
        crown(m, [((x, 0, 1.56), 0.36)], 0.46, 8.0, low=0.85)
    else:
        greenery(m, (x - 0.24, -0.34, -0.06), (x + 0.24, 0.34, 1.16), size=0.42)


def iron_run(m, x0, x1, worn=False):
    """Wrought iron on a low wall."""
    m.box("stone", STONE, (x1 - x0, 0.30, 0.26 + DEEP), move((x0 + x1) / 2, 0, -DEEP), bevel=0, vary=0.0, offset=(x0 / 2, 0.2))
    m.box("block", 0xB4A997, (x1 - x0, 0.36, 0.08), move((x0 + x1) / 2, 0, 0.26), bevel=0, vary=0.04)
    for z in (0.46, 1.22):
        m.box("dark_iron", DARK_IRON, (x1 - x0, 0.028, 0.045), move((x0 + x1) / 2, 0, z), bevel=0)
    count = round((x1 - x0) / (2 / 11))
    for i in range(1, count):
        x = x0 + i * (x1 - x0) / count
        tall = 1.50 if i % 2 else 1.38
        lean = 0.0
        if worn and i in (4, 5):
            lean = 0.10 if i == 4 else -0.05
        if worn and i == 8:
            continue
        m.tube([(x, 0, 0.33), (x + lean, lean * 0.6, 0.9), (x, 0, tall)] if lean else [(x, 0, 0.33), (x, 0, tall)], [0.015] * (3 if lean else 2), "dark_iron", DARK_IRON,
               sides=4, caps=(False, False))
        lathe(m, [(0.012, 0), (0.034, 0.045), (0, 0.14)], "dark_iron", DARK_IRON, 4, move(x, 0, tall - 0.01), soft=0)


def iron_post(m, x, stout=False):
    if stout:
        m.box("stone", STONE, (0.50, 0.50, 1.55 + DEEP), move(x, 0, -DEEP), bevel=0.02, vary=0.0)
        m.box("block", 0xBDB29E, (0.64, 0.64, 0.12), move(x, 0, 1.55), bevel=0.03)
        m.box("block", 0xB4A997, (0.50, 0.50, 0.16), move(x, 0, 1.67), bevel=0.02, taper=(0.3, 0.3))
        m.blob("block", 0xBDB29E, (0.13, 0.13, 0.13), move(x, 0, 1.92), detail=2, soft=80)
    else:
        m.box("dark_iron", DARK_IRON, (0.06, 0.06, 1.30), move(x, 0, 0.30), bevel=0.008)
        m.box("block", 0xB4A997, (0.34, 0.37, 0.35 + DEEP), move(x, 0, -DEEP), bevel=0.02)
        m.blob("dark_iron", DARK_IRON, (0.06, 0.06, 0.075), move(x, 0, 1.65), soft=80)


def leaf_boards(m, w, h, color, count=6, z=0.10):
    """A gate of boards from x = 0 to w, with a brace and hinges."""
    for i in range(count):
        s = w / count
        m.box("wood", color, (s - 0.014, 0.03, h + 0.05 * math.sin(math.pi * (i + 0.5) / count)), move((i + 0.5) * s, 0, z), bevel=0, vary=0.12)
    for q in (z + h * 0.18, z + h * 0.76):
        m.box("wood", TIMBER, (w - 0.03, 0.035, 0.09), move(w / 2, 0.032, q), bevel=0)
        m.box("dark_iron", DARK_IRON, (w * 0.42, 0.012, 0.035), move(w * 0.20, -0.021, q + 0.03), bevel=0)
    m.beam((0.05, 0.034, z + h * 0.20), (w - 0.05, 0.034, z + h * 0.80), 0.085, 0.03, TIMBER, up=(1, 0, 0), bevel=0)
    m.tube(ring_path((w - 0.12, -0.03, z + h * 0.55), 0.045, 6, "y"), [0.009] * 7, "dark_iron", DARK_IRON, sides=4, caps=(False, False))


def ring_path(center, r, sides, axis="z"):
    out = []
    for i in range(sides + 1):
        a = i * TAU / sides
        c, s = r * math.cos(a), r * math.sin(a)
        out.append(Vector(center) + Vector({"z": (c, s, 0), "y": (c, 0, s), "x": (0, c, s)}[axis]))
    return out


OPEN = 68  # Degrees that gates stand open, away from the front.


def picket_gate(m):
    with at(m, move(0.12) @ turn(z=OPEN)):
        w = 1.72
        for z in (0.24, 0.66):
            m.box("wood", WHITEWASH, (w, 0.04, 0.085), move(w / 2, 0.0, z), bevel=0)
        m.beam((0.05, 0.0, 0.28), (w - 0.05, 0.0, 0.70), 0.08, 0.035, WHITEWASH, up=(1, 0, 0), bevel=0)
        for i in range(9):
            x, h = (i + 0.5) * w / 9, 0.80 + 0.20 * math.sin(math.pi * (i + 0.5) / 9)
            m.prism([(-0.05, 0.08), (0.05, 0.08), (0.05, h), (0, h + 0.07), (-0.05, h)], 0.028, "wood", WHITEWASH, move(x, -0.050), grain="z", vary=0.1)


def rail_gate(m):
    with at(m, move(0.13) @ turn(z=OPEN)):
        w = 1.72
        for z in (0.22, 0.50, 0.78, 1.04):
            m.box("wood", BOARDS, (w, 0.045, 0.10), move(w / 2, 0, z), bevel=0.01, vary=0.12)
        for x in (0.05, w - 0.05):
            m.box("wood", OLD_TIMBER, (0.09, 0.07, 1.06), move(x, 0, 0.14), bevel=0.01)
        m.beam((0.08, 0.05, 0.24), (w - 0.1, 0.05, 1.08), 0.09, 0.035, BOARDS, up=(1, 0, 0), bevel=0)


def wattle_gate(m):
    with at(m, move(0.1) @ turn(z=OPEN)):
        w = 1.74
        for x in (0.04, w / 2, w - 0.04):
            m.box("wood", OLD_TIMBER, (0.055, 0.055, 1.0), move(x, 0, 0.08), bevel=0)
        for row in range(7):
            side = 1 if row % 2 else -1
            m.tube([(0.0, -side * 0.045, 0.18 + row * 0.125), (w / 2, side * 0.055, 0.18 + row * 0.125), (w, -side * 0.045, 0.18 + row * 0.125)], [0.05] * 3, "wood",
                   (0x8E7049, 0x7A5C3C, 0x9C8158)[row % 3], sides=5, soft=70, vary=0.14)


def dry_gate(m):
    with at(m, move(0.34) @ turn(z=OPEN)):
        leaf_boards(m, 1.32, 1.0, BOARDS)


def hedge_gate(m):
    """Under an arch of roses."""
    with at(m, move(0.36) @ turn(z=OPEN)):
        leaf_boards(m, 1.28, 0.95, GREEN)
    for x, s in ((0.26, 1), (1.74, -1)):
        for y in (-0.28, 0.28):
            m.box("wood", OLD_TIMBER, (0.07, 0.07, 2.12 + DEEP), move(x, y, -DEEP), bevel=0)
    arch = [Vector((1 - 0.74 * math.cos(a), 0, 2.10 + 0.42 * math.sin(a))) for a in [i * math.pi / 6 for i in range(7)]]
    for y in (-0.28, 0.28):
        for a, b in zip(arch, arch[1:]):
            m.beam(a + Vector((0, y, 0)), b + Vector((0, y, 0)), 0.06, 0.06, OLD_TIMBER, up=(0, 1, 0), bevel=0)
    over = [Vector((0.26, 0, 1.35)), Vector((0.26, 0, 1.75)), *arch, Vector((1.74, 0, 1.75)), Vector((1.74, 0, 1.35))]
    for i, p in enumerate(over):
        for y in (-0.22, 0.0, 0.22):
            out = Vector((p.x - 1, y * 2, max(p.z - 2.0, 0) * 1.6 + 0.1))
            spray(m, "rose_pink", p + Vector((m.random.uniform(-0.06, 0.06), y, m.random.uniform(-0.06, 0.06))) + out.normalized() * 0.05, out, 0.62)


def iron_gate(m):
    with at(m, move(0.27) @ turn(z=OPEN)):
        w = 1.44
        for x in (0.02, w - 0.02):
            m.box("dark_iron", DARK_IRON, (0.045, 0.045, 1.45), move(x, 0, 0.08), bevel=0)
        for z in (0.12, 0.62, 1.22):
            m.box("dark_iron", DARK_IRON, (w, 0.028, 0.045), move(w / 2, 0, z), bevel=0)
        for i in range(1, 9):
            x = i * w / 9
            top = 1.34 + 0.28 * math.sin(math.pi * i / 9)
            m.tube([(x, 0, 0.14), (x, 0, top)], [0.014, 0.014], "dark_iron", DARK_IRON, sides=4, caps=(False, False))
            lathe(m, [(0.012, 0), (0.032, 0.045), (0, 0.13)], "dark_iron", DARK_IRON, 4, move(x, 0, top - 0.01), soft=0)
        for x in (w * 0.28, w * 0.72):  # Scrolls.
            m.tube(ring_path((x, 0, 0.92), 0.13, 10, "y"), [0.014] * 11, "dark_iron", DARK_IRON, sides=4, caps=(False, False))


def fence_section(m, run, post, slope=0.0, worn=False):
    m.sinks = True
    run(m, 0.0, 2.0, worn)
    post(m, 0.0)
    if slope:
        sheared(m, slope)


def fence_end(m, run, post):
    m.sinks = True
    run(m, 0.0, 1.0)
    post(m, 0.0)
    post(m, 1.0)


def fence_post(m, post, stout=False):
    m.sinks = True
    post(m, 0.0, stout)


def fence_gate(m, post, leaf):
    m.sinks = True
    post(m, 0.0, True)
    post(m, 2.0, True)
    leaf(m)


for name, run, post, leaf, half, stout, hinge, limit in (
        ("fence_picket", picket_run, picket_post, picket_gate, 0.08, 0.10, 0.12, 800),
        ("fence_rail", rail_run, rail_post, rail_gate, 0.10, 0.13, 0.13, 800),
        ("fence_wattle", wattle_run, wattle_post, wattle_gate, 0.10, 0.09, 0.10, 800),
        ("wall_dry", dry_run, dry_post, dry_gate, 0.28, 0.34, 0.34, 1000),
        ("hedge", hedge_run, hedge_post, hedge_gate, 0.36, 0.44, 0.36, 1300),
        ("railing_iron", iron_run, iron_post, iron_gate, 0.18, 0.28, 0.27, 800)):
    line = [(-half, -half, 2 + half, half)]
    chain = "x 0..2 m, post at x = 0 only"
    sway = BUSH if name == "hedge" else None
    common = {"limit": limit, "sway": sway}
    add(name, "fences", fence_section, run, post, blocks=line, note=chain, **common)
    add(name + "_b", "fences", fence_section, run, post, 0.0, True, blocks=line,
        note=chain + ("; in flower" if name == "hedge" else "; damaged"), **common)
    add(name + "_up", "fences", fence_section, run, post, SLOPE, blocks=line, note=chain + "; rises 0.4 m to x = 2", **common)
    add(name + "_down", "fences", fence_section, run, post, -SLOPE, blocks=line, note=chain + "; falls 0.4 m to x = 2", **common)
    add(name + "_end", "fences", fence_end, run, post, blocks=[(-half, -half, 1 + half, half)], note="x 0..1 m with a post at both ends", **common)
    add(name + "_post", "fences", fence_post, post, blocks=half + 0.02, note="closes a row", **common)
    add(name + "_corner", "fences", fence_post, post, True, blocks=stout, note="stouter; stands over the post where rows meet, at any angle", **common)
    reach = 2 - 2 * hinge
    tip = (hinge + reach * math.cos(math.radians(OPEN)), reach * math.sin(math.radians(OPEN)))
    add(name + "_gate", "fences", fence_gate, post, leaf, blocks=[(-stout, -stout, stout, stout), (2 - stout, -stout, 2 + stout, stout),
                                                                 (hinge - 0.05, 0.05, tip[0] + 0.05, tip[1])],
        note="x 0..2 m, brings both posts; stands open to the back", limit=1500, sway=sway)


# --- carts -------------------------------------------------------------------

def cart_box(m, w, y0, y1, z, side=0.28, color=BOARDS, front=True, flare=0.0):
    """Floor and sides of a cart; its floor at z."""
    floor(m, -w / 2, w / 2, y0, y1, z, 5, color)
    for s in (-1, 1):
        for i in range(2):
            q = z + 0.01 + i * side / 2
            m.beam((s * (w / 2 + flare * (i + 0.3)), y0, q + side / 4), (s * (w / 2 + flare * (i + 0.3)), y1, q + side / 4), side / 2 - 0.012, 0.03, color,
                   up=(1, 0, 0), bevel=0, vary=0.14)
        for y in (y0 + 0.10, (y0 + y1) / 2, y1 - 0.10):
            m.beam((s * (w / 2 + 0.03), y, z - 0.05), (s * (w / 2 + 0.03 + flare * 2), y, z + side + 0.04), 0.05, 0.04, OLD_TIMBER, up=(0, 1, 0), bevel=0)
    for y in (y0, y1) if front else (y1,):
        m.box("wood", color, (w, 0.03, side - 0.01), move(0, y, z + 0.005), bevel=0, vary=0.12)
    for x in (-w * 0.32, w * 0.32):
        m.beam((x, y0 - 0.03, z - 0.075), (x, y1 + 0.03, z - 0.075), 0.07, 0.08, OLD_TIMBER, bevel=0)


def hand_cart(m, load=None):
    """Two wheels, two shafts to the front, resting on its prop."""
    r, z = 0.42, 0.62
    cart_box(m, 0.92, -0.65, 0.65, z)
    for s in (-1, 1):
        wheel(m, move(s * 0.60, 0.08, r) @ turn(y=90), r)
        m.beam((s * 0.36, 0.0, z - 0.08), (s * 0.31, -1.55, z + 0.10), 0.055, 0.065, OLD_TIMBER)
    m.tube([(-0.62, 0.08, r), (0.62, 0.08, r)], [0.035, 0.035], "wood", TIMBER, sides=6)
    m.beam((-0.40, -1.42, z + 0.085), (0.40, -1.42, z + 0.085), 0.05, 0.05, OLD_TIMBER)
    for s in (-1, 1):
        m.beam((s * 0.33, -0.55, 0.0), (s * 0.33, -0.55, z - 0.03), 0.05, 0.05, OLD_TIMBER, bevel=0)
    m.box("wood", TIMBER, (0.14, 0.12, 0.13), move(-0.32, 0.08, r + 0.02), bevel=0)
    m.box("wood", TIMBER, (0.14, 0.12, 0.13), move(0.32, 0.08, r + 0.02), bevel=0)
    if load == "sacks":
        for x, y, lift, angle in ((-0.2, 0.30, 0, 0), (0.22, 0.32, 0, 60), (-0.18, -0.12, 0, 130), (0.22, -0.15, 0, 200)):
            sack(m, move(x, y, z) @ turn(z=angle), 0.19, 0.48, (0xC9B187, 0xBDA57C)[angle % 7 % 2])
        sack(m, move(0.02, -0.38, z + 0.12) @ turn(z=20) @ turn(y=84) @ move(0, 0, -0.24), 0.16, 0.46, 0xD2BD94)
    elif load == "barrels":
        for x, y in ((-0.22, 0.32), (0.23, 0.28), (0.0, -0.18)):
            cask(m, move(x, y, z), 0.62, 8)


def hay(m, place, rx, ry, h, **options):
    heap(m, place, rx, ry, h, "thatch", STRAW, **{"sides": 14, "rings": 4, "square": 3.2, "rough": 0.07, "steep": 3.0, **options})


def straws(m, count, x0, x1, y0, y1, z=0.0, long=0.34):
    """Loose bundles of straw that stick out or lie around."""
    for _ in range(count):
        a, x, y = m.random.uniform(0, TAU), m.random.uniform(x0, x1), m.random.uniform(y0, y1)
        d = Vector((math.cos(a), math.sin(a), 0)) * long / 2
        p = Vector((x, y, z + 0.018))
        m.tube([p - d, p + UP * 0.012, p + d], [0.006, 0.015, 0.005], "thatch", STRAW, sides=4, corner=False, scale=0.6)


def hay_wagon(m, full=True):
    """A ladder wagon with four wheels and a drawbar; the front to -Y."""
    z, y0, y1 = 0.86, -1.55, 1.55
    floor(m, -0.62, 0.62, y0, y1, z, 5)
    for x in (-0.40, 0.40):
        m.beam((x, y0 - 0.05, z - 0.09), (x, y1 + 0.05, z - 0.09), 0.09, 0.10, OLD_TIMBER)
    for y, r in ((-1.0, 0.46), (0.98, 0.56)):
        for s in (-1, 1):
            wheel(m, move(s * 0.86, y, r) @ turn(y=90), r, sides=14, width=0.08)
        m.box("wood", TIMBER, (1.62, 0.12, 0.12), move(0, y, r - 0.06), bevel=0.01)
        m.box("wood", TIMBER, (0.95, 0.14, z - 0.14 - r - 0.04), move(0, y, r + 0.05), bevel=0)
    for s in (-1, 1):  # Side ladders, leaning out.
        for lift, out in ((0.12, 0.64), (0.72, 0.98)):
            m.beam((s * out, y0 - 0.15, z + lift), (s * out, y1 + 0.15, z + lift), 0.06, 0.06, OLD_TIMBER, bevel=0)
        for i in range(7):
            y = y0 + 0.08 + i * (y1 - y0 - 0.16) / 6
            m.beam((s * 0.60, y, z - 0.04), (s * 1.01, y, z + 0.78), 0.045, 0.04, BOARDS, up=(0, 1, 0), bevel=0, vary=0.12)
    for y, s in ((y0, -1), (y1, 1)):
        for x in (-0.45, 0.0, 0.45):
            m.beam((x, y, z), (x * 1.2, y + s * 0.10, z + 0.62), 0.05, 0.04, BOARDS, up=(0, 1, 0), bevel=0, vary=0.12)
        m.beam((-0.62, y + s * 0.09, z + 0.55), (0.62, y + s * 0.09, z + 0.55), 0.05, 0.05, OLD_TIMBER, bevel=0)
    m.beam((0, -1.05, 0.52), (0, -3.05, 0.06), 0.09, 0.09, OLD_TIMBER)
    m.beam((-0.42, -2.35, 0.27), (0.42, -2.35, 0.27), 0.06, 0.07, TIMBER, bevel=0)
    if full:
        hay(m, move(0, 0, z + 0.02), 0.90, 1.56, 1.22, sides=18, rings=5, square=3.6, steep=3.4)
        for y in (-0.75, 0.75):  # Ropes over the load.
            rope(m, [(0.95 * math.copysign(abs(math.sin(a)) ** 0.8, a), y + 0.03 * math.sin(a * 3), z + 0.42 + 0.72 * abs(math.cos(a)) ** 0.8) for a in [(-1 + i / 4) * math.pi / 2 for i in range(9)]],
                 0.022, sides=4)
    else:
        hay(m, move(0.1, 0.55, z), 0.42, 0.62, 0.20, sides=10, rings=2, square=2.0)


def crate_of(m, place, w, d, colors, size, nx, ny, layers=1):
    box_of_boards(m, place, w, d, 0.15, boards=1)
    with at(m, place):
        fruits(m, 0, 0, 0.05, w - 0.08, d - 0.08, size, colors, nx, ny, layers)


APPLES, PEARS, ORANGES, PLUMS, TURNIPS, CARROTS = (0xC23B2C, 0xCC5134, 0xB9A53A), (0xA9B24A, 0xC2B752), (0xE39A2E, 0xDC8426), (0x6E4468, 0x5A3A60), \
    (0xE0D2C0, 0xB9759A), (0xDC7A2E, 0xE28B3A)


def market_barrow(m, goods, cloth):
    """A sloping display on two wheels, under a small roof of cloth."""
    r = 0.40
    for s in (-1, 1):
        wheel(m, move(s * 0.88, 0.20, r) @ turn(y=90), r, sides=14, width=0.06)
        m.beam((s * 0.62, 0.72, 0.80), (s * 0.62, -0.62, 0.62), 0.06, 0.07, OLD_TIMBER)
        m.beam((s * 0.62, -0.50, 0.0), (s * 0.62, -0.50, 0.62), 0.06, 0.06, OLD_TIMBER, bevel=0)
        m.beam((s * 0.60, 0.70, 0.80), (s * 0.60, 1.25, 0.84), 0.05, 0.05, OLD_TIMBER)
        m.box("wood", TIMBER, (0.055, 0.055, 1.25), move(s * 0.70, 0.66, 0.75), bevel=0)
        m.box("wood", TIMBER, (0.055, 0.055, 1.18), move(s * 0.70, -0.52, 0.58), bevel=0)
    m.tube([(-0.92, 0.20, r), (0.92, 0.20, r)], [0.03, 0.03], "wood", TIMBER, sides=6)
    tilted = move(0, 0.05, 0.76) @ turn(x=8)
    with at(m, tilted):
        floor(m, -0.76, 0.76, -0.66, 0.66, 0.0, 4, along="x")
        m.box("wood", BOARDS, (1.56, 0.03, 0.14), move(0, -0.67, -0.03), bevel=0)
        for s in (-1, 1):
            m.box("wood", BOARDS, (0.03, 1.32, 0.14), move(s * 0.77, 0, -0.03), bevel=0)
        if goods == "flowers":
            for i in range(3):
                for j in range(2):
                    x, y = -0.48 + 0.48 * i, -0.33 + 0.64 * j
                    lathe(m, [(0.11, 0), (0.15, 0.20), (0.13, 0.20), (0.12, 0.17)], "wood", BOARDS, 8, move(x, y, 0))
                    tuft(m, ("tulip", "daisy", "marigold", "lavender", "poppy", "pansy")[i + 3 * j], x, y, 0.46, 0.14)
        else:
            for i, (colors, size) in enumerate(((APPLES, 0.105), (PEARS, 0.105), (ORANGES, 0.105))):
                crate_of(m, move(-0.50 + 0.50 * i, 0.31, 0.0), 0.46, 0.58, colors, size, 3, 4)
            crate_of(m, move(-0.50, -0.32, 0.0), 0.46, 0.58, TURNIPS, 0.115, 3, 4)
            box_of_boards(m, move(0.25, -0.32, 0.0), 0.94, 0.58, 0.15, boards=1)
            for i in range(3):
                cabbage(m, -0.05 + 0.30 * i, -0.32, 0.03, 0.30)
    awning(m, -0.80, 0.80, 0.78, -0.72, 2.06, 1.80, cloth, 10, sag=0.03)
    m.marks["handles"] = (0, 1.22, 0.85)


def awning(m, x0, x1, back, front, high, low, colors, nx, sag=0.045, valance=0.17):
    """Striped cloth sloping to the front, scalloped there."""
    rows = 4

    def shape(s, t):
        x = x0 + (x1 - x0) * s
        j = t * (rows + 1)
        if j > rows + 1e-6:
            deep = valance * (0.72 if round(s * nx) % 2 else 1.0)
            return (x, front - 0.012, low - deep)
        q = j / rows
        return (x, back + (front - back) * q, high + (low - high) * q - sag * math.sin(math.pi * q) * (0.6 + 0.4 * math.cos(x * 5)))
    sheet(m, shape, nx, rows + 1, colors, thick=0.02)


def wheelbarrow(m, load=None):
    """The wheel to the front."""
    r = 0.21
    for s in (-1, 1):
        m.beam((s * 0.10, -0.72, r), (s * 0.30, 0.92, 0.50), 0.05, 0.055, OLD_TIMBER)
        m.beam((s * 0.26, 0.38, 0.0), (s * 0.24, 0.34, 0.42), 0.05, 0.05, OLD_TIMBER, bevel=0)
    wheel(m, move(0, -0.72, r) @ turn(y=90), r, spokes=6, sides=12, width=0.05)
    m.tube([(-0.12, -0.72, r), (0.12, -0.72, r)], [0.02, 0.02], "iron", IRON, sides=5)
    points = [(-0.20, -0.42, 0.34), (0.20, -0.42, 0.34), (0.24, 0.42, 0.44), (-0.24, 0.42, 0.44),
              (-0.33, -0.62, 0.68), (0.33, -0.62, 0.68), (0.36, 0.50, 0.70), (-0.36, 0.50, 0.70)]
    walls = [(0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7)]
    middle = Vector((0, 0, 0.6))
    inner = [Vector(p) + (middle - Vector(p)).normalized() * 0.045 for p in points[:4]] + \
            [Vector(p) + Vector((-math.copysign(0.03, p[0]), -math.copysign(0.03, p[1]), 0)) for p in points[4:]]
    m.mesh(points, [*walls, (3, 2, 1, 0)], "wood", BOARDS, soft=20, vary=0.08)
    m.mesh(inner, [f[::-1] for f in walls] + [(0, 1, 2, 3)], "wood", 0x7A5534, soft=20, vary=0.08)
    m.mesh(points[4:] + inner[4:], [(k, (k + 1) % 4, 4 + (k + 1) % 4, 4 + k) for k in range(4)], "wood", LIGHT_WOOD, soft=0)
    if load == "soil":
        heap(m, move(0, -0.05, 0.60), 0.29, 0.50, 0.20, "dirt", SOIL, sides=10, rings=3, square=3)
        m.beam((0.05, 0.12, 0.66), (0.30, 1.0, 1.22), 0.035, 0.035, LIGHT_WOOD, bevel=0)
        m.box("iron", IRON, (0.19, 0.02, 0.26), move(0.05, 0.13, 0.76) @ turn(x=122), bevel=0)
    elif load == "vegetables":
        fruits(m, 0, -0.10, 0.52, 0.50, 0.80, 0.16, TURNIPS + (0xD8762C,), 3, 5, 2)
        cabbage(m, 0.02, 0.30, 0.60, 0.30)


def wheel_broken(m):
    """Leaning back against whatever is behind it, two spokes gone."""
    wheel(m, move(0, 0, 0.50 * math.cos(math.radians(14)) + 0.010) @ turn(x=90 - 14), 0.50, sides=16, gone=(1, 2))
    m.beam((0.36, -0.22, 0.02), (0.72, -0.34, 0.02), 0.036, 0.04, OLD_TIMBER, bevel=0)
    m.beam((0.28, -0.42, 0.02), (0.52, -0.50, 0.02), 0.036, 0.04, OLD_TIMBER, bevel=0)


def wheels_stacked(m):
    for i, (x, y, r) in enumerate(((0, 0, 0.55), (0.06, 0.03, 0.50), (-0.04, -0.02, 0.42))):
        wheel(m, move(x, y, 0.075 + i * 0.15) @ turn(z=i * 17), r, sides=14, width=0.08)


def sledge(m, load=False):
    for s in (-1, 1):
        path = [(s * 0.34, 0.80, 0.05), (s * 0.34, -0.55, 0.05), (s * 0.34, -0.82, 0.13), (s * 0.34, -0.96, 0.32), (s * 0.34, -0.92, 0.46)]
        for a, b in zip(path, path[1:]):
            m.beam(a, b, 0.055, 0.09, OLD_TIMBER, up=(1, 0, 0), bevel=0)
        for y in (-0.45, 0.10, 0.65):
            m.box("wood", OLD_TIMBER, (0.05, 0.06, 0.20), move(s * 0.34, y, 0.08), bevel=0)
    for y in (-0.45, 0.10, 0.65):
        m.box("wood", TIMBER, (0.80, 0.07, 0.05), move(0, y, 0.27), bevel=0)
    floor(m, -0.42, 0.42, -0.60, 0.80, 0.355, 4)
    m.beam((-0.36, -0.93, 0.44), (0.36, -0.93, 0.44), 0.05, 0.05, TIMBER, bevel=0)
    rope(m, bent([(-0.30, -0.95, 0.42), (-0.16, -1.30, 0.05), (0.12, -1.34, 0.03), (0.30, -0.95, 0.42)]), 0.018, sides=4)
    if load:
        for i, (x, y, z) in enumerate(((-0.24, 0.1, 0.45), (0.0, 0.08, 0.45), (0.24, 0.12, 0.45), (-0.12, 0.1, 0.65), (0.12, 0.1, 0.65))):
            log(m, (x, y - 0.55, z), (x, y + 0.55, z), 0.115)


def log(m, a, b, r, sides=7):
    """Bark around, cut wood at the ends."""
    a, b = Vector(a), Vector(b)
    m.tube([a, b], [r, r * 0.94], "bark", sides=sides, caps=(False, False), across=1, wobble=0.05, soft=70)
    m.tube([a - (b - a).normalized() * 0.004, b + (b - a).normalized() * 0.004], [r * 0.97, r * 0.91], "wood", 0xC9A878, sides=sides, soft=30)


def hitching_rail(m):
    m.sinks = True
    for x in (-0.95, 0.95):
        m.box("wood", OLD_TIMBER, (0.13, 0.13, 1.08 + DEEP), move(x, 0, -DEEP), bevel=0.02)
        m.box("wood", OLD_TIMBER, (0.16, 0.16, 0.07), move(x, 0, 1.06), bevel=0, taper=(0.3, 0.3))
    m.tube([(-1.18, 0, 0.92), (0, 0, 0.90), (1.18, 0, 0.92)], [0.05, 0.047, 0.05], "wood", BOARDS, sides=7)
    for x in (-0.45, 0.42):
        m.tube(ring_path((x, -0.075, 0.83), 0.055, 8, "x"), [0.010] * 9, "iron", IRON, sides=4, caps=(False, False))
    rope(m, bent([(0.20, -0.06, 0.92), (0.22, -0.07, 0.70), (0.28, -0.05, 0.62), (0.33, -0.06, 0.72), (0.32, -0.05, 0.93)]), 0.016, sides=4)


def hitching_post(m):
    m.sinks = True
    m.box("block", 0xA59B8A, (0.24, 0.24, 1.05 + DEEP), move(0, 0, -DEEP), bevel=0.03, taper=(0.75, 0.75))
    m.blob("block", 0xB4A997, (0.12, 0.12, 0.12), move(0, 0, 1.10), detail=2, soft=80)
    m.tube(ring_path((0, -0.13, 0.82), 0.075, 8, "x"), [0.013] * 9, "iron", IRON, sides=4, caps=(False, False))
    m.box("iron", IRON, (0.05, 0.05, 0.05), move(0, -0.10, 0.87), bevel=0)


def flat_water(m, x0, x1, y0, y1, z):
    m.mesh([(x0, y0, z), (x1, y0, z), (x1, y1, z), (x0, y1, z)], [(0, 1, 2, 3)], "paint", WATER, corner=False, vary=0.0)


def trough_wood(m):
    """1.8 m long, along X."""
    for s in (-1, 1):
        m.beam((-0.86, s * 0.27, 0.42), (0.86, s * 0.27, 0.42), 0.05, 0.34, BOARDS, up=(0, 1, 0.0), bevel=0.012)
        m.box("wood", BOARDS, (0.06, 0.52, 0.34), move(s * 0.84, 0, 0.25), bevel=0.012)
        for t in (-1, 1):
            m.box("wood", OLD_TIMBER, (0.11, 0.09, 0.62), move(s * 0.70, t * 0.32, 0), bevel=0.015)
        m.box("wood", OLD_TIMBER, (0.11, 0.62, 0.09), move(s * 0.70, 0, 0.16), bevel=0)
    m.box("wood", BOARDS, (1.64, 0.50, 0.05), move(0, 0, 0.24), bevel=0)
    flat_water(m, -0.82, 0.82, -0.25, 0.25, 0.52)


def trough_stone(m):
    for s in (-1, 1):
        stone(m, 0xA59B8A, (1.60, 0.13, 0.50), move(0, s * 0.30, 0.0), "z", 0.03, vary=0.08)
        stone(m, 0xA59B8A, (0.14, 0.50, 0.49), move(s * 0.73, 0, 0.0), "y", 0.02, vary=0.08)
    flat_water(m, -0.68, 0.68, -0.25, 0.25, 0.40)


for load in (None, "sacks", "barrels"):
    add("hand_cart" + (f"_{load}" if load else ""), "carts", hand_cart, load, blocks=[(-0.65, -0.70, 0.65, 0.70)], limit=2000, note="shafts to the front, walk-over")
add("hay_wagon", "carts", hay_wagon, True, blocks=[(-1.0, -1.75, 1.0, 1.80)], limit=3000, note="drawbar to the front")
add("hay_wagon_empty", "carts", hay_wagon, False, blocks=[(-1.0, -1.75, 1.0, 1.80)], limit=3000, note="drawbar to the front")
add("market_barrow_fruit", "carts", market_barrow, "fruit", (GREEN, LINEN), blocks=[(-0.95, -0.75, 0.95, 0.80)], limit=3000)
add("market_barrow_flowers", "carts", market_barrow, "flowers", (PLUM, LINEN), blocks=[(-0.95, -0.75, 0.95, 0.80)], limit=3000, sway=STILL, root=0.9)
for load in (None, "soil", "vegetables"):
    add("wheelbarrow" + (f"_{load}" if load else ""), "carts", wheelbarrow, load, blocks=[(-0.36, -0.95, 0.36, 0.60)], limit=1000)
add("wheel_broken", "carts", wheel_broken, blocks=None, limit=500, note="leans to the back, against a wall 0.15 m behind its origin")
add("wheels_stacked", "carts", wheels_stacked, blocks=0.55, limit=1100)
add("sledge", "carts", sledge, blocks=[(-0.42, -0.95, 0.42, 0.80)])
add("sledge_logs", "carts", sledge, True, blocks=[(-0.42, -0.95, 0.42, 0.80)])
add("hitching_rail", "carts", hitching_rail, blocks=[(-1.2, -0.09, 1.2, 0.09)])
add("hitching_post", "carts", hitching_post, blocks=0.15)
add("trough_wood", "carts", trough_wood, blocks="all")
add("trough_stone", "carts", trough_stone, blocks="all")


# --- vessels -----------------------------------------------------------------

def handle(m, points, r, color, material="block"):
    m.tube(bent(points, 3), [r] * ((len(points) - 1) * 3 + 1), material, color, sides=5, soft=70, corner=False, vary=0.0)


def amphora(m, h, r, color=CLAY_LIGHT, band=None, place=Matrix.Identity(4)):
    with at(m, place):
        outline = [(r * 0.30, 0), (r * 0.62, h * 0.16), (r, h * 0.48), (r * 0.93, h * 0.62), (r * 0.42, h * 0.76), (r * 0.36, h * 0.92), (r * 0.52, h),
                   (r * 0.40, h), (r * 0.28, h * 0.90), (0, h * 0.86)]
        lathe(m, outline, "block", color, 12)
        if band:
            lathe(m, [(r * 0.99, h * 0.43), (r * 1.012, h * 0.48), (r * 0.985, h * 0.55)], "paint", band, 12)
        for s in (-1, 1):
            handle(m, [(s * r * 0.36, 0, h * 0.90), (s * r * 0.86, 0, h * 0.86), (s * r * 0.80, 0, h * 0.66)], 0.022, color)


def jug(m, h, r, color, material="paint", rim=None):
    lathe(m, [(r * 0.70, 0), (r, h * 0.28), (r * 0.92, h * 0.52), (r * 0.56, h * 0.76), (r * 0.66, h), (r * 0.54, h), (r * 0.44, h * 0.78), (0, h * 0.6)],
          material, color, 12)
    if rim:
        lathe(m, [(r * 0.945, h * 0.50), (r * 0.72, h * 0.68), (r * 0.585, h * 0.75)], material, rim, 12)
    handle(m, [(r * 0.60, 0, h * 0.92), (r * 1.30, 0, h * 0.84), (r * 0.92, 0, h * 0.42)], 0.018, color, material)


def vase(m, outline, color, material="paint", band=None, sides=12):
    """outline: [(radius, z)...] of the outside; the inside follows it."""
    r, z = outline[-1]
    inner = [(r - 0.025, z), (outline[-2][0] - 0.03, outline[-2][1]), (0, outline[-2][1] - 0.05)]
    lathe(m, outline + inner, material, color, sides)
    if band:
        a, b = band[0], band[1]
        lathe(m, [(q + 0.004, y) for q, y in outline[a:b]], material, band[2], sides)


POT = ((0.72, 0.0), (0.95, 0.80), (1.08, 0.80), (1.08, 1.0), (0.94, 1.0), (0.88, 0.82))


def pot(m, x, y, r, h, color=CLAY, earth=True, sides=11, angle=0):
    place = move(x, y) @ turn(z=angle)
    lathe(m, [(r * a, h * b) for a, b in POT] + ([] if earth else [(r * 0.66, 0.05), (0, 0.05)]), "block", color, sides, place, soft=35, vary=0.10)
    if earth:
        m.mesh(ring(r * 0.90, h * 0.84, sides), [tuple(range(sides))], "dirt", SOIL, place=place)
    return h * 0.82


def pot_empty(m, r, h, color=CLAY):
    pot(m, 0, 0, r, h, color, earth=False)


def pot_planted(m, kind, r, h, size, color=CLAY, cards=3):
    z = pot(m, 0, 0, r, h, color)
    if kind in ("geranium", "petunia", "rose_pink", "rose_cream"):
        blossom(m, kind, 0, 0, z, r, size)
    else:
        tuft(m, kind, 0, 0, size, z, cards)
    m.marks["root"] = (0, 0, z)


def blossom(m, kind, x, y, z, r, size, count=6):
    """A round cushion of flowers above and over the rim of a pot."""
    for i in range(count):
        a = i * TAU / count + m.random.uniform(-0.2, 0.2)
        d = Vector((math.cos(a), math.sin(a), 0.35))
        spray(m, kind, Vector((x, y, z + size * 0.22)) + Vector((d.x, d.y, 0)) * r * 0.75, d, size)
    spray(m, kind, (x, y, z + size * 0.46), (0.1, -0.15, 1), size * 1.05)


def pot_group(m, plants):
    """plants: (x, y, radius, height, kind or None, size, colour)."""
    for x, y, r, h, kind, size, color in plants:
        z = pot(m, x, y, r, h, color, earth=bool(kind))
        if kind in ("geranium", "petunia", "rose_pink", "rose_cream"):
            blossom(m, kind, x, y, z, r, size, 5)
        elif kind == "ball":
            m.tube([(x, y, z - 0.02), (x, y, z + 0.42)], [0.025, 0.02], "bark", sides=5, caps=(False, False))
            crown(m, [((x, y, z + 0.62), size)], 0.34, 14.0, low=0.85)
        elif kind:
            tuft(m, kind, x, y, size, z)


def flower_box(m, kinds, wide=1.0, color=BOARDS):
    """For a sill: its back at y = 0, its bottom at z = 0."""
    d, h = 0.24, 0.20
    m.sinks = True
    for y in (-d, -0.03):
        m.box("wood", color, (wide, 0.03, h), move(0, y + 0.015), bevel=0.008, vary=0.1)
    for s in (-1, 1):
        m.box("wood", color, (0.03, d - 0.05, h), move(s * (wide / 2 - 0.015), -d / 2 - 0.0), bevel=0, vary=0.1)
        m.beam((s * wide * 0.34, -0.02, -0.16), (s * wide * 0.34, -d + 0.05, -0.02), 0.035, 0.035, DARK_IRON, material="dark_iron", bevel=0)
        m.beam((s * wide * 0.34, 0.0, -0.016), (s * wide * 0.34, -d, -0.016), 0.03, 0.03, DARK_IRON, material="dark_iron", bevel=0)
    soil(m, -wide / 2 + 0.03, wide / 2 - 0.03, -d + 0.03, -0.03, h - 0.03, 0.0, 1, 1)
    count = max(3, round(wide * 4.5))
    for i in range(count):
        kind = kinds[i % len(kinds)]
        x = (i + 0.5) / count * wide - wide / 2
        if kind in ("geranium", "petunia", "ivy"):
            spray(m, kind, (x, -d + 0.02, h + m.random.uniform(-0.05, 0.03)), (m.random.uniform(-0.3, 0.3), -1, 0.35), 0.40)
            spray(m, kind, (x, -d * 0.45, h + 0.10), (m.random.uniform(-0.3, 0.3), -1, 0.7), 0.36)
        else:
            grow(m, kind, x, -d / 2, 0.42, m.random.uniform(-25, 25), h - 0.04)


def hanging_basket(m, kind, kind2=None):
    """The origin is the hook it hangs from."""
    m.sinks = True
    top = -0.62
    for i in range(3):
        a = i * TAU / 3 + 0.3
        m.tube([(0, 0, -0.01), (0.20 * math.cos(a), 0.20 * math.sin(a), top)], [0.008, 0.008], "dark_iron", DARK_IRON, sides=3, caps=(False, False))
    m.tube(ring_path((0, 0, -0.02), 0.025, 6, "x"), [0.008] * 7, "dark_iron", DARK_IRON, sides=3, caps=(False, False))
    lathe(m, [(0, top - 0.20), (0.13, top - 0.17), (0.21, top - 0.04), (0.215, top), (0.18, top), (0, top - 0.02)], "thatch", (0.72, 0.66, 0.55), 10)
    for i in range(8):
        a = i * TAU / 8
        d = Vector((math.cos(a), math.sin(a), 0.25))
        spray(m, kind if i % 2 or not kind2 else kind2, (d.x * 0.21, d.y * 0.21, top - 0.02 - 0.10 * (i % 2)), d, 0.38)
    for i in range(3):
        a = i * TAU / 3
        spray(m, kind, (0.07 * math.cos(a), 0.07 * math.sin(a), top + 0.13), (math.cos(a) * 0.5, math.sin(a) * 0.5, 1), 0.36)


def urn(m, planted=None):
    """A stone urn on a foot."""
    m.box("block", 0xB0A593, (0.42, 0.42, 0.12), bevel=0.02)
    lathe(m, [(0.17, 0.12), (0.10, 0.18), (0.09, 0.26), (0.24, 0.40), (0.30, 0.58), (0.25, 0.66), (0.33, 0.74), (0.33, 0.78), (0.27, 0.78), (0.21, 0.68), (0, 0.66)],
          "block", 0xBBB09C, 14)
    for s in (-1, 1):
        handle(m, [(s * 0.27, 0, 0.64), (s * 0.41, 0, 0.60), (s * 0.24, 0, 0.42)], 0.024, 0xB0A593)
    if planted:
        blossom(m, planted, 0, 0, 0.70, 0.27, 0.48, 6)
        m.marks["root"] = (0, 0, 0.7)


def tub(m, r=0.42, h=0.40, inside="water", plant=None):
    staves(m, [(0.0, r * 0.88), (h * 0.5, r * 0.95), (h, r)], 0x92663E, sides=14, hoops=((h * 0.20, r * 0.915), (h * 0.76, r * 0.985)))
    if inside == "water":
        m.mesh(ring(r - 0.036, h - 0.045, 14), [tuple(range(14))], "paint", WATER, corner=False)
    if plant:
        m.mesh(ring(r - 0.036, h - 0.03, 14), [tuple(range(14))], "dirt", SOIL)
        for i in range(5):
            a = i * TAU / 5
            kind = plant[i % len(plant)]
            tuft(m, kind, r * 0.5 * math.cos(a), r * 0.5 * math.sin(a), 0.46, h - 0.03, 2)
        tuft(m, plant[-1], 0, 0, 0.55, h - 0.03, 2)
        m.marks["root"] = (0, 0, h - 0.03)


def washtub(m):
    tub(m)
    with at(m, move(0.10, -0.12, 0.12) @ turn(x=-24, z=12)):  # The washboard.
        m.box("wood", LIGHT_WOOD, (0.30, 0.03, 0.62), bevel=0.008)
        for i in range(6):
            m.box("wood", 0xB98C58, (0.24, 0.02, 0.025), move(0, -0.022, 0.16 + 0.06 * i), bevel=0)


def bucket_full(m, water=True):
    bucket(m, Matrix.Identity(4))
    if water:
        m.mesh(ring(0.137, 0.235, 10), [tuple(range(10))], "paint", WATER, corner=False)


def buckets(m):
    bucket_full(m)
    bucket(m, move(0.38, 0.06) @ turn(z=50))
    bucket(m, move(0.12, -0.42, 0.135) @ turn(z=30) @ turn(y=97) @ move(0, 0, -0.135))


def basket(m, goods=None, r=0.26, h=0.22, x=0.0, y=0.0, arch=True):
    """Woven of willow: bulging rings, a rolled rim, a bow."""
    with at(m, move(x, y)):
        rows = 4
        outline = []
        for i in range(rows):
            f = 0.80 + 0.20 * (i + 0.5) / rows
            outline += [(r * (f - 0.045), h * i / rows), (r * (f + 0.02), h * (i + 0.5) / rows)]
        outline += [(r * 1.06, h), (r * 1.03, h * 1.10), (r * 0.92, h * 1.06), (r * 0.86, h * 0.75)] + ([] if goods else [(r * 0.72, 0.03), (0, 0.03)])
        lathe(m, outline, "wood", 0xA88454, 12, soft=25, scale=0.5, wobble=0.012)
        if arch:
            m.tube([(r * math.cos(a), 0, h + r * 1.05 * math.sin(a)) for a in [i * math.pi / 8 for i in range(9)]], [0.016] * 9, "wood", 0x8F6C42, sides=5,
                   caps=(False, False))
        z = h * 0.78
        if goods:
            m.mesh(ring(r * 0.88, z, 12), [tuple(range(12))], "thatch", (0.8, 0.75, 0.66))
        if goods == "apples":
            for i in range(11):
                a, q = i * 2.399963, r * 0.74 * math.sqrt((i + 0.4) / 11)
                m.blob("paint", APPLES[i % 3], (0.052, 0.052, 0.048), move(q * math.cos(a), q * math.sin(a), z + 0.075 - 0.035 * (q / r)), soft=80, vary=0.1)
        elif goods == "bread":
            m.mesh([(-r * 0.8, -r * 0.8, z + 0.03), (r * 0.8, -r * 0.8, z + 0.02), (r * 0.8, r * 0.8, z + 0.04), (-r * 0.8, r * 0.8, z + 0.03)], [(0, 1, 2, 3)], "plaster", LINEN)
            for i, (bx, by, a) in enumerate(((-0.10, 0.02, 70), (0.02, 0.03, 85), (0.13, 0.0, 100), (-0.03, -0.02, 10))):
                loaf(m, move(bx, by, z + 0.02 + 0.09 * (i == 3)) @ turn(x=0, z=a) @ turn(y=-8), 0.34, 0.12, (0xC48A4A, 0xB57A3C)[i % 2])
        elif goods == "fish":
            for i in range(8):
                fish(m, move(m.random.uniform(-0.05, 0.05), -0.13 + 0.037 * i, z + 0.035 + 0.035 * (i % 2)) @ turn(z=m.random.uniform(-14, 14) + 180 * (i % 2), y=m.random.uniform(-10, 10)),
                     (0x8FA3AE, 0xA9B4B8, 0x7D93A6)[i % 3], 1.05)
        elif goods == "vegetables":
            cabbage(m, -0.09, 0.06, z - 0.02, 0.26)
            for i in range(5):
                a = -70 + i * 28
                with at(m, move(0.09, -0.02 + 0.02 * i, z + 0.05) @ turn(z=a)):
                    m.tube([(0.10, 0, 0.02), (0.0, 0, 0.02), (-0.13, 0, -0.01)], [0.030, 0.026, 0.006], "paint", CARROTS[i % 2], sides=5, soft=70)
                    spray(m, "bean", (0.17, 0, 0.05), (0.3, 0, 1), 0.16)
            for x_, y_ in ((-0.02, -0.15), (0.12, 0.14), (-0.15, -0.09)):
                m.blob("paint", TURNIPS[0], (0.055, 0.055, 0.05), move(x_, y_, z + 0.05), soft=80)


def baskets(m):
    basket(m, "apples", 0.27, 0.24, 0, 0, False)
    basket(m, "vegetables", 0.25, 0.21, 0.56, 0.10, False)
    basket(m, None, 0.23, 0.24, 0.20, -0.52)


def amphora_group(m):
    amphora(m, 0.95, 0.25, CLAY_LIGHT, None, move(0.0, 0.12))
    amphora(m, 0.78, 0.23, CLAY, WHITEWASH, move(0.50, 0.02) @ turn(z=40))
    amphora(m, 0.80, 0.22, 0xB98A62, None, move(-0.05, -0.38, 0.222) @ turn(z=-12) @ turn(y=90) @ move(0, 0, -0.35))


def pot_broken(m):
    """A cracked pot lying on its side, its soil spilt."""
    with at(m, move(0.10, 0, 0.235) @ turn(y=-78) @ move(0, 0, -0.2)):
        lathe(m, [(0.24 * a, 0.42 * b) for a, b in POT] + [(0.158, 0.05), (0, 0.05)], "block", CLAY, 11, soft=35)
    heap(m, move(-0.32, 0.02), 0.26, 0.20, 0.07, "dirt", SOIL, sides=9, rings=2)
    for x, y, a in ((-0.42, -0.26, 20), (-0.18, -0.34, 140), (-0.55, 0.18, 260)):
        m.prism([(0, 0), (0.13, 0.02), (0.07, 0.11)], 0.025, "block", CLAY, move(x, y, 0.028) @ turn(x=-90, z=a))
    tuft(m, "pansy", -0.32, 0.04, 0.34, 0.03, 2)


add("amphora_tall", "vessels", amphora, 1.05, 0.25, CLAY_LIGHT, blocks=0.25)
add("amphora_round", "vessels", amphora, 0.74, 0.27, CLAY, WHITEWASH, blocks=0.27)
add("amphora_small", "vessels", amphora, 0.52, 0.15, 0xC79A72, BLUE)
add("amphora_group", "vessels", amphora_group, blocks="all", limit=1200)
add("vase_slim", "vessels", vase, [(0.08, 0), (0.13, 0.20), (0.12, 0.40), (0.06, 0.58), (0.055, 0.70), (0.09, 0.76)], 0x4E7F8C, "paint", (1, 4, 0x3E6877))
add("vase_round", "vessels", vase, [(0.11, 0), (0.20, 0.10), (0.24, 0.24), (0.19, 0.38), (0.11, 0.44), (0.14, 0.50)], 0xB5784A, "paint", (1, 4, 0x9A5C38))
add("vase_wide", "vessels", vase, [(0.14, 0), (0.24, 0.12), (0.27, 0.26), (0.32, 0.32)], 0x6E8C6A, "paint")
add("vase_tall", "vessels", vase, [(0.15, 0), (0.24, 0.22), (0.27, 0.55), (0.22, 0.82), (0.13, 0.95), (0.18, 1.05)], CLAY_LIGHT, "block", (2, 4, 0x8A4A36), blocks=0.27)
add("jug_blue", "vessels", jug, 0.34, 0.13, 0x9FB0B8, "paint", BLUE)
add("jug_brown", "vessels", jug, 0.30, 0.12, 0x8A5A38, "paint", 0xD2BD94)
add("jug_tall", "vessels", jug, 0.46, 0.13, CLAY, "block")
add("pot_small", "vessels", pot_empty, 0.14, 0.22)
add("pot_medium", "vessels", pot_empty, 0.21, 0.32, CLAY_LIGHT)
add("pot_large", "vessels", pot_empty, 0.32, 0.46, blocks=0.34)
add("pot_broken", "vessels", pot_broken, sway=FLOWER)
for kind, r, h, size, color in (("geranium", 0.19, 0.28, 0.42, CLAY), ("petunia", 0.24, 0.30, 0.48, CLAY_LIGHT), ("lavender", 0.20, 0.30, 0.56, 0x8C9BA0),
                                ("marigold", 0.19, 0.26, 0.48, CLAY), ("herbs", 0.18, 0.26, 0.48, CLAY_LIGHT), ("daisy", 0.18, 0.26, 0.48, 0x6F8FA0),
                                ("tulip", 0.21, 0.30, 0.52, CLAY), ("rose_cream", 0.30, 0.42, 0.60, CLAY)):
    add(f"pot_{kind}", "vessels", pot_planted, kind, r, h, size, color, sway=FLOWER, root=round(h * 0.82, 3), blocks=r if r > 0.25 else None)
add("pot_topiary", "vessels", pot_group, [(0, 0, 0.27, 0.38, "ball", 0.34, CLAY)], blocks=0.3, sway=BUSH, root=0.31)
add("pots_a", "vessels", pot_group, [(0, 0.10, 0.25, 0.36, "petunia", 0.50, CLAY), (0.44, -0.02, 0.17, 0.25, "herbs", 0.44, CLAY_LIGHT), (0.20, -0.32, 0.13, 0.20, "pansy", 0.36, 0x8C9BA0)],
    blocks="all", sway=STILL, limit=900)
add("pots_b", "vessels", pot_group, [(0, 0.08, 0.22, 0.34, "lavender", 0.58, 0x7E939C), (-0.40, -0.05, 0.16, 0.24, "geranium", 0.38, CLAY), (0.36, -0.12, 0.17, 0.26, "marigold", 0.44, CLAY_LIGHT)],
    blocks="all", sway=STILL, limit=900)
add("pots_c", "vessels", pot_group, [(0, 0, 0.24, 0.34, None, 0, CLAY), (0.42, 0.10, 0.17, 0.24, None, 0, CLAY_LIGHT), (0.24, -0.34, 0.15, 0.22, "daisy", 0.42, CLAY)], blocks="all", limit=900,
    sway=STILL)
for end, kinds, color in (("red", ("geranium",), BOARDS), ("purple", ("petunia",), 0x6E8C78), ("mixed", ("geranium", "daisy", "petunia", "marigold"), WHITEWASH),
                          ("herbs", ("herbs", "ivy", "lavender"), OLD_TIMBER)):
    add(f"flower_box_{end}", "vessels", flower_box, kinds, 1.0, color, mount="sill", sway=STILL, note="back at y = 0; fits windows 1 m wide")
add("flower_box_long", "vessels", flower_box, ("petunia", "geranium"), 1.6, BOARDS, mount="sill", sway=STILL, note="back at y = 0; 1.6 m wide")
add("hanging_basket_red", "vessels", hanging_basket, "geranium", mount="hung", sway=STILL)
add("hanging_basket_purple", "vessels", hanging_basket, "petunia", "ivy", mount="hung", sway=STILL)
add("hanging_basket_roses", "vessels", hanging_basket, "rose_cream", "rose_pink", mount="hung", sway=STILL)
add("urn", "vessels", urn, blocks=0.24)
add("urn_geranium", "vessels", urn, "geranium", blocks=0.24, sway=STILL, root=0.7)
add("urn_roses", "vessels", urn, "rose_pink", blocks=0.24, sway=STILL, root=0.7)
add("bucket", "vessels", bucket_full, False)
add("bucket_water", "vessels", bucket_full)
add("buckets", "vessels", buckets, limit=900)
add("tub_water", "vessels", tub, blocks=0.42)
add("tub_washing", "vessels", washtub, blocks=0.42)
add("tub_flowers", "vessels", tub, 0.40, 0.38, None, ("marigold", "pansy", "lavender"), blocks=0.40, sway=FLOWER, root=0.35)
add("tub_tulips", "vessels", tub, 0.34, 0.34, None, ("tulip", "daisy", "tulip"), blocks=0.34, sway=FLOWER, root=0.31)
for goods in (None, "apples", "bread", "fish", "vegetables"):
    add("basket" + (f"_{goods}" if goods else ""), "vessels", basket, goods, limit=900)
add("baskets", "vessels", baskets, blocks="all", limit=1600)


# --- plants ------------------------------------------------------------------

def flower_clump(m, kind, size, cards=3):
    tuft(m, kind, 0, 0, size, cards=cards)


def patch(m, kind, size, count=12, rx=0.62, ry=0.48):
    """A loose drift, as in a meadow or along a wall."""
    for i in range(count):
        a, q = i * 2.399963, math.sqrt((i + 0.35) / count)
        grow(m, kind, rx * q * math.cos(a), ry * q * math.sin(a), size * m.random.uniform(0.82, 1.1), m.random.uniform(0, 180))


# kind: (width of a card, of a clump)
FLOWERS = {"poppy": 0.56, "daisy": 0.50, "lavender": 0.62, "tulip": 0.50, "marigold": 0.44, "bluebell": 0.46, "pansy": 0.42, "herbs": 0.50,
           "foxglove": 0.62, "hollyhock_pink": 0.92, "hollyhock_cream": 0.90, "delphinium": 0.66}


def sunflower(m, x, y, h, facing=0.0):
    sway = m.random.uniform(-0.06, 0.06)
    a = math.radians(facing)
    out = Vector((math.sin(a), -math.cos(a), 0.35)).normalized()
    top = Vector((x + sway, y, h))
    # The stem is a cutout too, or it would stand still while its head sways.
    for angle in (0, 90):
        with at(m, move(x, y) @ turn(z=angle + facing)):
            u, v, w, _ = GARDEN["leaf"]
            where = ((u + 0.45) / 8, (v + 0.45) / 8, (u + 0.55) / 8, (v + 0.80) / 8)
            m.card("garden", (0.95, 0.95, 0.8), [(-0.022, 0, 0), (0.022, 0, 0), (0.018 + (sway if angle == 0 else 0), 0, h), (-0.018 + (sway if angle == 0 else 0), 0, h)],
                   where, normals=lambda p: UP)
    m.card("garden", 0xFFFFFF, corners_of(top + out * 0.05, out, 0.42 + 0.05 * m.random.random()), region("sunflower"), normals=lambda p: out)
    spray(m, "leaf", top - out * 0.015, -out, 0.17, 0)
    for i in range(6):
        t, b = 0.22 + 0.11 * i, i * 2.4 + facing
        d = Vector((math.cos(b), math.sin(b), 0))
        side = Vector((-d.y, d.x, 0)) * 0.12
        foot = Vector((x + sway * t, y, h * t))
        m.card("garden", 0xFFFFFF, [foot - side, foot + side, foot + side + d * 0.27 + UP * 0.05, foot - side + d * 0.27 + UP * 0.05], region("leaf"), normals=lambda p: UP)


def corners_of(center, out, size):
    side = UP.cross(out).normalized()
    rise = out.cross(side)
    h = size / 2
    return [center - side * h - rise * h, center + side * h - rise * h, center + side * h + rise * h, center - side * h + rise * h]


def sunflowers(m, places):
    for x, y, h, facing in places:
        sunflower(m, x, y, h, facing)


def rose_bush(m, kind):
    crown(m, [((0, 0, 0.40), 0.36), ((0.26, 0.06, 0.32), 0.24), ((-0.24, -0.05, 0.34), 0.26)], 0.46, 5.0, low=0.72)
    for i in range(12):
        a, z = i * 2.399963, 0.95 - 0.95 * (i + 0.5) / 12
        d = Vector((math.cos(a) * math.sqrt(1 - z * z), math.sin(a) * math.sqrt(1 - z * z), z))
        spray(m, kind, Vector((0.02 + d.x * 0.52, d.y * 0.40, 0.40 + d.z * 0.40)), d, 0.42)


def edging(m, w, d, kind):
    """What holds a bed: boards, stones or low wattle."""
    if kind == "boards":
        for s in (-1, 1):
            m.box("wood", BOARDS, (w + 0.05, 0.04, 0.17), move(0, s * d / 2), bevel=0.008, vary=0.12)
            m.box("wood", BOARDS, (0.04, d - 0.04, 0.17), move(s * w / 2, 0), bevel=0.008, vary=0.12)
            for t in (-1, 1):
                m.box("wood", OLD_TIMBER, (0.07, 0.07, 0.22), move(s * w / 2, t * d / 2), bevel=0)
    elif kind == "stones":
        around = 2 * (w + d)
        count = round(around / 0.27)
        for i in range(count):
            t = (i + 0.5) * around / count
            for x, y, long in ((-w / 2, -d / 2, w), (w / 2, -d / 2, d), (w / 2, d / 2, w), (-w / 2, d / 2, d)):
                if t < long:
                    break
                t -= long
            x, y = {0: (x + t, y), 1: (x, y + t), 2: (x - t, y), 3: (x, y - t)}[[(-1, -1), (1, -1), (1, 1), (-1, 1)].index((int(math.copysign(1, x)), int(math.copysign(1, y))))]
            r = m.random.uniform(0.11, 0.15)
            m.blob("rock", (0x9A958C, 0xA9A08F, 0x88847D)[i % 3], (r, r * 0.8, r * 0.75), move(x, y, 0.045) @ turn(z=m.random.uniform(0, 180)), rough=0.10, soft=40,
                   vary=0.12)


def bed(m, w, d, rows, edge, hump=0.05):
    """rows: (y, kind, size, spacing), from back to front."""
    edging(m, w, d, edge)
    z = 0.12 if edge == "boards" else 0.05
    if edge == "none":
        heap(m, Matrix.Identity(4), w / 2 + 0.05, d / 2 + 0.05, 0.10, "dirt", SOIL, sides=16, rings=3, square=6, steep=5, rough=0.03)
    else:
        soil(m, -w / 2 + 0.01, w / 2 - 0.01, -d / 2 + 0.01, d / 2 - 0.01, z, hump, max(3, round(w / 0.4)), 3)
    for y, kind, size, spacing in rows:
        count = max(1, round((w - 0.15) / spacing))
        for i in range(count):
            x = -w / 2 + 0.075 + (i + 0.5) * (w - 0.15) / count
            for angle in (m.random.uniform(-35, 20), m.random.uniform(55, 110)):
                grow(m, kind, x + m.random.uniform(-0.04, 0.04), y + m.random.uniform(-0.04, 0.04), size * m.random.uniform(0.9, 1.1), angle, z + 0.005)


BEDS = {
    "tulips": (2.0, 0.8, [(0.20, "tulip", 0.48, 0.30), (-0.18, "tulip", 0.46, 0.30)], "stones"),
    "lavender": (2.0, 0.7, [(0.0, "lavender", 0.66, 0.34)], "stones"),
    "poppies": (2.0, 0.8, [(0.18, "poppy", 0.56, 0.36), (-0.18, "daisy", 0.46, 0.36)], "none"),
    "marigolds": (2.0, 0.7, [(0.17, "marigold", 0.48, 0.30), (-0.17, "pansy", 0.40, 0.28)], "boards"),
    "cottage": (2.4, 1.1, [(0.36, "hollyhock_pink", 0.86, 0.75), (0.20, "delphinium", 0.58, 0.52), (0.0, "daisy", 0.54, 0.42), (-0.32, "marigold", 0.42, 0.34)], "stones"),
    "blue": (2.0, 0.9, [(0.26, "foxglove", 0.60, 0.50), (0.0, "bluebell", 0.50, 0.36), (-0.27, "pansy", 0.40, 0.30)], "boards"),
    "daisies": (1.6, 0.6, [(0.10, "daisy", 0.50, 0.32), (-0.14, "daisy", 0.42, 0.32)], "none"),
}


def round_bed(m):
    """For the middle of a square, 2.4 m across."""
    for i in range(18):
        a = i * TAU / 18
        stone(m, 0xA89E8C, (0.40, 0.20, 0.24), move(1.12 * math.cos(a), 1.12 * math.sin(a)) @ turn(z=math.degrees(a) + 90), "x", 0.03, vary=0.18)
    heap(m, move(0, 0, 0.16), 1.03, 1.03, 0.16, "dirt", SOIL, sides=16, rings=3, rough=0.02)
    for r, kind, size, count in ((0.0, "hollyhock_cream", 0.80, 1), (0.36, "delphinium", 0.60, 5), (0.64, "tulip", 0.48, 9), (0.88, "pansy", 0.42, 13)):
        for i in range(count):
            a = i * TAU / count + r
            for angle in (0, 90):
                grow(m, kind, r * math.cos(a), r * math.sin(a), size * m.random.uniform(0.9, 1.1), math.degrees(a) + angle + 20, 0.30 - 0.16 * (r / 0.98) ** 2.2)


def trellis(m, kind, w=1.3, h=2.1, flowers=22):
    """Laths on a wall with roses on them; the wall is at y = 0."""
    m.sinks = True
    for i in range(5):
        x = -w / 2 + i * w / 4
        m.box("wood", WHITEWASH, (0.035, 0.022, h), move(x, -0.03, 0.05), bevel=0, vary=0.1)
    for i in range(6):
        m.box("wood", WHITEWASH, (w + 0.10, 0.022, 0.035), move(0, -0.052, 0.25 + i * (h - 0.35) / 5), bevel=0, vary=0.1)
    m.tube(bent([(0.05, -0.10, -0.15), (-0.05, -0.09, 0.5), (0.16, -0.08, 1.1), (0.0, -0.08, 1.7)], 2), [0.035, 0.034, 0.03, 0.028, 0.024, 0.02, 0.016], "bark", sides=5)
    m.tube(bent([(0.0, -0.09, 0.3), (-0.30, -0.08, 0.9), (-0.42, -0.08, 1.5)], 2), [0.024, 0.022, 0.02, 0.016, 0.012], "bark", sides=4)
    for i in range(flowers):
        t = (i + 0.5) / flowers
        z = 0.42 + (h - 0.42) * t
        reach = w * 0.52 * (0.55 + 0.45 * math.sin(math.pi * min(t * 1.15, 1)))
        x = reach * (2 * ((i * 0.618034 + 0.2) % 1.0) - 1)
        spray(m, kind, (x, -0.10 - 0.06 * (i % 3), z), (m.random.uniform(-0.4, 0.4), -1, m.random.uniform(-0.1, 0.4)), 0.52 * m.random.uniform(0.85, 1.1), both=False)


def ivy(m, places, size=0.62):
    """places: (x, z). Flat on the wall at y = 0, a few leaves standing off.
    Smaller sprigs around each of them hide that the picture is round."""
    m.sinks = True
    low = min(z for _, z in places)
    for i, (x, z) in enumerate(places):
        a = i * 2.399963
        spray(m, "ivy", (x + size * 0.42 * math.cos(a), -0.02 - 0.02 * (i % 3), max(z + size * 0.42 * math.sin(a), low)), (0, -1, 0), size * m.random.uniform(0.45, 0.7), both=False)
        spray(m, "ivy", (x, -0.03 - 0.022 * (i % 5), z), (m.random.uniform(-0.12, 0.12), -1, m.random.uniform(-0.05, 0.12)), size * m.random.uniform(0.85, 1.15), both=False)


def creeper(w, h, count, seed, shape):
    """Places inside `shape`(s, t) -> bool; s = -1..1, t = 0 at the bottom."""
    out, i = [], 0
    while len(out) < count:
        s, t = 2 * ((i * 0.754878 + seed * 0.37) % 1) - 1, (i * 0.569840 + seed * 0.61) % 1
        i += 1
        if shape(s, t):
            out.append((s * w / 2, 0.15 + t * (h - 0.3)))
    return out


def ivy_corner(m):
    """Around an outer corner: walls at y = 0 (x < 0) and x = 0 (y > 0)."""
    ivy(m, [(-0.18 - x, z) for x, z in creeper(1, 2.6, 13, 1, lambda s, t: 0 <= s < 1 - t * 0.5)])
    with at(m, turn(z=90)):
        ivy(m, [(0.18 + x, z) for x, z in creeper(1, 2.6, 13, 2, lambda s, t: 0 <= s < 1 - t * 0.6)])
    for i in range(5):
        spray(m, "ivy", (0.05, -0.05, 0.25 + 0.48 * i), (0.7, -0.7, 0.1), 0.52, both=False)


def vine_door(m):
    """A vine over a door: an arch 1.7 m wide, 2.8 m high, on the wall."""
    line = [(-0.98, 0.3), (-1.02, 0.75), (-0.95, 1.2), (-1.03, 1.65), (-0.96, 2.1), (-0.86, 2.52), (-0.50, 2.80), (-0.08, 2.92), (0.34, 2.86), (0.75, 2.66), (0.98, 2.25),
            (0.92, 1.80), (1.0, 1.42), (0.98, 0.95)]
    ivy(m, line + [((a + c) / 2, (b + d) / 2 + 0.05) for (a, b), (c, d) in zip(line, line[1:])], 0.50)
    for x, z in ((-0.95, 1.45), (-0.60, 2.75), (0.15, 2.95), (0.80, 2.50), (0.97, 1.65)):
        spray(m, "petunia", (x, -0.16, z), (0, -1, 0.2), 0.42, both=False)


def cabbage_rows(m):
    """A patch 2 x 1.2 m."""
    ridges(m, 2.0, 1.2, 3)
    for j in range(3):
        for i in range(4):
            cabbage(m, -0.74 + 0.49 * i + m.random.uniform(-0.03, 0.03), -0.40 + 0.40 * j, 0.09, m.random.uniform(0.34, 0.44), (0x9DBB84, 0xA6C48E, 0x8E6A86)[(j == 1) * 2 if i != 9 else 0])


def ridges(m, w, d, rows, nx=5):
    """Hoed earth in rows along X."""
    ny = rows * 2
    points = []
    for j in range(ny + 1):
        for i in range(nx + 1):
            z = 0.10 if j % 2 else 0.02
            if i in (0, nx):
                z *= 0.2
            if j in (0, ny):
                z = 0.0
            points.append((-w / 2 + w * i / nx + (m.random.uniform(-0.04, 0.04)), -d / 2 + d * j / ny + m.random.uniform(-0.02, 0.02), z * m.random.uniform(0.85, 1.15)))
    n = nx + 1
    m.mesh(points, [(j * n + i, j * n + i + 1, (j + 1) * n + i + 1, (j + 1) * n + i) for j in range(ny) for i in range(nx)], "dirt", SOIL, soft=50, vary=0.03)


def pumpkin(m, x, y, z, r, color=0xD9812F):
    with at(m, move(x, y, z) @ turn(x=m.random.uniform(-10, 10), z=m.random.uniform(0, 90))):
        sides = 12
        points, faces = [(0, 0, r * 1.18)], []
        for q, h in ((0.55, 1.30), (0.98, 0.95), (1.0, 0.45), (0.6, 0.02)):
            points += [(r * q * (1.0 if k % 2 else 0.86) * math.cos(k * TAU / sides), r * q * (1.0 if k % 2 else 0.86) * math.sin(k * TAU / sides), r * h) for k in range(sides)]
        faces = [(0, 1 + k, 1 + (k + 1) % sides) for k in range(sides)]
        for i in range(3):
            a, b = 1 + i * sides, 1 + (i + 1) * sides
            faces += [(a + k, b + k, b + (k + 1) % sides, a + (k + 1) % sides) for k in range(sides)]
        m.mesh(points, faces, "paint", color, soft=50, vary=0.12)
        m.tube([(0, 0, r * 1.15), (0.01, 0, r * 1.45), (0.04, 0.01, r * 1.58)], [0.026, 0.018, 0.020], "wood", 0x6F7B45, sides=5)


def pumpkin_patch(m):
    ridges(m, 2.0, 1.4, 2)
    vine = bent([(-0.95, 0.30, 0.10), (-0.45, 0.10, 0.12), (0.0, 0.34, 0.10), (0.5, 0.05, 0.13), (0.95, 0.25, 0.08)], 3)
    m.tube(vine, [0.02] * len(vine), "wood", 0x5F7F42, sides=4)
    for x, y, r in ((-0.62, -0.18, 0.21), (0.05, 0.02, 0.27), (0.62, -0.32, 0.18), (0.70, 0.42, 0.22), (-0.25, 0.45, 0.16)):
        pumpkin(m, x, y, 0.05, r, (0xD9812F, 0xE29A3C, 0xCB6E28)[m.random.randrange(3)])
    for i in range(16):
        x, y, a = m.random.uniform(-0.9, 0.9), m.random.uniform(-0.55, 0.6), m.random.uniform(0, 360)
        with at(m, move(x, y, 0.05) @ turn(z=a)):
            w = m.random.uniform(0.14, 0.19)
            m.card("garden", 0xFFFFFF, [(-w, 0, 0.10), (w, 0, 0.10), (w, -w * 1.7, 0.22), (-w, -w * 1.7, 0.22)], region("leaf"), normals=lambda p: UP)


def bean_rows(m):
    """Beans on poles tied in pairs, 2 m long, 1.9 m high."""
    ridges(m, 2.0, 1.0, 2)
    for i in range(5):
        x = -0.80 + i * 0.40
        for s in (-1, 1):
            m.beam((x, s * 0.27, 0.0), (x + 0.02, -s * 0.05, 1.92), 0.028, 0.028, LIGHT_WOOD, bevel=0, vary=0.12)
            for j in range(4):
                t = 0.16 + 0.22 * j + m.random.uniform(-0.05, 0.05)
                spray(m, "bean", (x + m.random.uniform(-0.05, 0.05), s * (0.27 - 0.30 * t) + s * 0.04, 1.92 * t), (m.random.uniform(-0.5, 0.5), s, 0.3), 0.44)
    m.tube([(-0.92, 0, 1.76), (0.94, 0, 1.76)], [0.018, 0.018], "wood", LIGHT_WOOD, sides=4)


def carrot_rows(m):
    ridges(m, 2.0, 1.0, 3)
    for j in range(3):
        for i in range(6):
            x, y = -0.80 + i * 0.32 + m.random.uniform(-0.04, 0.04), -0.33 + j * 0.33
            m.tube([(x, y - 0.03, 0.07), (x, y - 0.03, 0.155), (x, y - 0.03, 0.17)], [0.045, 0.042, 0.015], "paint", CARROTS[i % 2], sides=6)
            with at(m, move(0, 0, 0.14)):
                tufts(m, [(x, y, 0.32, 0.30, a, SHORT) for a in (m.random.uniform(0, 60), m.random.uniform(90, 150))])


def herb_planter(m, kinds, long=1.2):
    """A box on legs."""
    for s in (-1, 1):
        m.box("wood", BOARDS, (long, 0.035, 0.24), move(0, s * 0.22, 0.44), bevel=0.008, vary=0.1)
        m.box("wood", BOARDS, (0.035, 0.41, 0.24), move(s * (long / 2 - 0.02), 0, 0.44), bevel=0, vary=0.1)
        for t in (-1, 1):
            m.box("wood", OLD_TIMBER, (0.07, 0.06, 0.70), move(s * (long / 2 - 0.08), t * 0.255), bevel=0.01)
        m.box("wood", OLD_TIMBER, (0.06, 0.48, 0.06), move(s * (long / 2 - 0.08), 0, 0.14), bevel=0)
    soil(m, -long / 2 + 0.03, long / 2 - 0.03, -0.21, 0.21, 0.63, 0.02, 4, 2)
    count = round(long / 0.24)
    for i in range(count):
        tuft(m, kinds[i % len(kinds)], -long / 2 + (i + 0.5) * long / count, m.random.uniform(-0.05, 0.05), 0.42, 0.64, 2)


def fruit_tree(m, lobes, trunk, branches, colors, count, size=0.95, tint=(1, 1, 1), fruit=0.055):
    flare = lambda i, k: 1 + ((0.3 if k % 2 else -0.05) if i == 0 else 0)
    m.tube([p for p, _ in trunk], [r for _, r in trunk], "bark", sides=8, wobble=flare, caps=(False, False), across=1, scale=1.4)
    for a, b, r in branches:
        middle = (Vector(a) + Vector(b)) / 2 - UP * 0.08
        m.tube([a, middle, b], [r * 1.2, r, r * 0.65], "bark", sides=5, caps=(False, False), across=1, corner=False)
    crown(m, lobes, size, 3.8, tint=tint)
    placed = i = 0
    while placed < count:
        c, r = lobes[i % len(lobes)]
        z, a = 0.55 - 1.35 * ((i * 0.618034) % 1), i * 2.399963 + 0.5
        i += 1
        q = math.sqrt(max(1 - z * z, 0.05))
        p = Vector(c) + Vector((q * math.cos(a), q * math.sin(a), z)) * r * 1.09
        if any((p - Vector(k)).length < s * 1.02 for k, s in lobes if k != c):
            continue
        placed += 1
        m.blob("paint", colors[placed % len(colors)], (fruit, fruit, fruit * 0.95), move(*p), soft=80, vary=0.10, corner=False)


def tree_apple(m, colors=APPLES[:2]):
    fruit_tree(m, [((0, 0, 2.75), 0.95), ((0.72, -0.20, 2.25), 0.70), ((-0.70, 0.05, 2.30), 0.72), ((0.10, 0.65, 2.30), 0.66), ((-0.05, -0.68, 2.20), 0.62)],
               [((0, 0, 0), 0.24), ((0.02, 0, 0.18), 0.17), ((0.08, 0.02, 0.7), 0.14), ((0.02, 0.03, 1.3), 0.125), ((0, 0, 2.3), 0.07)],
               [((0.05, 0, 1.15), (0.68, -0.18, 2.0), 0.06), ((0.04, 0.02, 1.25), (-0.66, 0.05, 2.0), 0.06), ((0, 0, 1.4), (0.1, 0.6, 2.1), 0.05)], colors, 26, 0.98)


def tree_young(m, colors=APPLES[:2]):
    """A young tree tied to a stake."""
    fruit_tree(m, [((0, 0, 1.85), 0.52), ((0.22, -0.18, 1.55), 0.36), ((-0.24, 0.10, 1.60), 0.36)],
               [((0, 0, 0), 0.075), ((0, 0, 0.15), 0.052), ((0.02, 0, 0.9), 0.045), ((0, 0, 1.6), 0.03)], [], colors, 9, 0.62)
    m.box("wood", LIGHT_WOOD, (0.05, 0.05, 1.35), move(0.17, 0.02), bevel=0)
    m.tube([(0.17, 0.02, 1.02), (0.02, 0, 1.0)], [0.022, 0.022], "wood", ROPE, sides=4)


def shrub(m, lobes, size=0.55, density=8.0, tint=(1, 1, 1), kind=None, blooms=0):
    crown(m, lobes, size, density, tint=tint, low=0.70)
    for i in range(blooms):
        c, r = lobes[i % len(lobes)]
        z, a = 0.92 - 1.0 * ((i * 0.618034) % 1), i * 2.399963
        d = Vector((math.cos(a) * math.sqrt(1 - z * z), math.sin(a) * math.sqrt(1 - z * z), z))
        spray(m, kind, Vector(c) + d * r * 1.08, d, size * 0.85)


def fallen_leaves(m):
    """Sprigs of green at the foot of a wall: hides the hard line there."""
    for i in range(6):
        x = -0.85 + 0.34 * i
        grow(m, "herbs" if i % 2 else "daisy", x, -0.08 - 0.05 * (i % 3), m.random.uniform(0.26, 0.40), m.random.uniform(-30, 30), tint=(0.88, 0.95, 0.80))


for kind, size in FLOWERS.items():
    add(f"flower_{kind}", "plants", flower_clump, kind, size, sway=FLOWER, limit=100)
    add(f"patch_{kind}", "plants", patch, kind, size, *((13,) if GARDEN[kind][2] == 2 else (10,)), sway=FLOWER, limit=100)
add("flower_sunflower", "plants", sunflowers, [(0, 0, 1.75, 0)], sway=FLOWER, limit=100)
add("flower_sunflowers", "plants", sunflowers, [(0, 0, 1.85, -10), (0.42, 0.10, 1.55, 20), (-0.40, 0.06, 1.65, -25), (0.12, -0.30, 1.30, 5)], sway=FLOWER, limit=200)
add("rose_bush_pink", "plants", rose_bush, "rose_pink", sway=BUSH, limit=1000)
add("rose_bush_cream", "plants", rose_bush, "rose_cream", sway=BUSH, limit=1000)
for name, (w, d, rows, edge) in BEDS.items():
    add(f"bed_{name}", "plants", bed, w, d, rows, edge, sway=FLOWER, root=0.10, limit=1000, blocks=None)
add("bed_round", "plants", round_bed, sway=FLOWER, root=0.2, blocks=1.25, limit=1600)
for kind in ("rose_pink", "rose_cream"):
    add("trellis_" + kind, "plants", trellis, kind, mount="wall", sway=STILL, note="1.3 x 2.1 m, wall at y = 0")
add("trellis_ivy", "plants", trellis, "ivy", 1.0, 2.4, 20, mount="wall", sway=STILL, note="1.0 x 2.4 m, wall at y = 0")
add("ivy_small", "plants", ivy, creeper(1.2, 1.6, 10, 3, lambda s, t: abs(s) < 1 - t * 0.7), mount="wall", sway=STILL, note="grows up from the ground; wall at y = 0")
add("ivy_large", "plants", ivy, creeper(3.0, 3.2, 34, 4, lambda s, t: abs(s + 0.25 * t) < 1 - t * 0.75), 0.72, mount="wall", sway=STILL, note="grows up from the ground; wall at y = 0")
add("ivy_column", "plants", ivy, creeper(0.6, 3.4, 20, 5, lambda s, t: True), 0.62, mount="wall", sway=STILL, note="a strip for corners, chimneys and posts")
add("ivy_hanging", "plants", ivy, [(x, -z) for x, z in creeper(2.2, 1.3, 24, 6, lambda s, t: t < 0.35 + 0.6 * abs(math.sin(s * 4 + 1)))], 0.60, mount="wall", sway=STILL,
    note="hangs down 1.3 m from its origin at the top of a wall")
add("ivy_corner", "plants", ivy_corner, mount="wall", sway=STILL, note="outer corner of a house: walls at y = 0 for x < 0 and at x = 0 behind it")
add("vine_door", "plants", vine_door, mount="wall", sway=STILL, note="arch around a door up to 1.4 x 2.5 m; wall at y = 0")
add("row_cabbages", "plants", cabbage_rows, sway=STILL, limit=900)
add("row_pumpkins", "plants", pumpkin_patch, sway=STILL, limit=1100)
add("row_beans", "plants", bean_rows, sway=STILL, root=0.1, blocks=[(-1.0, -0.4, 1.0, 0.4)])
add("row_carrots", "plants", carrot_rows, sway=FLOWER, root=0.1)
add("herb_planter", "plants", herb_planter, ("herbs", "lavender", "herbs", "daisy"), blocks="all", sway=FLOWER, root=0.64)
add("herb_planter_long", "plants", herb_planter, ("herbs", "marigold", "herbs", "lavender", "pansy"), 1.9, blocks="all", sway=FLOWER, root=0.64)
add("tree_apple", "plants", tree_apple, blocks=0.22, sway=TREE, limit=2600)
add("tree_plum", "plants", tree_apple, PLUMS, blocks=0.22, sway=TREE, limit=2600)
add("tree_apple_young", "plants", tree_young, blocks=0.12, sway=TREE, limit=1200)
add("shrub_round", "plants", shrub, [((0, 0, 0.42), 0.46)], 0.52, blocks=0.4, sway=BUSH)
add("shrub_tall", "plants", shrub, [((0, 0, 0.45), 0.42), ((0.04, 0.02, 1.0), 0.40), ((-0.02, 0.0, 1.5), 0.28)], 0.5, 7.0, (0.86, 0.95, 0.90), blocks=0.4, sway=BUSH, limit=900)
add("shrub_flowering", "plants", shrub, [((0, 0, 0.55), 0.50), ((0.44, -0.05, 0.42), 0.36), ((-0.40, 0.08, 0.44), 0.38)], 0.55, 5.5, (1, 1, 1), "petunia", 14, blocks=0.6, sway=BUSH, limit=1200)
add("shrub_low", "plants", shrub, [((-0.30, 0, 0.22), 0.28), ((0.15, 0.06, 0.26), 0.32), ((0.55, -0.02, 0.20), 0.25)], 0.42, 8.0, (1.0, 0.98, 0.82), sway=BUSH, limit=900)
add("wall_foot", "plants", fallen_leaves, sway=FLOWER, limit=100, note="2 m of sprigs for the foot of a wall (at y = 0) or fence")


# --- market and street -------------------------------------------------------

def stall_frame(m, w, colors, d=1.5, front=2.05, back=2.42, counter=True):
    """Posts, counter and awning of a stall w wide; the counter is 0.9 high."""
    for s in (-1, 1):
        x = s * (w / 2 - 0.12)
        m.box("wood", TIMBER, (0.10, 0.10, front - 0.02), move(x, -d * 0.42), bevel=0.012)
        m.box("wood", TIMBER, (0.10, 0.10, back - 0.04), move(x, d * 0.44), bevel=0.012)
        m.beam((x, -d * 0.52, front - 0.03), (x, d * 0.52, back - 0.01), 0.07, 0.07, TIMBER, bevel=0)
        if counter:
            m.beam((x, -d * 0.42, 0.72), (x, d * 0.44, 0.72), 0.07, 0.09, TIMBER, bevel=0)
    for y, z in ((-d * 0.42, front - 0.06), (d * 0.44, back - 0.10)):
        m.box("wood", TIMBER, (w - 0.15, 0.07, 0.08), move(0, y, z), bevel=0)
    if counter:
        count = round(w / 0.32)
        for i in range(count):
            b = (w - 0.34) / count
            m.box("wood", BOARDS, (b - 0.012, 0.035, 0.76), move(-(w - 0.34) / 2 + b * (i + 0.5), -d * 0.42 + 0.02, 0.08), bevel=0, vary=0.14)
        for i in range(4):
            m.box("wood", LIGHT_WOOD, (w - 0.06, 0.215, 0.045), move(0, -d * 0.42 - 0.08 + i * 0.222, 0.855), bevel=0.008, vary=0.10)
    awning(m, -w / 2 - 0.08, w / 2 + 0.08, d * 0.56, -d * 0.66, back + 0.13, front + 0.02, colors, round((w + 0.16) / 0.2 / 2) * 2)


def stall_fish(m):
    w = 2.7
    stall_frame(m, w, (BLUE, LINEN))
    for k, x in enumerate((-0.82, 0.02, 0.86)):  # Trays of fish on leaves and ice.
        with at(m, move(x, -0.36, 0.90) @ turn(x=9)):
            box_of_boards(m, move(), 0.76, 0.60, 0.09, boards=1)
            m.box("paint", 0xC9D6DA, (0.70, 0.54, 0.05), move(0, 0, 0.02), bevel=0, vary=0.02)
            for i in range(6):
                fish(m, move(0.02 * (-1) ** i, -0.21 + 0.085 * i, 0.105) @ turn(z=m.random.uniform(-9, 9) + 180 * ((i + k) % 2)), (0x8FA3AE, 0xC08A78, 0x7D93A6)[k], 1.25 if k != 1 else 1.35)
    for i in range(6):  # Dried ones on a line.
        fish(m, move(-0.95 + 0.38 * i, -0.60, 1.74) @ turn(y=90), 0xA98F6E, 0.95)
    m.tube([(-1.2, -0.60, 1.96), (1.2, -0.60, 1.96)], [0.012, 0.012], "wood", ROPE, sides=4, caps=(False, False))
    cask(m, move(-0.75, 0.32), 0.68, 9)
    basket(m, None, 0.25, 0.24, 0.55, 0.30, False)


def stall_vegetables(m):
    w = 2.9
    stall_frame(m, w, (GREEN, LINEN))
    with at(m, move(0, -0.34, 0.92) @ turn(x=11)):
        crate_of(m, move(-1.05, 0), 0.52, 0.62, APPLES, 0.115, 4, 4)
        crate_of(m, move(-0.50, 0), 0.52, 0.62, CARROTS, 0.105, 4, 4)
        crate_of(m, move(0.05, 0), 0.52, 0.62, TURNIPS, 0.125, 3, 4)
        box_of_boards(m, move(0.86, 0), 1.02, 0.62, 0.15, boards=1)
        for i in range(3):
            for j in range(2):
                cabbage(m, 0.52 + 0.33 * i, -0.13 + 0.28 * j, 0.03, 0.31, (0x9DBB84, 0xA9C795, 0x8E6A86)[(i + j) % 3])
    for i in range(3):  # Bunches that hang from the front.
        spray(m, "herbs", (-0.75 + 0.75 * i, -0.63, 1.72), (0, -1, 0.1), 0.40, 180)
    pumpkin(m, -0.95, -0.98, 0.0, 0.20)
    pumpkin(m, -0.55, -1.02, 0.0, 0.15, 0xE29A3C)
    sack(m, move(0.95, 0.42), 0.20, 0.50, full=("dirt", (0.95, 0.80, 0.62)))


def stall_baker(m):
    w = 2.5
    stall_frame(m, w, (OCHRE, 0x8A4A36))
    m.box("plaster", LINEN, (1.10, 0.90, 0.02), move(-0.58, -0.36, 0.90), bevel=0)
    m.box("plaster", LINEN, (1.10, 0.012, 0.26), move(-0.58, -0.812, 0.66), bevel=0)
    for i in range(4):
        for j in range(3):
            loaf(m, move(-0.98 + 0.27 * i, -0.62 + 0.25 * j, 0.915) @ turn(z=80 + m.random.uniform(-12, 12)), 0.27, 0.15, (0xC48A4A, 0xB57A3C, 0xD39B58)[(i + j) % 3])
    for i in range(3):
        loaf(m, move(-0.84 + 0.27 * i, -0.38, 1.01) @ turn(z=85), 0.27, 0.15, 0xC99150)
    with at(m, move(0.42, -0.38, 0.90)):  # Long loaves upright in a basket.
        lathe(m, [(0.16, 0), (0.19, 0.10), (0.18, 0.12), (0.21, 0.24), (0.17, 0.24), (0, 0.16)], "wood", 0xA88454, 10, scale=0.5)
        for i in range(7):
            a = i * TAU / 6
            q = 0.10 if i < 6 else 0
            m.tube([(q * math.cos(a), q * math.sin(a), 0.12), (q * 1.4 * math.cos(a), q * 1.4 * math.sin(a), 0.48), (q * 1.5 * math.cos(a), q * 1.5 * math.sin(a), 0.54)],
                   [0.045, 0.045, 0.015], "paint", (0xC48A4A, 0xB57A3C)[i % 2], sides=6, soft=70)
    for i, (x, y) in enumerate(((0.86, -0.56), (0.98, -0.30), (0.76, -0.16))):  # Pies.
        lathe(m, [(0.09, 0), (0.13, 0.05), (0.115, 0.06), (0, 0.095)], "paint", (0xC98F4C, 0xB9763A, 0xCF9A5A)[i], 10, move(x, y, 0.90))
    for i in range(2):
        sack(m, move(-0.62 + 0.42 * i, 0.38), 0.20, 0.52, 0xDCCBA8)


def stall_cloth(m):
    """Bolts of cloth, some hanging."""
    w = 2.6
    stall_frame(m, w, (PLUM, OCHRE))
    colors = (RED, BLUE, OCHRE, GREEN, PLUM, 0xD8C39A, 0x35546C)
    for i in range(7):
        x = -1.02 + 0.34 * i
        m.tube([(x, -0.72, 0.985), (x, -0.10, 0.985)], [0.085, 0.085], "plaster", colors[i], sides=9, soft=60, vary=0.04)
        if i < 6:
            m.tube([(x + 0.17, -0.70, 1.125), (x + 0.17, -0.12, 1.125)], [0.08, 0.08], "plaster", colors[(i + 3) % 7], sides=9, soft=60, vary=0.04)
    for i, x in enumerate((-0.85, -0.05, 0.75)):
        color = colors[(2, 1, 0)[i]]
        sheet(m, lambda s, t, x=x: (x - 0.30 + 0.60 * s, 0.60 + 0.03 * math.sin(s * 11) * (0.3 + t), 2.18 - 1.2 * t), 6, 2, (color,))


def notice_board(m):
    for x in (-0.72, 0.72):
        m.box("wood", TIMBER, (0.12, 0.12, 2.05), move(x, 0), bevel=0.015)
    for i in range(5):
        m.box("wood", BOARDS, (1.36, 0.045, 0.19), move(0, 0, 0.80 + i * 0.195), bevel=0, vary=0.14)
    for s in (-1, 1):  # A small roof.
        m.box("wood", 0x6E4A2B, (1.90, 0.34, 0.035), move(0, s * 0.145, 2.03) @ turn(x=-s * 32), bevel=0.008)
    m.box("wood", TIMBER, (1.94, 0.07, 0.07), move(0, 0, 2.10), bevel=0)
    for i, (x, z, w, h, a, color) in enumerate(((-0.42, 1.30, 0.30, 0.38, 3, 0xE2D3B4), (0.02, 1.36, 0.26, 0.32, -4, 0xD9C59A), (0.42, 1.28, 0.32, 0.40, 2, 0xE8DCC2),
                                                (-0.18, 0.92, 0.34, 0.26, -2, 0xDCC9A0), (0.34, 0.90, 0.24, 0.28, 6, 0xE2D3B4))):
        with at(m, move(x, -0.026, z) @ turn(y=a)):
            m.box("plaster", color, (w, 0.008, h), bevel=0, vary=0.03)
            for j in range(3):  # Lines of writing.
                m.box("wood", 0x5A4632, (w * (0.72 if j < 2 else 0.45), 0.004, 0.018), move(-w * (0 if j < 2 else 0.13), -0.005, h * (0.70 - 0.2 * j)), bevel=0, corner=False)
            m.box("iron", BRASS, (0.025, 0.02, 0.025), move(0, -0.008, h - 0.05), bevel=0)


def sign_bracket(m, long=0.95):
    """On a wall at y = 0; the sign hangs from `hang`."""
    m.box("dark_iron", DARK_IRON, (0.07, 0.025, 0.56), move(0, -0.013, -0.42), bevel=0)
    m.beam((0, 0, 0), (0, -long, 0), 0.035, 0.035, DARK_IRON, material="dark_iron", bevel=0)
    curl = bent([(0, -0.02, -0.38), (0, -long * 0.30, -0.33), (0, -long * 0.58, -0.17), (0, -long * 0.74, -0.02)], 2)
    m.tube(curl, [0.014] * len(curl), "dark_iron", DARK_IRON, sides=4)
    m.tube(ring_path((0, -long * 0.22, -0.13), 0.10, 9, "x"), [0.011] * 10, "dark_iron", DARK_IRON, sides=4, caps=(False, False))
    m.blob("iron", BRASS, (0.035, 0.035, 0.035), move(0, -long, 0), soft=80)
    m.marks["hang"] = (0, -long * 0.55, -0.02)


def hang_board(m, outline, color, trim, thick=0.045):
    """A board that hangs by two chains; its top at z = -0.16."""
    top = max(z for _, z in outline)
    grown = [(x * 1.09, top - (top - z) * 1.05 + 0.02) for x, z in outline]
    m.prism(grown, thick * 0.8, "wood", trim, move(0, -thick * 0.4), bevel=0.0)
    m.prism(outline, thick, "paint", color, move(0, -thick / 2), bevel=0.0)
    for x in (-0.22, 0.22):
        m.tube([(x, 0, top), (x, 0, 0)], [0.012, 0.012], "dark_iron", DARK_IRON, sides=4, caps=(False, False))


def cut(m, outline, depth, material, color, place=Matrix.Identity(4), **options):
    """Like m.prism, for outlines with notches."""
    n = len(outline)
    points = [(x, y, z) for y in (0, depth) for x, z in outline]
    faces = []
    for t in tessellate_polygon([[Vector((x, z, 0)) for x, z in outline]]):
        a, b, c = (Vector(outline[i]) for i in t)
        t = t if (b - a).cross(c - a) > 0 else t[::-1]
        faces += [tuple(t), tuple(n + i for i in t[::-1])]
    faces += [((i + 1) % n, i, n + i, n + (i + 1) % n) for i in range(n)]
    m.mesh(points, faces, material, color, place=place, **options)


def through(m, outline, color, material="paint", thick=0.085):
    cut(m, outline, thick, material, color, move(0, -thick / 2))


ROUND = [(0.33 * math.cos(a), -0.52 + 0.33 * math.sin(a)) for a in [i * TAU / 14 for i in range(14)]]
SQUARE = [(-0.33, -0.86), (0.33, -0.86), (0.33, -0.20), (-0.33, -0.20)]
SHIELD = [(0, -0.98), (0.22, -0.80), (0.33, -0.55), (0.33, -0.20), (-0.33, -0.20), (-0.33, -0.55), (-0.22, -0.80)]
ARCHED = [(-0.33, -0.86), (0.33, -0.86), (0.33, -0.38), (0.22, -0.24), (0, -0.18), (-0.22, -0.24), (-0.33, -0.38)]


def sign(m, trade):
    """Hangs from its origin along X, readable from both sides."""
    cream, dark = 0xE2D3B4, 0x3E2817
    if trade == "smith":
        hang_board(m, SHIELD, 0x8A2F24, dark)
        through(m, [(-0.10, -0.76), (0.12, -0.76), (0.12, -0.71), (0.05, -0.66), (0.06, -0.58), (0.20, -0.52), (0.20, -0.44), (-0.10, -0.44), (-0.25, -0.49), (-0.10, -0.55), (-0.04, -0.60),
                    (-0.04, -0.66), (-0.10, -0.71)], IRON, "iron")
        with at(m, move(0.02, 0, -0.40) @ turn(y=24)):
            m.box("wood", 0xC79A5E, (0.028, 0.09, 0.20), move(0, 0, -0.02), bevel=0)
            m.box("iron", IRON, (0.14, 0.11, 0.065), move(0, 0, 0.12), bevel=0)
    elif trade == "tavern":
        hang_board(m, ARCHED, 0x3A6049, 0x8A5D36)
        through(m, [(-0.13, -0.76), (0.09, -0.76), (0.11, -0.42), (-0.15, -0.42)], 0xC98F3A)
        through(m, [(-0.17, -0.45), (0.13, -0.45), (0.15, -0.37), (0.07, -0.31), (-0.03, -0.34), (-0.12, -0.30), (-0.19, -0.36)], 0xEFE4CC, thick=0.11)
        for y in (-0.03, 0.03):
            m.tube([(0.09, y, -0.48), (0.21, y, -0.50), (0.21, y, -0.66), (0.09, y, -0.69)], [0.022] * 4, "paint", 0xC98F3A, sides=5)
    elif trade == "baker":
        hang_board(m, ROUND, cream, 0x8A5D36)
        path = [(-0.05, -0.70), (-0.17, -0.62), (-0.21, -0.48), (-0.12, -0.37), (0.0, -0.45), (0.08, -0.60), (0.15, -0.71)]
        for side in (-1, 1):  # A pretzel.
            loop = bent([(side * x, 0, z) for x, z in path], 2)
            m.tube(loop, [0.044] * len(loop), "paint", 0xB06F32, sides=6, soft=70)
        m.tube([(-0.05, 0, -0.70), (0.05, 0, -0.70)], [0.036, 0.036], "paint", 0xB06F32, sides=6)
    elif trade == "tailor":
        hang_board(m, SQUARE, 0x35546C, 0xB08A3E)
        for s in (-1, 1):
            with at(m, move(0, s * 0.006, -0.52) @ turn(y=s * 21)):
                m.prism([(-0.022, -0.02), (0.022, -0.02), (0.026, 0.10), (0.0, 0.29), (-0.026, 0.10)], 0.075, "iron", IRON, move(0, -0.0375))
                m.tube([(0, 0, -0.02), (0, 0, -0.12)], [0.020, 0.020], "iron", BRASS, sides=5)
                for y in (-0.028, 0.028):
                    m.tube(ring_path((0, y, -0.185), 0.066, 8, "y"), [0.019] * 9, "iron", BRASS, sides=5, caps=(False, False))
    elif trade == "alchemist":
        hang_board(m, SHIELD, 0x5C4468, 0xB08A3E)
        through(m, [(-0.17, -0.77), (0.17, -0.77), (0.19, -0.70), (0.055, -0.50), (0.055, -0.36), (-0.055, -0.36), (-0.055, -0.50), (-0.19, -0.70)], 0xBFD6D8)
        through(m, [(-0.155, -0.755), (0.155, -0.755), (0.165, -0.70), (0.10, -0.60), (-0.10, -0.60), (-0.165, -0.70)], 0x63B07A, thick=0.10)
        through(m, [(-0.075, -0.37), (0.075, -0.37), (0.075, -0.325), (-0.075, -0.325)], 0x8A5D36, thick=0.10)
    elif trade == "fishmonger":
        hang_board(m, ROUND, 0x4C7391, 0x5E3E26)
        for y in (-0.03, 0.03):
            fish(m, move(-0.02, y, -0.52), 0xC3CED2, 1.25)
    elif trade == "cobbler":
        hang_board(m, SQUARE, cream, 0x5E3E26)
        through(m, [(-0.16, -0.74), (0.20, -0.74), (0.21, -0.66), (0.10, -0.60), (0.01, -0.55), (0.0, -0.32), (-0.16, -0.32)], 0x7A4F30)
        through(m, [(-0.17, -0.77), (0.21, -0.77), (0.21, -0.735), (-0.17, -0.735)], dark, thick=0.095)
        through(m, [(-0.18, -0.38), (0.02, -0.38), (0.02, -0.31), (-0.18, -0.31)], 0x9C6F48, thick=0.10)
    elif trade == "harbour":
        hang_board(m, ROUND, 0xE2D3B4, 0x4C7391)
        through(m, [(-0.022, -0.74), (0.022, -0.74), (0.022, -0.36), (-0.022, -0.36)], 0x35546C)
        through(m, [(-0.11, -0.45), (0.11, -0.45), (0.11, -0.41), (-0.11, -0.41)], 0x35546C)
        for y in (-0.028, 0.028):
            arc = [(0.18 * math.sin(a), y, -0.55 - 0.18 * math.cos(a)) for a in [(-1 + i / 4) * 1.25 for i in range(9)]]
            m.tube(arc, [0.02] * 9, "paint", 0x35546C, sides=5)
            m.tube(ring_path((0, y, -0.325), 0.04, 7, "y"), [0.013] * 8, "paint", 0x35546C, sides=4, caps=(False, False))


def lantern_standing(m, x, y, z):
    """The lantern of the town on top of a post; z is its foot."""
    m.box("dark_iron", DARK_IRON, (0.24, 0.24, 0.045), move(x, y, z), bevel=0.008)
    m.box("glow", 0xFFFFFF, (0.18, 0.18, 0.30), move(x, y, z + 0.045), bevel=0, taper=(1.25, 1.25), corner=False)
    for a in (-1, 1):
        for b in (-1, 1):
            m.beam((x + a * 0.10, y + b * 0.10, z + 0.03), (x + a * 0.125, y + b * 0.125, z + 0.36), 0.026, 0.026, DARK_IRON, material="dark_iron", bevel=0)
    m.box("dark_iron", DARK_IRON, (0.31, 0.31, 0.04), move(x, y, z + 0.345), bevel=0.008)
    m.box("dark_iron", DARK_IRON, (0.33, 0.33, 0.16), move(x, y, z + 0.385), bevel=0, taper=(0.18, 0.18))
    m.blob("dark_iron", DARK_IRON, (0.035, 0.035, 0.05), move(x, y, z + 0.57), soft=80)
    return (x, y, z + 0.20)


def lamp_iron(m):
    """An iron post on a stone."""
    m.box("block", 0xA39A8B, (0.44, 0.44, 0.24), bevel=0.04)
    lathe(m, [(0.10, 0.24), (0.115, 0.34), (0.06, 0.46), (0.048, 1.4), (0.07, 1.44), (0.07, 1.50), (0.042, 1.54), (0.036, 2.42), (0.09, 2.48)], "dark_iron", DARK_IRON, 8, soft=40)
    m.tube([(-0.22, 0, 2.28), (0.22, 0, 2.28)], [0.016, 0.016], "dark_iron", DARK_IRON, sides=5)
    m.marks["lantern"] = lantern_standing(m, 0, 0, 2.48)


def lamp_double(m):
    """Timber, two lanterns; for squares."""
    m.box("block", 0xA39A8B, (0.52, 0.52, 0.26), bevel=0.04)
    m.box("wood", TIMBER, (0.19, 0.19, 2.86), move(0, 0, 0.2), bevel=0.02, taper=(0.85, 0.85))
    m.box("wood", TIMBER, (0.26, 0.26, 0.12), move(0, 0, 3.05), bevel=0, taper=(0.3, 0.3))
    m.box("wood", TIMBER, (1.56, 0.10, 0.12), move(0, 0, 2.70), bevel=0.015)
    for i, s in enumerate((-1, 1)):
        m.beam((s * 0.06, 0, 2.26), (s * 0.48, 0, 2.70), 0.08, 0.09, TIMBER, bevel=0)
        m.marks[f"lantern_{i + 1}"] = lantern_glass(m, s * 0.66, 0, 2.20)


def lamp_low(m):
    """Beside steps and garden gates: a lantern on a waist-high post."""
    m.box("wood", OLD_TIMBER, (0.15, 0.15, 1.12), bevel=0.015)
    m.box("wood", OLD_TIMBER, (0.30, 0.30, 0.05), move(0, 0, 1.12), bevel=0.01)
    m.marks["lantern"] = lantern_standing(m, 0, 0, 1.17)


def lantern_wall_iron(m):
    """The origin is where the bracket meets the wall."""
    m.box("dark_iron", DARK_IRON, (0.09, 0.025, 0.34), move(0, -0.013, -0.24), bevel=0)
    arm = bent([(0, -0.02, -0.16), (0, -0.16, 0.05), (0, -0.36, 0.09), (0, -0.44, 0.02)], 3)
    m.tube(arm, [0.017] * len(arm), "dark_iron", DARK_IRON, sides=5)
    m.marks["lantern"] = lantern_glass(m, 0, -0.44, -0.47)


def lantern_wall_wood(m):
    m.box("wood", TIMBER, (0.11, 0.09, 0.62), move(0, -0.045, -0.50), bevel=0.012)
    m.box("wood", TIMBER, (0.09, 0.62, 0.09), move(0, -0.31, 0.02), bevel=0.012)
    m.beam((0, -0.06, -0.36), (0, -0.40, 0.04), 0.065, 0.065, TIMBER, up=(1, 0, 0), bevel=0)
    m.marks["lantern"] = lantern_glass(m, 0, -0.50, -0.47)


def bench(m, back=False, color=BOARDS, stone_=False, w=1.6):
    if stone_:
        for s in (-1, 1):
            m.box("block", 0x9C9282, (0.20, 0.36, 0.38), move(s * w * 0.32, 0), bevel=0.03, vary=0.1)
        m.box("block", 0xB4A997, (w, 0.46, 0.11), move(0, 0, 0.38), bevel=0.03)
        return
    for s in (-1, 1):
        x = s * (w / 2 - 0.16)
        m.box("wood", TIMBER, (0.08, 0.36, 0.40), move(x, 0), bevel=0.012)
        if back:
            m.beam((x, 0.17, 0.30), (x, 0.27, 0.92), 0.07, 0.06, TIMBER, bevel=0)
    for i in range(3):
        m.box("wood", color, (w, 0.135, 0.045), move(0, -0.145 + 0.145 * i, 0.40), bevel=0.01, vary=0.12)
    if back:
        for y, z in ((0.185, 0.58), (0.215, 0.76)):
            m.box("wood", color, (w, 0.035, 0.13), move(0, y, z) @ turn(x=-9), bevel=0.01, vary=0.12)


def bench_log(m):
    log(m, (-0.42, 0.02, 0.115), (-0.42, 0.40, 0.115), 0.11)
    log(m, (0.42, 0.02, 0.115), (0.42, 0.40, 0.115), 0.11)
    m.points = [p - Vector((0, 0.2, 0)) for p in m.points]
    m.box("wood", LIGHT_WOOD, (1.5, 0.36, 0.13), move(0, 0, 0.21), bevel=0.025, wobble=0.01)


def stool(m, x=0.0, y=0.0, h=0.44, color=BOARDS):
    lathe(m, [(0.165, h - 0.045), (0.175, h - 0.01), (0.165, h), (0, h)], "wood", color, 10, move(x, y))
    m.mesh(ring(0.165, h - 0.045, 10), [tuple(range(9, -1, -1))], "wood", color, place=move(x, y))
    start = m.random.uniform(0, TAU)
    for i in range(3):
        a = start + i * TAU / 3
        m.beam((x + 0.17 * math.cos(a), y + 0.17 * math.sin(a), 0), (x + 0.09 * math.cos(a), y + 0.09 * math.sin(a), h - 0.04), 0.04, 0.04, TIMBER, bevel=0)


def mug(m, x, y, z):
    lathe(m, [(0.045, 0), (0.05, 0.11), (0.040, 0.11), (0, 0.09)], "wood", 0x9A6A40, 8, move(x, y, z), scale=0.5)
    m.tube([(x + 0.045, y, z + 0.09), (x + 0.085, y, z + 0.075), (x + 0.045, y, z + 0.03)], [0.009] * 3, "wood", 0x9A6A40, sides=4, corner=False)


def table_long(m):
    """A trestle table with a bench on both sides, 1.8 m long."""
    for i in range(4):
        m.box("wood", LIGHT_WOOD, (1.8, 0.185, 0.05), move(0, -0.285 + 0.19 * i, 0.72), bevel=0.01, vary=0.12)
    for s in (-1, 1):
        for t in (-1, 1):
            m.beam((s * 0.62, t * 0.34, 0), (s * 0.62, -t * 0.16, 0.72), 0.07, 0.07, TIMBER, up=(1, 0, 0), bevel=0)
    m.box("wood", TIMBER, (1.24, 0.05, 0.08), move(0, 0, 0.40), bevel=0)
    for t in (-1, 1):
        with at(m, move(0, t * 0.76)):
            m.box("wood", BOARDS, (1.7, 0.28, 0.05), move(0, 0, 0.41), bevel=0.012)
            for s in (-1, 1):
                m.box("wood", TIMBER, (0.07, 0.24, 0.41), move(s * 0.62, 0), bevel=0)
    mug(m, -0.42, -0.16, 0.77)
    mug(m, 0.30, 0.18, 0.77)
    with at(m, move(0.02, 0.03, 0.77)):
        jug(m, 0.26, 0.10, 0x8A5A38, "paint", 0xD2BD94)
    lathe(m, [(0.07, 0), (0.14, 0.025), (0.12, 0.022), (0, 0.012)], "wood", BOARDS, 10, move(0.55, -0.10, 0.77))
    loaf(m, move(0.55, -0.10, 0.785) @ turn(z=30), 0.22, 0.12)


def table_round(m):
    lathe(m, [(0.52, 0.68), (0.535, 0.71), (0.52, 0.74), (0, 0.74)], "wood", LIGHT_WOOD, 14)
    m.mesh(ring(0.52, 0.68, 14), [tuple(range(13, -1, -1))], "wood", TIMBER)
    cask(m, move(), 0.71, 10)
    for i, a in enumerate((0.4, 2.5, 4.5)):
        stool(m, 0.84 * math.cos(a), 0.84 * math.sin(a), 0.44)
    mug(m, 0.24, 0.10, 0.74)
    mug(m, -0.18, 0.20, 0.74)
    m.tube([(-0.05, -0.18, 0.74), (-0.05, -0.18, 0.86)], [0.028, 0.026], "plaster", 0xEFE4CC, sides=6)


def pump(m):
    """A street pump over a stone basin; water comes out at `water`."""
    m.box("block", 0x9C9282, (0.62, 0.62, 0.16), move(0, 0.20), bevel=0.03)
    m.box("wood", TIMBER, (0.28, 0.28, 1.36), move(0, 0.20, 0.14), bevel=0.02)
    m.box("wood", TIMBER, (0.36, 0.36, 0.06), move(0, 0.20, 1.50), bevel=0.01)
    m.box("wood", TIMBER, (0.36, 0.36, 0.17), move(0, 0.20, 1.56), bevel=0, taper=(0.1, 0.1))
    for z in (0.42, 1.18):
        m.box("dark_iron", DARK_IRON, (0.30, 0.30, 0.05), move(0, 0.20, z), bevel=0)
    spout = [(0, 0.08, 0.98), (0, -0.16, 0.98), (0, -0.25, 0.90)]
    m.tube(spout, [0.045, 0.040, 0.044], "dark_iron", DARK_IRON, sides=7)
    lever = bent([(0.14, 0.20, 1.34), (0.26, 0.16, 1.42), (0.30, 0.00, 1.16), (0.31, -0.10, 0.80)], 2)
    m.tube(lever, [0.020] * len(lever), "dark_iron", DARK_IRON, sides=5)
    for s in (-1, 1):
        stone(m, 0xA59B8A, (0.12, 0.66, 0.42), move(s * 0.37, -0.36), "", 0.025, vary=0.08)
        stone(m, 0xA59B8A, (0.63, 0.12, 0.42), move(0, -0.36 + s * 0.30), "", 0.025, vary=0.08)
    flat_water(m, -0.32, 0.32, -0.62, -0.10, 0.33)
    m.marks["water"] = (0, -0.26, 0.86)


def barrels(m, kind):
    if kind == "a":
        for x, y in ((0, 0), (0.74, 0.08), (0.34, 0.66)):
            cask(m, move(x, y) @ turn(z=x * 90), 1.0)
        cask(m, move(-0.26, -0.72, 0.0), 0.60, 9)
    elif kind == "stack":  # Lying on a rack, one on top.
        for y in (-0.28, 0.28):
            m.box("wood", TIMBER, (1.70, 0.12, 0.10), move(0, y), bevel=0.01)
        for x, z in ((-0.40, 0.44), (0.40, 0.44), (0.0, 1.05)):
            cask(m, move(x, 0.47, z) @ turn(x=90), 1.0)
        for x in (-0.78, 0.78):
            m.prism([(-0.09, 0), (0.09, 0), (0.0 + math.copysign(0.05, x), 0.16)], 0.70, "wood", TIMBER, move(x, -0.35, 0.10))
    else:  # One open with apples, one lying.
        staves(m, [(0.0, 0.275), (0.30, 0.345), (0.62, 0.345), (0.80, 0.32)], 0x9A6A40, sides=11, hoops=((0.13, 0.318), (0.66, 0.345)))
        heap(m, move(0, 0, 0.74), 0.27, 0.27, 0.05, "paint", 0x8A2F24, sides=9, rings=2)
        for i in range(12):
            a, q = i * 2.399963, 0.225 * math.sqrt((i + 0.4) / 12)
            m.blob("paint", APPLES[i % 3], (0.055, 0.055, 0.05), move(q * math.cos(a), q * math.sin(a), 0.84 - 0.05 * q / 0.225), soft=80)
        cask(m, move(0.95, 0.36, 0.352) @ turn(z=20) @ turn(x=90), 1.0)


def crates(m, kind):
    if kind == "a":
        box_of_boards(m, move(0, 0) @ turn(z=4), 0.80, 0.62, 0.52, open_=False, boards=3)
        box_of_boards(m, move(0.04, 0.02, 0.545) @ turn(z=-14), 0.58, 0.46, 0.36, 0xB48A58, open_=False)
        box_of_boards(m, move(0.76, -0.12) @ turn(z=24), 0.52, 0.44, 0.34, 0x9A7048, open_=False)
    elif kind == "open":
        for x, y, a, h in ((0, 0, 5, 0.30), (0.74, 0.12, -12, 0.30)):
            box_of_boards(m, move(x, y) @ turn(z=a), 0.62, 0.46, h)
        with at(m, move(0, 0) @ turn(z=5)):
            fruits(m, 0, 0, 0.21, 0.52, 0.38, 0.115, ORANGES, 4, 3)
        with at(m, move(0.74, 0.12) @ turn(z=-12)):
            for i in range(3):
                m.tube([(-0.18 + 0.18 * i, 0.02, 0.03), (-0.18 + 0.18 * i, 0.02, 0.26), (-0.18 + 0.18 * i, 0.02, 0.34), (-0.18 + 0.18 * i, 0.02, 0.43)], [0.062, 0.060, 0.024, 0.024], "paint",
                       (0x3A5A48, 0x5A3A28, 0x3A5A48)[i], sides=8)
            heap(m, move(0, 0, 0.12), 0.27, 0.19, 0.06, "thatch", STRAW, sides=8, rings=2)
        box_of_boards(m, move(0.30, -0.52, 0.02) @ turn(z=30), 0.60, 0.44, 0.05, 0xB48A58, boards=1)
    else:
        for x, y, z, a, s, c in ((0, 0, 0, 0, 0.72, LIGHT_WOOD), (0.80, 0.05, 0, 8, 0.72, 0x9A7048), (0.36, 0.04, 0.742, -6, 0.72, 0xB48A58), (0.10, -0.66, 0, 35, 0.46, 0xB48A58)):
            box_of_boards(m, move(x, y, z) @ turn(z=a), s, s * 0.9, s, c, open_=False, boards=3)


def sacks(m, kind):
    if kind == "a":
        for x, y, r, h, c in ((0, 0, 0.22, 0.56, 0xC9B187), (0.44, 0.10, 0.21, 0.52, 0xBDA57C), (0.20, -0.36, 0.19, 0.46, 0xD2BD94)):
            sack(m, move(x, y) @ turn(z=x * 200, y=m.random.uniform(-4, 4)), r, h, c, 9)
        sack(m, move(0.70, -0.32, 0.17) @ turn(z=30) @ turn(y=88) @ move(0, 0, -0.24), 0.18, 0.52, 0xC4AC80, 9)
    elif kind == "open":
        sack(m, move(0, 0), 0.22, 0.48, 0xC9B187, 10, ("thatch", (1.0, 0.92, 0.70)))
        sack(m, move(0.48, 0.05), 0.21, 0.44, 0xBDA57C, 10, ("dirt", (0.60, 0.38, 0.28)))
        sack(m, move(0.22, -0.42), 0.20, 0.40, 0xD2BD94, 10, ("paint", 0xD8C49A))
        m.tube([(0.0, -0.02, 0.36), (0.06, -0.10, 0.60)], [0.014, 0.014], "wood", BOARDS, sides=5)
    else:  # On a pallet, stacked.
        floor(m, -0.65, 0.65, -0.45, 0.45, 0.12, 6)
        for y in (-0.36, 0.36):
            m.box("wood", TIMBER, (1.30, 0.08, 0.085), move(0, y), bevel=0)
        for layer in range(3):
            for i in range(3 - layer):
                lies = move(-0.40 + 0.40 * i + 0.20 * layer, 0.32, 0.25 + 0.23 * layer) @ turn(x=90) @ Matrix.Diagonal((1.12, 0.72, 1, 1))
                m.tube([(0, 0, 0), (0, 0, 0.06), (0, 0, 0.32), (0, 0, 0.58), (0, 0, 0.64)], [0.08, 0.17, 0.19, 0.17, 0.08], "plaster", (0xC9B187, 0xBDA57C, 0xD2BD94)[(i + layer) % 3],
                       sides=8, place=lies, soft=75, wobble=0.04)


def firewood(m, w=1.6, rows=4, roof=False):
    """Split logs between two stakes, their ends to the front."""
    r = 0.105
    for row in range(rows):
        count = int(w / (2 * r)) - row % 2
        for i in range(count):
            x = -w / 2 + r + (i + 0.5 * (row % 2)) * 2 * r + 0.02
            z = r + row * r * 1.76
            y = m.random.uniform(-0.03, 0.03)
            log(m, (x, -0.24 + y, z), (x, 0.24 + y, z), r * m.random.uniform(0.88, 1.0), 6)
    top = rows * r * 1.76 + 0.12
    for s in (-1, 1):
        for y in (-0.16, 0.16):
            m.box("wood", OLD_TIMBER, (0.06, 0.06, top + (0.30 if roof else 0.04)), move(s * (w / 2 + 0.05), y), bevel=0)
    if roof:
        for y, z in ((-0.36, top + 0.10), (0.36, top + 0.24)):
            m.box("wood", OLD_TIMBER, (w + 0.24, 0.05, 0.06), move(0, y * 0.55, z + 0.02), bevel=0)
        for i in range(6):
            x = -w / 2 - 0.14 + (i + 0.5) * (w + 0.28) / 6
            m.beam((x, -0.46, top + 0.13), (x, 0.44, top + 0.33), (w + 0.28) / 6 - 0.012, 0.03, BOARDS, up=(1, 0, 0), bevel=0, vary=0.15)


def chopping_block(m):
    log(m, (0, 0, 0), (0, 0, 0.50), 0.27, 10)
    with at(m, move(0.05, 0.02, 0.47) @ turn(y=-52, z=20)):  # The axe.
        m.beam((0, 0, 0.02), (0, 0, 0.74), 0.035, 0.045, LIGHT_WOOD, bevel=0)
        m.prism([(-0.13, -0.02), (0.04, 0.0), (0.04, 0.09), (-0.13, 0.13)], 0.03, "iron", IRON, move(0, -0.015, -0.02) @ turn(y=0))
    for i, (x, y, a) in enumerate(((0.50, -0.18, 20), (0.42, 0.24, 80), (-0.44, -0.26, 130), (-0.20, -0.46, 10), (0.18, -0.50, 60))):
        with at(m, move(x, y, 0.0) @ turn(z=a)):  # Split halves.
            m.prism([(-0.085, 0.0), (0.085, 0.0), (0.05, 0.075), (-0.05, 0.075)], 0.38, "wood", 0xC9A878, move(0, -0.19), vary=0.12)


def ladder(m, h=2.8):
    """Leans to the back against a wall 0.55 m behind its feet."""
    top = 0.52
    for s in (-1, 1):
        m.beam((s * 0.23, 0, 0), (s * 0.19, top, h), 0.05, 0.07, OLD_TIMBER, bevel=0.008)
    count = round(h / 0.31)
    for i in range(1, count):
        t = i / count
        m.tube([(-0.235 + 0.04 * t, top * t, h * t), (0.235 - 0.04 * t, top * t, h * t)], [0.018, 0.018], "wood", BOARDS, sides=5)


def garment(m, x, y, top, kind, color):
    """Hangs from a line at height `top`; flat."""
    outlines = {
        "shirt": [(-0.20, 0), (-0.42, -0.30), (-0.32, -0.38), (-0.21, -0.24), (-0.23, -0.74), (0.23, -0.74), (0.21, -0.24), (0.32, -0.38), (0.42, -0.30), (0.20, 0), (0.07, -0.05), (-0.07, -0.05)],
        "trousers": [(-0.18, 0), (-0.22, -0.85), (-0.06, -0.85), (0.0, -0.32), (0.06, -0.85), (0.22, -0.85), (0.18, 0)],
        "sock": [(-0.05, 0), (-0.05, -0.24), (-0.17, -0.29), (-0.15, -0.35), (0.03, -0.35), (0.05, -0.24), (0.05, 0)]}
    outline = outlines[kind]
    cut(m, outline if _anti(outline) else outline[::-1], 0.024, "plaster", color, move(x, y - 0.012, top) @ turn(x=m.random.uniform(-7, 7)), vary=0.02)


def _anti(outline):
    return sum(a[0] * b[1] - b[0] * a[1] for a, b in zip(outline, outline[1:] + outline[:1])) > 0


def laundry(m, w=4.0, posts=True):
    """A line of washing along X; without posts from wall to wall."""
    z = 2.05 if posts else 0.0
    if posts:
        for s in (-1, 1):
            m.box("wood", OLD_TIMBER, (0.10, 0.10, 2.15), move(s * w / 2, 0), bevel=0.012)
            m.box("wood", OLD_TIMBER, (0.09, 0.62, 0.08), move(s * w / 2, 0, 1.98), bevel=0)
    line = hanging((-w / 2, 0, z), (w / 2, 0, z), 0.16, 13)
    m.tube(line, [0.010] * 13, "wood", ROPE, sides=4, caps=(False, False))
    drop = lambda x: z - 0.16 * (1 - (2 * x / w) ** 2)

    def cloth(x0, x1, long, colors, columns=5):
        sheet(m, lambda s, t: (x0 + (x1 - x0) * s, 0.045 * math.sin(s * 9 + x0 * 3) * t, drop(x0 + (x1 - x0) * s) - long * t), columns, 2, colors)
    f = w / 4
    cloth(-1.72 * f, -0.98 * f, 1.10, (0xE8DCC2,))
    garment(m, -0.52 * f, 0, drop(-0.52 * f), "shirt", 0x7FA0B4)
    cloth(-0.02 * f, 0.42 * f, 0.62, (RED, LINEN), 6)
    garment(m, 0.76 * f, 0, drop(0.76 * f), "trousers", 0x8A6E4A)
    garment(m, 1.24 * f, 0, drop(1.24 * f), "shirt", 0xE2D3B4)
    garment(m, 1.66 * f, 0, drop(1.62 * f), "sock", 0xA9553F)
    garment(m, 1.80 * f, 0, drop(1.76 * f), "sock", 0xA9553F)


def emblem(m, kind, x, y, z, size, color):
    """A plain figure on a banner, a little in front of and behind it."""
    if kind == "anchor":
        shapes = [[(-0.07, -0.5), (0.07, -0.5), (0.07, 0.42), (-0.07, 0.42)], [(-0.28, 0.16), (0.28, 0.16), (0.28, 0.28), (-0.28, 0.28)],
                  [(-0.48, -0.10), (-0.40, -0.38), (0.0, -0.58), (0.40, -0.38), (0.48, -0.10), (0.30, -0.28), (0.0, -0.42), (-0.30, -0.28)]]
    elif kind == "sun":
        shapes = [[((0.30 if i % 2 else 0.52) * math.cos(i * TAU / 16), (0.30 if i % 2 else 0.52) * math.sin(i * TAU / 16)) for i in range(16)]]
    else:  # Two waves.
        shapes = [[(-0.5, dz - 0.08), (-0.25, dz + 0.06), (0.0, dz - 0.08), (0.25, dz + 0.06), (0.5, dz - 0.08), (0.5, dz + 0.06), (0.25, dz + 0.20), (0.0, dz + 0.06), (-0.25, dz + 0.20), (-0.5, dz + 0.06)]
                  for dz in (-0.2, 0.12)]
    for shape in shapes:
        cut(m, [(x + a * size, z + b * size) for a, b in shape], 0.05, "plaster", color, move(0, y - 0.025), vary=0.0)


def banner(m, color, trim, kind, wall_=False):
    """On a pole of its own, or (origin at the top) on a wall."""
    if wall_:
        w, h, x0, z, y = 0.70, 1.65, -0.35, -0.02, -0.10
        m.tube([(-0.44, y, 0), (0.44, y, 0)], [0.022, 0.022], "wood", TIMBER, sides=6)
        for s in (-1, 1):
            m.beam((s * 0.40, 0, 0), (s * 0.40, y - 0.02, 0), 0.03, 0.03, DARK_IRON, material="dark_iron", bevel=0)
            m.blob("iron", BRASS, (0.035, 0.035, 0.035), move(s * 0.46, y, 0), soft=80)
    else:
        w, h, x0, z, y = 0.72, 1.85, 0.08, 3.42, 0.0
        m.box("block", 0xA39A8B, (0.40, 0.40, 0.20), bevel=0.03)
        m.tube([(0, 0, 0.1), (0, 0, 3.75)], [0.05, 0.036], "wood", TIMBER, sides=7)
        m.blob("iron", BRASS, (0.065, 0.065, 0.09), move(0, 0, 3.80), soft=80)
        m.tube([(-0.12, 0, z + 0.03), (0.88, 0, z + 0.03)], [0.022, 0.022], "wood", TIMBER, sides=6)
    points = lambda s, t: (x0 + w * s, y + 0.035 * math.sin(s * 7 + 1) * t, z - h * t + (0.26 * abs(2 * s - 1) if t > 0.99 else 0))  # Pointed below.
    sheet(m, points, 6, 4, (trim, color, color, color, color, trim))
    emblem(m, kind, x0 + w / 2, y + 0.008, z - h * 0.42, 0.42, trim)


def bunting(m, w=6.0, colors=(RED, LINEN, BLUE, OCHRE, GREEN), sag=0.55, lights=False):
    """Hangs from the origin to (w, 0, 0): turn and stretch it to the second hook."""
    count = 2 * round(w / 0.42) + 1
    line = hanging((0, 0, 0), (w, 0, 0), sag, count)
    m.tube(line, [0.010] * count, "wood", ROPE, sides=3, caps=(False, False))
    if lights:
        for k, i in enumerate(range(3, count - 1, 5)):
            p = line[i]
            color = colors[k % len(colors)]
            z = p.z - 0.10
            m.tube([(p.x, 0, p.z), (p.x, 0, z)], [0.008, 0.008], "wood", ROPE, sides=3, caps=(False, False))
            lathe(m, [(0.05, z - 0.24), (0.06, z - 0.22)], "plaster", color, 8, move(p.x, 0))
            lathe(m, [(0.06, z - 0.215), (0.105, z - 0.16), (0.105, z - 0.09), (0.06, z - 0.03)], "glow", 0xFFFFFF, 8, move(p.x, 0), corner=False)
            lathe(m, [(0.066, z - 0.03), (0.05, z), (0, z + 0.01)], "plaster", color, 8, move(p.x, 0))
            m.marks[f"lantern_{k + 1}"] = (p.x, 0, z - 0.12)
        return
    for k, i in enumerate(range(1, count - 1, 2)):
        a, b = line[i - 1].lerp(line[i], 0.35), line[i + 1].lerp(line[i], 0.35)
        tip = (a + b) / 2 - UP * 0.30 + Vector((0, m.random.uniform(-0.06, 0.06), 0))
        color = colors[k % len(colors)]
        m.mesh([a, tip, b], [(0, 1, 2)], "plaster", color, vary=0.03, corner=False)
        back = Vector((0, 0.004, 0))
        m.mesh([a + back, tip + back, b + back], [(2, 1, 0)], "plaster", color, vary=0.03, corner=False)


def maypole(m):
    """6.4 m, ribbons to a ring 4.4 m across."""
    lathe(m, [(0.62, 0), (0.62, 0.16), (0, 0.16)], "block", 0xA59B8A, 12, soft=30)
    lathe(m, [(0.34, 0.16), (0.32, 0.34), (0, 0.34)], "block", 0xB4A997, 12, soft=30)
    for i in range(12):
        z = 0.3 + 0.5 * i
        m.tube([(0, 0, z), (0, 0, z + 0.5)], [0.105 - 0.0035 * i, 0.105 - 0.0035 * (i + 1)], "paint", (RED, WHITEWASH)[i % 2], sides=9, caps=(False, i == 11), vary=0.03)
    m.blob("iron", BRASS, (0.13, 0.13, 0.16), move(0, 0, 6.42), detail=2, soft=80)
    m.tube(ring_path((0, 0, 5.62), 0.46, 14), [0.045] * 15, "wood", 0x6F7B45, sides=5, caps=(False, False))
    for i in range(12):  # The wreath.
        a = i * TAU / 12
        d = Vector((math.cos(a), math.sin(a), 0.1))
        for side in (1, -1):  # Lit on the inside as well.
            spray(m, ("rose_pink", "rose_cream", "petunia")[i % 3], Vector((0, 0, 5.62)) + Vector((d.x, d.y, 0)) * (0.46 + 0.03 * side), d * side + UP * (0.5 if i % 2 else 0.1), 0.44, both=False)
    for i in range(10):
        a = i * TAU / 10
        out, side = Vector((math.cos(a), math.sin(a), 0)), Vector((-math.sin(a), math.cos(a), 0))
        color = (RED, OCHRE, BLUE, LINEN, GREEN)[i % 5]

        def ribbon(s, t, out=out, side=side, i=i):
            r = 0.46 + 1.74 * t**1.5
            z = 5.58 - 4.45 * t + 0.35 * math.sin(math.pi * t) * -1
            return out * r + side * ((s - 0.5) * 0.09 + 0.10 * math.sin(t * 6 + i)) + UP * z
        sheet(m, ribbon, 1, 8, (color,), thick=0.005)


def statue(m):
    """A fisherman's wife with a lantern, looking out to sea."""
    m.box("block", 0x9C9282, (1.50, 1.50, 0.18), bevel=0.04)
    m.box("block", 0xA89D8B, (1.12, 1.12, 0.18), move(0, 0, 0.18), bevel=0.04)
    m.box("block", 0xB4A997, (0.80, 0.80, 0.86), move(0, 0, 0.36), bevel=0.03, taper=(0.92, 0.92))
    m.box("block", 0xBDB29E, (0.92, 0.92, 0.10), move(0, 0, 1.22), bevel=0.03)
    pale, z = 0xC4BAA6, 1.32
    folds = lambda i, k: 1 + (0.09 if k % 2 else -0.05) * (1 - i / 7)
    m.tube([(0, 0, z), (0, 0, z + 0.35), (0, 0.01, z + 0.80), (0, 0.02, z + 1.02), (0, 0.0, z + 1.30), (0, 0.0, z + 1.46), (0, 0, z + 1.54)],
           [0.36, 0.30, 0.215, 0.165, 0.215, 0.17, 0.075], "block", pale, sides=14, wobble=folds, soft=60, vary=0.0)
    m.blob("block", pale, (0.105, 0.115, 0.135), move(0, -0.01, z + 1.68), detail=2, soft=80)
    m.tube([(0, 0.05, z + 1.42), (0, 0.07, z + 1.62), (0, 0.045, z + 1.80), (0, -0.01, z + 1.86)], [0.19, 0.155, 0.13, 0.03], "block", 0xB7AC98, sides=9, soft=70, vary=0.0)
    m.tube([(0.17, 0.0, z + 1.38), (0.32, -0.10, z + 1.30), (0.38, -0.30, z + 1.60)], [0.075, 0.065, 0.045], "block", pale, sides=7, soft=70, vary=0.0)
    m.tube([(-0.17, 0.0, z + 1.38), (-0.27, -0.06, z + 1.10), (-0.12, -0.22, z + 0.98)], [0.075, 0.062, 0.045], "block", pale, sides=7, soft=70, vary=0.0)
    m.marks["lantern"] = lantern_glass(m, 0.38, -0.33, z + 1.16)
    m.box("iron", BRASS, (0.46, 0.02, 0.22), move(0, -0.387, 0.72) @ turn(x=-2), bevel=0)


def sundial(m):
    m.box("block", 0x9C9282, (0.52, 0.52, 0.12), bevel=0.03)
    lathe(m, [(0.20, 0.12), (0.12, 0.20), (0.10, 0.52), (0.13, 0.80), (0.20, 0.88)], "block", 0xB4A997, 10)
    lathe(m, [(0.20, 0.88), (0.27, 0.90), (0.27, 0.95), (0, 0.95)], "block", 0xBDB29E, 14, soft=35)
    lathe(m, [(0.22, 0.95), (0.21, 0.965), (0, 0.965)], "iron", BRASS, 14, soft=35)
    m.prism([(-0.13, 0.96), (0.13, 0.96), (0.13, 1.14)], 0.022, "iron", BRASS, move(0, -0.011) @ turn(z=90))
    for i in range(7):
        a = math.radians(180 + 30 * i)
        m.box("dark_iron", DARK_IRON, (0.05, 0.012, 0.006), move(0.17 * math.cos(a), 0.17 * math.sin(a), 0.965) @ turn(z=math.degrees(a)), bevel=0, corner=False)


def bird(m, x, y, z, angle, color=0x6C7C90, size=1.0):
    with at(m, move(x, y, z) @ turn(z=angle) @ Matrix.Diagonal((size, size, size, 1))):
        m.tube([(0, 0.17, 0.05), (0, 0.07, 0.065), (0, -0.02, 0.075), (0, -0.075, 0.12), (0, -0.10, 0.155), (0, -0.125, 0.16)], [0.012, 0.036, 0.052, 0.036, 0.032, 0.012], "paint", color,
               sides=6, soft=80, vary=0.06, corner=False)
        m.tube([(0, -0.12, 0.158), (0, -0.155, 0.150)], [0.012, 0.003], "paint", 0xD9A04A, sides=4, corner=False)


def bird_bath(m):
    m.box("block", 0x9C9282, (0.46, 0.46, 0.10), bevel=0.03)
    lathe(m, [(0.18, 0.10), (0.10, 0.18), (0.085, 0.45), (0.12, 0.66), (0.26, 0.74), (0.43, 0.82), (0.44, 0.88), (0.38, 0.88), (0.24, 0.80), (0, 0.79)], "block", 0xB4A997, 14)
    m.mesh(ring(0.375, 0.855, 14), [tuple(range(14))], "paint", WATER, corner=False)
    bird(m, 0.36, 0.12, 0.875, 200, 0x9C7A5A, 0.75)
    bird(m, -0.30, -0.26, 0.875, 40, 0x6C7C90, 0.75)


def pyramid_roof(m, half, z, h, color, sides=4):
    """Tiles or shingles on a square roof, with a step per row."""
    rows = 3
    for i in range(rows):
        a, b = half * (1 - i / rows), half * (1 - (i + 1) / rows)
        low, high = z + h * i / rows, z + h * (i + 1) / rows
        for k in range(sides):
            with at(m, turn(z=90 * k)):
                m.mesh([(-a - 0.02, -a - 0.02, low - 0.03), (a + 0.02, -a - 0.02, low - 0.03), (b, -b, high), (-b, -b, high)], [(0, 1, 2, 3)] if b > 0.001 else [(0, 1, 2)], "roof", color, vary=0.05)
                m.mesh([(-a - 0.02, -a - 0.02, low - 0.03), (a + 0.02, -a - 0.02, low - 0.03), (a - 0.03, -a + 0.03, low - 0.045), (-a + 0.03, -a + 0.03, low - 0.045)], [(3, 2, 1, 0)], "wood", TIMBER)


def dark_hole(m, x, y, z, r, angle=0.0):
    """A round opening on a board that faces -Y."""
    with at(m, move(x, y, z) @ turn(z=angle)):
        m.mesh([(r * math.cos(a), -0.004, r * math.sin(a)) for a in [i * TAU / 9 for i in range(9)]], [tuple(range(9))], "wood", 0x1E140D, corner=False)


def dovecote(m):
    m.box("wood", TIMBER, (0.20, 0.20, 2.25), bevel=0.02)
    for a in range(4):
        with at(m, turn(z=90 * a)):
            m.beam((0, -0.09, 1.75), (0, -0.46, 2.18), 0.08, 0.08, TIMBER, up=(1, 0, 0), bevel=0)
    m.box("wood", TIMBER, (1.16, 1.16, 0.06), move(0, 0, 2.20), bevel=0.01)
    m.box("wood", WHITEWASH, (0.86, 0.86, 0.94), move(0, 0, 2.26), bevel=0.01, vary=0.02)
    m.box("wood", TIMBER, (1.02, 1.02, 0.05), move(0, 0, 2.70), bevel=0)
    for a in range(4):
        with at(m, turn(z=90 * a)):
            for x in (-0.20, 0.20):
                for z in (2.42, 2.90):
                    dark_hole(m, x, -0.432, z, 0.085)
            m.box("wood", TIMBER, (0.07, 0.07, 0.94), move(0.41, -0.41, 2.26), bevel=0)
    pyramid_roof(m, 0.64, 3.20, 0.62, SLATE)
    m.blob("iron", BRASS, (0.05, 0.05, 0.08), move(0, 0, 3.86), soft=80)
    bird(m, 0.44, -0.46, 2.26, 30, 0xDAD5CC)
    bird(m, -0.30, -0.48, 2.75, -20, 0xDAD5CC)
    bird(m, 0.50, 0.20, 2.26, 80, 0x8C9BAD)


def skep(m, x, y, z, r=0.25):
    """A straw beehive: rolls laid on each other."""
    outline = []
    rows = 6
    for i in range(rows):
        a, b = i / rows * 1.45, (i + 0.5) / rows * 1.45
        outline += [(r * math.cos(a) ** 0.7 * 0.95, r * 1.75 * math.sin(a) * 0.95), (r * math.cos(b) ** 0.7 * 1.04, r * 1.75 * math.sin(b))]
    lathe(m, outline + [(0, r * 1.80)], "thatch", STRAW, 11, move(x, y, z), soft=30, scale=0.7)
    dark_hole(m, x, y - r * 1.0, z + 0.065, 0.045)


def beehives(m):
    for x in (-0.85, 0.85):
        m.box("wood", OLD_TIMBER, (0.10, 0.42, 0.42), move(x, 0), bevel=0)
    m.box("wood", BOARDS, (2.05, 0.60, 0.055), move(0, 0, 0.42), bevel=0.01)
    for x, r in ((-0.68, 0.25), (0.0, 0.27), (0.68, 0.24)):
        skep(m, x, 0.02, 0.475, r)


def beehive(m):
    m.box("block", 0xA59B8A, (0.62, 0.62, 0.30), bevel=0.04)
    skep(m, 0, 0, 0.30, 0.27)


def scarecrow(m):
    m.beam((0, 0.02, 0), (0.02, 0.02, 1.92), 0.07, 0.07, OLD_TIMBER, bevel=0)
    m.beam((-0.78, 0.0, 1.42), (0.78, 0.0, 1.48), 0.055, 0.055, OLD_TIMBER, bevel=0)
    coat = 0x4E5B6C
    m.tube([(0, 0, 0.66), (0, 0, 0.95), (0, 0, 1.30), (0, 0, 1.50), (0, 0, 1.55)], [0.27, 0.22, 0.225, 0.19, 0.08], "plaster", coat, sides=9, wobble=0.07, soft=60, caps=(True, True), vary=0.0)
    m.tube([(0, 0, 0.92), (0, 0, 0.98)], [0.235, 0.238], "wood", ROPE, sides=9, caps=(False, False))
    for s in (-1, 1):
        m.tube([(s * 0.12, 0, 1.44), (s * 0.40, 0, 1.42), (s * 0.62, 0, 1.40)], [0.10, 0.095, 0.115], "plaster", coat, sides=7, wobble=0.07, soft=60, vary=0.0)
        m.tube([(s * 0.58, 0, 1.43), (s * 0.72, 0, 1.42), (s * 0.86, 0, 1.40)], [0.05, 0.055, 0.10], "thatch", STRAW, sides=5, wobble=0.15, soft=30)
    m.box("plaster", 0xA9553F, (0.13, 0.02, 0.14), move(0.08, -0.215, 1.10) @ turn(y=8), bevel=0)
    m.blob("plaster", 0xC9B187, (0.145, 0.14, 0.165), move(0.01, 0, 1.72), detail=2, soft=80)
    for s in (-1, 1):
        dark_hole(m, 0.01 + s * 0.052, -0.137, 1.75, 0.020)
    m.box("wood", 0x3E2817, (0.10, 0.01, 0.014), move(0.01, -0.142, 1.655), bevel=0)
    lathe(m, [(0.29, 1.805), (0.29, 1.82), (0.15, 1.845), (0.12, 2.00), (0, 2.05)], "thatch", STRAW, 11, wobble=0.04, scale=0.7)
    m.mesh(ring(0.29, 1.805, 11), [tuple(range(10, -1, -1))], "thatch", STRAW)
    straws(m, 3, -0.35, 0.35, -0.3, 0.3)


def gable_box(m, w, d, z0, wall_, ridge, color, roof_color, over=0.10, material="wood"):
    """A small hut, gable to the front: floor at z0."""
    outline = [(-w / 2, z0), (w / 2, z0), (w / 2, z0 + wall_), (0, z0 + ridge), (-w / 2, z0 + wall_)]
    m.prism(outline, d, "wood", color, move(0, -d / 2), grain="z", vary=0.04)
    slope = math.atan2(ridge - wall_, w / 2)
    long = math.hypot(ridge - wall_, w / 2) + over
    for s in (-1, 1):
        for i in range(3):
            b = long / 3
            at_ = b * (i + 0.5)
            x, z = s * at_ * math.cos(slope), z0 + ridge + 0.03 - at_ * math.sin(slope)
            m.box(material, roof_color, (b + 0.05, d + 2 * over, 0.03), move(x, 0, z + 0.012 * (3 - i)) @ turn(y=s * (math.degrees(slope) - 4)), bevel=0, vary=0.14, grain="y")


def doghouse(m):
    gable_box(m, 0.86, 1.05, 0.06, 0.62, 0.98, BOARDS, 0x8A4A36)
    for s in (-1, 1):
        m.box("wood", TIMBER, (0.08, 1.05, 0.06), move(s * 0.34, 0), bevel=0)
    m.prism([(-0.20, 0.07), (0.20, 0.07), (0.20, 0.44), (0.12, 0.56), (-0.12, 0.56), (-0.20, 0.44)], 0.006, "wood", 0x1E140D, move(0, -0.530), corner=False)
    lathe(m, [(0.11, 0), (0.13, 0.07), (0.115, 0.07), (0.09, 0.03), (0, 0.03)], "block", 0x8C9BA0, 10, move(0.44, -0.86))
    m.beam((-0.22, -0.95, 0.03), (-0.05, -0.90, 0.03), 0.035, 0.035, 0xE2D3B4, bevel=0)


def chicken(m, x, y, angle, color, z=0.0):
    with at(m, move(x, y, z) @ turn(z=angle)):
        m.tube([(0, 0.20, 0.30), (0, 0.13, 0.24), (0, 0.0, 0.20), (0, -0.10, 0.23), (0, -0.15, 0.33), (0, -0.17, 0.38), (0, -0.20, 0.38)], [0.020, 0.075, 0.110, 0.085, 0.045, 0.045, 0.02], "paint", color, sides=7,
               soft=80, vary=0.05)
        m.box("paint", 0xC23B2C, (0.018, 0.075, 0.045), move(0, -0.17, 0.41), bevel=0, corner=False)
        m.tube([(0, -0.205, 0.38), (0, -0.25, 0.365)], [0.016, 0.003], "paint", 0xE0A83C, sides=4, corner=False)
        for s in (-1, 1):
            m.tube([(s * 0.04, 0, 0.12), (s * 0.04, -0.01, 0.0)], [0.011, 0.011], "paint", 0xE0A83C, sides=4, corner=False)


def chicken_coop(m):
    for x in (-0.55, 0.55):
        for y in (-0.42, 0.42):
            m.box("wood", TIMBER, (0.09, 0.09, 0.55), move(x, y), bevel=0)
    with at(m, turn(z=0)):
        gable_box(m, 1.30, 1.05, 0.50, 0.70, 1.12, 0xA07048, 0x7F6A4E)
    m.box("wood", 0x1E140D, (0.28, 0.012, 0.36), move(-0.24, -0.528, 0.56), bevel=0, corner=False)
    m.box("wood", TIMBER, (0.36, 0.03, 0.05), move(-0.24, -0.54, 0.92), bevel=0)
    m.box("wood", BOARDS, (0.30, 0.04, 0.30), move(0.30, -0.54, 0.72), bevel=0.008)
    plank(m, (-0.24, -1.42, 0.02), (-0.24, -0.52, 0.55), 0.28, 0.03, up=(1, 0, 0))
    for i in range(5):
        t = 0.16 + 0.17 * i
        m.box("wood", TIMBER, (0.28, 0.03, 0.02), move(-0.24, -1.42 + 0.90 * t, 0.035 + 0.53 * t), bevel=0)
    chicken(m, 0.42, -1.05, 30, 0xE6DAC4)
    chicken(m, 0.86, -0.62, 250, 0xA9643A)
    chicken(m, -0.24, -0.86, 170, 0xB9763A, 0.33)
    straws(m, 3, 0.1, 0.9, -1.3, -0.7, long=0.24)


def chickens(m):
    for x, y, a, c in ((0, 0, 20, 0xE6DAC4), (0.46, 0.22, 150, 0xA9643A), (0.10, 0.55, 260, 0x5A4636), (-0.42, 0.30, 80, 0xC98A4A)):
        chicken(m, x, y, a, c)


def hay_rick(m, r=1.15, h=2.5):
    """A round stack around a pole, with a cap of thatch."""
    outline = [(r * 0.86, 0), (r * 0.98, h * 0.18), (r * 1.08, h * 0.45), (r * 1.02, h * 0.56), (r * 0.66, h * 0.76), (r * 0.26, h * 0.93), (0.06, h * 0.97)]
    lathe(m, outline, "thatch", STRAW, 16, wobble=0.035, soft=70, repeat=5)
    m.tube([(0, 0, h * 0.9), (0.01, 0, h * 1.10)], [0.045, 0.03], "wood", OLD_TIMBER, sides=6)
    for z, q in ((h * 0.62, 0.93), (h * 0.80, 0.585)):
        m.tube([Vector((p.x, p.y, z + 0.03 * math.sin(k * 2))) for k, p in enumerate(ring_path((0, 0, z), r * q, 16))], [0.02] * 17, "wood", ROPE, sides=4, caps=(False, False))
    straws(m, 6, -r, r, -r * 1.2, -r * 0.8)


def hay_pile(m):
    """Loose hay with a fork in it."""
    hay(m, move(), 0.95, 0.75, 0.72, square=2.0, steep=1.7, rough=0.09)
    straws(m, 6, -1.0, 1.0, -0.95, -0.55)
    m.beam((0.18, -0.05, 0.45), (0.62, -0.40, 1.62), 0.035, 0.035, LIGHT_WOOD, bevel=0)


def hay_sheaves(m):
    """Five sheaves leaning on each other."""
    for i in range(5):
        a = i * TAU / 5
        foot, top = Vector((0.36 * math.cos(a), 0.36 * math.sin(a), 0)), Vector((0.10 * math.cos(a), 0.10 * math.sin(a), 1.15))
        d = top - foot
        m.tube([foot, foot + d * 0.52, foot + d * 0.62, foot + d], [0.17, 0.095, 0.095, 0.19], "thatch", STRAW, sides=7, wobble=0.10, soft=50, scale=0.9)
        m.tube([foot + d * 0.54, foot + d * 0.60], [0.106, 0.106], "wood", ROPE, sides=7, caps=(False, False))


def market_tools(m):
    """Rake, broom, spade and fork leaning at a wall 0.35 m behind."""
    for i, x in enumerate((-0.42, -0.14, 0.14, 0.42)):
        lean = 0.30 - 0.03 * i
        top = Vector((x + (0.03, -0.05, 0.02, -0.02)[i], lean, 1.52 - 0.05 * (i % 2)))
        foot = Vector((x, -0.02, 0.18))
        m.beam(foot, top, 0.032, 0.032, LIGHT_WOOD, bevel=0, vary=0.12)
        if i == 0:
            m.box("wood", BOARDS, (0.36, 0.04, 0.04), move(x, -0.03, 0.15), bevel=0)
            for k in range(7):
                m.box("wood", BOARDS, (0.016, 0.016, 0.16), move(x - 0.156 + 0.052 * k, -0.04, 0.0), bevel=0)
        elif i == 1:
            m.tube([(x, -0.03, 0.0), (x, -0.015, 0.22), (x, 0.0, 0.32)], [0.11, 0.06, 0.03], "thatch", STRAW, sides=8, scale=0.7)
        elif i == 2:
            m.box("iron", IRON, (0.19, 0.02, 0.27), move(x, -0.035, 0.0), bevel=0)
        else:
            m.box("iron", IRON, (0.18, 0.025, 0.03), move(x, -0.03, 0.22), bevel=0)
            for k in range(3):
                m.box("iron", IRON, (0.018, 0.018, 0.23), move(x - 0.08 + 0.08 * k, -0.035, 0.0), bevel=0)


def forge_yard(m):
    """An anvil on its block, a hammer and a bucket."""
    log(m, (0, 0, 0), (0, 0, 0.50), 0.25, 9)
    cut(m, [(-0.13, 0.50), (0.15, 0.50), (0.15, 0.54), (0.07, 0.59), (0.08, 0.67), (0.22, 0.71), (0.22, 0.80), (-0.14, 0.80), (-0.36, 0.755), (-0.14, 0.70), (-0.05, 0.66), (-0.05, 0.59), (-0.13, 0.54)],
            0.15, "iron", IRON, move(0, -0.075))
    with at(m, move(0.02, -0.02, 0.825) @ turn(z=35)):
        m.beam((0, 0, 0), (0.34, 0, 0.012), 0.03, 0.03, LIGHT_WOOD, bevel=0)
        m.box("iron", IRON, (0.065, 0.15, 0.065), move(-0.01, 0, -0.03), bevel=0)
    bucket(m, move(0.55, 0.15))
    m.mesh([(0.55 + x, 0.15 + y, z) for x, y, z in ring(0.137, 0.235, 10)], [tuple(range(10))], "paint", WATER, corner=False)


def cat(m):
    """Sitting; for window sills, walls and barrels."""
    color = 0x8C6A4A
    m.tube([(0, 0.05, 0), (0, 0.035, 0.09), (0, 0.0, 0.20), (0, -0.03, 0.26)], [0.10, 0.10, 0.07, 0.045], "paint", color, sides=8, soft=80, vary=0.0)
    m.blob("paint", color, (0.062, 0.06, 0.055), move(0, -0.05, 0.31), detail=2, soft=80, vary=0.0)
    for s in (-1, 1):
        m.tube([(s * 0.036, -0.04, 0.345), (s * 0.042, -0.04, 0.40)], [0.024, 0.003], "paint", color, sides=4, vary=0.0)
        m.tube([(s * 0.035, -0.05, 0.16), (s * 0.035, -0.075, 0.0)], [0.026, 0.024], "paint", color, sides=5, vary=0.0)
    tail = bent([(0.06, 0.10, 0.03), (0.16, 0.05, 0.025), (0.15, -0.07, 0.025)], 3)
    m.tube(tail, [0.022] * len(tail), "paint", color, sides=5, vary=0.0)


for name, draw in (("fish", stall_fish), ("vegetables", stall_vegetables), ("baker", stall_baker), ("cloth", stall_cloth)):
    add("stall_" + name, "market", draw, blocks=[(-1.45, -0.80, 1.45, 0.75)], limit=3000, sway=STILL if name == "vegetables" else None)
add("notice_board", "market", notice_board, blocks=[(-0.80, -0.10, 0.80, 0.10)])
add("sign_bracket", "market", sign_bracket, mount="wall", note="arm to the front; a sign_* belongs at `hang`, turned by 90 degrees")
for trade in ("smith", "tavern", "baker", "tailor", "alchemist", "fishmonger", "cobbler", "harbour"):
    add("sign_" + trade, "market", sign, trade, mount="hung", note="0.7 m wide along X, readable from both sides")
add("lamp_iron", "market", lamp_iron, blocks=0.24)
add("lamp_double", "market", lamp_double, blocks=0.28)
add("lamp_low", "market", lamp_low, blocks=0.16)
add("wall_lantern_iron", "market", lantern_wall_iron, mount="wall", note="hangs 0.7 m below its origin; origin 2.7 m above the street")
add("wall_lantern_wood", "market", lantern_wall_wood, mount="wall", note="hangs 0.7 m below its origin; origin 2.7 m above the street")
add("bench", "market", bench, blocks="all")
add("bench_back", "market", bench, True, GREEN, blocks="all")
add("bench_stone", "market", bench, stone_=True, w=1.5, blocks="all")
add("bench_log", "market", bench_log, blocks="all")
add("stool", "market", stool)
add("table_long", "market", table_long, blocks="all", limit=1200)
add("table_round", "market", table_round, blocks=0.55, limit=1300)
add("pump", "market", pump, blocks="all")
for kind in ("a", "stack", "open"):
    add("barrels_" + kind, "market", barrels, kind, blocks="all", limit=1400)
    add("crates_" + {"stack": "tall"}.get(kind, kind), "market", crates, {"stack": "tall"}.get(kind, kind), blocks="all", limit=1200)
    add("sacks_" + kind, "market", sacks, kind, blocks="all")
add("firewood", "market", firewood, blocks="all", limit=1400)
add("firewood_roofed", "market", firewood, 2.0, 5, True, blocks="all", limit=2200)
add("firewood_low", "market", firewood, 1.1, 2, blocks="all")
add("chopping_block", "market", chopping_block, blocks=0.28)
add("ladder", "market", ladder, blocks=None, note="leans to the back on a wall 0.55 m behind its origin")
add("laundry", "market", laundry, blocks=[(-2.06, -0.06, -1.94, 0.06), (1.94, -0.06, 2.06, 0.06)])
add("laundry_line", "market", laundry, 5.0, False, mount="hung", note="between two walls 5 m apart, centre at the origin")
for name, color, trim, kind in (("red", RED, 0xE2C27A, "sun"), ("blue", 0x3F6788, LINEN, "anchor"), ("green", GREEN, LINEN, "waves")):
    add("banner_" + name, "market", banner, color, trim, kind, blocks=0.22)
    add("wall_banner_" + name, "market", banner, color, trim, kind, True, mount="wall", note="0.7 x 1.65 m, hangs down from its origin")
add("bunting", "market", bunting, mount="hung", note="from its origin 6 m along +X; sags 0.55 m")
add("bunting_short", "market", bunting, 4.0, sag=0.35, mount="hung", note="from its origin 4 m along +X; sags 0.35 m")
add("bunting_lanterns", "market", bunting, 6.0, lights=True, mount="hung", note="paper lanterns; from its origin 6 m along +X", limit=1000)
add("maypole", "market", maypole, blocks=0.62, limit=1500, sway=STILL)
add("statue", "market", statue, blocks=[(-0.75, -0.75, 0.75, 0.75)], limit=1500)
add("sundial", "market", sundial, blocks=0.28)
add("bird_bath", "market", bird_bath, blocks=0.40)
add("dovecote", "market", dovecote, blocks=0.16, limit=1000)
add("beehives", "market", beehives, blocks="all", limit=900)
add("beehive", "market", beehive, blocks=0.32)
add("scarecrow", "market", scarecrow, blocks=0.15)
add("doghouse", "market", doghouse, blocks=[(-0.45, -0.55, 0.45, 0.55)])
add("chicken_coop", "market", chicken_coop, blocks=[(-0.70, -0.60, 0.70, 0.60)], limit=1100)
add("chickens", "market", chickens)
add("hay_rick", "market", hay_rick, blocks=1.1)
add("hay_rick_small", "market", hay_rick, 0.80, 1.7, blocks=0.78)
add("hay_pile", "market", hay_pile, blocks=0.7)
add("hay_sheaves", "market", hay_sheaves, blocks=0.42)
add("garden_tools", "market", market_tools, note="leans to the back on a wall 0.3 m behind its origin")
add("anvil", "market", forge_yard, blocks=0.28)
add("cat", "market", cat, limit=400)


# --- harbour -----------------------------------------------------------------

def boat_trailer(m):
    """Two wheels, a drawbar and two cradles; the `boat` of the shore fits, its
    origin at the mark `boat`."""
    r = 0.42
    for s in (-1, 1):
        wheel(m, move(s * 0.96, 0.15, r) @ turn(y=90), r, sides=14, width=0.08)
        m.beam((s * 0.42, 1.45, 0.50), (s * 0.30, -1.35, 0.46), 0.08, 0.09, OLD_TIMBER)
    m.box("wood", TIMBER, (1.86, 0.12, 0.12), move(0, 0.15, r - 0.06), bevel=0.01)
    for y, w in ((-1.05, 0.74), (0.15, 1.24), (1.20, 1.12)):
        m.box("wood", TIMBER, (w + 0.10, 0.11, 0.10), move(0, y, 0.50), bevel=0.01)
        for s in (-1, 1):
            m.beam((s * w * 0.30, y, 0.58), (s * w * 0.52, y, 0.86), 0.09, 0.07, TIMBER, up=(0, 1, 0), bevel=0)
    m.beam((-0.28, -1.30, 0.46), (0, -2.55, 0.08), 0.08, 0.08, OLD_TIMBER)
    m.beam((0.28, -1.30, 0.46), (0, -2.55, 0.08), 0.08, 0.08, OLD_TIMBER)
    m.box("wood", TIMBER, (0.62, 0.07, 0.07), move(0, -2.48, 0.05), bevel=0)
    coil(m, 0.0, 0.70, 0.52, 0.16, 2, 0.022, layers=1)
    m.marks["boat"] = (0, 0, 0.82)


def gear_rack(m):
    """Oars, a net and floats on a rack 2.2 m long."""
    for x in (-1.0, 1.0):
        for y in (-0.36, 0.36):
            m.beam((x, y, 0), (x, y * 0.1, 1.85), 0.075, 0.075, OLD_TIMBER, up=(1, 0, 0), bevel=0)
        m.box("wood", OLD_TIMBER, (0.05, 0.56, 0.07), move(x, 0, 0.50), bevel=0)
    m.box("wood", GREY_WOOD, (2.30, 0.07, 0.08), move(0, 0, 1.76), bevel=0)
    m.box("wood", GREY_WOOD, (2.20, 0.06, 0.06), move(0, -0.29, 0.55), bevel=0)
    oar(m, (-0.72, -0.12, 2.12), (-0.86, -0.56, 0.02), BLUE)
    oar(m, (-0.50, -0.12, 2.06), (-0.55, -0.60, 0.02), BLUE)
    oar(m, (-0.28, -0.11, 2.16), (-0.24, -0.58, 0.02), RED)
    top = 1.80
    shape = lambda s, t: Vector((0.02 + 0.86 * s, -0.06 - 0.30 * t + 0.035 * math.sin(s * 13), top - 1.25 * t * (1 - 0.18 * math.sin(s * 7) ** 2)))
    nx, ny = 6, 3
    points = [shape(i / nx, j / ny) for j in range(ny + 1) for i in range(nx + 1)]
    n = nx + 1
    front = [(j * n + i, (j + 1) * n + i, (j + 1) * n + i + 1, j * n + i + 1) for j in range(ny) for i in range(nx)]
    uv = lambda k: ((k % n) / nx * 1.0, 1 - (k // n) / ny * 1.35)
    for faces, shift in ((front, 0), ([(f[0], *f[:0:-1]) for f in front], 0.006)):
        m.mesh([p + Vector((0, shift, 0)) for p in points], faces, "net", uvs=[uv(k) for f in faces for k in f], vary=0.0, corner=False,
               normals=lambda p, s=shift: Vector((0, -1 if not s else 1, 0.45)))
    for i in range(1, 6):
        cork(m, *(shape(i / 6, 1.0) + Vector((0, -0.03, 0))), size=0.055)
    for x, y, c in ((0.55, 0.16, 0xB5603F), (0.72, 0.10, 0xD9A24A), (0.66, 0.26, 0xB5603F)):
        cork(m, x, y, 0.07, c, 0.09)
    wraps(m, 1.0, 0.0, 1.50, 0.075, 3, 0.02)


def anchor(m, leaning=False):
    """Old iron. Lying, its shank along X, or leaning to the back."""
    place = move(0, 0, 0.10) @ turn(z=10) @ turn(x=0) if not leaning else move(0, -0.22, 0.085) @ turn(x=-18 + 90) @ turn(z=0)
    with at(m, place):
        # In its own plane X-Y the crown is at the origin, the shank along +Y.
        rust = 0xD2C8BE
        m.tube([(0, 0, 0), (0, 1.40, 0)], [0.050, 0.036], "iron", rust, sides=6)
        arms = [(0.52 * math.sin(a), 0.52 - 0.52 * math.cos(a), 0) for a in [(-1 + i / 5) * 1.25 for i in range(11)]]
        m.tube(arms, [0.022, 0.03, 0.036, 0.042, 0.05, 0.055, 0.05, 0.042, 0.036, 0.03, 0.022], "iron", rust, sides=6)
        for s in (-1, 1):
            tip = Vector((s * 0.50, 0.33, 0))
            for lift, flip in ((0.018, False), (-0.018, True)):
                pts = [tip + Vector((s * 0.03, 0.10, lift)), tip + Vector((-s * 0.14, -0.02, lift)), tip + Vector((s * 0.06, -0.12, lift))]
                m.mesh(pts, [(0, 1, 2) if (s > 0) != flip else (2, 1, 0)], "iron", rust, corner=False)
            m.prism([(0.10, 0.12), (-0.13, 0.0), (0.06, -0.14)] if s > 0 else [(-0.06, -0.14), (0.13, 0.0), (-0.10, 0.12)], 0.034, "iron", rust, move(tip.x, tip.y, 0.017) @ turn(x=-90) @ Matrix.Diagonal((1, 1, -1, 1)))
        m.box("wood", OLD_TIMBER, (0.10, 0.10, 0.92), move(0, 1.22, -0.46) if leaning else move(-0.46, 1.22, 0) @ turn(y=90), bevel=0.015)
        m.tube(ring_path((0, 1.47, 0), 0.085, 9, "z" if leaning else "x"), [0.018] * 10, "iron", rust, sides=5, caps=(False, False))
    if not leaning:
        coil(m, 0.62, 0.85, 0, 0.24, 3, 0.026, layers=2)


def bollard_iron(m, x=0.0):
    """A mooring bollard, 0.65 m."""
    lathe(m, [(0.24, 0), (0.24, 0.05), (0.14, 0.09), (0.115, 0.36), (0.13, 0.48), (0.20, 0.54), (0.20, 0.60), (0.12, 0.66), (0, 0.67)], "dark_iron", DARK_IRON, 12, move(x), soft=40)


def bollard_rope(m):
    bollard_iron(m)
    wraps(m, 0, 0, 0.14, 0.122, 4, 0.028)
    end = bent([(0.13, -0.08, 0.20), (0.24, -0.20, 0.06), (0.40, -0.34, 0.03), (0.52, -0.22, 0.03), (0.72, -0.30, 0.03)], 3)
    m.tube(end, [0.026] * len(end), "wood", ROPE, sides=5)


def bollard_wood(m, group=False):
    m.sinks = True
    for x, y, r, h in ((0, 0, 0.14, 0.92), (0.27, 0.10, 0.12, 0.74), (0.06, 0.28, 0.12, 0.60)) if group else ((0, 0, 0.13, 0.82),):
        m.tube([(x, y, -DEEP), (x, y, h - 0.06), (x, y, h)], [r, r * 0.96, r * 0.66], "wood", GREY_WOOD, sides=9, wobble=0.03, vary=0.12)
        m.tube([(x, y, h - 0.17), (x, y, h - 0.12)], [r * 1.05, r * 1.05], "iron", IRON, sides=9, caps=(False, False))
    if group:
        rope(m, [(0.12 + 0.31 * math.cos(a), 0.11 + 0.31 * math.sin(a) * 0.98, 0.42 + 0.01 * math.cos(3 * a)) for a in [i * TAU / 12 for i in range(13)]], 0.028, caps=(False, False))
    else:
        wraps(m, 0, 0, 0.38, 0.125, 2, 0.026)


def bollard_stone(m, x=0.0):
    m.tube([(x, 0, -DEEP), (x, 0, 0.55), (x, 0, 0.66), (x, 0, 0.72)], [0.17, 0.145, 0.12, 0.05], "block", 0xAFA492, sides=10, soft=50, vary=0.08)
    m.box("dark_iron", DARK_IRON, (0.36, 0.05, 0.05), move(x, 0, 0.48), bevel=0)


def chain(m, a, b, sag, links, r=0.055):
    points = hanging(a, b, sag, links + 1)
    for i in range(links):
        p, q = points[i], points[i + 1]
        d = (q - p).normalized()
        up = Vector((0, 1, 0)) if i % 2 else d.cross(Vector((0, 1, 0)))
        middle, half = (p + q) / 2, (q - p).length / 2 + r * 0.38
        path = [middle + d * half * c + up * r * s for c, s in ((-1, 0.0), (-0.55, 0.9), (0.55, 0.9), (1, 0.0), (0.55, -0.9), (-0.55, -0.9), (-1, 0.0))]
        m.tube(path, [0.013] * 7, "dark_iron", DARK_IRON, sides=3, caps=(False, False), corner=False)


def bollard_chain(m):
    """2 m of a chain fence along the quay: a stone at x = 0, the chain to x = 2."""
    m.sinks = True
    bollard_stone(m)
    chain(m, (0.17, 0, 0.505), (1.83, 0, 0.505), 0.16, 16)


def bollard_stone_alone(m):
    m.sinks = True
    bollard_stone(m)


def lobster_pot(m, place):
    """A half-round cage of laths with net."""
    with at(m, place):
        w, r = 0.72, 0.21
        floor(m, -w / 2, w / 2, -r, r, 0.035, 3, GREY_WOOD, along="x")
        arch = [(r * math.cos(a), 0.03 + r * 1.05 * math.sin(a)) for a in [i * math.pi / 6 for i in range(7)]]
        for x in (-w / 2 + 0.02, 0, w / 2 - 0.02):
            m.tube([(x, y, z) for y, z in arch], [0.014] * 7, "wood", BOARDS, sides=4)
        for i in (1, 3, 5):
            y, z = arch[i]
            m.box("wood", GREY_WOOD, (w, 0.03, 0.014), move(0, y * 1.05, z * 1.04) @ turn(x=-(90 - 30 * i)), bevel=0, vary=0.15)
        for grow_, flip in ((1.0, False), (0.96, True)):
            points = [(x, y * grow_, z * grow_) for x in (-w / 2, w / 2) for y, z in arch]
            faces = [(i, 7 + i, 8 + i, i + 1) for i in range(6)]
            uvs = [(points[k][0] * 1.3, (k % 7) * 0.14) for f in faces for k in (f[::-1] if flip else f)]
            m.mesh(points, [f[::-1] if flip else f for f in faces], "net", uvs=uvs, corner=False, vary=0.0)
            for s in (-1, 1):
                end = [(s * w / 2, y * grow_, z * grow_) for y, z in arch]
                f = tuple(range(7)) if (s > 0) != flip else tuple(range(6, -1, -1))
                m.mesh(end, [f], "net", uvs=[(end[k][1] * 1.3, end[k][2] * 1.3) for k in f], corner=False, vary=0.0)


def lobster_pots(m, one=False):
    lobster_pot(m, move() @ turn(z=6))
    if not one:
        lobster_pot(m, move(0.02, 0.50) @ turn(z=-4))
        lobster_pot(m, move(0.05, 0.24, 0.235) @ turn(z=12))
        coil(m, 0.72, 0.05, 0, 0.17, 3, 0.020, layers=1)
        cork(m, 0.62, -0.30, 0.06, 0xB5402F, 0.085)
        cork(m, 0.80, -0.24, 0.06, 0xE2D3B4, 0.075)


def fish_rack(m):
    """Fish drying on poles, 2.4 m long."""
    for x in (-1.1, 1.1):
        for s in (-1, 1):
            m.beam((x, s * 0.48, 0), (x, -s * 0.10, 1.95), 0.07, 0.07, OLD_TIMBER, up=(1, 0, 0), bevel=0)
    for y, z in ((0, 1.72), (-0.27, 1.02), (0.27, 1.02)):
        m.tube([(-1.28, y, z), (1.28, y, z)], [0.028, 0.026], "wood", GREY_WOOD, sides=6)
        for i in range(8 if z > 1.5 else 7):
            x = -0.92 + i * (0.262 if z > 1.5 else 0.30) + m.random.uniform(-0.03, 0.03)
            fish(m, move(x, y, z - 0.23) @ turn(z=m.random.uniform(-30, 30)) @ turn(y=90), (0xB59A78, 0xA98F6E, 0xC2AC8C)[i % 3], 1.15)


def harbour_goods(m):
    """What stands on a quay: crates, a cask, rope and a net."""
    box_of_boards(m, move(0, 0.10) @ turn(z=5), 0.86, 0.70, 0.58, 0x9A8060, open_=False, boards=3)
    box_of_boards(m, move(0.02, 0.10, 0.605) @ turn(z=-10), 0.60, 0.46, 0.28, LIGHT_WOOD)
    with at(m, move(0.02, 0.10, 0.62) @ turn(z=-10)):
        for i in range(6):
            fish(m, move(0.02 * (-1) ** i, -0.15 + 0.06 * i, 0.20 + 0.03 * (i % 2)) @ turn(z=180 * (i % 2) + m.random.uniform(-10, 10)), (0x8FA3AE, 0xA9B4B8)[i % 2], 1.1)
    cask(m, move(0.86, 0.22), 0.95)
    coil(m, 0.62, -0.42, 0, 0.23, 3, 0.028, layers=2)
    net_heap(m, move(-0.42, -0.58), 0.34, 0.24)


def crane(m):
    """A small hand crane for the quay, 3.6 m; its load hangs at `hook`."""
    m.box("wood", TIMBER, (1.30, 0.22, 0.18), bevel=0.02)
    m.box("wood", TIMBER, (0.22, 1.30, 0.18), move(0, 0, 0.0), bevel=0.02)
    m.box("wood", TIMBER, (0.26, 0.26, 3.10), move(0, 0, 0.1), bevel=0.025)
    for a in range(4):
        with at(m, turn(z=90 * a)):
            m.beam((0.56, 0, 0.14), (0.10, 0, 0.92), 0.10, 0.10, TIMBER, up=(0, 1, 0), bevel=0)
    m.beam((0, 0.60, 2.72), (0, -1.75, 3.42), 0.17, 0.17, OLD_TIMBER)
    m.beam((0, -0.08, 1.75), (0, -1.05, 3.16), 0.13, 0.13, OLD_TIMBER)
    with at(m, move(0, -1.68, 3.26) @ turn(y=90)):
        lathe(m, [(0.13, -0.045), (0.09, -0.02), (0.09, 0.02), (0.13, 0.045)], "wood", LIGHT_WOOD, 12)
        for s in (-1, 1):
            m.mesh(ring(0.13, s * 0.045, 12), [tuple(range(12)) if s > 0 else tuple(range(11, -1, -1))], "wood", LIGHT_WOOD)
    m.tube([(-0.30, 0.24, 1.25), (0.42, 0.24, 1.25)], [0.10, 0.10], "wood", BOARDS, sides=9)  # The windlass.
    m.tube([(-0.16, 0.24, 1.25), (0.16, 0.24, 1.25)], [0.13, 0.13], "wood", ROPE, sides=9, scale=0.5)
    for s in (-1, 1):
        m.box("wood", TIMBER, (0.07, 0.40, 0.14), move(s * 0.23, 0.20, 1.18), bevel=0)
    m.tube([(0.42, 0.24, 1.25), (0.46, 0.24, 1.25), (0.46, 0.02, 1.02), (0.62, 0.02, 1.02)], [0.02] * 4, "iron", IRON, sides=5)
    m.tube([(0, 0.13, 1.28), (0, 0.42, 2.84), (0, -1.62, 3.44), (0, -1.79, 3.36), (0, -1.81, 3.2), (0, -1.81, 1.50)], [0.016] * 6, "wood", ROPE, sides=4)
    hook = [(0, -1.81, 1.50), (0, -1.81, 1.40), (0, -1.74, 1.30), (0, -1.81, 1.22), (0, -1.89, 1.29)]
    m.tube(hook, [0.028, 0.024, 0.024, 0.022, 0.012], "iron", IRON, sides=6, soft=70)
    m.marks["hook"] = (0, -1.81, 1.22)


def buoys(m):
    """Painted floats on a rope."""
    for x, y, r, c in ((0, 0, 0.21, RED), (0.42, 0.14, 0.18, 0xE2D3B4), (0.24, -0.32, 0.17, OCHRE)):
        with at(m, move(x, y, r * 0.98) @ turn(x=m.random.uniform(-40, 40), y=m.random.uniform(30, 70))):
            lathe(m, [(0, -r), (r * 0.7, -r * 0.72), (r, 0), (r * 0.7, r * 0.72), (r * 0.18, r * 0.98), (r * 0.18, r * 1.2), (0, r * 1.2)], "paint", c, 10, soft=70)
            lathe(m, [(r * 1.01, -r * 0.14), (r * 1.03, 0), (r * 1.01, r * 0.14)], "paint", LINEN if c != 0xE2D3B4 else RED, 10)
    line = bent([(0.02, -0.18, 0.02), (-0.20, -0.36, 0.02), (0.05, -0.55, 0.02), (0.40, -0.52, 0.02), (0.60, -0.30, 0.02)], 3)
    m.tube(line, [0.02] * len(line), "wood", ROPE, sides=5)


add("boat_trailer", "harbour", boat_trailer, blocks=[(-1.02, -1.40, 1.02, 1.50)], limit=1400, note="the shore's `boat` stands on it at `boat`")
add("gear_rack", "harbour", gear_rack, blocks=[(-1.15, -0.40, 1.15, 0.36)], limit=1200)
add("anchor", "harbour", anchor, blocks=None, limit=1300, note="lies on the ground")
add("anchor_leaning", "harbour", anchor, True, blocks=[(-0.50, -0.25, 0.50, 0.30)], note="stands on its crown, leans to a wall 0.35 m behind its origin")
add("bollard_iron", "harbour", bollard_iron, blocks=0.24)
add("bollard_rope", "harbour", bollard_rope, blocks=0.24)
add("bollard_wood", "harbour", bollard_wood, blocks=0.15)
add("bollards_wood", "harbour", bollard_wood, True, blocks=0.42)
add("bollard_stone", "harbour", bollard_stone_alone, blocks=0.18)
add("bollard_chain", "harbour", bollard_chain, blocks=[(-0.18, -0.10, 2.0, 0.10)], note="chains like the fences: x 0..2 m, close the row with bollard_stone")
add("lobster_pots", "harbour", lobster_pots, blocks="all", limit=1300)
add("lobster_pot", "harbour", lobster_pots, True, limit=400)
add("fish_rack", "harbour", fish_rack, blocks=[(-1.2, -0.5, 1.2, 0.5)], limit=1700)
add("harbour_goods", "harbour", harbour_goods, blocks="all", limit=2500)
add("harbour_crane", "harbour", crane, blocks=[(-0.65, -0.65, 0.65, 0.65)], limit=1000)
add("buoys", "harbour", buoys, blocks=None)


# --- paving ------------------------------------------------------------------

def slab(m, x, y, rx, ry, h=0.055, sides=7, color=0xA59B8A, angle=0.0, material="block", low=-0.08):
    """One flat stone with a broken outline and a worn edge."""
    points = []
    turned = m.random.uniform(0, TAU)
    shape = [(m.random.uniform(0.84, 1.08), turned + (k + m.random.uniform(-0.18, 0.18)) * TAU / sides) for k in range(sides)]
    for f, z in ((1.0, low), (1.0, h - 0.022), (0.90, h)):
        points += [(rx * q * f * math.cos(a), ry * q * f * math.sin(a), z) for q, a in shape]
    faces = [(i * sides + k, i * sides + (k + 1) % sides, (i + 1) * sides + (k + 1) % sides, (i + 1) * sides + k) for i in range(2) for k in range(sides)]
    m.mesh(points, faces + [tuple(range(2 * sides, 3 * sides))], material, color, place=move(x, y) @ turn(z=angle), soft=30, vary=0.16)


def stepping_stones(m, places):
    m.sinks = True
    for i, (x, y, r) in enumerate(places):
        slab(m, x, y, r, r * m.random.uniform(0.76, 0.95), m.random.uniform(0.045, 0.065), 8, (0xA59B8A, 0x9A9184, 0xB0A593)[i % 3])


def kerb(m, count=4, length=2.0):
    """Along X from x = 0; its top 0.13 m above the street in front."""
    m.sinks = True
    for i in range(count):
        w = length / count
        m.box("block", (0xA89E8C, 0x9C9282, 0xB1A694)[i % 3], (w - 0.012, 0.22, 0.13 + 0.20), move((i + 0.5) * w, 0, -0.20), bevel=0.028, vary=0.14, wobble=0.005)


def kerb_corner(m):
    """A quarter turn: from (0, 0) along X to (0.6, 0.6)."""
    m.sinks = True
    for i in range(3):
        a0, a1 = i * math.pi / 6 + 0.012, (i + 1) * math.pi / 6 - 0.012
        outer, inner = 0.71, 0.49
        ring_ = [(outer * math.sin(a0), 0.60 - outer * math.cos(a0)), (outer * math.sin(a1), 0.60 - outer * math.cos(a1)),
                 (inner * math.sin(a1), 0.60 - inner * math.cos(a1)), (inner * math.sin(a0), 0.60 - inner * math.cos(a0))]
        points = [(x, y, z) for z, f in ((-0.20, 1), (0.105, 1), (0.13, 0.9)) for x, y in
                  [(sum(p[0] for p in ring_) / 4 * (1 - f) + q[0] * f, sum(p[1] for p in ring_) / 4 * (1 - f) + q[1] * f) for q in ring_]]
        faces = [(l * 4 + k, l * 4 + (k + 1) % 4, l * 4 + 4 + (k + 1) % 4, l * 4 + 4 + k) for l in range(2) for k in range(4)] + [(8, 9, 10, 11)]
        m.mesh(points, faces, "block", (0xA89E8C, 0x9C9282, 0xB1A694)[i], soft=30, vary=0.14)


RISE, TREAD = 0.16, 0.34


def steps(m, count, w=1.6, cheeks=False):
    """Stone treads going up to the back; the foot of the first at y = 0."""
    m.sinks = True
    for i in range(count):
        halves = [(-w / 4, w / 2 - 0.008), (w / 4, w / 2 - 0.008)] if (i % 2 and w > 1.3) else [(0, w)]
        for x, wide in halves:
            m.box("block", (0xB1A694, 0xA89E8C, 0xB9AE9B)[(i + (x > 0)) % 3], (wide, TREAD + 0.07, RISE + (0.30 if i == 0 else 0.08)),
                  move(x, i * TREAD + (TREAD + 0.07) / 2 - 0.03, i * RISE - (0.30 if i == 0 else 0.08)), bevel=0.028, vary=0.12, wobble=0.004)
    depth, high = count * TREAD, count * RISE
    m.box("stone", STONE, (w - 0.10, 0.10, high - 0.05 + 0.3), move(0, depth - 0.02, -0.3), bevel=0)
    if count > 1:  # What fills the sides below the treads.
        m.prism([(0.05, -0.3), (depth, -0.3), (depth, high - 0.10), (0.05, 0.02)], w - 0.06, "stone", STONE, move(w / 2 - 0.03, 0) @ turn(z=90))
    if cheeks:
        for s in (-1, 1):
            m.prism([(-0.08, -0.4), (depth + 0.05, -0.4), (depth + 0.05, high + 0.16), (depth - 0.20, high + 0.16), (-0.08, 0.26)], 0.24, "stone", STONE, move(s * (w / 2 + 0.12) + 0.12, 0) @ turn(z=90))
            m.beam((s * (w / 2 + 0.12), -0.13, 0.24), (s * (w / 2 + 0.12), depth - 0.18, high + 0.17), 0.30, 0.09, 0xB9AE9B, material="block", up=(1, 0, 0), bevel=0.02)
    m.marks["top"] = (0, depth, high)


def cobbles(m, rx, ry, count, seed_angle=0.0):
    """Single round cobbles in a patch without a straight edge."""
    m.sinks = True
    for i in range(count):
        q = math.sqrt((i + 0.5) / count)
        a = i * 2.399963 + seed_angle
        x, y = rx * q * math.cos(a) + m.random.uniform(-0.03, 0.03), ry * q * math.sin(a) + m.random.uniform(-0.03, 0.03)
        r = math.sqrt(rx * ry / count) * m.random.uniform(0.82, 0.98)
        sides = 6
        turned = m.random.uniform(0, 1)
        points = [(x + r * f * math.cos(turned + k * TAU / sides), y + r * f * math.sin(turned + k * TAU / sides), z) for f, z in ((1.0, -0.05), (0.98, 0.012)) for k in range(sides)]
        points.append((x, y, 0.045 - 0.02 * q))
        faces = [(k, (k + 1) % sides, sides + (k + 1) % sides, sides + k) for k in range(sides)] + [(sides + k, sides + (k + 1) % sides, 2 * sides) for k in range(sides)]
        m.mesh(points, faces, "block", (0xA59B8A, 0x958C7E, 0xB0A593, 0x8C867C)[i % 4], soft=80, vary=0.16, corner=False)


def drain(m, round_=False):
    """A grate over a dark shaft."""
    m.sinks = True
    if round_:
        for i in range(8):
            a = i * TAU / 8
            stone(m, 0xA59B8A, (0.29, 0.15, 0.09), move(0.36 * math.cos(a), 0.36 * math.sin(a), -0.065) @ turn(z=math.degrees(a) + 90), "x", 0.015, vary=0.14)
        m.mesh(ring(0.31, 0.002, 12), [tuple(range(12))], "wood", 0x1A1510, corner=False)
        m.tube(ring_path((0, 0, 0.012), 0.27, 12), [0.022] * 13, "dark_iron", DARK_IRON, sides=4, caps=(False, False))
    else:
        for s in (-1, 1):
            m.box("block", 0xA59B8A, (0.86, 0.13, 0.12), move(0, s * 0.295, -0.095), bevel=0.018, vary=0.12)
            m.box("block", 0xA59B8A, (0.13, 0.45, 0.12), move(s * 0.365, 0, -0.095), bevel=0.018, vary=0.12)
        m.mesh([(-0.31, -0.24, 0.002), (0.31, -0.24, 0.002), (0.31, 0.24, 0.002), (-0.31, 0.24, 0.002)], [(0, 1, 2, 3)], "wood", 0x1A1510, corner=False)
    for i in range(5):
        x = -0.20 + 0.10 * i
        long = 2 * math.sqrt(0.27**2 - x * x) if round_ else 0.47
        m.box("dark_iron", DARK_IRON, (0.036, long, 0.02), move(x, 0, 0.004), bevel=0)


def cart_ruts(m, long=4.0, bend=0.0):
    """Two tracks 1.5 m apart along Y in trodden earth; the edges go under the
    ground."""
    m.sinks = True
    across = [(-1.25, -0.03), (-1.05, 0.012), (-0.90, 0.040), (-0.75, 0.010), (-0.60, 0.036), (-0.35, 0.014), (0.0, 0.020), (0.35, 0.014), (0.60, 0.036), (0.75, 0.010), (0.90, 0.040),
              (1.05, 0.012), (1.25, -0.03)]
    rows = round(long / 0.5)
    points, uvs_of = [], []
    for j in range(rows + 1):
        t = j / rows
        end = min(t, 1 - t) * rows
        for i, (x, z) in enumerate(across):
            edge = i in (0, len(across) - 1)
            px = x + (m.random.uniform(-0.10, 0.10) if edge else m.random.uniform(-0.015, 0.015)) + bend * (2 * t - 1) ** 2
            points.append((px, -long / 2 + long * t, z * m.random.uniform(0.85, 1.15)))
    n = len(across)
    faces = [(j * n + i, j * n + i + 1, (j + 1) * n + i + 1, (j + 1) * n + i) for j in range(rows) for i in range(n - 1)]
    m.mesh(points, faces, "dirt", (0.92, 0.88, 0.84), soft=80, vary=0.0, offset=(0, 0), corner=False,
           shade=lambda p: (0.72, 0.70, 0.68) if 0.68 < abs(p.x - bend * (p.y / long * 2) ** 2) < 0.82 else (1, 1, 1))


def puddle(m):
    """A shallow puddle with a rim of mud."""
    m.sinks = True
    sides = 14
    shape = [(1 + 0.10 * math.sin(2 * k * TAU / sides + 1) + 0.07 * math.sin(3 * k * TAU / sides), k * TAU / sides) for k in range(sides)]
    rings = [(1.25, -0.03), (1.0, 0.022), (0.86, 0.008)]
    points = [(0.70 * q * f * math.cos(a), 0.46 * q * f * math.sin(a), z) for f, z in rings for q, a in shape]
    m.mesh(points, [(i * sides + k, i * sides + (k + 1) % sides, (i + 1) * sides + (k + 1) % sides, (i + 1) * sides + k) for i in range(2) for k in range(sides)], "dirt", (0.62, 0.56, 0.52),
           soft=80, vary=0.0, corner=False)
    m.mesh([(0.70 * q * 0.93 * math.cos(a), 0.46 * q * 0.93 * math.sin(a), 0.013) for q, a in shape], [tuple(range(sides))], "paint", 0x5E6B66, corner=False, vary=0.0)


add("stepping_stones", "paving", stepping_stones, [(-1.0, 0.05, 0.27), (-0.36, -0.10, 0.25), (0.28, 0.08, 0.28), (0.94, -0.06, 0.26)], note="four in a row along X, one step apart")
add("stepping_stones_bend", "paving", stepping_stones, [(-0.95, -0.30, 0.27), (-0.38, -0.06, 0.26), (0.16, 0.26, 0.27), (0.50, 0.80, 0.25)], note="four in a curve")
add("stepping_stone", "paving", stepping_stones, [(0, 0, 0.29)])
add("flagstones", "paving", stepping_stones, [(-0.55, -0.42, 0.34), (0.12, -0.48, 0.32), (0.72, -0.30, 0.30), (-0.70, 0.28, 0.32), (-0.06, 0.20, 0.36), (0.58, 0.38, 0.33), (-0.35, 0.80, 0.27), (0.30, 0.90, 0.28)],
    note="a loose patch for doorsteps and yards")
add("kerb", "paving", kerb, note="x 0..2 m, chains")
add("kerb_short", "paving", kerb, 2, 1.0, note="x 0..1 m, chains")
add("kerb_corner", "paving", kerb_corner, note="a quarter turn from the origin along +X to x 0.6, 0.6 m to the back")
for count, w, cheeks in ((1, 1.4, False), (3, 1.6, False), (5, 1.8, True), (7, 2.4, True)):
    add(f"steps_{count}", "paving", steps, count, w, cheeks, limit=1000,
        note=f"{w} m wide, goes up {count * RISE:.2f} m over {count * TREAD:.2f} m to the back; its upper end at `top`")
add("cobbles_a", "paving", cobbles, 0.95, 0.75, 46, limit=1000)
add("cobbles_b", "paving", cobbles, 1.45, 0.60, 56, 1.0, limit=1200)
add("cobbles_c", "paving", cobbles, 0.55, 0.50, 20, 2.0)
add("drain", "paving", drain, note="top 2 cm above the street")
add("drain_round", "paving", drain, True, note="top 3 cm above the street")
add("cart_ruts", "paving", cart_ruts, note="4 m along Z; overlap them by 0.3 m")
add("cart_ruts_bend", "paving", cart_ruts, 4.0, 0.55, note="4 m along Z, both ends 0.55 m to +X")
add("puddle", "paving", puddle)


# --- the list ----------------------------------------------------------------

LIST = os.path.join(os.path.dirname(os.path.abspath(__file__)), "props.json")


def describe(name):
    """What props.json says about a model, in the game's axes (Y up, front +Z)."""
    spec = SPECS[name]
    with open(os.path.join(kit.MODELS, name + ".gltf"), encoding="utf-8") as f:
        data = json.load(f)
    parts = data["meshes"][0]["primitives"]
    corners = [data["accessors"][p["attributes"]["POSITION"]] for p in parts]
    low = [round(min(a["min"][i] for a in corners), 3) + 0.0 for i in range(3)]
    high = [round(max(a["max"][i] for a in corners), 3) + 0.0 for i in range(3)]
    blocks = spec["blocks"]
    if blocks == "all":
        blocks = [(low[0], -high[2], high[0], -low[2])]
    if blocks is None:
        blocks = []
    elif isinstance(blocks, (int, float)):
        blocks = [{"x": 0.0, "z": 0.0, "radius": round(blocks, 3)}]
    else:
        blocks = [{"x": round((x0 + x1) / 2, 3), "z": round(-(y0 + y1) / 2, 3) + 0.0, "width": round(x1 - x0, 3), "depth": round(y1 - y0, 3)}
                  for x0, y0, x1, y1 in blocks]
    entry = {"name": name, "category": spec["category"], "mount": spec["mount"],
             "size": {"x": round(high[0] - low[0], 2), "z": round(high[2] - low[2], 2), "height": round(max(high[1], 0), 2)},
             "min": low, "max": high, "triangles": sum(data["accessors"][p["indices"]]["count"] for p in parts) // 3, "blocks": blocks}
    if spec["sway"]:
        entry["sway"] = {"strength": spec["sway"][0], "flutter": spec["sway"][1], "root": spec["root"]}
    empties = {n["name"]: n["translation"] for n in data["nodes"] if "mesh" not in n}
    if empties:
        entry["empties"] = empties
    if spec["note"]:
        entry["note"] = spec["note"]
    return entry


def save_list():
    models = [describe(name) for name in SPECS]
    order = sorted(models, key=lambda e: CATEGORIES.index(e["category"]))
    with open(LIST, "w", encoding="utf-8", newline="\n") as f:
        f.write('{\n "axes": "Y up, front +Z, metres; height above the origin",\n "models": [\n')
        f.write(",\n".join("  " + json.dumps(e) for e in order))
        f.write("\n ]\n}\n")
    count = {c: sum(e["category"] == c for e in models) for c in CATEGORIES}
    print(f"LIST {len(models)} models: {count}", flush=True)
