"""The wolf: lean, long legs, pointed ears, bushy tail. 0.95 m to the ears,
1.6 m long. Also drawn as the alpha wolf: 1.7 times as large and tinted dark
blue-grey, so the colours here are light enough to survive that."""

import numpy as np

import form
from form import turn, unit
from fur import mix, noise, ramp, rgb, smooth

NAME = "wolf"
JOINTS = {
    "hips": (None, (0, 0.625, -0.34)),
    "spine": ("hips", (0, 0.635, -0.12)),
    "chest": ("spine", (0, 0.630, 0.08)),
    "neck": ("chest", (0, 0.685, 0.27)),
    "head": ("neck", (0, 0.800, 0.42)),
    "jaw": ("head", (0, 0.770, 0.475)),
    "ear_*": ("head", (0.052, 0.880, 0.43)),
    "tail": ("hips", (0, 0.655, -0.46)),
    "tail_mid": ("tail", (0, 0.560, -0.57)),
    "tail_tip": ("tail_mid", (0, 0.440, -0.65)),
    "front_shoulder_*": ("chest", (0.075, 0.675, 0.16)),
    "front_upper_*": ("front_shoulder_*", (0.095, 0.520, 0.27)),
    "front_lower_*": ("front_upper_*", (0.098, 0.415, 0.150)),
    "front_foot_*": ("front_lower_*", (0.090, 0.185, 0.185)),
    "front_paw_*": ("front_foot_*", (0.090, 0.045, 0.205)),
    "back_upper_*": ("hips", (0.080, 0.590, -0.36)),
    "back_lower_*": ("back_upper_*", (0.100, 0.400, -0.255)),
    "back_foot_*": ("back_lower_*", (0.090, 0.235, -0.455)),
    "back_paw_*": ("back_foot_*", (0.090, 0.045, -0.415)),
}
SOLE = (0, -0.045, 0.075)
STROKES = 26000


def body():
    b = form.Body()
    # Trunk: deep chest, tucked belly, narrow waist.
    b.ball("chest", (0, 0.590, 0.12), (0.118, 0.158, 0.200), 0.05)
    b.ball("chest", (0, 0.565, 0.24), (0.092, 0.125, 0.110), 0.06)
    b.limb("spine", (0, 0.625, 0.02), (0, 0.635, -0.20), 0.115, 0.092, 0.08, wide=0.92)
    b.ball("hips", (0, 0.625, -0.33), (0.104, 0.112, 0.160), 0.07)
    b.ball("hips", (0, 0.640, -0.44), (0.070, 0.080, 0.070), 0.05)
    # Withers and the strong neck.
    b.ball("chest", (0, 0.700, 0.13), (0.068, 0.062, 0.130), 0.06)
    b.limb("neck", (0, 0.655, 0.23), (0, 0.775, 0.41), 0.122, 0.092, 0.07, wide=0.92)
    b.ball("neck", (0, 0.640, 0.33), (0.085, 0.100, 0.075), 0.06, pitch=-40)
    # Head: broad skull, clear step down to a strong muzzle.
    b.ball("head", (0, 0.832, 0.465), (0.096, 0.080, 0.104), 0.04)
    b.ball("head", (0.070, 0.782, 0.445), (0.048, 0.076, 0.050), 0.04, roll=14)
    b.ball("head", (0.040, 0.866, 0.530), (0.031, 0.017, 0.042), 0.018, pitch=20, roll=-8)
    b.limb("head", (0, 0.812, 0.52), (0, 0.800, 0.690), 0.055, 0.036, 0.030, wide=0.98)
    b.limb("head", (0, 0.790, 0.55), (0, 0.783, 0.680), 0.046, 0.034, 0.02, wide=1.12)
    b.ball("head", (0, 0.808, 0.712), (0.028, 0.025, 0.022), 0.015)
    # Forelegs.
    b.ball("front_shoulder_l", (0.082, 0.600, 0.205), (0.046, 0.125, 0.082), 0.04, pitch=-28)
    b.limb("front_upper_l", (0.092, 0.520, 0.250), (0.098, 0.420, 0.165), 0.060, 0.045, 0.05, wide=0.85)
    b.limb("front_lower_l", (0.098, 0.415, 0.160), (0.091, 0.200, 0.185), 0.038, 0.024, 0.03)
    b.limb("front_foot_l", (0.090, 0.190, 0.186), (0.090, 0.060, 0.200), 0.028, 0.026, 0.02)
    b.ball("front_paw_l", (0.090, 0.032, 0.235), (0.036, 0.033, 0.062), 0.02)
    # Hind legs.
    b.ball("back_upper_l", (0.082, 0.545, -0.335), (0.056, 0.145, 0.108), 0.05, pitch=-14)
    b.limb("back_upper_l", (0.088, 0.500, -0.310), (0.098, 0.405, -0.275), 0.082, 0.056, 0.05, wide=0.72)
    b.limb("back_lower_l", (0.099, 0.395, -0.275), (0.091, 0.245, -0.435), 0.048, 0.025, 0.04, wide=0.85)
    b.limb("back_foot_l", (0.090, 0.238, -0.446), (0.090, 0.060, -0.418), 0.027, 0.024, 0.02)
    b.ball("back_paw_l", (0.090, 0.032, -0.385), (0.034, 0.033, 0.058), 0.02)
    # Tail.
    b.limb("tail", (0, 0.650, -0.46), (0, 0.560, -0.57), 0.036, 0.062, 0.04)
    b.limb("tail_mid", (0, 0.560, -0.57), (0, 0.440, -0.65), 0.062, 0.066, 0.03)
    b.limb("tail_tip", (0, 0.440, -0.65), (0, 0.330, -0.705), 0.064, 0.020, 0.03)
    return b


