"""The player: an adventurer in light armour. Blue tunic, leather breastplate,
steel shoulders, a short cape (the player is mostly seen from behind)."""

import math

import numpy as np

import human as h
import painting as pt
from painting import layers, rgb
from rig import Skeleton, rot, smooth
from shapes import Model

BLUE, DEEP, GOLD = 0x4C7391, 0x35546C, 0xB08A3E
LEATHER, DARK, STEEL = 0x7A4F30, 0x553520, 0x9AA0A8
CREAM, SAND, SKIN, HAIR = 0xD3BF97, 0x94805C, 0xD9A47C, 0x7A4A28

TRUNK = h.full([
    (0, 0.845, 0.000, 0.120, 0.080, 0.092, 2.3), (0, 0.900, 0.000, 0.152, 0.098, 0.112, 2.3),
    (0, 0.960, 0.000, 0.154, 0.102, 0.110, 2.3), 
    (0, 1.080, 0.000, 0.132, 0.098, 0.088, 2.3), (0, 1.150, 0.000, 0.142, 0.108, 0.094, 2.3),
    (0, 1.230, 0.000, 0.163, 0.124, 0.108, 2.35), (0, 1.300, 0.000, 0.178, 0.128, 0.118, 2.4),
    (0, 1.360, -0.004, 0.180, 0.114, 0.118, 2.4), (0, 1.405, -0.008, 0.162, 0.094, 0.106, 2.3),
    (0, 1.440, -0.012, 0.118, 0.074, 0.088, 2.2), (0, 1.468, -0.014, 0.076, 0.058, 0.070, 2.0),
    (0, 1.480, -0.014, 0.060, 0.050, 0.060, 2.0)])


