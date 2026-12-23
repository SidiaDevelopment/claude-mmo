"""Shapes for the animals: a soft body from blended primitives, fur tufts,
small hard parts, skin weights and texture coordinates.

Everything here uses the GAME's axes: metres, X to the animal's left, Y up,
the animal looks along +Z, origin on the ground. Only `rig.py` turns the
result into Blender's axes.

The body is a distance field (many capsules and ellipsoids that melt into each
other). It gives the surface, smooth normals however few triangles are left,
contact shading, and the skin weights: every primitive belongs to a joint.
"""

import math

import bmesh
import bpy
import numpy as np


def unit(v):
    v = np.asarray(v, float)
    return v / np.maximum(np.linalg.norm(v, axis=-1, keepdims=True), 1e-9)


# --- the body ------------------------------------------------------------------

class Body:
    """Primitives are blended in the order they are added; `k` is how softly
    (metres). Primitives beside the middle are mirrored: give the left one."""

    def __init__(self):
        self.parts = []  # (joint, function, k)

    def _add(self, joint, make, k, middle):
        if middle:
            self.parts.append((joint, make(1.0), k))
        else:
            self.parts.append((joint, make(1.0), k))
            self.parts.append((joint[:-2] + "_r" if joint.endswith("_l") else joint, make(-1.0), k))

    def limb(self, joint, a, b, ra, rb, k=0.04, wide=1.0):
        """A capsule from a to b with radii ra, rb; `wide` stretches it in X."""
        a, b = np.array(a, float), np.array(b, float)
        middle = abs(a[0]) < 1e-6 and abs(b[0]) < 1e-6

        def make(side):
            s = np.array([side, 1, 1])
            p0, d = a * s, (b - a) * s

            def f(p):
                h = np.clip(((p - p0) @ d) / max(d @ d, 1e-9), 0, 1)
                off = p - p0 - h[..., None] * d
                off = off / np.array([wide, 1, 1])
                return (np.linalg.norm(off, axis=-1) - (ra + (rb - ra) * h)) * min(1.0, wide)

            return f

        self._add(joint, make, k, middle)

    def ball(self, joint, c, r, k=0.04, pitch=0.0, roll=0.0):
        """An ellipsoid; pitch (degrees) lowers its front, roll leans it out."""
        c, r = np.array(c, float), np.array(r, float)
        middle = abs(c[0]) < 1e-6

        def make(side):
            m = turn(pitch, 0, roll * side)

            def f(p):
                q = (p - c * np.array([side, 1, 1])) @ m
                k0 = np.linalg.norm(q / r, axis=-1)
                k1 = np.linalg.norm(q / r**2, axis=-1)
                return k0 * (k0 - 1) / np.maximum(k1, 1e-6)

            return f

        self._add(joint, make, k, middle)

    def distance(self, p):
        p = np.asarray(p, float)
        d = None
        for _, f, k in self.parts:
            e = f(p)
            if d is None:
                d = e
            else:
                h = np.maximum(k - np.abs(d - e), 0) / k
                d = np.minimum(d, e) - h * h * k * 0.25
        return d

    def normal(self, p, eps=0.004):
        g = np.stack([self.distance(p + eps * e) - self.distance(p - eps * e) for e in np.eye(3)], -1)
        return unit(g)

    def onto(self, p, steps=4):
        """Moves points onto the surface."""
        p = np.array(p, float)
        for _ in range(steps):
            p -= np.clip(self.distance(p), -0.02, 0.02)[..., None] * self.normal(p)
        return p

    def open_sky(self, p, n):
        """0..1: how little of the body is close in front of the surface."""
        shade = np.zeros(len(p))
        for reach, weight in ((0.02, 0.2), (0.05, 0.3), (0.11, 0.3), (0.2, 0.2)):
            free = self.distance(p + n * reach) / reach
            shade += weight * np.clip(free, 0, 1)
        return shade

    def surface(self, cell, bounds=((-0.45, -0.05, -1.0), (0.45, 1.2, 1.0))):
        """The whole surface as quads ("surface nets"); the body has to be within `bounds`."""
        import openvdb

        lo, hi = np.array(bounds[0]), np.array(bounds[1])
        n = np.ceil((hi - lo) / cell).astype(int)
        axes = [lo[i] + cell * np.arange(n[i]) for i in range(3)]
        field = np.empty(n, np.float32)
        for i in range(0, n[0], 16):  # In slices, to save memory.
            grid = np.stack(np.meshgrid(axes[0][i : i + 16], axes[1], axes[2], indexing="ij"), -1)
            field[i : i + 16] = self.distance(grid)
        vdb = openvdb.FloatGrid(1.0)
        vdb.copyFromArray(np.clip(field, -1, 1))
        points, tris, quads = vdb.convertToPolygons(0.0, 0.0)
        faces = [tuple(int(i) for i in q[::-1]) for q in quads] + [tuple(int(i) for i in t[::-1]) for t in tris]
        return points * cell + lo, faces

    def weights(self, p, joints, softness):
        """Share of every joint in points p: [point, joint]."""
        near = np.full((len(p), len(joints)), 9.0)
        for joint, f, _ in self.parts:
            j = joints.index(joint)
            near[:, j] = np.minimum(near[:, j], f(p))
        best = near.min(1, keepdims=True)
        w = np.exp(-np.minimum((near - best) / softness, 50.0))
        for j, name in enumerate(joints):  # A leg never moves the other side.
            side = {"_l": 1, "_r": -1}.get(name[-2:])
            if side:
                w[:, j] *= np.clip(0.5 + p[:, 0] * side / 0.03, 0, 1)
        return w / w.sum(1, keepdims=True)


