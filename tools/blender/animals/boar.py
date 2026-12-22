"""The boar: a heavy wedge. High shoulders, big low head, tusks, a crest of
bristles, thin short legs. 0.95 m to the crest, 1.55 m long."""

import numpy as np

import form
from form import turn, unit
from fur import mix, noise, ramp, rgb, smooth
from motion import tilt_to  # noqa: F401
from rig import Pose, curve

NAME = "boar"
JOINTS = {
    "hips": (None, (0, 0.520, -0.36)),
    "spine": ("hips", (0, 0.550, -0.12)),
    "chest": ("spine", (0, 0.560, 0.08)),
    "neck": ("chest", (0, 0.555, 0.28)),
    "head": ("neck", (0, 0.540, 0.42)),
    "jaw": ("head", (0, 0.445, 0.50)),
    "ear_*": ("head", (0.080, 0.645, 0.43)),
    "tail": ("hips", (0, 0.590, -0.575)),
    "tail_mid": ("tail", (0, 0.520, -0.635)),
    "tail_tip": ("tail_mid", (0, 0.440, -0.660)),
    "front_shoulder_*": ("chest", (0.110, 0.620, 0.14)),
    "front_upper_*": ("front_shoulder_*", (0.135, 0.430, 0.25)),
    "front_lower_*": ("front_upper_*", (0.140, 0.335, 0.150)),
    "front_foot_*": ("front_lower_*", (0.130, 0.165, 0.185)),
    "front_paw_*": ("front_foot_*", (0.130, 0.050, 0.200)),
    "back_upper_*": ("hips", (0.115, 0.480, -0.38)),
    "back_lower_*": ("back_upper_*", (0.140, 0.330, -0.285)),
    "back_foot_*": ("back_lower_*", (0.125, 0.205, -0.450)),
    "back_paw_*": ("back_foot_*", (0.125, 0.050, -0.420)),
}
SOLE = (0, -0.050, 0.050)
STROKES = 24000


def body():
    b = form.Body()
    b.ball("chest", (0, 0.525, 0.12), (0.195, 0.235, 0.260), 0.06)
    b.ball("chest", (0, 0.690, 0.10), (0.100, 0.135, 0.230), 0.09, pitch=6)
    b.ball("spine", (0, 0.520, -0.12), (0.185, 0.205, 0.240), 0.08)
    b.ball("hips", (0, 0.510, -0.35), (0.172, 0.195, 0.230), 0.08)
    b.ball("hips", (0, 0.520, -0.50), (0.110, 0.140, 0.105), 0.06)
    b.ball("neck", (0, 0.560, 0.32), (0.155, 0.185, 0.170), 0.09, pitch=20)
    # Head: a long wedge.
    b.ball("head", (0, 0.550, 0.465), (0.122, 0.125, 0.130), 0.05, pitch=20)
    b.ball("head", (0.075, 0.490, 0.465), (0.058, 0.085, 0.075), 0.05, roll=10)
    b.limb("head", (0, 0.545, 0.52), (0, 0.462, 0.742), 0.088, 0.052, 0.05, wide=1.0)
    b.limb("head", (0, 0.480, 0.55), (0, 0.440, 0.735), 0.066, 0.046, 0.03, wide=1.12)
    b.ball("head", (0.058, 0.600, 0.555), (0.034, 0.020, 0.052), 0.02, pitch=26, roll=-14)
    b.ball("head", (0.050, 0.432, 0.715), (0.024, 0.022, 0.036), 0.02)
    # Forelegs: a massive shoulder on a thin leg.
    b.ball("front_shoulder_l", (0.135, 0.510, 0.185), (0.068, 0.165, 0.120), 0.05, pitch=-22)
    b.limb("front_upper_l", (0.136, 0.430, 0.225), (0.140, 0.335, 0.165), 0.082, 0.058, 0.05, wide=0.9)
    b.limb("front_lower_l", (0.140, 0.330, 0.162), (0.131, 0.175, 0.185), 0.050, 0.029, 0.03)
    b.limb("front_foot_l", (0.130, 0.165, 0.186), (0.130, 0.060, 0.200), 0.030, 0.029, 0.02)
    b.ball("front_paw_l", (0.130, 0.060, 0.205), (0.033, 0.030, 0.036), 0.012)
    # Hind legs: a round ham.
    b.ball("back_upper_l", (0.115, 0.450, -0.365), (0.078, 0.165, 0.140), 0.05, pitch=-12)
    b.limb("back_upper_l", (0.122, 0.410, -0.330), (0.138, 0.335, -0.300), 0.095, 0.066, 0.05, wide=0.75)
    b.limb("back_lower_l", (0.139, 0.325, -0.300), (0.126, 0.215, -0.430), 0.060, 0.034, 0.04, wide=0.9)
    b.limb("back_foot_l", (0.125, 0.205, -0.440), (0.125, 0.060, -0.420), 0.030, 0.028, 0.02)
    b.ball("back_paw_l", (0.125, 0.060, -0.415), (0.032, 0.030, 0.035), 0.012)
    # Tail: a thin cord.
    b.limb("tail", (0, 0.590, -0.575), (0, 0.520, -0.635), 0.026, 0.017, 0.02)
    b.limb("tail_mid", (0, 0.520, -0.635), (0, 0.440, -0.660), 0.017, 0.016, 0.01)
    b.limb("tail_tip", (0, 0.440, -0.660), (0, 0.395, -0.665), 0.016, 0.014, 0.01)
    return b


