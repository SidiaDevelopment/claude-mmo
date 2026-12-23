"""What the townsfolk do all day: 16 clips, all of them loops.

KINDS says whose they are: people of one kind have the same skeleton and share
one file of clips (folk_<kind>.bin). Places are given for an adult; `Body`
moves them for a child. Every length is a multiple of 0.05 s, since the files
keep 20 keys a second.

Numbers the game relies on:
* `walk` and `carry` pass PACE metres of ground a second.
* `sit` and `sit_drink`: the place of the model is under the middle of the
  seat, whose top is SEAT metres above the ground.
* A tool goes to the joint `hand_r`, like a weapon (tools.py).
"""

import math

import numpy as np

from motions import ankle_over, cloth, curve, look, spine, wave
from rig import Pose, rot, smooth, unit

PACE = 1.30
SEAT = 0.45
STEP = 3  # Of 60 frames a second, every so many are kept.
CHILD_TOOL = 0.72  # Children hold tools of this size.
BROOM = 1.27  # From the right fist to the end of the bristles or tines.

KINDS = {
    # stoop: bent back, degrees; wide: feet apart; walk: seconds for two steps; lively: size of the movements.
    "man": dict(stoop=0.0, wide=1.0, walk=1.05, lively=1.0),
    "woman": dict(stoop=0.0, wide=0.82, walk=1.00, lively=0.95),
    "old": dict(stoop=9.0, wide=0.95, walk=1.00, lively=0.75),
    "child": dict(stoop=0.0, wide=0.95, walk=0.75, lively=1.25),
}


def turn(t, period, at=0.0):
    """0 at time `at`, then up."""
    return math.sin(2 * math.pi * (t - at) / period)


class Body(Pose):
    """A pose whose places are given for an adult."""

    def __init__(self, skeleton, kind):
        super().__init__(skeleton)
        self.k = KINDS[kind]
        self.small = getattr(skeleton, "small", None)

    def fit(self, p):
        p = np.asarray(p, float)
        if self.small:
            p = np.array([p[0] * 0.74, self.small.height(p[1]) if p[1] > 0 else p[1], p[2] * 0.72])
        return p

    def move(self, x=0.0, y=0.0, z=0.0):
        """The hips, from where they are at rest."""
        self.shift = np.array([x, y, z]) * ((0.76, 0.62, 0.72) if self.small else (1, 1, 1))
        return self

    def step(self, side, x, z, y=0.092, knee=None, **more):
        """An ankle, `x` metres outwards."""
        k = 1 if side == "l" else -1
        self.leg(side, self.fit((k * x * self.k["wide"], y, z)), knee=knee or (0.16 * k, 0, 1), **more)

    def fist(self, side, at, fingers, palm, elbow=None, space=None):
        """`fingers`: where the hand points; `palm`: what its inside faces."""
        blade = np.cross(fingers, palm) * (1 if side == "r" else -1)
        self.grip(side, at, blade, fingers, elbow, space)

    def grip(self, side, at, stick, fingers, elbow=None, space=None):
        k = 1 if side == "l" else -1
        at = self.fit(at) if not space else (self.small.body(np.asarray(at, float)) if self.small else at)
        self.hold(side, at, stick, fingers, (0.55 * k, -0.8, -0.45) if elbow is None else np.asarray(elbow, float) * (k, 1, 1), space)

    def back(self, pitch=0.0, yaw=0.0, roll=0.0):
        spine(self, pitch + self.k["stoop"], yaw, roll)

    def gaze(self, pitch=0.0, yaw=0.0, roll=0.0):
        look(self, pitch - self.k["stoop"] * 0.85, yaw, roll)

    def hang(self, side, forwards=0.0, out=0.0, bend=16.0):
        """An arm that hangs."""
        k = 1 if side == "l" else -1
        self.turn("upper_arm_" + side, 3 - forwards - self.k["stoop"] * 0.8, 0, k * (2 + out))
        self.turn("forearm_" + side, -bend, -12 * k, 0)
        self.turn("wrist_" + side, -3, 0, 0)

    def dressed(self, **more):
        cloth(self, cape=(0, 0, 0), **more)
        return self


