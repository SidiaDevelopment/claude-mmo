"""Houses and the well.

A house stands on exactly 10 x 8 m (the collision box); only the roof, sills,
flower boxes and the door step reach a little farther. The game stretches a
house to the size of its obstacle, which makes it about a fifth lower than
built (its total height, 6.32 m, becomes the obstacle's height). Doors and
windows are therefore tall here.
"""

import math

import bmesh
from mathutils import Matrix, Vector

from kit import Model, between, move, turn
from nature import RED_WHITE, BLUE_YELLOW, tufts

TOP = 6.32
HALF_X, HALF_Y = 5.0, 4.0

TIMBER = 0x5E3E26
OLD_TIMBER = 0x75563A
BOARDS = 0x8A5D36
STONE = 0xA09685
# Metal: the colour of its reflections, 0.5 to 0.9 in linear light.
IRON = 0xC8CBD0
DARK_IRON = 0x9C9EA2
BRASS = 0xF0C96A
RED_TILES = 0xA45A44
SLATE = 0x5E6F87
SHUTTER_GREEN = 0x4F7F62
SHUTTER_BLUE = 0x4C7391


def stone(m, color, size, place, joints="", bevel=0.03, **options):
    """One modelled stone, without a pattern of joints. `joints` are the axes
    on which it has neighbours: those sides are dark, and as only the bevel of
    them is seen, that draws the joint."""
    inner = (m.at @ place).inverted()

    def dark(p):
        q = inner @ p
        q = (abs(q.x), abs(q.y), abs(q.z - size[2] / 2))
        hidden = any(q["xyz".index(a)] > size["xyz".index(a)] / 2 - bevel * 0.5 for a in joints)
        return (0.42, 0.42, 0.38) if hidden else (1, 1, 1)
    m.box("block", color, size, place, bevel=bevel, shade=dark, **options)


# --- roofs -------------------------------------------------------------------

class Gable:
    """The shape of a roof: ridge along X, slopes to both sides, a little
    steeper above than below, sagging in the middle."""

    def __init__(self, half_length, half_depth, ridge, drop, sag=0.10, flare=0.25):
        self.length, self.depth, self.ridge, self.drop = half_length, half_depth, ridge, drop
        self.sag, self.flare = sag, flare

    def height(self, y, x=None):
        t = abs(y) / self.depth
        x = self.length if x is None else x
        sag = self.sag * (1 - (x / self.length) ** 2) * (1 - 0.5 * t)
        return self.ridge - self.drop * (t + self.flare * t * (1 - t)) - sag

    def at(self, x, t, side, lift=0.0):
        y = t * self.depth * side
        slope = math.atan2(self.drop, self.depth)
        return Vector((x, y + side * lift * math.sin(slope), self.height(y, x) + lift * math.cos(slope)))


def tiled_roof(m, roof, rows, color, segments=11, under=TIMBER, ridge_tiles=12, board=0.22):
    for side in (-1, 1):
        shift = m.random.randrange(8) / 8
        for row in range(rows):
            low_edge = [(m.random.uniform(-0.012, 0.012), m.random.uniform(-0.008, 0.012)) for _ in range(segments + 1)]
            t0, t1 = max(row / rows - 0.012, 0), (row + 1) / rows
            points, faces, uvs = [], [], []
            for k in range(segments + 1):
                x = -roof.length + 2 * roof.length * k / segments
                dt, lift = low_edge[k]
                points += [roof.at(x, t0, side, 0.03), roof.at(x, t1 + dt / roof.depth, side, 0.105 + lift),
                           roof.at(x, t1 + dt / roof.depth, side, 0.02)]
            # Rows of the picture go with rows of the roof.
            v0, v1 = 1 - (row % 6) / 6 - 0.001, 1 - (row % 6 + 1) / 6 + 0.001
            u = lambda k: (-roof.length + 2 * roof.length * k / segments) / 2.0 + shift
            for k in range(segments):
                a, b = k * 3, (k + 1) * 3
                top, lip = [(a, u(k), v0), (a + 1, u(k), v1), (b + 1, u(k + 1), v1), (b, u(k + 1), v0)], []
                lip = [(a + 1, u(k), v1 + 0.03), (a + 2, u(k), v1 + 0.004), (b + 2, u(k + 1), v1 + 0.004),
                       (b + 1, u(k + 1), v1 + 0.03)]
                for quad in (top, lip):
                    quad = quad if side < 0 else quad[::-1]
                    faces.append([q[0] for q in quad])
                    uvs += [q[1:] for q in quad]
            m.mesh(points, faces, "roof", color, uvs=uvs, soft=30, vary=0.07)
        # Boards below, seen from under the eaves.
        points, faces = [], []
        steps = 3
        for i in range(steps + 1):
            for k in range(segments + 1):
                points.append(roof.at(-roof.length + 2 * roof.length * k / segments, i / steps, side, -0.035))
        for i in range(steps):
            for k in range(segments):
                a = i * (segments + 1) + k
                quad = [a, a + 1, a + segments + 2, a + segments + 1]
                faces.append(quad if side < 0 else quad[::-1])
        m.mesh(points, faces, "wood", under)
        # Barge boards at the ends.
        for x in (-roof.length, roof.length):
            steps = 3
            for i in range(steps):
                a, b = (roof.at(x, (i + d) / steps, side, -0.05) for d in (0, 1.02))
                m.beam(a, b, board, 0.09, under, up=(0, 0, 1))
    # Ridge tiles.
    length = 2 * roof.length / ridge_tiles
    for i in range(ridge_tiles):
        x = -roof.length + i * length
        a, b = (Vector((v, 0, roof.height(0, v) + 0.03 + h)) for v, h in ((x - 0.02, 0.02), (x + length, 0.0)))
        m.tube([a, b], [0.165, 0.145], "block", color, sides=7, caps=(True, True), across=1, vary=0.12)


