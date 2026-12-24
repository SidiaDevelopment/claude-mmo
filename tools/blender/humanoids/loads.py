"""What the townsfolk carry before them in the clip `carry` (chores.py).

The origin is halfway between the joints `hand_l` and `hand_r`; X runs from the
right hand to the left one, Y up, +Z away from the body. The fists are at
x = +-0.205 and hold from below, so what lies on them is about 0.45 m wide.
Behind z = -0.19 is the belly, below y = -0.13 the thighs of a walker.
The bucket is also held so: no clip has it hanging from one hand.
"""

import math

import numpy as np

import painting as pt
from painting import layers
from shapes import Model
from weapons import ONE

ASH, OAK, IRON = 0x9A7248, 0x6E4A2B, 0x5A5D64
WICKER, DARK_WICKER, LINEN = 0xB28A50, 0x7E5A34, 0xD9C8A4


def wicker(color, seed, row=0.022, stake=0.050):
    """Strands that go over and under upright stakes, every other row shifted."""
    def paint(s):
        level = np.floor(s.y / row)
        over = np.abs(np.sin(np.pi * (s.x / stake + 0.5 * (level % 2))))
        strand = np.sin(np.pi * ((s.y / row) % 1.0))
        s.feel(0.0045 * over**0.7 * strand**0.6 + 0.0005 * np.sin(6 * np.pi * s.y / row), 0.74)
        tone = 0.70 + 0.42 * over**0.7 * strand**0.6 + 0.16 * (pt.noise(np.stack([level, s.x * 6, s.x * 0], -1), 1.0, seed) - 0.5)
        return pt.shade(s.base(color), tone + 0.08 * s.n[..., 1])
    return paint


def basket(m, half=0.225, deep=0.165, low=-0.090, high=0.065, fill=0.030, color=WICKER, seed=301):
    """An oval basket with a rolled rim and two handles; open down to `fill`."""
    k = 0.80
    m.tube("basket", [(0, low, 0, half * k - 0.015, deep * k - 0.015), (0, low + 0.010, 0, half * k, deep * k), (0, (low + high) / 2, 0, half * 0.93, deep * 0.93),
                      (0, high, 0, half, deep), (0, high, 0, half - 0.014, deep - 0.014), (0, fill, 0, half - 0.022, deep - 0.022)],
           wicker(color, seed), ONE, n=18, level=True, caps=(True, False))

    def rope(s):
        strand = np.abs(np.sin(np.pi * (s.y / 0.030 + s.u)))
        s.feel(0.0030 * strand, 0.76)
        return pt.shade(s.base(color), 0.86 + 0.34 * strand)
    around = [(half * math.sin(a), high + 0.002, deep * math.cos(a), 0.013, 0.013) for a in np.linspace(0, 2 * math.pi, 19)]
    m.tube("rim", around, rope, ONE, n=4, front=(0, 1, 0), caps=(False, False))
    for x in (1, -1):
        ear = [(x * (half + 0.006 + 0.020 * math.sin(a)), high + 0.050 * math.sin(a), 0.062 * math.cos(a), 0.010, 0.010) for a in np.linspace(0, math.pi, 6)]
        m.tube("handle", ear, rope, ONE, n=4, front=(x, 0, 0), detail=0.7)


def cover(m, color, y, half=0.200, deep=0.142, bulge=0.030, seed=310):
    """What closes the basket below the things in it."""
    m.ball("cover", (0, y, 0), (half, bulge, deep), pt.cloth(color, folds=0.8, seed=seed), ONE, n=12, rows=4)


