"""Three weapons to be held at the joint `hand_r`.

The origin is the middle of the grip. The blade points along +Y, its flat
sides face +X and -X, the cutting edge faces +Z.
"""

import math

import numpy as np

import painting as pt
from painting import layers, rgb
from shapes import Model, spline

ONE = "hand_r"


def blade(m, name, rows, paint, sub=1, ridge=1.0, detail=1.0, bevel=0.55):
    """rows: (height, middle z, half depth to the edge, to the back, half
    thickness). A six-sided section with ground edges."""
    rows = spline(np.array(rows, float), sub)
    grid = np.zeros((len(rows) + 2, 9, 3))
    for r, (y, z, front, back, thick) in enumerate(rows):
        corner = [(0, -back), (thick * 0.95, -back * bevel), (thick * ridge, 0), (thick * 0.95, front * bevel), (0, front),
                  (-thick * 0.95, front * bevel), (-thick * ridge, 0), (-thick * 0.95, -back * bevel), (0, -back)]
        for c, (x, dz) in enumerate(corner):
            grid[r + 1, c] = (x, y, z + dz)
    grid[0] = (0, rows[0][0], rows[0][1])
    grid[-1] = (0, rows[-1][0], rows[-1][1])
    return m._add(name, grid, paint, ONE, detail, True, False)


def grip(m, wrap, low=-0.080, high=0.075, thick=0.0165, cord=None):
    rings = [(0, low, 0, thick * 0.95, thick * 1.1)]
    count = 8
    for i in range(count):
        y = low + (high - low) * (i + 0.5) / count
        swell = 1 + 0.10 * math.sin(math.pi * (i + 0.5) / count)
        rings.append((0, y - 0.0045, 0, thick * swell * 0.93, thick * swell * 1.08))
        rings.append((0, y + 0.0015, 0, thick * swell * 1.06, thick * swell * 1.22))
    rings.append((0, high, 0, thick * 0.95, thick * 1.1))
    m.tube("grip", rings, wrap, ONE, n=8, level=True, caps=(False, False))


def steel_blade(color, edge=0xE6ECF2, fuller=None, nicks=0.0, rust=0.0):
    base = pt.metal(color, seed=61, rust=rust)

    def paint(s):
        c = base(s)
        # Around the section: 0 and 1 the back, 0.5 the edge.
        near = np.abs(s.u - 0.5)
        ground = pt.smooth(0.145, 0.115, near)
        # Beaten flat, then ground along the edge: long fine marks across it.
        s.h = 0.45 * s.h + 0.00012 * ground * pt.noise(s.p, (1, 260, 30), 67) - 0.0004 * np.exp(-((near - 0.140) / 0.012) ** 2)
        s.turn(ground, rough=0.24)
        c = pt.mix(c, rgb(edge), pt.smooth(0.145, 0.115, near) * 0.75)
        c = pt.shade(c, 1 - 0.28 * np.exp(-((near - 0.140) / 0.012) ** 2))
        c = pt.shade(c, 1 + 0.10 * pt.smooth(0.2, 1.0, s.v))
        if fuller:
            z = s.p[..., 2]
            a, b, width = fuller
            on = pt.smooth(width, width * 0.8, abs(z)) * pt.smooth(b, b - 0.02, s.p[..., 1]) * pt.smooth(a, a + 0.01, s.p[..., 1])
            s.h = s.h - 0.0017 * on * (1 - (np.minimum(abs(z), width) / width) ** 2)
            c = pt.shade(c, 1 - 0.34 * on + 0.22 * on * pt.smooth(0, width, z))
        if nicks:
            nick = pt.smooth(0.72, 0.8, pt.noise(s.p, (1, 130, 1), 66)) * pt.smooth(0.10, 0.03, near)
            s.h = s.h - 0.0008 * nicks * nick
            c = pt.mix(c, rgb(0x59606A), nicks * nick)
        return c
    return paint


