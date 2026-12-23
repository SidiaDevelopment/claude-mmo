"""Pictures of the new town as town_layout.py lays it out, with the real models:

    blender -b --factory-startup --python tools/blender/town_plan.py -- OUT_FOLDER NAME...

NAME is a picture (`plan`, `relief`, `routines` or one of VIEWS), the beginning of its name
(`walk`), or `all`. `eye:x,z,tx,tz[,height[,field]]` is a free view at eye height; add
`test` for small quick pictures. The design is worked out anew every time; nothing is saved.
Forest, grass, water and the figures are only for the pictures.
"""

import json
import math
import os
import random
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import bpy  # noqa: E402
import numpy as np  # noqa: E402
from mathutils import Matrix, Vector  # noqa: E402

import beach  # noqa: E402
import kit  # noqa: E402
import preview  # noqa: E402
import town_layout as tl  # noqa: E402
from town_design import (AREAS, ARRIVAL, BOUNDS, GATHER, NPCS, PORTAL, SEA_EDGE, SPAWN, STAIRS, STREAM, STREETS, WATER, WOODS)  # noqa: E402

HERE = os.path.dirname(os.path.abspath(__file__))
INK = (0.02, 0.02, 0.02)

# name: eye x, z and height above the ground (or, if over 100, 100 + y), target x, z, height above the ground, field of view
VIEWS = {
    "overview-southeast": (92, 96, 172, -6, -26, 3, 38),
    "overview-southwest": (-92, 92, 172, 2, -26, 3, 38),
    "overview-northwest": (-86, -132, 178, 4, -20, 0, 40),
    "overview-northeast": (88, -130, 178, -2, -20, 0, 40),
    "walk-01-gate": (6.1, -103.5, 1.7, 5.8, -80, 1.4, 60),
    "walk-02-high-street": (5.6, -92, 1.7, 5.0, -50, 0.5, 60),
    "walk-03-stone-bridge": (15.0, -74.9, 1.7, 34, -73.0, 1.2, 60),
    "walk-04-high-street-lower": (4.6, -62, 1.7, 5.6, -30, 0.6, 60),
    "walk-05-into-the-square": (5.6, -34, 1.7, -3, -14, 1.6, 66),
    "walk-06-market-square": (10.5, -3.0, 1.7, -7, -24, 3.0, 66),
    "walk-07-balcony": (-2.0, -2.6, 1.7, 3.0, 40, -1.0, 66),
    "walk-08-harbour-street": (13.8, 2.6, 1.7, 15.6, 22, 1.4, 62),
    "walk-09-quay": (30.5, 33.0, 1.7, -6, 31, 2.2, 62),
    "walk-10-from-the-pier": (8.0, 66.0, 1.7, 2.0, 0, 4.5, 58),
    "walk-11-fisher-lane": (-25.0, 30.0, 1.7, -24, 2, 3.0, 60),
    "walk-12-church-lane": (-27, -4.6, 1.7, -50, -22, 9.0, 60),
    "walk-13-pilgrims-steps": (-13.4, -30.6, 1.7, -36, -28, 6.5, 62),
    "walk-14-church-place": (-39.0, -19.4, 1.7, -48.5, -36, 6.5, 66),
    "walk-15-from-the-church": (-47.0, -17.9, 1.9, -8, 40, 0.0, 62),
    "walk-16-tanners-pond": (33.0, 29.0, 1.7, 50, 15, 1.2, 62),
    "walk-17-farm-lane": (45.5, -13.4, 1.7, 55, -44, 3.0, 62),
    "walk-18-mill": (45.4, -55, 1.7, 57, -65, 5.5, 64),
    "details-market": (-2.0, -7.6, 2.2, -10, -15, 1.0, 50),
    "details-forge": (4.4, -94.0, 1.9, -3.4, -89.6, 1.0, 55),
    "details-garden": (22.0, -47.0, 3.0, 17, -55, 0.6, 50),
    "details-quay": (12.0, 38.6, 2.6, 23, 32, 1.2, 50),
    "details-tavern": (6.5, -26.6, 2.0, 17.5, -33.6, 1.6, 55),
    "details-weavers-garden": (-26.0, -60.6, 3.2, -16, -67, 1.0, 55),
}


# --- materials ---------------------------------------------------------------

def plain(name, color, alpha=1.0, light=True):
    m = bpy.data.materials.get(name)
    if m:
        return m
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    nodes, links = m.node_tree.nodes, m.node_tree.links
    out = next(n for n in nodes if n.type == "OUTPUT_MATERIAL")
    if light:
        shader = nodes.new("ShaderNodeEmission")
    else:
        shader = nodes.new("ShaderNodeBsdfDiffuse")
    shader.inputs[0].default_value = (*color, 1)
    if alpha < 1:
        clear, mix = nodes.new("ShaderNodeBsdfTransparent"), nodes.new("ShaderNodeMixShader")
        mix.inputs[0].default_value = alpha
        links.new(clear.outputs[0], mix.inputs[1])
        links.new(shader.outputs[0], mix.inputs[2])
        links.new(mix.outputs[0], out.inputs[0])
    else:
        links.new(shader.outputs[0], out.inputs[0])
    return m


