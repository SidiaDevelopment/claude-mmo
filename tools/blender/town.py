"""Town dressing: fence, stall, barrel, crate, lamp post, signpost, hay."""

import math

from mathutils import Matrix, Vector

from buildings import BOARDS, DARK_IRON, IRON, OLD_TIMBER, TIMBER
from kit import Model, move, turn


def fence():
    """2 m long along X; sections placed every 2 m join without a gap."""
    m = Model("fence", 61)
    for x in (-0.5, 0.5):
        lean = turn(x=m.random.uniform(-2, 2), y=m.random.uniform(-2, 2))
        m.box("wood", OLD_TIMBER, (0.13, 0.13, 0.90), move(x, 0) @ lean, bevel=0.02)
        m.box("wood", OLD_TIMBER, (0.13, 0.13, 0.09), move(x, 0) @ lean @ move(0, 0, 0.90), bevel=0, taper=(0.15, 0.15))
    for z, y in ((0.32, -0.08), (0.68, -0.085)):
        m.box("wood", BOARDS, (2.0, 0.045, 0.13), move(0, y, z) @ turn(y=0.0), bevel=0.015, vary=0.1)
    for i, x in enumerate((-0.86, -0.22, 0.14, 0.86)):
        h = 0.82 + 0.05 * (i % 2)
        m.prism([(-0.055, 0.08), (0.055, 0.08), (0.055, h), (0, h + 0.07), (-0.055, h)], 0.035, "wood", BOARDS,
                move(x, -0.14) @ turn(y=m.random.uniform(-2.5, 2.5)), grain="z", bevel=0.01, vary=0.12)
    return m


def staves(m, profile, color, sides=12, hoops=()):
    """A barrel: profile = [(z, radius)...]; hoops = [(z, radius)...]."""
    m.tube([(0, 0, z) for z, _ in profile], [r for _, r in profile], "wood", color, sides=sides, caps=(True, False),
           across=2, wobble=lambda i, k: 1.0 + (0.012 if k % 2 else 0.0), scale=1.0)
    top, r = profile[-1]
    n = sides
    inner = r - 0.035
    ring = lambda q, z: [(q * math.cos(k * 2 * math.pi / n), q * math.sin(k * 2 * math.pi / n), z) for k in range(n)]
    points = ring(r, top) + ring(inner, top) + ring(inner, top - 0.05)
    faces = [(k, (k + 1) % n, n + (k + 1) % n, n + k) for k in range(n)]
    faces += [(n + k, n + (k + 1) % n, 2 * n + (k + 1) % n, 2 * n + k) for k in range(n)]
    faces.append(tuple(range(2 * n, 3 * n)))
    m.mesh(points, faces, "wood", color, vary=0.0)
    for z, q in hoops:
        m.tube([(0, 0, z - 0.03), (0, 0, z + 0.03)], [q, q], "iron", IRON, sides=sides, caps=(False, False),
               corner=True)
        points = ring(q, z + 0.03) + ring(q - 0.03, z + 0.03)
        m.mesh(points, [(k, (k + 1) % n, n + (k + 1) % n, n + k) for k in range(n)], "iron", IRON)


def barrel():
    m = Model("barrel", 62)
    curve = [(0.0, 0.275), (0.12, 0.315), (0.32, 0.350), (0.48, 0.358), (0.64, 0.350), (0.83, 0.315), (0.95, 0.275)]
    staves(m, curve, 0x9A6A40, sides=14, hoops=((0.10, 0.325), (0.31, 0.362), (0.65, 0.362), (0.85, 0.325)))
    m.box("wood", 0x7A5230, (0.10, 0.46, 0.025), move(0, 0, 0.90), bevel=0)
    return m