def flow(p):
    """The way the fur lies: back along the body, down the legs."""
    d = np.zeros_like(p)
    d[:, 2], d[:, 1] = -1.0, -0.35
    legs = 1 - smooth(0.36, 0.52, p[:, 1])
    d[:, 1] -= 2.2 * legs * (np.abs(p[:, 0]) > 0.03)
    neck = smooth(0.22, 0.32, p[:, 2]) * (1 - smooth(0.66, 0.80, p[:, 1]))
    d[:, 1] -= 1.6 * neck
    cheek = smooth(0.40, 0.46, p[:, 2]) * (p[:, 1] < 0.80)
    d[:, 0] += 0.5 * np.sign(p[:, 0]) * cheek
    tail = smooth(-0.46, -0.52, p[:, 2]) * (p[:, 1] > 0.28)
    d[:, 1] -= 0.9 * tail
    paws = p[:, 1] < 0.07
    d[paws] = (0, -0.2, 1.0)
    return unit(d)


def long(p):
    """Length of the strokes, metres."""
    l = np.full(len(p), 0.062)
    l = np.where(p[:, 1] < 0.40, 0.040, l)
    l = np.where(p[:, 1] < 0.09, 0.020, l)
    head = smooth(0.42, 0.50, p[:, 2])
    l = l * (1 - head) + 0.026 * head
    muzzle = smooth(0.56, 0.62, p[:, 2])
    l = l * (1 - muzzle) + 0.013 * muzzle
    return l