def rafters(m, roof, count, wall):
    """Ends of the rafters under the eaves; `wall` is where the wall is."""
    for side in (-1, 1):
        for i in range(count):
            x = -roof.length + 0.45 + (2 * roof.length - 0.9) * i / (count - 1)
            a, b = roof.at(x, (wall - 0.1) / roof.depth, side, -0.17), roof.at(x, 0.965, side, -0.13)
            m.beam(a, b, 0.13, 0.11, TIMBER, bevel=0)


def gable_wall(m, roof, x, half, bottom, material, color, thick=0.2, **options):
    """The triangle under the roof at one end; faces -Y in the wall's frame."""
    outline = [(-half, bottom), (half, bottom)]
    for i in range(7):
        y = half * (1 - i / 3)
        outline.append((y, roof.height(y, x) - 0.06))
    m.prism(outline, thick, material, color, **options)


# --- parts of walls; all in the frame of a wall: X along it, -Y outwards,
# y = 0 is the outside of the collision box ------------------------------------

def front():
    return move(0, -HALF_Y)


def back():
    return turn(z=180) @ move(0, -HALF_Y)


def right():
    return turn(z=90) @ move(0, -HALF_X)


def left():
    return turn(z=-90) @ move(0, -HALF_X)


def timber(m, a, b, width=0.22, out=0.0, color=TIMBER, thick=0.16):
    """A beam in the wall from (x, z) to (x, z), its face at y = -out."""
    j = lambda: m.random.uniform(-0.012, 0.012)
    y = thick / 2 - out + abs(j()) * 0.5
    m.beam((a[0] + j(), y, a[1]), (b[0] + j(), y, b[1]), thick, width, color, up=(0, -1, 0), bevel=0.022)


def window(m, x, z, width=1.0, height=1.25, shutters=SHUTTER_GREEN, flowers=None, frame=TIMBER, out=0.0, deep=0.0):
    """`z` is the lower edge of the glass."""
    keep = m.at
    m.at = keep @ move(x, -out, z)
    w, h = width / 2, height

    def glass(p):
        t = ((keep.inverted() @ p).z - z) / h
        return (0.55 + 0.45 * t, 0.66 + 0.34 * t, 0.78 + 0.22 * t)
    m.box("paint", 0x86A9B4, (width, 0.04, h), move(0, 0.045 + deep), bevel=0, shade=glass, vary=0.03, corner=False)
    for s in (-1, 1):
        m.box("wood", frame, (0.13, 0.20, h + 0.10), move(s * (w + 0.05), 0.03), bevel=0.02)
    m.box("wood", frame, (width + 0.36, 0.22, 0.14), move(0, 0.02, h), bevel=0.025)
    m.box("wood", frame, (width + 0.36, 0.27, 0.11), move(0, 0.0, -0.09), bevel=0.025)
    m.box("wood", frame, (0.05, 0.07, h), move(0, 0.01 + deep), bevel=0)
    for part in (0.36, 0.70):
        m.box("wood", frame, (width, 0.07, 0.045), move(0, 0.012 + deep, h * part), bevel=0)
    if shutters:
        for s in (-1, 1):
            leaf = move(s * (w + 0.12), -0.05) @ turn(z=s * m.random.uniform(6, 14)) @ move(s * 0.27, 0.0)
            for k in (-1, 0, 1):
                m.box("wood", shutters, (0.165, 0.045, h + 0.02), leaf @ move(k * 0.17, 0, 0), bevel=0.012, vary=0.10)
            for part in (0.14, 0.78):
                m.box("wood", shutters, (0.50, 0.04, 0.10), leaf @ move(0, -0.035, h * part), bevel=0.01)
    if flowers:
        m.box("wood", BOARDS, (width + 0.24, 0.24, 0.20), move(0, -0.17, -0.27), bevel=0.02)
        plants = []
        for i in range(4):
            plants.append(((i - 1.5) * width * 0.27, -0.17, 0.58, 0.56, m.random.uniform(-25, 25), flowers))
        m.at = m.at @ move(0, 0, -0.13)
        tufts(m, plants)
    m.at = keep