def crate():
    """0.8 m cube."""
    m = Model("crate", 63)
    s = 0.80
    m.box("wood", 0x6E4A2B, (s - 0.10, s - 0.10, s - 0.08), move(0, 0, 0.03), bevel=0)
    for angle in (0, 90, 180, 270):
        m.at = turn(z=angle)
        for i in range(4):
            m.box("wood", 0xA57748, (s - 0.12, 0.03, 0.155), move(0, -s / 2 + 0.045, 0.075 + i * 0.165), bevel=0.01, vary=0.14)
        m.beam((-0.27, -s / 2 + 0.02, 0.13), (0.27, -s / 2 + 0.02, 0.67), 0.03, 0.10, 0x8F6239, up=(0, -1, 0), bevel=0.01)
        m.box("wood", 0x8F6239, (0.10, 0.10, s), move(-s / 2 + 0.05, -s / 2 + 0.05), bevel=0.015)
        for z in (0.0, s - 0.10):
            m.box("wood", 0x8F6239, (s - 0.18, 0.045, 0.10), move(0, -s / 2 + 0.0225, z), bevel=0.012)
    m.at = Matrix.Identity(4)
    for i in range(4):
        m.box("wood", 0xA57748, (0.155, s - 0.10, 0.03), move(-0.2475 + i * 0.165, 0, s - 0.04), bevel=0, vary=0.14)
    return m


def produce(m, x, y, z, color, size, layers=2):
    """An open box of fruit on the counter."""
    w, d = 0.56, 0.44
    m.box("wood", 0xA57748, (w, d, 0.05), move(x, y, z), bevel=0)
    for s in (-1, 1):
        m.box("wood", 0xA57748, (w, 0.03, 0.16), move(x, y + s * d / 2, z), bevel=0)
        m.box("wood", 0xA57748, (0.03, d, 0.16), move(x + s * w / 2, y, z), bevel=0)
    nx, ny = int(w / size / 1.05), int(d / size / 1.05)
    for layer in range(layers):
        for i in range(nx - layer):
            for j in range(ny - layer):
                at = (x + (i - (nx - layer - 1) / 2) * size * 1.02 + m.random.uniform(-0.01, 0.01),
                      y + (j - (ny - layer - 1) / 2) * size * 1.02 + m.random.uniform(-0.01, 0.01),
                      z + 0.10 + layer * size * 0.62)
                m.blob("paint", color, (size / 2, size / 2, size * 0.46), move(*at), detail=1 if size > 0.12 else 1,
                       vary=0.16, soft=80)