def upright(p, breath=0.0, sway=0.0, bend=0.0):
    """Feet a little apart, the weight on both; `sway` -1..1 moves it."""
    p.move(0.022 * sway, -0.026 - bend + 0.003 * breath, 0.0)
    p.turn("hips", 0, 0, 1.6 * sway)
    p.step("l", 0.128, 0.025, yaw=12)
    p.step("r", 0.128, -0.015, yaw=-14)
    p.turn("clavicle_l", 0, 0, 1.5 * breath).turn("clavicle_r", 0, 0, -1.5 * breath)
    return p


# --- standing about --------------------------------------------------------------------------

def idle(s, kind, period=5.0):
    def at(t):
        p = Body(s, kind)
        breath = -wave(t, period / 2)
        sway = curve(t, [(0.0, -1.0), (1.0, -1.0), (2.0, 1.0), (3.6, 1.0), (4.6, -1.0)], period)
        glance = curve(t, [(0.0, 0.0), (0.6, 0.0), (1.5, 18.0), (2.5, 14.0), (3.3, -14.0), (4.2, -10.0)], period) * p.k["lively"]
        upright(p, breath, sway)
        p.back(-1.2 * breath, 0.2 * glance, -2.8 * sway)
        p.gaze(1.0, glance, 0.08 * glance)
        p.hang("l", 1.5 * breath, 5, 18 + 2 * sway)
        p.hang("r", -1.5 * sway, 5, 20 - 2 * sway)
        return p.dressed(front=1, back=1)
    return at


def talk(s, kind, period=5.0):
    def at(t):
        p = Body(s, kind)
        breath = -wave(t, period / 2)
        a = curve(t, [(0.0, 0.0), (0.45, 1.0), (0.8, 0.70), (1.15, 1.0), (1.5, 0.72), (2.2, 0.95), (2.9, 0.1), (3.6, 0.0)], period)
        b = curve(t, [(0.0, 0.0), (1.6, 0.0), (2.3, 1.0), (2.7, 0.75), (3.1, 1.0), (3.9, 0.0)], period)
        nod = curve(t, [(0.0, 0.0), (0.45, 5.0), (0.8, -1.0), (1.15, 5.0), (1.6, 0.0), (3.6, 0.0), (3.9, 6.0), (4.2, 0.0), (4.5, 5.0)], period)
        sway = turn(t, period, 0.4)
        upright(p, breath, 0.6 * sway)
        p.back(1.0 + 0.4 * nod - 1.0 * breath, 5 * (b - a), -1.5 * sway)
        p.gaze(nod, 4 * sway, 3 * (a - b))
        right, left = np.array([-0.235, 0.955, 0.165]), np.array([0.235, 0.955, 0.165])
        # The open hand turns upwards: "well, what would you do?"
        p.fist("r", right + a * np.array([-0.050, 0.235, 0.175]), np.array([0.10, -0.55, 0.85]) * (1 - a) + np.array([-0.30, 0.45, 0.85]) * a,
               np.array([0.95, -0.1, -0.1]) * (1 - a) + np.array([0.45, 0.80, -0.35]) * a, (0.5, -0.8, -0.35))
        p.fist("l", left + b * np.array([0.070, 0.200, 0.165]), np.array([-0.10, -0.55, 0.85]) * (1 - b) + np.array([0.35, 0.40, 0.85]) * b,
               np.array([-0.95, -0.1, -0.1]) * (1 - b) + np.array([-0.35, 0.85, -0.30]) * b, (0.5, -0.8, -0.35))
        return p.dressed(front=1, back=1)
    return at


def pray(s, kind, period=6.0):
    def at(t):
        p = Body(s, kind)
        breath = -wave(t, period / 2)
        bow = 0.5 - 0.5 * wave(t, period)
        upright(p, breath)
        p.back(5 + 2.5 * bow - 1.0 * breath)
        p.gaze(24 + 6 * bow)
        for side, k in (("l", 1), ("r", -1)):
            # Palm on palm; the hands are cupped, so not quite.
            p.fist(side, (k * 0.030, 1.155 + 0.004 * breath, 0.262), (-0.10 * k, 0.86, 0.42), (-k, 0, 0), (0.62, -0.9, -0.1), space="chest")
        return p.dressed(front=1, back=1)
    return at