def ground_material():
    m = bpy.data.materials.new("town_ground")
    m.use_nodes = True
    nodes, links = m.node_tree.nodes, m.node_tree.links
    shader = nodes["Principled BSDF"]
    shader.inputs["Roughness"].default_value = 0.95
    shader.inputs["Specular IOR Level"].default_value = 0.1
    uv = nodes.new("ShaderNodeUVMap")
    uv.uv_map = "UV"
    weight = nodes.new("ShaderNodeVertexColor")
    weight.layer_name = "kinds"
    split = nodes.new("ShaderNodeSeparateColor")
    links.new(weight.outputs[0], split.inputs[0])

    def picture(name, metres, colour=True):
        scale = nodes.new("ShaderNodeVectorMath")
        scale.operation = "SCALE"
        scale.inputs["Scale"].default_value = 1 / metres
        links.new(uv.outputs[0], scale.inputs[0])
        image = nodes.new("ShaderNodeTexImage")
        image.image = bpy.data.images.load(os.path.join(kit.TEXTURES, name + ".png"), check_existing=True)
        if not colour:
            image.image.colorspace_settings.name = "Non-Color"
        links.new(scale.outputs[0], image.inputs[0])
        return image.outputs[0]

    colour, bump = picture("ground_grass", 5.0), None
    # Larger patches of light and dark, or the repetition is seen from above.
    noise = nodes.new("ShaderNodeTexNoise")
    noise.inputs["Scale"].default_value = 0.09
    links.new(uv.outputs[0], noise.inputs[0])
    tone = nodes.new("ShaderNodeMix")
    tone.data_type = "RGBA"
    tone.blend_type = "MULTIPLY"
    tone.inputs[0].default_value = 1
    ramp = nodes.new("ShaderNodeValToRGB")
    ramp.color_ramp.elements[0].position, ramp.color_ramp.elements[1].position = 0.35, 0.65
    ramp.color_ramp.elements[0].color, ramp.color_ramp.elements[1].color = (0.80, 0.90, 0.72, 1), (1.12, 1.04, 0.96, 1)
    links.new(noise.outputs[0], ramp.inputs[0])
    links.new(colour, tone.inputs[6])
    links.new(ramp.outputs[0], tone.inputs[7])
    colour = tone.outputs[2]
    for name, metres, channel in (("ground_dirt", 4.0, 0), ("ground_cobble", 4.0, 1), ("prop_stone_wall", 2.0, 2)):
        # Grass grows into the joints: where the picture is low it wins longer.
        high = picture(name + "_h", metres, False)
        edge = nodes.new("ShaderNodeMath")
        edge.operation = "MULTIPLY_ADD"
        edge.inputs[1].default_value, edge.inputs[2].default_value = 0.9, -0.45
        links.new(high, edge.inputs[0])
        add = nodes.new("ShaderNodeMath")
        links.new(split.outputs[channel], add.inputs[0])
        links.new(edge.outputs[0], add.inputs[1])
        sharp = nodes.new("ShaderNodeMapRange")
        sharp.inputs[1].default_value, sharp.inputs[2].default_value = 0.40, 0.60
        links.new(add.outputs[0], sharp.inputs[0])
        mix = nodes.new("ShaderNodeMix")
        mix.data_type = "RGBA"
        links.new(sharp.outputs[0], mix.inputs[0])
        links.new(colour, mix.inputs[6])
        links.new(picture(name, metres), mix.inputs[7])
        colour = mix.outputs[2]
    links.new(colour, shader.inputs["Base Color"])
    return m


def water_material():
    m = bpy.data.materials.new("sea")
    m.use_nodes = True
    nodes, links = m.node_tree.nodes, m.node_tree.links
    shiny, clear, mix = nodes.new("ShaderNodeBsdfPrincipled"), nodes.new("ShaderNodeBsdfTransparent"), nodes.new("ShaderNodeMixShader")
    shiny.inputs["Base Color"].default_value = (0.03, 0.17, 0.24, 1)
    shiny.inputs["Roughness"].default_value = 0.12
    clear.inputs[0].default_value = (0.55, 0.86, 0.88, 1)
    place, noise, bump = nodes.new("ShaderNodeNewGeometry"), nodes.new("ShaderNodeTexNoise"), nodes.new("ShaderNodeBump")
    noise.inputs["Scale"].default_value = 0.8
    noise.inputs["Detail"].default_value = 4
    bump.inputs["Strength"].default_value = 0.25
    bump.inputs["Distance"].default_value = 0.4
    links.new(place.outputs["Position"], noise.inputs[0])
    links.new(noise.outputs[0], bump.inputs["Height"])
    links.new(bump.outputs[0], shiny.inputs["Normal"])
    fresnel = nodes.new("ShaderNodeLayerWeight")
    fresnel.inputs[0].default_value = 0.35
    reach = nodes.new("ShaderNodeMapRange")
    reach.inputs[3].default_value, reach.inputs[4].default_value = 0.42, 0.95
    links.new(fresnel.outputs["Facing"], reach.inputs[0])
    links.new(reach.outputs[0], mix.inputs[0])
    links.new(clear.outputs[0], mix.inputs[1])
    links.new(shiny.outputs[0], mix.inputs[2])
    links.new(mix.outputs[0], next(n for n in nodes if n.type == "OUTPUT_MATERIAL").inputs[0])
    return m