def turn(pitch=0.0, yaw=0.0, roll=0.0):
    """Rotation matrix, degrees. Pitch lowers the front, yaw turns to the
    left, roll tips to the animal's right (roll, then pitch, then yaw)."""
    a, b, c = (math.radians(v) for v in (pitch, yaw, roll))
    x = np.array([[1, 0, 0], [0, math.cos(a), -math.sin(a)], [0, math.sin(a), math.cos(a)]])
    y = np.array([[math.cos(b), 0, math.sin(b)], [0, 1, 0], [-math.sin(b), 0, math.cos(b)]])
    z = np.array([[math.cos(c), -math.sin(c), 0], [math.sin(c), math.cos(c), 0], [0, 0, 1]])
    return y @ x @ z


# --- the finished mesh ---------------------------------------------------------

class Mesh:
    """Collects all parts. Per vertex: place, normal, weights, `tip` (0 at the
    root of a tuft, 1 at its end). Per face: what it is made of."""

    def __init__(self, joints):
        self.joints = joints
        self.p, self.n, self.w, self.tip = [], [], [], []
        self.faces, self.kinds = [], []
        self.locks = []  # Of every tuft: root, direction, normal, length, width.

    def add(self, p, faces, weights, kind, normals=None, tip=None):
        """weights: a joint's name or an array [point, joint]."""
        p = np.asarray(p, float)
        start = len(self.p)
        if isinstance(weights, str):
            weights = np.tile(np.eye(len(self.joints))[self.joints.index(weights)], (len(p), 1))
        if normals is None:
            normals = np.zeros_like(p)
            for f in faces:
                for a in range(1, len(f) - 1):
                    i = [f[0], f[a], f[a + 1]]
                    c = np.cross(p[i[1]] - p[i[0]], p[i[2]] - p[i[0]])
                    normals[i] += c
            normals = unit(normals)
        self.p += list(p)
        self.n += list(normals)
        self.w += list(weights)
        self.tip += list(np.zeros(len(p)) if tip is None else tip)
        faces = [f for f in faces if len({tuple(p[i].round(5)) for i in f}) == len(f)]
        self.faces += [tuple(start + i for i in f) for f in faces]
        self.kinds += [kind] * len(faces)

    def pair(self, p, faces, joint, kind, normals=None):
        """A part on the left and its mirror image on the right."""
        p = np.asarray(p, float)
        self.add(p, faces, joint, kind, normals)
        m = np.array([-1, 1, 1])
        other = joint[:-2] + "_r" if joint.endswith("_l") else joint
        self.add(p * m, [f[::-1] for f in faces], other, kind, None if normals is None else normals * m)

    def arrays(self):
        p = np.array(self.p)
        p[:, 1] = np.maximum(p[:, 1], 0)  # Stands on the ground, not in it.
        return p, unit(np.array(self.n)), np.array(self.w), np.array(self.tip)


