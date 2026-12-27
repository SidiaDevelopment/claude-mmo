"""Pictures of town_buildings.py, as preview.py makes them:

    blender -b --factory-startup --python tools/blender/town_preview.py -- OUT_FOLDER NAME...

NAME is a model, `back:NAME` for its other side, `slope:NAME` on a hill, `lineup` for all of them in
rows with a figure of 1.8 m, or `all`.
"""

import math
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import bpy  # noqa: E402
from mathutils import Vector  # noqa: E402

import preview  # noqa: E402
import town_buildings  # noqa: E402

NOTES = town_buildings.notes()


def wide(name):
    outline = NOTES[name]["outline"]
    return outline["max"][0] - outline["min"][0]


SMALL = {"gravestone_round", "gravestone_cross", "gravestone_slab"}


def figure(x, y, z=0.0):
    """The player, 1.83 m high."""
    preview.load("player")
    # The importer adds a ball that stands for the bones.
    preview.loaded["player"] = [part for part in preview.loaded["player"] if not part[0].name.startswith("Icosphere")]
    preview.put("player", x, y, z=z)


def terrain(profile, across="y", half=300):
    """Grass with a height that changes along one axis: [(place, height)]."""
    if "ground_grass" not in bpy.data.materials:
        preview.ground("ground_grass", preview.square(0.01), 5.0, -50)
    points, uvs = [], []
    long = 0.0
    for i, (p, z) in enumerate(profile):
        long += math.dist((p, z), profile[i - 1]) if i else 0
        for q in (-half, half):
            points.append((p, q, z) if across == "y" else (q, p, z))
            uvs.append((long / 5, q / 5))
    mesh = bpy.data.meshes.new("terrain")
    mesh.from_pydata(points, [], [(2 * i, 2 * i + 2, 2 * i + 3, 2 * i + 1) for i in range(len(profile) - 1)])
    layer = mesh.uv_layers.new(name="UV")
    for loop, corner in zip(layer.data, mesh.loops):
        loop.uv = uvs[corner.vertex_index]
    mesh.materials.append(bpy.data.materials["ground_grass"])
    bpy.context.scene.collection.objects.link(bpy.data.objects.new("terrain", mesh))


def water(z, low, high, across="y"):
    m = bpy.data.materials.new("water")
    m.use_nodes = True
    shader = m.node_tree.nodes["Principled BSDF"]
    shader.inputs["Base Color"].default_value = (0.05, 0.20, 0.26, 1)
    shader.inputs["Roughness"].default_value = 0.08
    corners = [(low, -300), (high, -300), (high, 300), (low, 300)]
    mesh = bpy.data.meshes.new("water")
    mesh.from_pydata([(p, q, z) if across == "y" else (q, p, z) for p, q in corners], [], [(0, 1, 2, 3)])
    mesh.materials.append(m)
    bpy.context.scene.collection.objects.link(bpy.data.objects.new("water", mesh))


def land(name):
    """The ground a model is made for. Returns False for flat ground."""
    deep = NOTES[name]["outline"]["max"][1] - NOTES[name]["outline"]["min"][1]
    if name.startswith("bridge"):
        end, foot = (4.6, 3.2) if name == "bridge_stone" else (3.75, 2.4)
        terrain([(-300, 0), (-end, 0), (-foot, -1.9), (foot, -1.9), (end, 0), (300, 0)])
        water(-1.5, -4, 4)
    elif name == "boathouse":
        terrain([(-300, -3), (-14, -2.0), (-5.05, -0.02), (300, 0)], "x")
        water(-0.75, -300, -4, "x")
    elif name.startswith("terrace_wall"):
        terrain([(-300, 0), (0.0, 0), (0.02, 1.98), (300, 1.98)], "x")
    elif name.startswith("stairs"):
        half = deep / 2
        terrain([(-300, 0), (-half, 0), (half, half - 0.02), (300, half - 0.02)], "x")
    else:
        return False
    return True


def sails(name, x=0.0, y=0.0, z=0.0):
    if name == "mill":
        px, py, pz = NOTES["mill"]["marks"]["pivot"]
        preview.put("mill_sails", x + px, y - pz, z=z + py)


