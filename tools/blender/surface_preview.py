"""Pictures that show the relief of the textures, old and new side by side:

    blender -b --factory-startup --python tools/blender/surface_preview.py -- OUT_FOLDER OLD_FOLDER [NAME...]

OLD_FOLDER has earlier models with their textures/ (colours only). NAME is a
texture (`stone_wall`), `model:NAME`, or `proof`: the same relief once as real
geometry and once as a normal map, which must look alike. Each picture has the
old one on the left, the new one on the right.
"""

import math
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import bpy  # noqa: E402
import numpy as np  # noqa: E402
from mathutils import Matrix, Vector  # noqa: E402

import glb  # noqa: E402
import kit  # noqa: E402
import preview  # noqa: E402

# name: (metres, lies on the ground, tint)
PANELS = {"ground_grass": (5.0, True, None), "ground_dirt": (4.0, True, None), "ground_cobble": (4.0, True, None),
          "prop_stone_wall": (2.0, False, 0xA09685), "prop_roof_tiles": (2.0, False, 0xA45A44),
          "prop_stone_plain": (1.2, False, 0xA39A8B),
          "prop_plaster": (2.5, False, 0xE2D3B4), "prop_wood": (1.3, False, 0x8A5D36), "prop_thatch": (1.4, False, None),
          "prop_cloth": (1.6, False, None), "prop_paint": (1.0, False, 0x4F7F62), "prop_rock": (2.4, False, 0xA09685),
          "prop_bark": (1.2, False, None)}
GAME, LOW = (-0.5, 0.6, -1.0), (-1.0, 0.35, -0.28)  # Where the sun shines to.


def sun(direction):
    lamp = bpy.data.objects["Sun"]
    lamp.rotation_euler = Vector(direction).to_track_quat("-Z", "Y").to_euler()


def surface(folder, name, tint, maps):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    nodes, links = m.node_tree.nodes, m.node_tree.links
    shader = nodes["Principled BSDF"]
    shader.inputs["Roughness"].default_value = 1.0
    if not maps:
        shader.inputs["Specular IOR Level"].default_value = 0.0

    def picture(end, space):
        node = nodes.new("ShaderNodeTexImage")
        node.image = bpy.data.images.load(os.path.join(folder, name + end + ".png"))
        node.image.colorspace_settings.name = space
        return node.outputs[0]
    color = nodes.new("ShaderNodeVectorMath")
    color.operation = "MULTIPLY"
    links.new(picture("", "sRGB"), color.inputs[0])
    color.inputs[1].default_value = [c / 0.5 for c in kit.linear(tint)] if tint else (1, 1, 1)
    links.new(color.outputs[0], shader.inputs["Base Color"])
    if maps:
        bump = nodes.new("ShaderNodeNormalMap")
        links.new(picture("_n", "Non-Color"), bump.inputs["Color"])
        links.new(bump.outputs[0], shader.inputs["Normal"])
        split = nodes.new("ShaderNodeSeparateColor")
        links.new(picture("_orm", "Non-Color"), split.inputs[0])
        links.new(split.outputs["Green"], shader.inputs["Roughness"])
    return m


def panel(material, x, side, metres, flat):
    """Upright and facing the camera (-Y), or on the ground."""
    h = side / 2
    points = [(x - h, -h, 0), (x + h, -h, 0), (x + h, h, 0), (x - h, h, 0)] if flat else \
        [(x - h, 0, 0), (x + h, 0, 0), (x + h, 0, side), (x - h, 0, side)]
    mesh = bpy.data.meshes.new("panel")
    mesh.from_pydata(points, [], [(0, 1, 2, 3)])
    for loop, (u, v) in zip(mesh.uv_layers.new().data, ((0, 0), (1, 0), (1, 1), (0, 1))):
        loop.uv = (u * side / metres, v * side / metres)
    mesh.materials.append(material)
    bpy.context.scene.collection.objects.link(bpy.data.objects.new("panel", mesh))


def panels(folder, old, name):
    metres, flat, tint = PANELS[name]
    preview.reset(1000, 500, 48)
    side = 2.4
    if not os.path.exists(os.path.join(old, "textures", name + ".png")):
        old = kit.MODELS  # A new one: without and with its maps.
    for x, source, maps in ((-1.25, os.path.join(old, "textures"), False), (1.25, kit.TEXTURES, True)):
        panel(surface(source, name, tint, maps), x, side, metres, flat)
    path = lambda end: os.path.join(folder, f"{name}-{end}.png")
    if flat:
        views = (("low", LOW, (0, -2.6, 2.6), (0, -0.1, 0), 46), ("game", GAME, (0, -2.6, 2.6), (0, -0.1, 0), 46),
                 ("far", GAME, (0, -9.5, 7.0), (0, 0, 0), 13))
    else:
        views = (("low", (-1.0, 0.30, -0.35), (0, -3.4, 1.3), (0, 0, 1.2), 42), ("game", GAME, (0, -3.4, 1.3), (0, 0, 1.2), 42),
                 ("far", GAME, (0, -11.0, 5.0), (0, 0, 1.2), 13))
    for end, light, eye, target, field in views:
        sun(light)
        preview.shoot(path(end), eye, target, field)


