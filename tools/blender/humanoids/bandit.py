"""The bandit: stooped, hooded and masked, a ragged cowl, leather and stolen iron."""

import math

import numpy as np

import human as h
import painting as pt
from painting import layers, rgb
from rig import Skeleton, rot, smooth
from shapes import Model

HOOD, COAT, LEATHER, DARK = 0x7E3128, 0x4E463B, 0x5C3C26, 0x3A281C
IRON, RAG, TROUSERS, SKIN = 0x6C727B, 0x8E7B5C, 0x4A443A, 0xC08F69

TRUNK = h.full([
    (0, 0.845, 0.000, 0.124, 0.084, 0.096, 2.3), (0, 0.900, 0.000, 0.160, 0.104, 0.116, 2.3),
    (0, 0.960, 0.000, 0.164, 0.110, 0.114, 2.3), (0, 1.080, 0.000, 0.150, 0.110, 0.100, 2.4),
    (0, 1.150, 0.000, 0.160, 0.118, 0.106, 2.4), (0, 1.230, 0.000, 0.180, 0.132, 0.120, 2.45),
    (0, 1.300, 0.000, 0.194, 0.136, 0.130, 2.5), (0, 1.360, -0.004, 0.194, 0.122, 0.130, 2.5),
    (0, 1.405, -0.008, 0.172, 0.100, 0.116, 2.4), (0, 1.440, -0.012, 0.124, 0.078, 0.094, 2.2),
    (0, 1.468, -0.014, 0.080, 0.060, 0.074, 2.0), (0, 1.480, -0.014, 0.062, 0.052, 0.062, 2.0)])


def rag(points, seed, deep):
    """Offsets for a torn edge: function(angle) -> metres."""
    r = np.random.default_rng(seed)
    values = r.uniform(0, deep, points)
    values[::2] *= 0.25

    def at(a):
        t = (a / (2 * math.pi)) % 1.0 * points
        i = int(t) % points
        k = t - int(t)
        return values[i] * (1 - k) + values[(i + 1) % points] * k
    return at