def look_out(s, kind, period=6.0):
    def at(t):
        p = Body(s, kind)
        breath = -wave(t, period / 2)
        yaw = curve(t, [(0.0, -24.0), (0.8, -24.0), (3.0, 24.0), (3.9, 24.0)], period)
        upright(p, breath, 0.02 * yaw)
        p.back(3 - 1.0 * breath, 0.45 * yaw)
        p.gaze(-1, 0.75 * yaw)
        p.fist("r", (-0.062, 1.716, 0.158), (0.93, 0.12, 0.10), (0.05, -0.95, 0.10), (1.0, -0.15, 0.15), space="head")
        p.fist("l", (0.205, 1.030, 0.040), (-0.85, -0.30, 0.10), (-0.2, 0.2, -0.95), (1.0, 0.0, -0.25), space="hips")
        return p.dressed(front=1, back=1)
    return at


# --- walking -----------------------------------------------------------------------------------

def walking(p, t):
    """Hips and legs. The ball of the foot on the ground goes back at PACE."""
    small = 0.64 if p.small else 1.0
    period, lively = p.k["walk"], p.k["lively"]
    ground = period * 0.61
    reach = PACE * ground / 2 + 0.025 * small
    low, high = 0.030 * small if p.small is None else p.s.at["toe_l"][1] + 0.004, 0.075 * small

    def foot(t):
        t = t % period
        if t <= ground:
            pitch = curve(t, [(0.0, -14.0), (0.11 * period, 0.0), (ground * 0.55, 0.0), (ground, 40.0, 170.0)])
            return np.array([low, reach - PACE * t]), float(pitch), True
        off, k = reach - PACE * ground, (t - ground) / (period - ground)
        place = curve(t, [(ground, (low, off), (0.25, -PACE)), (ground + (period - ground) * 0.45, (high, 0.02 * small)), (period, (low, reach), (0.0, -PACE))])
        return place, float(curve(k, [(0.0, 40.0, 170.0 * (period - ground)), (0.22, 48.0), (0.72, 0.0), (1.0, -14.0)])), False

    stride, left = wave(t, period), wave(t, period, ground / 2)
    bounce = -wave(t, period / 2, 0.02)
    p.shift = np.array([0.018 * left, -0.040 + 0.012 * bounce, 0.0]) * small
    p.turn("hips", 2, -6 * stride * lively, 2.5 * left)
    for side, k, phase in (("l", 1, 0.0), ("r", -1, period / 2)):
        (y, z), pitch, down = foot(t + phase)
        toe = -max(0.0, pitch) if down else -max(0.0, pitch) * max(0.0, 1 - ((t + phase) % period - ground) / (0.12 * period))
        ball = np.array([k * 0.088 * p.k["wide"] * (0.76 if p.small else 1), y, z])
        p.leg(side, ankle_over(p, ball, pitch, 7 * k, side), knee=(0.10 * k, 0, 1), pitch=pitch, yaw=7 * k, toe=toe)
    return stride, left, bounce


def walk(s, kind):
    def at(t):
        p = Body(s, kind)
        lively, period = p.k["lively"], p.k["walk"]
        stride, left, bounce = walking(p, t)
        p.back(1.5, 10 * stride * lively, -3.2 * left)
        p.gaze(-2 + bounce, -4.5 * stride * lively, 1.0 * left)
        for side, k in (("l", 1), ("r", -1)):
            swing = wave(t, period, 0.03) * k * lively
            p.turn("upper_arm_" + side, 2 + 18 * swing - p.k["stoop"] * 0.5, 0, k * 5)
            p.turn("forearm_" + side, -22 + 9 * swing, -10 * k, 0)
        return p.dressed(stride=0.85, front=3, back=4)
    return at