def market_stall():
    """2.8 m wide, 1.7 m deep; the counter faces the front."""
    m = Model("market_stall", 64)
    for x in (-1.25, 1.25):
        m.box("wood", TIMBER, (0.11, 0.11, 2.12), move(x, -0.62), bevel=0.02)
        m.box("wood", TIMBER, (0.11, 0.11, 2.52), move(x, 0.66), bevel=0.02)
        m.beam((x, -0.80, 2.02), (x, 0.80, 2.48), 0.08, 0.08, TIMBER)
        m.beam((x, -0.62, 0.72), (x, 0.66, 0.72), 0.08, 0.10, TIMBER)
    for y, z in ((-0.62, 2.05), (0.66, 2.42)):
        m.box("wood", TIMBER, (2.6, 0.08, 0.10), move(0, y, z), bevel=0.015)
    # Counter: front boards and top.
    for i in range(9):
        w = 2.42 / 9
        m.box("wood", BOARDS, (w - 0.012, 0.04, 0.80), move(-1.21 + w * (i + 0.5), -0.60, 0.06), bevel=0.01, vary=0.12)
    for i in range(4):
        m.box("wood", 0xA57748, (2.72, 0.235, 0.05), move(0, -0.68 + i * 0.24, 0.86), bevel=0.012, vary=0.10)
    produce(m, -0.88, -0.36, 0.91, 0xC23B2C, 0.125)
    produce(m, -0.22, -0.36, 0.91, 0xE39A2E, 0.135)
    produce(m, 0.44, -0.36, 0.91, 0x8DAA3C, 0.150)
    for i, (x, y) in enumerate(((0.98, -0.44), (1.10, -0.24), (0.90, -0.22))):  # Loaves.
        m.blob("paint", 0xC48A4A, (0.15, 0.09, 0.075), move(x, y, 0.97) @ turn(z=20 + 50 * i), detail=1, soft=80, vary=0.1)
    # The awning: sagging between the poles, scalloped in front.
    nx, ny = 14, 5
    points, faces, uvs = [], [], []
    for layer in (0.0, -0.025):
        for j in range(ny + 1):
            for i in range(nx + 1):
                x, t = -1.40 + 2.80 * i / nx, j / ny
                y = 0.86 - 1.86 * t
                z = 2.67 - 0.52 * t - 0.045 * math.sin(math.pi * t) * (0.6 + 0.4 * math.cos(x * 5)) + layer
                points.append((x, y, z))
        for i in range(nx + 1):  # The valance.
            x = -1.40 + 2.80 * i / nx
            points.append((x, -1.02 + (0.0 if layer == 0 else 0.03), 2.15 - (0.20 if i % 2 else 0.27)))
    width = nx + 1
    size = (ny + 2) * width
    for layer in (0, 1):
        for j in range(ny + 1):
            for i in range(nx):
                a = layer * size + j * width + i
                quad = [a, a + width, a + width + 1, a + 1]
                uv = [((q % size % width) / nx * 1.75, 1 - (q % size // width) * 0.19) for q in quad]
                faces.append(quad if layer == 0 else quad[::-1])
                uvs += uv if layer == 0 else uv[::-1]
    m.mesh(points, faces, "cloth", uvs=uvs, soft=50, vary=0.0)
    # Goods behind and beside.
    m.box("wood", 0x8F6239, (0.55, 0.42, 0.40), move(-0.80, 0.42), bevel=0.015)
    for x, y, r, color in ((0.35, 0.40, 0.21, 0xC9B187), (0.82, 0.44, 0.19, 0xBDA57C)):  # Sacks.
        m.tube([(x, y, 0), (x, y, 0.14), (x, y, 0.36), (x, y, 0.47), (x + 0.02, y, 0.56)],
               [r * 0.85, r * 1.05, r * 0.9, r * 0.35, r * 0.5], "plaster", color, sides=9, wobble=0.06, soft=70, across=1)
    return m


def lamp_post():
    m = Model("lamp_post", 65)
    m.box("block", 0xA39A8B, (0.46, 0.46, 0.22), bevel=0.04)
    m.box("wood", TIMBER, (0.17, 0.17, 2.70), move(0, 0, 0.18), bevel=0.03, taper=(0.85, 0.85))
    m.box("wood", TIMBER, (0.24, 0.24, 0.10), move(0, 0, 2.86), bevel=0.02, taper=(0.4, 0.4))
    m.box("wood", TIMBER, (0.86, 0.10, 0.11), move(0.27, 0, 2.58), bevel=0.02)
    m.beam((0.05, 0, 2.18), (0.44, 0, 2.58), 0.08, 0.09, TIMBER)
    x = 0.58
    m.tube([(x, 0, 2.60), (x, 0, 2.40)], [0.014, 0.014], "dark_iron", DARK_IRON, sides=4)
    m.box("dark_iron", DARK_IRON, (0.33, 0.33, 0.14), move(x, 0, 2.28), bevel=0, taper=(0.18, 0.18))
    m.box("dark_iron", DARK_IRON, (0.29, 0.29, 0.04), move(x, 0, 2.25), bevel=0.008)
    m.box("glow", 0xFFFFFF, (0.19, 0.19, 0.30), move(x, 0, 1.95), bevel=0, taper=(1.15, 1.15), corner=False)
    for a in (-1, 1):
        for b in (-1, 1):
            m.beam((x + a * 0.105, b * 0.105, 1.94), (x + a * 0.122, b * 0.122, 2.26), 0.026, 0.026, DARK_IRON, material="dark_iron",
                   bevel=0)
    m.box("dark_iron", DARK_IRON, (0.26, 0.26, 0.045), move(x, 0, 1.91), bevel=0.008)
    m.box("dark_iron", DARK_IRON, (0.10, 0.10, 0.04), move(x, 0, 1.87), bevel=0)
    return m


def signpost():
    """Two empty boards, pointing to +X and -X."""
    m = Model("signpost", 66)
    m.box("wood", TIMBER, (0.15, 0.15, 2.25), move(0, 0) @ turn(y=1.5), bevel=0.025)
    m.box("wood", TIMBER, (0.20, 0.20, 0.12), move(0.055, 0, 2.23), bevel=0, taper=(0.1, 0.1))
    for z, s, angle, tilt in ((1.72, 1, 8, -3), (1.32, -1, -6, 2)):
        outline = [(-0.28, 0), (0.62, 0), (0.84, 0.15), (0.62, 0.30), (-0.28, 0.30)]
        if s < 0:
            outline = [(-x, y) for x, y in outline][::-1]
        place = move(0.03, -0.13, z) @ turn(y=tilt, z=angle)
        m.prism(outline, 0.05, "wood", 0xB08652, place, bevel=0.014, vary=0.1)
        for x in (-0.03, 0.03):
            m.box("iron", IRON, (0.03, 0.02, 0.03), place @ move(x, -0.008, 0.14), bevel=0)
    for x, y, r in ((0.17, -0.10, 0.13), (-0.15, -0.08, 0.15), (0.0, 0.17, 0.14)):  # Stones that hold it.
        m.blob("rock", 0x9A958C, (r, r * 0.9, r * 0.8), move(x, y, r * 0.35), detail=1, rough=0.12, soft=0)
    return m


def hay_bale():
    """A round bale lying on its side, 1.3 m across; its axis is X."""
    m = Model("hay_bale", 67)
    radius, half, sides = 0.65, 0.55, 18
    points, faces, uvs = [], [], []
    profile = [(-half - 0.03, 0.0), (-half - 0.02, 0.36), (-half, 0.60), (-half + 0.07, radius), (0, radius + 0.015),
               (half - 0.07, radius), (half, 0.60), (half + 0.02, 0.36), (half + 0.03, 0.0)]
    for x, r in profile:
        for k in range(sides):
            a = 2 * math.pi * k / sides
            q = r * (1 + m.random.uniform(-0.018, 0.018))
            z = radius + q * math.sin(a)
            points.append((x, q * math.cos(a), max(z, 0.0) if z > 0.045 else 0.0))
    for i in range(len(profile) - 1):
        end = i in (0, 1, len(profile) - 2, len(profile) - 3)
        for k in range(sides):
            j = (k + 1) % sides
            faces.append((i * sides + k, i * sides + j, (i + 1) * sides + j, (i + 1) * sides + k))
            for kk, ii in ((k, i), (k + 1, i), (k + 1, i + 1), (k, i + 1)):
                if end:  # Rolled up: the straw runs around the middle.
                    uvs.append((profile[ii][1] / 1.4 * 1.5, kk / sides * 2))
                else:
                    uvs.append((profile[ii][0] / 1.4, kk / sides * 3))
    m.mesh(points, faces, "thatch", (1.0, 0.97, 0.88), uvs=uvs, soft=50, vary=0.0)
    for x in (-0.27, 0.27):
        path = [(x, 0.668 * math.cos(a), max(radius + 0.668 * math.sin(a), 0.012)) for a in
                [2 * math.pi * k / sides for k in range(sides + 1)]]
        m.tube(path, [0.017] * (sides + 1), "wood", 0xA8894F, sides=4, caps=(False, False))
    return m


ALL = [fence, market_stall, barrel, crate, lamp_post, signpost, hay_bale]
