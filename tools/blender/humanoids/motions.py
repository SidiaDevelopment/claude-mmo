"""The four clips the game plays: idle, walk (really a run), attack, death.

Numbers the game relies on (client/src/view/actors.rs):
* `walk` is made for 4.8 m/s over the ground (`stride`); the game plays it
  faster or slower to fit the real speed.
* `attack` starts when the server reports the blow and plays 1.3 times as
  fast; the blade arrives at STRIKE.
* `idle` and `walk` loop; `attack` ends in the stance `idle` begins with;
  `death` holds its last pose.
"""

import math

import numpy as np

from rig import Pose, curve, rot, turning, unit

PACE = 4.8
RUN = 0.70
STANCE = 0.165  # Seconds a foot stays on the ground.
STRIKE = 0.35
ATTACK = 0.70
DEATH = 1.30
WALK, STROLL = 1.05, 1.25  # The merchant's.
DEBUG = False  # Prints which joints touch the ground first.

STYLES = {
    # stoop: how far the back is bent; wide: feet apart; low: bent knees.
    "player": dict(stoop=0.0, wide=1.0, low=0.0, idle=2.8, swing=1.0, belly=0.0),
    "bandit": dict(stoop=11.0, wide=1.18, low=0.030, idle=2.8, swing=1.1, belly=0.0),
    "merchant": dict(stoop=0.0, wide=1.0, low=0.0, idle=5.0, swing=0.75, belly=0.06),
}


def wave(t, period, at=0.0):
    """1 at time `at`, -1 half a period later."""
    return math.cos(2 * math.pi * (t - at) / period)


def spine(p, pitch=0.0, yaw=0.0, roll=0.0):
    """Bends the back evenly instead of folding it at one joint."""
    for joint, share in (("spine_1", 0.30), ("spine_2", 0.35), ("chest", 0.35)):
        p.turn(joint, pitch * share, yaw * share, roll * share)


def look(p, pitch=0.0, yaw=0.0, roll=0.0):
    p.turn("neck", pitch * 0.4, yaw * 0.4, roll * 0.4)
    p.turn("head", pitch * 0.6, yaw * 0.6, roll * 0.6)


def ankle_over(p, ball, pitch, yaw=0.0, side="l"):
    """Where the ankle is when the ball of the foot is at `ball`."""
    s = p.s
    return np.asarray(ball, float) + rot(0, yaw, 0) @ rot(pitch) @ (s.at["foot_" + side] - s.at["toe_" + side])


def soft_plus(x, k=6.0):
    return k * math.log1p(math.exp(min(x / k, 50)))


def cloth(p, cape=(4, 2, 2), sway=0.0, stride=0.92, front=0.0, back=0.0):
    """Lets the skirt give way to the thighs, and hangs the cape."""
    for side in ("l", "r"):
        r, at = p.world("thigh_" + side)
        knee = p.world("shin_" + side)[1]
        d = p.world("hips")[0].T @ (knee - at)
        flex = math.degrees(math.atan2(d[2], -d[1]))
        out = math.degrees(math.atan2(d[0], -d[1])) * 0.6
        p.turn("skirt_f_" + side, -soft_plus(flex + 2) * stride - front, 0, out * 0.8)
        p.turn("skirt_b_" + side, soft_plus(-flex - 2) * stride + back, 0, out * 0.8)
        if "skirt_low_f_l" in p.s.joints:
            # Falls from the knee as the shin does, folds under when kneeling.
            shin = r.T @ (p.world("foot_" + side)[1] - knee)
            bend = max(0.0, math.degrees(math.atan2(-shin[2], -shin[1])))
            bend = soft_plus(bend - 32, 5.0) * 1.35
            p.turn("skirt_low_f_" + side, bend * 0.97).turn("skirt_low_b_" + side, bend * 0.90)
    if "cape_1" in p.s.joints:
        p.turn("cape_1", cape[0], 0, sway).turn("cape_2", cape[1], 0, sway * 0.7).turn("cape_3", cape[2], 0, sway * 0.7)


# --- standing ready ----------------------------------------------------------------