def sack():
    """On both arms, sagging between them, its mouth tied up on the left."""
    m = Model("load_sack")

    def paint(s):
        c = pt.cloth(0xB89B6C, folds=0.9, fold_scale=(5, 16, 16), seed=321)(s)
        weave = np.sin(s.x * 2 * np.pi / 0.016) * np.sin(s.y * 2 * np.pi / 0.016)
        # Gathered towards the string.
        pleats = np.sin(s.u * 2 * np.pi * 11) * pt.smooth(0.10, 0.27, s.p[..., 0])
        c = pt.shade(c, 1 + 0.05 * weave + 0.22 * pleats)
        s.h = s.h + pt.weave(s, 0.011, 0.040) + 0.0045 * pleats
        # The mill's mark on the side that shows: a wheel with four spokes.
        x, y = s.p[..., 0] + 0.050, s.p[..., 1] - 0.085
        far = np.hypot(x, y)
        wheel = np.maximum(np.exp(-((far - 0.052) / 0.008) ** 2), (np.minimum(abs(x), abs(y)) < 0.006) * (far < 0.052))
        c = pt.mix(c, pt.rgb(0x7A4030), 0.75 * wheel * (s.n[..., 2] > 0.25))
        return pt.mix(c, pt.rgb(0xEFE6D0), 0.18 * pt.smooth(0.10, 0.20, s.p[..., 1] + 0.05 * pt.noise(s.p, 14, 322)))
    rings = []
    for x, y, deep, top, low in ((-0.290, 0.085, 0.070, 0.045, 0.045), (-0.280, 0.085, 0.125, 0.085, 0.070), (-0.215, 0.085, 0.160, 0.112, 0.082), (-0.110, 0.072, 0.176, 0.120, 0.092), (0.000, 0.060, 0.180, 0.116, 0.096),
                                 (0.110, 0.072, 0.172, 0.118, 0.090), (0.205, 0.090, 0.135, 0.092, 0.076), (0.258, 0.105, 0.068, 0.050, 0.046), (0.280, 0.110, 0.030, 0.028, 0.028), (0.304, 0.120, 0.062, 0.048, 0.044), (0.330, 0.128, 0.078, 0.060, 0.052)):
        rings.append((x, y, 0, deep, top, low, 2.3))

    def rumple(p, a, t):
        k = 1 + 0.035 * math.sin(3 * a + 25 * p[0]) + (0.10 * math.sin(7 * a) if t > 0.72 else 0.0)
        return np.array([p[0], 0.085 + (p[1] - 0.085) * k, p[2] * k])
    m.tube("sack", rings, paint, ONE, n=16, front=(0, 1, 0), shape=rumple)
    m.tube("string", [(0.272, 0.108, 0, 0.034, 0.032), (0.275, 0.109, 0, 0.043, 0.041), (0.287, 0.112, 0, 0.043, 0.041), (0.290, 0.113, 0, 0.034, 0.032)], pt.cloth(0x7E4233, seed=323), ONE, n=8, front=(0, 1, 0))
    return m


def bread():
    m = Model("load_bread")
    basket(m, high=0.050, fill=0.020)
    cover(m, 0xE6D9BC, 0.024)

    def crust(seed):
        def paint(s):
            c = pt.shade(s.base(0xB9783A), 0.86 + 0.34 * pt.cloud(s.p, 22, seed) + 0.10 * s.n[..., 1])
            cut = np.exp(-(((s.v * 4.0) % 1.0 - 0.5) / 0.13) ** 2) * pt.smooth(0.45, 0.85, s.n[..., 1])
            s.feel(0.0025 * pt.cloud(s.p, 45, seed + 1) - 0.0045 * cut, 0.70 + 0.2 * cut)
            return pt.mix(c, pt.rgb(0xE9CB94), 0.85 * cut)
        return paint
    for i, (x, y, z, long, thick, turned) in enumerate(((-0.105, 0.070, 0.055, 0.115, 0.050, (0, 12, 0)), (0.100, 0.070, 0.060, 0.110, 0.048, (0, -16, 0)), (-0.095, 0.070, -0.060, 0.110, 0.050, (0, -14, 0)),
                                                      (0.110, 0.068, -0.055, 0.112, 0.048, (0, 10, 0)), (0.005, 0.118, 0.000, 0.125, 0.052, (0, 24, 0)))):
        # Balls run from pole to pole along Y: lie down first.
        a = math.radians(turned[1])
        path = [(x + math.cos(a) * long * t, y, z - math.sin(a) * long * t, thick * 1.10 * w, thick * w) for t, w in ((-1.0, 0.30), (-0.86, 0.70), (-0.45, 1.0), (0.0, 1.06), (0.45, 1.0), (0.86, 0.70), (1.0, 0.30))]
        m.tube(f"loaf{i}", path, crust(330 + i), ONE, n=9, front=(0, 1, 0))
    return m