def mesh(name, points, faces, material, smooth=False):
    """Points are the game's: x, y up, z."""
    me = bpy.data.meshes.new(name)
    p = np.asarray(points, float).reshape(-1, 3)
    me.from_pydata(np.stack([p[:, 0], -p[:, 2], p[:, 1]], 1).tolist(), [], faces if isinstance(faces, list) else faces.tolist())
    me.materials.append(material)
    flat = material.name.startswith(("route", "flat", "bar", "cat", "contour", "outline", "way"))
    if smooth:
        me.shade_smooth()
    o = bpy.data.objects.new(name, me)
    o.visible_shadow = o.visible_diffuse = not flat
    bpy.context.scene.collection.objects.link(o)
    return o


def grid_mesh(name, xs, zs, h, material, kinds=None):
    gx, gz = np.meshgrid(xs, zs)
    w, n = len(xs), len(zs)
    me = bpy.data.meshes.new(name)
    v = np.stack([gx, -gz, h], 2).reshape(-1, 3)
    a = (np.arange(n - 1)[:, None] * w + np.arange(w - 1)[None]).reshape(-1)
    f = np.stack([a, a + w, a + w + 1, a + 1], 1)
    me.vertices.add(len(v))
    me.vertices.foreach_set("co", v.reshape(-1).astype(np.float32))
    me.loops.add(f.size)
    me.loops.foreach_set("vertex_index", f.reshape(-1).astype(np.int32))
    me.polygons.add(len(f))
    me.polygons.foreach_set("loop_start", np.arange(0, f.size, 4, dtype=np.int32))
    me.update(calc_edges=True)
    uv = me.uv_layers.new(name="UV")
    uv.data.foreach_set("uv", v[f.reshape(-1)][:, :2].reshape(-1).astype(np.float32))
    if kinds is not None:
        c = me.color_attributes.new("kinds", "FLOAT_COLOR", "POINT")
        c.data.foreach_set("color", kinds.reshape(-1).astype(np.float32))
    me.materials.append(material)
    me.shade_smooth()
    o = bpy.data.objects.new(name, me)
    bpy.context.scene.collection.objects.link(o)
    return o


# --- the scene ---------------------------------------------------------------

LAND = int(round((SEA_EDGE - tl.Z0) / tl.STEP)) + 1


def kinds(ground):
    """How much of every point is dirt, cobble and bare stone (the last beside walls)."""
    out = np.zeros((tl.H, tl.W, 4))
    rough = np.random.default_rng(3).uniform(-1, 1, (tl.H, tl.W))
    rough = tl.blur(rough, 2.2) * 4.5
    for k in (0, 1):
        on = (ground.surface == k + 1).astype(float)
        out[:, :, k] = np.clip(tl.blur(on, 1.6) + (rough * 0.16 if k == 0 else rough * 0.10) * (tl.blur(on, 4) > 0.02), 0, 1)
    bed = np.clip(1.5 - ground.stream_away, 0, 1)
    pond = np.clip((1.12 - ground.pond) * 5, 0, 1)
    out[:, :, 0] = np.maximum(out[:, :, 0], np.maximum(bed, pond))
    return out


def place(t):
    """The matrix of a thing in Blender's axes."""
    m = Matrix.Translation((t["x"], -t["z"], t["y"])) @ Matrix.Rotation(math.radians(t["yaw"]), 4, "Z")
    shear = Matrix.Identity(4)
    shear[2][0] = t["slope"]
    return m @ shear @ Matrix.Diagonal((t["scale"] * t["stretch"], t["scale"], t["scale"], 1))


def put(t):
    preview.load(t["model"])
    for me, own in clean(t["model"]):
        o = bpy.data.objects.new(t["model"], me)
        o.matrix_world = place(t) @ own
        bpy.context.scene.collection.objects.link(o)


def clean(name):
    """Without the ball that the importer adds for the bones of figures."""
    preview.loaded[name] = [p for p in preview.loaded[name] if not p[0].name.startswith("Icosphere")]
    return preview.loaded[name]


def thing(model, x, z, y, yaw=0.0, scale=1.0):
    put({"model": model, "x": x, "y": y, "z": z, "yaw": yaw, "scale": scale, "slope": 0.0, "stretch": 1.0})


