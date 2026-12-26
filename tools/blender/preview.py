"""Pictures of the exported models, lit like the game:

    blender -b --factory-startup --python tools/blender/preview.py -- OUT_FOLDER NAME...

NAME is a model, `back:NAME` for its other side, or a scene:
`village`, `village_front`, `village_street`, `style-reference`, `shore` (all views) or one of SHORE_VIEWS. The models are loaded from their glTF files.
"""

import json
import math
import os
import random
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import bpy  # noqa: E402
from mathutils import Matrix, Vector  # noqa: E402

import glb  # noqa: E402
import kit  # noqa: E402

loaded = {}


def reset(width, height, samples):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    loaded.clear()
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    try:
        preferences = bpy.context.preferences.addons["cycles"].preferences
        preferences.compute_device_type = "OPTIX"
        preferences.get_devices()
        for device in preferences.devices:
            device.use = device.type == "OPTIX"
        scene.cycles.device = "GPU"
    except (TypeError, KeyError):
        pass
    scene.cycles.samples = samples
    scene.cycles.use_denoising = True
    scene.cycles.max_bounces = 3
    scene.cycles.transparent_max_bounces = 24
    scene.render.resolution_x, scene.render.resolution_y = width, height
    scene.view_settings.view_transform = "Standard"
    # The game's light: direction (-0.5, -1, -0.6) with Y up, and its sky.
    sun = bpy.data.objects.new("Sun", bpy.data.lights.new("Sun", "SUN"))
    sun.data.energy = 0.9 * math.pi
    sun.data.color = (1.0, 0.95, 0.85)
    sun.data.angle = 0.02
    sun.rotation_euler = Vector((-0.5, 0.6, -1.0)).to_track_quat("-Z", "Y").to_euler()
    scene.collection.objects.link(sun)
    world = bpy.data.worlds.new("Sky")
    world.use_nodes = True
    nodes, links = world.node_tree.nodes, world.node_tree.links
    background = nodes["Background"]
    background.inputs[0].default_value = (0.30, 0.34, 0.42, 1)
    seen = nodes.new("ShaderNodeBackground")
    seen.inputs[0].default_value = (0.24, 0.47, 0.74, 1)
    path, mix = nodes.new("ShaderNodeLightPath"), nodes.new("ShaderNodeMixShader")
    links.new(path.outputs["Is Camera Ray"], mix.inputs[0])
    links.new(background.outputs[0], mix.inputs[1])
    links.new(seen.outputs[0], mix.inputs[2])
    links.new(mix.outputs[0], nodes["World Output"].inputs[0])
    scene.world = world


def load(name):
    if name not in loaded:
        before = set(bpy.data.objects)
        bpy.ops.import_scene.gltf(filepath=glb.file(os.path.join(kit.MODELS, name + ".gltf")))
        things = [o for o in bpy.data.objects if o not in before and o.type == "MESH"]
        for o in things:
            for slot in o.material_slots:
                slot.material.use_backface_culling = True
                culled(slot.material)
            o.matrix_world = o.matrix_world.copy()
        loaded[name] = [(o.data, o.matrix_world.copy()) for o in things]
        for o in [o for o in bpy.data.objects if o not in before]:
            bpy.data.objects.remove(o)
    return loaded[name]


def culled(material):
    """Cycles draws both sides; the game does not. Mistakes must be seen."""
    nodes, links = material.node_tree.nodes, material.node_tree.links
    out = next(n for n in nodes if n.type == "OUTPUT_MATERIAL")
    if not out.inputs[0].links or out.inputs[0].links[0].from_node.type == "MIX_SHADER":
        return
    shader = out.inputs[0].links[0].from_socket
    side, clear, mix = (nodes.new(n) for n in ("ShaderNodeNewGeometry", "ShaderNodeBsdfTransparent", "ShaderNodeMixShader"))
    links.new(side.outputs["Backfacing"], mix.inputs[0])
    links.new(shader, mix.inputs[1])
    links.new(clear.outputs[0], mix.inputs[2])
    links.new(mix.outputs[0], out.inputs[0])