def color(p, n):
    x, y, z = np.abs(p[:, 0]), p[:, 1], p[:, 2]
    big = noise(p * (0.6, 1, 1), 0.09, 1) - 0.5
    small = noise(p, 0.025, 2) - 0.5
    # Height on the body, 0 belly .. 1 back.
    low = np.interp(z, [-0.5, -0.3, -0.1, 0.1, 0.3], [0.52, 0.50, 0.50, 0.43, 0.48])
    top = np.interp(z, [-0.5, -0.3, -0.1, 0.1, 0.3, 0.45], [0.70, 0.735, 0.73, 0.755, 0.83, 0.90])
    h = (y - low) / (top - low) + 0.35 * big + 0.15 * small
    c = ramp(h * 0.9 + 0.05, 0xD9CDB6, 0xB9AB95, 0x968B7F, 0x7C7269, 0x5C5450, 0x49423F)
    # Dark saddle, with an uneven edge.
    # Legs: light inside and below, a dark stripe down the front.
    leg = 1 - smooth(0.36, 0.50, y)
    c = mix(c, ramp(0.5 + big + small, 0xA3937C, 0xBFAF97, 0xD2C5AE), leg)
    inner = leg * smooth(0.1, 0.7, -n[:, 0] * np.sign(p[:, 0]))
    c = mix(c, rgb(0xDBD0BC), 0.6 * inner)
    c = mix(c, rgb(0x6E655F), leg * smooth(0.45, 0.95, n[:, 2]) * 0.45)
    # Tail: grey, dark on top and at the tip.
    tail = smooth(-0.46, -0.52, z) * (y > 0.28)
    c = mix(c, ramp(0.5 + 0.45 * n[:, 1] + big, 0xBFB29F, 0x8D857E, 0x5C5450), tail)
    c = mix(c, rgb(0x3A3433), tail * (1 - smooth(0.36, 0.44, y)))
    # Throat and chest: light bib.
    bib = smooth(0.20, 0.30, z) * smooth(0.2, 0.75, n[:, 2] * 0.8 - n[:, 1] * 0.7) * (1 - smooth(0.70, 0.82, y))
    c = mix(c, rgb(0xDDD2BD), 0.85 * bib)
    # Face: dark forehead and nose bridge, light cheeks, muzzle and brow spots.
    head = smooth(0.43, 0.49, z) * smooth(0.70, 0.74, y)
    face = ramp((y - 0.745) / 0.15 + 0.3 * big, 0xE4DAC7, 0xD6C9B2, 0x9A8D80, 0x71665E, 0x5E5550)
    c = mix(c, face, head)
    bridge = smooth(0.55, 0.60, z) * smooth(0.55, 0.9, n[:, 1])
    c = mix(c, rgb(0x5E5550), 0.8 * bridge)
    muzzle = smooth(0.56, 0.61, z) * (1 - smooth(0.35, 0.7, n[:, 1]))
    c = mix(c, rgb(0xE6DCC9), 0.85 * muzzle)
    spot = np.exp(-((x - 0.038) ** 2 + (y - 0.882) ** 2 + (z - 0.545) ** 2) / 0.015**2)
    c = mix(c, rgb(0xD9CCB4), 0.8 * spot)
    # Dark rims around the eyes, drawn out towards the nose.
    rim = np.exp(-(((x - 0.052) / 0.020) ** 2 + ((y - 0.838) / 0.017) ** 2 + ((z - 0.556) / 0.030) ** 2))
    c = mix(c, rgb(0x2C2624), np.clip(1.3 * rim, 0, 1))
    # Lips.
    lips = (1 - smooth(0.753, 0.766, y)) * smooth(0.742, 0.750, y) * smooth(0.52, 0.56, z)
    return mix(c, rgb(0x3A2B29), 0.85 * lips)


EYE = np.array([0.0525, 0.838, 0.549])
GAZE = unit([0.60, 0.04, 0.80])


def kind(p, n):
    """The underside of the muzzle is the roof of the mouth."""
    mouth = (p[:, 2] > 0.555) & (n[:, 1] < -0.72) & (p[:, 1] > 0.70)
    return np.where(mouth, "mouth", "fur")


def fine(p):
    """Where the body needs its triangles."""
    head = smooth(0.40, 0.50, p[:, 2])
    legs = 0.45 * (1 - smooth(0.25, 0.45, p[:, 1]))
    return np.clip(0.15 + 0.75 * head + legs, 0, 1)


def room(p):
    """Share of the texture: the face gets more."""
    return 1 + 0.9 * smooth(0.42, 0.50, p[:, 2]) - 0.15 * (p[:, 1] < 0.4)


