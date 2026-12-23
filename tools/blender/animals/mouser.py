"""The cat of the town: a ginger tabby with a white bib and white paws.
0.32 m to the ears, 0.33 m high when it sits.

It is modelled at the size of the wolf, so that everything that is given in
metres in form.py, fur.py and motion.py (fur, softness, the grid) fits, and
made small at the end (SCALE). Numbers in this file are in the large size.

Its clips are its own, all of them loops:

idle   4.0 s, sits upright, the tail round its feet
walk   0.45 s, 0.36 m of ground: 0.8 m/s
sleep  4.0 s, curled up on its side
"""

import numpy as np

import form
from form import turn, unit
from fur import mix, noise, ramp, rgb, smooth
from motion import pitch_of, step, tilt_to
from rig import FPS, LEGS, Pose, curve, skin, wave
from wolf import eyes

NAME = "mouser"
SCALE = 0.30
TEXTURE = 512
TRIANGLES = 1700
STROKES = 9000
BOUNDS = ((-0.35, -0.05, -1.36), (0.35, 1.15, 0.75))
HEIGHT = (0.28, 0.35)
SPEED = 0.8  # Metres a second in the game.

TAIL = [f"tail_{i}" for i in range(1, 6)]
JOINTS = {
    "hips": (None, (0, 0.625, -0.30)),
    "spine": ("hips", (0, 0.635, -0.12)),
    "chest": ("spine", (0, 0.630, 0.08)),
    "neck": ("chest", (0, 0.690, 0.24)),
    "head": ("neck", (0, 0.800, 0.345)),
    "ear_*": ("head", (0.075, 0.930, 0.37)),
    "eye_*": ("head", (0.060, 0.862, 0.487)),
    "tail_1": ("hips", (0, 0.660, -0.43)),
    "tail_2": ("tail_1", (0, 0.660, -0.60)),
    "tail_3": ("tail_2", (0, 0.660, -0.77)),
    "tail_4": ("tail_3", (0, 0.660, -0.94)),
    "tail_5": ("tail_4", (0, 0.660, -1.11)),
    "front_shoulder_*": ("chest", (0.065, 0.665, 0.14)),
    "front_upper_*": ("front_shoulder_*", (0.080, 0.540, 0.225)),
    "front_lower_*": ("front_upper_*", (0.082, 0.415, 0.130)),
    "front_foot_*": ("front_lower_*", (0.076, 0.165, 0.160)),
    "front_paw_*": ("front_foot_*", (0.076, 0.045, 0.172)),
    "back_upper_*": ("hips", (0.070, 0.580, -0.32)),
    "back_lower_*": ("back_upper_*", (0.088, 0.390, -0.215)),
    "back_foot_*": ("back_lower_*", (0.078, 0.215, -0.400)),
    "back_paw_*": ("back_foot_*", (0.078, 0.045, -0.365)),
}
SOLE = (0, -0.045, 0.065)


