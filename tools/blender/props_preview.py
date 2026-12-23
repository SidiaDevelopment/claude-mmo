"""Contact sheets of the models of props.py, each with a figure 1.8 m high:

    blender -b --factory-startup --python tools/blender/props_preview.py -- OUT_FOLDER [SHEET...]

SHEET is one of SHEETS, `street` or `street_square` (a small dressed corner) or
`only:NAME,NAME`. Without any: all of them. The models are loaded from their
glTF files and lit like the game's.
"""

import json
import math
import os
import random
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import bpy  # noqa: E402
from mathutils import Vector  # noqa: E402

import kit  # noqa: E402
import preview  # noqa: E402
import props  # noqa: E402
from preview import disc, ground, load, put, reset, shoot, square  # noqa: E402

with open(props.LIST, encoding="utf-8") as f:
    MODELS = {e["name"]: e for e in json.load(f)["models"]}


def of(category, *starts, but=()):
    names = [n for n, e in MODELS.items() if e["category"] == category]
    if starts:
        names = [n for n in names if n.startswith(starts)]
    return [n for n in names if not n.startswith(tuple(but))] if but else names


WALL = ("wall", "sill")
STREET = ("lamp", "wall_lantern", "sign", "banner", "bunting", "maypole", "statue", "laundry")
SHEETS = {  # name: (models, width of the rows in metres)
    "fences_1": (lambda: of("fences", "fence_picket", "fence_rail", "fence_wattle"), 21),
    "fences_2": (lambda: of("fences", "wall_dry", "hedge", "railing"), 21),
    "carts": (lambda: of("carts"), 15),
    "vessels_1": (lambda: [n for n in of("vessels") if MODELS[n]["mount"] == "ground" and not n.startswith(("basket", "bucket", "tub"))], 9),
    "vessels_2": (lambda: [n for n in of("vessels") if MODELS[n]["mount"] != "ground" or n.startswith(("basket", "bucket", "tub"))], 8),
    "flowers": (lambda: of("plants", "flower", "patch", "rose_bush"), 11),
    "plants_beds": (lambda: of("plants", "bed", "row", "herb", "tree", "shrub", "wall_foot"), 17),
    "plants_walls": (lambda: of("plants", "trellis", "ivy", "vine"), 16),
    "market_1": (lambda: of("market", "stall", "notice", "table", "bench", "stool", "barrels", "crates", "sacks", "firewood", "pump", "ladder", "chopping"), 18),
    "market_2": (lambda: of("market", *STREET), 20),
    "market_3": (lambda: of("market", but=STREET + ("stall", "notice", "table", "bench", "stool", "barrels", "crates", "sacks", "firewood", "pump", "ladder", "chopping")), 15),
    "harbour": (lambda: of("harbour"), 14),
    "paving": (lambda: of("paving"), 12),
}


def figure(x, y, angle=0.0, z=0.0):
    """1.8 m high. The importer adds a ball that stands for its bones."""
    load("player")
    preview.loaded["player"] = [(mesh, own) for mesh, own in preview.loaded["player"] if not mesh.name.startswith("Icosphere")]
    put("player", x, y, angle, 1.8 / 1.83, z)


def label(text, x, y, size):
    curve = bpy.data.curves.new(text, "FONT")
    curve.body, curve.size, curve.align_x = text, size, "CENTER"
    thing = bpy.data.objects.new(text, curve)
    thing.location = (x, y, 0.012)
    m = bpy.data.materials.get("label") or bpy.data.materials.new("label")
    m.use_nodes = True
    m.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = (0.02, 0.02, 0.02, 1)
    m.node_tree.nodes["Principled BSDF"].inputs["Roughness"].default_value = 1
    curve.materials.append(m)
    bpy.context.scene.collection.objects.link(thing)


def wall(x0, x1, y, high, corner=None):
    """A plain plastered wall with its front at y."""
    mesh = bpy.data.meshes.new("wall")
    deep = 0.25 if corner is None else corner
    p = [(x, y + d, z) for z in (0, high) for x, d in ((x0, 0), (x1, 0), (x1, deep), (x0, deep))]
    mesh.from_pydata(p, [], [(0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7), (4, 5, 6, 7)])
    m = bpy.data.materials.get("plain wall") or bpy.data.materials.new("plain wall")
    m.use_nodes = True
    m.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = (0.55, 0.45, 0.31, 1)
    m.node_tree.nodes["Principled BSDF"].inputs["Roughness"].default_value = 1
    mesh.materials.append(m)
    bpy.context.scene.collection.objects.link(bpy.data.objects.new("wall", mesh))


def rows_of(names, width):
    rows, row, used = [], [], 0.0
    for name in names:
        w = (0.9 if name == "player" else MODELS[name]["size"]["x"]) + 0.35
        if row and used + w > width:
            rows.append(row)
            row, used = [], 0.0
        row.append((name, w))
        used += w
    return rows + [row]