def sword():
    """Plain, straight, honest: 1 m long."""
    m = Model("sword")
    m.soft = 28
    brass = pt.metal(0xB98F45, seed=63)
    grip(m, layers(pt.leather(0x5E3B24, seed=64, worn=0.4)))
    m.ball("pommel", (0, -0.100, 0), (0.021, 0.024, 0.027), brass, ONE, n=10, rows=7)
    m.ball("knob", (0, -0.1225, 0), (0.008, 0.006, 0.008), brass, ONE, n=6, rows=4)
    m.tube("guard", [(0, 0.098, -0.126, 0.010, 0.010), (0, 0.095, -0.120, 0.0155, 0.0155), (0, 0.092, -0.108, 0.013, 0.012),
                     (0, 0.085, -0.050, 0.0125, 0.0105), (0, 0.083, -0.022, 0.020, 0.0165), (0, 0.083, 0.022, 0.020, 0.0165),
                     (0, 0.085, 0.050, 0.0125, 0.0105), (0, 0.092, 0.108, 0.013, 0.012), (0, 0.095, 0.120, 0.0155, 0.0155),
                     (0, 0.098, 0.126, 0.010, 0.010)],
           brass, ONE, n=8, front=(0, 1, 0))
    m.tube("collar", [(0, 0.073, 0, 0.020, 0.023), (0, 0.078, 0, 0.023, 0.027), (0, 0.086, 0, 0.023, 0.027)], brass, ONE, n=8, level=True)
    blade(m, "blade", [(0.092, 0, 0.0315, 0.0315, 0.0085), (0.110, 0, 0.0315, 0.0315, 0.0085), (0.30, 0, 0.030, 0.030, 0.0080),
                       (0.55, 0, 0.0275, 0.0275, 0.0072), (0.76, 0, 0.0255, 0.0255, 0.0062), (0.835, 0, 0.021, 0.021, 0.0055),
                       (0.880, 0, 0.012, 0.012, 0.0040), (0.905, 0, 0.0015, 0.0015, 0.0012)],
          two_edges(steel_blade(0xB4BCC6, fuller=(0.10, 0.62, 0.0085), nicks=0.4)), detail=1.2)
    return m


def two_edges(paint):
    def both(s):
        # The other half of the section is a mirror image: the back cuts too.
        real = s.u
        s.u = 0.5 + np.minimum(np.minimum(real, 1 - real), np.abs(real - 0.5))
        c = paint(s)
        s.u = real
        return c
    return both