def sky():
    """A plain day: lighter towards the horizon."""
    nodes, links = bpy.context.scene.world.node_tree.nodes, bpy.context.scene.world.node_tree.links
    seen = next(n for n in nodes if n.type == "BACKGROUND" and n.name != "Background")
    place_, split, ramp = nodes.new("ShaderNodeTexCoord"), nodes.new("ShaderNodeSeparateXYZ"), nodes.new("ShaderNodeValToRGB")
    links.new(place_.outputs["Generated"], split.inputs[0])
    links.new(split.outputs[2], ramp.inputs[0])
    e = ramp.color_ramp.elements
    e[0].position, e[0].color = 0.0, (0.56, 0.70, 0.80, 1)
    e[1].position, e[1].color = 0.45, (0.16, 0.36, 0.66, 1)
    links.new(ramp.outputs[0], seen.inputs[0])


def ribbon(line, width, lift, material, ground=None):
    """A flat strip along points x, z(, y)."""
    p = np.array([(q[0], q[1]) for q in line], float)
    y = [ground.at(*q) + lift for q in p] if ground else [q[2] + lift for q in line]
    d = np.gradient(p, axis=0)
    d /= np.maximum(np.hypot(*d.T), 1e-9)[:, None]
    side = np.stack([-d[:, 1], d[:, 0]], 1) * width / 2
    points = []
    for q, s, h in zip(p, side, y):
        points += [(q[0] + s[0], h, q[1] + s[1]), (q[0] - s[0], h, q[1] - s[1])]
    return mesh("ribbon", points, [(2 * i, 2 * i + 1, 2 * i + 3, 2 * i + 2) for i in range(len(p) - 1)], material)