def body_mesh(mesh, body, triangles, cell=0.009, softness=0.02, fine=None, smooth=6, kind=lambda p, n: "fur", **more):
    """Adds the body, reduced to `triangles`. fine(p) -> 0..1: where triangles
    are to be kept."""
    p, faces = body.surface(cell, **more)
    data = bpy.data.meshes.new("body")
    data.from_pydata([tuple(v) for v in p], [], faces)
    o = bpy.data.objects.new("body", data)
    bpy.context.scene.collection.objects.link(o)
    bpy.context.view_layer.objects.active = o
    tri = o.modifiers.new("t", "TRIANGULATE")
    tri.quad_method = "SHORTEST_DIAGONAL"
    less = o.modifiers.new("d", "DECIMATE")
    count = sum(len(f) - 2 for f in faces)
    less.ratio = triangles / count
    less.use_symmetry = True
    less.symmetry_axis = "X"
    if fine is not None:
        group = o.vertex_groups.new(name="fine")
        for i, value in enumerate(fine(p)):
            group.add([i], float(1.0 - value), "REPLACE")
        less.vertex_group = "fine"
        less.vertex_group_factor = 1.0
    done = o.evaluated_get(bpy.context.evaluated_depsgraph_get()).to_mesh()
    bm = bmesh.new()
    bm.from_mesh(done)
    bmesh.ops.triangulate(bm, faces=bm.faces)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    bm.verts.ensure_lookup_table()
    p = np.array([v.co for v in bm.verts])
    faces = [tuple(v.index for v in f.verts) for f in bm.faces]
    around = [[e.other_vert(v).index for e in v.link_edges] for v in bm.verts]
    bm.free()
    bpy.data.objects.remove(o)
    p = body.onto(p, 3)
    w = body.weights(p, mesh.joints, softness)
    for _ in range(smooth):
        w = 0.5 * w + 0.5 * np.array([w[a].mean(0) for a in around])
    n = body.normal(p)
    mesh.add(p, faces, w, "fur", n)
    faces = list(mesh.faces)
    centres = np.array([p[list(f)].mean(0) for f in faces])
    kinds = kind(centres, body.normal(centres))
    if not isinstance(kinds, str):
        mesh.kinds[-len(faces):] = list(kinds)


def tuft(mesh, body, at, flow, length, width, lift, softness=0.02, thick=0.35, sink=0.012, curl=0.0, weights=None):
    """A flat, pointed lock of fur that grows from the surface near `at`
    towards `flow` and stands off it by `lift` degrees."""
    root = body.onto(np.array([at], float))[0]
    n = body.normal(root[None])[0]
    d = unit(np.asarray(flow, float) - n * (np.asarray(flow, float) @ n))
    side = unit(np.cross(n, d))
    a = math.radians(lift)
    d1 = d * math.cos(a) + n * math.sin(a)
    a2 = math.radians(lift + curl)
    d2 = d * math.cos(a2) + n * math.sin(a2)
    n1 = unit(np.cross(d1, side))
    base = root - n * sink
    mid = base + d1 * length * 0.5
    tip = mid + d2 * length * 0.5
    h = width * thick
    p = [base - side * width * 0.42, base + n1 * h * 0.8, base + side * width * 0.42,
         mid - side * width * 0.46, mid + n1 * h, mid + side * width * 0.46, tip]
    up = [(0, 1, 4, 3), (1, 2, 5, 4), (3, 4, 6), (4, 5, 6)]
    down = [(2, 0, 3, 5), (5, 3, 6)]
    if np.dot(np.cross(p[1] - p[0], p[4] - p[0]), n1) < 0:
        up, down = [f[::-1] for f in up], [f[::-1] for f in down]
    mesh.locks.append((base, unit(tip - base), n1, length, width))
    w = body.weights(root[None], mesh.joints, softness)[0] if weights is None else weights
    w = np.tile(w, (7, 1))
    s = 0.55 * side
    soft = [n - s, n, n + s, n - s, n, n + s, n + 0.3 * d]
    t = [0, 0, 0, 0.5, 0.5, 0.5, 1]
    mesh.add(p, up, w, "tuft", unit(np.array(soft)), t)
    # The underside is dark: hardly any light gets there.
    mesh.add(p, down, w, "under", unit(np.array(soft) * 0.4 - n * 0.6), t)