def crate():
    m = Model("load_crate")
    x, z, low, high = 0.220, 0.165, -0.085, 0.185
    board = lambda i, color=ASH: pt.wood(color, seed=340 + i)
    m.block("inside", (0, (low + high) / 2, 0), (2 * x - 0.030, high - low - 0.020, 2 * z - 0.030), lambda s: pt.shade(s.base(0x4A321E), np.ones(s.u.shape)), ONE, n=4, detail=0.25)
    height = (high - low) / 3
    for i in range(3):
        y = low + height * (i + 0.5)
        tone = (0xA57C4E, 0x95693C, 0xA0744A)[i]
        for k in (1, -1):
            m.block("board", (0, y, k * (z - 0.008)), (2 * x, height - 0.010, 0.016), board(i + 3 * k, tone), ONE, n=4)
            m.block("end", (k * (x - 0.008), y, 0), (0.016, height - 0.010, 2 * z - 0.034), board(i + 5 * k, tone), ONE, n=4)
    for i in range(3):
        m.block("lid", (0, high + 0.004, (i - 1) * 2 * z / 3), (2 * x + 0.016, 0.018, 2 * z / 3 - 0.008), board(20 + i, (0xA57C4E, 0x986E42, 0xA97F52)[i]), ONE, n=4)
    for a in (1, -1):
        for b in (1, -1):
            m.block("post", (a * (x - 0.024), (low + high) / 2, b * (z + 0.006)), (0.045, high - low, 0.016), layers(board(30, OAK), pt.studs(0.045, 0.045, 0x505258, 0.007), pt.studs(0.045, 0.045, 0x505258, 0.007, from_end=True)), ONE, n=4)
        m.block("batten", (a * 0.130, high + 0.019, 0), (0.045, 0.014, 2 * z), board(31, OAK), ONE, n=4)
    return m


def bucket():
    m = Model("load_bucket")
    def staves(s):
        c, joint = pt.wood(0x8A5D36, seed=351)(s), np.exp(-((((s.u * 14) % 1.0) - 0.5) / 0.06) ** 2)
        s.h = s.h - 0.0030 * joint
        return pt.shade(c, (1 - 0.35 * joint) * (0.92 + 0.16 * pt.noise(np.stack([np.floor(s.u * 14 + 0.5), s.u * 0, s.u * 0], -1), 1.0, 352)))
    r = lambda y: 0.158 + 0.18 * (y + 0.110) / 1.55
    m.tube("staves", [(0, -0.110, 0, 0.150, 0.150), (0, -0.108, 0, r(-0.108), r(-0.108)), (0, 0.160, 0, r(0.160), r(0.160)), (0, 0.160, 0, r(0.160) - 0.018, r(0.160) - 0.018), (0, 0.105, 0, 0.162, 0.162)],
           staves, ONE, n=16, level=True, caps=(True, False))
    ripple = lambda s: pt.wet(s, pt.shade(s.base(0x6C93A0), 0.92 + 0.25 * pt.cloud(s.p, (14, 1, 30), 353, 2)))
    m.tube("water", [(0, 0.108, 0, 0.166, 0.166), (0, 0.112, 0, 0.166, 0.166)], ripple, ONE, n=16, level=True, detail=0.7, caps=(False, True))
    for y in (-0.070, 0.115):
        m.tube("hoop", [(0, y - 0.013, 0, r(y - 0.013), r(y - 0.013)), (0, y - 0.012, 0, r(y) + 0.005, r(y) + 0.005), (0, y + 0.012, 0, r(y) + 0.007, r(y) + 0.007), (0, y + 0.013, 0, r(y + 0.013), r(y + 0.013))],
               pt.metal(0x8A8F98, seed=354), ONE, n=16, level=True, caps=(False, False))
    # The bail lies on the rim, to the front.
    bail = [(0.188 * math.cos(a), 0.166 + 0.018 * math.sin(a), 0.205 * math.sin(a), 0.009, 0.009) for a in np.linspace(0, math.pi, 9)]
    m.tube("bail", bail, pt.metal(IRON, seed=355), ONE, n=5, front=(0, 1, 0))
    for k in (1, -1):
        m.block("ear", (k * 0.188, 0.160, 0), (0.016, 0.055, 0.040), pt.metal(IRON, seed=356), ONE, n=4)
    return m