def flow(p):
    d = np.zeros_like(p)
    d[:, 2], d[:, 1] = -1.0, -0.55
    legs = 1 - smooth(0.28, 0.42, p[:, 1])
    d[:, 1] -= 2.0 * legs * (np.abs(p[:, 0]) > 0.05)
    crest = smooth(0.66, 0.78, p[:, 1])
    d[:, 1] += 0.35 * crest
    d[:, 1] -= 1.0 * (p[:, 2] < -0.55)
    return unit(d)


def long(p):
    l = np.full(len(p), 0.060)
    l = np.where(p[:, 1] < 0.30, 0.034, l)
    l = np.where(p[:, 1] < 0.08, 0.018, l)
    head = smooth(0.42, 0.52, p[:, 2])
    l = l * (1 - head) + 0.034 * head
    snout = smooth(0.60, 0.68, p[:, 2])
    return l * (1 - snout) + 0.017 * snout


def color(p, n):
    x, y, z = np.abs(p[:, 0]), p[:, 1], p[:, 2]
    big = noise(p * (0.6, 1, 1), 0.10, 21) - 0.5
    small = noise(p, 0.028, 22) - 0.5
    top = np.interp(z, [-0.6, -0.35, 0.1, 0.3, 0.45], [0.66, 0.71, 0.82, 0.74, 0.68])
    h = (y - 0.30) / (top - 0.30) + 0.32 * big + 0.16 * small
    c = ramp(h, 0x8A674C, 0x966F50, 0x87603F, 0x6E4C35, 0x523829, 0x3E2B22)
    # A dusty light patch over the flank and shoulder.
    dust = np.exp(-(((y - 0.55) / 0.10) ** 2 + ((z + 0.05) / 0.35) ** 2)) * smooth(-0.1, 0.35, big + small + 0.1)
    c = mix(c, rgb(0xA98260), 0.45 * dust)
    leg = 1 - smooth(0.22, 0.36, y)
    c = mix(c, ramp(0.5 + big + small, 0x3C2A22, 0x4B3529, 0x5C4333), leg)
    # Face: dark mask, light bristles along the jaw, bare pink snout.
    head = smooth(0.42, 0.52, z)
    face = ramp((y - 0.42) / 0.22 + 0.3 * big, 0xA98767, 0x8C6749, 0x674733, 0x4F3729)
    c = mix(c, face, head)
    snout = smooth(0.66, 0.77, z)
    c = mix(c, ramp(0.5 + big + small, 0x8A5F4E, 0xA17563), 0.8 * snout)
    whisker = head * np.exp(-(((y - 0.47) / 0.030) ** 2 + ((z - 0.55) / 0.07) ** 2)) * (x > 0.05)
    c = mix(c, rgb(0xC2A27C), 0.6 * whisker)
    rim = np.exp(-(((x - 0.092) / 0.024) ** 2 + ((y - 0.572) / 0.020) ** 2 + ((z - 0.572) / 0.034) ** 2))
    c = mix(c, rgb(0x2C1F1A), np.clip(1.3 * rim, 0, 1))
    tail = (z < -0.60) & (y < 0.58)
    c = np.where(tail[:, None], rgb(0x5A4032), c)
    return c