def body():
    b = form.Body()
    b.ball("chest", (0, 0.590, 0.11), (0.100, 0.128, 0.170), 0.05)
    b.ball("chest", (0, 0.590, 0.20), (0.084, 0.108, 0.095), 0.06)
    b.limb("spine", (0, 0.605, 0.02), (0, 0.610, -0.18), 0.108, 0.108, 0.08, wide=0.92)
    b.ball("hips", (0, 0.605, -0.29), (0.106, 0.118, 0.165), 0.07)
    b.ball("hips", (0, 0.630, -0.38), (0.066, 0.074, 0.070), 0.05)
    b.limb("neck", (0, 0.660, 0.20), (0, 0.790, 0.34), 0.090, 0.080, 0.07)
    # A round head, a short muzzle with full cheeks.
    b.ball("head", (0, 0.855, 0.390), (0.128, 0.110, 0.118), 0.04)
    b.ball("head", (0.062, 0.815, 0.420), (0.066, 0.060, 0.066), 0.04)
    b.ball("head", (0.026, 0.802, 0.500), (0.036, 0.030, 0.034), 0.02)
    b.ball("head", (0, 0.776, 0.480), (0.034, 0.024, 0.036), 0.02)
    b.limb("head", (0, 0.880, 0.46), (0, 0.832, 0.520), 0.034, 0.018, 0.03)
    b.ball("front_shoulder_l", (0.070, 0.605, 0.175), (0.042, 0.105, 0.075), 0.04, pitch=-28)
    b.limb("front_upper_l", (0.078, 0.530, 0.210), (0.082, 0.420, 0.140), 0.052, 0.042, 0.05, wide=0.85)
    b.limb("front_lower_l", (0.082, 0.415, 0.135), (0.076, 0.170, 0.160), 0.040, 0.029, 0.03)
    b.limb("front_foot_l", (0.076, 0.165, 0.160), (0.076, 0.055, 0.170), 0.031, 0.031, 0.02)
    b.ball("front_paw_l", (0.076, 0.036, 0.200), (0.041, 0.037, 0.056), 0.02)
    b.ball("back_upper_l", (0.076, 0.530, -0.290), (0.056, 0.150, 0.128), 0.05, pitch=-14)
    b.limb("back_upper_l", (0.080, 0.480, -0.265), (0.086, 0.400, -0.230), 0.094, 0.066, 0.05, wide=0.70)
    b.limb("back_lower_l", (0.087, 0.385, -0.230), (0.079, 0.225, -0.385), 0.054, 0.032, 0.04, wide=0.9)
    b.limb("back_foot_l", (0.078, 0.215, -0.394), (0.078, 0.055, -0.368), 0.031, 0.030, 0.02)
    b.ball("back_paw_l", (0.078, 0.036, -0.335), (0.040, 0.037, 0.058), 0.02)
    ends = [JOINTS[j][1][2] for j in TAIL] + [-1.27]
    for i, joint in enumerate(TAIL):
        b.limb(joint, (0, 0.660, ends[i]), (0, 0.660, ends[i + 1]), 0.045 - 0.002 * i, 0.043 - 0.002 * i, 0.03)
    return b


def flow(p):
    d = np.zeros_like(p)
    d[:, 2], d[:, 1] = -1.0, -0.25
    trunk = p[:, 2] > -0.44
    d[:, 1] -= 2.2 * (1 - smooth(0.36, 0.52, p[:, 1])) * trunk
    d[:, 1] -= 1.6 * smooth(0.16, 0.26, p[:, 2]) * (1 - smooth(0.70, 0.80, p[:, 1]))
    d[p[:, 1] < 0.07] = (0, -0.2, 1.0)
    return unit(d)


def long(p):
    l = np.where(p[:, 1] < 0.40, 0.034, 0.052)
    head = smooth(0.30, 0.38, p[:, 2]) * (p[:, 1] > 0.7)
    return l * (1 - head) + 0.022 * head


