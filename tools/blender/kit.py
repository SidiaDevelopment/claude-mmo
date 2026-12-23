"""Shared helpers: build a model from pieces, shade it and export it as glTF.

Models are built in Blender's axes: metres, Z up, the FRONT faces -Y, the
origin is on the ground in the middle. The glTF exporter turns that into the
game's convention: Y up, front +Z, X stays X.

Each piece brings its own texture coordinates and tint. At the end `export`
computes soft normals, darkens corners a little (into the vertex colours),
unwraps the second UV set for light maps and writes `name.gltf` + `name.bin`.
"""

import json
import math
import os
import random

import bmesh
import bpy
import numpy as np
from mathutils import Euler, Matrix, Vector
from mathutils.bvhtree import BVHTree

import coplanar
import surface
from textures import METAL, NEUTRAL

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
MODELS = os.path.join(ROOT, "assets", "models")
TEXTURES = os.path.join(MODELS, "textures")

# How much corners are darkened in the vertex colours: 0 = not at all. Light
# maps do most of it (it was 0.55 before them); the rest is for gaps smaller
# than their texels and for models that have none.
CORNER_SHADE = 0.12
CORNER_REACH = 1.1  # metres

# name: (texture, metres per repeat, tinted by vertex colours, alpha cutout)
MATERIALS = {
    "stone": ("prop_stone_wall", 2.0, True, False),  # Masonry, for flat walls.
    "block": ("prop_stone_plain", 1.2, True, False),  # One stone or one piece of fired clay.
    "roof": ("prop_roof_tiles", 2.0, True, False),
    "plaster": ("prop_plaster", 2.5, True, False),
    "wood": ("prop_wood", 1.3, True, False),
    "paint": ("prop_paint", 1.0, True, False),
    "iron": ("prop_metal", 1.0, True, False),
    "dark_iron": ("prop_metal", 1.0, True, False),  # Blackened, for lanterns; see STYLE.md.
    "rock": ("prop_rock", 2.4, True, False),
    "thatch": ("prop_thatch", 1.4, False, False),
    "cloth": ("prop_cloth", 1.6, False, False),
    "bark": ("prop_bark", 1.2, False, False),
    "leaves": ("prop_leaves", 1.0, False, True),
    "needles": ("prop_needles", 1.0, False, True),
    "plants": ("prop_plants", 1.0, False, True),
    "garden": ("prop_garden", 1.0, False, True),  # Garden flowers and leaves; places in textures.GARDEN.
    "dirt": ("ground_dirt", 4.0, False, False),  # Soil of beds, cart ruts.
    "glow": (None, 1.0, False, False),
    "wet_wood": ("prop_wood", 1.3, True, False),  # Below the tide line; see shore.tide.
    "wet_rock": ("prop_rock", 2.4, True, False),
    "sand": ("ground_sand", 5.0, False, False),
    "turf": ("ground_turf_edge", 5.0, False, True),  # Grass that ends raggedly on sand.
    "cobble": ("ground_cobble", 4.0, False, False),  # Paving that belongs to a building.
    "net": ("prop_net", 1.0, False, True),
    "seaweed": ("prop_seaweed", 1.0, False, True),
}
GLOW = (1.0, 0.62, 0.22)
APART = 0.0025  # Metres between faces that would lie in one plane; enough up to 60 m away.
# metal and roughness of materials that are the same all over; all others have
# the maps NAME_n.png and NAME_orm.png.
EVEN = {"dark_iron": (1.0, 0.65), "leaves": (0.0, 1.0), "needles": (0.0, 1.0), "plants": (0.0, 1.0), "garden": (0.0, 1.0), "glow": (0.0, 1.0),
        "wet_wood": (0.0, 0.38), "wet_rock": (0.0, 0.34), "turf": (0.0, 1.0), "net": (0.0, 1.0), "seaweed": (0.0, 0.6)}


def linear(value):
    """0xRRGGBB as linear RGB."""
    out = []
    for shift in (16, 8, 0):
        c = (value >> shift & 255) / 255
        out.append(c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4)
    return tuple(out)


def move(x=0.0, y=0.0, z=0.0):
    return Matrix.Translation((x, y, z))