EYE = np.array([0.0935, 0.572, 0.570])
GAZE = unit([0.72, 0.03, 0.69])


def kind(p, n):
    mouth = (p[:, 2] > 0.60) & (n[:, 1] < -0.80) & (p[:, 1] < 0.44) & (np.abs(p[:, 0]) < 0.05)
    return np.where(mouth, "mouth", "fur")


def fine(p):
    head = smooth(0.42, 0.54, p[:, 2])
    legs = 0.55 * (1 - smooth(0.25, 0.40, p[:, 1]))
    tail = 0.5 * (p[:, 2] < -0.59)
    return np.clip(0.12 + 0.75 * head + legs + tail, 0, 1)


def room(p):
    return 1 + 0.8 * smooth(0.44, 0.54, p[:, 2]) - 0.15 * (p[:, 1] < 0.3)


def details(mesh, b, rng):
    head = "head"
    m = turn(0, np.degrees(np.arctan2(GAZE[0], GAZE[2])), 0)
    e, faces, n = form.ball(EYE, (0.0165, 0.0135, 0.0140), 6, 10, m @ turn(0, 0, -16))
    mesh.pair(e, faces, head, "eye", n)
    e, outer, inner = form.ear((0.085, 0.632, 0.425), 0.135, 0.100, 34, 16, 34, 0.40)
    mesh.pair(e, outer, "ear_l", "tuft")
    mesh.pair(e, inner, "ear_l", "ear")
    # Snout: a round plate with a rim, tilted a little upwards, two nostrils.
    c = np.array([0, 0.450, 0.808])
    tilt = turn(-8)
    rings = [(-0.030, 0.052), (-0.010, 0.066), (0.006, 0.064), (0.010, 0.050)]
    p, faces, sides = [], [], 12
    for z, r in rings:
        for s in range(sides):
            t = 2 * np.pi * s / sides
            p.append(c + tilt @ np.array([r * np.cos(t), 0.92 * r * np.sin(t), z]))
    p.append(c + tilt @ np.array([0, 0, 0.012]))
    for i in range(len(rings) - 1):
        for s in range(sides):
            t = (s + 1) % sides
            faces.append((i * sides + s, i * sides + t, (i + 1) * sides + t, (i + 1) * sides + s))
    k = (len(rings) - 1) * sides
    faces += [(k + s, k + (s + 1) % sides, len(p) - 1) for s in range(sides)]
    mesh.add(p, faces, head, "nose")
    # Lower jaw.
    p, faces = form.horn([(0, 0.460, 0.43), (0, 0.428, 0.53), (0, 0.408, 0.63), (0, 0.400, 0.715), (0, 0.406, 0.760)],
                         [0.050, 0.058, 0.046, 0.036, 0.018], 8, 1.25)
    lid = np.interp(p[:, 2], [0.43, 0.55, 0.65, 0.76], [0.48, 0.446, 0.428, 0.414])
    p[:, 1] = np.minimum(p[:, 1], lid)
    out = [np.cross(p[f[1]] - p[f[0]], p[f[2]] - p[f[0]]) for f in faces]
    if np.mean([np.dot(o, p[list(f)].mean(0) - (0, 0.405, 0.62)) for o, f in zip(out, faces)]) < 0:
        faces, out = [f[::-1] for f in faces], [-o for o in out]
    flat = [unit(o)[1] > 0.75 for o in out]
    mesh.add(p, [f for f, t in zip(faces, flat) if not t], "jaw", "jaw")
    mesh.add(p, [f for f, t in zip(faces, flat) if t], "jaw", "mouth")
    # Tusks: big ones from the lower jaw, short ones above them.
    p, faces = form.horn([(0.044, 0.398, 0.700), (0.082, 0.408, 0.716), (0.112, 0.442, 0.722), (0.120, 0.492, 0.708), (0.108, 0.540, 0.682)],
                         [0.018, 0.019, 0.016, 0.011, 0], 6)
    mesh.pair(p, faces, "jaw", "tooth")
    p, faces = form.horn([(0.050, 0.432, 0.655), (0.082, 0.430, 0.664), (0.098, 0.456, 0.664), (0.096, 0.484, 0.654)],
                         [0.015, 0.014, 0.010, 0], 5)
    mesh.pair(p, faces, "head", "tooth")
    # Cloven hooves, flat below, pointed to the front.
    for leg, x, z in (("front", 0.130, 0.205), ("back", 0.125, -0.415)):
        for side in (-0.0185, 0.0185):
            p, faces = form.horn([(x + side * 0.9, 0.066, z - 0.004), (x + side, 0.040, z + 0.006), (x + side * 1.08, 0.0, z + 0.016)],
                                 [0.017, 0.0225, 0.026], 6)
            p[:, 2] += np.where(p[:, 2] > z + 0.018, 0.018, 0.0) * (1 - p[:, 1] / 0.07)
            p[-6:, 1] = 0
            mesh.pair(p, faces, f"{leg}_paw_l", "claw")
    # Dewclaws.
    for leg, x, z in (("front", 0.130, 0.170), ("back", 0.125, -0.452)):
        for side in (-0.022, 0.022):
            p, faces = form.horn([(x + side, 0.092, z + 0.006), (x + side * 1.2, 0.066, z - 0.012)], [0.011, 0], 4)
            mesh.pair(p, faces, f"{leg}_paw_l", "claw")

    # The crest: standing bristles from the forehead to the rump, three rows.
    crest = [(0.700, 0.500), (0.725, 0.455), (0.750, 0.405), (0.775, 0.355), (0.800, 0.300), (0.820, 0.240), (0.830, 0.180),
             (0.835, 0.115), (0.830, 0.050), (0.815, -0.015), (0.790, -0.080), (0.765, -0.150), (0.740, -0.220),
             (0.725, -0.300), (0.710, -0.380)]
    for y, z in crest:
        l = np.interp(z, [-0.38, -0.1, 0.12, 0.30, 0.50], [0.085, 0.120, 0.165, 0.150, 0.085])
        lift = np.interp(z, [-0.38, -0.1, 0.12, 0.50], [16, 30, 42, 36])
        form.locks(mesh, b, [(0, y, z)], (0, 0, -1), rng, l, l * 0.40, lift, 0.14, sink=0.02)
        form.locks(mesh, b, [(0.034, y - 0.012, z - 0.03)], (0.14, 0, -1), rng, l * 0.85, l * 0.36, lift * 0.62, 0.14, sink=0.016)
    # Shaggy neck, shoulders and flanks.
    neck = [(0.115, 0.700, 0.330), (0.150, 0.640, 0.345), (0.158, 0.570, 0.360), (0.145, 0.500, 0.370), (0.110, 0.430, 0.370),
            (0.110, 0.755, 0.240), (0.160, 0.690, 0.240), (0.185, 0.610, 0.250)]
    form.locks(mesh, b, neck, lambda c: (0.18 * np.sign(c[0]), -0.80, -1.0), rng, 0.125, 0.056, 13, 0.18)
    cheeks = [(0.130, 0.590, 0.440), (0.135, 0.535, 0.450), (0.130, 0.480, 0.450), (0.105, 0.435, 0.470)]
    form.locks(mesh, b, cheeks, lambda c: (0.35 * np.sign(c[0]), -0.60, -0.9), rng, 0.090, 0.044, 19, 0.12)
    flank = [(0.190, 0.640, 0.12), (0.200, 0.560, 0.08), (0.185, 0.680, 0.02), (0.195, 0.600, -0.04), (0.195, 0.510, -0.06),
             (0.175, 0.660, -0.13), (0.185, 0.580, -0.18), (0.170, 0.640, -0.27), (0.180, 0.550, -0.42)]
    form.locks(mesh, b, flank, lambda c: (0, -0.60, -1.0), rng, 0.095, 0.044, 8, 0.18)
    belly = [(0.05, 0.300, 0.12), (0.09, 0.310, 0.05), (0.04, 0.305, -0.01), (0.09, 0.325, -0.08), (0.04, 0.325, -0.14)]
    form.locks(mesh, b, belly, lambda c: (0, -0.5, -1.0), rng, 0.080, 0.040, 16, 0.15)
    chest = [(0, 0.420, 0.390), (0.045, 0.390, 0.370), (0, 0.360, 0.345), (0.05, 0.340, 0.320)]
    form.locks(mesh, b, chest, lambda c: (0, -1.0, -0.3), rng, 0.085, 0.042, 14, 0.15)
    ham = [(0.110, 0.480, -0.530), (0.135, 0.420, -0.480), (0.135, 0.360, -0.440)]
    form.locks(mesh, b, ham, lambda c: (0, -0.95, -0.45), rng, 0.075, 0.040, 13, 0.15)
    elbow = [(0.140, 0.340, 0.105), (0.140, 0.290, 0.120)]
    form.locks(mesh, b, elbow, lambda c: (0, -0.9, -0.6), rng, 0.060, 0.034, 13, 0.10)
    for k in range(4):  # Tassel.
        t = 2 * np.pi * k / 4
        c = (0.016 * np.cos(t), 0.405, -0.664 + 0.016 * np.sin(t))
        form.locks(mesh, b, [c], (0, -1.0, -0.15), rng, 0.085, 0.036, 6, 0.10, mirror=False)