def scene(town, people, forest=True, grass=True, figures=True):
    g = town.ground
    sky()
    grid_mesh("land", tl.XS, tl.ZS[:LAND], g.h[:LAND], ground_material(), kinds(g)[:LAND])
    # Hills beyond what the height map covers.
    far = np.concatenate([np.linspace(-420, tl.X0 - 4, 40), [tl.X0], np.linspace(tl.X0, tl.X1, 73)[1:-1], [tl.X1], np.linspace(tl.X1 + 4, 420, 40)])
    north = np.concatenate([np.linspace(-420, tl.Z0 - 4, 40), [tl.Z0], np.linspace(tl.Z0, SEA_EDGE, 81)[1:]])
    fx, fz = np.meshgrid(far, north)
    h = np.array([[g.at(min(max(x, tl.X0), tl.X1), min(max(z, tl.Z0), SEA_EDGE)) for x in far] for z in north])
    out = np.maximum(np.maximum(np.abs(fx) - tl.X1, tl.Z0 - fz), 0)
    h += np.minimum(out, 200) * 0.05 * np.clip((SEA_EDGE - fz) / 60, 0, 1) + 3.0 * np.sin(fx * 0.031 + 1) * np.sin(fz * 0.027) * np.clip(out / 60, 0, 1) * np.clip((SEA_EDGE - fz) / 60, 0, 1)
    inside = (fx > tl.X0) & (fx < tl.X1) & (fz > tl.Z0)
    grid_mesh("beyond", far, north, np.where(inside, h - 4, h - 0.02), bpy.data.materials["town_ground"], np.zeros((*fx.shape, 4)))
    # The shore as it is.
    with open(os.path.join(HERE, "shore_layout.json"), encoding="utf-8") as f:
        for name, x, y, z, angle, scale in json.load(f)["things"]:
            thing(name, x, z + SEA_EDGE, y, angle, scale)
    for x in (-150, -210, -270, 150, 210, 270):
        thing("beach_outer", x, SEA_EDGE, 0.0)
    sea = water_material()
    mesh("sea", [(-6000, WATER, 41), (6000, WATER, 41), (6000, WATER, 9000), (-6000, WATER, 9000)], [(0, 1, 2, 3)], sea)
    mesh("deep", [(-6000, -6.45, 114), (6000, -6.45, 114), (6000, -14, 400), (-6000, -14, 400), (6000, -14, 9000), (-6000, -14, 9000)], [(0, 1, 2, 3), (3, 2, 4, 5)], plain("deep", (0.02, 0.10, 0.14), light=False))
    # The boards to the pier, which the client builds itself.
    wood = [bpy.data.materials.new(f"board{i}") for i in range(3)]
    for i, m in enumerate(wood):
        m.use_nodes = True
        m.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = ((0.25, 0.13, 0.06, 1), (0.30, 0.16, 0.075, 1), (0.21, 0.11, 0.05, 1))[i]
        m.node_tree.nodes["Principled BSDF"].inputs["Roughness"].default_value = 0.85
    for k in range(27):
        z0, y = SEA_EDGE - 0.1 + 0.3 * k, 0.03
        mesh("board", [(6.5, y, z0), (9.5, y, z0), (9.5, y, z0 + 0.27), (6.5, y, z0 + 0.27)], [(0, 3, 2, 1)], wood[k % 3])
    # Stream and pond.
    fresh = [q for q in g.stream if q[1] < STREAM["pond"]["z"] - 2]
    ribbon(fresh, STREAM["water_width"], STREAM["depth"], sea)
    p = STREAM["pond"]
    ring = [(p["x"] + 0.96 * p["rx"] * math.cos(a), p["water"], p["z"] + 0.96 * p["rz"] * math.sin(a)) for a in np.linspace(0, 2 * math.pi, 48, endpoint=False)]
    mesh("pond", ring, [tuple(range(48))], sea)
    for t in town.things:
        put(t)
    thing("portal", *PORTAL["at"], g.at(*PORTAL["at"]))
    r = random.Random(5)
    if forest:
        count = 0
        while count < 1500:
            x, z = r.uniform(-230, 230), r.uniform(-260, 34)
            if (abs(x) < 70 and z > -80) or (abs(x) < 70 - max(-60 - z, 0) * 0.42 and z > -105) or (z > -118 and -2 < x < 13.5) or (z > 10 and r.random() < 0.6) or (abs(x - 6) < 5 and z > -170 and z < -102):
                continue
            if abs(x) > 130 or z < -170:
                if r.random() < 0.45:
                    continue
            y = g.at(min(max(x, tl.X0), tl.X1), min(max(z, tl.Z0), SEA_EDGE))
            o = max(abs(x) - tl.X1, tl.Z0 - z, 0)
            y += (min(o, 200) * 0.05 + 3.0 * math.sin(x * 0.031 + 1) * math.sin(z * 0.027) * min(o / 60, 1)) * min(max((SEA_EDGE - z) / 60, 0), 1)
            thing(r.choice(["tree", "tree_conifer", "tree_conifer", "tree_oak"]), x, z, y - 0.1, r.uniform(0, 360), r.uniform(0.9, 1.5))
            count += 1
    if grass:
        check = tl.Check(town)
        near = tl.blur((g.surface > 0).astype(float), 1.0)
        for _ in range(15000):
            x, z = r.uniform(-65, 65), r.uniform(-99, 39.5)
            j, i = check.cell(x, z)
            if near[j, i] > 0.12 or check.room[j, i] < 0.12 or g.stream_away[j, i] < 1.6 or g.pond[j, i] < 1.1:
                continue
            patch = math.sin(x * 0.21 + 2) * math.sin(z * 0.17 + 1) + math.sin(x * 0.09 - z * 0.13)
            if r.random() > 0.55 + 0.5 * patch:
                continue
            name = r.choices(["grass_tuft", "grass_tall", "flowers_red", "flowers_blue"], [10, 4 + 4 * (patch > 0.6), 0.5, 0.5])[0]
            thing(name, x, z, g.at(x, z) - 0.02, r.uniform(0, 360), r.uniform(0.7, 1.15))
    if figures:
        for n in NPCS:
            thing("merchant", *n["at"], g.at(*n["at"]), n["yaw"])
        for x, z, yaw in ((0.4, -8.8, 60), (2.2, -8.3, -80), (4.6, -5.6, 200), (7.4, -87.5, -15), (3.2, -39.0, 10), (8.4, 53.0, 180), (30.0, -73.2, 90)):
            thing("player", x, z, g.at(x, z), yaw)
        for f in people.get("figures", []):
            thing(f["model"], f["x"], f["z"], f["y"], f["yaw"], f.get("scale", 1.0))


# --- lines and letters -------------------------------------------------------

def contours(h, xs, zs, level):
    """Marching squares: pieces of the line where the ground has this height."""
    a, b, c, d = h[:-1, :-1], h[:-1, 1:], h[1:, 1:], h[1:, :-1]
    code = (a > level) * 1 + (b > level) * 2 + (c > level) * 4 + (d > level) * 8
    out = []
    step = xs[1] - xs[0]
    for j, i in np.argwhere((code > 0) & (code < 15)):
        v = (a[j, i], b[j, i], c[j, i], d[j, i])
        corner = ((0, 0), (1, 0), (1, 1), (0, 1))
        cuts = []
        for k in range(4):
            u, w = v[k], v[(k + 1) % 4]
            if (u > level) != (w > level):
                t = (level - u) / (w - u)
                p, q = corner[k], corner[(k + 1) % 4]
                cuts.append((xs[i] + (p[0] + (q[0] - p[0]) * t) * step, zs[j] + (p[1] + (q[1] - p[1]) * t) * step))
        for k in range(0, len(cuts) - 1, 2):
            out.append((cuts[k], cuts[k + 1]))
    return out