def door(m, x, width=1.15, height=2.55, sill=0.16, surround="stone", color=BOARDS):
    """An arched door of boards. `sill` is the height of the step."""
    keep = m.at
    m.at = keep @ move(x, 0)
    w = width / 2
    rise = 0.30
    arch = lambda px: height - rise * (px / w) ** 2 if abs(px) <= w else height - rise
    boards = 5
    for i in range(boards):
        a, b = -w + width * i / boards + 0.008, -w + width * (i + 1) / boards - 0.008
        m.prism([(a, sill), (b, sill), (b, arch(b)), (a, arch(a))], 0.08, "wood", color, move(0, 0.03), bevel=0.012,
                grain="z", vary=0.12)
    m.box("wood", 0x24170E, (width, 0.02, height - rise - sill + 0.12), move(0, 0.10, sill), bevel=0)
    for z in (sill + 0.42, height - 0.75):
        m.box("iron", IRON, (width * 0.86, 0.03, 0.085), move(-width * 0.05, 0.018, z), bevel=0.008)
        for k in range(4):
            m.box("iron", 0xCED1D5, (0.05, 0.03, 0.05), move(-w * 0.80 + k * width * 0.22, 0.0, z + 0.018), bevel=0.012)
    ring = [(w * 0.62 + 0.07 * math.sin(a), -0.02 - 0.012 * math.cos(a), 1.28 + 0.07 * math.cos(a) - 0.07)
            for a in [i * math.pi / 4 for i in range(9)]]
    m.tube(ring, [0.014] * 9, "iron", BRASS, sides=4, caps=(False, False))
    m.box("iron", BRASS, (0.09, 0.03, 0.13), move(w * 0.62, 0.015, 1.24), bevel=0.01)
    # The frame.
    if surround == "stone":
        z, i = 0.0, 0
        while z < height - rise - 0.05:
            h = min(0.36, height - rise - z)
            for s in (-1, 1):
                reach = 0.34 if (i + (s > 0)) % 2 else 0.24
                stone(m, 0xB5AB99, (reach, 0.26, h - 0.015), move(s * (w + reach / 2), 0.07, z), "z", vary=0.10)
            z, i = z + h, i + 1
        stones = 7
        for i in range(stones):
            t0, t1 = (-1 + 2 * (i + d) / stones for d in (0.02, 0.98))
            top = 0.30 if i != stones // 2 else 0.38
            inner = [(t * w * 1.0, arch(t * w)) for t in (t0, t1)]
            outer = [(t * (w + 0.30), arch(t * w) + top - 0.10 * abs(t) ** 2) for t in (t0, t1)]
            m.prism([inner[0], inner[1], outer[1], outer[0]], 0.26, "block", 0xB5AB99, move(0, -0.06), bevel=0.02, vary=0.10)
    else:
        for s in (-1, 1):
            m.box("wood", TIMBER, (0.20, 0.24, height - rise + 0.12), move(s * (w + 0.10), 0.05), bevel=0.025)
        for s in (-1, 0, 1):
            a, b = (s - 0.5) * width * 0.40, (s + 0.5) * width * 0.40
            zs = [arch(v) if abs(v) < w else height - rise for v in (a, b)]
            m.beam((a, 0.05, zs[0] + 0.09), (b, 0.05, zs[1] + 0.09), 0.24, 0.20, TIMBER, up=(0, -1, 0), bevel=0.025)
    m.box("block", 0xAEA492, (width + 0.75, 0.72, sill), move(0, -0.14), bevel=0.035)
    m.at = keep


def lantern(m, x, z):
    """A small lamp on a hook beside a door."""
    keep = m.at
    m.at = keep @ move(x, 0, z)
    m.beam((0, 0.08, 0.36), (0, -0.30, 0.42), 0.035, 0.035, DARK_IRON, material="dark_iron", bevel=0)
    m.box("glow", 0xFFFFFF, (0.12, 0.12, 0.18), move(0, -0.26, 0.10), bevel=0, corner=False)
    m.box("dark_iron", DARK_IRON, (0.19, 0.19, 0.09), move(0, -0.26, 0.28), taper=(0.25, 0.25), bevel=0)
    m.box("dark_iron", DARK_IRON, (0.17, 0.17, 0.035), move(0, -0.26, 0.07), bevel=0)
    for a in (-1, 1):
        for b in (-1, 1):
            m.box("dark_iron", DARK_IRON, (0.022, 0.022, 0.18), move(a * 0.066, -0.26 + b * 0.066, 0.10), bevel=0)
    m.at = keep