GUARD = dict(fist=(-0.275, 0.935, 0.235), blade=(0.30, 0.66, 0.70), edge=(0.05, -0.7, 0.66), elbow=(-0.55, -0.5, -0.65))
LEFT_ANKLE, RIGHT_ANKLE = np.array([0.135, 0.092, 0.120]), np.array([-0.155, 0.092, -0.115])


def guard(s, style, breath=0.0, sway=0.0):
    p = Pose(s)
    st, w = style["stoop"], style["wide"]
    p.shift = np.array([0.010 * sway, -0.042 - style["low"] + 0.004 * breath, 0.006 * sway])
    p.turn("hips", 2 + st * 0.25, -14, 1.2 * sway)
    spine(p, 3 + st - 1.6 * breath, 5, -1.8 * sway)
    look(p, -3 - st * 0.95 + 0.8 * breath, 9 + 1.5 * sway)
    p.turn("clavicle_l", 0, 0, 2.0 * breath + 1).turn("clavicle_r", 0, 0, -2.0 * breath - 1)
    p.leg("l", LEFT_ANKLE * (w, 1, 1), knee=(0.18, 0, 1), yaw=6)
    p.leg("r", RIGHT_ANKLE * (w, 1, 1), knee=(-0.42, 0, 1), yaw=-28)
    fist = np.array(GUARD["fist"]) + (-0.02 * (w - 1) * 5, 0.006 * breath - style["low"], 0.004 * sway + st * 0.002)
    p.hold("r", fist, np.array(GUARD["blade"]) + (0, 0.02 * breath, 0), GUARD["edge"], GUARD["elbow"])
    p.turn("upper_arm_l", 9 + 1.2 * breath - st * 0.5, 0, 9 + 0.8 * breath + 5 * style["belly"] * 20)
    p.turn("forearm_l", -30 - 2 * breath, -14, 0)
    p.turn("wrist_l", -4, 0, 0)
    cloth(p, cape=(3 + 1.0 * breath, 2 + 0.6 * sway, 2), sway=0.8 * sway)
    return p


def idle(s, style):
    period = style["idle"]

    def at(t):
        return guard(s, style, breath=-wave(t, period), sway=math.sin(2 * math.pi * t / period))
    return at


# --- the merchant's day ----------------------------------------------------------------

def shopkeeper(s, style):
    """Weight on one leg, one hand on the hip; looks about, weighs a deal."""
    period = style["idle"]

    def at(t):
        breath = -wave(t, period / 2)
        shift = curve(t, [(0.0, -1.0), (0.9, -1.0), (1.9, 1.0), (3.6, 1.0), (4.6, -1.0)], period)
        talk = curve(t, [(0.0, 0.0), (0.7, 0.0), (1.5, 1.0), (2.1, 0.65), (2.7, 1.0), (3.7, 0.0)], period)
        glance = curve(t, [(0.0, 0.0), (0.5, 0.0), (1.4, 14.0), (2.6, 10.0), (3.4, -12.0), (4.3, -8.0)], period)
        nod = curve(t, [(0.0, 0.0), (1.6, 0.0), (1.85, 5.0), (2.1, 0.0), (2.35, 4.0), (2.7, 0.0)], period)
        p = Pose(s)
        p.shift = np.array([0.026 * shift, -0.026 + 0.003 * breath, 0.0])
        p.turn("hips", 0, -2 * shift, 3.0 * shift)
        spine(p, -1 - 1.4 * breath, 3 * shift + 0.25 * glance, -5.0 * shift)
        look(p, nod - 1, glance, -2.0 * shift + 0.12 * glance)
        p.turn("clavicle_l", 0, 0, 1.6 * breath + 2).turn("clavicle_r", 0, 0, -1.6 * breath)
        p.leg("l", (0.135, 0.092, 0.035), knee=(0.2, 0, 1), yaw=16)
        p.leg("r", (-0.130, 0.092, -0.020), knee=(-0.25, 0, 1), yaw=-14)
        p.hold("l", (0.232, 1.035, 0.045), (-0.15, 0.10, 0.95), (-0.88, -0.38, -0.05), (1.0, 0.0, -0.22), space="hips")
        rest = np.array([-0.285, 0.905, 0.130])
        up = np.array([-0.265, 1.085, 0.300])
        p.hold("r", rest + (up - rest) * talk + (0.0, 0.004 * breath, 0),
               np.array([0.25, 0.30, 0.9]) * (1 - talk) + np.array([-0.55, 0.75, 0.15]) * talk,
               np.array([0.1, -0.95, 0.35]) * (1 - talk) + np.array([0.35, 0.25, 0.9]) * talk, (-0.55, -0.6, -0.6))
        cloth(p, cape=(2, 1, 1), front=1.0 + shift * 0.5, back=0.5)
        return p
    return at


