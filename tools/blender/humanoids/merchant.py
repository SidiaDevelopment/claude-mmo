"""Marla the merchant: a sturdy trader in a green dress with a linen apron, a
shawl, a plum cap with a feather and a full purse."""

import math

import numpy as np

import human as h
import painting as pt
from painting import layers, rgb
from rig import Skeleton, rot, smooth
from shapes import Model

GREEN, PLUM, LINEN, MUSTARD = 0x4F7F62, 0x74405A, 0xDCCCA8, 0xB08A48
LEATHER, DARK, GOLD, SKIN, HAIR = 0x7A4F30, 0x553520, 0xB08A3E, 0xDDA984, 0x8A4428

TRUNK = h.full([
    (0, 0.845, 0.000, 0.140, 0.100, 0.112, 2.2), (0, 0.900, 0.000, 0.182, 0.128, 0.142, 2.2),
    (0, 0.960, 0.004, 0.186, 0.132, 0.140, 2.2), (0, 1.040, 0.006, 0.168, 0.130, 0.118, 2.2),
    (0, 1.110, 0.006, 0.156, 0.124, 0.106, 2.2), (0, 1.170, 0.006, 0.160, 0.134, 0.106, 2.2),
    (0, 1.230, 0.006, 0.172, 0.158, 0.112, 2.2), (0, 1.280, 0.004, 0.178, 0.164, 0.116, 2.25),
    (0, 1.340, 0.000, 0.176, 0.138, 0.116, 2.3), (0, 1.395, -0.006, 0.158, 0.100, 0.106, 2.3),
    (0, 1.435, -0.012, 0.114, 0.074, 0.086, 2.1), (0, 1.468, -0.014, 0.070, 0.056, 0.068, 2.0),
    (0, 1.480, -0.014, 0.058, 0.050, 0.060, 2.0)])

SKIRT = h.full([
    (0, 1.095, 0.004, 0.160, 0.128, 0.112, 2.2), (0, 1.040, 0.004, 0.178, 0.142, 0.132, 2.2), (0, 0.960, 0.004, 0.206, 0.160, 0.168, 2.2),
    (0, 0.860, 0.004, 0.226, 0.178, 0.194, 2.2), (0, 0.740, 0.004, 0.240, 0.194, 0.212, 2.15), (0, 0.610, 0.004, 0.252, 0.208, 0.226, 2.15),
    (0, 0.505, 0.004, 0.262, 0.218, 0.236, 2.1), (0, 0.390, 0.004, 0.272, 0.230, 0.246, 2.1), (0, 0.250, 0.004, 0.284, 0.244, 0.258, 2.1),
    (0, 0.115, 0.004, 0.298, 0.258, 0.272, 2.1)])