def firewood():
    m = Model("load_firewood")
    barks = (0x6B4C32, 0x7A5A3C, 0x5E3E26, 0x86684A)

    def log(i):
        rings = lambda s: pt.shade(s.base(0xCBA06A), 0.80 + 0.25 * np.abs(np.sin(np.hypot(s.u - 0.5, s.v) * 40)))

        def bark(s):
            c, rough = pt.wood(barks[i % 4], seed=360 + i)(s), pt.cloud(s.p, (5, 40, 40), 370 + i, 2)
            s.feel(s.h + 0.0100 * rough * (s.ry > 0.040), 0.88)
            return pt.shade(c, 0.80 + 0.40 * rough)
        # The cut ends: the first and last centimetre of the way along.
        return lambda s: pt.mix(bark(s), rings(s), (s.ry < 0.040) * 1.0)
    LIFT = 0.080  # They lie on the arms.
    places = ((-0.050, -0.105, 0.052), (-0.056, 0.000, 0.054), (-0.050, 0.108, 0.050), (0.036, -0.055, 0.050), (0.040, 0.052, 0.056), (0.124, -0.010, 0.052), (0.046, 0.140, 0.034), (0.042, -0.134, 0.036))
    for i, (y, z, r) in enumerate(places):
        y += LIFT
        half, off, lean = 0.262 + 0.030 * math.sin(i * 2.3), 0.022 * math.sin(i * 4.1), 0.012 * math.sin(i * 3.1)
        m.tube(f"log{i}", [(off - half, y - lean, z, r, r * 0.94), (off, y, z + lean, r * 1.04, r), (off + half, y + lean, z, r * 0.96, r)], log(i), ONE, n=7, front=(0, 1, 0))
    cord = pt.cloth(0xB99A5B, seed=380)
    for x in (-0.110, 0.120):
        path = [(x, y + LIFT, z, 0.010, 0.010) for y, z in ((-0.112, 0.0), (-0.106, 0.120), (-0.040, 0.166), (0.060, 0.182), (0.105, 0.090), (0.184, 0.0), (0.105, -0.090), (0.060, -0.178), (-0.040, -0.160), (-0.106, -0.120), (-0.112, 0.0))]
        m.tube("cord", path, cord, ONE, n=5, front=(1, 0, 0), caps=(False, False))
    return m


def fish():
    m = Model("load_fish")
    basket(m, color=DARK_WICKER, seed=391)
    cover(m, 0x6E8290, 0.030, seed=392)

    def scales(seed):
        def paint(s):
            up = pt.smooth(-0.35, 0.65, s.n[..., 1])
            c = pt.mix(s.base(0xD5DAD8), s.base(0x5F7F94), up)
            c = pt.shade(c, 0.90 + 0.28 * pt.cloud(s.p, 45, seed, 2))
            # Scales lie over each other towards the tail.
            size = max(0.009, 4 * s.texel)
            row = np.floor(s.y / size)
            place = np.stack([(s.x / size + 0.5 * (row % 2)) % 1.0 - 0.5, (s.y / size) % 1.0], -1)
            s.feel(0.10 * size * place[..., 1] * pt.smooth(0.55, 0.30, abs(place[..., 0])), 0.34)
            eye = np.exp(-(((s.v - 0.10) / 0.022) ** 2 + ((np.abs(s.u - 0.5) - 0.17) / 0.035) ** 2))
            return pt.mix(c, pt.rgb(0x24252A), np.clip(1.5 * eye, 0, 1))
        return paint
    for i, (x, y, z, turn, long) in enumerate(((-0.075, 0.066, 0.080, 10, 0.300), (0.050, 0.070, 0.030, 188, 0.320), (-0.040, 0.076, -0.035, -8, 0.310), (0.070, 0.066, -0.085, 172, 0.290), (0.000, 0.106, 0.010, 28, 0.330))):
        a = math.radians(turn)
        d = np.array([math.cos(a), 0, -math.sin(a)])
        # From the mouth to the tail, higher than wide; the tail stands out.
        shape = ((0.50, 0.010, 0.012, 0), (0.42, 0.024, 0.026, 0), (0.22, 0.032, 0.036, 0.004), (-0.05, 0.030, 0.034, 0.006), (-0.32, 0.015, 0.018, 0.008), (-0.38, 0.010, 0.014, 0.012), (-0.50, 0.040, 0.008, 0.020))
        m.tube(f"fish{i}", [(x + d[0] * t * long, y + lift, z + d[2] * t * long, wide, thick) for t, wide, thick, lift in shape], scales(393 + i), ONE, n=8, front=(0, 1, 0))
    return m