def details(mesh, b, rng):
    head = "head"
    # Eyes, ears, nose.
    m = turn(0, np.degrees(np.arctan2(GAZE[0], GAZE[2])), 0)
    e, faces, n = form.ball(EYE, (0.0185, 0.0150, 0.0150), 6, 10, m @ turn(0, 0, -14))
    mesh.pair(e, faces, head, "eye", n)
    e, outer, inner = form.ear((0.060, 0.870, 0.430), 0.112, 0.092, 17, 8, 26, 0.42)
    mesh.pair(e, outer, "ear_l", "tuft")
    mesh.pair(e, inner, "ear_l", "ear")
    p, faces, n = form.ball((0, 0.820, 0.730), (0.025, 0.018, 0.018), 5, 8)
    mesh.add(p, faces, head, "nose", n)
    # Lower jaw: an own piece, closed against the muzzle.
    p, faces = form.horn([(0, 0.752, 0.45), (0, 0.750, 0.53), (0, 0.750, 0.61), (0, 0.755, 0.675), (0, 0.762, 0.697)],
                         [0.036, 0.034, 0.028, 0.021, 0.010], 8, 1.30)
    p[:, 1] = np.minimum(p[:, 1], 0.763)
    n = np.array([np.cross(p[f[1]] - p[f[0]], p[f[2]] - p[f[0]]) for f in faces])
    if np.mean([np.dot(n[i], p[list(f)].mean(0) - (0, 0.757, 0.6)) for i, f in enumerate(faces)]) < 0:
        faces = [f[::-1] for f in faces]
    up = [np.cross(p[f[1]] - p[f[0]], p[f[2]] - p[f[0]]) for f in faces]
    flat = [unit(u)[1] > 0.75 for u in up]
    mesh.add(p, [f for f, t in zip(faces, flat) if not t], "jaw", "jaw")
    mesh.add(p, [f for f, t in zip(faces, flat) if t], "jaw", "mouth")
    # Teeth: long fangs, a row of small ones.
    for joint, down, rows in (("head", -1, ((0.682, 0.027, 0.032, 0.0085), (0.652, 0.026, 0.017, 0.0075),
                                            (0.624, 0.029, 0.017, 0.0085), (0.596, 0.031, 0.017, 0.009))),
                              ("jaw", 1, ((0.668, 0.022, 0.028, 0.0075), (0.638, 0.022, 0.016, 0.0075),
                                          (0.610, 0.025, 0.016, 0.008)))):
        for z, x, l, r in rows:
            y = 0.764
            p, faces = form.horn([(x, y - down * 0.006, z), (x * 1.02, y + down * l * 0.6, z), (x, y + down * l, z - 0.004)],
                                 [r, r * 0.7, 0], 4)
            mesh.pair(p, faces, joint, "tooth")
    # Claws.
    for leg, z in (("front", 0.288), ("back", -0.336)):
        for x in (0.070, 0.083, 0.097, 0.110):
            back = 0.010 * abs(x - 0.09) / 0.02
            p, faces = form.horn([(x, 0.022, z - back - 0.008), (x, 0.004, z - back + 0.017)], [0.0065, 0], 3)
            mesh.pair(p, faces, f"{leg}_paw_l", "claw")

    # Fur: ruff around the neck, cheeks, chest, back, elbows, breeches, tail.
    spine = [(0.86, 0.390), (0.84, 0.340), (0.815, 0.285), (0.79, 0.225), (0.77, 0.160), (0.76, 0.090), (0.75, 0.020),
             (0.74, -0.060), (0.74, -0.140), (0.74, -0.230), (0.74, -0.320), (0.72, -0.400)]
    for i, (y, z) in enumerate(spine):
        l = np.interp(z, [-0.4, -0.05, 0.1, 0.35], [0.085, 0.095, 0.135, 0.120])
        lift = np.interp(z, [-0.4, -0.05, 0.1, 0.35], [6, 7, 11, 13])
        form.locks(mesh, b, [(0.024, y - 0.008, z)], (0.05, -0.12, -1), rng, l, l * 0.42, lift, 0.12)
        form.locks(mesh, b, [(0, y, z - 0.03)], (0, -0.1, -1), rng, l * 1.05, l * 0.42, lift + 3, 0.10)
    ruff = [(0.065, 0.835, 0.350), (0.095, 0.795, 0.360), (0.098, 0.745, 0.365), (0.088, 0.695, 0.375), (0.060, 0.655, 0.390),
            (0.070, 0.815, 0.285), (0.098, 0.770, 0.290), (0.108, 0.715, 0.300), (0.100, 0.660, 0.315), (0.080, 0.610, 0.335),
            (0.085, 0.760, 0.215), (0.108, 0.700, 0.225)]
    form.locks(mesh, b, ruff, lambda c: (0.30 * np.sign(c[0]), -0.80, -0.85), rng, 0.140, 0.060, 15, 0.18)
    cheeks = [(0.095, 0.835, 0.430), (0.108, 0.800, 0.435), (0.108, 0.760, 0.435), (0.090, 0.725, 0.440)]
    form.locks(mesh, b, cheeks, lambda c: (0.50 * np.sign(c[0]), -0.50, -0.9), rng, 0.112, 0.048, 27, 0.12)
    bib = [(0, 0.680, 0.415), (0.035, 0.650, 0.405), (0, 0.615, 0.395), (0.045, 0.585, 0.370), (0.015, 0.555, 0.360),
           (0.050, 0.520, 0.325), (0, 0.500, 0.340), (0.028, 0.470, 0.300)]
    form.locks(mesh, b, bib, lambda c: (0.12 * np.sign(c[0]), -1.0, -0.15), rng, 0.110, 0.048, 14, 0.15)
    flank = [(0.110, 0.640, 0.12), (0.112, 0.690, 0.10), (0.110, 0.580, 0.05), (0.105, 0.650, 0.02), (0.10, 0.700, 0.00),
             (0.10, 0.610, -0.05), (0.095, 0.670, -0.10), (0.095, 0.690, -0.24), (0.10, 0.650, -0.30), (0.11, 0.590, -0.40)]
    form.locks(mesh, b, flank, lambda c: (0, -0.45, -1.0), rng, 0.100, 0.044, 8, 0.18)
    belly = [(0.03, 0.440, 0.18), (0.045, 0.450, 0.11), (0.02, 0.455, 0.05), (0.045, 0.480, 0.00), (0.02, 0.500, -0.07),
             (0.035, 0.530, -0.15)]
    form.locks(mesh, b, belly, lambda c: (0, -0.45, -1.0), rng, 0.090, 0.042, 17, 0.15)
    behind = [(0.095, 0.430, 0.115), (0.095, 0.380, 0.125)]
    form.locks(mesh, b, behind, lambda c: (0, -0.85, -0.7), rng, 0.065, 0.034, 14, 0.10)
    breeches = [(0.075, 0.580, -0.455), (0.090, 0.520, -0.435), (0.095, 0.460, -0.405), (0.090, 0.400, -0.385)]
    form.locks(mesh, b, breeches, lambda c: (0, -0.95, -0.50), rng, 0.090, 0.044, 13, 0.15)
    for i, ((y0, z0), l, a) in enumerate((((0.610, -0.500), 0.11, 10), ((0.565, -0.550), 0.13, 13), ((0.515, -0.590), 0.14, 15),
                                          ((0.460, -0.630), 0.14, 15), ((0.405, -0.665), 0.13, 11), ((0.355, -0.690), 0.115, 6))):
        for k in range(6):
            t = 2 * np.pi * (k + 0.5 * (i % 2)) / 6
            c = (0.05 * np.cos(t), y0 + 0.035 * np.sin(t), z0 + 0.035 * np.sin(t))
            form.locks(mesh, b, [c], (0, -0.85, -0.55), rng, l, l * 0.38, a, 0.12, mirror=False)


