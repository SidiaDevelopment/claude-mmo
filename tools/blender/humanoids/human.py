"""What all three characters have: a head with a face, hands, legs and boots."""

import math

import numpy as np

import painting as pt
from painting import rgb
from shapes import spline

HEAD = lambda skin, p: skin.head(p)
TORSO = lambda skin, p: skin.torso(p)
ARM = lambda skin, p: skin.arm(p)
LEG = lambda skin, p: skin.leg(p)
FOOT = lambda skin, p: skin.foot(p)
SKIRT = lambda skin, p: skin.skirt(p)
CAPE = lambda skin, p: skin.cape(p)

EYE = (0.0335, 1.671)
MOUTH = 1.588


def bump(x, y, cx, cy, sx, sy):
    return math.exp(-(((x - cx) / sx) ** 2 + ((y - cy) / sy) ** 2))


def head(m, paint, wide=1.0, jaw=1.0, nose=1.0, soft=0.0, deep=1.0):
    """wide: whole head; jaw: its breadth; soft: rounder cheeks, softer brow."""
    # y, half width, front, back
    profile = [
        (1.440, 0.058, 0.042, 0.070), (1.500, 0.052, 0.050, 0.062),
        (1.523, 0.055, 0.066, 0.066), (1.534, 0.052 * jaw, 0.092, 0.072), (1.545, 0.060 * jaw, 0.104, 0.078),
        (1.566, 0.075 * jaw, 0.107, 0.087), (1.588, 0.084 * jaw, 0.106, 0.095),
        (1.602, 0.088 * jaw, 0.106, 0.099), (1.615, 0.091, 0.106, 0.103), (1.625, 0.093, 0.106, 0.106),
        (1.638, 0.095, 0.106, 0.109), (1.655, 0.097, 0.105, 0.113), (1.671, 0.098, 0.104, 0.116),
        (1.690, 0.098, 0.106, 0.118), (1.710, 0.098, 0.108, 0.118), (1.735, 0.095, 0.103, 0.115),
        (1.760, 0.084, 0.088, 0.103), (1.783, 0.050, 0.050, 0.064),
    ]
    n = 28
    grid = np.zeros((len(profile) + 1, n + 1, 3))
    for r, (y, rx, front, back) in enumerate(profile):
        for c in range(n + 1):
            s = 2 * (c % n) / n - 1
            a = math.pi * s - 0.60 * math.sin(math.pi * s)
            k, i = math.cos(a), math.sin(a)
            p = 2.25
            x = rx * wide * math.copysign(abs(i) ** (2 / p), i)
            z = (front if k > 0 else back) * math.copysign(abs(k) ** (2 / p), k)
            if k > 0 and y > 1.53:
                ax = abs(x)
                # Nose: a ridge that grows down to the tip.
                along = np.clip((1.690 - y) / (1.690 - 1.632), 0, 1)
                if y > 1.613:
                    size = (0.004 + 0.019 * along**1.3) * (1 if y > 1.622 else 0.45) * nose
                    z += size * math.exp(-((ax / (0.0085 + 0.0065 * along)) ** 2))
                z -= 0.011 * deep * bump(ax, y, EYE[0] + 0.002, EYE[1], 0.021, 0.013)
                z += 0.006 * (1 - soft) * bump(ax, y, 0.030, 1.694, 0.034, 0.009)
                z += (0.005 + 0.004 * soft) * bump(ax, y, 0.052, 1.632, 0.022, 0.020)
                z += 0.0055 * bump(ax, y, 0.0, MOUTH + 0.007, 0.021, 0.007)
                z += 0.0050 * bump(ax, y, 0.0, MOUTH - 0.010, 0.017, 0.007)
                z -= 0.0040 * bump(ax, y, 0.0, MOUTH - 0.001, 0.024, 0.0045)
                z += 0.003 * bump(ax, y, 0.0, 1.548, 0.036, 0.014)
            grid[r, c] = (x, y, z)
    grid[-1] = np.array([0, 1.793, -0.004])
    # Bottom to top is against the rows of a sheet: flip so that v runs down.
    part = m._add("head", grid[::-1], paint, HEAD, 2.1, True, False)
    m.head_grid = grid
    ear = [(0.092 * wide, 1.655, -0.010, 0.010, 0.012), (0.104 * wide, 1.655, -0.016, 0.022, 0.017),
           (0.112 * wide, 1.656, -0.022, 0.026, 0.020), (0.114 * wide, 1.656, -0.023, 0.020, 0.014)]
    m.tube("ear", ear, lambda s: paint_ear(s, paint), "head", n=8, mirror=True, front=(0, 0, 1))
    return part