def vegetables():
    m = Model("load_vegetables")
    basket(m, seed=401)
    cover(m, 0x4F7A38, 0.034, seed=402)

    def leaf(color, seed):
        def paint(s):
            vein = np.abs(np.sin(s.u * 7 * np.pi + 2 * pt.noise(s.p, 30, seed)))
            s.feel(0.0040 * vein, 0.62)
            return pt.shade(s.base(color), 0.78 + 0.45 * vein + 0.12 * s.n[..., 1])
        return paint
    crinkle = lambda p: p * (1 + 0.07 * math.sin(40 * p[0]) * math.sin(38 * p[2]))
    for i, (x, y, z, r) in enumerate(((-0.110, 0.090, 0.030, 0.082), (0.030, 0.092, -0.066, 0.076))):
        m.ball(f"cabbage{i}", (x, y, z), (r, r * 0.86, r), leaf((0x86AE58, 0x7AA552)[i], 403 + i), ONE, n=9, rows=5, shape=crinkle)
    for i, (x, z, turn) in enumerate(((0.050, 0.085, 6), (0.085, 0.045, -10), (0.060, 0.012, 12))):
        a = math.radians(turn)
        way = lambda t: (x + math.cos(a) * t, 0.076 + 0.012 * i, z - math.sin(a) * t)
        m.tube(f"carrot{i}", [(*way(-0.115), 0.004, 0.004), (*way(-0.030), 0.017, 0.017), (*way(0.065), 0.024, 0.024), (*way(0.078), 0.010, 0.010)], pt.cloth(0xD07A32, seed=406 + i), ONE, n=7, front=(0, 1, 0))
        m.tube(f"green{i}", [(*way(0.070), 0.007, 0.007), (way(0.12)[0], 0.092 + 0.012 * i, way(0.12)[2], 0.024, 0.012), (way(0.175)[0], 0.100 + 0.012 * i, way(0.175)[2], 0.008, 0.005)], leaf(0x5E8C40, 409), ONE, n=5, front=(0, 1, 0))
    for i, (x, y, z) in enumerate(((0.155, 0.070, -0.050), (0.125, 0.076, -0.098), (-0.060, 0.082, -0.098), (-0.150, 0.066, -0.060))):
        m.ball(f"apple{i}", (x, y, z), (0.037, 0.034, 0.037), lambda s: pt.wet(s, pt.shade(pt.mix(s.base(0xB5402F), s.base(0xD9A24C), 0.6 * pt.cloud(s.p, 18, 410)), 0.92 + 0.2 * s.v), 0.42), ONE, n=7, rows=5)
    return m


def coal():
    m = Model("load_coal")
    basket(m, color=DARK_WICKER, high=0.075, seed=421)

    def soot(seed):
        def paint(s):
            break_ = pt.noise(s.p, 26, seed)
            s.feel(0.0070 * break_, 0.52 + 0.3 * break_)
            return pt.shade(s.base(0x35343A), 0.75 + 0.55 * break_ + 0.28 * s.n[..., 1])
        return paint
    cover(m, 0x2C2A2E, 0.045, bulge=0.045, seed=422)
    for i in range(11):
        a, far = i * 2.4, 0.13 * math.sqrt((i + 0.3) / 11)
        at = (1.25 * far * math.cos(a), 0.112 - 1.6 * far * far, 0.90 * far * math.sin(a))
        s = 0.052 + 0.012 * math.sin(i * 5.1)
        m.block(f"lump{i}", at, (s * 1.35, s * 1.1, s * 1.2), soot(423 + i), ONE, turned=(35 * math.sin(i * 1.9), 50 * i, 30 * math.cos(i * 2.7)), bevel=0.9, n=4)
    return m


