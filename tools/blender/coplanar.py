"""Faces that lie in the same plane and on each other: they flicker, because which of
them is nearer changes from pixel to pixel and from frame to frame. `kit.py` keeps the
pieces of a model apart with this, `check_overlaps.py` looks for what is left.
"""

import math

import numpy as np
from mathutils import Vector

# Closer than this, two faces flicker from about 40 m on (near plane 0.1 m, 32 bits).
CLOSE = 0.001
TURNED = 0.0015  # Radians between two planes that count as one.
SMALLEST = 0.0004  # Square metres of a triangle, and of an overlap of two of them.
NARROWEST = 0.005  # Metres. Pieces side by side overlap by a hair, which nobody sees.
FREE = 12.0  # Metres without anything before a face, in some direction: it can be seen.
# They are cut out along their picture or move in the wind.
SOFT = ("leaves", "needles", "plants", "garden", "turf", "net", "seaweed")


def facing(points):
    """Normals and areas of triangles, an array of n x 3 x 3."""
    across = np.cross(points[:, 1] - points[:, 0], points[:, 2] - points[:, 0])
    size = np.linalg.norm(across, axis=1)
    return across / np.maximum(size, 1e-12)[:, None], size / 2


def clip(a, b):
    """What two triangles (counter-clockwise, in the plane) have in common."""
    out = list(a)
    for i in range(3):
        p, q = b[i], b[(i + 1) % 3]
        side = [(q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0]) for r in out]
        new = []
        for k, r in enumerate(out):
            if (side[k] >= 0) != (side[k - 1] >= 0):
                new.append(out[k - 1] + (r - out[k - 1]) * (side[k - 1] / (side[k - 1] - side[k])))
            if side[k] >= 0:
                new.append(r)
        out = new
        if len(out) < 3:
            return None, 0.0
    out = np.array(out)
    x, y = (out - out[0]).T
    return out, 0.5 * abs(np.sum(x * np.roll(y, -1) - y * np.roll(x, -1)))


def _pairs(points_a, normals_a, points_b, normals_b):
    """Triangles that may share a plane."""
    low = np.maximum(points_a.min((0, 1)), points_b.min((0, 1)))
    high = np.minimum(points_a.max((0, 1)), points_b.max((0, 1)))
    middle = (low + high) / 2
    da = ((points_a[:, 0] - middle) * normals_a).sum(1)
    db = ((points_b[:, 0] - middle) * normals_b).sum(1)
    order = np.argsort(db)
    db = db[order]
    # Planes that are turned a little against each other are farther apart out there.
    slack = CLOSE + TURNED * np.linalg.norm(high - low) / 2
    first, last = np.searchsorted(db, da - slack), np.searchsorted(db, da + slack)
    low_b, high_b = points_b[order].min(1), points_b[order].max(1)
    for i in np.flatnonzero(first < last):
        some = slice(first[i], last[i])
        near = normals_b[order[some]] @ normals_a[i] > 1 - TURNED**2 / 2
        near &= (low_b[some] <= points_a[i].max(0) + CLOSE).all(1) & (high_b[some] >= points_a[i].min(0) - CLOSE).all(1)
        for j in order[some][near]:
            yield i, j


def shared(points_a, normals_a, points_b=None, normals_b=None):
    """Yields (i, j, area, corners of what they share) for triangles in one plane. With
    one set of triangles each pair comes once."""
    alone = points_b is None
    if alone:
        points_b, normals_b = points_a, normals_a
    if not len(points_a) or not len(points_b):
        return
    for i, j in _pairs(points_a, normals_a, points_b, normals_b):
        if alone and j <= i:
            continue
        n, origin = normals_a[i], points_a[i][0]
        x = np.cross(n, [0, 1, 0] if abs(n[1]) < 0.9 else [1, 0, 0])
        x /= np.linalg.norm(x)
        flat = np.array([x, np.cross(n, x)])
        common, area = clip((points_a[i] - origin) @ flat.T, (points_b[j] - origin) @ flat.T)
        if common is None or area < SMALLEST:
            continue
        long = max(np.linalg.norm(p - q) for p in common for q in common)
        corners = origin + common @ flat
        if area < NARROWEST * long or abs((corners.mean(0) - points_b[j][0]) @ normals_b[j]) > CLOSE:
            continue
        yield i, j, area, corners


def look(points, uvs, colors, at):
    """Place in the picture and colour of a triangle at a point of its plane."""
    m = np.array([points[1] - points[0], points[2] - points[0]]).T
    u, v = np.linalg.lstsq(m, at - points[0], rcond=None)[0]
    weights = np.array([1 - u - v, u, v])
    return weights @ np.asarray(uvs), weights @ np.asarray(colors)


def same_look(a, b):
    """Of two results of `look` with the same material: whether nobody could tell."""
    return np.abs((a[0] - b[0] + 0.5) % 1 - 0.5).max() < 0.01 and np.abs(a[1] - b[1]).max() < 0.02


def floor(low):
    """Where the ground is at a model whose lowest point this is: buildings have
    foundations below it, boats and rocks float or stand in water."""
    return 0.0 if low < -1 else min(low, 0.0)


def _directions(count=40):
    for i in range(count):
        z = (i + 0.5) / count
        a = i * 2.399963
        yield Vector((math.sqrt(1 - z * z) * math.cos(a), math.sqrt(1 - z * z) * math.sin(a), z))


DIRECTIONS = list(_directions())


def in_sight(corners, normal, up, floor, blocked):
    """Which share of the corners and the middle of an overlap can be seen from outside.
    `up`: which axis; there is ground at the height `floor`. `blocked(start, direction)`:
    whether there is something else within FREE metres."""
    middle = corners.mean(0)
    frame = Vector(normal).to_track_quat("Z", "Y")
    ways = [frame @ d for d in DIRECTIONS]
    seen = 0
    for spot in [middle, *(middle + 0.8 * (corners - middle))]:
        start = Vector(spot + normal * 2 * CLOSE)
        seen += start[up] > floor and any(start[up] + FREE * d[up] > floor and not blocked(start, d) for d in ways)
    return seen / (len(corners) + 1)