# --- running -----------------------------------------------------------------------------

def foot_path(t):
    """Of the ball of the foot, `t` seconds after touching down: (height,
    forward), pitch. On the ground it goes back at exactly the pace."""
    reach = 0.395
    t = t % RUN
    if t <= STANCE:
        pitch = curve(t, [(0.0, -2.0, 0.0), (0.075, 0.0, 0.0), (STANCE, 40.0, 700.0)])
        return np.array([0.030, reach - PACE * t]), float(pitch), True
    off = reach - PACE * STANCE
    place = curve(t, [(STANCE, (0.030, off), (0.6, -PACE)), (0.225, (0.150, off - 0.130)), (0.330, (0.375, -0.400)),
                      (0.440, (0.355, -0.010)), (0.540, (0.215, 0.360)), (0.625, (0.105, 0.500)),
                      (RUN, (0.030, reach), (-0.5, -PACE))])
    pitch = curve(t, [(STANCE, 40.0, 700.0), (0.225, 70.0), (0.330, 82.0), (0.440, 50.0), (0.540, 12.0), (0.625, -4.0), (RUN, -2.0, 0.0)])
    return place, float(pitch), False


def run(s, style):
    swing, st = style["swing"], style["stoop"]

    def at(t):
        p = Pose(s)
        stride = wave(t, RUN)                       # 1 when the left foot lands.
        middle = STANCE / 2
        left = wave(t, RUN, middle)                 # 1 with the weight on the left foot.
        bounce = -wave(t, RUN / 2, middle)          # -1 in the middle of each step.
        p.shift = np.array([0.012 * left, -0.082 + 0.030 * bounce - style["low"] * 0.4, 0.015])
        lean = 9 + st * 0.3
        p.turn("hips", lean, -9 * stride * swing, 3.5 * left)
        spine(p, 7 + st * 0.8 - 1.5 * bounce, 21 * stride * swing, -5.0 * left)
        look(p, -13 - st * 0.95 + 2.0 * bounce, -11 * stride * swing, 1.0 * left)
        for side, k, phase in (("l", 1, 0.0), ("r", -1, RUN / 2)):
            (y, z), pitch, down = foot_path(t + phase)
            ball = np.array([k * 0.088 * (0.6 + 0.4 * style["wide"]), y, z])
            toe = -pitch if down else -min(pitch, 40) * max(0.0, 1 - ((t + phase) % RUN - STANCE) / 0.10)
            p.leg(side, ankle_over(p, ball, pitch, 4 * k, side), knee=(0.10 * k, 0.15, 1), pitch=pitch, yaw=4 * k, toe=max(toe, -45))
            p.turn("clavicle_" + side, 0, -k * k * 5 * stride * k * swing, k * (2 + 2 * bounce))
        # The arms swing against the legs, a little late; bent more in front.
        for side, k in (("l", 1), ("r", -1)):
            s_ = wave(t, RUN, 0.02) * k
            wide = 34 if side == "l" else 25
            p.turn("upper_arm_" + side, 6 + wide * s_ * swing - st * 0.6, 0, k * (9 + 4 * style["belly"] * 20 + 2 * bounce))
            flex = (84 if side == "l" else 66) - (20 if side == "l" else 12) * s_
            p.turn("forearm_" + side, -flex, k * (-22 + 8 * s_), 0)
        # The wrist keeps the blade up while the arm swings below it.
        r = p.world("forearm_r")[0]
        point = r @ np.array([0, 0, 1.0])
        now = math.degrees(math.atan2(point[1], point[2]))
        p.turn("wrist_r", (now - (34 + 10 * wave(t, RUN, 0.05))) * 0.8, 0, 0)
        # The cape streams behind and flutters down its length.
        flap = lambda late: wave(t, RUN / 2, middle + late)
        cloth(p, cape=(17 + 4 * flap(0.06), 9 + 7 * flap(0.12), 5 + 11 * flap(0.18)), sway=3 * wave(t, RUN, 0.12),
              stride=1.05, front=2, back=8)
        return p
    return at