def turn(x=0.0, y=0.0, z=0.0):
    """Rotation in degrees, about X, then Y, then Z."""
    return Euler([math.radians(a) for a in (x, y, z)]).to_matrix().to_4x4()


def between(a, b, up=(0, 0, 1)):
    """A frame at `a` whose Z axis points to `b`."""
    a, b = Vector(a), Vector(b)
    z = (b - a).normalized()
    y = z.cross(Vector(up))
    y = y.normalized() if y.length > 1e-4 else Vector((0, 1, 0))
    x = y.cross(z)
    m = Matrix((x, y, z)).transposed().to_4x4()
    m.translation = a
    return m


class Model:
    def __init__(self, name, seed=1):
        self.name = name
        self.random = random.Random(seed)
        self.floats = False  # Set if the model does not touch the ground.
        self.sinks = False  # Set if parts below 0 are wanted: things in water.
        self.marks = {}  # name: point; become empty nodes in the file.
        self.at = Matrix.Identity(4)  # Applied to everything that is added.
        self.points = []
        self.starts = []  # Of each piece: its first point.
        self.triangles = []  # (3 indices, material, 3 uvs, 3 colours, 3 normals, corner shade)

    # --- pieces ---

    def _tint(self, material, color, vary):
        """`color` is what should be seen, whatever the texture's brightness;
        for textures with their own colours it is a factor (0xffffff = as is)."""
        c = linear(color) if isinstance(color, int) else color
        if MATERIALS[material][2]:
            c = [v / (METAL if material in ("iron", "dark_iron") else NEUTRAL) for v in c]
        f = 1.0 + self.random.uniform(-vary, vary)
        return [min(1.0, v * f) for v in c]

    def mesh(self, points, faces, material, color=0xFFFFFF, uvs=None, place=Matrix.Identity(4), soft=50.0,
             grain="x", vary=0.05, offset=None, shade=None, corner=True, normals=None, scale=None):
        """Adds faces (index tuples, seen counter-clockwise from outside).

        uvs: one per face corner; without them the faces are projected along
        the axis they face, `grain` telling which local axis runs along U.
        soft: edges bent less than this many degrees look round.
        shade: function(point in model space) -> colour factor (r, g, b).
        normals: function(point in model space) -> normal, for foliage."""
        place = self.at @ place
        world = [place @ Vector(p) for p in points]
        local = [Vector(p) for p in points]
        flip = place.determinant() < 0
        tint = self._tint(material, color, vary)
        size = scale or MATERIALS[material][1]
        if offset is None:
            offset = (self.random.random(), self.random.random())
        start = len(self.points)
        self.starts.append(start)
        self.points += world
        tris, tri_uvs, flat = [], [], []
        k = 0
        for face in faces:
            uv = uvs[k : k + len(face)] if uvs else self._project([local[i] for i in face], grain, size, offset)
            k += len(face)
            for a in range(1, len(face) - 1):
                pick = (0, a + 1, a) if flip else (0, a, a + 1)
                corners = [face[i] for i in pick]
                p, q, r = (world[i] for i in corners)
                n = (q - p).cross(r - p)
                if n.length < 1e-8:
                    continue
                tris.append(corners)
                tri_uvs.append([tuple(uv[i]) for i in pick])
                flat.append(n)
        around = {}
        for t, corners in enumerate(tris):
            for i in corners:
                around.setdefault(i, []).append(t)
        limit = math.cos(math.radians(soft))
        units = [n.normalized() for n in flat]
        for t, corners in enumerate(tris):
            if normals:
                ns = [normals(world[i]).normalized() for i in corners]
            elif soft <= 0:
                ns = [units[t]] * 3
            else:
                ns = []
                for i in corners:
                    total = Vector()
                    for other in around[i]:
                        if units[other].dot(units[t]) >= limit:
                            total += flat[other]
                    ns.append(total.normalized())
            colors = []
            for i in corners:
                f = shade(world[i]) if shade else (1, 1, 1)
                colors.append([min(1.0, c * g) for c, g in zip(tint, f)])
            self.triangles.append(([start + i for i in corners], material, tri_uvs[t], colors, ns, corner))

    @staticmethod
    def _project(corners, grain, size, offset):
        n = Vector()
        for i in range(1, len(corners) - 1):
            n += (corners[i] - corners[0]).cross(corners[i + 1] - corners[0])
        axis = max(range(3), key=lambda i: abs(n[i]))
        along = "xyz".index(grain)
        if axis == along:
            along = {0: 1, 1: 0, 2: 0}[axis]
        other = 3 - axis - along
        return [(c[along] / size + offset[0], c[other] / size + offset[1]) for c in corners]

    def bmesh(self, bm, material, color=0xFFFFFF, **options):
        bm.verts.index_update()
        bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
        if bm.calc_volume(signed=True) < 0:
            bmesh.ops.reverse_faces(bm, faces=bm.faces)
        points = [v.co.copy() for v in bm.verts]
        faces = [[v.index for v in f.verts] for f in bm.faces]
        bm.free()
        self.mesh(points, faces, material, color, **options)

    def box(self, material, color, size, place=Matrix.Identity(4), bevel=0.02, cells=None, taper=None, wobble=0.0,
            **options):
        """A box standing on its place (centre of the bottom face).

        cells: largest distance between vertices, for shading in the middle.
        taper: scale (x, y) of the top. The grain follows the longest side."""
        x, y, z = size
        bm = bmesh.new()
        bmesh.ops.create_cube(bm, size=1.0)
        for v in bm.verts:
            v.co = Vector((v.co.x * x, v.co.y * y, (v.co.z + 0.5) * z))
            if taper and v.co.z > z * 0.5:
                v.co.x *= taper[0]
                v.co.y *= taper[1]
            if wobble:
                v.co += Vector([self.random.uniform(-wobble, wobble) for _ in range(3)])
        if bevel:
            bmesh.ops.bevel(bm, geom=list(bm.edges), offset=min(bevel, min(size) * 0.3), segments=1,
                            affect="EDGES", profile=0.5)
        if cells:
            for axis in range(3):
                low = min(v.co[axis] for v in bm.verts)
                high = max(v.co[axis] for v in bm.verts)
                count = math.ceil((high - low) / cells)
                for i in range(1, count):
                    point, normal = Vector(), Vector()
                    point[axis] = low + (high - low) * i / count
                    normal[axis] = 1.0
                    bmesh.ops.bisect_plane(bm, geom=list(bm.verts) + list(bm.edges) + list(bm.faces),
                                           plane_co=point, plane_no=normal)
        options.setdefault("grain", "xyz"[max(range(3), key=lambda i: size[i])])
        self.bmesh(bm, material, color, place=place, **options)

    def beam(self, a, b, width, depth, color, material="wood", up=(0, 0, 1), bevel=0.018, **options):
        """A box from a to b; `depth` is measured along `up` x direction."""
        length = (Vector(b) - Vector(a)).length
        self.box(material, color, (width, depth, length), between(a, b, up), bevel, grain="z", **options)

    def tube(self, path, radii, material, color=0xFFFFFF, sides=8, place=Matrix.Identity(4), caps=(True, True),
             wobble=0.0, across=None, **options):
        """A round bar along points, U around it, V along it. `wobble` is an
        uneven radius: a share, or a function of point and side."""
        path = [Vector(p) for p in path]
        size = options.pop("scale", None) or MATERIALS[material][1]
        points, faces, uvs = [], [], []
        normal = None
        travelled = [0.0]
        for i, p in enumerate(path):
            a, b = path[max(i - 1, 0)], path[min(i + 1, len(path) - 1)]
            t = (b - a).normalized()
            if normal is None:
                normal = t.orthogonal().normalized() if abs(t.z) < 0.99 else Vector((1, 0, 0))
            normal = (normal - t * normal.dot(t)).normalized()
            other = t.cross(normal)
            for k in range(sides):
                a = 2 * math.pi * k / sides
                r = radii[i] * (wobble(i, k) if callable(wobble) else 1 + self.random.uniform(-wobble, wobble))
                points.append(p + (normal * math.cos(a) + other * math.sin(a)) * r)
            if i:
                travelled.append(travelled[-1] + (p - path[i - 1]).length)
        repeat = across or max(1, round(2 * math.pi * max(radii) / size))
        turned = self.random.random()
        wood = material == "wood"  # Its grain runs along U.
        for i in range(len(path) - 1):
            for k in range(sides):
                j = (k + 1) % sides
                faces.append((i * sides + k, i * sides + j, (i + 1) * sides + j, (i + 1) * sides + k))
                for kk, ii in ((k, i), (k + 1, i), (k + 1, i + 1), (k, i + 1)):
                    uv = (kk / sides * repeat + turned, -travelled[ii] / size + turned)
                    uvs.append((uv[1], uv[0]) if wood else uv)
        for end, wanted in ((0, caps[0]), (len(path) - 1, caps[1])):
            if wanted and radii[end] > 1e-4:
                ring = [end * sides + k for k in range(sides)]
                faces.append(tuple(ring if end else ring[::-1]))
                for k in (range(sides) if end else range(sides - 1, -1, -1)):
                    a = 2 * math.pi * k / sides
                    uvs.append((0.5 + math.cos(a) * radii[end] / size, 0.5 + math.sin(a) * radii[end] / size))
        self.mesh(points, faces, material, color, uvs=uvs, place=place, **options)

    def prism(self, outline, depth, material, color, place=Matrix.Identity(4), bevel=0.0, **options):
        """An outline in the X-Z plane, counter-clockwise seen from the front
        (-Y), extruded from y = 0 to y = depth."""
        bm = bmesh.new()
        front = [bm.verts.new((x, 0, z)) for x, z in outline]
        back = [bm.verts.new((x, depth, z)) for x, z in outline]
        bm.faces.new(front)
        bm.faces.new(back[::-1])
        n = len(outline)
        for i in range(n):
            j = (i + 1) % n
            bm.faces.new((front[j], front[i], back[i], back[j]))
        if bevel:
            bmesh.ops.bevel(bm, geom=[e for e in bm.edges if all(abs(v.co.y) < 1e-6 for v in e.verts)],
                            offset=bevel, segments=1, affect="EDGES", profile=0.5)
        bmesh.ops.triangulate(bm, faces=[f for f in bm.faces if len(f.verts) > 4])
        self.bmesh(bm, material, color, place=place, **options)

    def blob(self, material, color, radii, place=Matrix.Identity(4), detail=1, rough=0.0, **options):
        bm = bmesh.new()
        bmesh.ops.create_icosphere(bm, subdivisions=detail, radius=1.0)
        for v in bm.verts:
            f = 1 + self.random.uniform(-rough, rough)
            v.co = Vector((v.co.x * radii[0] * f, v.co.y * radii[1] * f, v.co.z * radii[2] * f))
        self.bmesh(bm, material, color, place=place, **options)

    def card(self, material, color, corners, region, both=True, **options):
        """A flat piece of a cutout texture. corners: bottom left, bottom
        right, top right, top left as seen from the front; region: u0, v0,
        u1, v1 with v = 0 at the TOP of the picture."""
        u0, v0, u1, v1 = region
        uvs = [(u0, 1 - v1), (u1, 1 - v1), (u1, 1 - v0), (u0, 1 - v0)]
        options.setdefault("corner", False)
        options.setdefault("vary", 0.0)
        self.mesh(corners, [(0, 1, 2, 3)], material, color, uvs=uvs, **options)
        if both:
            # A hair behind, so that the two sides never share a plane.
            a, b, _, d = (Vector(c) for c in corners)
            behind = (b - a).cross(d - a).normalized() * -0.002
            self.mesh([Vector(c) + behind for c in corners], [(3, 2, 1, 0)], material, color, uvs=uvs[::-1], **options)

    # --- finishing ---

    def bounds(self):
        used = {i for t in self.triangles for i in t[0]}
        points = np.array([self.points[i] for i in used])
        return points.min(0), points.max(0)

    def _pieces(self):
        """The number of the piece that each triangle belongs to, in the order in which
        the pieces were added. Some get more points later, shared by their triangles."""
        root = list(range(len(self.points)))

        def find(i):
            while root[i] != i:
                root[i] = root[root[i]]
                i = root[i]
            return i

        def join(i, j):
            i, j = find(i), find(j)
            root[max(i, j)] = min(i, j)
        for start, end in zip(self.starts, self.starts[1:] + [self.starts[-1]]):
            for i in range(start + 1, end):
                join(start, i)
        for t in self.triangles:
            join(t[0][0], t[0][1])
            join(t[0][0], t[0][2])
        return [find(t[0][0]) for t in self.triangles]

    def _keep_apart(self):
        """Where faces of two pieces lie in one plane on each other and can be seen, the
        piece that was added later grows by APART: else they flicker. Of the same material
        it only has to differ from the others, or a row of boards would become a fan."""
        pieces = np.array(self._pieces())
        points = np.array([[self.points[i] for i in t[0]] for t in self.triangles])
        normals, areas = coplanar.facing(points)
        some = np.flatnonzero((areas > coplanar.SMALLEST) & ~np.isin([t[1] for t in self.triangles], coplanar.SOFT))
        tree = BVHTree.FromPolygons(self.points, [t[0] for t in self.triangles])
        floor = coplanar.floor(self.bounds()[0][2]) - 0.02
        below = {}  # piece: {one that was there before: whether it has to be farther out}.
        for i, j, _, corners in coplanar.shared(points[some], normals[some]):
            i, j = some[i], some[j]
            first, last = sorted((pieces[i], pieces[j]))
            if first == last or first in below.get(last, ()):
                continue
            a, b = (coplanar.look(points[k], self.triangles[k][2], self.triangles[k][3], corners.mean(0)) for k in (i, j))
            if self.triangles[i][1] == self.triangles[j][1] and coplanar.same_look(a, b):
                continue
            if coplanar.in_sight(corners, normals[i], 2, floor, lambda s, d: tree.ray_cast(s, d, coplanar.FREE)[0] is not None):
                below.setdefault(last, {})[first] = self.triangles[i][1] != self.triangles[j][1]
        out = {}
        for piece in sorted(below):
            others = below[piece].items()
            lowest = max((out.get(other, 0) + 1 for other, farther in others if farther), default=0)
            taken = {out.get(other, 0) for other, _ in others}
            out[piece] = next(n for n in range(lowest, lowest + len(taken) + 1) if n not in taken)
        moves = {}
        for t, triangle in enumerate(self.triangles):
            if pieces[t] in out and areas[t] > 1e-9:
                for i in triangle[0]:
                    key = (pieces[t], *(round(v, 5) for v in self.points[i]))
                    planes, corners = moves.setdefault(key, ([], set()))
                    corners.add(i)
                    if all(n @ normals[t] < 0.9999 for n in planes):
                        planes.append(normals[t])
        for (piece, *_), (planes, corners) in moves.items():
            # Where all planes meet after each has moved out by the same.
            way = np.linalg.lstsq(np.array(planes), np.ones(len(planes)), rcond=0.1)[0]
            way *= APART * out[piece] / max(1.0, np.linalg.norm(way) / 2)
            for i in corners:
                self.points[i] = self.points[i] + Vector(way)
        return max(out.values(), default=0)

    def _drop_hidden(self):
        """Removes what lies on the ground facing down."""
        if self.sinks:
            return
        self.triangles = [t for t in self.triangles
                          if not all(self.points[i].z < 0.004 for i in t[0])]

    def _corner_shade(self):
        if CORNER_SHADE <= 0:
            return
        solid = [t for t in self.triangles if t[5]]
        if not solid:
            return
        points = list(self.points)
        polygons = [t[0] for t in solid]
        low, high = self.bounds()
        base, floor = len(points), low[2] - 0.001 if self.sinks else -0.001
        points += [Vector((x, y, floor)) for x, y in
                   ((low[0] - 3, low[1] - 3), (high[0] + 3, low[1] - 3), (high[0] + 3, high[1] + 3),
                    (low[0] - 3, high[1] + 3))]
        polygons = polygons + [[base, base + 1, base + 2], [base, base + 2, base + 3]]
        tree = BVHTree.FromPolygons(points, polygons)
        count = 48
        directions = []
        for i in range(count):  # Cosine weighted, evenly spread.
            r = math.sqrt((i + 0.5) / count)
            a = i * 2.399963
            directions.append(Vector((r * math.cos(a), r * math.sin(a), math.sqrt(1 - r * r))))
        known = {}
        for corners, _, _, colors, normals, _ in solid:
            middle = sum((self.points[i] for i in corners), Vector()) / 3
            for k, i in enumerate(corners):
                n = normals[k]
                key = (i, round(n.x, 2), round(n.y, 2), round(n.z, 2))
                if key not in known:
                    p = self.points[i]
                    start = p + n * 0.012 + (middle - p) * 0.03
                    frame = n.to_track_quat("Z", "Y")
                    closed = 0.0
                    for d in directions:
                        hit = tree.ray_cast(start, frame @ d, CORNER_REACH)
                        if hit[0] is not None:
                            closed += (1 - hit[3] / CORNER_REACH) ** 0.7
                    known[key] = 1 - CORNER_SHADE * closed / count
                f = known[key]
                # Shadows stay a little warm.
                for c, g in enumerate((f**0.92, f, f**1.06)):
                    colors[k][c] *= g

    def build(self):
        """The finished Blender object."""
        self._drop_hidden()
        self._corner_shade()
        used = sorted({i for t in self.triangles for i in t[0]})
        renumber = {old: new for new, old in enumerate(used)}
        mesh = bpy.data.meshes.new(self.name)
        mesh.from_pydata([self.points[i] for i in used], [],
                         [[renumber[i] for i in t[0]] for t in self.triangles])
        names = sorted({t[1] for t in self.triangles})
        for name in names:
            mesh.materials.append(material(name))
        mesh.polygons.foreach_set("material_index", [names.index(t[1]) for t in self.triangles])
        mesh.polygons.foreach_set("use_smooth", [True] * len(self.triangles))
        layer = mesh.uv_layers.new(name="Texture")
        layer.data.foreach_set("uv", [c for t in self.triangles for uv in t[2] for c in uv])
        colors = mesh.color_attributes.new("Color", "FLOAT_COLOR", "CORNER")
        colors.data.foreach_set("color", [c for t in self.triangles for rgb in t[3] for c in (*rgb, 1.0)])
        mesh.color_attributes.active_color = colors
        mesh.normals_split_custom_set([tuple(n) for t in self.triangles for n in t[4]])
        thing = bpy.data.objects.new(self.name, mesh)
        bpy.context.scene.collection.objects.link(thing)
        _light_map(thing)
        return thing

    def export(self):
        layers = self._keep_apart()
        for _ in range(2):  # What has grown may have met something else.
            if layers and not self._keep_apart():
                break
        # Nothing sticks into the ground.
        if not self.sinks:
            self.points = [Vector((p.x, p.y, max(p.z, 0.0))) for p in self.points]
        low, high = self.bounds()
        assert self.floats or self.sinks or abs(low[2]) < 0.002, f"{self.name} stands at {low[2]}"
        thing = self.build()
        path = os.path.join(MODELS, self.name + ".gltf")
        bpy.ops.object.select_all(action="DESELECT")
        thing.select_set(True)
        bpy.context.view_layer.objects.active = thing
        bpy.ops.export_scene.gltf(
            filepath=path, export_format="GLTF_SEPARATE", use_selection=True, export_yup=True,
            export_apply=False, export_keep_originals=True, export_texcoords=True, export_normals=True,
            export_vertex_color="NAME", export_vertex_color_name="Color", export_all_vertex_colors=False,
            export_animations=False, export_skins=False, export_morph=False, export_cameras=False,
            export_lights=False, export_extras=False)
        _tidy(path)
        surface.finish(path)
        if self.marks:
            _mark(path, self.marks)
        size = [f"{h - l:.2f}" for l, h in zip(low, high)]
        print(f"MODEL {self.name}: {len(self.triangles)} triangles, {size[0]} x {size[1]} x {size[2]} m (x, depth, up), {layers} layers kept apart",
              flush=True)
        bpy.data.objects.remove(thing)