def paint(t):
    """Colours of everything but the fur."""
    p, n = t.p, t.n
    t.color[t.of("nose")] = rgb(0x201C20)
    i = t.of("nose")
    t.color[i] = mix(np.tile(rgb(0x1E1A1E), (i.sum(), 1)), rgb(0x57504F), smooth(0.4, 0.95, n[i, 1]) * 0.8)
    i = t.of("mouth")
    t.color[i] = ramp(0.35 + noise(p[i], 0.012, 5) * 0.4 + 0.3 * smooth(0.5, 0.9, n[i, 1]), 0x4A1820, 0x8A2F38, 0xB9545A)
    i = t.of("tooth")
    t.color[i] = ramp(noise(p[i], 0.01, 6), 0xE8DDBF, 0xF7F0DC)
    i = t.of("claw")
    t.color[i] = rgb(0x2A2526)
    i = t.of("ear")
    t.color[i] = ramp(smooth(0.86, 0.97, p[i, 1]) * 0.7 + noise(p[i] * (3, 0.7, 1), 0.02, 7) * 0.3, 0xCDB9A2, 0x9B7F70, 0x5E504C)
    eyes(t, EYE, GAZE, 0x120D0C, 0xF2B52C, 0xC26A12)


def eyes(t, eye, gaze, dark, bright, edge, iris=0.80, pupil=0.36, frown=0.50, open_=0.42):
    i = np.nonzero(t.of("eye"))[0]
    side = np.sign(t.p[i, 0])[:, None] * np.array([1, 0, 0]) + np.array([0, 1, 1])
    d = unit(t.p[i] - eye * side)
    a = np.arccos(np.clip((d * (gaze * side)).sum(1), -1, 1))
    c = np.tile(rgb(dark), (len(i), 1))
    ring = ramp(smooth(pupil, iris, a), bright, bright, edge)
    c = np.where((a < iris)[:, None], ring, c)
    c = np.where((a < pupil)[:, None], rgb(dark), c)
    spark = unit(gaze * side + np.array([0, 0.30, 0]) + side * np.array([0.32, 0, 0]))
    c = np.where(((d * spark).sum(1) > 0.982)[:, None], rgb(0xFFF6E0), c)
    # The upper lid, low at the nose: it looks angry.
    inwards = np.cross([0, 1.0, 0], gaze) * np.array([-1, -1, -1])
    lid = d[:, 1] + frown * (d * (inwards * side)).sum(1)
    c = np.where((lid > open_)[:, None], rgb(dark), c)
    t.color[i] = c


