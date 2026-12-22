"""Trees, rocks, bushes, grass and flowers."""

import math

import bmesh
from mathutils import Matrix, Vector

from kit import Model, move, turn

GOLDEN = 2.399963
UP = Vector((0, 0, 1))


# --- leaves ------------------------------------------------------------------

def crown(m, lobes, size, density, tint=(1.0, 1.0, 1.0), low=0.74):
    """Leaf masses: closed dark cores with cards of leaves around them.

    lobes: (centre, radius); size: width of a card; density: cards per square
    metre of lobe surface; low: brightness at the very bottom."""
    lobes = [(Vector(c), r) for c, r in lobes]
    bottom = min(c.z - r for c, r in lobes)
    top = max(c.z + r for c, r in lobes)
    weight = sum(r**3 for _, r in lobes)
    middle = sum((c * r**3 for c, r in lobes), Vector()) / weight
    middle.z -= (top - bottom) * 0.12

    def light(p):
        t = min(max((p.z - bottom) / (top - bottom), 0), 1)
        out = min((p - middle).length / ((top - bottom) * 0.55), 1)
        f = low + (1 - low) * (0.75 * t + 0.25 * t * out)
        return (f * (0.90 + 0.10 * t) * tint[0], f * tint[1], f * (1.0 - 0.10 * t) * tint[2])

    def core_light(p):
        return tuple(c * 0.72 for c in light(p))

    outward = lambda p: (p - middle).normalized() + UP * 0.55
    for center, radius in lobes:
        # The core shows the closed quarter of the picture.
        bm = bmesh.new()
        bmesh.ops.create_icosphere(bm, subdivisions=2 if radius > 1.2 else 1, radius=radius * 0.90)
        for v in bm.verts:
            v.co *= 1 + m.random.uniform(-0.07, 0.07)
        bm.verts.index_update()
        points = [v.co.copy() for v in bm.verts]
        faces, uvs = [], []
        for f in bm.faces:
            axis = max(range(3), key=lambda i: abs(f.normal[i]))
            a, b = [i for i in range(3) if i != axis]
            faces.append([v.index for v in f.verts])
            uvs += [(0.75 + v.co[a] / radius * 0.22, 0.25 + v.co[b] / radius * 0.22) for v in f.verts]
        bm.free()
        m.mesh(points, faces, "leaves", uvs=uvs, place=move(*center), normals=outward, shade=core_light, corner=False,
               vary=0.0)
        count = max(6, round(4 * math.pi * radius**2 * density))
        for i in range(count):
            z = 1 - 2 * (i + 0.5) / count
            a = i * GOLDEN + m.random.uniform(-0.25, 0.25)
            d = Vector((math.cos(a) * math.sqrt(1 - z * z), math.sin(a) * math.sqrt(1 - z * z), z))
            at = center + d * radius * m.random.uniform(0.90, 1.02)
            if d.z < -0.75 or any((at - c).length < r * 0.86 for c, r in lobes if c is not center):
                continue
            lean = Vector([m.random.uniform(-0.38, 0.38) for _ in range(3)])
            n = (d + lean).normalized()
            side = n.cross(Vector([m.random.gauss(0, 1) for _ in range(3)])).normalized()
            rise = n.cross(side)
            half = size * 0.5 * m.random.uniform(0.85, 1.15)
            quarter = m.random.randrange(3)
            u, v = 0.5 * (quarter % 2), 0.5 * (quarter // 2)
            inset = 0.004
            corners = [at - side * half - rise * half, at + side * half - rise * half,
                       at + side * half + rise * half, at - side * half + rise * half]
            b = m.random.uniform(0.86, 1.0)
            m.card("leaves", (b, b, b * 0.97), corners, (u + inset, v + inset, u + 0.5 - inset, v + 0.5 - inset),
                   normals=outward, shade=light)


def bark_light(height, low=0.72):
    def light(p):
        f = low + (1 - low) * min(max(p.z / height, 0), 1)
        return (f, f, f)
    return light


def tree():
    """The common tree: 5 m, trunk 0.24 m thick (radius) like the old one."""
    m = Model("tree", 7)
    trunk = [(0, 0, 0), (0.01, 0, 0.16), (0.04, 0.02, 0.6), (0.02, 0.05, 1.2), (-0.05, 0.02, 1.9), (0.0, 0.0, 2.7)]
    flare = lambda i, k: 1 + ((0.35 if k % 2 else -0.05) if i == 0 else 0)
    m.tube(trunk, [0.30, 0.225, 0.18, 0.155, 0.13, 0.08], "bark", sides=8, wobble=flare, caps=(False, False),
           across=1, scale=1.5)
    for a, b, r in [((0.0, 0.05, 1.35), (0.75, -0.25, 2.25), 0.07), ((-0.03, 0.03, 1.55), (-0.75, 0.10, 2.4), 0.07),
                    ((0.0, 0.0, 1.8), (0.1, 0.7, 2.6), 0.06)]:
        middle = (Vector(a) + Vector(b)) / 2 - UP * 0.10
        m.tube([a, middle, b], [r * 1.2, r, r * 0.7], "bark", sides=5, caps=(False, False), across=1, corner=False)
    crown(m, [((0.0, 0.0, 3.60), 1.05), ((0.72, -0.30, 2.75), 0.78), ((-0.72, -0.10, 2.90), 0.80),
              ((0.10, 0.72, 2.80), 0.76), ((-0.12, -0.72, 2.62), 0.62)], 1.10, 3.6)
    return m




def tree_conifer():
    """A fir, 6 m."""
    m = Model("tree_conifer", 11)
    m.tube([(0, 0, 0), (0, 0, 0.2), (0, 0, 1.4), (0, 0, 5.2)], [0.32, 0.22, 0.17, 0.03], "bark", sides=8,
           wobble=lambda i, k: 1 + ((0.3 if k % 2 else -0.05) if i == 0 else 0), caps=(False, False), across=1,
           scale=1.5)
    tiers, sides = 8, 14
    for tier in range(tiers):
        t = tier / (tiers - 1)
        top = 2.0 + 4.0 * t**0.92
        drop = 1.45 - 0.55 * t
        reach = 1.72 * (1 - t) ** 0.85 + 0.36
        rings = ((0.03, 0.0, 0.03), (0.55, 0.42, 0.50), (1.0, 1.0, 0.985))
        points, faces, uvs = [], [], []
        turned = m.random.random() * 6.28
        spikes = [m.random.uniform(-0.13, 0.13) + (0.07 if k % 2 else -0.07) for k in range(sides)]
        for share, down, _ in rings:
            for k in range(sides):
                a = turned + 2 * math.pi * k / sides
                r = reach * share * (1 + spikes[k] * share)
                z = top - drop * down - spikes[k] * 0.5 * share * reach * 0.6
                points.append((math.cos(a) * r, math.sin(a) * r, min(z, 6.0)))
        repeat = max(1, round(reach * 2.0))
        for i in range(2):
            for k in range(sides):
                j = (k + 1) % sides
                faces.append((i * sides + k, (i + 1) * sides + k, (i + 1) * sides + j, i * sides + j))
                for kk, ii in ((k, i), (k, i + 1), (k + 1, i + 1), (k + 1, i)):
                    uvs.append((kk / sides * repeat + tier * 0.37, 1 - rings[ii][2]))

        def light(p, top=top, drop=drop, reach=reach, t=t):
            out = min(math.hypot(p.x, p.y) / reach, 1)
            f = (0.50 + 0.50 * out) * (0.78 + 0.22 * t)
            return (f, f, f)
        normal = lambda p, z=top - drop: Vector((p.x, p.y, 0)).normalized() * 0.8 + UP * 0.65
        m.mesh(points, faces, "needles", uvs=uvs, normals=normal, shade=light, corner=False)
        back = [f[::-1] for f in faces]
        back_uvs = [uv for f in range(len(faces)) for uv in uvs[f * 4 : f * 4 + 4][::-1]]
        m.mesh(points, back, "needles", uvs=back_uvs, normals=lambda p: Vector((p.x, p.y, -0.6 * math.hypot(p.x, p.y) - 0.01)),
               shade=lambda p, l=light: tuple(c * 0.5 for c in l(p)), corner=False)
    return m


def oak_trunk(m):
    sides = 16
    roots = [1.0 if k % 4 == 0 else 0.52 if k % 4 == 2 else 0.70 for k in range(sides)]
    heights = [0.0, 0.18, 0.5, 1.0, 1.8, 2.7, 3.4]
    radii = [1.20, 0.98, 0.80, 0.70, 0.62, 0.58, 0.44]
    keep = [1.0, 0.8, 0.45, 0.22, 0.12, 0.08, 0.05]

    def ribs(i, k):
        return 1 - keep[i] * (1 - roots[k])
    path = [(0, 0, 0), (0, 0, 0.18), (0.0, 0.0, 0.5), (0.03, 0.02, 1.0), (0.06, 0.03, 1.8), (0.0, 0.0, 2.7),
            (-0.05, 0.0, 3.4)]
    assert [p[2] for p in path] == heights
    m.tube(path, radii, "bark", sides=sides, wobble=ribs, caps=(False, False), across=3, scale=1.6)
    for a, b, r in [((0.1, 0.0, 2.2), (1.6, -0.5, 3.7), 0.24), ((-0.1, 0.0, 2.3), (-1.5, -0.4, 3.8), 0.24),
                    ((0.0, 0.1, 2.4), (0.3, 1.5, 3.8), 0.22), ((0.0, -0.1, 2.6), (-0.1, -1.4, 3.9), 0.20)]:
        middle = (Vector(a) + Vector(b)) / 2 - UP * 0.18
        m.tube([a, middle, b], [r * 1.35, r, r * 0.6], "bark", sides=7, caps=(False, False), across=1, scale=1.6)
    # A knothole.
    m.blob("wood", 0x2A1B10, (0.13, 0.05, 0.19), move(0.10, -0.62, 1.45), detail=1, corner=False)


def oak_crown(m):
    crown(m, [((0.0, 0.0, 4.72), 1.32), ((1.45, -0.55, 3.95), 1.12), ((-1.40, -0.60, 4.05), 1.12),
              ((0.55, 1.42, 4.00), 1.10), ((-0.95, 1.15, 4.15), 0.98), ((0.05, -1.55, 3.90), 1.02)], 1.45, 2.3,
          tint=(0.98, 0.97, 0.88))


def tree_oak():
    m = Model("tree_oak", 13)
    oak_trunk(m)
    oak_crown(m)
    return m


def tree_oak_trunk():
    m = Model("tree_oak_trunk", 13)
    oak_trunk(m)
    return m


def tree_oak_crown():
    m = Model("tree_oak_crown", 13)
    m.floats = True
    oak_crown(m)
    return m


# --- rocks -------------------------------------------------------------------

def boulder(m, radii, place, cuts=20, tilt=(0, 0, 0), sink=0.35, bevel=0.05, color=0x9A958C, spread=(0.80, 1.0)):
    """A block split along planes; `sink` is the part of its height below the
    ground."""
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=2.4)
    for i in range(cuts):
        z = 1 - 2 * (i + 0.5) / cuts
        a = i * GOLDEN + m.random.uniform(-0.5, 0.5)
        n = Vector((math.cos(a) * math.sqrt(1 - z * z), math.sin(a) * math.sqrt(1 - z * z), z + m.random.uniform(-0.2, 0.2)))
        cut(bm, n.normalized() * m.random.uniform(*spread), n.normalized())
    shape = turn(*tilt) @ Matrix.Diagonal((*radii, 1))
    bmesh.ops.transform(bm, matrix=shape, verts=bm.verts)
    low = min(v.co.z for v in bm.verts)
    high = max(v.co.z for v in bm.verts)
    ground = low + (high - low) * sink
    bmesh.ops.translate(bm, vec=(0, 0, -ground), verts=bm.verts)
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=bevel * 2.5)
    bmesh.ops.dissolve_degenerate(bm, edges=bm.edges, dist=0.001)
    bmesh.ops.bevel(bm, geom=list(bm.edges), offset=bevel, segments=1, affect="EDGES", profile=0.5)
    cut(bm, Vector(), Vector((0, 0, -1)))
    bmesh.ops.triangulate(bm, faces=[f for f in bm.faces if len(f.verts) > 4])
    height = high - ground
    base = (m.at @ place).translation.z

    def light(p):
        t = min(max((p.z - base) / height, 0), 1)
        moss = max(0.0, t - 0.55) * 1.3 + max(0.0, 0.18 - t) * 1.6
        f = 0.80 + 0.20 * t
        return (f * (1 - 0.30 * moss), f, f * (1 - 0.42 * moss))
    m.bmesh(bm, "rock", color, place=place, shade=light, soft=28.0)