def build():
    s = Skeleton(cape=True)
    m = Model("player")
    m.glow_color = None
    at_trunk = h.surface(TRUNK)

    blue = pt.cloth(BLUE, seed=2)
    brown = pt.leather(LEATHER)
    dark = pt.leather(DARK, seed=6)
    steel = pt.metal(STEEL)
    gold = pt.metal(GOLD, seed=9)
    glove = pt.leather(0x5E3E27, seed=7, worn=0.35)

    # --- body and clothes
    h.head(m, h.face(SKIN, iris=0x3F78A0, brow=0x5B3419, stubble=0x6A4A38), jaw=1.0)
    m.tube("trunk", TRUNK, blue, h.TORSO, n=16, sub=1, level=True, caps=(True, False), detail=0.8)
    h.trousers(m, layers(pt.cloth(SAND, folds=0.6, dirt=0.3, seed=4), pt.gradient(0.35, 0.95, 0.85)), wide=1.0)
    h.boots(m, pt.leather(DARK, worn=0.6, seed=12), top=0.43,
            cuff=layers(pt.leather(LEATHER, seed=13, worn=0.6), pt.stitches(0.115)))
    for side in ("_l", "_r"):
        h.hand(m, s, glove, side, open_=0.60 if side == "_l" else 0.0)

    # Skirt of the tunic, slit at the sides, with a golden hem.
    def ripple(p, a, t):
        y = p[1]
        amount = float(smooth(0.98, 0.72, y))
        out = np.array([p[0], 0, p[2]]) / max(np.hypot(p[0], p[2]), 1e-6)
        return p + out * amount * (0.010 * math.sin(7 * a + 0.6) + 0.004 * math.sin(13 * a))
    skirt = h.full([
        (0, 1.060, 0, 0.141, 0.103, 0.098, 2.3), (0, 0.985, 0, 0.163, 0.118, 0.122, 2.3),
        (0, 0.910, 0, 0.186, 0.138, 0.146, 2.3), (0, 0.830, 0, 0.202, 0.156, 0.166, 2.3),
        (0, 0.750, 0, 0.214, 0.170, 0.182, 2.3), (0, 0.690, 0, 0.222, 0.180, 0.192, 2.3),
        (0, 0.684, 0, 0.217, 0.175, 0.187, 2.3), (0, 0.730, 0, 0.202, 0.160, 0.172, 2.3)])
    m.tube("skirt", skirt, layers(pt.cloth(BLUE, folds=0.75, fold_scale=(20, 2.5, 20), seed=3),
                                  pt.band(GOLD, 0.050, 0.074, from_end=True), pt.gradient(0.66, 1.0, 0.8)),
           h.SKIRT, n=24, level=True, shape=ripple, caps=(False, False))

    # Leather breastplate with an upper and lower rim.
    plate = [(y, 0.010 + e) for y, e in ((1.035, 0.004), (1.040, 0.009), (1.062, 0.008), (1.070, 0.002), 
                                        (1.160, 0.003), (1.250, 0.005), (1.335, 0.005), (1.342, 0.011),
                                        (1.358, 0.010), (1.362, 0.003))]
    rings = []
    for y, e in plate:
        right, front, back = at_trunk(90, y, e), at_trunk(0, y, e), at_trunk(180, y, e)
        rings.append((0, y, 0, right[0], front[2], -back[2], 2.4))
    m.tube("plate", rings, layers(pt.leather(LEATHER, seed=15, worn=0.55), pt.groove(0.17), pt.groove(0.10),
                                  pt.stitches(0.045), pt.stitches(0.062, from_end=True),
                                  pt.studs(0.013, 0.050), centre_seam), h.TORSO, n=20, level=True, caps=(False, False))
    # Shoulder straps, over the front and the back.
    def strap(u, v):
        x = 0.098 + 0.045 * (u - 0.5) - 0.012 * math.sin(math.pi * v)
        a = v * math.pi
        y = 1.345 + 0.113 * math.sin(a) ** 0.75 - 0.10 * abs(x - 0.09)
        z = 0.132 * math.cos(a) if a < math.pi / 2 else 0.122 * math.cos(a)
        return (x, y, z)
    m.sheet("strap", strap, 2, 9, 0.012,
            layers(dark, pt.stitches(0.006, axis="x"), pt.stitches(0.006, axis="x", from_end=True)), h.TORSO, mirror=True, back_too=False)

    # Belt, buckle, pouches.
    belt = [(0, y, 0, 0.147 + e, 0.108 + e, 0.104 + e, 2.3) for y, e in
            ((0.993, 0.004), (0.996, 0.018), (1.020, 0.021), (1.044, 0.015), (1.047, 0.000))]
    m.tube("belt", belt, layers(dark, pt.studs(0.033, 0.042)), lambda k, p: k.torso(p), n=20, level=True, caps=(False, False))
    m.block("buckle", (0, 1.020, 0.133), (0.066, 0.056, 0.014), gold, h.TORSO, bevel=0.5)
    m.block("buckle2", (0, 1.020, 0.139), (0.036, 0.028, 0.012), dark, h.TORSO, bevel=0.4)
    m.block("pouch", (0.150, 0.965, 0.075), (0.080, 0.092, 0.050), layers(brown, pt.stitches(0.03)), "hips",
            turned=(0, 48, 0), bevel=0.55)
    m.block("flap", (0.153, 0.992, 0.078), (0.088, 0.044, 0.058), layers(dark, pt.stitches(0.012)), "hips",
            turned=(0, 48, 0), bevel=0.5)
    m.ball("button", (0.176, 0.978, 0.099), (0.008, 0.008, 0.008), gold, "hips", n=6, rows=4)

    # --- arms
    h.arm_tube(m, "sleeve", s, [(-0.22, 0.018, 0.026), (-0.17, 0.044, 0.052), (-0.04, 0.063, 0.066), (0.15, 0.066, 0.070), (0.42, 0.060, 0.063),
                                (0.72, 0.055, 0.057), (0.90, 0.053, 0.054), (1.0, 0.051, 0.052),
                                (1.10, 0.050, 0.051), (1.25, 0.049, 0.050), (1.36, 0.042, 0.043)],
               pt.cloth(BLUE, folds=0.9, fold_scale=(9, 13, 9), seed=5))
    h.arm_tube(m, "bracer", s, [(1.24, 0.044, 0.046), (1.245, 0.056, 0.059), (1.30, 0.057, 0.060), (1.33, 0.053, 0.056),
                                (1.60, 0.047, 0.049), (1.82, 0.041, 0.043), (1.86, 0.045, 0.047), (1.95, 0.046, 0.048),
                                (1.97, 0.034, 0.036)],
               layers(brown, pt.groove(0.030), pt.groove(0.030, from_end=True), pt.stitches(0.045), pt.band(GOLD, 0.086, 0.094)),
               caps=(False, False))
    pauldrons(m, steel, gold)
    # Knee guards.
    m.ball("knee", (0.106, 0.510, 0.056), (0.050, 0.060, 0.032), layers(steel, knee_rim), lambda k, p: k.leg(np.array([p[0], p[1], 0.012])),
           n=8, rows=5, mirror=True, turned=(-4, 0, 0))

    cape(m, at_trunk)
    scarf(m)
    haircut(m)
    return m, s


def centre_seam(s, c):
    x = s.p[..., 0]
    front = s.p[..., 2] > 0
    line = np.exp(-(x / 0.003) ** 2) * front
    lace = front * pt.smooth(0.017, 0.014, abs(x)) * pt.smooth(0.004, 0.0025, abs((s.p[..., 1] + abs(x) * 0.55) % 0.034 - 0.017))
    c = pt.shade(c, 1 - 0.5 * line)
    lace = lace * (s.p[..., 1] < 1.33) * (s.p[..., 1] > 1.08)
    s.h = s.h - 0.0020 * line + 0.0020 * lace
    s.turn(lace, rough=0.85)
    return pt.mix(c, rgb(CREAM) * 0.9, lace)