def paint_ear(s, paint):
    s.feel(0.0, 0.88)
    return pt.shade(np.broadcast_to(paint.color, s.p.shape), 0.92 - 0.25 * pt.smooth(0.75, 1.0, s.v))


def face(color, iris=0x4A6E8C, brow=0x5A3820, lips=0xB06A55, brow_width=0.0048, brow_tilt=0.10, stubble=None,
         blush=0.35, lashes=0x2A1B14, eye=1.18, crease=0.0, eyeshadow=0.35, smile=0.0):
    base = pt.skin(color)

    def paint(s):
        c = base(s)
        x, y, z = s.p[..., 0], s.p[..., 1], s.p[..., 2]
        ax = abs(x)
        front = pt.smooth(0.0, 0.03, z)

        def spot(cx, cy, sx, sy):
            return np.exp(-(((ax - cx) / sx) ** 2 + ((y - cy) / sy) ** 2)) * front

        def over(c, tone, amount):
            return pt.mix(c, rgb(tone) if isinstance(tone, int) else tone, np.clip(amount, 0, 1))

        c = over(c, 0xC4573F, blush * spot(0.052, 1.628, 0.022, 0.016))
        c = over(c, 0xC4573F, blush * 0.7 * spot(0.0, 1.632, 0.012, 0.009))
        if stubble:
            low = pt.smooth(1.635, 1.585, y + 0.22 * np.clip(0.055 - ax, 0, 1) * (y > MOUTH)) * pt.smooth(-0.045, 0.0, z)
            low *= pt.smooth(1.515, 1.535, y)
            c = over(c, stubble, 0.42 * low * (0.6 + 0.6 * pt.cloud(s.p, 300, 41, 2)))
        # Planes of the face, lit from above.
        c = pt.shade(c, 1 - 0.26 * spot(0.0, 1.6185, 0.017, 0.0055) - 0.13 * spot(0.019, 1.640, 0.006, 0.018)
                     - 0.10 * spot(0.0, MOUTH - 0.020, 0.018, 0.005) + 0.09 * spot(0.0, 1.640, 0.006, 0.018)
                     + 0.06 * spot(0.0, 1.715, 0.05, 0.02))
        c = over(c, 0x7A4636, eyeshadow * spot(EYE[0], EYE[1] + 0.006, 0.024, 0.013))
        if crease:
            c = pt.shade(c, 1 - crease * spot(0.040 , 1.612, 0.004, 0.012) - crease * spot(EYE[0] + 0.004, 1.655, 0.014, 0.0025))
        # Lips.
        width = 0.0225
        t = np.clip(ax / width, 0, 1.2)
        y = y - smile * t**2
        upper = pt.smooth(0.0072, 0.0052, y - MOUTH + 0.004 * t**2) * pt.smooth(-0.0010, 0.0, y - MOUTH - 0.002 * t**2)
        lower = pt.smooth(-0.0100, -0.0075, y - MOUTH - 0.0085 * t**2) * pt.smooth(0.0010, 0.0, y - MOUTH - 0.002 * t**2)
        on = pt.smooth(1.0, 0.85, ax / width) * front
        c = over(c, rgb(lips) * 0.86, upper * on * 0.85)
        c = over(c, rgb(lips) * 1.06, lower * on * 0.75)
        c = over(c, 0x5A2A22, np.exp(-((y - MOUTH - 0.0025 * t**2) / 0.0014) ** 2) * pt.smooth(1.12, 0.9, ax / width) * front * 0.9)
        y = s.p[..., 1]
        # Eyes: almond, looking ahead.
        ex, ey = (ax - EYE[0]) / (0.0158 * eye), (y - EYE[1]) / (0.0082 * eye)
        lid = np.where(ey > 0, ex**2 + ey**2, ex**2 + (ey * 1.30) ** 2)
        white = pt.smooth(1.06, 0.88, lid) * front
        # Wet eyes and lips; the lids and the brows stand out a little. The rest of
        # the skin stays smooth.
        s.turn(np.maximum(upper, lower) * on, rough=0.70)
        s.turn(white, rough=0.74)
        s.h = s.h - 0.0010 * np.exp(-((y - MOUTH - 0.0025 * t**2) / 0.0022) ** 2) * pt.smooth(1.12, 0.9, ax / width) * front
        s.h = s.h + 0.0010 * pt.smooth(1.70, 1.20, lid) * front * (1 - white)
        c = over(c, lashes, pt.smooth(1.62, 1.15, np.where(ey > -0.15, ex**2 * 0.92 + (ey * 0.86) ** 2, 9)) * front * 0.95)
        c = over(c, 0xEFE8DC, white)
        c = over(c, 0x9A8A80, white * pt.smooth(0.1, 0.9, ey) * 0.75)
        r = np.hypot(ax - EYE[0] + 0.0008, y - EYE[1] - 0.0004) / eye
        c = over(c, rgb(iris) * 0.45, white * pt.smooth(0.0072, 0.0064, r))
        c = over(c, rgb(iris) * 1.15, white * pt.smooth(0.0060, 0.0045, r) * (0.7 - 45 * (y - EYE[1])))
        c = over(c, 0x15100E, white * pt.smooth(0.0033, 0.0026, r))
        c = over(c, 0xFFFFFF, white * pt.smooth(0.0021, 0.0014, np.hypot(x - np.sign(x) * EYE[0] - 0.0026, y - EYE[1] - 0.0030)))
        # Brows.
        along = (ax - 0.034) / 0.0225
        middle = 1.6905 + brow_tilt * (ax - 0.034) - 0.0045 * np.clip(along, 0, 2) ** 2
        thick = brow_width * (1 - 0.45 * np.clip(along, -0.2, 1.2))
        hairs = 0.75 + 0.4 * pt.noise(s.p, (420, 160, 1), 44)
        on = pt.smooth(1.25, 0.7, abs(y - middle) / thick) * pt.smooth(1.1, 0.88, abs(along)) * front * hairs
        s.h = s.h + 0.0011 * on
        c = over(c, brow, on)
        return pt.shade(c, 1 - 0.28 * pt.smooth(1.54, 1.50, y + 0.15 * np.clip(z, 0, 1)))
    paint.color = rgb(color)
    return paint