def plinth(m, height, inset=0.0, color=STONE):
    """The stone base: blocks around the foot of the walls."""
    x, y = 2 * (HALF_X - inset), 2 * (HALF_Y - inset)
    m.box("stone", color, (x, y, height), bevel=0.05, cells=1.4, offset=(0.0, 0.05), vary=0.0)


def walls(m, bottom, top, material, color, inset=0.10, bevel=0.0, vary=0.0):
    m.box(material, color, (2 * (HALF_X - inset), 2 * (HALF_Y - inset), top - bottom), move(0, 0, bottom), bevel=bevel,
          cells=0.75, offset=(0.0, 0.0), grain="x", vary=vary)


def chimney(m, x, y, base, size=(0.95, 0.95), color=STONE):
    """Ends at TOP, which is the height of the model."""
    m.box("stone", color, (*size, TOP - 0.34 - base), move(x, y, base), bevel=0.04, cells=0.8, taper=(0.90, 0.90), grain="x")
    m.box("block", 0xB5AB99, (size[0] + 0.16, size[1] + 0.16, 0.15), move(x, y, TOP - 0.36), bevel=0.04, grain="x")
    for s in (-1, 1):
        m.tube([(x + s * 0.21, y, TOP - 0.23), (x + s * 0.21, y, TOP)], [0.155, 0.125], "paint", 0xA5583B, sides=8,
               caps=(False, False))
        m.tube([(x + s * 0.21, y, TOP), (x + s * 0.21, y, TOP - 0.02)], [0.125, 0.09], "paint", 0x2A2420, sides=8,
               caps=(False, True), corner=False)


# --- houses ------------------------------------------------------------------

def house():
    """Half-timbered, red tiles, the ridge along the front."""
    m = Model("house", 1)
    roof = Gable(5.52, 4.62, 5.80, 2.60)
    eaves = roof.height(HALF_Y) - 0.04
    base = 0.62
    plinth(m, base)
    walls(m, base, eaves, "plaster", 0xF0E0BE)
    rail = 1.72
    for frame, half, posts, doors in ((front(), HALF_X, (-1.12, 1.12), True), (back(), HALF_X, (-1.7, 1.7), False),
                                      (left(), HALF_Y, (-1.25, 1.25), False), (right(), HALF_Y, (-1.25, 1.25), False)):
        m.at = frame
        c = half - 0.12
        timber(m, (-half + 0.02, base + 0.09), (half - 0.02, base + 0.09), 0.20, 0.02)
        timber(m, (-half + 0.02, eaves - 0.10), (half - 0.02, eaves - 0.10), 0.24, 0.03)
        for x in posts:
            timber(m, (x, base + 0.15), (x, eaves - 0.15), 0.22)
        if half == HALF_X:
            for s in (-1, 1):  # Corner posts belong to the long sides.
                m.box("wood", TIMBER, (0.27, 0.27, eaves - base), move(s * (half - 0.125), 0.125, base), bevel=0.03)
                x = s * 1.9 if doors else s * 2.5
        for s in (-1, 1):
            inner = abs(posts[0]) + 0.11
            # Braces in the corners, up from the sill.
            timber(m, (s * (c - 0.72), base + 0.18), (s * (c - 0.02), rail + 0.55), 0.17)
            if half == HALF_X:
                timber(m, (s * (inner + 0.02), rail - 0.62), (s * (inner + 0.55), base + 0.18), 0.15)
    m.at = front()
    door(m, 0.0)
    lantern(m, 1.12, 2.05)
    for x in (-2.72, 2.72):
        window(m, x, 1.42, 1.05, 1.22, flowers=RED_WHITE, out=0.02)
    m.at = back()
    for x in (-3.1, 0.0, 3.1):
        window(m, x, 1.42, 0.95, 1.15, out=0.02, shutters=SHUTTER_GREEN if x else None)
    for frame in (left(), right()):
        m.at = frame
        window(m, 0.0, 1.42, 1.0, 1.2, out=0.02, shutters=None)
        # The gable.
        m.at = frame @ move(0, 0.10)
        gable_wall(m, roof, HALF_X, HALF_Y - 0.06, eaves - 0.02, "plaster", 0xF0E0BE)
        m.at = frame
        timber(m, (0, eaves), (0, roof.height(0) - 0.15), 0.22, 0.0)
        collar = eaves + 1.08
        wide = 1.75
        timber(m, (-wide, collar), (wide, collar), 0.18, 0.01)
        for s in (-1, 1):
            timber(m, (s * 2.55, eaves), (s * 1.45, collar - 0.05), 0.16)
            timber(m, (s * 0.92, eaves), (s * 0.92, collar), 0.16)
            timber(m, (s * 0.10, collar + 0.72), (s * 0.80, collar + 0.05), 0.14)
    m.at = Matrix.Identity(4)
    tiled_roof(m, roof, 14, RED_TILES)
    rafters(m, roof, 11, HALF_Y)
    dormer(m, roof, -2.55, RED_TILES)
    chimney(m, 2.95, 1.35, 3.6)
    return m


