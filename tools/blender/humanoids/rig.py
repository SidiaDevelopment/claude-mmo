"""The skeleton all humans share, and the mathematics of posing it.

Everything here is in the GAME's axes: metres, Y up, facing +Z, the left hand
at +X. A pose is described by turns around these axes, relative to the parent
joint, all zero in the rest pose (arms hanging, a little away from the body).
"""

import math

import numpy as np

# name: (parent, position). `_l` joints are mirrored to `_r` below.
_HALF = [
    ("hips", None, (0.0, 0.965, 0.0)),
    ("spine_1", "hips", (0.0, 1.06, -0.008)),
    ("spine_2", "spine_1", (0.0, 1.17, -0.012)),
    ("chest", "spine_2", (0.0, 1.28, -0.015)),
    ("neck", "chest", (0.0, 1.470, -0.018)),
    ("head", "neck", (0.0, 1.545, 0.0)),
    ("clavicle_l", "chest", (0.035, 1.425, 0.0)),
    ("upper_arm_l", "clavicle_l", (0.195, 1.405, -0.008)),
    ("forearm_l", "upper_arm_l", (0.272, 1.135, -0.014)),
    ("wrist_l", "forearm_l", (0.322, 0.893, 0.018)),
    ("hand_l", "wrist_l", (0.318, 0.805, 0.035)),  # Middle of the fist: holds the weapon.
    ("thigh_l", "hips", (0.095, 0.935, 0.0)),
    ("shin_l", "thigh_l", (0.106, 0.505, 0.010)),
    ("foot_l", "shin_l", (0.112, 0.092, -0.018)),
    ("toe_l", "foot_l", (0.120, 0.030, 0.112)),
    ("skirt_f_l", "hips", (0.075, 0.985, 0.060)),
    ("skirt_b_l", "hips", (0.075, 0.985, -0.070)),
]
_CAPE = [
    ("cape_1", "chest", (0.0, 1.425, -0.115)),
    ("cape_2", "cape_1", (0.0, 1.17, -0.165)),
    ("cape_3", "cape_2", (0.0, 0.93, -0.180)),
]


def other(name):
    if name is None:
        return None
    if name.endswith("_l"):
        return name[:-2] + "_r"
    if name.endswith("_r"):
        return name[:-2] + "_l"
    return name


# A long skirt folds at the knees as well.
_LONG = [("skirt_low_f_l", "skirt_f_l", (0.095, 0.505, 0.110)), ("skirt_low_b_l", "skirt_b_l", (0.095, 0.505, -0.110))]


class Skeleton:
    def __init__(self, cape=False, long_skirt=False):
        self.joints, self.parent, self.at = [], {}, {}
        half = _HALF + (_LONG if long_skirt else [])
        rows = half + [(other(n), other(p), (-x, y, z)) for n, p, (x, y, z) in half if n.endswith("_l")]
        if cape:
            rows += _CAPE
        for name, parent, at in rows:
            self.joints.append(name)
            self.parent[name] = parent
            self.at[name] = np.array(at)

    def axes(self, name):
        """The joint's own axes at rest, as columns. The hands' are what the
        game relies on: a held stick (+Y) points forwards, its edge (+Z) down."""
        if name.startswith("hand"):
            return np.array([[1.0, 0, 0], [0, 0, -1], [0, 1, 0]])
        return np.eye(3)


# --- rotations as 3x3 matrices -------------------------------------------------

def rot(x=0.0, y=0.0, z=0.0):
    """Degrees; about X first, then Y, then Z."""
    a, b, c = (math.radians(v) for v in (x, y, z))
    ca, sa, cb, sb, cc, sc = math.cos(a), math.sin(a), math.cos(b), math.sin(b), math.cos(c), math.sin(c)
    rx = np.array([[1, 0, 0], [0, ca, -sa], [0, sa, ca]])
    ry = np.array([[cb, 0, sb], [0, 1, 0], [-sb, 0, cb]])
    rz = np.array([[cc, -sc, 0], [sc, cc, 0], [0, 0, 1]])
    return rz @ ry @ rx


def unit(v):
    v = np.asarray(v, float)
    return v / max(np.linalg.norm(v), 1e-9)


def frame(along, side):
    """Axes with the second one `along` and the first one close to `side`."""
    y = unit(along)
    x = unit(np.asarray(side, float) - y * np.dot(side, y))
    return np.stack([x, y, np.cross(x, y)], 1)