def locks(mesh, body, places, flow, rng, length, width, lift, jitter=0.25, mirror=True, **more):
    """Tufts at many places; those beside the middle are mirrored."""
    for c in places:
        c = np.asarray(c, float)
        l = length * (1 + rng.uniform(-jitter, jitter))
        b = width * (1 + rng.uniform(-jitter, jitter))
        a = lift + rng.uniform(-6, 6)
        f = np.asarray(flow(c) if callable(flow) else flow, float) + rng.normal(0, 0.10, 3)
        tuft(mesh, body, c, f, l, b, a, **more)
        if mirror and abs(c[0]) > 0.012:
            m = np.array([-1, 1, 1])
            tuft(mesh, body, c * m, f * m, l, b, a, **more)


# --- small parts ---------------------------------------------------------------

def horn(points, radii, sides=6, flat=1.0):
    """A bent cone along points; the last radius may be 0."""
    points = [np.array(q, float) for q in points]
    p, faces = [], []
    for i, (c, r) in enumerate(zip(points, radii)):
        d = unit(points[min(i + 1, len(points) - 1)] - points[max(i - 1, 0)])
        x = unit(np.cross(d, [0.0, 0.31, 0.95]) if abs(d[0]) < 0.9 else np.cross(d, [0, 1.0, 0]))
        y = np.cross(d, x)
        if r <= 0:
            p.append(c)
        else:
            for s in range(sides):
                t = 2 * math.pi * s / sides
                p.append(c + r * (x * math.cos(t) * flat + y * math.sin(t)))
    for i in range(len(points) - 1):
        a, b = i * sides, (i + 1) * sides
        for s in range(sides):
            t = (s + 1) % sides
            if radii[i + 1] <= 0:
                faces.append((a + s, a + t, b))
            else:
                faces.append((a + s, a + t, b + t, b + s))
    faces.append(tuple(range(sides - 1, -1, -1)))
    if radii[-1] > 0:
        faces.append(tuple(range((len(points) - 1) * sides, len(points) * sides)))
    return np.array(p), faces


def ball(c, r, rows=5, sides=8, m=np.eye(3)):
    p, faces = [np.array([0, 1.0, 0])], []
    for i in range(1, rows):
        a = math.pi * i / rows
        for s in range(sides):
            t = 2 * math.pi * s / sides
            p.append(np.array([math.sin(a) * math.sin(t), math.cos(a), math.sin(a) * math.cos(t)]))
    p.append(np.array([0, -1.0, 0]))
    for s in range(sides):
        t = (s + 1) % sides
        faces.append((0, 1 + s, 1 + t))
        for i in range(rows - 2):
            a, b = 1 + i * sides, 1 + (i + 1) * sides
            faces.append((a + s, b + s, b + t, a + t))
        a = 1 + (rows - 2) * sides
        faces.append((a + s, len(p) - 1, a + t))
    p = np.array(p)
    r = np.asarray(r, float)
    return np.asarray(c) + (p * r) @ m.T, faces, unit(p / r) @ m.T