def knee_rim(s, c):
    r = np.hypot((s.p[..., 0] - 0.106) / 0.050, (s.p[..., 1] - 0.510) / 0.060)
    rim = pt.smooth(0.80, 0.86, r)
    s.turn(rim, rough=0.65, metal=0.0)
    return pt.mix(c, rgb(LEATHER), rim)


def pauldrons(m, steel, gold):
    """Three overlapping plates on each shoulder."""
    def weight(k, p):
        side = "_l" if p[0] > 0 else "_r"
        t = float(smooth(1.47, 1.33, p[1]))
        return {"clavicle" + side: 1 - 0.75 * t - 0.15, "upper_arm" + side: 0.15 + 0.75 * t}

    for i, (y, x, size) in enumerate(((1.408, 0.205, 1.0), (1.372, 0.222, 0.94), (1.336, 0.232, 0.86))):
        lean = (-24, -16, -10)[i]

        def plate(u, v, y=y, x=x, size=size, lean=lean):
            a = (u - 0.5) * math.radians(214)            # Round the arm, open to the neck.
            b = v * math.radians(78 if i == 0 else 60) + math.radians(4 if i == 0 else 24)
            r = 0.094 * size
            p = np.array([math.cos(a) * math.sin(b) * r * 1.02, math.cos(b) * r * 0.92, -math.sin(a) * math.sin(b) * r * 1.10])
            if v > 0.99:
                p *= np.array([1.05, 1.0, 1.05])
            return rot(0, 0, lean) @ p + np.array([x, y - 0.012, -0.004])
        m.sheet(f"pauldron{i}", plate, 9, 4 if i == 0 else 2, 0.009,
                layers(steel, pt.band(GOLD, 0.004, 0.015, from_end=True)), weight, mirror=True, around=(x, y - 0.06, 0), back_too=False)


def cape(m, at_trunk):
    def at(u, v):
        a = (u - 0.5) * 2                     # -1 (left, +X) .. 1
        y = 1.478 - 0.955 * v
        # Above it lies on the shoulders, below it hangs free.
        lying = at_trunk(180 + 78 * a, max(y, 1.31), 0.030 - 0.012 * smooth(1.42, 1.47, y))
        half = 0.165 + 0.120 * smooth(1.30, 0.75, y)
        z = -0.150 - 0.060 * smooth(1.30, 0.55, y) + 0.055 * a * a * smooth(0.6, 1.3, y)
        z += 0.021 * smooth(1.28, 0.70, y) * math.cos(a * math.pi * 3.0)
        hanging = np.array([-a * half, y, z])
        free = float(smooth(1.40, 1.20, y))
        p = lying * (1 - free) + hanging * free
        p[1] = y - 0.025 * abs(a) ** 3 * smooth(0.8, 0.6, y)
        return p
    m.sheet("cape", at, 10, 10, 0.010,
            layers(pt.cloth(DEEP, folds=0.7, fold_scale=(20, 1.6, 8), seed=22), pt.border(GOLD, 0.020),
                   emblem, pt.gradient(0.5, 1.2, 0.78)), h.CAPE, detail=0.85, around=(0, 1.1, 0))


def emblem(s, c):
    """A simple golden sun with eight rays, on the back."""
    x, y = s.p[..., 0], s.p[..., 1] - 1.12
    r, a = np.hypot(x, y), np.arctan2(y, x)
    ray = np.abs(((a / (2 * np.pi) * 8) % 1.0) - 0.5) * 2
    long = np.abs(((a / (2 * np.pi) * 4) % 1.0) - 0.5) * 2
    reach = 0.040 + 0.040 * pt.smooth(0.45, 1.0, ray) + 0.018 * pt.smooth(0.6, 1.0, long)
    on = np.maximum(pt.smooth(0.030, 0.0285, r), pt.smooth(0.0015, -0.0005, r - reach) * pt.smooth(0.036, 0.0375, r))
    gold = pt.shade(s.base(GOLD), 1 + 0.4 * (pt.cloud(s.p, 40, 51, 2) - 0.5))
    pt.ribbon(s, on, s.y)
    return pt.mix(c, gold, on * 0.92)