def carry(s, kind):
    """Something 0.45 m wide before the belly, held from below at its sides.
    Its middle is halfway between the joints hand_l and hand_r."""
    def at(t):
        p = Body(s, kind)
        stride, left, bounce = walking(p, t)
        p.back(-7, 4 * stride, -2.4 * left)
        p.gaze(6 + bounce, -2 * stride, 0)
        for side, k in (("l", 1), ("r", -1)):
            p.fist(side, (k * 0.205, 1.085 + 0.005 * bounce, 0.385), (-0.18 * k, 0.12, 0.95), (-0.80 * k, 0.60, 0.0), (0.45, -0.9, -0.35), space="chest")
        return p.dressed(stride=0.85, front=3, back=4)
    return at


def play(s, kind, period=1.3):
    """Hops from one leg to the other, arms swinging."""
    def at(t):
        p = Body(s, kind)
        small = 0.64 if p.small else 1.0
        side_ = wave(t, period, period / 4)            # 1: on the left leg.
        up = abs(turn(t, period)) ** 1.0               # 0 at both landings, once per leg.
        phase = (t % (period / 2)) / (period / 2)
        lift = curve(phase, [(0.0, 0.0), (0.30, 0.0), (0.62, 0.105), (0.96, 0.0), (1.0, 0.0)])
        crouch = curve(phase, [(0.0, 0.045), (0.12, 0.085), (0.34, 0.020), (0.62, 0.030), (0.94, 0.030)], 1.0)
        first = (t % period) < period / 2
        spring = curve(phase, [(0.0, 0.0), (0.18, 0.0), (0.36, 1.0), (0.62, 0.8), (0.92, 0.0), (1.0, 0.0)])
        raised = curve(t, [(0.0, 0.25), (period * 0.27, 1.0), (period * 0.5, 0.25), (period * 0.62, 0.0), (period * 0.92, 0.0)], period)
        raised_l = curve(t + period / 2, [(0.0, 0.25), (period * 0.27, 1.0), (period * 0.5, 0.25), (period * 0.62, 0.0), (period * 0.92, 0.0)], period)
        p.shift = np.array([0.030 * side_, lift - crouch, 0.0]) * small
        p.turn("hips", 3, 8 * side_, 3 * side_)
        p.back(4 + 60 * crouch - 6 * up, -14 * side_, -4 * side_)
        p.gaze(-5, 6 * side_, 5 * side_)
        for side, k, r in (("r", -1, raised), ("l", 1, raised_l)):
            standing = first == (side == "l")
            pitch = 26 * spring if standing else 30 * r
            floor = (lift if not standing else lift) * 1.0
            y = 0.092 + floor + 0.27 * r + 0.105 * math.sin(math.radians(pitch)) * (1 - r)
            p.step(side, 0.085, 0.0 + 0.16 * r - 0.02 * spring * standing, y=float(y), pitch=float(pitch), toe=float(-pitch * (1 - r) * (lift < 0.03)))
            swing = side_ * k
            p.turn("upper_arm_" + side, -8 + 38 * swing, 0, k * (22 + 14 * up))
            p.turn("forearm_" + side, -58, -20 * k, 0)
        return p.dressed(stride=0.9, front=4, back=4)
    return at


# --- sitting --------------------------------------------------------------------------------------

def seated(p, t, period):
    breath = -wave(t, period / 2)
    thick = 0.098 * (0.76 if p.small else 1.0)
    # On a real bench, whoever sits there: a child's feet do not reach the ground.
    joint = p.s.at["thigh_l"][1]
    p.shift = np.array([0.0, SEAT + thick - joint, -0.050])
    p.turn("hips", -4)
    p.turn("clavicle_l", 0, 0, 1.5 * breath).turn("clavicle_r", 0, 0, -1.5 * breath)
    for side, k in (("l", 1), ("r", -1)):
        out = 0.125 * p.k["wide"] + 0.02
        if p.small:
            swing = 10 * turn(t, period / 2, 0.0 if side == "l" else period / 4)
            hip = p.world("thigh_" + side)[1]
            thigh, shin = (np.linalg.norm(p.s.at[b + side] - p.s.at[a + side]) for a, b in (("thigh_", "shin_"), ("shin_", "foot_")))
            a = math.radians(swing - 8)
            p.leg(side, hip + (0.02 * k, -shin * math.cos(a) - 0.02, thigh * 0.97 + shin * math.sin(a)), knee=(0.05 * k, 1, 0.4), pitch=10, yaw=6 * k)
        else:
            z = 0.405 if side == "l" else 0.340
            p.leg(side, (k * out, 0.092, z), knee=(0.12 * k, 1, 0.5), yaw=9 * k)
    return breath