def build():
    s = Skeleton(long_skirt=True)
    m = Model("merchant")
    at_trunk, at_skirt = h.surface(TRUNK), h.surface(SKIRT)

    linen = pt.cloth(LINEN, folds=0.5, seed=62)
    leather = pt.leather(LEATHER, seed=63, worn=0.5)
    dark = pt.leather(DARK, seed=64, worn=0.5)
    gold = pt.metal(GOLD, seed=65)

    h.head(m, h.face(SKIN, iris=0x5C7A48, brow=0x6A3420, brow_width=0.0036, brow_tilt=0.10, smile=0.0042, lips=0xB4544C, blush=0.62, eye=1.32,
                     eyeshadow=0.25), wide=0.99, jaw=0.96, nose=0.80, soft=1.0, deep=0.8)
    m.tube("trunk", TRUNK, layers(linen, neckline), h.TORSO, n=20, level=True, caps=(True, False), detail=0.85)
    h.boots(m, pt.leather(DARK, seed=66), top=0.40, size=0.92, shaft=0.95)
    for side in ("_l", "_r"):
        h.hand(m, s, pt.skin(SKIN), side, open_=0.85)

    def ripple(p, a, t):
        y = p[1]
        amount = float(smooth(1.02, 0.45, y))
        # Smooth in front, below the apron; deep folds at the sides and behind.
        amount *= 0.25 + 0.75 * float(smooth(0.6, 1.1, abs((a + math.pi) % (2 * math.pi) - math.pi)))
        out = np.array([p[0], 0, p[2]]) / max(math.hypot(p[0], p[2]), 1e-6)
        return p + out * amount * (0.016 * math.sin(8 * a) + 0.005 * math.sin(13 * a + 1))
    hem = [(0, 0.108, 0.004, 0.292, 0.252, 0.266, 2.1), (0, 0.200, 0.004, 0.270, 0.230, 0.244, 2.1)]
    m.tube("skirt", SKIRT + hem, layers(pt.cloth(GREEN, folds=0.6, fold_scale=(18, 1.6, 18), seed=67, dirt=0.18),
                                        pt.band(MUSTARD, 0.115, 0.150, from_end=True), pt.gradient(0.1, 0.9, 0.78)),
           h.SKIRT, n=26, level=True, shape=ripple, caps=(False, False), detail=0.8)

    def apron(u, v):
        y = 1.070 - 0.700 * v
        a = (u - 0.5) * 2
        wide = 37 + 5 * smooth(0, 0.5, v)
        p = at_skirt(a * wide, y - 0.030 * a * a * v, 0.012 + 0.006 * smooth(0.1, 1, v))
        return p + np.array([0, 0, 0.006 * math.sin(a * 6) * v])
    m.sheet("apron", apron, 9, 9, 0.008, layers(linen, pt.border(0xB5604A, 0.010), apron_pocket, pt.stitches(0.020, color=0xB99A5B)), h.SKIRT, detail=0.95)

    # Bodice, laced in front.
    rings = []
    for y, e in ((1.045, 0.002), (1.050, 0.012), (1.110, 0.009), (1.170, 0.010), (1.230, 0.010), (1.268, 0.012), (1.278, 0.002)):
        right, front, back = (at_trunk(a, y, e) for a in (90, 0, 180))
        rings.append((0, y, 0.0, right[0], front[2], -back[2], 2.2))
    m.tube("bodice", rings, layers(leather, laces, pt.stitches(0.02), pt.stitches(0.02, from_end=True)), h.TORSO, n=20, level=True, caps=(False, False))
    for i in (0,):
        def strap(u, v):
            x = 0.105 + 0.036 * (u - 0.5) - 0.016 * math.sin(math.pi * v)
            a = v * math.pi
            return (x, 1.265 + 0.170 * math.sin(a) ** 0.7 - 0.08 * abs(x - 0.09), 0.150 * math.cos(a) if a < math.pi / 2 else 0.122 * math.cos(a))
        m.sheet("strap", strap, 2, 9, 0.010, leather, h.TORSO, mirror=True, back_too=False)

    # Belt with purse, pouch and keys.
    m.tube("belt", [(0, y, 0.004, 0.170 + e, 0.136 + e, 0.124 + e, 2.2) for y, e in ((1.045, 0.004), (1.048, 0.020), (1.082, 0.017), (1.085, 0.002))],
           dark, h.TORSO, n=20, level=True, caps=(False, False))
    m.block("buckle", (0, 1.065, 0.160), (0.052, 0.046, 0.012), gold, h.TORSO, bevel=0.5)
    m.block("pouch", (0.180, 0.985, -0.085), (0.105, 0.115, 0.060), layers(leather, pt.stitches(0.03)), "hips", turned=(0, 122, 0), bevel=0.55)
    m.block("flap", (0.183, 1.018, -0.087), (0.113, 0.055, 0.068), layers(dark, pt.stitches(0.012)), "hips", turned=(0, 122, 0), bevel=0.5)
    m.ball("button", (0.211, 1.002, -0.107), (0.009, 0.009, 0.009), gold, "hips", n=6, rows=4)
    m.ball("purse", (-0.186, 0.965, 0.115), (0.044, 0.052, 0.040), pt.cloth(MUSTARD, folds=0.9, seed=68), "hips", n=10, rows=6)
    m.tube("purse_neck", [(-0.186, 1.006, 0.115, 0.026, 0.024), (-0.186, 1.022, 0.114, 0.014, 0.013), (-0.186, 1.046, 0.113, 0.028, 0.026), (-0.186, 1.046, 0.113, 0.014, 0.012)],
           pt.cloth(MUSTARD, folds=0.9, seed=69), "hips", n=8, level=True)
    m.tube("cord", [(-0.186, 1.016, 0.114, 0.014, 0.013), (-0.186, 1.022, 0.114, 0.021, 0.020), (-0.186, 1.028, 0.114, 0.014, 0.013)], dark, "hips", n=8, level=True)

    # --- arms: puffed sleeves, bare forearms below a cuff
    h.arm_tube(m, "sleeve", s, [(-0.22, 0.020, 0.028), (-0.17, 0.050, 0.056), (-0.02, 0.064, 0.070), (0.20, 0.074, 0.080), (0.45, 0.082, 0.086),
                                (0.72, 0.074, 0.076), (0.95, 0.060, 0.061), (1.12, 0.058, 0.060), (1.28, 0.062, 0.064), (1.42, 0.056, 0.058), (1.46, 0.046, 0.048)],
               pt.cloth(LINEN, folds=1.0, fold_scale=(14, 9, 14), seed=70))
    h.arm_tube(m, "cuff", s, [(1.40, 0.048, 0.050), (1.41, 0.055, 0.057), (1.50, 0.053, 0.055), (1.51, 0.044, 0.046)],
               pt.cloth(0xB5604A, seed=71), caps=(False, False))
    h.arm_tube(m, "forearm", s, [(1.38, 0.042, 0.044), (1.55, 0.041, 0.043), (1.80, 0.033, 0.035), (2.02, 0.029, 0.033)], pt.skin(SKIN), caps=(False, False))

    # Covers the joint when the hand bends.
    m.ball("wrist", tuple(s.at["wrist_l"]), (0.0305, 0.030, 0.0345), pt.skin(SKIN), "wrist_", n=10, rows=6, mirror=True)
    # Hidden at rest, seen when the wrist bends: no black there.
    for part in m.parts:
        if part.name.startswith(("wrist", "palm", "forearm")):
            part.lightest = 0.72
    shawl(m, at_trunk)
    m.parts[[p.name for p in m.parts].index("shawl")].lightest = 0.55
    hairdo(m)
    cap(m, gold)
    return m, s