def draw_contours(ground, lift, color, width=0.13):
    n = 2
    h = tl.blur(ground.h, 1.0)[::n, ::n]
    xs, zs = tl.XS[::n], tl.ZS[::n]
    top = int((SEA_EDGE - tl.Z0) / tl.STEP / n) + 1
    inside = [i for i, x in enumerate(xs) if abs(x) <= 66]
    h, xs = h[:top, inside[0]:inside[-1] + 1], xs[inside[0]:inside[-1] + 1]
    for level in range(0, 15):
        points, faces = [], []
        w = width * (1.8 if level % 5 == 0 else 1.0) / 2
        for (x0, z0), (x1, z1) in contours(h, xs, zs[:top], level + 0.001):
            if z0 < -100:
                continue
            long = math.hypot(x1 - x0, z1 - z0) or 1
            nx, nz = -(z1 - z0) / long * w, (x1 - x0) / long * w
            k = len(points)
            points += [(x0 + nx, level + lift, z0 + nz), (x0 - nx, level + lift, z0 - nz), (x1 - nx, level + lift, z1 - nz), (x1 + nx, level + lift, z1 + nz)]
            faces.append((k, k + 1, k + 2, k + 3))
        if points:
            mesh("contour", points, faces, plain("contour", color))


def text(words, x, z, size=2.0, color=(1, 1, 1), back=INK, y=60.0, yaw=0.0, align="CENTER"):
    for k, (c, grow, down) in enumerate(((back, 0.10, 0.3), (color, 0.0, 0.0))):
        curve = bpy.data.curves.new("text", "FONT")
        curve.body = words
        curve.size = size
        curve.align_x, curve.align_y = align, "CENTER"
        curve.offset = grow * size / 2
        curve.resolution_u = 3
        curve.space_line = 0.85
        curve.materials.append(plain("text" + str(tuple(round(v, 2) for v in c)), c))
        o = bpy.data.objects.new("text", curve)
        o.location = (x, -z, y - down)
        o.rotation_euler = (0, 0, math.radians(yaw))
        o.visible_shadow = o.visible_diffuse = o.visible_glossy = False
        bpy.context.scene.collection.objects.link(o)


def disc(x, z, r, color, y=58.0, ring=0.0, alpha=1.0):
    n = 28
    out = [(x + r * math.cos(a), y, z + r * math.sin(a)) for a in np.linspace(0, 2 * math.pi, n, endpoint=False)]
    m = plain(f"flat{tuple(round(v, 2) for v in color)}{alpha}", color, alpha)
    if ring:
        inner = [(x + (r - ring) * math.cos(a), y, z + (r - ring) * math.sin(a)) for a in np.linspace(0, 2 * math.pi, n, endpoint=False)]
        return mesh("ring", out + inner, [(i, (i + 1) % n, n + (i + 1) % n, n + i) for i in range(n)], m)
    return mesh("disc", out, [tuple(range(n))], m)


def scale_bar(x, z):
    for k in range(4):
        mesh("bar", [(x + 5 * k, 60, z), (x + 5 * k + 5, 60, z), (x + 5 * k + 5, 60, z + 1), (x + 5 * k, 60, z + 1)], [(0, 3, 2, 1)], plain("bar" + str(k % 2), (1, 1, 1) if k % 2 else INK))
    text("0", x, z - 1.4, 1.8)
    text("10", x + 10, z - 1.4, 1.8)
    text("20 m", x + 20, z - 1.4, 1.8)
    mesh("north", [(x + 30, 60, z + 2), (x + 28.6, 60, z + 2), (x + 30, 60, z - 4), (x + 31.4, 60, z + 2)], [(0, 1, 2), (0, 2, 3)], plain("bar1", (1, 1, 1)))
    text("N", x + 30, z - 5.4, 2.4)


def outlines(town, color, y=None, width=0.28, only=None):
    for b in town.buildings:
        if b["model"] in ("mill_sails",) or (only and b["id"] not in only):
            continue
        c = tl.corners(b)
        for p, q in zip(c, c[1:] + c[:1]):
            h = y if y is not None else b["y"] + 0.4
            mesh("edge", _strip(p, q, width, h), [(0, 1, 2, 3)], plain("outline" + str(color), color))


def _strip(p, q, width, y):
    long = math.hypot(q[0] - p[0], q[1] - p[1]) or 1
    nx, nz = -(q[1] - p[1]) / long * width / 2, (q[0] - p[0]) / long * width / 2
    return [(p[0] + nx, y, p[1] + nz), (p[0] - nx, y, p[1] - nz), (q[0] - nx, y, q[1] - nz), (q[0] + nx, y, q[1] + nz)]


def from_above(path, width, height, middle=(0.0, -12.0), high=212.0):
    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    camera.data.type = "ORTHO"
    camera.data.sensor_fit = "VERTICAL"
    camera.data.ortho_scale = high
    camera.location = (middle[0], -middle[1], 150)
    scene_ = bpy.context.scene
    scene_.collection.objects.link(camera)
    scene_.camera = camera
    scene_.render.resolution_x, scene_.render.resolution_y = width, height
    scene_.render.filepath = path
    bpy.ops.render.render(write_still=True)
    print("PICTURE", path, flush=True)