def lap(p):
    """The skirt lies on the thighs; behind, it is caught under them."""
    p.dressed(stride=0.98)
    for side in "lr":
        p.turn("skirt_b_" + side, -76)
        p.turn("skirt_low_b_" + side, 62)
    return p


def sit(s, kind, period=6.0):
    def at(t):
        p = Body(s, kind)
        breath = seated(p, t, period)
        glance = curve(t, [(0.0, 0.0), (0.8, 0.0), (1.8, 22.0), (3.0, 18.0), (4.0, -15.0), (5.0, -12.0)], period) * p.k["lively"]
        p.back(7 - 1.3 * breath, 0.2 * glance)
        p.gaze(-1 + 0.1 * abs(glance), glance)
        tap = 0.010 * max(0.0, turn(t, period / 6)) * float(smooth(3.6, 4.0, t) * smooth(5.4, 5.0, t))
        y = SEAT + 0.205 if not p.small else 0.935 + 0.12
        for side, k in (("l", 1), ("r", -1)):
            on = np.array([k * 0.135, y + 0.002 * breath + (tap if side == "r" else 0), 0.230])
            if p.small:
                on = np.array([k * 0.125, 0.0, 0.17])
                p.hold(side, on + (0, SEAT + 0.150, 0), (-k * 0.95, 0, -0.1), (-0.15 * k, -0.25, 0.95), (0.7 * k, -0.5, -0.4))
                continue
            p.fist(side, on, (-0.18 * k, -0.22, 0.95), (0.10 * -k, -0.95, -0.20), (0.75, -0.55, -0.35))
        return lap(p)
    return at


def to_mouth(t, period):
    """0: before the belly; 1: at the lips."""
    return float(curve(t, [(0.0, 0.0), (1.2, 0.0), (2.0, 1.0), (2.9, 1.0), (3.8, 0.0)], period))


def cup(p, t, period, low):
    """The right hand with a cup, from `low` to the lips and back."""
    k = to_mouth(t, period)
    tip = float(curve(t, [(0.0, 0.0), (1.8, 0.0), (2.3, 1.0), (2.75, 1.0), (3.2, 0.0)], period))
    mouth = np.array([-0.012, 1.560, 0.168])
    r, place = p.world("head")
    at_rest = p.small.body(mouth) if p.small else mouth
    lips = place + r @ (at_rest - p.s.at["head"])
    fist = p.fit(low) * (1 - k) + lips * k
    # Out and round, not through the chest.
    fist = fist + np.array([-0.03, 0, 0.055]) * math.sin(math.pi * k)
    stick = np.array([0.0, 1.0, 0.05]) * (1 - tip) + np.array([0.05, 0.75, -0.70]) * tip
    p.hold("r", fist, stick, np.array([0.45, 0, 0.9]) * (1 - k) + np.array([0.86, 0.0, 0.35]) * k, np.array([-0.45, -0.85, -0.30]) * (1 - k) + np.array([-0.85, -0.55, 0.05]) * k)
    return k, tip


def drink(s, kind, period=6.0):
    def at(t):
        p = Body(s, kind)
        breath = -wave(t, period / 2)
        k, tip = to_mouth(t, period), 0.0
        upright(p, breath, 0.5 * turn(t, period))
        p.back(1 - 5 * k - 0.8 * breath, 3 * k)
        p.gaze(2 - 9 * float(curve(t, [(0.0, 0.0), (1.8, 0.0), (2.4, 1.0), (2.8, 1.0), (3.4, 0.0)], period)), 10 * turn(t, period, 3.9) * (1 - k))
        cup(p, t, period, (-0.165, 1.080, 0.265))
        p.hang("l", 0, 6, 24)
        return p.dressed(front=1, back=1)
    return at