def paint(t):
    p, n = t.p, t.n
    i = t.of("nose")
    base = ramp(noise(p[i], 0.02, 3), 0x8E5F50, 0xA97665, 0xB98878)
    x, y = np.abs(p[i, 0]), p[i, 1]
    hole = np.exp(-((x - 0.024) / 0.0105) ** 4 - ((y - 0.450 + 0.35 * (x - 0.024)) / 0.017) ** 4) * (n[i, 2] > 0.75)
    base = mix(base, rgb(0x2A1816), np.clip(1.4 * hole, 0, 1))
    t.color[i] = base * (0.82 + 0.22 * smooth(-0.6, 0.6, n[i, 1]))[:, None]
    i = t.of("mouth")
    t.color[i] = ramp(noise(p[i], 0.012, 5), 0x4A1C1E, 0x7C3236)
    i = t.of("tooth")
    grown = smooth(0.41, 0.50, p[i, 1])
    t.color[i] = ramp(grown + 0.25 * (noise(p[i] * (1, 0.4, 1), 0.01, 6) - 0.5), 0xB79A6C, 0xDCCBA0, 0xEFE6CB)
    i = t.of("claw")
    t.color[i] = ramp(p[i, 1] / 0.06 + 0.3 * noise(p[i], 0.015, 8), 0x2C2524, 0x4A3E39, 0x5A4A42)
    i = t.of("ear")
    t.color[i] = ramp(noise(p[i] * (3, 0.7, 1), 0.02, 7), 0x6A4538, 0x8C5F4E)
    import wolf

    wolf.eyes(t, EYE, GAZE, 0x1A0E0B, 0xD9562A, 0x8A2415, 0.85, 0.42)