def stroll(s, style):
    """An easy walk in a long skirt. The merchant does not walk in the game
    today, so this one is made to look right at its own pace, STROLL m/s."""
    ground = WALK * 0.62
    reach = STROLL * ground / 2 + 0.02

    def foot(t):
        t = t % WALK
        if t <= ground:
            return np.array([0.030, reach - STROLL * t]), float(curve(t, [(0.0, -9.0), (0.09, 0.0), (ground * 0.7, 0.0), (ground, 24.0)])), True
        off = reach - STROLL * ground
        k = (t - ground) / (WALK - ground)
        place = curve(t, [(ground, (0.030, off), (0.2, -STROLL)), (ground + (WALK - ground) * 0.45, (0.072, 0.0)), (WALK, (0.030, reach), (0.0, -STROLL))])
        return place, float(curve(k, [(0.0, 24.0), (0.3, 26.0), (0.75, -4.0), (1.0, -9.0)])), False

    def at(t):
        p = Pose(s)
        stride, left = wave(t, WALK), wave(t, WALK, ground / 2)
        bounce = -wave(t, WALK / 2, 0.02)
        p.shift = np.array([0.020 * left, -0.036 + 0.010 * bounce, 0.0])
        p.turn("hips", 2, -5 * stride, 2.5 * left)
        spine(p, 1, 9 * stride, -3.5 * left)
        look(p, -2 + bounce, -4 * stride, 1.0 * left)
        for side, k, phase in (("l", 1, 0.0), ("r", -1, WALK / 2)):
            (y, z), pitch, down = foot(t + phase)
            toe = -pitch if down and pitch > 0 else -max(0.0, pitch) * max(0.0, 1 - ((t + phase) % WALK - ground) / 0.12)
            p.leg(side, ankle_over(p, np.array([k * 0.092, y, z]), pitch, 7 * k, side), knee=(0.12 * k, 0, 1), pitch=pitch, yaw=7 * k, toe=toe)
            s_ = wave(t, WALK, 0.03) * k
            p.turn("upper_arm_" + side, 3 + 15 * s_, 0, k * 13)
            p.turn("forearm_" + side, -26 + 9 * s_, -10 * k, 0)
        cloth(p, stride=0.8, front=3, back=4)
        return p
    return at


# --- the blow ------------------------------------------------------------------------------

def held(blade, edge):
    y = unit(blade)
    z = unit(np.asarray(edge, float) - y * np.dot(edge, y))
    return np.stack([np.cross(y, z), y, z], 1)