def hand(m, skeleton, paint, side="_l", mirror=False, open_=0.0):
    """A fist round the place where the weapon is held; `open_` 0..1 relaxes
    it. The palm looks at the body, the thumb forwards."""
    s, w = skeleton.at["hand_l"], skeleton.at["wrist_l"]
    mirror = mirror or ("only" if side == "_r" else False)
    who = "wrist_"
    knuckle = s + np.array([0.026, 0.004, 0.0])
    m.tube("palm", [(w[0], w[1] + 0.012, w[2], 0.022, 0.027), (w[0] + 0.004, w[1] - 0.014, w[2] + 0.002, 0.021, 0.031),
                    (w[0] + 0.010, w[1] - 0.040, w[2] + 0.008, 0.020, 0.040, 0.037, 2.5),
                    (knuckle[0], knuckle[1] + 0.022, s[2], 0.019, 0.045, 0.044, 2.8),
                    (knuckle[0] - 0.002, knuckle[1] - 0.004, s[2] - 0.001, 0.015, 0.043, 0.043, 2.8)],
           paint, who, n=10, mirror=mirror)
    # The knuckles stay where they are; an open hand curls round a wider arc.
    radius = 0.029 + 0.030 * open_
    length = 0.135 - 0.045 * open_
    center = s + np.array([0.0256 - radius * math.cos(math.radians(28)), 0.0136 - radius * math.sin(math.radians(28)), 0])
    for i in range(4):
        z = s[2] + 0.0335 - 0.0225 * i
        size = (0.0118, 0.0125, 0.0120, 0.0106)[i]
        last = 28 - math.degrees(length * (1.0, 1.04, 1.0, 0.90)[i] / radius) - 7 * i * open_
        turns = np.linspace(28, last, 6)
        rings = [(center[0] + radius * math.cos(math.radians(a)), center[1] + radius * math.sin(math.radians(a)) * (1.05),
                  z + 0.003 * (1.5 - i) * open_ * k / 5, size * (1 - 0.035 * k), size * (1 - 0.035 * k))
                 for k, a in enumerate(turns)]
        m.tube(f"finger{i}", rings, paint, who, n=5, mirror=mirror, front=(0, 0, 1), detail=0.8)
    o = open_
    m.tube("thumb", [(w[0] - 0.002, w[1] - 0.022, w[2] + 0.022, 0.012, 0.012), (s[0] - 0.004, s[1] + 0.046, s[2] + 0.046, 0.0145, 0.0145),
                     (s[0] - 0.020, s[1] + 0.028 - 0.010 * o, s[2] + 0.056, 0.0130, 0.0130),
                     (s[0] - 0.034 + 0.008 * o, s[1] + 0.008 - 0.020 * o, s[2] + 0.050, 0.0118, 0.0118),
                     (s[0] - 0.037 + 0.010 * o, s[1] - 0.010 - 0.022 * o, s[2] + 0.038, 0.0085, 0.0085)],
           paint, who, n=6, mirror=mirror, front=(0, 1, 0), detail=0.8)