def build():
    s = Skeleton()
    m = Model("bandit")
    at_trunk = h.surface(TRUNK)

    coat = pt.cloth(COAT, folds=0.7, seed=42, dirt=0.25)
    leather = pt.leather(LEATHER, seed=43, worn=0.6)
    dark = pt.leather(DARK, seed=44, worn=0.6)
    iron = pt.metal(IRON, seed=45, rust=0.35)
    red = pt.cloth(HOOD, folds=0.8, seed=46, dirt=0.1)
    linen = pt.cloth(RAG, folds=0.5, seed=47, dirt=0.4)

    h.head(m, h.face(SKIN, iris=0x8A8A3C, brow=0x2A1D15, brow_tilt=0.42, brow_width=0.0060, eye=1.12, eyeshadow=0.75,
                     lashes=0x1E1410), wide=1.03, jaw=1.08, nose=1.05)
    m.tube("trunk", TRUNK, coat, h.TORSO, n=20, level=True, caps=(True, False), detail=0.75)
    h.trousers(m, layers(pt.cloth(TROUSERS, folds=0.8, dirt=0.5, seed=48), knee_patch, pt.gradient(0.35, 0.95, 0.85)), wide=1.10)
    h.boots(m, layers(dark, straps), top=0.40, cuff=layers(linen, wraps(0.021)), size=1.06, shaft=1.05)
    for side in ("_l", "_r"):
        h.hand(m, s, fingerless(pt.skin(SKIN), dark), side, open_=0.30 if side == "_l" else 0.0)

    # Coat tails, torn.
    torn = rag(24, 5, 0.085)

    def tatter(p, a, t):
        y = p[1]
        amount = float(smooth(0.98, 0.70, y))
        out = np.array([p[0], 0, p[2]]) / max(math.hypot(p[0], p[2]), 1e-6)
        p = p + out * amount * 0.010 * math.sin(6 * a + 1.0)
        return p + np.array([0, torn(a) * float(smooth(0.80, 0.66, y)), 0])
    m.tube("skirt", h.full([
        (0, 1.060, 0, 0.158, 0.114, 0.106, 2.3), (0, 0.985, 0, 0.176, 0.128, 0.130, 2.3), (0, 0.900, 0, 0.198, 0.150, 0.158, 2.3),
        (0, 0.800, 0, 0.216, 0.170, 0.180, 2.3), (0, 0.720, 0, 0.226, 0.182, 0.194, 2.3), (0, 0.635, 0, 0.234, 0.190, 0.206, 2.3),
        (0, 0.628, 0, 0.229, 0.185, 0.201, 2.3), (0, 0.720, 0, 0.212, 0.168, 0.180, 2.3)]),
        layers(pt.cloth(COAT, folds=0.9, fold_scale=(20, 2.5, 20), seed=49, dirt=0.35), frayed(0.075), pt.gradient(0.6, 1.0, 0.8)),
        h.SKIRT, n=24, level=True, shape=tatter, caps=(False, False))

    # Jerkin of thick leather, laced plates.
    rings = []
    for y, e in ((1.030, 0.003), (1.036, 0.013), (1.120, 0.010), (1.200, 0.012), (1.290, 0.013), (1.345, 0.012), (1.352, 0.002)):
        right, front, back = (at_trunk(a, max(y, 1.03), e) for a in (90, 0, 180))
        rings.append((0, y, 0, right[0], front[2], -back[2], 2.45))
    m.tube("jerkin", rings, layers(leather, pt.groove(0.09), pt.groove(0.17), pt.groove(0.25), pt.studs(0.13, 0.055, color=IRON),
                                   pt.studs(0.21, 0.055, color=IRON), pt.stitches(0.03)), h.TORSO, n=20, level=True, caps=(False, False))
    # Belt over a red sash, whose ends hang at the left hip.
    sash = [(0, y, 0, 0.164 + e, 0.122 + e, 0.114 + e, 2.3) for y, e in ((0.985, 0.002), (0.990, 0.014), (1.020, 0.020), (1.052, 0.015), (1.060, 0.002))]
    m.tube("sash", sash, pt.cloth(HOOD, folds=1.0, fold_scale=(8, 40, 8), seed=50), h.TORSO, n=20, level=True, caps=(False, False))
    m.tube("belt", [(x, y, z, a + 0.012, f + 0.012, b + 0.012, p) for (x, y, z, a, f, b, p) in
                    [(0, 1.003, 0, 0.166, 0.124, 0.116, 2.3), (0, 1.006, 0, 0.172, 0.130, 0.122, 2.3), (0, 1.036, 0, 0.172, 0.130, 0.122, 2.3), (0, 1.039, 0, 0.166, 0.124, 0.116, 2.3)]],
           dark, h.TORSO, n=20, level=True, caps=(False, False))
    m.block("buckle", (0.02, 1.021, 0.143), (0.058, 0.052, 0.014), iron, h.TORSO, bevel=0.5)

    def tail(u, v, k=0):
        y = 1.010 - (0.30 - 0.07 * k) * v - 0.03 * (u if k else 1 - u) * v
        x = 0.118 + 0.050 * k + (u - 0.5) * (0.050 + 0.020 * v)
        return (x, y, 0.150 - 0.035 * k + 0.060 * v + 0.006 * math.sin(v * 7 + k))
    for k in (0, 1):
        m.sheet(f"tail{k}", lambda u, v, k=k: tail(u, v, k), 2, 5, 0.007, layers(red, frayed(0.03)), h.SKIRT)

    # Bandolier from the left shoulder to the right hip, with three knives.
    def loop(u, v):
        a = 360 * v
        y = 1.185 + 0.100 * math.sin(math.radians(a)) + 0.048 * (u - 0.5)
        return at_trunk(a, y, 0.021)
    m.sheet("bandolier", loop, 1, 20, 0.010, layers(dark, pt.stitches(0.006, axis="x"), pt.stitches(0.006, axis="x", from_end=True)),
            h.TORSO, around=(0, 1.185, 0), back_too=False)
    for i, a in enumerate((-46, -22, 2)):
        y = 1.185 + 0.100 * math.sin(math.radians(a))
        p = at_trunk(a, y, 0.034)
        m.block(f"sheath{i}", p, (0.030, 0.100, 0.018), layers(leather, pt.stitches(0.01)), h.TORSO, turned=(4, a * 0.6, 24), bevel=0.7)
        q = p + rot(4, a * 0.6, 24) @ np.array([0, 0.070, 0])
        m.block(f"handle{i}", q, (0.018, 0.050, 0.016), iron, h.TORSO, turned=(4, a * 0.6, 24), bevel=0.6)
    # A dagger at the back of the belt.
    m.block("dagger", (-0.06, 0.985, -0.158), (0.040, 0.210, 0.024), dark, "hips", turned=(8, 0, -62), bevel=0.6)
    m.block("dagger_grip", (0.064, 1.050, -0.150), (0.022, 0.095, 0.022), linen, "hips", turned=(8, 0, -62), bevel=0.6)

    # --- arms
    h.arm_tube(m, "sleeve", s, [(-0.22, 0.020, 0.028), (-0.17, 0.048, 0.056), (-0.04, 0.062, 0.068), (0.15, 0.066, 0.071), (0.40, 0.064, 0.068),
                                (0.68, 0.063, 0.065), (0.72, 0.069, 0.071), (0.80, 0.069, 0.071), (0.84, 0.060, 0.062)], coat)
    h.arm_tube(m, "forearm", s, [(0.74, 0.050, 0.052), (0.90, 0.052, 0.053), (1.0, 0.051, 0.053), (1.10, 0.053, 0.055), (1.25, 0.054, 0.056), (1.36, 0.050, 0.052)],
               pt.skin(SKIN), caps=(False, False))
    h.arm_tube(m, "wraps", s, [(1.27, 0.050, 0.052), (1.28, 0.057, 0.060), (1.45, 0.055, 0.057), (1.70, 0.048, 0.050), (1.94, 0.042, 0.045), (1.96, 0.032, 0.034)],
               layers(linen, wraps(0.024)), caps=(False, False))
    shoulder(m, iron, dark)
    cowl(m, red)
    hood(m, red)
    mask(m)
    return m, s