def laundry():
    m = Model("load_laundry")
    basket(m, seed=441)
    cover(m, 0xE9E1CF, 0.050, bulge=0.050, seed=442)
    for i, (x, y, z, rx, ry, rz, color) in enumerate(((-0.085, 0.095, 0.035, 0.115, 0.050, 0.095, 0xEDE5D3), (0.095, 0.092, 0.040, 0.105, 0.048, 0.085, 0x7296B2), (0.085, 0.092, -0.060, 0.110, 0.046, 0.075, 0xE6DBC2), (-0.080, 0.092, -0.065, 0.105, 0.044, 0.070, 0xCC8470), (0.010, 0.136, -0.004, 0.120, 0.044, 0.085, 0xF0E9DA))):
        rumple = lambda p, i=i: p * (1 + 0.12 * math.sin(34 * p[0] + i) * math.sin(41 * p[2] + 2 * i))
        m.ball(f"cloth{i}", (x, y, z), (rx, ry, rz), pt.cloth(color, folds=1.0, fold_scale=(26, 14, 26), seed=443 + i), ONE, n=10, rows=6, shape=rumple)
    # One sleeve hangs over the rim.
    m.tube("sleeve", [(-0.060, 0.120, 0.110, 0.045, 0.018), (-0.065, 0.092, 0.172, 0.044, 0.016), (-0.070, 0.030, 0.188, 0.046, 0.014), (-0.072, -0.040, 0.180, 0.050, 0.014)], pt.cloth(0xEDE5D3, folds=0.9, seed=449), ONE, n=8, front=(0, 0, 1))
    return m


def net():
    """A heap gathered up over both arms, one end hanging down, with cork floats."""
    m = Model("load_net")

    def threads(seed, color):
        def paint(s):
            along, up = s.p[..., 0], s.p[..., 1] + s.p[..., 2]
            lines = [np.exp(-(((((along + k * 0.8 * up) / 0.036) % 1.0) - 0.5) / 0.15) ** 2) for k in (1, -1)]
            s.feel(0.0040 * np.maximum(*lines), 0.88)
            deep = pt.shade(s.base(0x453E2A), 0.70 + 0.7 * pt.cloud(s.p, (9, 24, 24), seed))
            return pt.mix(deep, pt.shade(s.base(color), 0.88 + 0.30 * s.n[..., 1]), 0.85 * np.maximum(*lines))
        return paint

    def heap(seed, flat):
        def shape(p):
            x, y, z = p
            k = 1 + 0.10 * math.sin(17 * x + 23 * z + seed) + 0.08 * math.sin(31 * z - 14 * x + 2 * seed)
            return np.array([x * (1 + 0.05 * math.sin(30 * z + seed)), (y if y > 0 else y * flat) * k, z * k])
        return shape
    m.ball("heap", (0, 0.045, 0.000), (0.275, 0.090, 0.165), threads(460, 0x97865A), ONE, n=16, rows=8, shape=heap(1.0, 0.7))
    m.ball("fold", (-0.050, 0.115, -0.005), (0.185, 0.070, 0.120), threads(461, 0xA08E60), ONE, n=12, rows=6, turned=(0, 14, 6), shape=heap(2.6, 0.7))
    m.tube("end", [(0.090, 0.100, 0.080, 0.095, 0.040), (0.095, 0.060, 0.150, 0.110, 0.034), (0.100, -0.030, 0.182, 0.100, 0.030), (0.092, -0.120, 0.180, 0.075, 0.026), (0.098, -0.195, 0.172, 0.050, 0.020), (0.105, -0.235, 0.168, 0.018, 0.010)],
           threads(464, 0x8A7A4E), ONE, n=9, front=(0, 0, 1))
    rope = [(-0.240, 0.050, 0.085, 0.009, 0.009), (-0.150, 0.068, 0.142, 0.009, 0.009), (-0.040, 0.060, 0.165, 0.009, 0.009), (0.040, 0.085, 0.165, 0.009, 0.009), (0.110, 0.030, 0.196, 0.009, 0.009), (0.150, -0.060, 0.196, 0.009, 0.009), (0.120, -0.170, 0.188, 0.009, 0.009)]
    m.tube("rope", rope, pt.cloth(0xD9C8A4, seed=466), ONE, n=5, front=(0, 1, 0))

    def cork(s):
        pores = pt.cloud(s.p, 50, 465, 2)
        s.feel(0.0030 * pores, 0.86)
        return pt.shade(s.base(0xB9824C), 0.85 + 0.35 * pores)
    for i, (x, y, z) in enumerate(((-0.190, 0.062, 0.122), (-0.085, 0.068, 0.162), (0.012, 0.074, 0.168), (0.122, 0.000, 0.202), (0.142, -0.095, 0.198), (-0.080, 0.185, 0.040), (0.060, 0.160, -0.030))):
        m.ball(f"cork{i}", (x, y, z), (0.026, 0.020, 0.020), cork, ONE, n=6, rows=4)
    return m


ALL = ("sack", "bread", "crate", "bucket", "firewood", "fish", "vegetables", "coal", "laundry", "net")