def cut(bm, point, normal):
    """Removes what lies beyond the plane and closes the hole."""
    result = bmesh.ops.bisect_plane(bm, geom=list(bm.verts) + list(bm.edges) + list(bm.faces), plane_co=point,
                                    plane_no=normal, clear_outer=True)
    edges = [e for e in result["geom_cut"] if isinstance(e, bmesh.types.BMEdge)]
    if len(edges) > 2:
        bmesh.ops.contextual_create(bm, geom=edges)


def rock():
    m = Model("rock", 21)
    boulder(m, (0.86, 0.74, 0.72), move(), sink=0.28)
    return m


def rock_flat():
    m = Model("rock_flat", 22)
    boulder(m, (1.10, 0.80, 0.42), move(-0.12, 0.0), sink=0.25, tilt=(0, 5, 10), color=0x9C968B)
    boulder(m, (0.66, 0.52, 0.30), move(0.12, 0.12, 0.42), cuts=16, sink=0.12, tilt=(4, -6, 50), color=0xA39C8F)
    boulder(m, (0.34, 0.30, 0.26), move(0.98, -0.42), cuts=14, sink=0.3, tilt=(0, 0, 70), bevel=0.03, color=0x8F8B83)
    return m


def rock_tall():
    m = Model("rock_tall", 23)
    boulder(m, (0.62, 0.55, 1.18), move(-0.08, 0.06), cuts=22, sink=0.18, tilt=(-6, 8, 20), color=0x97928A)
    boulder(m, (0.42, 0.40, 0.55), move(0.50, -0.22), cuts=16, sink=0.25, tilt=(8, 14, 60), bevel=0.04, color=0xA09A8E)
    boulder(m, (0.26, 0.24, 0.20), move(-0.52, -0.50), cuts=14, sink=0.3, bevel=0.025, color=0x8C8880)
    return m