def color(p, n):
    x, y, z = np.abs(p[:, 0]), p[:, 1], p[:, 2]
    big = noise(p * (0.6, 1, 1), 0.09, 1) - 0.5
    c = ramp(0.55 + 0.35 * n[:, 1] + 0.5 * big, 0xE0AC6C, 0xCF8C48, 0xB9702F, 0xA9602A)
    # Stripes: down the flanks, round legs and tail.
    bent = z + 0.10 * (y - 0.6) + 0.045 * big
    stripe = smooth(0.25, 0.80, np.sin(bent * 2 * np.pi / 0.092))
    leg = (y < 0.44) & (z > -0.44)
    stripe = np.where(leg, smooth(0.35, 0.85, np.sin((y + 0.03 * big) * 2 * np.pi / 0.080)), stripe)
    head = smooth(0.28, 0.34, z) * (y > 0.72)
    brow = smooth(0.2, 0.8, np.cos(x * 2 * np.pi / 0.046)) * smooth(0.885, 0.915, y)
    cheek = smooth(0.4, 0.9, np.sin((y + 0.5 * z) * 2 * np.pi / 0.066)) * smooth(0.075, 0.100, x)
    stripe = stripe * (1 - head) + np.maximum(brow, 0.8 * cheek) * head
    stripe = np.maximum(stripe, smooth(0.030, 0.012, x) * smooth(0.6, 0.85, n[:, 1]) * (1 - head))
    c = mix(c, rgb(0x8A4A20), 0.80 * stripe)
    c = mix(c, rgb(0x8A4A20), smooth(-1.18, -1.23, z))
    # White: bib, belly, muzzle, paws.
    white = smooth(0.10, 0.22, z) * smooth(0.10, 0.55, n[:, 2] * 0.8 - n[:, 1] * 0.6 + 0.25 * big) * (1 - smooth(0.74, 0.80, y))
    white = np.maximum(white, smooth(0.45, 0.85, -n[:, 1]) * (y > 0.40) * (y < 0.62) * (z > -0.40))
    paw = np.where(z > 0, 0.150, 0.110) + 0.05 * big
    white = np.maximum(white, smooth(paw + 0.012, paw - 0.012, y) * (z > -0.44))
    muzzle = np.exp(-((x / 0.060) ** 4 + ((y - 0.795) / 0.040) ** 4)) * smooth(0.44, 0.47, z)
    blaze = np.exp(-((x / 0.017) ** 2)) * smooth(0.40, 0.47, z) * smooth(0.95, 0.90, y) * (y > 0.80)
    white = np.maximum(white, np.maximum(muzzle, 0.9 * blaze))
    c = mix(c, ramp(0.6 + big, 0xE4D8C4, 0xF2EADB), white)
    rim = np.exp(-(((x - 0.058) / 0.034) ** 2 + ((y - 0.862) / 0.028) ** 2 + ((z - 0.480) / 0.04) ** 2) ** 2)
    c = mix(c, rgb(0x5A3018), 0.85 * rim)
    # The mouth: a line under the muzzle and up to the nose.
    line = np.exp(-(((y - 0.784 - 0.35 * np.abs(x - 0.028)) / 0.0045) ** 2)) * (x < 0.050) * smooth(0.49, 0.50, z)
    line = np.maximum(line, np.exp(-((x / 0.004) ** 2)) * (y > 0.785) * (y < 0.825) * smooth(0.50, 0.51, z))
    return mix(c, rgb(0x5A3530), 0.8 * line)


EYE = np.array([0.060, 0.862, 0.487])
GAZE = unit([0.36, 0.02, 0.93])


def kind(p, n):
    return np.full(len(p), "fur")


def fine(p):
    head = smooth(0.26, 0.34, p[:, 2]) * (p[:, 1] > 0.7)
    legs = 0.35 * (1 - smooth(0.25, 0.45, p[:, 1]))
    return np.clip(0.15 + 0.75 * head + legs, 0, 1)


def room(p):
    return 1 + 0.9 * smooth(0.28, 0.36, p[:, 2]) * (p[:, 1] > 0.7) - 0.25 * (p[:, 2] < -0.44)


def details(mesh, b, rng):
    m = turn(0, np.degrees(np.arctan2(GAZE[0], GAZE[2])), 0)
    e, faces, n = form.ball(EYE, (0.029, 0.026, 0.026), 6, 10, m @ turn(0, 0, 10))
    mesh.pair(e, faces, "eye_l", "eye", n)
    e, outer, inner = form.ear((0.074, 0.925, 0.370), 0.130, 0.120, 14, 6, 22, 0.36)
    mesh.pair(e, outer, "ear_l", "tuft")
    mesh.pair(e, inner, "ear_l", "ear")
    p, faces, n = form.ball((0, 0.828, 0.532), (0.017, 0.011, 0.012), 4, 6)
    mesh.add(p, faces, "head", "nose", n)
    # A little loose fur: cheeks, chest, the end of the tail.
    form.locks(mesh, b, [(0.112, 0.835, 0.385), (0.104, 0.795, 0.385)], lambda c: (0.6 * np.sign(c[0]), -0.6, -0.7), rng, 0.075, 0.040, 20, 0.1)
    form.locks(mesh, b, [(0, 0.660, 0.310), (0.030, 0.620, 0.290)], (0, -1, 0.05), rng, 0.075, 0.045, 5, 0.1)
    form.locks(mesh, b, [(0.075, 0.560, -0.420), (0.080, 0.480, -0.370)], (0, -0.95, -0.5), rng, 0.070, 0.040, 12, 0.1)