STREET_LABELS = {"high": (0.52, 0), "harbour": (0.45, 0), "quay": (0.36, 0), "fisher": (0.5, 0), "church": (0.42, 0), "wood": (0.36, 0), "vicar": (0.42, 0), "bridge": (0.8, 0), "farm": (0.62, 0), "foot": (0.72, 0), "steps_foot": (0.5, 0)}


def label_town(town):
    g = town.ground
    skip = {"sails", "stone_bridge", "foot_bridge", "tannery_vats", "lychgate", "crane", "light"}
    for b in town.buildings:
        if b["id"] not in skip:
            words = b["title"].replace(" (tavern)", "")
            parts = words.split(" ")
            if len(words) > 13 and len(parts) > 1:
                k = min(range(1, len(parts)), key=lambda i: abs(len(" ".join(parts[:i])) - len(words) / 2))
                words = " ".join(parts[:k]) + "\n" + " ".join(parts[k:])
            text(words, b["x"], b["z"], 1.45)
    for k, (t, _) in STREET_LABELS.items():
        line = g.lines[k]
        i = int(t * (len(line) - 1))
        a, b = line[max(i - 12, 0)], line[min(i + 12, len(line) - 1)]
        yaw = math.degrees(math.atan2(-(b[1] - a[1]), b[0] - a[0]))
        yaw = (yaw + 90) % 180 - 90
        text(STREETS[k]["title"], *line[i][:2], 1.5, (1.0, 0.86, 0.35), yaw=yaw)
    for x, z in ((-61, -66), (-22, -96), (18, -76.5), (54, -80), (60, -58), (46, -36), (20, -30), (-34, -26), (-59, -31), (-9, 3.3), (40, 6), (-47, 21), (24, 33.4), (58, -2), (-55, -6), (-29, -73)):
        text(f"{g.at(x, z):.1f} m", x, z, 1.3, (1.0, 0.95, 0.75))
    text("MARKET SQUARE", 2.5, -12.4, 2.0, (1.0, 0.86, 0.35))
    text("Church Place", -47, -21.2, 1.5, (1.0, 0.86, 0.35))
    text("Sea Terrace", -8, 6.6, 1.5, (1.0, 0.86, 0.35))
    text("Pilgrims' Steps", -27, -29.0, 1.4, (1.0, 0.86, 0.35), yaw=0)
    text("Harbour\nSteps", -2, 4.6, 1.4, (1.0, 0.86, 0.35))
    text("Stone Bridge", 28, -70.4, 1.4, (1.0, 0.86, 0.35))
    text("Miller's\nFootbridge", 30, -12.6, 1.3, (1.0, 0.86, 0.35))
    text("Tanners' Pond", 38, 20, 1.4, (0.6, 0.9, 1.0))
    text("Stream", 33, -50, 1.4, (0.6, 0.9, 1.0), yaw=-80)
    text("Orchard", 39, -48, 1.4, (0.8, 1.0, 0.6))
    text("Vegetable\ngarden", 56, -17, 1.4, (0.8, 1.0, 0.6))
    text("Hay meadow", 48, -86, 1.6, (0.8, 1.0, 0.6))
    text("Harbour crane", 19.5, 48.6, 1.4)
    text("Pier", 8, 60, 1.6, yaw=90)
    text("Harbour Light", -35.6, 90, 1.4)
    for (x, z), words, color in ((SPAWN, "SPAWN", (0.3, 1.0, 0.4)), (PORTAL["at"], "PORTAL to the Meadow", (0.75, 0.6, 1.0)), (ARRIVAL, "Arrival", (0.75, 0.6, 1.0))):
        disc(x, z, 1.0, color)
        text(words, x, z + 2.0, 1.6, color)
    disc(*GATHER[:2], GATHER[2], (0.3, 1.0, 0.4), ring=0.25)
    for n in NPCS:
        disc(*n["at"], 0.8, (1.0, 0.35, 0.3))
        text("Marla the Merchant", n["at"][0] + 1, n["at"][1] - 1.6, 1.4, (1.0, 0.6, 0.5))


def quick_light(samples):
    s = bpy.context.scene
    s.cycles.samples = samples