def ear(base, height, width, lean_out, lean_back, turn_out, cup=0.35, blunt=0.0):
    """A cupped ear: outside and inside. Returns points, outer faces, inner
    faces. It opens to the front, turned outwards by `turn_out` degrees."""
    rows = [(0.0, 0.86), (0.35, 1.0), (0.70, 0.62 + 0.25 * blunt), (1.0, 0.0)]
    p, outer, inner = [], [], []
    for t, w in rows:
        if w == 0:
            p.append((0, height, 0))
            continue
        h = width * 0.5 * w
        deep = width * cup * w
        p += [(h, t * height, 0), (0, t * height, -deep), (-h, t * height, 0),  # Outside.
              (0, t * height, -deep * 0.62)]  # Inside, middle.
    for i in range(len(rows) - 1):
        a, b = 4 * i, 4 * (i + 1)
        if rows[i + 1][1] == 0:
            outer += [(a, a + 1, b), (a + 1, a + 2, b)]
            inner += [(a + 2, a + 3, b), (a + 3, a, b)]
        else:
            outer += [(a, a + 1, b + 1, b), (a + 1, a + 2, b + 2, b + 1)]
            inner += [(a + 2, a + 3, b + 3, b + 2), (a + 3, a, b, b + 3)]
    m = turn(0, turn_out, 0) @ turn(-lean_back, 0, 0)
    m = turn(0, 0, -lean_out) @ m
    return np.asarray(base) + np.array(p, float) @ m.T, outer, inner


# --- texture coordinates -------------------------------------------------------

def unwrap(p, faces, size, margin=0.004):
    """UVs per face corner, not overlapping. size: per face, how much more (or
    less) room in the texture it gets."""
    data = bpy.data.meshes.new("uv")
    data.from_pydata([tuple(v) for v in p], [], faces)
    data.uv_layers.new(name="UVMap")
    o = bpy.data.objects.new("uv", data)
    bpy.context.scene.collection.objects.link(o)
    bpy.context.view_layer.objects.active = o
    o.select_set(True)
    bpy.ops.object.mode_set(mode="EDIT")
    bpy.ops.mesh.select_all(action="SELECT")
    bpy.ops.uv.smart_project(angle_limit=math.radians(62), island_margin=0.0, area_weight=0.3)
    # Room by importance: scale each island, then pack again.
    bm = bmesh.from_edit_mesh(data)
    layer = bm.loops.layers.uv.verify()
    bm.faces.ensure_lookup_table()
    seen = [False] * len(bm.faces)
    for first in bm.faces:
        if seen[first.index]:
            continue
        island, pending = [], [first]
        seen[first.index] = True
        while pending:
            f = pending.pop()
            island.append(f)
            for loop in f.loops:
                for other in loop.edge.link_loops:
                    g = other.face
                    if seen[g.index]:
                        continue
                    a, b = loop[layer].uv, loop.link_loop_next[layer].uv
                    c, d = other.link_loop_next[layer].uv, other[layer].uv
                    if (a - c).length < 1e-5 and (b - d).length < 1e-5:
                        seen[g.index] = True
                        pending.append(g)
        s = float(np.mean([size[f.index] for f in island]))
        for f in island:
            for loop in f.loops:
                loop[layer].uv *= s
    bmesh.update_edit_mesh(data)
    bpy.ops.mesh.select_all(action="SELECT")
    bpy.ops.uv.select_all(action="SELECT")
    bpy.ops.uv.pack_islands(rotate=True, scale=True, margin_method="FRACTION", margin=margin)
    bpy.ops.object.mode_set(mode="OBJECT")
    uv = np.zeros(len(data.loops) * 2)
    data.uv_layers[0].data.foreach_get("uv", uv)
    uv = uv.reshape(-1, 2)
    out = [uv[f.loop_start : f.loop_start + f.loop_total].copy() for f in data.polygons]
    bpy.data.objects.remove(o)
    return out