def neckline(s, c):
    """Skin above the blouse."""
    y, z = s.p[..., 1], s.p[..., 2]
    line = 1.385 + 0.5 * np.clip(0.06 - z, 0, 0.12) + 0.15 * abs(s.p[..., 0])
    c = pt.shade(c, 1 - 0.35 * np.exp(-((y - line) / 0.004) ** 2))
    return s.cover(c, pt.skin(SKIN), pt.smooth(line - 0.001, line + 0.001, y))


def laces(s, c):
    x, y = s.p[..., 0], s.p[..., 1]
    front = s.p[..., 2] > 0
    gap = pt.smooth(0.017, 0.015, abs(x)) * front
    c = pt.mix(c, rgb(LINEN) * 0.92, gap)
    c = pt.shade(c, 1 - 0.4 * np.exp(-((abs(x) - 0.018) / 0.003) ** 2) * front)
    k = (y % 0.036) / 0.036
    cross = np.minimum(abs(k - 0.5 - x / 0.044), abs(k - 0.5 + x / 0.044))
    lace = pt.smooth(0.075, 0.045, cross) * pt.smooth(0.024, 0.021, abs(x)) * front
    s.h = s.h - 0.0020 * gap + 0.0024 * lace
    return pt.mix(c, rgb(DARK), lace)


def apron_pocket(s, c):
    x, y = s.p[..., 0], s.p[..., 1]
    d = np.maximum(abs(x) / 0.075, abs(y - 0.76) / 0.060)
    pt.sewn_on(s, d, 0.070)
    c = pt.shade(c, 1 - 0.30 * np.exp(-((d - 1.0) / 0.035) ** 2) + 0.05 * (d < 1))
    return pt.shade(c, 1 - 0.18 * (d < 0.97) * pt.smooth(0.800, 0.818, y))