def dormer(m, roof, x, color):
    """A small window with its own roof on the front slope."""
    y = -3.05
    base = roof.height(y, x)
    keep = m.at
    m.at = keep @ move(x, y, base - 0.35)
    m.box("plaster", 0xF0E0BE, (1.30, 1.9, 1.24), move(0, 0.95), bevel=0)
    for s in (-1, 1):
        m.box("wood", TIMBER, (0.15, 0.15, 1.24), move(s * 0.62, 0.03), bevel=0.02)
    outline = [(-0.66, 1.2), (0.66, 1.2), (0, 1.76)]
    m.prism(outline, 1.9, "plaster", 0xF0E0BE, move(0, 0.01))
    m.box("wood", TIMBER, (1.40, 0.14, 0.13), move(0, 0.0, 1.16), bevel=0.02)
    window(m, 0, 0.52, 0.72, 0.60, shutters=None, out=0.02)
    small = Gable(1.12, 0.92, 1.90, 0.78, sag=0.0, flare=0.15)
    m.at = m.at @ move(0, 0.92, 0) @ turn(z=90)
    tiled_roof(m, small, 3, color, segments=3, ridge_tiles=4, board=0.13)
    m.at = keep


def house_stone():
    """Stone below, timber above, slate; the gable faces the front."""
    m = Model("house_stone", 2)
    roof = Gable(4.50, 5.52, 5.92, 2.95, flare=0.22)
    eaves = roof.height(HALF_X) - 0.04
    walls(m, 0.0, eaves, "stone", 0xA39A8B)
    m.box("stone", 0x8D8577, (2 * HALF_X + 0.10, 2 * HALF_Y + 0.10, 0.34), bevel=0.05, cells=1.5, grain="x")
    # Large corner stones.
    for sx in (-1, 1):
        for sy in (-1, 1):
            z, i = 0.34, 0
            while z < eaves - 0.2:
                a, b = (0.62, 0.40) if i % 2 else (0.40, 0.62)
                stone(m, 0xBDB3A0, (a, b, min(0.40, eaves - 0.12 - z)),
                      move(sx * (HALF_X + 0.03 - a / 2), sy * (HALF_Y + 0.03 - b / 2), z), "z", 0.035, vary=0.10, grain="x")
                z, i = z + 0.42, i + 1
    m.at = front()
    door(m, -1.75, surround="stone", color=0x55705F)
    lantern(m, -0.72, 2.05)
    window(m, 2.05, 1.25, 1.45, 1.25, flowers=BLUE_YELLOW, shutters=SHUTTER_BLUE, out=0.02)
    m.at = back()
    for x in (-2.4, 2.4):
        window(m, x, 1.25, 1.05, 1.25, shutters=SHUTTER_BLUE, out=0.02)
    for frame in (left(), right()):
        m.at = frame
        for x in (-1.9, 1.9):
            window(m, x, 1.25, 1.0, 1.25, shutters=SHUTTER_BLUE, out=0.02)
    for frame in (front(), back()):
        m.at = frame @ move(0, 0.02)
        gable_wall(m, roof, HALF_Y, HALF_X - 0.05, eaves - 0.02, "plaster", 0xE2D3B4)
        m.at = frame @ move(0, -0.10)
        timber(m, (-HALF_X + 0.02, eaves), (HALF_X - 0.02, eaves), 0.26, 0.03, thick=0.22)
        collar = eaves + 1.30
        half = 2.10
        timber(m, (-half, collar), (half, collar), 0.19, 0.01)
        for x in (-2.7, -0.95, 0.95, 2.7):
            timber(m, (x, eaves + 0.1), (x, min(collar, roof.height(x, HALF_Y) - 0.15)), 0.19)
        timber(m, (0, collar), (0, roof.height(0) - 0.15), 0.19)
        for s in (-1, 1):
            timber(m, (s * 2.60, eaves + 0.12), (s * 1.05, collar - 0.10), 0.15)
            timber(m, (s * 3.75, eaves + 0.10), (s * 2.80, eaves + 0.78), 0.15)
            timber(m, (s * 1.30, collar + 0.05), (s * 0.12, collar + 0.78), 0.14)
        window(m, 0, eaves + 0.30, 1.25, 0.85, shutters=None, out=0.02)
        for x in (-3.6, -1.8, 1.8, 3.6):  # Ends of the floor beams.
            m.box("wood", TIMBER, (0.20, 0.40, 0.20), move(x, 0.05, eaves - 0.32), bevel=0.025)
    m.at = turn(z=90)
    tiled_roof(m, roof, 14, SLATE, segments=8, ridge_tiles=11)
    rafters(m, roof, 9, HALF_X)
    m.at = Matrix.Identity(4)
    chimney(m, 2.55, 0.9, 4.0)
    return m