def scarf(m):
    folds = lambda p, a, t: p + np.array([0, 0.006 * math.sin(3 * a + 1.0), 0]) * (0.3 + math.sin(math.pi * t))
    m.tube("scarf", h.full([(0, 1.412, -0.004, 0.120, 0.112, 0.112), (0, 1.425, -0.004, 0.128, 0.122, 0.118),
                            (0, 1.448, -0.006, 0.112, 0.112, 0.106), (0, 1.462, -0.008, 0.090, 0.092, 0.092),
                            (0, 1.470, -0.008, 0.094, 0.098, 0.096), (0, 1.490, -0.010, 0.086, 0.088, 0.088),
                            (0, 1.503, -0.012, 0.074, 0.074, 0.078), (0, 1.500, -0.012, 0.062, 0.062, 0.066),
                            (0, 1.470, -0.012, 0.052, 0.050, 0.056)]),
           pt.cloth(CREAM, folds=0.9, fold_scale=(8, 34, 8), seed=33), lambda k, p: {"neck": 0.35, "chest": 0.65} if p[1] > 1.455 else {"chest": 1.0},
           n=16, level=True, shape=folds, caps=(False, False))


def haircut(m, color=HAIR, crown=0.0):
    """Thick, swept back, down to the nape."""
    paint = pt.hair(color, strands=170)
    grid = m.head_grid[:-1]
    heights = grid[:, 0, 1]
    half = abs(grid).max(1)[:, 0]
    ahead, behind = grid[:, :, 2].max(1), -grid[:, :, 2].min(1)
    # The face has a nose and a brow; the skull below the hair does not.
    ahead = np.where(heights > 1.60, np.interp(heights, [1.60, 1.69, 1.735, 1.76, 1.778, 1.789], [0.10, 0.105, 0.103, 0.088, 0.064, 0.034]), ahead)

    def cap(u, v):
        a = (0.5 - u) * 2 * math.pi
        front = 0.5 + 0.5 * math.cos(a)
        low = 1.515 + 0.085 * smooth(0.12, 0.40, front) + 0.146 * smooth(0.52, 0.80, front)
        t = (1 - v) ** 0.72
        y = low + (1.7925 - low) * math.sin(t * math.pi / 2)
        rx, zf, zb = (np.interp(y, heights, k) for k in (half, ahead, behind))
        if t > 0.999:
            return (0, 1.832 + crown, -0.012)
        # Strands as ridges, thicker on top.
        out = 0.010 + 0.014 * smooth(0.0, 0.45, t) + 0.0045 * math.sin(a * 8.5 + 5 * t) * smooth(1.0, 0.8, t)
        s, c = math.sin(a), math.cos(a)
        return ((rx + out) * s, y + 0.030 * smooth(0.45, 1.0, t) + crown * 0.4 * smooth(0.6, 1.0, t), ((zf if c > 0 else zb) + out) * c - 0.004)
    m.sheet("hair", cap, 26, 7, 0.012, pt.hair(color, strands=150), "head", around=(0, 1.66, 0), back_too=False)
    # The fringe falls to both sides of a parting.
    for i, (x0, x1, y1, w) in enumerate(((0.020, 0.066, 1.708, 0.024), (0.052, 0.094, 1.690, 0.022), (0.004, -0.036, 1.722, 0.020),
                                         (-0.018, -0.072, 1.712, 0.024), (-0.054, -0.095, 1.692, 0.022))):
        far = lambda x: math.sqrt(max(0.0, 1 - (x / 0.112) ** 2))
        m_ = (x0 * 0.35 + x1 * 0.65)
        h.lock(m, f"fringe{i}", [(x0 * 0.7, 1.803, 0.050), (x0, 1.792, 0.092 * far(x0)), (m_, 1.760, 0.121 * far(m_)),
                                 (x1, y1, 0.118 * far(x1))], w, 0.011, paint)
    # Tufts that break up the outline: crown, sides, nape.
    for i, (x, y) in enumerate(((0.035, 1.800), (-0.040, 1.797), (0.0, 1.775), (0.070, 1.760), (-0.072, 1.755))):
        h.lock(m, f"crown{i}", [(x * 0.8, y + 0.012, -0.030), (x, y + 0.008, -0.085), (x * 1.1, y - 0.035, -0.135), (x * 1.15, y - 0.075, -0.158)],
               0.026, 0.012, paint)
    for i, x in enumerate((-0.075, -0.038, 0.0, 0.038, 0.075)):
        z = -0.116 * math.sqrt(1 - (x / 0.115) ** 2)
        h.lock(m, f"nape{i}", [(x, 1.640, z - 0.014), (x * 1.04, 1.580, z - 0.022), (x * 1.02, 1.530, z - 0.018), (x * 1.1, 1.488 + 0.018 * (i % 2), z - 0.026)],
               0.030, 0.013, paint)
    h.lock(m, "side", [(0.098, 1.735, 0.052), (0.110, 1.690, 0.046), (0.107, 1.645, 0.036), (0.099, 1.612, 0.036)], 0.019, 0.010, paint, mirror=True)
    h.lock(m, "ear", [(0.104, 1.720, -0.030), (0.120, 1.680, -0.040), (0.118, 1.625, -0.052), (0.104, 1.580, -0.060)], 0.026, 0.012, paint, mirror=True)