# --- motion ----------------------------------------------------------------------

IDLE = dict(sway=1.2, look=7, nod=11, jaw=5, tail=(9, 16, 20), tail_waves=4)
GAIT = dict(
    frames=26, duty=0.225, narrow=0.85,
    down=dict(back_l=0.0, back_r=0.13, front_l=0.41, front_r=0.55),
    front=dict(centre=0.0, lift=0.115, heel=(-14, 4, 36, 100), paw=(42, 90)),
    back=dict(centre=0.045, lift=0.095, heel=(-8, 10, 46, 70), paw=(42, 80)),
    gathered=0.90, rise=0.27, drop=-0.030, bounce=0.024, flex=4.5, rock=6.0, shoulder=13,
    neck=10, head=4, nod=5, jaw=4, ears=-24, tail=((38, 14), (10, 18), (6, 22)),
)
DEATH = dict(drop=0.08, sink=0.45, fold=0.10, aside=0.15, neck=(6, -7), head=(4, -9), side=5, jaw=9, tail=(30, 8, -8),
             front_l=(-0.05, 0.04, 0.08, 30, 40), front_r=(-0.10, 0.03, 0.02, 10, 20),
             back_l=(-0.05, 0.04, 0.07, 18, 30), back_r=(-0.10, 0.03, -0.03, 20, 34))