def put(name, x=0.0, y=0.0, angle=0.0, scale=(1, 1, 1), z=0.0):
    if isinstance(scale, (int, float)):
        scale = (scale,) * 3
    place = Matrix.Translation((x, y, z)) @ Matrix.Rotation(math.radians(angle), 4, "Z") @ Matrix.Diagonal((*scale, 1))
    for mesh, own in load(name):
        o = bpy.data.objects.new(name, mesh)
        o.matrix_world = place @ own
        bpy.context.scene.collection.objects.link(o)


def ground(texture, corners, metres, z=0.0):
    mesh = bpy.data.meshes.new(texture)
    mesh.from_pydata([(x, y, z) for x, y in corners], [], [tuple(range(len(corners)))])
    layer = mesh.uv_layers.new(name="UV")
    for loop, (x, y) in zip(layer.data, corners):
        loop.uv = (x / metres, y / metres)
    m = bpy.data.materials.new(texture)
    m.use_nodes = True
    image = m.node_tree.nodes.new("ShaderNodeTexImage")
    image.image = bpy.data.images.load(os.path.join(kit.TEXTURES, texture + ".png"), check_existing=True)
    shader = m.node_tree.nodes["Principled BSDF"]
    shader.inputs["Roughness"].default_value = 1.0
    shader.inputs["Specular IOR Level"].default_value = 0.0
    m.node_tree.links.new(image.outputs[0], shader.inputs["Base Color"])
    mesh.materials.append(m)
    bpy.context.scene.collection.objects.link(bpy.data.objects.new(texture, mesh))


def square(half, x=0.0, y=0.0):
    return [(x - half, y - half), (x + half, y - half), (x + half, y + half), (x - half, y + half)]


def disc(radius, x=0.0, y=0.0, wobble=0.06):
    r = random.Random(3)
    return [(x + radius * (1 + r.uniform(-wobble, wobble)) * math.cos(a), y + radius * (1 + r.uniform(-wobble, wobble)) * math.sin(a))
            for a in [i * math.pi / 24 for i in range(48)]]


def shoot(path, eye, target, field=50.0):
    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    camera.location = eye
    camera.rotation_euler = (Vector(target) - Vector(eye)).to_track_quat("-Z", "Y").to_euler()
    camera.data.sensor_fit = "VERTICAL"
    camera.data.angle = math.radians(field)
    scene = bpy.context.scene
    scene.collection.objects.link(camera)
    scene.camera = camera
    scene.render.filepath = path
    bpy.ops.render.render(write_still=True)
    print("PICTURE", path, flush=True)


def single(folder, name):
    behind = name.startswith("back:")
    model = name.split(":")[-1]
    reset(960, 720, 48)
    put(model, angle=180 if behind else 0)
    corners = [own @ Vector(c) for mesh, own in load(model) for c in
               [(x, y, z) for x in (min(v.co.x for v in mesh.vertices), max(v.co.x for v in mesh.vertices))
                for y in (min(v.co.y for v in mesh.vertices), max(v.co.y for v in mesh.vertices))
                for z in (min(v.co.z for v in mesh.vertices), max(v.co.z for v in mesh.vertices))]]
    low = Vector([min(c[i] for c in corners) for i in range(3)])
    high = Vector([max(c[i] for c in corners) for i in range(3)])
    wet = low.z < -0.15  # Stands in water: its 0 is the water line, except for the pier.
    if wet:
        ground("ground_sand", square(60), 5.0, low.z + 0.3 if low.z < -0.5 else low.z - 0.4)
        water(-0.6 if model == "pier" else 0.0, square(60))
    elif model in SHORE:
        ground("ground_sand", square(60), 5.0)
    else:
        ground("ground_grass", square(60), 5.0)
    middle = (low + high) / 2
    if behind:
        middle.x, middle.y = -middle.x, -middle.y
    distance = (high - low).length * 0.5 / math.sin(math.radians(17)) * 0.92
    eye = middle + Vector((0.58, -0.75, 0.42)).normalized() * distance
    shoot(os.path.join(folder, model + ("_back" if behind else "") + ".png"), eye, middle, 34)


SHORE = {"boat_upturned", "rope_coil", "fishing_net", "fish_crate", "net_rack", "beach_pebbles", "beach_shells", "driftwood",
         "seaweed", "seaweed_washed", "grass_dune"}


