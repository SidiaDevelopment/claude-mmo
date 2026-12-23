"""The four clips. Their names, lengths and the moment of the blow are what
the game relies on (client/src/view/animation.rs and actors.rs):

idle   loops, 3.2 s
walk   loops; at normal speed the ground passes at 4.2 m/s (`stride` in
       actors.rs), which is a run for animals of this size: a gallop, four
       separate footfalls per cycle
attack once, 0.70 s, played 1.3 times as fast. The server reports a blow when
       it lands, so the teeth meet as early as a wind-up allows
death  once, 1.2 s, keeps its last picture
"""

import numpy as np

from form import turn
from fur import smooth
from rig import FPS, LEGS, Pose, curve, skin, wave

GROUND_SPEED = 4.2
IDLE, ATTACK, DEATH = 192, 42, 72


def pitch_of(pose, joint):
    """How far a joint is tilted in all."""
    total = 0.0
    while joint:
        total += pose.angles.get(joint, (0, 0, 0))[0]
        joint = pose.rig.parent[joint]
    return total


def tilt_to(pose, joint, pitch, yaw=0.0, roll=0.0):
    """Tilts a joint so that it looks up or down by `pitch` whatever the body
    does."""
    pose.angles.pop(joint, None)
    pose.turn(joint, pitch - pitch_of(pose, joint), yaw, roll)


def planted(pose, **moved):
    for leg in LEGS:
        if leg not in pose.feet:
            pose.foot(leg, pose.rig.stand(leg))


def clips(rig, animal, p, w):
    out = animal.clips(rig, p, w) if hasattr(animal, "clips") else {
        "idle": [idle(rig, animal, i / IDLE) for i in range(IDLE + 1)],
        "walk": [walk(rig, animal, i / animal.GAIT["frames"]) for i in range(animal.GAIT["frames"] + 1)],
        "attack": [animal.attack(rig, i / FPS) for i in range(ATTACK + 1)],
        "death": [death(rig, animal, i / FPS, p, w) for i in range(DEATH + 1)],
    }
    solved = {}
    for name, poses in out.items():
        solved[name] = []
        worst = {}
        for i, pose in enumerate(poses):
            solved[name].append(pose.solve())
            for leg, d in pose.short.items():
                if d > worst.get(leg, (0.004, 0))[0]:
                    worst[leg] = (round(d, 3), i)
        low = np.array([skin(rig, s, p, w)[:, 1].min() for s in solved[name]]) * getattr(animal, "SCALE", 1.0)
        # What crates/engine/tests/gltf.rs demands, with a little room.
        print(f"  {name}: lowest point {low.min():.3f} (frame {low.argmin()}) to {low.max():.3f} (frame {low.argmax()})")
        if low.min() < -0.017 or low.max() > (0.11 if name in ("walk", "attack") else 0.027):
            print(f"  {name}: TOO LOW OR TOO HIGH")
        if worst:
            print(f"  {name}: legs too short by (metres, frame)", worst)
    return solved


# --- idle ------------------------------------------------------------------------

def stand(rig, animal):
    pose = Pose(rig)
    planted(pose)
    return pose


def idle(rig, animal, t):
    a = animal.IDLE
    pose = Pose(rig)
    breath = wave(t, 2, -0.25) * 0.5 + 0.5  # 0 at the start and the end.
    look = curve(t, (0, 0.0), (0.14, 0.0), (0.27, 1.0), (0.46, 0.9), (0.60, -0.55), (0.78, -0.5), (0.93, 0.0), (1, 0.0))
    nod = curve(t, (0, 0.0), (0.16, 0.0), (0.24, 0.7), (0.34, 0.15), (0.52, 0.3), (0.60, 1.0), (0.80, 0.5), (0.95, 0), (1, 0))
    sway = wave(t, 1)
    pose.shift = np.array([0.010 * sway * a["sway"], -0.007 * breath, 0.004 * wave(t, 1, 0.25) - 0.004])
    pose.turn("hips", 0.5 * breath, 0, 0.9 * sway * a["sway"])
    pose.turn("spine", -0.8 * breath, 0, -0.4 * sway)
    pose.turn("chest", -0.9 * breath, 1.5 * look, -0.5 * sway)
    pose.turn("neck", 1.0 * breath + a["nod"] * nod, a["look"] * look, 0)
    pose.turn("head", 0.8 * breath + 0.3 * a["nod"] * nod, 1.1 * a["look"] * look, 3.0 * look)
    pose.turn("jaw", a["jaw"] * smooth(0, 1, wave(t, 2, -0.25)))
    flick = lambda at: curve(t, (at, 0.0), (at + 0.012, 1.0), (at + 0.03, -0.25), (at + 0.045, 0.7), (at + 0.075, 0.0))
    pose.turn("ear_l", -10 * nod - 26 * flick(0.36), 8 * look + 22 * flick(0.36))
    pose.turn("ear_r", -10 * nod - 26 * flick(0.68), 8 * look - 22 * flick(0.68))
    for i, joint in enumerate(("tail", "tail_mid", "tail_tip")):
        amount = a["tail"][i]
        pose.turn(joint, 1.5 * breath, amount * wave(t, a["tail_waves"], -0.09 * i) + amount * np.sin(0.18 * np.pi * i) , 0)
    planted(pose)
    return pose