def shawl(m, at_trunk, color=PLUM, trim=MUSTARD, knot=0x8A5470):
    def shape(p, a, t):
        # Longer behind, open in front; the ends cross over the chest.
        y = p[1]
        low = float(smooth(1.43, 1.27, y))
        back = 0.5 - 0.5 * math.cos(a)
        p = p + np.array([0, low * (0.060 * (1 - back) - 0.075 * math.exp(-((((a + math.pi) % (2 * math.pi) - math.pi) / 0.45) ** 2)) - 0.075 * back**3), 0])
        k = 1 + 0.022 * math.sin(7 * a) * low
        return np.array([p[0] * k, p[1], p[2] * k])

    def weight(k, p):
        # Follows the raised elbow behind; in front it would only crumple.
        return k.cowl(p, 0.10 + 0.82 * float(smooth(0.10, -0.08, p[2])))

    def fringe(s, c):
        on, thread = pt.smooth(0.075, 0.072, s.height - s.y), np.sin(s.x * 2 * np.pi / 0.012)
        s.h = s.h + on * (0.0012 + 0.0010 * thread)
        return pt.mix(c, rgb(trim), on * (0.65 + 0.35 * (thread > -0.2)))
    m.tube("shawl", h.full([
        (0, 1.470, -0.012, 0.086, 0.068, 0.084, 2.0), (0, 1.494, -0.012, 0.104, 0.086, 0.100, 2.0), (0, 1.496, -0.010, 0.158, 0.104, 0.114, 2.1),
        (0, 1.482, -0.004, 0.232, 0.134, 0.138, 2.3), (0, 1.400, 0.000, 0.310, 0.171, 0.182, 2.8), (0, 1.285, 0.000, 0.350, 0.196, 0.192, 2.8),
        (0, 1.283, 0.000, 0.342, 0.188, 0.184, 2.8), (0, 1.350, 0.000, 0.290, 0.116, 0.146, 2.2)]),
        layers(pt.cloth(color, folds=0.45, fold_scale=(16, 6, 16), seed=72), fringe), weight, n=24, level=True, shape=shape, caps=(False, False))
    m.ball("knot", (0.0, 1.372, 0.172), (0.026, 0.022, 0.018), pt.cloth(knot, folds=1.0, seed=73), h.TORSO, n=8, rows=5)
    for k in (1, -1):
        m.sheet("end", lambda u, v, k=k: (k * (0.012 + 0.030 * v) + (u - 0.5) * (0.024 + 0.034 * v), 1.366 - 0.085 * v, 0.177 + 0.012 * math.sin(v * 3) + 0.012 * v),
                2, 3, 0.006, pt.cloth(knot, folds=0.9, seed=74), h.TORSO)


def hairdo(m, color=HAIR, ribbon=0xB5604A, bun=True, lift=0.014):
    paint = pt.hair(color, strands=170)
    grid = m.head_grid[:-1]
    heights = grid[:, 0, 1]
    half, ahead, behind = abs(grid).max(1)[:, 0], grid[:, :, 2].max(1), -grid[:, :, 2].min(1)
    ahead = np.where(heights > 1.60, np.interp(heights, [1.60, 1.69, 1.735, 1.76, 1.79], [0.10, 0.105, 0.103, 0.088, 0.03]), ahead)

    def cover(u, v):
        a = (0.5 - u) * 2 * math.pi
        front = 0.5 + 0.5 * math.cos(a)
        part = math.exp(-((a / 0.28) ** 2))
        low = 1.545 + 0.055 * smooth(0.12, 0.45, front) + 0.115 * smooth(0.55, 0.88, front) + 0.022 * part
        t = (1 - v) ** 0.75
        y = low + (1.7925 - low) * math.sin(t * math.pi / 2)
        rx, zf, zb = (np.interp(y, heights, k) for k in (half, ahead, behind))
        if t > 0.999:
            return (0, 1.794 + lift, -0.010)
        out = 0.010 + 0.010 * math.sin(t * math.pi) + 0.003 * math.sin(a * 9 + 6 * t)
        s, c = math.sin(a), math.cos(a)
        return ((rx + out) * s, y + lift * t, ((zf if c > 0 else zb) + out) * c - 0.002)
    m.sheet("hair", cover, 26, 7, 0.010, paint, "head", around=(0, 1.66, 0), back_too=False)
    if bun:
        m.ball("bun", (0, 1.640, -0.168), (0.058, 0.055, 0.045), layers(paint, coil), "head", n=12, rows=7, turned=(80, 0, 0))
        m.tube("ribbon", [(0, 1.642, -0.120, 0.036, 0.034), (0, 1.641, -0.128, 0.046, 0.044), (0, 1.640, -0.140, 0.046, 0.044), (0, 1.640, -0.146, 0.036, 0.034)],
               pt.cloth(ribbon, seed=75), "head", n=10, front=(0, 1, 0))
    h.lock(m, "curl", [(0.094, 1.720, 0.056), (0.106, 1.672, 0.056), (0.100, 1.624, 0.050), (0.103, 1.596, 0.048)], 0.014, 0.008, paint, mirror=True)