def water(z, corners):
    """A plain, half clear, blue plane: it only shows where water will be."""
    mesh = bpy.data.meshes.new("water")
    mesh.from_pydata([(x, y, z) for x, y in corners], [], [tuple(range(len(corners)))])
    m = bpy.data.materials.new("water")
    m.use_nodes = True
    nodes, links = m.node_tree.nodes, m.node_tree.links
    flat, clear, mix = nodes.new("ShaderNodeBsdfDiffuse"), nodes.new("ShaderNodeBsdfTransparent"), nodes.new("ShaderNodeMixShader")
    flat.inputs[0].default_value = (0.06, 0.22, 0.34, 1)
    clear.inputs[0].default_value = (0.65, 0.88, 0.92, 1)
    mix.inputs[0].default_value = 0.55
    links.new(clear.outputs[0], mix.inputs[1])
    links.new(flat.outputs[0], mix.inputs[2])
    links.new(mix.outputs[0], next(n for n in nodes if n.type == "OUTPUT_MATERIAL").inputs[0])
    mesh.materials.append(m)
    bpy.context.scene.collection.objects.link(bpy.data.objects.new("water", mesh))


def shore():
    """Everything of shore_layout.json, with the edge of the town behind it."""
    with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "shore_layout.json"), encoding="utf-8") as f:
        data = json.load(f)
    for name, x, y, z, angle, scale in data["things"]:
        put(name, x, -z, angle, scale, y)
    water(-0.6, [(-400, -600), (400, -600), (400, 0), (-400, 0)])
    ground("ground_grass", [(-120, 0), (120, 0), (120, 100), (-120, 100)], 5.0)
    high = 6.32
    put("house_thatched", -16, 28, 0, (6 / 5, 4 / 4, 5.0 / high))
    put("house_stone", 16, 26, 0, (5 / 5, 5 / 4, 6.0 / high))
    put("tree_oak", -6, 16, 20)
    r = random.Random(4)
    for _ in range(60):
        put(r.choice(["grass_tuft", "grass_tall", "grass_tuft"]), r.uniform(-45, 45), r.uniform(0.5, 14), r.uniform(0, 360), r.uniform(0.8, 1.2))


# Eye and target in Blender's axes: the sea is at -Y; and the field of view.
SHORE_VIEWS = {
    "shore_plan": ((0.0, -30.0, 150.0), (0.0, -29.99, 0.0), 34),
    "shore_above": ((0.0, -78.0, 62.0), (0.0, -16.0, 0.0), 50),
    "shore_opening": ((7.0, 4.5, 3.4), (8.5, -16.0, -0.6), 60),
    "shore_back": ((8.6, -31.5, 2.6), (-6.0, -4.0, 0.0), 60),
    "shore_bay": ((8.6, -31.0, 2.6), (-32.0, -14.0, -0.4), 50),
    "shore_spit": ((8.6, -27.0, 2.6), (34.0, -18.0, -0.4), 50),
    "shore_from_west": ((-58.0, -5.0, 3.2), (-20.0, -17.0, -0.6), 55),
    "shore_from_east": ((58.0, -4.5, 3.2), (20.0, -17.0, -0.6), 55),
    "shore_rocks": ((-33.0, -10.0, 2.4), (-46.0, -20.0, -0.2), 55),
}