# --- walk ------------------------------------------------------------------------

def step(gait, end, q, speed=GROUND_SPEED):
    """One foot, q = 0..1 since it touched the ground: (z, height, heel, paw)
    relative to where it stands."""
    g = gait[end]
    duty = gait["duty"]
    sweep = speed * gait["frames"] / FPS * duty
    if q < duty:
        s = q / duty
        heel = curve(s, (0, g["heel"][0]), (0.5, g["heel"][1]), (1, g["heel"][2]))
        paw = curve(s, (0, -4.0), (0.25, 0.0), (0.55, 0.0), (1, g["paw"][0]))
        return g["centre"] + sweep * (0.5 - s), 0.0, float(heel), float(paw)
    u = (q - duty) / (1 - duty)
    full = sweep * (1 - duty) / duty
    v0, v1 = -full * 0.42, -full * 0.30
    a, b = g["centre"] - sweep / 2, g["centre"] + sweep / 2
    z = (2 * u**3 - 3 * u**2 + 1) * a + (u**3 - 2 * u**2 + u) * v0 + (3 * u**2 - 2 * u**3) * b + (u**3 - u**2) * v1
    y = g["lift"] * np.sin(np.pi * u**0.85) ** 1.15
    heel = curve(u, (0, g["heel"][2]), (0.36, g["heel"][3]), (0.86, g["heel"][0] - 4), (1, g["heel"][0]))
    paw = curve(u, (0, g["paw"][0]), (0.25, g["paw"][1]), (0.80, 4.0), (1, -4.0))
    return z, y, float(heel), float(paw)


def walk(rig, animal, t):
    g = animal.GAIT
    pose = Pose(rig)
    flex = np.cos(2 * np.pi * (t - g["gathered"]))  # 1 gathered, -1 stretched.
    rock = -np.cos(2 * np.pi * (t - g["rise"]))  # -1 front highest.
    late = -np.cos(2 * np.pi * (t - g["rise"] - 0.10))
    pose.shift = np.array([0, g["drop"] + g["bounce"] * np.cos(2 * np.pi * (t - g["gathered"] + 0.02)), 0.012 * flex])
    f = g["flex"]
    pose.turn("hips", g["rock"] * rock - f * flex, 2.0 * wave(t, 1, 0.1), 2.0 * wave(t, 1, 0.35))
    pose.turn("spine", f * flex, -1.5 * wave(t, 1, 0.1), -1.0 * wave(t, 1, 0.35))
    pose.turn("chest", f * flex, -1.0 * wave(t, 1, 0.1), -1.5 * wave(t, 1, 0.35))
    tilt_to(pose, "neck", g["neck"] + g["nod"] * late + 0.35 * g["rock"] * rock)
    tilt_to(pose, "head", g["head"] - 0.35 * g["nod"] * late)
    pose.turn("jaw", g["jaw"] * (1 + 0.35 * wave(t, 1, 0.3)))
    for ear in ("ear_l", "ear_r"):
        pose.turn(ear, g["ears"] + 6 * late)
    for i, joint in enumerate(("tail", "tail_mid", "tail_tip")):
        up, swing = g["tail"][i]
        pose.turn(joint, up + swing * wave(t, 1, 0.55 - 0.13 * i), 0.5 * swing * wave(t, 1, 0.2 - 0.13 * i))
    for leg in LEGS:
        end = leg[:-2]
        z, y, heel, paw = step(g, end, (t - g["down"][leg]) % 1.0)
        toes = rig.stand(leg) * np.array([g["narrow"], 0, 1]) + np.array([0, y, z])
        pose.foot(leg, toes, heel, paw)
        if end == "front":
            sweep = GROUND_SPEED * g["frames"] / FPS * g["duty"]
            pose.turn("front_shoulder_" + leg[-1], -g["shoulder"] * (z - g[end]["centre"]) / (sweep / 2))
    return pose