# --- motion ----------------------------------------------------------------------

from motion import planted, tilt_to  # noqa: E402
from rig import Pose, curve  # noqa: E402

IDLE = dict(sway=1.0, look=11, nod=7, jaw=0, tail=(5, 8, 10), tail_waves=2)
GAIT = dict(
    frames=30, duty=0.25, narrow=0.80,
    # When each foot touches the ground, in cycles.
    down=dict(back_r=0.0, back_l=0.12, front_r=0.42, front_l=0.55),
    front=dict(centre=0.01, lift=0.17, heel=(-16, 4, 34, 104), paw=(38, 95)),
    back=dict(centre=0.055, lift=0.12, heel=(-6, 12, 48, 74), paw=(40, 80)),
    gathered=0.90, rise=0.27, drop=-0.055, bounce=0.026, flex=8.5, rock=4.5, shoulder=13,
    neck=26, head=6, nod=4, jaw=9, ears=-22, tail=((40, 7), (14, 9), (8, 11)),
)
DEATH = dict(drop=0.16, sink=1.0, fold=0.15, aside=0.17, neck=(4, -10), head=(4, -12), side=2, jaw=13, tail=(34, 10, -7),
             front_l=(-0.03, 0.12, 0.10, 34, 40), front_r=(-0.075, 0.05, 0.02, 12, 20),
             back_l=(-0.04, 0.10, 0.10, 20, 30), back_r=(-0.075, 0.05, -0.03, 24, 34))