def frayed(width):
    def paint(s, c):
        t = s.height - s.y
        threads = 0.5 + 0.5 * pt.noise(np.stack([s.x, s.y * 0.1, s.x * 0], -1), 160, 91)
        s.h = s.h - 0.0022 * pt.smooth(width, 0.0, t) * threads
        return pt.shade(c, 1 - 0.38 * pt.smooth(width, 0.0, t) * threads)
    return paint


def wraps(width):
    """Strips of cloth wound round."""
    def paint(s, c):
        t = (s.y + 0.35 * width * np.sin(s.u * 2 * np.pi) + s.u * width) / width
        k = t % 1.0
        # Each turn lies on the one before it.
        s.h = s.h + 0.0030 * pt.smooth(0.0, 0.14, k) * (1 - 0.75 * k)
        c = pt.shade(c, 1 - 0.42 * np.exp(-((k - 0.04) / 0.07) ** 2) + 0.10 * pt.smooth(0.1, 0.9, k))
        return pt.shade(c, 0.93 + 0.14 * pt.noise(np.stack([np.floor(t), s.x * 0, s.x * 0], -1), 1.0, 92))
    return paint


def straps(s, c):
    for z in (0.035, 0.085):
        on = pt.smooth(0.011, 0.009, abs(s.p[..., 2] - z)) * (s.p[..., 1] > 0.03)
        s.h = s.h + 0.0025 * on
        c = pt.mix(c, rgb(LEATHER), on * 0.8)
    return c


def knee_patch(s, c):
    x, y = abs(s.p[..., 0]) - 0.105, s.p[..., 1] - 0.53
    d = np.maximum(abs(x) / 0.040, abs(y) / 0.050)
    front = s.p[..., 2] > 0.03
    s.h = s.h + 0.0018 * pt.smooth(1.05, 0.95, d) * front
    c = pt.mix(c, rgb(0x6A563E), pt.smooth(1.0, 0.96, d) * front)
    stitch = (abs(d - 0.88) < 0.04) * (((x + y) / 0.009) % 1.0 > 0.45) * front
    return pt.mix(c, rgb(RAG), stitch * 0.8)


def fingerless(bare, glove):
    def paint(s):
        b = glove(s)
        if s.height < 0.10 and s.width < 0.10:        # Fingers: gloved to the first joint.
            return s.cover(b, bare, pt.smooth(0.38, 0.42, s.v))
        return b
    return paint


def shoulder(m, iron, dark):
    """One stolen plate, on the left, with spikes."""
    def weight(k, p):
        t = float(smooth(1.47, 1.33, p[1]))
        return {"clavicle_l": 0.80 - 0.70 * t, "upper_arm_l": 0.20 + 0.70 * t}
    for i, (y, x, size) in enumerate(((1.425, 0.222, 1.0), (1.380, 0.240, 0.92))):
        def plate(u, v, y=y, x=x, size=size, i=i):
            a = (u - 0.5) * math.radians(220)
            b = v * math.radians(76 if i == 0 else 62) + math.radians(4 if i == 0 else 22)
            r = 0.106 * size
            p = np.array([math.cos(a) * math.sin(b) * r, math.cos(b) * r * 0.90, -math.sin(a) * math.sin(b) * r * 1.08])
            return rot(0, 0, (-22, -14)[i]) @ p + np.array([x, y - 0.012, -0.004])
        m.sheet(f"plate{i}", plate, 8, 4 if i == 0 else 2, 0.010, layers(iron, pt.band(DARK, 0.0, 0.012, from_end=True), pt.studs(0.022, 0.045, color=0x9AA0A8, from_end=True)),
                weight, around=(x, y - 0.06, 0), back_too=False)
    for i, (a, b) in enumerate(((0, 40), (48, 46), (-48, 46), (0, 78))):
        a, b = math.radians(a), math.radians(b)
        d = rot(0, 0, -22) @ np.array([math.cos(a) * math.sin(b), math.cos(b), -math.sin(a) * math.sin(b)])
        o = np.array([0.222, 1.413, -0.004]) + d * 0.094
        m.tube(f"spike{i}", [(*o, 0.017, 0.017), (*(o + d * 0.012), 0.015, 0.015), (*(o + d * 0.062), 0.001, 0.001)], iron, weight, n=6,
               front=(0, 0.3, 1))