def single(folder, name):
    behind = name.startswith("back:")
    model = name.split(":")[-1]
    preview.reset(1280, 960, 64)
    note = NOTES[model]
    preview.put(model, angle=180 if behind else 0)
    if not behind:
        sails(model)
    sloping = name.startswith("slope:")
    if sloping:  # As steep as the foundations allow.
        half = wide(model) / 2
        terrain([(-300, 1.4), (-half - 4, 0.6), (half, -1.4), (half + 6, -2.0), (300, -2.0)])
    elif model != "mill_sails" and not land(model):
        preview.ground("ground_grass", preview.square(600), 5.0)
    out = note["outline"]
    if model not in SMALL and not sloping:
        figure((out["max"][0] + 0.8) if not behind else 1.0 - out["max"][0], -max(out["max"][1] - 1.0, 0.8) if not behind else out["min"][1] - 0.8)
    low = Vector((out["min"][0], -out["max"][1], 0 if model != "mill_sails" else note["below"]))
    high = Vector((out["max"][0], -out["min"][1], note["height"]))
    if behind:
        low, high = Vector((-high.x, -high.y, low.z)), Vector((-low.x, -low.y, high.z))
    if model == "mill":
        low.x, high.x, high.z = -5.5, 5.5, 16.0
    middle = (low + high) / 2
    distance = (high - low).length * 0.5 / math.sin(math.radians(17)) * 0.95
    eye = middle + Vector((0.55, -0.80, 0.17)).normalized() * distance
    preview.shoot(os.path.join(folder, model + ("_back" if behind else "_slope" if sloping else "") + ".png"), eye, middle, 34)


def lineup(folder):
    """The high ones behind; all doors face the camera."""
    rows = [["church", "town_hall", "tavern", "mill", "town_gate", "town_wall", "harbour_light"],
            ["warehouse", "house_tall", "house_terrace_a", "house_terrace_b", "house_terrace_a", "house_stair", "house_corner", "smokehouse", "harbour_crane", "market_hall"],
            ["barn", "stable", "forge", "woodcutter", "tannery", "bakehouse", "cottage", "fisher_hut", "boathouse"],
            ["churchyard_wall", "churchyard_gate", "gravestone_round", "gravestone_cross", "gravestone_slab", "tannery_frames", "tannery_vats", "fountain",
             "bridge_stone", "bridge_wood", "terrace_wall_end", "terrace_wall_2", "terrace_wall_4", "stairs_2", "stairs_4"]]
    preview.reset(2560, 1440, 96)
    preview.ground("ground_grass", preview.square(400), 5.0)
    for name in ("bridge_stone", "bridge_wood"):
        assert name in NOTES
    y = 0.0
    for row in rows:
        gap = lambda a, b: 0.0 if a.startswith("house_terrace") and b.startswith("house_terrace") or (a, b) == ("town_gate", "town_wall") else 1.6
        total = sum(wide(n) for n in row) + sum(gap(a, b) for a, b in zip(row, row[1:]))
        x = -total / 2
        deep = max(NOTES[n]["outline"]["max"][1] - NOTES[n]["outline"]["min"][1] for n in row)
        figure(x - 1.2, y)
        for i, name in enumerate(row):
            foot = NOTES[name]["outline"]
            # The fronts of a row stand in one line; bridges lie on the ground.
            z = 1.7 if name.startswith("bridge") else 0.0
            preview.put(name, x - foot["min"][0], y + foot["max"][1], z=z)
            sails(name, x - foot["min"][0], y + foot["max"][1], z)
            x += wide(name) + (gap(name, row[i + 1]) if i + 1 < len(row) else 0)
        if row is rows[0]:
            figure(0.0, y - 1.5)
        y -= {0: 17, 1: 17, 2: 13, 3: 0}[rows.index(row)]
    preview.shoot(os.path.join(folder, "lineup.png"), (12, -150, 62), (0, -14.5, 3.0), 25)


def main(arguments):
    folder, names = os.path.abspath(arguments[0]), arguments[1:]
    os.makedirs(folder, exist_ok=True)
    if "all" in names:
        names = list(NOTES) + ["lineup"]
    for name in names:
        if name == "lineup":
            lineup(folder)
        else:
            single(folder, name)


if __name__ == "__main__":
    main(sys.argv[sys.argv.index("--") + 1 :])