def attack(s, style):
    st, w = style["stoop"], style["wide"]
    begin = np.array(GUARD["fist"]) + (-0.02 * (w - 1) * 5, -0.006 - style["low"], st * 0.002)
    low = -0.046 - style["low"]
    fist = [(0.0, begin), (0.10, (-0.385, 1.160, 0.090)), (0.20, (-0.330, 1.600, -0.050)), (0.275, (-0.270, 1.690, 0.200)),
            (STRIKE, (-0.090, 1.270, 0.660)), (0.415, (0.180, 0.930, 0.560)), (0.50, (0.300, 0.780, 0.350)),
            (0.60, (0.020, 0.830, 0.360)), (ATTACK, begin)]
    blade = [(0.0, held(np.array(GUARD["blade"]) - (0, 0.02, 0), GUARD["edge"])), (0.10, held((0.05, 0.95, -0.10), (0.1, 0.1, 1.0))),
             (0.20, held((0.35, 0.45, -0.80), (0.1, 0.9, 0.5))), (0.275, held((-0.05, 0.85, -0.45), (0.2, 0.4, 0.9))),
             (STRIKE, held((0.22, 0.10, 0.97), (0.45, -1.0, 0.0))), (0.415, held((0.80, -0.45, 0.35), (0.1, -0.7, -0.7))),
             (0.50, held((0.82, -0.40, -0.40), (-0.4, -0.7, -0.6))), (0.60, held((0.75, 0.25, 0.62), (0.1, -0.9, 0.4))),
             (ATTACK, held(np.array(GUARD["blade"]) - (0, 0.02, 0), GUARD["edge"]))]
    first = guard(s, style, breath=-1.0, sway=0.0)

    def at(t):
        p = Pose(s)
        c = lambda *keys: curve(t, keys)
        p.shift = c((0.0, (0, low, 0)), (0.18, (-0.030, low - 0.015, -0.060)), (STRIKE, (0.020, low - 0.070, 0.150)),
                    (0.48, (0.030, low - 0.080, 0.170)), (ATTACK, (0, low, 0)))
        turn = c((0.0, (2 + st * 0.25, -14, 0)), (0.18, (-3 + st * 0.2, -36, 3)), (STRIKE, (8 + st * 0.2, 8, -2)),
                 (0.48, (10 + st * 0.2, 22, -3)), (ATTACK, (2 + st * 0.25, -14, 0)))
        p.turn("hips", *turn)
        # The shoulders follow the hips a moment later, and further.
        bend = c((0.0, (3 + st + 1.6, 5, 0)), (0.20, (-9 + st, -26, 9)), (STRIKE + 0.01, (15 + st, 16, -6)),
                 (0.47, (19 + st, 32, -8)), (ATTACK, (3 + st + 1.6, 5, 0)))
        spine(p, *bend)
        yaw = turn[1] + bend[1]
        look(p, -(turn[0] + bend[0]) * 0.75 - st * 0.2 + 1, -yaw * 0.92 + 1, -bend[2] * 0.6)
        p.turn("clavicle_r", 0, *c((0.0, (0, 1)), (0.20, (8, -22)), (0.275, (-4, -20)), (STRIKE, (-16, -6)), (0.48, (-14, 2)), (ATTACK, (0, 1))))
        p.turn("clavicle_l", 0, 0, float(c((0.0, -1), (0.2, 4), (ATTACK, -1))))
        # The left foot steps into the blow, the right one turns on its ball.
        step = c((0.0, 0.0), (0.14, 0.0, 0.0), (0.315, 1.0, 0.0), (0.50, 1.0, 0.0), (0.665, 0.0, 0.0), (ATTACK, 0.0))
        lift = c((0.0, 0.0), (0.14, 0.0), (0.225, 0.070), (0.315, 0.0), (0.50, 0.0), (0.585, 0.035), (0.665, 0.0), (ATTACK, 0.0))
        tilt = c((0.0, 0.0), (0.14, 0.0), (0.25, -14.0), (0.33, 0.0), (0.50, 0.0), (0.58, 14.0), (0.665, 0.0), (ATTACK, 0.0))
        p.leg("l", LEFT_ANKLE * (w, 1, 1) + (0.01 * step, lift + 0.03 * abs(tilt) / 14, 0.25 * step), knee=(0.16, 0, 1), pitch=float(tilt), yaw=6)
        heel = float(c((0.0, 0.0), (0.18, 0.0), (STRIKE, 34.0), (0.48, 40.0), (0.67, 0.0), (ATTACK, 0.0)))
        out = -28 + heel * 0.45
        ball = RIGHT_ANKLE * (w, 1, 1) - rot(0, -28, 0) @ (s.at["foot_r"] - s.at["toe_r"])
        ball[1] = s.at["toe_r"][1]
        p.leg("r", ankle_over(p, ball, heel, out, "r"), knee=(-0.30, 0, 1), pitch=heel, yaw=out, toe=-heel)
        m = turning(t, blade)
        elbow = c((0.0, GUARD["elbow"]), (0.12, (-0.9, -0.3, -0.3)), (0.22, (-1.0, 0.1, 0.25)), (STRIKE, (-0.6, -0.8, 0.0)),
                  (0.48, (-0.3, -0.7, -0.4)), (ATTACK, GUARD["elbow"]))
        p.hold("r", curve(t, fist), m[:, 1], m[:, 2], elbow)
        # The left arm balances: forwards as the weapon goes back, then away.
        a = c((0.0, (first_angles[0], 0, first_angles[1])), (0.19, (-52, 0, 30)), (STRIKE, (20, 0, 34)), (0.47, (38, 0, 30)),
              (ATTACK, (first_angles[0], 0, first_angles[1])))
        p.turn("upper_arm_l", *a)
        p.turn("forearm_l", *c((0.0, (-28, -14, 0)), (0.19, (-46, -10, 0)), (STRIKE, (-52, 0, 0)), (0.47, (-44, 0, 0)), (ATTACK, (-28, -14, 0))))
        p.turn("wrist_l", -4, 0, 0)
        cloth(p, cape=c((0.0, (2, 2, 2)), (0.16, (2, 0, 0)), (0.30, (8, 6, 4)), (0.40, (12, 11, 9)), (0.54, (3, 5, 9)), (ATTACK, (2, 2, 2))),
              sway=float(c((0.0, 0), (0.2, 7), (0.40, -9), (0.55, -4), (ATTACK, 0))))
        return p

    first_angles = (9 - 1.2 - st * 0.5, 9 - 0.8 + 5 * style["belly"] * 20)
    del first
    return at