def sheet(path, names, width):
    reset(2200, 1500, 40)
    y, top, text = 0.0, 0.0, width / 130
    rows = rows_of(["player"] + names, width)
    for row in rows:
        room = (width - sum(w for _, w in row)) / len(row)
        x = -width / 2
        entry = lambda n: MODELS.get(n, {"min": [-0.4, 0, -0.3], "max": [0.4, 1.8, 0.3], "mount": "ground", "size": {"height": 1.8}})
        deep = max(max(entry(n)["max"][2], 0.2) for n, _ in row)
        back = max(-entry(n)["min"][2] for n, _ in row)
        tall = max(entry(n)["max"][1] - min(entry(n)["min"][1], 0) for n, _ in row)
        if any(entry(n)["mount"] in WALL for n, _ in row):
            tall += 0.6
        y -= back + (0.0 if y == 0 else 0.95 * tall)
        for name, w in row:
            e = entry(name)
            w += room
            cx = x + w / 2 - (e["min"][0] + e["max"][0]) / 2
            lift = 0.0
            if e["mount"] in ("hung", "sill") or (e["mount"] == "wall" and e["min"][1] < -0.3):
                lift = 0.35 - e["min"][1]
            if e["mount"] in WALL:
                high = max(e["max"][1] + lift + 0.25, 1.2)
                if "corner" in name:
                    wall(cx + e["min"][0] - 0.05, cx, y, high, -e["min"][2] + 0.05)
                else:
                    wall(cx + e["min"][0] - 0.08, cx + e["max"][0] + 0.08, y, high)
            figure(cx, y) if name == "player" else put(name, cx, y, 0, 1, lift)
            label("1.8 m" if name == "player" else name, x + w / 2, y - e["max"][2] - text * 1.5, text)
            x += w
        top = max(top, tall if y > -tall else 0)
        y -= deep + text * 2.4
    ground("ground_grass" if "paving" not in path else "ground_dirt", square(80), 5.0)
    # A camera without perspective, so that the figure is right for all.
    pitch = math.radians(36)
    first = max((MODELS[n]["max"][1] if n in MODELS else 1.8) for n, _ in rows[0])
    high = (first * math.cos(pitch), y * math.sin(pitch))
    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    camera.data.type = "ORTHO"
    camera.data.clip_end = 300
    away = Vector((0, -math.cos(pitch), math.sin(pitch)))
    up = Vector((0, math.sin(pitch), math.cos(pitch)))
    high = (high[0] + 0.3, high[1])
    scene = bpy.context.scene
    tall = (high[0] - high[1]) * 1.04
    camera.data.ortho_scale = max(width * 1.03, tall)
    scene.render.resolution_x = 2200
    scene.render.resolution_y = min(2200, round(2200 * tall / camera.data.ortho_scale))
    if tall > width * 1.03:
        scene.render.resolution_x, scene.render.resolution_y = round(2200 * width * 1.03 / tall), 2200
    camera.location = up * (high[0] + high[1]) / 2 + away * 90
    camera.rotation_euler = (-away).to_track_quat("-Z", "Y").to_euler()
    scene.collection.objects.link(camera)
    scene.camera = camera
    scene.render.filepath = path
    bpy.ops.render.render(write_still=True)
    print("PICTURE", path, flush=True)


def main(arguments):
    folder, wanted = os.path.abspath(arguments[0]), arguments[1:]
    os.makedirs(folder, exist_ok=True)
    for name in wanted or [*SHEETS, "street", "street_square"]:
        if name.startswith("only:"):
            names = name[5:].split(",")
            sheet(os.path.join(folder, "only.png"), names, max(3.5, min(12, sum(MODELS[n]["size"]["x"] + 0.4 for n in names) * 0.6 + 1)))
        elif name in SHEETS:
            names, width = SHEETS[name]
            if names():
                sheet(os.path.join(folder, name + ".png"), names(), width)
        else:
            VIEWS[name](os.path.join(folder, name + ".png"))


def rect(x0, y0, x1, y1):
    return [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]


def chain(kind, x, y, angle, count, end=True, every=()):
    """Sections one after the other from (x, y); 0 degrees runs along +X."""
    a = math.radians(angle)
    for i in range(count):
        put(kind + every[i] if i < len(every) else kind, x + 2 * i * math.cos(a), y + 2 * i * math.sin(a), angle)
    if end:
        put(kind + "_post", x + 2 * count * math.cos(a), y + 2 * count * math.sin(a), angle)


def on_wall(name, x, y, z, angle=0.0, size=1.0):
    put(name, x, y, angle, size, z)