def paint(t):
    p = t.p
    t.color[t.of("nose")] = rgb(0xC9776E)
    i = t.of("ear")
    t.color[i] = ramp(smooth(0.93, 1.03, p[i, 1]), 0xE9C9B2, 0xD19A84, 0xB06A4A)
    eyes(t, EYE, GAZE, 0x1A120C, 0xC9D25A, 0x6E9A3A, iris=1.15, pupil=0.52, frown=0.0, open_=0.50)
    # The back of the eyeballs is a shut lid: `sleep` turns them round.
    i = np.nonzero(t.of("eye"))[0]
    behind = ((p[i] - EYE * np.stack([np.sign(p[i, 0]), np.ones(len(i)), np.ones(len(i))], -1)) @ np.array([0, 0, 1.0])) < -0.002
    line = np.exp(-(((p[i, 1] - EYE[1] + 0.006) / 0.003) ** 2))
    t.color[i] = np.where(behind[:, None], mix(np.tile(rgb(0x7A4420), (len(i), 1)), rgb(0x2A1810), line), t.color[i])


# --- motion ------------------------------------------------------------------------------

GAIT = dict(
    frames=27, duty=0.56, narrow=0.62, down=dict(back_l=0.0, front_l=0.22, back_r=0.5, front_r=0.72),
    front=dict(centre=0.03, lift=0.085, heel=(-14, 2, 30, 78), paw=(30, 72)),
    back=dict(centre=0.05, lift=0.070, heel=(-10, 8, 40, 56), paw=(34, 60)),
)


def clips(rig, p, w):
    n = GAIT["frames"]
    asleep = [sleep(rig, i / 240) for i in range(241)]
    # Its soft underside is pressed flat: 1.6 cm are in the ground.
    low = min(skin(rig, pose.solve(), p, w)[:, 1].min() for pose in asleep[::60])
    for pose in asleep:
        pose.shift[1] -= low + 0.055
    return {"idle": [sit(rig, i / 240) for i in range(241)], "walk": [walk(rig, i / n) for i in range(n + 1)], "sleep": asleep}


def towards(pose, joint, parent, pitch, yaw, roll=0.0):
    """Turns a joint to these angles in the model's space, given how its parent
    is turned there. Returns how the joint is turned."""
    world = turn(pitch, yaw, roll)
    m = parent.T @ world
    pose.angles[joint] = tuple(np.degrees([np.arcsin(np.clip(-m[1, 2], -1, 1)), np.arctan2(m[0, 2], m[2, 2]), np.arctan2(m[1, 0], m[1, 1])]))
    return world


def sit(rig, t):
    pose = Pose(rig)
    breath = 0.5 - 0.5 * np.cos(4 * np.pi * t)
    look = curve(t, (0, 0.0), (0.10, 0.0), (0.20, 1.0), (0.42, 0.9), (0.54, -0.7), (0.76, -0.6), (0.90, 0.0), (1, 0.0))
    nod = curve(t, (0, 0.0), (0.54, 0.0), (0.62, 1.0), (0.74, 0.8), (0.86, 0.0), (1, 0.0))
    pose.shift = np.array([0, -0.425, 0.080])
    pose.turn("hips", -52)
    pose.turn("spine", -6 - 0.8 * breath)
    pose.turn("chest", 8 - 0.8 * breath)
    tilt_to(pose, "neck", -14 + 5 * nod, 16 * look)
    tilt_to(pose, "head", 4 + 9 * nod, 26 * look, 5 * look)
    flick = lambda at: curve(t, (at, 0.0), (at + 0.012, 1.0), (at + 0.03, -0.2), (at + 0.05, 0.0))
    pose.turn("ear_l", 0, 25 * flick(0.30))
    pose.turn("ear_r", 0, -25 * flick(0.66))
    # The tail lies on the ground, round the left side to the feet; its end beats.
    before = turn(-52)
    beat = 20 * wave(t, 2) * float(smooth(0, 0.1, t) * smooth(1, 0.9, t))
    for joint, down, yaw in zip(TAIL, (-19, -8, 2, 0, 0), (-8, -48, -92, -132, -160 + beat)):
        before = towards(pose, joint, before, down, yaw)
    for leg in LEGS:
        k = 1 if leg.endswith("_l") else -1
        if leg.startswith("front"):
            pose.foot(leg, (0.052 * k, 0.0, 0.205), -2, 0)
            pose.turn("front_shoulder_" + leg[-1], 44)
        else:
            pose.foot(leg, (0.125 * k, 0.0, 0.120), -72, 0)
    return pose