def sit_drink(s, kind, period=6.0):
    def at(t):
        p = Body(s, kind)
        seated(p, t, period)
        k = to_mouth(t, period)
        p.back(8 - 7 * k, 3 * k)
        p.gaze(1 - 10 * float(curve(t, [(0.0, 0.0), (1.8, 0.0), (2.4, 1.0), (2.8, 1.0), (3.4, 0.0)], period)), 12 * turn(t, period, 3.9) * (1 - k))
        fist = (-0.150, 0.800, 0.330)
        cup(p, t, period, fist if not p.small else (-0.150, 1.12, 0.330))
        if p.small:
            p.hold("l", (0.11, SEAT + 0.150, 0.17), (-0.95, 0, -0.1), (-0.15, -0.25, 0.95), (0.7, -0.5, -0.4))
        else:
            p.fist("l", (0.135, SEAT + 0.205, 0.230), (-0.18, -0.22, 0.95), (-0.10, -0.95, -0.20), (0.75, -0.55, -0.35))
        return lap(p)
    return at


# --- work ------------------------------------------------------------------------------------------

def work_stand(s, kind, period=4.0):
    """Hands at table height, 0.95 m: one goes round, the other helps."""
    def at(t):
        p = Body(s, kind)
        round_ = 2 * math.pi * t / (period / 2)
        reach = curve(t, [(0.0, 0.0), (1.9, 0.0), (2.6, 1.0), (3.1, 1.0), (3.8, 0.0)], period)
        upright(p, 0.0, 0.5 * turn(t, period), bend=0.012)
        p.back(13 + 2.0 * math.sin(round_), 4 * math.cos(round_) - 7 * reach, 0)
        p.gaze(17, -4 + 12 * reach, 0)
        p.fist("r", (-0.105 + 0.055 * math.cos(round_), 1.020 + 0.008 * math.sin(round_), 0.385 + 0.050 * math.sin(round_)), (0.40, -0.45, 0.80), (0.30, -0.85, -0.35), (0.75, -0.6, -0.4))
        p.fist("l", np.array([0.120, 1.015, 0.350]) + reach * np.array([0.110, 0.030, 0.110]) + np.array([0.0, 0.010 * math.sin(round_ + 1), 0.0]), (-0.35, -0.40, 0.85), (-0.35, -0.85, -0.30), (0.75, -0.6, -0.4))
        return p.dressed(front=1, back=2)
    return at


def work_low(s, kind, period=4.0):
    """Kneels, sitting on the heels, busy with both hands just above the ground."""
    def at(t):
        p = Body(s, kind)
        a = 2 * math.pi * t / (period / 2)
        reach = curve(t, [(0.0, 0.0), (1.8, 0.0), (2.5, 1.0), (3.0, 1.0), (3.8, 0.0)], period)
        p.move(0.0, -0.560, -0.200)
        p.turn("hips", 14 + 3 * reach, 0, 0)
        p.back(27 - p.k["stoop"] * 0.6 + 4 * reach + 1.5 * math.sin(a), 5 * math.sin(a) - 5 * reach)
        p.gaze(-3, 6 * reach, 0)
        small = 0.64 if p.small else 1.0
        for side, k in (("l", 1), ("r", -1)):
            hip = p.world("thigh_" + side)[1]
            knee_y, shin = 0.068 * small, np.linalg.norm(p.s.at["foot_" + side] - p.s.at["shin_" + side])
            thigh = np.linalg.norm(p.s.at["shin_" + side] - p.s.at["thigh_" + side])
            out = 0.035 * small
            ahead = math.sqrt(max(1e-6, thigh**2 - (hip[1] - knee_y) ** 2 - out**2))
            knee = np.array([hip[0] + k * out, knee_y, hip[2] + ahead])
            ankle_y = 0.178 * small
            ankle = np.array([knee[0] - 0.01 * k, ankle_y, knee[2] - math.sqrt(shin**2 - (ankle_y - knee_y) ** 2) * 0.995])
            p.leg(side, ankle, knee=(0.10 * k, -0.5, 1), pitch=74, yaw=-3 * k, toe=-74)
        low = 0.135
        for side, k, w in (("r", -1, 0.0), ("l", 1, math.pi)):
            at_ = (k * 0.120 + 0.035 * math.cos(a + w), low + 0.030 * max(0.0, math.sin(a + w)), 0.420 + 0.045 * math.sin(a + w) + (0.075 * reach if side == "l" else 0))
            p.fist(side, at_, (-0.15 * k, -0.80, 0.55), (-0.30 * k, -0.50, -0.80), (0.75, 0.15, -0.6))
        p.dressed(stride=1.0)
        for side in "lr":  # The cloth lies on the ground, behind and under the shins.
            p.set_world("skirt_low_f_" + side, rot(99, 0, 0))
            p.set_world("skirt_b_" + side, rot(33, 0, 0))
            p.set_world("skirt_low_b_" + side, rot(86, 0, 0))
        return p
    return at