def thatch_height(x, y, ridge, half_ridge, slope, hip):
    a = math.sqrt(y * y + 0.05) - 0.12
    b = max(abs(x) - half_ridge, 0.0) * hip
    return ridge - slope * (a**4 + b**4) ** 0.25


def house_thatched():
    """Low and round under a thick thatched roof."""
    m = Model("house_thatched", 3)
    base = 0.45
    plinth(m, base, color=0x9C9282)
    walls(m, base, 2.80, "plaster", 0xEBDDBB, inset=0.08)
    for frame, half in ((front(), HALF_X), (back(), HALF_X), (left(), HALF_Y), (right(), HALF_Y)):
        m.at = frame
        timber(m, (-half + 0.03, base + 0.08), (half - 0.03, base + 0.08), 0.17, 0.0, OLD_TIMBER)
        if half == HALF_X:
            for s in (-1, 1):
                m.box("wood", OLD_TIMBER, (0.26, 0.26, 2.80 - base), move(s * (half - 0.12), 0.12, base), bevel=0.04)
            posts = (-3.45, -1.05, 1.05, 3.45)
        else:
            posts = (-1.3, 1.3)
        for x in posts:
            timber(m, (x, base + 0.12), (x, 2.75), 0.20, 0.0, OLD_TIMBER)
        for s in (-1, 1):
            x = posts[-1] * s
            timber(m, (x + s * 0.10, base + 0.2), (s * (half - 0.2), 1.9), 0.15, 0.0, OLD_TIMBER)
    m.at = front()
    door(m, 0.0, surround="wood", color=0x9A4A34, height=2.45)
    lantern(m, -1.05, 1.95)
    for x in (-2.25, 2.25):
        window(m, x, 1.22, 1.0, 1.08, flowers=RED_WHITE if x < 0 else BLUE_YELLOW, shutters=0xA85A3C, frame=OLD_TIMBER,
               out=0.02)
    m.at = back()
    for x in (-2.25, 0, 2.25):
        window(m, x, 1.22, 0.9, 1.05, shutters=None, frame=OLD_TIMBER, out=0.02)
    m.at = right()
    window(m, 0, 1.22, 1.0, 1.08, shutters=0xA85A3C, frame=OLD_TIMBER, out=0.02)
    m.at = Matrix.Identity(4)
    thatched_roof(m)
    # The chimney stands against the left wall, inside the 10 x 8 m.
    m.box("stone", STONE, (0.95, 1.9, 2.2), move(-HALF_X + 0.475, 0, 0), bevel=0.05, cells=0.8, grain="y")
    m.box("stone", STONE, (0.92, 1.88, 0.55), move(-HALF_X + 0.48, 0, 2.2), bevel=0.04, taper=(0.98, 0.62), grain="y")
    chimney(m, -HALF_X + 0.56, 0, 2.6, size=(0.95, 1.15))
    return m