# --- death -----------------------------------------------------------------------

def death(rig, animal, t, p, w):
    """Struck, the forelegs give way, it rolls onto its right side, the head
    falls last."""
    d = animal.DEATH
    pose = Pose(rig)
    roll = float(curve(t, (0, 0.0), (0.10, -5.0), (0.26, 8.0), (0.40, 34.0), (0.545, 87.0), (0.62, 80.0), (0.70, 87.0), (1.2, 87.0)))
    fall = float(smooth(0.24, 0.52, t))
    drop = float(curve(t, (0, 0.0), (0.09, 0.012), (0.30, -d["drop"]), (0.5, -d["drop"] * 1.5)))
    pose.shift = np.array([-d["aside"] * fall, drop, float(curve(t, (0, 0), (0.10, -0.04), (0.34, 0.03), (0.6, 0.02)))])
    pose.turn("hips", float(curve(t, (0, 0), (0.10, -4), (0.30, 9), (0.55, 0))), 5 * fall, roll)
    pose.turn("spine", 2 * fall, d["side"] * fall, float(curve(t, (0, 0), (0.12, 3), (0.34, 5), (0.56, -3), (0.7, 0))))
    pose.turn("chest", 3 * fall, 0, float(curve(t, (0, 0), (0.12, 3), (0.34, 7), (0.56, -4), (0.7, 0))))
    # Head: thrown up by the blow, sinks, lags behind the body and falls.
    n, h = d["neck"], d["head"]
    pose.turn("neck", float(curve(t, (0, 0), (0.09, -16), (0.34, 24 * d["sink"]), (0.60, 6), (0.80, n[0]))),
              float(curve(t, (0, 0), (0.10, 8), (0.42, 14), (0.56, 16), (0.70, n[1]), (0.77, n[1] * 0.55), (0.86, n[1]))),
              float(curve(t, (0, 0), (0.10, -6), (0.45, -22), (0.72, 0))))
    pose.turn("head", float(curve(t, (0, 0), (0.09, -14), (0.34, 16 * d["sink"]), (0.60, 10), (0.80, h[0]))),
              float(curve(t, (0, 0), (0.10, 10), (0.55, 10), (0.72, h[1]), (0.79, h[1] * 0.4), (0.88, h[1]))),
              float(curve(t, (0, 0), (0.12, -8), (0.45, -14), (0.72, 0))))
    pose.turn("jaw", float(curve(t, (0, 0), (0.08, 26), (0.30, 8), (0.60, 10), (0.70, 20), (0.95, d["jaw"]))))
    for ear in ("ear_l", "ear_r"):
        pose.turn(ear, float(curve(t, (0, 0), (0.10, -26), (0.6, -12), (0.72, -24), (0.9, -14))))
    for i, joint in enumerate(("tail", "tail_mid", "tail_tip")):
        lag = 0.05 * i
        pose.turn(joint, float(curve(t, (0, 0), (0.12 + lag, d["tail"][0]), (0.42 + lag, -6), (0.9, d["tail"][1]))),
                  float(curve(t, (0, 0), (0.40 + lag, 10), (0.56 + lag, 12), (0.72 + lag, d["tail"][2]), (0.80 + lag, d["tail"][2] * 0.5), (0.92 + lag, d["tail"][2]))))
    # Legs: under the body until it tips, then limp.
    stretch = float(curve(t, (0, 0), (0.50, 0.2), (0.62, 1.0), (0.74, 0.82), (0.95, 1.0)))
    for leg in LEGS:
        end, side = leg.split("_")
        o = d[leg]
        rest = rig.stand(leg)
        own = (np.array([o[0], rest[1] + o[1] + (1 - stretch) * d["fold"], rest[2] + o[2] * stretch]), o[3] * stretch, o[4] * stretch)
        loose = float(smooth(0.27, 0.50, t) if side == "l" else smooth(0.34, 0.54, t))
        buckle = float(curve(t, (0, 0), (0.12, 0.0), (0.34, 1.0), (0.55, 0.3), (0.7, 0)))
        pose.foot(leg, rest, 34 * buckle if end == "back" else 22 * buckle, 0, loose, own)
    # Lies on the ground, not in it: from where its lowest point is.
    lying = float(smooth(18, 60, roll))
    if lying > 0:
        for _ in range(3):
            low = skin(rig, pose.solve(), p, w)[:, 1].min()
            pose.shift[1] -= (low + 0.014) * (lying if low > -0.014 else 1.0)
    return pose