def cowl(m, red):
    torn = rag(22, 9, 0.060)

    def shape(p, a, t):
        y = p[1]
        low = float(smooth(1.40, 1.27, y))
        p = p + np.array([0, torn(a) * low, 0])
        k = 1 + 0.030 * math.sin(5 * a + 0.7) * low
        return np.array([p[0] * k, p[1], p[2] * k])
    m.tube("cowl", h.full([
        (0, 1.520, 0.004, 0.084, 0.086, 0.092), (0, 1.540, 0.004, 0.106, 0.116, 0.112), (0, 1.510, 0.002, 0.126, 0.134, 0.130, 2.0),
        (0, 1.492, 0.000, 0.156, 0.136, 0.142, 2.1), (0, 1.476, -0.002, 0.222, 0.144, 0.156, 2.2), (0, 1.432, -0.003, 0.284, 0.156, 0.168, 2.25),
        (0, 1.330, -0.003, 0.318, 0.172, 0.182, 2.3), (0, 1.262, -0.003, 0.332, 0.180, 0.190, 2.3), (0, 1.262, -0.003, 0.324, 0.172, 0.182, 2.3),
        (0, 1.330, -0.003, 0.304, 0.160, 0.170, 2.3)]),
        layers(pt.cloth(HOOD, folds=0.9, fold_scale=(12, 5, 12), seed=52, dirt=0.0), frayed(0.09)),
        lambda k, p: k.cowl(p), n=24, level=True, shape=shape, caps=(False, False))


def hood(m, red, color=HOOD, trim=0x5E241E):
    #        z      half width, height, middle y
    rows = [(0.118, 0.112, 0.158, 1.662), (0.104, 0.124, 0.170, 1.664), (0.050, 0.134, 0.182, 1.664), (-0.020, 0.138, 0.186, 1.662),
            (-0.080, 0.130, 0.176, 1.660), (-0.130, 0.104, 0.146, 1.662), (-0.168, 0.066, 0.094, 1.672), (-0.200, 0.028, 0.040, 1.668), (-0.214, 0.002, 0.004, 1.655)]

    def at(u, v):
        z, w, high, y = rows[round(v * (len(rows) - 1))]
        a = (u - 0.5) * 2 * math.radians(152 + 28 * smooth(0.03, -0.06, z))
        # Peaked above the brow, wrinkled at the sides.
        peak = 1 + 0.045 * math.exp(-((a / 0.45) ** 2))
        wrinkle = 0.004 * math.sin(7 * a + z * 40) * min(1.0, w / 0.12) ** 2
        lean = 0.030 * (0.5 + 0.5 * math.cos(a)) if z > 0.09 else 0.0
        return (math.sin(a) * (w + wrinkle), y + math.cos(a) * high * peak, z + lean - 0.030 * (1 - math.cos(a)) * (z > 0.0) * 0.5)
    m.sheet("hood", at, 18, len(rows) - 1, 0.011, layers(pt.cloth(color, folds=0.4, fold_scale=(22, 14, 22), seed=53), pt.band(trim, 0.006, 0.016)),
            "head", around=(0, 1.66, -0.04), detail=1.1)


def mask(m):
    grid = m.head_grid[:-1]
    heights = grid[:, 0, 1]

    def at(u, v):
        a = (u - 0.5) * 2 * math.radians(112)
        top = 1.646 + 0.010 * math.exp(-((a / 0.30) ** 2))
        y = top + (1.500 - top) * v
        rx = np.interp(y, heights, abs(grid).max(1)[:, 0])
        front = max(np.interp(y, heights, np.minimum(grid[:, :, 2].max(1), 0.107)), 0.062 + 0.25 * max(0, y - 1.50))
        nose = 0.022 * math.exp(-((a / 0.17) ** 2)) * float(smooth(1.56, 1.625, y))
        drape = 0.012 * v
        k = math.cos(a)
        return (math.sin(a) * (rx + 0.008 + 0.4 * drape), y, k * (front + 0.007 + drape) + nose + 0.003 * math.sin(9 * a) * v)
    m.sheet("mask", at, 14, 5, 0.006, pt.cloth(0x3B322D, folds=0.9, fold_scale=(8, 26, 8), seed=54), "head", around=(0, 1.58, 0),
            detail=1.2, back_too=False)