def walk(rig, t):
    pose = Pose(rig)
    speed = SPEED / SCALE
    side = np.sin(2 * np.pi * (t - 0.03))
    pose.shift = np.array([0.008 * side, -0.050 + 0.010 * np.cos(4 * np.pi * (t - 0.05)), 0])
    pose.turn("hips", 1, 5 * np.cos(2 * np.pi * (t - 0.02)), 4 * side)
    pose.turn("spine", 0, -5 * np.cos(2 * np.pi * (t - 0.02)), -2 * side)
    pose.turn("chest", 0, -3 * np.cos(2 * np.pi * (t - 0.02)), -4 * side)
    tilt_to(pose, "neck", 20 + 1.5 * np.cos(4 * np.pi * t), 3 * np.cos(2 * np.pi * t))
    tilt_to(pose, "head", 4, 1 * np.cos(2 * np.pi * t))
    # The tail is carried high, its end bent.
    for i, joint in enumerate(TAIL):
        pose.turn(joint, (24, 26, 20, -14, -24)[i] + 3 * wave(t, 2, -0.1 * i), 6 * wave(t, 1, -0.12 * i))
    for leg in LEGS:
        end = leg[:-2]
        z, y, heel, paw = step(GAIT, end, (t - GAIT["down"][leg]) % 1.0, speed)
        pose.foot(leg, rig.stand(leg) * np.array([GAIT["narrow"], 0, 1]) + np.array([0, y, z]), heel, paw)
        if end == "front":
            pose.turn("front_shoulder_" + leg[-1], -14 * (z - GAIT["front"]["centre"]) / 0.33)
    return pose


def sleep(rig, t):
    """On its right side, the back bent to a ring, the chin on the paws, the
    tail round to the nose, the eyes shut."""
    pose = Pose(rig)
    breath = 0.5 - 0.5 * np.cos(4 * np.pi * t)
    pose.shift = np.array([-0.10, -0.50, 0.10])
    hips = turn(0, 30, 84)
    pose.turn("hips", 0, 30, 84)
    pose.turn("spine", 38 - 1.5 * breath)
    pose.turn("chest", 40 - 1.0 * breath)
    chest = hips @ turn(38 - 1.5 * breath) @ turn(40 - 1.0 * breath)
    neck = towards(pose, "neck", chest, 4, 146, 58)
    towards(pose, "head", neck, 10, 178, 24)
    flick = curve(t, (0.55, 0.0), (0.562, 1.0), (0.58, -0.2), (0.60, 0.0))
    pose.turn("ear_l", -8 - 18 * flick, 10 * flick)
    pose.turn("eye_l", 0, 180).turn("eye_r", 0, 180)
    before = hips
    for joint, down, yaw in zip(TAIL, (-14, -8, 0, 0, 0), (-10, -58, -100, -140, -178)):
        before = towards(pose, joint, before, down, yaw, 60)
    for leg in LEGS:
        k = 1 if leg.endswith("_l") else -1
        rest = rig.stand(leg)
        own = ((0.050 * k, 0.330, 0.130), 60, 80) if leg.startswith("front") else ((0.055 * k, 0.330, -0.020), -45, -10)
        pose.foot(leg, rest, 0, 0, 1.0, own)
    return pose