def attack(rig, t):
    """Crouches back, springs, snaps at 0.32 s, tears, lands, steps back."""
    v = lambda *keys: float(curve(t, *keys))
    pose = Pose(rig)
    pose.shift = np.array([0,
                           v((0, 0), (0.12, -0.085), (0.25, 0.0), (0.31, 0.015), (0.42, -0.065), (0.56, -0.03), (0.70, 0)),
                           v((0, 0), (0.12, -0.12), (0.30, 0.29), (0.37, 0.32), (0.50, 0.20), (0.70, 0))])
    pose.turn("hips", v((0, 0), (0.12, 3), (0.24, -8), (0.36, 1), (0.46, 4), (0.70, 0)), v((0.34, 0), (0.42, 4), (0.52, -3), (0.66, 0)))
    pose.turn("spine", v((0, 0), (0.12, 7), (0.25, -6), (0.40, 3), (0.70, 0)))
    pose.turn("chest", v((0, 0), (0.12, 5), (0.25, -5), (0.40, 3), (0.70, 0)))
    pose.turn("neck", v((0, 0), (0.12, -20), (0.25, 22), (0.34, 34), (0.46, 24), (0.70, 0)),
              v((0.33, 0), (0.41, 11), (0.50, -9), (0.62, 0)))
    pose.turn("head", v((0, 0), (0.12, 14), (0.24, -26), (0.33, -4), (0.42, 4), (0.55, 0), (0.70, 0)),
              v((0.33, 0), (0.41, 13), (0.50, -12), (0.62, 0)), v((0.33, 0), (0.41, 20), (0.50, -14), (0.62, 0)))
    pose.turn("jaw", v((0, 0), (0.12, 16), (0.23, 46), (0.28, 46), (0.32, 5), (0.50, 5), (0.58, 12), (0.70, 0)))
    for ear in ("ear_l", "ear_r"):
        pose.turn(ear, v((0, 0), (0.12, -30), (0.45, -30), (0.70, 0)))
    for i, joint in enumerate(("tail", "tail_mid", "tail_tip")):
        lag = 0.03 * i
        pose.turn(joint, v((0, 0), (0.12 + lag, 14), (0.28 + lag, 34 - 8 * i), (0.44 + lag, 6), (0.70, 0)))
    for leg, late in (("front_r", 0.0), ("front_l", 0.025)):
        ahead = v((0.11 + late, 0), (0.27 + late, 0.40), (0.36 + late, 0.30), (0.48 + late, 0.30), (0.62 + late, 0))
        up = v((0.11 + late, 0), (0.21 + late, 0.20), (0.28 + late, 0.14), (0.36 + late, 0)) + v((0.48 + late, 0), (0.55 + late, 0.05), (0.62 + late, 0))
        heel = v((0, 0), (0.12, 12), (0.18 + late, 66), (0.28 + late, -14), (0.40 + late, -6), (0.48 + late, 10), (0.55 + late, 44), (0.63 + late, 0))
        paw = v((0.12 + late, 0), (0.20 + late, 62), (0.33 + late, -8), (0.38 + late, 0), (0.48 + late, 0), (0.54 + late, 34), (0.62 + late, 0))
        pose.foot(leg, rig.stand(leg) + np.array([0, up, ahead]), heel, paw)
        pose.turn("front_shoulder_" + leg[-1], v((0, 0), (0.12, 7), (0.29, -16), (0.45, 4), (0.70, 0)))
    for leg in ("back_l", "back_r"):
        heel = v((0, 0), (0.12, 14), (0.30, 52), (0.38, 50), (0.52, 22), (0.70, 0))
        paw = v((0.12, 0), (0.30, 44), (0.38, 42), (0.52, 10), (0.62, 0))
        pose.foot(leg, rig.stand(leg), heel, paw)
    return pose