# --- the end ---------------------------------------------------------------------------------

def death(s, style, thick, lift=None):
    """A last jolt, the knees give way, the body topples and stays down.
    `thick`: how high the hips lie above the ground when face down."""
    st, w = style["stoop"], style["wide"]
    flat = 0.2 if "skirt_low_f_l" in s.at else 1.0
    lie = thick - s.at["hips"][1]
    begin = np.array(GUARD["fist"]) + (-0.02 * (w - 1) * 5, -0.006 - style["low"], st * 0.002)
    low = -0.046 - style["low"]
    grip = [(0.0, held(np.array(GUARD["blade"]) - (0, 0.02, 0), GUARD["edge"])), (0.16, held((0.05, 0.45, 0.9), (0, -0.9, 0.4))),
            (0.42, held((-0.15, -0.10, 1.0), (-0.3, -0.9, 0.0))), (0.66, held((-0.25, 0.02, 1.0), (-0.6, -0.8, 0.0))),
            (0.86, held((-0.30, 0.0, 0.95), (-0.95, 0.0, -0.30))), (DEATH, held((-0.30, 0.0, 0.95), (-0.95, 0.0, -0.30)))]

    def at(t):
        p = Pose(s)
        c = lambda *keys: curve(t, keys)
        p.shift = c((0.0, (0, low, 0)), (0.12, (-0.015, low - 0.01, -0.070)), (0.30, (-0.01, -0.20, -0.075)),
                    (0.50, (0.0, -0.475, -0.02)), (0.60, (0.0, -0.480, 0.02)), (0.74, (0.01, -0.560, 0.06)),
                    (0.90, (0.02, lie, 0.10), (0.0, -0.6, 0.0)), (0.97, (0.02, lie + 0.014, 0.10)), (1.05, (0.02, lie, 0.10)), (DEATH, (0.02, lie, 0.10)))
        p.turn("hips", *c((0.0, (2 + st * 0.25, -14, 0)), (0.12, (-13, -4, 3)), (0.30, (2, -4, 2)), (0.50, (8, -2, 0)),
                          (0.62, (22, 0, -2)), (0.76, (58, 0, -2)), (0.90, (88, 0, 0)), (1.0, (88, 0, 0)), (DEATH, (88, 0, 0))))
        spine(p, *c((0.0, (3 + st + 1.6, 5, 0)), (0.12, (-16, 14, 4)), (0.30, (14 + st * 0.5, 8, 3)), (0.50, (34, 2, 0)),
                    (0.62, (38, 0, -2)), (0.76, (20, -2, -2)), (0.90, (-4, -3, 0), (-60, 0, 0)), (0.97, (-7, -3, 0)), (1.08, (0, -3, 0)), (DEATH, (0, -3, 0))))
        look(p, *c((0.0, (-3 - st * 0.95 - 0.8, 9, 0)), (0.10, (-20, 4, 0)), (0.26, (12, -4, 0)), (0.52, (34, 0, 4)), (0.66, (22, 14, 6)),
                   (0.84, (-16, 58, 4)), (0.93, (2, 68, 0)), (1.0, (-5, 68, 0)), (1.1, (0, 68, 0)), (DEATH, (0, 68, 0))))
        for side, k, ankle, yaw in (("l", 1, LEFT_ANKLE * (w, 1, 1), 6), ("r", -1, RIGHT_ANKLE * (w, 1, 1), -28)):
            x, y, z = ankle
            late = 0.0 if side == "r" else 0.03
            place = c((0.0, (x, y, z)), (0.10, (x, y, z)), (0.30 + late, (x, 0.135, z * 0.5 - 0.15)), (0.50, (x * 0.95, 0.125, -0.375)),
                      (0.64, (x * 0.95, 0.105, -0.385)), (0.90, (x * 1.15, 0.085, -0.785 - 0.02 * k)), (DEATH, (x * 1.15, 0.085, -0.800 - 0.02 * k)))
            place[1] += lift(side, t) if lift else 0.0
            pitch = float(c((0.0, 0), (0.10, 0), (0.30 + late, 36), (0.50, 64), (0.66, 72), (0.90, 138), (DEATH, 144)))
            toe = float(c((0.0, 0), (0.10, 0), (0.30 + late, -36), (0.50, -30), (0.64, -20), (0.90, 0), (DEATH, 0)))
            turned = float(c((0.0, yaw), (0.10, yaw), (0.5, 2 * k), (0.90, -9 * k), (DEATH, -10 * k)))
            knee = c((0.0, (0.2 * k, 0, 1)), (0.30, (0.25 * k, 0, 1)), (0.50, (0.2 * k, -0.55, 1)), (0.66, (0.1 * k, -0.9, 0.6)),
                     (0.88, (0.15 * k, -1, 0.1)), (DEATH, (0.15 * k, -1, 0.1)))
            p.leg(side, place, knee=knee, pitch=pitch, yaw=turned, toe=toe)
        p.turn("clavicle_l", 0, 0, float(c((0.0, -1), (0.12, 6), (0.5, -4), (0.9, 18), (DEATH, 18))))
        p.turn("clavicle_r", 0, 0, float(c((0.0, 1), (0.12, -6), (0.5, 6), (0.9, -6), (DEATH, -6))))
        m = turning(t, grip)
        fist = c((0.0, begin), (0.13, (-0.40, 1.020, 0.120)), (0.32, (-0.42, 0.780, 0.160)), (0.50, (-0.400, 0.400, 0.220)),
                 (0.66, (-0.440, 0.240, 0.360)), (0.86, (-0.600, 0.048, 0.500)), (0.93, (-0.610, 0.052, 0.510)), (1.0, (-0.612, 0.046, 0.510)), (DEATH, (-0.612, 0.046, 0.510)))
        p.hold("r", fist, m[:, 1], m[:, 2], c((0.0, GUARD["elbow"]), (0.5, (-0.8, 0.1, -0.5)), (0.86, (-0.5, 0.6, -0.8)), (DEATH, (-0.5, 0.35, -0.9))))
        # The left hand reaches for the wound, then for the ground.
        palm = [(0.0, held((-0.2, 0.2, 1), (0, -1, 0.2))), (0.20, held((-0.75, 0.55, 0.35), (-0.6, -0.2, -0.8))), (0.52, held((-0.9, 0.3, 0.3), (-0.4, -0.6, -0.7))),
                (0.74, held((-0.95, 0.1, 0.0), (0.0, -0.45, 0.9))), (0.88, held((-0.95, 0.0, 0.25), (0.25, 0.0, 0.95))), (DEATH, held((-0.95, 0.0, 0.25), (0.25, 0.0, 0.95)))]
        q = turning(t, palm)
        hand = c((0.0, (0.300, 0.900, 0.190)), (0.20, (0.130, 1.130, 0.170)), (0.36, (0.110, 0.930, 0.150)), (0.52, (0.120, 0.640, 0.240)),
                 (0.70, (0.300, 0.300, 0.560)), (0.84, (0.365, 0.052, 0.790)), (DEATH, (0.375, 0.050, 0.800)))
        p.hold("l", hand, q[:, 1], q[:, 2], c((0.0, (0.4, -0.5, -0.8)), (0.3, (0.9, -0.2, -0.3)), (0.7, (1, 0.3, -0.3)), (DEATH, (1, 0.25, -0.4))))
        cloth(p, cape=c((0.0, (2, 2, 2)), (0.14, (-2, 4, 6)), (0.34, (13, 12, 10)), (0.54, (-1, 2, 6)), (0.76, (6, 10, 9)), (0.92, (1, 3, 5)), (1.05, (-4, -3, -2)), (DEATH, (-4, -3, -2))),
              stride=float(c((0.0, 0.92), (0.6, 0.85), (0.9, 0.3), (DEATH, 0.3))),
              front=float(c((0.0, 0), (0.6, 0), (0.88, -24 * flat), (DEATH, -27 * flat))), back=float(c((0.0, 0), (0.6, 6), (0.9, 4), (1.05, -6), (DEATH, -6))))
        return p
    return at