def model(folder, old, name):
    for end, eye_at, light in (("close", 1.0, GAME), ("far", 2.6, GAME), ("low", 1.0, LOW)):
        preview.reset(1400, 700, 64)
        sun(light)
        things = []
        for source in (old, kit.MODELS):
            before = set(bpy.data.objects)
            bpy.ops.import_scene.gltf(filepath=glb.file(os.path.join(source, name + ".gltf")))
            new = [o for o in bpy.data.objects if o not in before and o.type == "MESH"]
            for o in new:
                for slot in o.material_slots:
                    slot.material.use_backface_culling = True
                    preview.culled(slot.material)
            things.append(new)
        corners = [o.matrix_world @ Vector(c) for o in things[0] for c in o.bound_box]
        low = Vector([min(c[i] for c in corners) for i in range(3)])
        high = Vector([max(c[i] for c in corners) for i in range(3)])
        step = (high.x - low.x) * 0.56 + 0.1
        for x, group in zip((-step, step), things):
            for o in group:
                o.matrix_world = Matrix.Translation((x, 0, 0)) @ o.matrix_world
        preview.ground("ground_grass", preview.square(60), 5.0, -0.002)
        size = (high - low).length
        away = max(size * 1.15, 1.2) * eye_at
        field = 50 if eye_at == 1.0 else 24
        preview.shoot(os.path.join(folder, f"model-{name}-{end}.png"), (0, low.y - away * 0.9, high.z * 0.5 + away * 0.42),
                      (0, 0, (low.z + high.z) * 0.46), field)


def proof(folder):
    """Left: the height map as real geometry. Right: the normal map, flat."""
    name, metres, depth = "ground_cobble", 4.0, 0.0421
    preview.reset(1000, 500, 64)
    image = bpy.data.images.load(os.path.join(kit.TEXTURES, name + "_h.png"))
    image.colorspace_settings.name = "Non-Color"
    n = image.size[0]
    values = np.empty(n * n * 4, np.float32)
    image.pixels.foreach_get(values)
    h = values.reshape(n, n, 4)[:, :, 0]  # The first row is the bottom.
    count = 700
    side = count * metres / n
    y, x = np.mgrid[0:count, 0:count]
    points = np.column_stack([(x.ravel() / count - 0.5) * side - side * 0.52, (y.ravel() / count - 0.5) * side,
                              h[:count, :count].ravel() * depth * 1.25])  # 1.25: the strength of the map.
    a = (y[:-1, :-1] * count + x[:-1, :-1]).ravel()
    faces = np.stack([a, a + 1, a + count + 1, a + count], 1)
    mesh = bpy.data.meshes.new("real")
    mesh.from_pydata(points.tolist(), [], faces.tolist())
    mesh.polygons.foreach_set("use_smooth", [True] * len(faces))
    gray = bpy.data.materials.new("gray")
    gray.use_nodes = True
    mesh.materials.append(gray)
    bpy.context.scene.collection.objects.link(bpy.data.objects.new("real", mesh))
    flat = surface(kit.TEXTURES, name, None, True)
    links = flat.node_tree.links
    for m in (gray, flat):
        shader = m.node_tree.nodes["Principled BSDF"]
        for key in ("Base Color", "Roughness"):
            for link in list(shader.inputs[key].links):
                m.node_tree.links.remove(link)
        shader.inputs["Base Color"].default_value = (0.5, 0.5, 0.5, 1)
        shader.inputs["Roughness"].default_value = 1.0
    panel(flat, side * 0.52, side, metres, True)
    for loop, (u, v) in zip(bpy.data.objects["panel"].data.uv_layers[0].data, ((0, 0), (1, 0), (1, 1), (0, 1))):
        loop.uv = (u * side / metres, v * side / metres)
    sun((1.0, -1.0, -0.9))  # From the upper left of the picture.
    preview.shoot(os.path.join(folder, "proof-light-from-upper-left.png"), (0, -0.01, 6.2), (0, 0, 0), 27)


def main(folder, old, *names):
    folder, old = os.path.abspath(folder), os.path.abspath(old)
    os.makedirs(folder, exist_ok=True)
    for name in names or [*PANELS, "proof"]:
        if name == "proof":
            proof(folder)
        elif name.startswith("model:"):
            model(folder, old, name[6:])
        else:
            panels(folder, old, name if name in PANELS else "prop_" + name)


if __name__ == "__main__":
    main(*sys.argv[sys.argv.index("--") + 1 :])
