"""Shows a finished bake as the game puts it together: colour of the surface x
(sun with shadows + baked light), next to the same with the plain ambient
light. Reads the written files, so it also checks rectangles and probes.

    blender -b --factory-startup --python tools/blender/bake/preview.py -- LAYOUT_FOLDER BAKED_FOLDER PICTURES MAP [VIEW...]
"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import bpy  # noqa: E402
import numpy as np  # noqa: E402
from mathutils import Vector  # noqa: E402

import bake  # noqa: E402
import world  # noqa: E402

# Eye and target in the axes of the game, and the vertical field of view.
VIEWS = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "views.json"), encoding="utf-8"))


class Probes:
    def __init__(self, path):
        with open(path, encoding="utf-8") as f:
            d = json.load(f)
        nx, ny, nz = d["counts"]
        self.origin, self.spacing, self.counts = np.array(d["origin"]), np.array(d["spacing"]), np.array([nx, ny, nz])
        self.colors = np.array(d["colors"]).reshape(nz, ny, nx, 6, 3)

    def at(self, point):
        g = np.clip((np.array(point) - self.origin) / self.spacing, 0, self.counts - 1)
        low = np.minimum(g.astype(int), self.counts - 2)
        f = g - low
        total = 0.0
        for dx in (0, 1):
            for dy in (0, 1):
                for dz in (0, 1):
                    w = (f[0] if dx else 1 - f[0]) * (f[1] if dy else 1 - f[1]) * (f[2] if dz else 1 - f[2])
                    total = total + w * self.colors[low[2] + dz, low[1] + dy, low[0] + dx]
        return total


def shade(material, light, lightmap):
    """Replaces a material of the bake by what the game does and returns a
    function to switch the picture. An object with baked = 1 takes the light
    map, others their six colours."""
    m, _, out, _ = material
    nodes, links = m.node_tree.nodes, m.node_tree.links
    diffuse = next(n for n in nodes if n.type == "BSDF_DIFFUSE" and n.inputs["Color"].is_linked)
    albedo = diffuse.inputs["Color"].links[0].from_socket

    def attribute(name):
        n = nodes.new("ShaderNodeAttribute")
        n.attribute_type, n.attribute_name = "OBJECT", name
        return n

    def math(kind, a, b):
        n = nodes.new("ShaderNodeMath")
        n.operation = kind
        for i, v in enumerate((a, b)):
            if isinstance(v, (int, float)):
                n.inputs[i].default_value = v
            else:
                links.new(v, n.inputs[i])
        return n.outputs[0]

    def vector(kind, a, b):
        n = nodes.new("ShaderNodeVectorMath")
        n.operation = kind
        links.new(a, n.inputs[0])
        links.new(b, n.inputs["Scale" if kind == "SCALE" else 1])
        return n.outputs[0]

    def mix(f, a, b):
        n = nodes.new("ShaderNodeMix")
        n.data_type = "RGBA"
        links.new(f, n.inputs[0])
        for i, v in ((6, a), (7, b)):
            if isinstance(v, tuple):
                n.inputs[i].default_value = (*v, 1)
            else:
                links.new(v, n.inputs[i])
        return n.outputs[2]
    geometry = nodes.new("ShaderNodeNewGeometry")
    n = nodes.new("ShaderNodeSeparateXYZ")
    links.new(geometry.outputs["Normal"], n.inputs[0])
    total = None  # The six colours, weighted by the squares.
    for axis, sign, name in (("X", 1, "a0"), ("X", -1, "a1"), ("Z", 1, "a2"), ("Z", -1, "a3"), ("Y", -1, "a4"), ("Y", 1, "a5")):
        weight = math("MAXIMUM", math("MULTIPLY", n.outputs[axis], sign), 0.0)
        part = vector("SCALE", attribute(name).outputs["Vector"], math("MULTIPLY", weight, weight))
        total = part if total is None else vector("ADD", total, part)
    picture = nodes.new("ShaderNodeTexImage")
    picture.image = lightmap
    picture.extension = "EXTEND"
    where = nodes.new("ShaderNodeUVMap")
    where.uv_map = "Atlas"
    links.new(where.outputs[0], picture.inputs[0])
    baked = mix(attribute("baked").outputs["Fac"], total, picture.outputs["Color"])
    up = math("ADD", math("MULTIPLY", n.outputs["Z"], 0.5), 0.5)
    flat = mix(up, tuple(light["ground_light"]), tuple(light["sky_light"]))
    white = nodes.new("ShaderNodeRGB")
    white.outputs[0].default_value = (1, 1, 1, 1)
    emission = nodes.new("ShaderNodeEmission")
    links.new(vector("MULTIPLY", albedo, baked), emission.inputs[0])
    add = nodes.new("ShaderNodeAddShader")
    links.new(diffuse.outputs[0], add.inputs[0])
    links.new(emission.outputs[0], add.inputs[1])
    only = nodes.new("ShaderNodeEmission")
    links.new(baked, only.inputs[0])
    # The game does not draw back faces.
    hidden, hole = nodes.new("ShaderNodeMixShader"), nodes.new("ShaderNodeBsdfTransparent")
    path = nodes.new("ShaderNodeLightPath")
    links.new(math("MULTIPLY", geometry.outputs["Backfacing"], path.outputs["Is Camera Ray"]), hidden.inputs[0])
    links.new(hole.outputs[0], hidden.inputs[2])
    cut = next((x for x in nodes if x.type == "MATH" and x.operation == "GREATER_THAN"), None)
    last = hidden
    if cut:
        leaf = nodes.new("ShaderNodeMixShader")
        links.new(cut.outputs[0], leaf.inputs[0])
        links.new(hole.outputs[0], leaf.inputs[1])
        links.new(hidden.outputs[0], leaf.inputs[2])
        last = leaf
    links.new(last.outputs[0], out.inputs[0])

    def switch(mode):
        links.new((only if mode == "light" else add).outputs[0], hidden.inputs[1])
        if mode != "light":
            links.new(vector("MULTIPLY", albedo, flat if mode == "flat" else baked), emission.inputs[0])
    return switch


def main(layouts, baked, pictures, name, wanted):
    layouts, baked, pictures = (os.path.abspath(p) for p in (layouts, baked, pictures))
    os.makedirs(pictures, exist_ok=True)
    layout = world.Layout(layouts, name, os.path.join(bake.ROOT, "assets", "models"))
    with open(os.path.join(baked, name + ".lightmap.json"), encoding="utf-8") as f:
        file = json.load(f)
    width, height = file["size"]
    sizes = {k: r["scale"][0] * width for k, r in file["rectangles"].items()}
    places = {k: (r["offset"][0] * width, r["offset"][1] * height) for k, r in file["rectangles"].items()}
    scene = world.reset(48)
    receiver, materials = world.build(scene, layout, places, sizes, width, height)
    lightmap = bpy.data.images.load(os.path.join(baked, file["image"]))
    lightmap.colorspace_settings.name = "Linear Rec.709"
    probes = Probes(os.path.join(baked, name + ".probes.json"))
    receiver["baked"] = 1.0
    for o in scene.objects:
        if o.type == "MESH" and o != receiver:
            o["baked"] = 0.0
            x, y, z = o.matrix_world.translation
            for i, c in enumerate(probes.at((x, z + 1.0, -y))):
                o[f"a{i}"] = tuple(float(v) for v in c)
    world.lights(scene, layout.light, sky=False, sun=True)
    background = scene.world.node_tree.nodes["Background"]
    for link in list(background.inputs[1].links):
        scene.world.node_tree.links.remove(link)
    background.inputs[0].default_value = (*layout.light["sky_color"], 1)
    background.inputs[1].default_value = 1.0
    scene.world.cycles_visibility.diffuse = False
    switches = [shade(m, layout.light, lightmap) for m in materials.known.values()]
    scene.cycles.max_bounces = scene.cycles.diffuse_bounces = 0
    scene.cycles.use_denoising = True
    scene.view_settings.exposure = float(np.log2(layout.light["exposure"]))
    scene.render.resolution_x, scene.render.resolution_y = 1280, 720
    scene.render.image_settings.file_format = "PNG"
    camera = bpy.data.objects.new("camera", bpy.data.cameras.new("camera"))
    camera.data.sensor_fit = "VERTICAL"
    camera.data.clip_end = 500
    scene.collection.objects.link(camera)
    scene.camera = camera
    for view, (eye, target, field) in VIEWS[name].items():
        if wanted and view not in wanted:
            continue
        a, b = (Vector((p[0], -p[2], p[1])) for p in (eye, target))
        camera.location = a
        camera.rotation_euler = (a - b).to_track_quat("Z", "Y").to_euler()
        camera.data.angle = np.radians(field)
        for mode in ("baked", "flat", "light"):
            for switch in switches:
                switch(mode)
            scene.render.filepath = os.path.join(pictures, f"{name}-{view}-{mode}.png")
            bpy.ops.render.render(write_still=True)
    print("PREVIEW done", flush=True)


if __name__ == "__main__":
    given = sys.argv[sys.argv.index("--") + 1 :]
    main(*given[:4], given[4:])