def hammer(s, kind, period=1.2):
    """Strikes at 0.45 s; the head of the hammer then is at 0.90 m, 0.75 m ahead."""
    def at(t):
        p = Body(s, kind)
        c = lambda *keys: curve(t, keys, period)
        up = float(c((0.0, 0.9), (0.14, 1.0), (0.45, 0.0), (0.55, 0.07), (0.70, 0.15), (0.95, 0.62)))
        p.move(0.0, -0.045 - 0.018 * (1 - up), 0.020 * (1 - up))
        p.turn("hips", 2 + 4 * (1 - up), -10 - 6 * up)
        p.step("l", 0.135, 0.130, yaw=8)
        p.step("r", 0.145, -0.115, yaw=-26, knee=(-0.4, 0, 1))
        p.back(12 - 13 * up, 8 - 14 * up, 3 * up)
        p.gaze(16 + 3 * up, 5 + 14 * up)
        p.turn("clavicle_r", 0, 0, -16 * up)
        fist = c((0.0, (-0.270, 1.560, 0.000)), (0.14, (-0.265, 1.600, -0.030)), (0.33, (-0.235, 1.400, 0.330)), (0.45, (-0.150, 0.985, 0.455)), (0.55, (-0.152, 1.020, 0.445)),
                 (0.70, (-0.180, 1.090, 0.400)), (0.95, (-0.265, 1.420, 0.160)))
        stick = c((0.0, (0.10, 0.80, -0.60)), (0.14, (0.10, 0.70, -0.72)), (0.33, (0.10, 0.75, 0.60)), (0.45, (0.12, -0.12, 1.0)), (0.55, (0.12, 0.02, 1.0)), (0.70, (0.12, 0.25, 0.95)), (0.95, (0.10, 0.90, 0.20)))
        up_ = c((0.0, (0.1, 0.6, 0.8)), (0.14, (0.1, 0.7, 0.7)), (0.33, (0.0, -0.6, 0.8)), (0.45, (0.0, -1.0, -0.10)), (0.55, (0.0, -1.0, 0.0)), (0.70, (0.0, -0.95, 0.3)), (0.95, (0.0, -0.2, 1.0)))
        p.grip("r", fist, stick, up_, (0.85, -0.55, -0.1))
        p.fist("l", (0.135, 0.985, 0.350), (-0.30, -0.25, 0.92), (-0.85, -0.45, -0.2), (0.6, -0.75, -0.4))
        return p.dressed(front=1, back=2)
    return at


def saw(s, kind, period=1.4):
    """Both hands on one handle, forwards and back by 0.28 m at 0.95 m height."""
    def at(t):
        p = Body(s, kind)
        push = wave(t, period, 0.45)
        late = wave(t, period, 0.50)
        p.move(0.0, -0.075 - 0.008 * push, 0.045 * push)
        p.turn("hips", 9, -4)
        p.step("l", 0.130, 0.210, yaw=8)
        p.step("r", 0.140, -0.190, yaw=-28, knee=(-0.4, 0, 1))
        p.back(17 + 5 * push, 4 - 5 * late)
        p.gaze(5 - 4 * push, 2)
        z, y = 0.440 + 0.140 * push, 1.000 - 0.030 * push
        p.grip("r", (-0.045, y, z), (0.0, -0.16, 1.0), (0.10, -1.0, -0.15), (0.75, -0.35, -0.7))
        p.grip("l", (0.045, y + 0.030, z + 0.050), (-0.35, 0.10, 0.95), (-0.35, -0.95, 0.10), (0.75, -0.45, -0.6))
        return p.dressed(front=1, back=2)
    return at