def material(name):
    """A Blender material that the exporter understands and that looks in
    Blender's renderer as in the game."""
    known = bpy.data.materials.get(name)
    if known:
        return known
    texture, _, _, cutout = MATERIALS[name]
    m = bpy.data.materials.new(name)
    m.use_backface_culling = True
    m.use_nodes = True
    nodes, links = m.node_tree.nodes, m.node_tree.links
    shader = nodes["Principled BSDF"]
    shader.inputs["Roughness"].default_value = 1.0
    shader.inputs["Metallic"].default_value = 0.0
    if texture is None:
        shader.inputs["Base Color"].default_value = (*GLOW, 1)
        shader.inputs["Emission Color"].default_value = (*GLOW, 1)
        shader.inputs["Emission Strength"].default_value = 1.0
        return m
    image = nodes.new("ShaderNodeTexImage")
    image.image = bpy.data.images.load(os.path.join(TEXTURES, texture + ".png"), check_existing=True)
    image.image.alpha_mode = "CHANNEL_PACKED"
    color = nodes.new("ShaderNodeVertexColor")
    color.layer_name = "Color"
    mix = nodes.new("ShaderNodeMix")
    mix.data_type = "RGBA"
    mix.blend_type = "MULTIPLY"
    mix.inputs["Factor"].default_value = 1.0
    links.new(image.outputs["Color"], mix.inputs[6])
    links.new(color.outputs["Color"], mix.inputs[7])
    links.new(mix.outputs[2], shader.inputs["Base Color"])
    if cutout:
        above = nodes.new("ShaderNodeMath")
        above.operation = "GREATER_THAN"
        above.inputs[1].default_value = 0.5
        links.new(image.outputs["Alpha"], above.inputs[0])
        links.new(above.outputs[0], shader.inputs["Alpha"])
    return m