# --- small plants ------------------------------------------------------------

def bush():
    m = Model("bush", 31)
    crown(m, [((-0.05, 0.05, 0.50), 0.44), ((0.40, -0.08, 0.36), 0.33), ((-0.42, -0.05, 0.38), 0.34),
              ((0.05, -0.30, 0.32), 0.30)], 0.60, 9.0, low=0.70)
    return m


SHORT, TALL, RED_WHITE, BLUE_YELLOW = (0, 0), (0.5, 0), (0, 0.5), (0.5, 0.5)


def tufts(m, plants):
    """plants: (x, y, width, height, degrees, quarter of the picture)."""
    for x, y, width, height, angle, (u, v) in plants:
        place = move(x, y) @ turn(z=angle)
        lean = m.random.uniform(-0.10, 0.10) * height
        half = width / 2
        corners = [Vector(c) for c in ((-half, 0, 0), (half, 0, 0), (half, lean, height), (-half, lean, height))]
        inset = 0.004
        m.card("plants", 0xFFFFFF, corners, (u + inset, v + inset, u + 0.5 - inset, v + 0.5 - 0.001), place=place,
               normals=lambda p: Vector((0, 0, 1)),  # Lit like the ground it stands on.
               shade=lambda p: (0.72, 0.72, 0.72) if p.z < 0.02 else (1, 1, 1))