def saber():
    """Curved, broad towards the tip, with a bow round the knuckles."""
    m = Model("saber")
    m.soft = 28
    brass = pt.metal(0xC79A3C, seed=71)
    grip(m, pt.leather(0x2B3440, seed=72, worn=0.35))
    m.tube("pommel", [(0, -0.120, 0.004, 0.006, 0.008), (0, -0.116, 0.004, 0.015, 0.019), (0, -0.100, 0.002, 0.021, 0.026),
                      (0, -0.086, 0, 0.018, 0.022), (0, -0.078, 0, 0.017, 0.020)], brass, ONE, n=10, level=True)
    m.tube("cross", [(0, 0.100, -0.072, 0.009, 0.010), (0, 0.095, -0.066, 0.0125, 0.0135), (0, 0.086, -0.045, 0.0095, 0.0105),
                     (0, 0.083, -0.018, 0.012, 0.026), (0, 0.083, 0.020, 0.012, 0.028), (0, 0.083, 0.050, 0.0095, 0.016),
                     (0, 0.079, 0.072, 0.0085, 0.013), (0, 0.066, 0.083, 0.0075, 0.012), (0, 0.030, 0.086, 0.0070, 0.0125),
                     (0, -0.020, 0.081, 0.0070, 0.0125), (0, -0.065, 0.062, 0.0065, 0.0110), (0, -0.092, 0.034, 0.0065, 0.0095),
                     (0, -0.100, 0.012, 0.0065, 0.0090)],
           brass, ONE, n=8, front=(1, 0, 0), detail=0.9)
    curve = lambda y: 0.022 * math.sin(max(0, y - 0.09) * 4.2) - 0.195 * max(0.0, (y - 0.10) / 0.85) ** 2.2
    rows = [(0.090, 0.024, 0.021, 0.0080), (0.18, 0.024, 0.021, 0.0080), (0.30, 0.025, 0.021, 0.0076), (0.42, 0.026, 0.021, 0.0072),
            (0.54, 0.029, 0.022, 0.0068), (0.64, 0.035, 0.025, 0.0064), (0.700, 0.041, 0.027, 0.0060), (0.712, 0.041, 0.033, 0.0058),
            (0.77, 0.040, 0.026, 0.0054), (0.84, 0.032, 0.018, 0.0046), (0.90, 0.018, 0.009, 0.0034), (0.945, 0.0015, 0.0015, 0.0012)]
    m_rows = [(y, curve(y), a, b, t) for y, a, b, t in rows]

    def dark_back(s, c):
        near = np.abs(s.u - 0.5)
        c = pt.mix(c, rgb(0x4C5A70) * (0.8 + 0.4 * pt.cloud(s.p, 30, 74)[..., None]), pt.smooth(0.30, 0.34, near) * 0.85)
        return c
    blade(m, "blade", m_rows, layers(steel_blade(0xC3CCD6, nicks=0.7), dark_back), detail=1.2)
    # A red rag tied to the pommel.
    m.sheet("rag", lambda u, v: ((u - 0.5) * 0.020 * (1 - 0.3 * v), -0.104 - 0.066 * v, -0.018 - 0.030 * v + 0.007 * math.sin(v * 5)), 2, 5, 0.004,
            pt.cloth(0x8E2F28, seed=75, folds=0.8, fold_scale=(60, 30, 60)), ONE)
    return m