def boots(m, paint, top=0.43, cuff=None, size=1.0, shaft=1.0):
    def ground(p, a, t):
        return np.array([p[0], max(p[1], 0.0), p[2]])

    k = size
    foot = [(0.112, 0.045, -0.092, 0.020, 0.028, 0.030, 2.2), (0.112, 0.050, -0.080, 0.040 * k, 0.050, 0.060, 2.4),
            (0.112, 0.062, -0.045, 0.047 * k, 0.084, 0.075, 2.4), (0.113, 0.062, 0.010, 0.048 * k, 0.076, 0.075, 2.4),
            (0.116, 0.052, 0.055, 0.051 * k, 0.046, 0.065, 2.4), (0.119, 0.043, 0.100, 0.055 * k, 0.036, 0.055, 2.5),
            (0.122, 0.038, 0.140, 0.053 * k, 0.031, 0.050, 2.5), (0.124, 0.034, 0.172, 0.041 * k, 0.026, 0.045, 2.4),
            (0.125, 0.030, 0.190, 0.020 * k, 0.016, 0.035, 2.2)]
    m.tube("foot", foot, pt.layers(paint, sole), FOOT, n=12, front=(0, 1, 0), mirror=True, shape=ground)
    f = shaft
    rings = [(0.112, 0.060, -0.020, 0.043 * f, 0.055, 0.052), (0.112, 0.105, -0.022, 0.044 * f, 0.050, 0.050),
             (0.111, 0.160, -0.018, 0.045 * f, 0.047, 0.052), (0.109, 0.250, -0.012, 0.055 * f, 0.053, 0.066),
             (0.108, 0.330, -0.006, 0.061 * f, 0.058, 0.071), (0.107, top - 0.02, 0.002, 0.060 * f, 0.061, 0.064)]
    if cuff:
        m.tube("shaft", rings, paint, LEG, n=12, mirror=True, caps=(False, False))
        m.tube("cuff", [(0.107, top - 0.085, 0.000, 0.063 * f, 0.063, 0.071), (0.107, top - 0.080, 0.000, 0.071 * f, 0.071, 0.078),
                        (0.107, top - 0.030, 0.003, 0.074 * f, 0.075, 0.079), (0.107, top + 0.004, 0.004, 0.077 * f, 0.079, 0.079),
                        (0.107, top + 0.008, 0.004, 0.071 * f, 0.073, 0.073), (0.107, top - 0.015, 0.004, 0.058 * f, 0.060, 0.060)],
               cuff, LEG, n=12, mirror=True, caps=(False, False))
    else:
        rings += [(0.107, top, 0.003, 0.063 * f, 0.065, 0.066), (0.107, top + 0.002, 0.003, 0.055 * f, 0.057, 0.058)]
        m.tube("shaft", rings, paint, LEG, n=12, mirror=True, caps=(False, False))


def sole(s, c):
    y = s.p[..., 1]
    c = pt.mix(c, rgb(0x2B2019) * 1.0, pt.smooth(0.022, 0.017, y))
    s.h = s.h - 0.0030 * np.exp(-((y - 0.024) / 0.004) ** 2)
    s.turn(pt.smooth(0.022, 0.017, y), rough=0.88)
    return pt.shade(c, 1 - 0.35 * np.exp(-((y - 0.024) / 0.004) ** 2))