def _light_map(thing):
    """The second UV set: every face its own place, with space between."""
    mesh = thing.data
    layer = mesh.uv_layers.new(name="Lightmap", do_init=False)
    mesh.uv_layers.active = layer
    bpy.ops.object.select_all(action="DESELECT")
    thing.select_set(True)
    bpy.context.view_layer.objects.active = thing
    bpy.ops.object.mode_set(mode="EDIT")
    bpy.ops.mesh.select_all(action="SELECT")
    bpy.ops.uv.select_all(action="SELECT")
    bpy.ops.uv.smart_project(angle_limit=math.radians(60), island_margin=0.0, area_weight=0.0,
                             correct_aspect=False, scale_to_bounds=False)
    bpy.ops.uv.select_all(action="SELECT")
    bpy.ops.uv.average_islands_scale()
    margin = 0.003 if len(mesh.polygons) < 3000 else 0.0015
    bpy.ops.uv.pack_islands(rotate=True, margin_method="FRACTION", margin=margin, shape_method="AABB")
    bpy.ops.object.mode_set(mode="OBJECT")
    mesh.uv_layers.active = mesh.uv_layers["Texture"]


def _mark(path, marks):
    """Adds empty nodes: places that the game looks up by name."""
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    for name, (x, y, z) in marks.items():
        data["nodes"].append({"name": name, "translation": [round(v, 4) + 0.0 for v in (x, z, -y)]})
        data["scenes"][0]["nodes"].append(len(data["nodes"]) - 1)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(data, f, indent=1)
        f.write("\n")


def _tidy(path):
    """Fixes the details of the exported file that the game relies on."""
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    for m in data["materials"]:
        texture = MATERIALS[m["name"]][0]
        assert not texture or "baseColorTexture" in m["pbrMetallicRoughness"], f"{path}: {m['name']} lost its texture"
    for image in data.get("images", []):
        image["uri"] = "textures/" + os.path.basename(image["uri"].replace("\\", "/"))
        assert os.path.exists(os.path.join(MODELS, image["uri"])), image["uri"]
    for key in ("extensionsUsed", "extensionsRequired"):
        data.pop(key, None)
    for mesh in data["meshes"]:
        for primitive in mesh["primitives"]:
            wanted = {"POSITION", "NORMAL", "TEXCOORD_0", "TEXCOORD_1", "COLOR_0"}
            assert wanted <= set(primitive["attributes"]), f"{path}: {sorted(primitive['attributes'])}"
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(data, f, indent=1)
        f.write("\n")