def dressed():
    """A corner of the town made of the old houses and these props."""
    r = random.Random(11)
    ground("ground_grass", square(120), 5.0)
    ground("ground_cobble", rect(-14, -9, 15, 0.6), 4.0, 0.012)
    ground("ground_cobble", rect(-2.2, 0, 2.4, 30), 4.0, 0.011)
    ground("ground_dirt", rect(-40, -9.8, 40, -8.6), 4.0, 0.006)
    # Fronts at y = 1: a timber house left of the lane, a stone one right.
    put("house", -7.0, 4.6, 0, (6 / 5, 1, 5.0 / 6.32))
    put("house_stone", 7.6, 5.2, 0, (1, 5 / 4, 6.0 / 6.32))
    put("house_thatched", 0.5, 24.0, 0, (1, 1, 4.74 / 6.32))
    fronts = [preview_front(n, x, y, s) for n, x, y, s in (("house", -7.0, 4.6, 1), ("house_stone", 7.6, 5.2, 5 / 4))]
    left, right = fronts
    for x0 in (-13.0, 3.4):
        for i in range(4 if x0 < 0 else 5):
            put("kerb", x0 + 2 * i, -0.2)
    # Left: the tavern.
    on_wall("sign_bracket", -9.6, left, 2.9)
    put("sign_tavern", -9.6, left - 0.52, 90, 1, 2.88)
    put("table_long", -11.4, -1.6, 8)
    put("table_round", -7.4, -2.0, 20)
    put("barrels_a", -4.1, 0.2, 10)
    put("bench", -5.6, left - 0.35)
    for name, x in (("pots_a", -3.0), ("tub_flowers", -8.6)):
        if name in MODELS:
            put(name, x, left - 0.5)
    # Right: the baker.
    on_wall("sign_bracket", 9.6, right, 2.9)
    put("sign_baker", 9.6, right - 0.52, 90, 1, 2.88)
    on_wall("wall_lantern_iron", 5.4, right, 2.75)
    on_wall("ivy_column", 11.4, right, 0.0)
    put("bed_cottage", 5.2, right - 0.75)
    put("bed_lavender", 9.9, right - 0.6)
    put("sacks_a", 11.6, 0.0)
    # Over the lane.
    put("bunting", -2.3, 0.1, 0, (0.88, 1, 1), 3.05)
    put("bunting_lanterns", -2.2, 5.5, 0, (0.85, 1, 1), 2.95)
    put("laundry_line", 0.1, 9.5, 0, 1, 3.1)
    put("lamp_iron", 2.9, -0.7)
    put("lamp_double", -8.2, -7.4)
        # The street.
    put("stall_vegetables", 4.6, -5.4, -90 + 60)
    put("stall_fish", 8.8, -5.9, 10)
    put("hand_cart_sacks", -4.6, -5.2, 60)
    put("crates_open", 7.0, -3.4, 20)
    put("basket_apples", 3.0, -3.9)
    put("pump", -11.4, -5.6, 60)
    put("notice_board", 13.2, -1.6, -25)
    put("cat", 6.6, -4.0, 40)
    put("chickens", 1.0, 3.6, 30)
    put("drain", 0.3, -1.6)
    put("banner_blue", 12.6, -5.8)
    # A garden in front, fences at the sides.
    chain("fence_picket", -13.0, -10.0, 0, 5, every=("", "_b"))
    chain("wall_dry", 3.2, -10.2, 0, 5, every=("", "", "_b"))
    chain("hedge", -14.6, -8.0, 90, 4, end=False)
    for x, name in ((-12.2, "patch_poppy"), (-10.6, "patch_daisy"), (-9.0, "flower_sunflowers"), (-7.4, "patch_foxglove"), (-5.8, "patch_marigold"), (4.4, "patch_lavender"), (6.2, "rose_bush_pink"), (8.2, "patch_tulip"),
                    (10.2, "patch_bluebell")):
        put(name, x, -11.0, r.uniform(0, 360) if "sun" not in name else 0)
    put("tree_apple", 16.5, 3.0, 40)
    put("tree_plum", -16.6, 4.0, 200)
    put("beehives", 17.5, -3.5, -30)
    put("hay_rick_small", -17.5, -4.0)
    figure(-0.6, -4.4, 25)
    figure(6.0, -7.2, 150)
    for _ in range(70):
        put(r.choice(["tree", "tree_oak", "tree_conifer"]), r.uniform(-60, 60), r.uniform(34, 75), r.uniform(0, 360), r.uniform(1.0, 1.6))
    for _ in range(260):
        x, y = r.uniform(-30, 30), r.uniform(-20, -11.6)
        put("grass_tuft", x, y, r.uniform(0, 360), r.uniform(0.8, 1.3))


def preview_front(name, x, y, deep):
    """Where the wall of an old house is, below its eaves."""
    load(name)
    return y + min(v.co.y for mesh, _ in preview.loaded[name] for v in mesh.vertices if 1.0 < v.co.z < 2.0) * deep


def street(path):
    reset(1920, 1080, 96)
    dressed()
    shoot(path, (-3.0, -20.5, 5.4), (1.4, 0.0, 1.3), 27)


def street_square(path):
    reset(1920, 1080, 96)
    dressed()
    shoot(path, (-19.0, -17.0, 8.0), (0.5, -2.2, 0.6), 27)


VIEWS = {"street": street, "street_square": street_square}

if __name__ == "__main__":
    main(sys.argv[sys.argv.index("--") + 1 :])