def trousers(m, paint, wide=1.0, low=0.36):
    rings = [(0.075, 1.000, 0.000, 0.075, 0.085, 0.090), (0.088, 0.940, 0.000, 0.084 * wide, 0.092, 0.100),
             (0.096, 0.860, 0.002, 0.084 * wide, 0.090, 0.096), (0.099, 0.760, 0.004, 0.077 * wide, 0.082, 0.084),
             (0.102, 0.650, 0.006, 0.069 * wide, 0.075, 0.073), (0.104, 0.570, 0.009, 0.063 * wide, 0.069, 0.066),
             (0.106, 0.530, 0.012, 0.062 * wide, 0.068, 0.063), (0.106, 0.495, 0.013, 0.062 * wide, 0.067, 0.062),
             (0.106, 0.460, 0.010, 0.061 * wide, 0.063, 0.063), (0.107, 0.420, 0.004, 0.058 * wide, 0.058, 0.064),
             (0.107, low, 0.000, 0.050, 0.050, 0.056)]
    m.tube("leg", rings, paint, LEG, n=12, mirror=True, caps=(True, False))


def arm_path(skeleton):
    """Points of the left arm by share: 0 shoulder, 1 elbow, 2 wrist."""
    a, b, c = (skeleton.at[n] for n in ("upper_arm_l", "forearm_l", "wrist_l"))

    def at(t):
        # A soft bend at the elbow.
        p = a + (b - a) * t if t < 1 else b + (c - b) * (t - 1)
        d = abs(t - 1)
        if d < 0.15:
            low, high = a + (b - a) * 0.85, b + (c - b) * 0.15
            k = (t - 0.85) / 0.30
            p = (1 - k) ** 2 * low + 2 * k * (1 - k) * b + k * k * high
        return p
    return at


def arm_tube(m, name, skeleton, rings, paint, n=10, sub=1, caps=(True, True), detail=1.0, mirror=True, weight=ARM, shape=None):
    """rings: (share along the arm, radius x, radius z)"""
    at = arm_path(skeleton)
    return m.tube(name, [(*at(t), rx, rz) for t, rx, rz in rings], paint, weight, n=n, sub=sub, caps=caps,
                  detail=detail, mirror=mirror, shape=shape)


def surface(rings, wide=0.0):
    """function(angle in degrees, height) -> point on a body described by level
    rings, `wide` metres outside of it."""
    rows = spline(np.array([list(r) + ([r[5]] if False else []) for r in rings], float), 6)
    rows = rows[np.argsort(rows[:, 1])]

    def at(angle, y, out=0.0):
        x, z, rx, rf, rb, p = (np.interp(y, rows[:, 1], rows[:, k]) for k in (0, 2, 3, 4, 5, 6))
        a = math.radians(angle)
        s, k = math.sin(a), math.cos(a)
        e = wide + out
        return np.array([x + (rx + e) * math.copysign(abs(s) ** (2 / p), s), y,
                         z + ((rf if k > 0 else rb) + e) * math.copysign(abs(k) ** (2 / p), k)])
    return at


def full(rings):
    """Level rings with all seven numbers."""
    out = []
    for r in rings:
        r = list(r)
        if len(r) == 5:
            r.append(r[4])
        if len(r) == 6:
            r.append(2.0)
        out.append(tuple(r))
    return out


def from_head(p):
    return np.array([p[0], p[1] - 1.66, p[2] + 0.005])


def lock(m, name, path, width, depth, paint, weight="head", mirror=False, n=5, front=from_head, tip=0.15, sub=1):
    """A strand of hair along a path of points."""
    path = spline(np.array(path, float), sub)
    count = len(path)
    rings = []
    for i, p in enumerate(path):
        t = i / (count - 1)
        k = (0.30 + 0.70 * math.sin(math.pi * min(0.5, t * 1.5))) if t < 0.5 else 1.0 - (1 - tip) * ((t - 0.5) / 0.5) ** 1.5
        rings.append((*p, width * k, depth * k))
    m.tube(name, rings, paint, weight, n=n, mirror=mirror, front=front)