def quaternion(m):
    """(w, x, y, z)"""
    t = np.trace(m)
    if t > 0:
        s = math.sqrt(t + 1.0) * 2
        q = [s / 4, (m[2, 1] - m[1, 2]) / s, (m[0, 2] - m[2, 0]) / s, (m[1, 0] - m[0, 1]) / s]
    else:
        i = int(np.argmax(np.diag(m)))
        j, k = (i + 1) % 3, (i + 2) % 3
        s = math.sqrt(max(1.0 + m[i, i] - m[j, j] - m[k, k], 1e-12)) * 2
        q = [0.0] * 4
        q[0] = (m[k, j] - m[j, k]) / s
        q[1 + i] = s / 4
        q[1 + j] = (m[j, i] + m[i, j]) / s
        q[1 + k] = (m[k, i] + m[i, k]) / s
    return unit(q)


def matrix(q):
    w, x, y, z = unit(q)
    return np.array([
        [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
        [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
        [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
    ])


# --- curves over time ----------------------------------------------------------

def curve(t, keys, period=None):
    """A smooth curve through (time, value) keys: cubic, with the slopes of its
    neighbours (Catmull-Rom for uneven times), flat where it turns round. A key
    may give its slope as a third element. With `period` it repeats."""
    times = [k[0] for k in keys]
    values = [np.asarray(k[1], float) for k in keys]
    slopes = [k[2] if len(k) > 2 else None for k in keys]
    if period:
        t = (t - times[0]) % period + times[0]
        times = [times[-1] - period] + times + [times[0] + period, times[1] + period]
        values = [values[-1]] + values + [values[0], values[1]]
        slopes = [slopes[-1]] + slopes + [slopes[0], slopes[1]]
    if t <= times[0]:
        return values[0].copy()
    if t >= times[-1]:
        return values[-1].copy()

    def slope(i):
        if slopes[i] is not None:
            return np.asarray(slopes[i], float)
        if i == 0 or i == len(times) - 1:
            return np.zeros_like(values[i])
        a, b = times[i] - times[i - 1], times[i + 1] - times[i]
        before, after = (values[i] - values[i - 1]) / a, (values[i + 1] - values[i]) / b
        s = (before * b + after * a) / (a + b)
        # No overshooting: never steeper than three times the flatter side.
        limit = 3 * np.minimum(abs(before), abs(after))
        return np.where(before * after <= 0, 0.0, np.clip(s, -limit, limit))

    i = max(j for j in range(len(times)) if times[j] <= t)
    span = times[i + 1] - times[i]
    s = (t - times[i]) / span
    return ((2 * s**3 - 3 * s**2 + 1) * values[i] + (s**3 - 2 * s**2 + s) * span * slope(i)
            + (3 * s**2 - 2 * s**3) * values[i + 1] + (s**3 - s**2) * span * slope(i + 1))


def turning(t, keys):
    """The same for rotations: (time, 3x3 matrix) keys."""
    quats = []
    for time, m in keys:
        q = quaternion(m)
        if quats and np.dot(q, quats[-1][1]) < 0:
            q = -q
        quats.append((time, q))
    return matrix(curve(t, quats))


def smooth(low, high, x):
    s = np.clip((np.asarray(x, float) - low) / (high - low), 0.0, 1.0)
    return s * s * (3 - 2 * s)


# --- poses ---------------------------------------------------------------------

class Pose:
    """World rotation (from rest) and position of every joint, computed parents
    first. Set the body with `turn`, then limbs with `reach` / `leg`."""

    def __init__(self, skeleton):
        self.s = skeleton
        self.turns = {n: np.eye(3) for n in skeleton.joints}
        self.shift = np.zeros(3)  # Of the hips.

    def turn(self, joint, x=0.0, y=0.0, z=0.0):
        self.turns[joint] = rot(x, y, z)
        return self

    def world(self, joint):
        """(rotation, position)"""
        parent = self.s.parent[joint]
        at = self.s.at[joint]
        if parent is None:
            return self.turns[joint], at + self.shift
        r, p = self.world(parent)
        return r @ self.turns[joint], p + r @ (at - self.s.at[parent])

    def set_world(self, joint, rotation):
        parent = self.s.parent[joint]
        base = self.world(parent)[0] if parent else np.eye(3)
        self.turns[joint] = base.T @ rotation

    def two_bones(self, upper, lower, end, target, towards):
        """Bends `upper` and `lower` so that `end` arrives at `target`, the
        middle joint pointing `towards`."""
        s = self.s
        a, b, c = s.at[upper], s.at[lower], s.at[end]
        la, lb = np.linalg.norm(b - a), np.linalg.norm(c - b)
        start = self.world(upper)[1]
        line = np.asarray(target, float) - start
        d = np.linalg.norm(line)
        direction = line / max(d, 1e-9)
        # Never quite straight: it eases into its longest reach.
        longest = (la + lb) * 0.997
        soft = longest * 0.97
        if d > soft:
            d = soft + (longest - soft) * (1 - math.exp(-(d - soft) / (longest - soft)))
        d = max(d, abs(la - lb) * 1.05 + 0.02)
        bend = unit(np.asarray(towards, float) - direction * np.dot(towards, direction))
        cosine = np.clip((la * la + d * d - lb * lb) / (2 * la * d), -1, 1)
        middle = start + direction * la * cosine + bend * la * math.sqrt(1 - cosine * cosine)
        end_at = start + direction * d
        hinge = np.cross(direction, bend)
        # At rest the hinge is what keeps the knee forwards, the elbow back.
        rest_bend = np.array([0, 0, 1.0]) if "thigh" in upper else np.array([0, 0, -1.0])
        rest_hinge = np.cross(unit(c - a), rest_bend)
        self.set_world(upper, frame(middle - start, hinge) @ frame(b - a, rest_hinge).T)
        self.set_world(lower, frame(end_at - middle, hinge) @ frame(c - b, rest_hinge).T)

    def leg(self, side, ankle, knee=(0, 0, 1), pitch=0.0, yaw=0.0, roll=0.0, toe=0.0):
        """`pitch` > 0 points the toes down; angles are in the world."""
        self.two_bones("thigh_" + side, "shin_" + side, "foot_" + side, ankle, knee)
        self.set_world("foot_" + side, rot(0, yaw, 0) @ rot(pitch, 0, roll))
        self.turn("toe_" + side, toe)

    def hold(self, side, fist, blade, edge, elbow=(0, -1, -0.4), space=None):
        """The fist at a place, a held stick pointing along `blade` with its
        edge towards `edge`; `elbow`: where the elbow points. In the axes of
        joint `space` (rest position of the joint = its rest place) or the
        world."""
        s = self.s
        fist, blade, edge, elbow = (np.asarray(v, float) for v in (fist, blade, edge, elbow))
        if space:
            r, p = self.world(space)
            fist = p + r @ (fist - s.at[space])
            blade, edge, elbow = r @ blade, r @ edge, r @ elbow
        y = unit(blade)
        z = unit(edge - y * np.dot(edge, y))
        held = np.stack([np.cross(y, z), y, z], 1)
        rotation = held @ s.axes("hand_" + side).T
        wrist = fist + rotation @ (s.at["wrist_" + side] - s.at["hand_" + side])
        self.two_bones("upper_arm_" + side, "forearm_" + side, "wrist_" + side, wrist, elbow)
        self.set_world("wrist_" + side, rotation)

    def baked(self):
        """{joint: (rotation from rest in the world, position)}"""
        out = {}
        for name in self.s.joints:
            parent = self.s.parent[name]
            if parent is None:
                out[name] = (self.turns[name], self.s.at[name] + self.shift)
            else:
                r, p = out[parent]
                out[name] = (r @ self.turns[name], p + r @ (self.s.at[name] - self.s.at[parent]))
        return out


# --- which joints move a point ---------------------------------------------------

def _along(p, joint, direction, reach):
    return float(smooth(-reach, reach, np.dot(p - joint, unit(direction))))


class Skin:
    """Weights by where a point is, for the kinds of parts there are."""

    def __init__(self, skeleton):
        self.s = skeleton
        self.at = skeleton.at

    def _chain(self, p, names, reach):
        out, rest = {}, 1.0
        for i in range(len(names) - 1, 0, -1):
            joint = self.at[names[i]]
            before = unit(joint - self.at[names[i - 1]])
            after = unit(self.at[names[i + 1]] - joint) if i + 1 < len(names) else before
            share = _along(p, joint, before + after, reach[i - 1])
            out[names[i]] = rest * share
            rest *= 1 - share
        out[names[0]] = rest
        return out

    def torso(self, p):
        y = p[1]
        out, rest = {}, 1.0
        for name, reach in (("neck", 0.03), ("chest", 0.06), ("spine_2", 0.055), ("spine_1", 0.05)):
            share = float(smooth(-reach, reach, y - self.at[name][1]))
            out[name] = rest * share
            rest *= 1 - share
        out["hips"] = rest
        side = "_l" if p[0] > 0 else "_r"
        # The shoulders follow the collar bones, the armpits the arms a little.
        x = abs(p[0])
        up = float(smooth(1.24, 1.40, y))
        shoulder = float(smooth(0.06, 0.17, x)) * up * 0.75
        arm = float(smooth(0.150, 0.235, x)) * up * 0.75
        for name in out:
            out[name] *= 1 - shoulder
        out["clavicle" + side] = shoulder * (1 - arm)
        out["upper_arm" + side] = shoulder * arm
        return out

    def cowl(self, p, most=0.85):
        """Cloth that lies over the shoulders gives way to the arms below it."""
        side = "_l" if p[0] > 0 else "_r"
        share = most * float(smooth(0.13, 0.28, abs(p[0])))
        out = {n: w * (1 - share) for n, w in self.torso(p).items()}
        out["upper_arm" + side] = out.get("upper_arm" + side, 0) + share
        return out

    def arm(self, p):
        side = "_l" if p[0] > 0 else "_r"
        names = [n + side for n in ("clavicle", "upper_arm", "forearm", "wrist")]
        joint = self.at[names[1]]
        out = self._chain(p, names[1:], (0.045, 0.028))
        # The shoulder: along the arm, so that its top stays with the body.
        share = float(smooth(-0.055, 0.075, np.dot(p - joint, unit(self.at[names[2]] - joint + np.array([0.12 if p[0] > 0 else -0.12, 0, 0])))))
        out = {n: w * share for n, w in out.items()}
        out[names[0]] = 1 - share
        return out

    def leg(self, p):
        side = "_l" if p[0] > 0 else "_r"
        names = [n + side for n in ("thigh", "shin", "foot")]
        out = self._chain(p, names, (0.06, 0.035))
        share = float(smooth(-0.075, 0.075, self.at[names[0]][1] - p[1]))
        out = {n: w * share for n, w in out.items()}
        out["hips"] = 1 - share
        return out

    def foot(self, p):
        side = "_l" if p[0] > 0 else "_r"
        toe = float(smooth(-0.03, 0.03, p[2] - self.at["toe" + side][2]))
        return {"foot" + side: 1 - toe, "toe" + side: toe}

    def skirt(self, p, top=1.0, stiff=0.075):
        """Cloth hanging from the waist: four hinges, front/back, left/right."""
        y = p[1]
        share = float(smooth(0.0, stiff * 2, top - y))
        left = float(smooth(-0.09, 0.09, p[0]))
        front = float(smooth(-0.13, 0.13, p[2]))
        out = {
            "skirt_f_l": share * left * front, "skirt_f_r": share * (1 - left) * front,
            "skirt_b_l": share * left * (1 - front), "skirt_b_r": share * (1 - left) * (1 - front),
        }
        if "skirt_low_f_l" in self.at:
            low = float(smooth(0.09, -0.09, y - self.at["skirt_low_f_l"][1]))
            for name in list(out):
                out[name.replace("skirt_", "skirt_low_")] = out[name] * low
                out[name] *= 1 - low
        for name, w in self.torso(p).items():
            out[name] = out.get(name, 0) + w * (1 - share)
        return out

    def cape(self, p):
        y = p[1]
        a = float(smooth(1.44, 1.32, y)) if y < 1.44 else 0.0
        b = float(smooth(-0.09, 0.09, self.at["cape_2"][1] - y))
        c = float(smooth(-0.09, 0.09, self.at["cape_3"][1] - y))
        return {"chest": 1 - a, "cape_1": a * (1 - b), "cape_2": a * b * (1 - c), "cape_3": a * b * c}

    def head(self, p):
        # The neck gives way below the jaw.
        up = float(smooth(1.47, 1.55, p[1] + 0.25 * max(0.0, p[2])))
        low = float(smooth(1.42, 1.475, p[1]))
        return {"head": up, "neck": (1 - up) * low, "chest": (1 - up) * (1 - low)}


def strongest(weights, count=4):
    best = sorted(((w, n) for n, w in weights.items() if w > 0.004), reverse=True)[:count]
    total = sum(w for w, _ in best)
    return {n: w / total for w, n in best}