def grass_tuft():
    m = Model("grass_tuft", 41)
    tufts(m, [(0, 0, 0.62, 0.44, 10, SHORT), (0.02, 0.02, 0.60, 0.40, 72, SHORT), (-0.02, 0, 0.58, 0.42, 132, SHORT)])
    return m


def grass_tall():
    m = Model("grass_tall", 42)
    tufts(m, [(0, 0, 0.72, 0.80, 15, TALL), (0.03, 0.02, 0.70, 0.74, 78, TALL), (-0.03, 0, 0.66, 0.50, 135, SHORT)])
    return m


def flowers_red():
    m = Model("flowers_red", 43)
    tufts(m, [(0, 0, 0.56, 0.52, 5, RED_WHITE), (0.03, 0.03, 0.54, 0.47, 95, RED_WHITE),
              (0.28, 0.12, 0.42, 0.38, 50, RED_WHITE), (-0.26, -0.10, 0.44, 0.40, 140, RED_WHITE)])
    return m


def flowers_blue():
    m = Model("flowers_blue", 44)
    tufts(m, [(0, 0, 0.56, 0.52, 5, BLUE_YELLOW), (0.03, 0.03, 0.54, 0.47, 95, BLUE_YELLOW),
              (0.26, -0.12, 0.42, 0.38, 50, BLUE_YELLOW), (-0.24, 0.14, 0.44, 0.40, 140, BLUE_YELLOW)])
    return m


ALL = [tree, tree_conifer, tree_oak, tree_oak_trunk, tree_oak_crown, rock, rock_flat, rock_tall, bush, grass_tuft,
       grass_tall, flowers_red, flowers_blue]