def grounded(fall, points, weights, skeleton, seconds):
    """Keeps a falling body out of the ground: `fall(lift)` makes the motion,
    lift(side, t) raising a foot. First the feet, then everything else."""
    from stage import Deformer

    main = [max(w, key=w.get) for w in weights]
    frames = np.arange(round(seconds * 60) + 1)

    def sunk(make, chosen):
        chosen = np.array(chosen)
        move = Deformer(points[chosen], [w for w, c in zip(weights, chosen) if c], skeleton)
        need = np.array([max(0.0, 0.001 - move(make(f / 60))[:, 1].min()) for f in frames])
        # The highest need around, then evened out: no jumps, never too little.
        wide = np.array([need[max(0, i - 1) : i + 2].max() for i in frames])
        return np.array([np.pad(wide, 1, "edge")[i : i + 3].mean() for i in frames])

    up = {"l": np.zeros(len(frames)), "r": np.zeros(len(frames))}
    lift = lambda side, t: float(np.interp(t * 60, frames, up[side]))
    make = fall(lift)
    for _ in range(4):
        for side in up:
            up[side] = up[side] + sunk(make, [m in ("foot_" + side, "toe_" + side) for m in main])
    rest = sunk(make, [not m.startswith(("foot", "toe")) for m in main])
    if DEBUG:
        for t in (0.5, 0.75, seconds):
            p = Deformer(points, weights, skeleton)(make(t))[:, 1]
            order = {n: round(float(p[[m == n for m in main]].min()), 3) for n in set(main)}
            print("   ", t, sorted(order.items(), key=lambda k: k[1])[:7])

    def at(t):
        p = make(t)
        p.shift = p.shift + (0, np.interp(t * 60, frames, rest), 0)
        return p
    return at, rest


def clips(name, skeleton, points, weights):
    style = STYLES[name]
    calm = shopkeeper(skeleton, style) if name == "merchant" else idle(skeleton, style)
    thick = {"player": 0.140, "bandit": 0.140, "merchant": 0.185}[name]
    fall, lift = grounded(lambda lift: death(skeleton, style, thick, lift), points, weights, skeleton, DEATH)
    print(f"  {name}: death lifted by up to {lift.max():.3f} m, {lift[-1]:.3f} m at the end")
    walk = ("walk", WALK, stroll(skeleton, style), True) if name == "merchant" else ("walk", RUN, run(skeleton, style), True)
    return [("idle", style["idle"], calm, True), walk,
            ("attack", ATTACK, attack(skeleton, style), False), ("death", DEATH, fall, False)]