def thatched_roof(m):
    ridge, half_ridge, slope = 5.72, 2.55, 0.62
    hx, hy, hip = 5.50, 4.55, 1.50
    nx, ny = 26, 20
    bump = lambda x, y: 0.42 * math.exp(-((x / 1.15) ** 4)) * min(max((-y - 1.6) / 2.2, 0), 1) ** 1.5

    def top(i, j):
        u, v = -1 + 2 * i / nx, -1 + 2 * j / ny
        x, y = u * hx, v * hy
        # Rounded corners.
        x, y = x * (1 - 0.07 * abs(v) ** 6), y * (1 - 0.07 * abs(u) ** 6)
        return Vector((x, y, thatch_height(x, y, ridge, half_ridge, slope, hip) + bump(x, y)))

    def straw(p):
        """U along the eaves, V down the slope."""
        if max(abs(p.x) - half_ridge, 0) * hip > abs(p.y):
            return (p.y / 1.4 + 0.3, -abs(p.x) * 1.2 / 1.4)
        return (p.x / 1.4, -abs(p.y) * 1.2 / 1.4)

    points = [top(i, j) for j in range(ny + 1) for i in range(nx + 1)]
    points = [p + Vector((0, 0, m.random.uniform(-0.02, 0.02))) for p in points]
    index = lambda i, j: j * (nx + 1) + i
    faces, uvs = [], []

    def add(quad, uv):
        faces.append(quad)
        uvs.extend(uv)
    for j in range(ny):
        for i in range(nx):
            quad = [index(i, j), index(i + 1, j), index(i + 1, j + 1), index(i, j + 1)]
            c = sum((points[q] for q in quad), Vector()) / 4
            hipped = max(abs(c.x) - half_ridge, 0) * hip > abs(c.y)
            if hipped:
                add(quad, [(points[q].y / 1.4 + 0.3, -abs(points[q].x) * 1.2 / 1.4) for q in quad])
            else:
                add(quad, [(points[q].x / 1.4, -abs(points[q].y) * 1.2 / 1.4) for q in quad])
    # The thick edge and the underside.
    loop = [(i, 0) for i in range(nx)] + [(nx, j) for j in range(ny)] + [(i, ny) for i in range(nx, 0, -1)] \
        + [(0, j) for j in range(ny, 0, -1)]
    count = len(loop)
    rings = [[index(*q) for q in loop]]
    for out, down in ((0.05, 0.13), (0.0, 0.34), (-0.16, 0.42), (-0.75, 0.22)):
        ring = []
        for q in loop:
            p = points[index(*q)]
            flat = Vector((p.x / hx, p.y / hy, 0))
            d = Vector((flat.x**7, flat.y**7, 0)).normalized()
            ring.append(len(points))
            points.append(p + d * out - Vector((0, 0, down)) + Vector((0, 0, m.random.uniform(-0.02, 0.02))))
        rings.append(ring)
    along = [0.0]
    for k in range(count):
        along.append(along[-1] + (points[rings[0][(k + 1) % count]] - points[rings[0][k]]).length)
    down = [0.0, 0.10, 0.25, 0.38, 0.85]
    for r in range(len(rings) - 1):
        for k in range(count):
            n = (k + 1) % count
            add([rings[r][k], rings[r + 1][k], rings[r + 1][n], rings[r][n]],
                [(along[k] / 1.4, -down[r] / 1.4), (along[k] / 1.4, -down[r + 1] / 1.4),
                 (along[k + 1] / 1.4, -down[r + 1] / 1.4), (along[k + 1] / 1.4, -down[r] / 1.4)])
    m.mesh(points, faces, "thatch", (0.94, 0.92, 0.88), uvs=uvs, soft=85, vary=0.0)
    # A second layer over the ridge with a scalloped edge.
    n = 24
    reach = half_ridge + 0.55
    points, faces, uvs = [], [], []
    for k in range(n + 1):
        x = -reach + 2 * reach * k / n
        edge = 0.78 + (0.20 if k % 4 == 2 else 0.10 if k % 2 else 0.0)
        for y, lift in ((-edge, 0.0), (-edge, 0.10), (-0.40, 0.12), (0, 0.13), (0.40, 0.12), (edge, 0.10), (edge, 0.0)):
            points.append(Vector((x, y, thatch_height(x, y, ridge, half_ridge, slope, hip) + lift)))
    for k in range(n):
        for i in range(6):
            a, b = k * 7 + i, (k + 1) * 7 + i
            faces.append([a, b, b + 1, a + 1])
            uvs += [(points[q].x / 1.4, abs(points[q].y) / -1.4 + (0.12 if i in (0, 5) and q % 7 in (0, 6) else 0.4))
                    for q in faces[-1]]
    for end, k in ((-1, 0), (1, n)):
        ring = [k * 7 + i for i in range(7)]
        ring = ring[::-1] if end < 0 else ring
        faces.append(ring)
        uvs += [(points[q].y / 1.4, points[q].z / 1.4) for q in ring]
    m.mesh(points, faces, "thatch", (0.80, 0.74, 0.64), uvs=uvs, soft=50, vary=0.0)
    for side in (-1, 1):  # Hazel rods that hold it.
        path = [Vector((x, side * 0.62, thatch_height(x, 0.62, ridge, half_ridge, slope, hip) + 0.13))
                for x in (-half_ridge, -1.3, 0, 1.3, half_ridge)]
        m.tube(path, [0.03] * 5, "wood", OLD_TIMBER, sides=4, caps=(False, False))


# --- the well ----------------------------------------------------------------