def sweep(s, kind, period=2.4):
    """Two strokes to the left, the broom lifted on its way back; also a hay fork."""
    def at(t):
        p = Body(s, kind)
        c = lambda *keys: curve(t, keys, period)
        side = float(c((0.0, -1.0), (0.15, -1.0), (1.20, 1.0), (1.40, 1.0), (2.15, -1.0)))
        lift = float(c((0.0, 0.0), (1.20, 0.0), (1.75, 1.0), (2.25, 0.0)))
        p.move(0.026 * side, -0.045, 0.0)
        p.turn("hips", 4, 7 * side, 1.5 * side)
        p.step("l", 0.150, 0.110, yaw=14)
        p.step("r", 0.150, -0.080, yaw=-20)
        p.back(12, 15 * side, -2 * side)
        p.gaze(12, -5 * side)
        # From the right fist to the ground: the end of the broom runs along an arc.
        small = 0.70 if p.small else 1.0
        grip = np.array([-0.130 + 0.030 * side, 1.120, 0.200]) if not p.small else np.array([-0.120 + 0.020 * side, 0.800, 0.150])
        end = np.array([(0.02 + 0.34 * side) * small, 0.020 + 0.075 * lift, (0.70 - 0.08 * abs(side)) * small + 0.05])
        stick = unit(end - grip)
        # Its length is given; the fist gives way.
        if not p.small:
            grip = end - stick * BROOM
            stick = unit(end - grip)
        p.hold("r", grip, stick, np.cross(np.cross(stick, (0.35, -0.2, 1.0)), stick), (-0.85, -0.30, -0.45))
        p.hold("l", grip + stick * 0.40 * small, stick, np.cross(np.cross(stick, (-0.55, -0.25, 1.0)), stick), (0.75, -0.60, -0.30))
        return p.dressed(front=1, back=2)
    return at


def fish(s, kind, period=8.0):
    """The rod slants up over the water; now and then a twitch."""
    def at(t):
        p = Body(s, kind)
        breath = -wave(t, period / 2)
        twitch = float(curve(t, [(0.0, 0.0), (3.9, 0.0), (4.1, 1.0), (4.35, 0.25), (4.55, 0.85), (5.1, 0.0)], period))
        upright(p, breath, 0.7 * turn(t, period))
        p.back(1 - 1.0 * breath - 3 * twitch, 3 * turn(t, period, 1.0))
        p.gaze(6, 5 * turn(t, period, 1.0))
        stick = unit((0.10 + 0.03 * turn(t, period), 0.46 + 0.03 * turn(t, period / 2) + 0.16 * twitch, 0.88))
        r = p.fit((-0.120, 1.000 + 0.004 * breath, 0.215))
        p.hold("r", r, stick, np.cross(np.cross(stick, (0.35, -0.8, 0.5)), stick), (-0.65, -0.70, -0.45))
        p.hold("l", r + stick * (0.26 if not p.small else 0.17), stick, np.cross(np.cross(stick, (-0.75, -0.35, 0.4)), stick), (0.70, -0.75, -0.25))
        return p.dressed(front=1, back=1)
    return at


ORDER = ("idle", "walk", "sit", "talk", "carry", "work_stand", "work_low", "hammer", "saw", "sweep", "drink", "pray", "look_out", "fish", "play", "sit_drink")
LENGTH = dict(idle=5.0, sit=6.0, talk=5.0, work_stand=4.0, work_low=4.0, hammer=1.2, saw=1.4, sweep=2.4, drink=6.0, pray=6.0, look_out=6.0, fish=8.0, play=1.3, sit_drink=6.0)


def clips(kind, skeleton):
    out = []
    for name in ORDER:
        seconds = KINDS[kind]["walk"] if name in ("walk", "carry") else LENGTH[name]
        assert abs(seconds * 60 / STEP - round(seconds * 60 / STEP)) < 1e-6, name
        out.append((name, seconds, globals()[name](skeleton, kind), True))
    return out