def fang_blade():
    """A giant fang, carved; hooked teeth along the edge, runes that glow."""
    m = Model("fang_blade")
    m.soft = 34
    m.glow_color = (1.0, 0.165, 0.07)
    bone_color = 0xE8DCBC
    base = pt.shade

    def bone(s):
        c = base(s.base(bone_color), 0.92 + 0.30 * (pt.cloud(s.p, (40, 7, 40), 81) - 0.5) + 0.06 * s.n[..., 1])
        crack = pt.smooth(0.035, 0.012, abs(pt.noise(s.p, (60, 11, 60), 83) - 0.5)) * pt.smooth(0.45, 0.7, pt.cloud(s.p, 14, 84))
        c = pt.shade(c, 1 - 0.38 * crack)
        s.feel(0.0030 * pt.cloud(s.p, (40, 7, 40), 81) - 0.0016 * crack + 0.0005 * pt.cloud(s.p, (150, 30, 150), 86, 2), 0.52 + 0.3 * crack)
        c = pt.mix(c, rgb(0x8A6A45), pt.smooth(0.30, 0.09, s.p[..., 1]) * 0.65)
        near = np.abs(s.u - 0.5)
        c = pt.mix(c, rgb(0xFFF7E2), pt.smooth(0.13, 0.05, near) * 0.8 * (s.width > 0.05))
        return pt.mix(c, rgb(0xB79C6E), pt.smooth(0.34, 0.44, near) * 0.55 * (s.width > 0.05))

    fur = pt.hair(0x4A3A3C, strands=260)
    iron = pt.metal(0x50474E, seed=85)
    grip(m, pt.leather(0x4A2A2E, seed=82, worn=0.4))
    m.tube("pommel", [(0, -0.128, 0.022, 0.003, 0.003), (0, -0.118, 0.016, 0.010, 0.010), (0, -0.104, 0.006, 0.018, 0.019),
                      (0, -0.090, 0.0, 0.021, 0.023), (0, -0.078, 0, 0.019, 0.021)], bone, ONE, n=8, level=True)
    m.tube("socket", [(0, 0.066, 0, 0.021, 0.026), (0, 0.072, 0, 0.030, 0.040), (0, 0.092, 0, 0.034, 0.056), (0, 0.118, 0, 0.030, 0.060),
                      (0, 0.126, 0, 0.022, 0.052)], layers(iron, pt.studs(0.030, 0.030, color=0x8A7F88, radius=0.004)), ONE, n=10, level=True)
    # Guard: two hooked fangs.
    for k in (1, -1):
        m.tube("horn", [(0, 0.086, 0.040 * k, 0.017, 0.017), (0, 0.090, 0.072 * k, 0.0155, 0.0155), (0, 0.106, 0.102 * k, 0.012, 0.012),
                        (0, 0.134, 0.122 * k, 0.008, 0.008), (0, 0.166, 0.126 * k, 0.001, 0.001)], bone, ONE, n=6, front=(0, 1, 0))
    # Fur tied under the guard.
    for i in range(7):
        a = 2 * math.pi * i / 7
        x, z = math.sin(a), math.cos(a)
        m.tube(f"fur{i}", [(x * 0.017, 0.074, z * 0.021, 0.008, 0.006), (x * 0.026, 0.062, z * 0.032, 0.010, 0.006),
                           (x * 0.029, 0.045, z * 0.036, 0.007, 0.004), (x * 0.026, 0.028, z * 0.034, 0.001, 0.001)], fur, ONE, n=4, front=(x, 0, z), detail=0.8)
    curve = lambda y: 0.052 * math.sin(min(1.0, (y - 0.10) / 0.62) * math.pi * 0.62) - 0.235 * max(0.0, (y - 0.30) / 0.65) ** 2.0
    rows, half = [], lambda y: float(np.interp(y, [0.10, 0.20, 0.34, 0.50, 0.66, 0.80, 0.90, 0.955], [0.044, 0.056, 0.060, 0.054, 0.043, 0.027, 0.012, 0.0015]))
    thick = lambda y: float(np.interp(y, [0.10, 0.34, 0.66, 0.90, 0.955], [0.020, 0.0175, 0.0125, 0.006, 0.0015]))
    # The edge is broken into notches that hook back towards the hand.
    teeth = [0.205, 0.315, 0.425, 0.530, 0.630]
    for y in sorted([0.105, 0.150, 0.70, 0.76, 0.82, 0.88, 0.92, 0.955] + [t + d for t in teeth for d in (-0.022, 0.0, 0.010, 0.055)]):
        front = half(y)
        for t in teeth:
            if abs(y - t) < 1e-6:
                front *= 1.38
            elif abs(y - t - 0.010) < 1e-6:
                front *= 0.80
        rows.append((y, curve(y), front, half(y), thick(y)))
    blade(m, "blade", rows, bone, detail=1.1, ridge=1.0, bevel=0.5)
    # Runes, a little above both sides.
    for i, y in enumerate((0.185, 0.290, 0.400, 0.505, 0.600)):
        z = curve(y) - 0.006
        t = thick(y)
        for a, b in ((((-0.020, -0.016), (0.022, 0.006))), (((0.022, 0.006), (-0.004, 0.018)))):
            (y0, z0), (y1, z1) = a, b
            k = 1 - 0.09 * i
            part = m.block(f"rune{i}", (0, y + (y0 + y1) / 2 * k, z + (z0 + z1) / 2 * k), (2 * t + 0.0030, math.hypot(y1 - y0, z1 - z0) * k + 0.004, 0.0062 * k),
                           lambda s: s.base(0xFF7040), ONE, turned=(math.degrees(math.atan2(z1 - z0, y1 - y0)), 0, 0), n=4, detail=0.3)
            part.glow = True
    return m