def relief(town, folder, small):
    preview.reset(1500, 1700, 24)
    sky()
    g = town.ground
    m = bpy.data.materials.new("heights")
    m.use_nodes = True
    nodes, links = m.node_tree.nodes, m.node_tree.links
    c = nodes.new("ShaderNodeVertexColor")
    c.layer_name = "kinds"
    links.new(c.outputs[0], nodes["Principled BSDF"].inputs["Base Color"])
    nodes["Principled BSDF"].inputs["Roughness"].default_value = 1
    stops = ((-6.5, (0.05, 0.12, 0.25)), (-0.7, (0.20, 0.45, 0.60)), (-0.5, (0.80, 0.70, 0.45)), (0.4, (0.62, 0.66, 0.36)), (3, (0.36, 0.55, 0.27)), (6, (0.58, 0.62, 0.28)), (9, (0.76, 0.58, 0.26)), (12, (0.66, 0.34, 0.18)), (14, (0.86, 0.80, 0.74)))
    top = int((beach.DEPTH * 0.5 + SEA_EDGE - tl.Z0) / tl.STEP)
    h = g.h[:top]
    col = np.stack([np.interp(h, [s[0] for s in stops], [s[1][k] for s in stops]) for k in range(3)] + [np.ones_like(h)], 2)
    grid_mesh("relief", tl.XS, tl.ZS[:top], h, m, col)
    draw_contours(g, 0.12, (0.05, 0.03, 0.02), 0.16)
    outlines(town, (0.02, 0.02, 0.02), width=0.3)
    for k, line in g.lines.items():
        for side in (-1, 1):
            p = line[:, :2]
            d = np.gradient(p, axis=0)
            d /= np.hypot(*d.T)[:, None]
            q = p + np.stack([-d[:, 1], d[:, 0]], 1) * side * STREETS[k]["width"] / 2
            ribbon([tuple(v) for v in q[::4]], 0.12, 0.2, plain("way", (0.95, 0.92, 0.85)), g)
    for x, z in ((-47, -45), (2, -14), (57, -58), (6, -94), (0, 34), (-46, 14), (39, -8), (59, -10), (-60, -72), (-22, -58), (22, -54), (45, -90), (-9, 5), (38, 20), (59, 14), (-30, 21)):
        text(f"{g.at(x, z):.1f} m", x, z, 2.2, (0.02, 0.02, 0.02), (1.0, 1.0, 1.0))
    for b in town.buildings:
        if b["id"] in ("church", "mill", "town_hall", "tavern", "warehouse", "gate", "forge", "tannery"):
            text(b["title"].replace(" (tavern)", "").replace("St. Brannoc's ", ""), b["x"], b["z"] + (3.6 if b["id"] == "church" else 0), 1.9, (0.25, 0.02, 0.02), (1.0, 1.0, 1.0))
    scale_bar(-60, 88)
    from_above(os.path.join(folder, "relief.png"), 750 if small else 1500, 1100 if small else 2200, (0, -12), 212)


def main(arguments):
    folder, names = os.path.abspath(arguments[0]), arguments[1:]
    small = "test" in names
    names = [n for n in names if n != "test"]
    os.makedirs(folder, exist_ok=True)
    town, check = tl.design()
    from town_people import build_people
    people = build_people(town, check)[0]
    want = lambda n: "all" in names or any(n == w or n.startswith(w) for w in names if not w.startswith("eye:"))
    if want("relief"):
        relief(town, folder, small)
    if want("plan") or want("routines"):
        preview.reset(1800, 2400, 24 if small else 64)
        scene(town, people, forest=True, grass=not small, figures=False)
        fixed = set(bpy.context.scene.objects)
        if want("plan"):
            draw_contours(town.ground, 0.3, (1.0, 0.95, 0.75), 0.10)
            label_town(town)
            scale_bar(-60, 88)
            from_above(os.path.join(folder, "plan.png"), 1000 if small else 2000, 1480 if small else 2960)
        if want("routines"):
            for o in [o for o in bpy.context.scene.objects if o not in fixed]:
                bpy.data.objects.remove(o)
            import town_people
            town_people.draw(town, people, sys.modules[__name__])
            scale_bar(-60, 88)
            from_above(os.path.join(folder, "routines.png"), 1000 if small else 2000, 1480 if small else 2960)
    views = [(n, v) for n, v in VIEWS.items() if want(n)]
    for k, n in enumerate(w for w in names if w.startswith("eye:")):
        v = [float(q) for q in n[4:].split(",")] + [1.7, 60][len(n[4:].split(",")) - 4:]
        views.append((f"free-{k + 1}", (v[0], v[1], v[4], v[2], v[3], 1.4, v[5])))
    if views:
        preview.reset(1920, 1080, 24 if small else 96)
        if small:
            bpy.context.scene.render.resolution_percentage = 50
        scene(town, people, grass=True)
        g = town.ground
        at = lambda x, z, y: y - 100 if y > 100 else y + (0.0 if beach.PIER_X - 1.6 < x < beach.PIER_X + 1.6 and z > 48 else g.at(min(max(x, tl.X0), tl.X1), min(max(z, tl.Z0), SEA_EDGE if z < 60 else z)))
        for n, (x, z, y, tx, tz, ty, field) in views:
            preview.shoot(os.path.join(folder, n + ".png"), (x, -z, at(x, z, y)), (tx, -tz, at(tx, tz, ty)), field)


if __name__ == "__main__":
    main(sys.argv[sys.argv.index("--") + 1 :])