def well():
    """Radius of the wall 1.3 m, 3 m high. The game scales it by its largest
    x, which must stay 1.53 m (the end of the crank)."""
    m = Model("well", 5)
    blocks, rows = 13, 3
    step = 2 * math.pi / blocks
    for row in range(rows):
        for i in range(blocks):
            place = turn(z=math.degrees((i + 0.5 * (row % 2)) * step)) @ move(0, -1.10, row * 0.27)
            wide = 2 * 1.12 * math.tan(step / 2)
            stone(m, 0xADA392, (wide * m.random.uniform(0.94, 1.0), 0.34 + m.random.uniform(-0.02, 0.03), 0.265),
                  place, "xz", 0.045, vary=0.20, grain="x")
    for i in range(blocks):
        place = turn(z=math.degrees((i + 0.25) * step)) @ move(0, -1.09, 0.80)
        stone(m, 0xC0B6A3, (2 * 1.24 * math.tan(step / 2) * 0.985, 0.42, 0.13), place, "x", 0.035, vary=0.12,
              taper=(0.98, 0.94), grain="x")
    # The shaft, seen from above, and the water.
    sides = 16
    ring = lambda r, z: [(r * math.cos(k * 2 * math.pi / sides), r * math.sin(k * 2 * math.pi / sides), z) for k in range(sides)]
    points = ring(0.92, 0.88) + ring(0.92, 0.30)
    faces = [(k, sides + k, sides + (k + 1) % sides, (k + 1) % sides) for k in range(sides)]
    # Smooth, so the masonry of the picture goes around it.
    uvs = [(3 * u / sides, z / 2.0) for k in range(sides) for u, z in ((k + 1, 0.88), (k + 1, 0.30), (k, 0.30), (k, 0.88))]
    m.mesh(points, [f[::-1] for f in faces], "stone", 0x8A8274, uvs=uvs)
    m.mesh(ring(0.93, 0.42), [tuple(range(sides))], "paint", 0x3F86A8, corner=False,
           shade=lambda p: (0.8, 0.9, 1.0) if p.y > 0 else (1, 1, 1))
    m.mesh(ring(1.10, 0.02) + ring(1.10, 0.80), [(k, (k + 1) % sides, sides + (k + 1) % sides, sides + k) for k in range(sides)],
           "block", 0x3E382F)
    # Posts, braces, windlass.
    for s in (-1, 1):
        m.box("wood", TIMBER, (0.17, 0.19, 1.54), move(s * 1.09, 0, 0.90), bevel=0.025)
        m.beam((s * 1.09, 0, 2.05), (s * 0.70, 0, 2.42), 0.10, 0.10, TIMBER)
        for t in (-1, 1):
            m.beam((s * 1.09, 0, 2.02), (s * 1.09, t * 0.52, 2.34), 0.10, 0.09, TIMBER)
    m.box("wood", TIMBER, (2.44, 0.13, 0.15), move(0, 0, 2.42), bevel=0.02)
    m.tube([(-1.24, 0, 1.75), (1.30, 0, 1.75)], [0.085, 0.085], "wood", BOARDS, sides=8)
    m.tube([(-0.30, 0, 1.75), (0.30, 0, 1.75)], [0.125, 0.125], "wood", 0xCDB583, sides=8, scale=0.5)
    m.beam((1.32, 0, 1.79), (1.32, -0.16, 1.47), 0.05, 0.07, IRON, material="iron", bevel=0.01)
    m.tube([(1.31, -0.16, 1.49), (1.53, -0.16, 1.49)], [0.032, 0.032], "wood", BOARDS, sides=6)
    m.tube([(0.02, -0.11, 1.75), (0.02, -0.11, 1.30)], [0.018, 0.018], "wood", 0xCDB583, sides=5, caps=(False, False))
    bucket(m, move(0.02, -0.11, 0.96))
    roof = Gable(1.44, 1.05, 2.87, 0.66, sag=0.03, flare=0.2)
    tiled_roof(m, roof, 4, RED_TILES, segments=5, ridge_tiles=5, board=0.13)
    # A plank with a second bucket on the rim.
    bucket(m, move(-0.62, -0.92, 0.93) @ turn(z=40))
    return m


def bucket(m, place):
    keep = m.at
    m.at = keep @ place
    m.tube([(0, 0, 0), (0, 0, 0.27)], [0.115, 0.155], "wood", BOARDS, sides=10, caps=(True, False), across=2)
    m.tube([(0, 0, 0.27), (0, 0, 0.07)], [0.140, 0.112], "wood", 0x6B4729, sides=10, caps=(False, True), across=2)
    points = [(r * math.cos(k * math.pi / 5), r * math.sin(k * math.pi / 5), 0.27) for r in (0.155, 0.138) for k in range(10)]
    m.mesh(points, [(k, (k + 1) % 10, 10 + (k + 1) % 10, 10 + k) for k in range(10)], "wood", BOARDS)
    for z, r in ((0.055, 0.128), (0.195, 0.150)):
        m.tube([(0, 0, z), (0, 0, z + 0.03)], [r, r + 0.004], "iron", IRON, sides=10, caps=(False, False))
    arch = [(0.15 * math.cos(a), 0, 0.25 + 0.14 * math.sin(a)) for a in [i * math.pi / 6 for i in range(7)]]
    m.tube(arch, [0.010] * 7, "iron", IRON, sides=4, caps=(False, False))
    m.at = keep


ALL = [house, house_stone, house_thatched, well]