def coil(s, c):
    a = np.arctan2(s.p[..., 0], s.p[..., 1] - 1.640)
    r = np.hypot(s.p[..., 0], s.p[..., 1] - 1.640)
    between = np.exp(-((((r / 0.018 + a / (2 * np.pi)) % 1.0) - 0.5) / 0.13) ** 2)
    s.h = s.h - 0.0040 * between
    return pt.shade(c, 1 - 0.40 * between)


def cap(m, gold, color=PLUM, trim=MUSTARD, feathered=True):
    """A soft cap, pulled to one side, with a feather."""
    tilt = rot(-7, 0, -9)
    foot = np.array([0.0, 1.752, -0.010])

    def place(p, a, t):
        q = np.array([p[0], p[1], p[2]]) - foot
        puff = float(smooth(0.02, 0.05, q[1]))
        q = q * np.array([1 + 0.03 * math.sin(6 * a) * puff, 1, 1 + 0.03 * math.sin(6 * a) * puff])
        q = q + np.array([-0.030, 0, -0.012]) * puff
        return tilt @ q + foot
    m.tube("cap", h.full([(0, 1.745, -0.010, 0.098, 0.106, 0.114), (0, 1.742, -0.010, 0.113, 0.121, 0.129), (0, 1.752, -0.010, 0.117, 0.125, 0.133),
                          (0, 1.768, -0.010, 0.116, 0.124, 0.132), (0, 1.774, -0.010, 0.112, 0.119, 0.127), (0, 1.784, -0.010, 0.146, 0.150, 0.160),
                          (0, 1.806, -0.010, 0.162, 0.164, 0.176), (0, 1.830, -0.010, 0.142, 0.146, 0.156), (0, 1.846, -0.010, 0.088, 0.092, 0.098), (0, 1.850, -0.010, 0.030, 0.030, 0.030)]),
           layers(pt.cloth(color, folds=0.9, fold_scale=(14, 10, 14), seed=76), pt.band(trim, 0.114, 0.140)), "head", n=20, level=True, shape=place, caps=(False, True))
    if not feathered:
        return
    m.ball("badge", (0.098, 1.772, 0.078), (0.016, 0.016, 0.010), gold, "head", n=8, rows=5, turned=(0, 50, 0))

    def feather(u, v):
        t = v
        middle = np.array([0.104 + 0.040 * math.sin(t * 2.2), 1.772 + 0.120 * t - 0.045 * t * t, 0.066 - 0.235 * t])
        wide = 0.026 * math.sin(math.pi * min(1, 0.12 + 0.88 * t) ** 0.8) + 0.002
        return middle + np.array([0.35, 0.93, 0.0]) * (u - 0.5) * 2 * wide + np.array([0.006 * abs(u - 0.5) * 2, 0, 0])
    m.sheet("feather", feather, 2, 7, 0.005, quill, "head", around=(0, 1.80, 0))


def quill(s):
    c = s.base(0xD9C9A0)
    side = (s.u - 0.5) * 2
    barb = np.sin((s.y + abs(side) * 0.02) * 2 * np.pi / 0.010)
    s.feel(0.0005 * barb + 0.0016 * pt.smooth(0.16, 0.04, abs(side)), 0.70)
    c = pt.shade(c, 0.92 + 0.20 * barb * 0.5)
    c = pt.mix(c, rgb(0xB5604A), pt.smooth(0.70, 0.82, s.v))
    return pt.mix(c, rgb(0x8A6A45), pt.smooth(0.12, 0.05, abs(side)))