def village():
    r = random.Random(4)
    ground("ground_grass", square(120), 5.0)
    ground("ground_cobble", disc(11.5), 4.0, 0.012)
    ground("ground_dirt", [(-1.9, -60), (2.1, -60), (2.4, -30), (1.9, -10), (-2.0, -10), (-2.3, -30)], 4.0, 0.006)
    # The three houses of data/maps/town.toml, stretched as the game does. In
    # Blender's axes the map's z is -y.
    high = 6.32
    put("house", -16, -12, 0, (6 / 5, 4 / 4, 5.0 / high))
    put("house_stone", 16, -14, 0, (5 / 5, 5 / 4, 6.0 / high))
    put("house_thatched", -18, 14, 0, (5 / 5, 4 / 4, 4.74 / high))
    put("well", 6, 6, 0, 1.3 / 1.53)
    put("tree_oak", -6, -24, 20)
    put("tree_oak", 24, 10, 130)
    put("market_stall", -7.5, 7.5, 40)
    put("barrel", -9.8, 6.6)
    put("barrel", -10.4, 7.3)
    put("crate", -5.2, 9.6, 25)
    put("crate", -5.0, 9.5, 50, 0.7)
    put("lamp_post", 3.4, 10.4, 200)
    put("lamp_post", -4.0, -10.5, 0)
    put("signpost", 3.2, -11.4, 20)
    put("hay_bale", 10.2, -10.5, 30)
    put("hay_bale", 9.0, -12.2, 80)
    for i in range(5):
        put("fence", -26 + 2 * i, -20.5)
        put("fence", 10 + 2 * i, 17)
    for name, x, y, s in (("rock", 13, 3, 1.0), ("rock_flat", -13.5, 1.0, 1), ("rock_tall", 21, 4, 1.1)):
        put(name, x, y, r.uniform(0, 360), s)
    for x, y in ((-10.2, -7.2), (-21.5, -7.0), (10.2, -8.2), (-12.6, 9.4), (13.4, 1.4), (22, -8)):
        put("bush", x, y, r.uniform(0, 360), r.uniform(0.9, 1.3))
    for _ in range(420):
        a, q = r.uniform(0, 6.283), r.uniform(12, 32)
        x, y = q * math.cos(a), q * math.sin(a)
        if abs(x) < 2.6 and y < 0 or (abs(abs(x) - 16) < 7.5 and abs(abs(y) - 13) < 6):
            continue
        name = r.choices(["grass_tuft", "grass_tall", "flowers_red", "flowers_blue"], [10, 3, 1, 1])[0]
        put(name, x, y, r.uniform(0, 360), r.uniform(0.8, 1.3))
    for _ in range(240):
        a, q = r.uniform(0, 6.283), r.uniform(40, 85)
        x, y = q * math.cos(a), q * math.sin(a)
        put(r.choice(["tree", "tree_conifer", "tree_conifer"]), x, y, r.uniform(0, 360), r.uniform(1.0, 1.8))


def style_reference():
    """One picture that shows the common style."""
    ground("ground_grass", square(120), 5.0)
    ground("ground_cobble", disc(5.0, 1.5, -7.0), 4.0, 0.01)
    put("house", 0, 0, 0, (1.0, 1.0, 0.85))
    put("tree", -7.5, -3.0, 40, 1.1)
    put("tree_conifer", 8.5, 3.0, 0, 1.1)
    put("rock", -5.0, -8.0, 30)
    put("bush", -3.6, -5.2, 10)
    put("barrel", 3.6, -5.4)
    put("crate", 4.7, -5.6, 20)
    put("lamp_post", -1.9, -6.2, 0)
    for x, y in ((-6.2, -7.2), (-4.1, -8.6), (-5.9, -9.0), (6.6, -8.0), (7.2, -5.0)):
        put("grass_tuft", x, y, x * 90)
    put("flowers_red", -4.3, -6.6)


def main(arguments):
    # Blender would take a relative path from the root of the drive.
    folder, names = os.path.abspath(arguments[0]), arguments[1:]
    os.makedirs(folder, exist_ok=True)
    for name in names:
        if not name.startswith(("village", "shore_")) and name not in ("style-reference", "shore") or name == "shore_posts":
            single(folder, name)
    if "style-reference" in names:
        reset(1600, 900, 96)
        style_reference()
        shoot(os.path.join(folder, "style-reference.png"), (6.5, -19.0, 7.5), (0.3, -2.0, 1.6), 38)
    wanted = [n for n in SHORE_VIEWS if n in names or "shore" in names]
    if wanted:
        reset(1600, 900, 64)
        shore()
        for name in wanted:
            shoot(os.path.join(folder, name + ".png"), *SHORE_VIEWS[name])
    if any(n.startswith("village") for n in names):
        reset(1600, 900, 64)
        village()
        if "village" in names:
            shoot(os.path.join(folder, "village.png"), (4, 34, 15), (0, -4, 0))
        if "village_front" in names:
            shoot(os.path.join(folder, "village_front.png"), (-3, -30, 9), (-2, 4, 1.5), 60)
        if "village_street" in names:
            shoot(os.path.join(folder, "village_street.png"), (3.5, -1.5, 5.0), (-9.5, 9.0, 1.0), 60)


if __name__ == "__main__":
    main(sys.argv[sys.argv.index("--") + 1 :])