def attack(rig, t):
    """Lowers its head, drives forward and throws the tusks up at 0.32 s."""
    v = lambda *keys: float(curve(t, *keys))
    pose = Pose(rig)
    pose.shift = np.array([0,
                           v((0, 0), (0.13, -0.050), (0.25, -0.035), (0.35, 0.030), (0.46, -0.025), (0.60, -0.008), (0.70, 0)),
                           v((0, 0), (0.13, -0.11), (0.29, 0.27), (0.36, 0.32), (0.52, 0.18), (0.70, 0))])
    pose.turn("hips", v((0, 0), (0.13, 2.5), (0.24, 2.5), (0.35, -10), (0.47, 2), (0.70, 0)), v((0.26, 0), (0.36, -4), (0.52, 0)))
    pose.turn("spine", v((0, 0), (0.13, 3), (0.25, 2), (0.36, -5), (0.48, 1), (0.70, 0)))
    pose.turn("chest", v((0, 0), (0.13, 3), (0.25, 2), (0.36, -5), (0.48, 1), (0.70, 0)), 0, v((0.26, 0), (0.36, 5), (0.52, 0)))
    pose.turn("neck", v((0, 0), (0.13, 9), (0.25, 13), (0.345, -20), (0.48, -6), (0.58, 5), (0.70, 0)),
              v((0.24, 0), (0.35, -9), (0.55, 0)))
    pose.turn("head", v((0, 0), (0.13, 11), (0.25, 13), (0.34, -26), (0.48, -6), (0.58, 4), (0.70, 0)),
              v((0.24, 0), (0.35, -10), (0.55, 0)), v((0.12, 0), (0.25, -8), (0.35, 16), (0.55, 0)))
    pose.turn("jaw", v((0, 0), (0.13, 4), (0.27, 6), (0.36, 17), (0.52, 7), (0.70, 0)))
    for ear in ("ear_l", "ear_r"):
        pose.turn(ear, v((0, 0), (0.13, -28), (0.45, -28), (0.70, 0)))
    for i, joint in enumerate(("tail", "tail_mid", "tail_tip")):
        lag = 0.03 * i
        pose.turn(joint, v((0, 0), (0.13 + lag, 44), (0.30 + lag, 50), (0.48 + lag, 20), (0.70, 0)))
    # A bound: the forelegs reach out, the hind legs push, then follow.
    for leg, late in (("front_l", 0.0), ("front_r", 0.03)):
        ahead = v((0.135 + late, 0), (0.30 + late, 0.33), (0.41 + late, 0.29), (0.50 + late, 0.29), (0.63 + late, 0))
        up = (v((0.135 + late, 0), (0.21 + late, 0.06), (0.335 + late, 0.15), (0.43 + late, 0))
              + v((0.50 + late, 0), (0.565 + late, 0.045), (0.63 + late, 0)))
        heel = v((0, 0), (0.12, 10), (0.21 + late, 46), (0.29 + late, -6), (0.34 + late, 14), (0.41 + late, -4), (0.50 + late, 8), (0.56 + late, 42), (0.64 + late, 0))
        paw = v((0.135 + late, 0), (0.21 + late, 45), (0.29 + late, 4), (0.34 + late, 20), (0.41 + late, 0), (0.50 + late, 0), (0.56 + late, 32), (0.63 + late, 0))
        pose.foot(leg, rig.stand(leg) + np.array([0, up, ahead]), heel, paw)
        pose.turn("front_shoulder_" + leg[-1], v((0, 0), (0.12, 6), (0.26, -14), (0.42, 3), (0.70, 0)))
    for leg, late in (("back_l", 0.0), ("back_r", 0.025)):
        ahead = v((0.215 + late, 0), (0.335 + late, 0.20), (0.53 + late, 0.20), (0.655 + late, 0))
        up = v((0.215 + late, 0), (0.275 + late, 0.06), (0.335 + late, 0)) + v((0.53 + late, 0), (0.59 + late, 0.035), (0.655 + late, 0))
        heel = v((0, 0), (0.12, 12), (0.215 + late, 46), (0.28 + late, 56), (0.35 + late, 24), (0.50 + late, 4), (0.59 + late, 30), (0.66 + late, 0))
        paw = v((0.12, 0), (0.215 + late, 42), (0.28 + late, 50), (0.345 + late, 6), (0.40 + late, 0), (0.53 + late, 0), (0.59 + late, 26), (0.655 + late, 0))
        pose.foot(leg, rig.stand(leg) + np.array([0, up, ahead]), heel, paw)
    return pose
