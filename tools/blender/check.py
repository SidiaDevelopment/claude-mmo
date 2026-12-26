"""Checks every exported world model by loading it again:

    blender -b --factory-startup --python tools/blender/check.py

Size and pivot, triangles, both UV sets, overlaps in the light map set, faces
seen from the wrong side, textures and their paths, material slots, tangents;
then the texture maps. Ends with an error if something is wrong.

    ... check.py -- OLD_FOLDER

also makes sure that positions, normals and light map UVs are still those of the
models in OLD_FOLDER, which baked light maps rely on.

    ... check.py -- --props [NAME,NAME]

checks only the models of props.py; their sizes are in props.json.
"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import bpy  # noqa: E402
import numpy as np  # noqa: E402

import glb  # noqa: E402
import kit  # noqa: E402
import props  # noqa: E402
import surface  # noqa: E402
import textures as painters  # noqa: E402
import town_buildings  # noqa: E402

# Largest triangle count and the size in the game's axes (x, up, z), +-5 cm.
EXPECTED = {
    "house": (13000, (11.13, 6.32, 9.37)),
    "house_stone": (13000, (11.17, 6.32, 9.09)),
    "house_thatched": (13000, (11.10, 6.32, 9.20)),
    "well": (5000, (3.01, 3.08, 2.64)),
    "tree": (5000, (3.93, 4.96, 3.65)),
    "tree_conifer": (5000, (4.33, 6.00, 4.65)),
    "tree_oak": (5000, (6.20, 6.54, 6.10)),
    "tree_oak_trunk": (5000, (3.32, 3.97, 3.10)),
    "tree_oak_crown": (5000, (6.04, 4.27, 6.31)),
    "rock": (5000, (1.79, 1.10, 1.45)),
    "rock_flat": (5000, (2.51, 0.92, 1.66)),
    "rock_tall": (5000, (1.68, 2.00, 1.37)),
    "bush": (1600, (1.86, 1.16, 1.56)),
    "grass_tuft": (1500, (0.61, 0.44, 0.57)),
    "grass_tall": (1500, (0.70, 0.80, 0.70)),
    "flowers_red": (1500, (0.85, 0.52, 0.54)),
    "flowers_blue": (1500, (0.80, 0.52, 0.59)),
    "fence": (1500, (2.00, 0.99, 0.21)),
    "market_stall": (3000, (2.80, 2.67, 1.88)),
    "barrel": (1500, (0.72, 0.95, 0.71)),
    "crate": (1600, (0.80, 0.80, 0.80)),
    "lamp_post": (1500, (0.98, 2.96, 0.46)),
    "signpost": (1500, (1.65, 2.35, 0.49)),
    "hay_bale": (1500, (1.16, 1.32, 1.37)),
    "beach_west": (18000, (40.00, 6.60, 76.00)),
    "beach_middle": (18000, (40.00, 6.63, 76.00)),
    "beach_east": (18000, (40.00, 6.82, 76.00)),
    "beach_outer": (4500, (60.00, 6.57, 76.00)),
    "pier": (19000, (3.72, 6.33, 21.99)),
    "boat": (4000, (1.66, 0.98, 4.69)),
    "boat_sail": (4000, (1.66, 3.28, 4.69)),
    "boat_upturned": (3000, (2.08, 0.94, 4.69)),
    "rope_coil": (1700, (0.93, 0.16, 0.90)),
    "fishing_net": (1500, (1.35, 0.39, 1.41)),
    "fish_crate": (1500, (0.84, 0.27, 0.56)),
    "net_rack": (2500, (3.90, 1.99, 1.31)),
    "shore_posts": (1500, (2.11, 2.71, 0.83)),
    "sea_rock": (1500, (2.89, 1.79, 1.88)),
    "sea_rock_flat": (1500, (2.91, 1.09, 1.84)),
    "rock_ledge": (4000, (7.34, 2.95, 5.05)),
    "beach_stones": (2500, (2.40, 0.35, 2.03)),
    "breakwater": (9000, (6.64, 3.46, 6.75)),
    "beach_pebbles": (1500, (1.44, 0.10, 1.07)),
    "beach_shells": (1500, (1.33, 0.07, 0.86)),
    "driftwood": (1500, (2.82, 0.58, 1.03)),
    "seaweed": (100, (0.63, 0.85, 0.60)),
    "seaweed_washed": (100, (1.30, 0.10, 1.11)),
    "grass_dune": (100, (0.64, 0.74, 0.62)),
}
FOLIAGE = {"leaves", "needles", "plants", "garden", "net", "seaweed", "turf"}
FLOATS = {"tree_oak_crown", "seaweed_washed"}
# Reach below 0, which is the water line, the deck or the ground of the town.
SINKS = {"beach_west", "beach_middle", "beach_east", "beach_outer", "pier", "boat", "boat_sail", "shore_posts", "sea_rock",
         "sea_rock_flat", "rock_ledge", "beach_stones", "breakwater"}
# Empty nodes that the game looks for.
FLOAT_MARKS = {"float_fl", "float_fr", "float_bl", "float_br", "moor"}
MARKS = {"boat": FLOAT_MARKS, "boat_sail": FLOAT_MARKS,
         "pier": {"lantern_1", "lantern_2", "moor_1", "moor_2", "moor_3", "moor_4"}}

# town_buildings.py notes the sizes and marks of its models itself.
for _name, _note in town_buildings.notes().items():
    (_x0, _z0), (_x1, _z1) = _note["outline"]["min"], _note["outline"]["max"]
    EXPECTED[_name] = (town_buildings.LIMITS[_name], (_x1 - _x0, _note["height"] - _note["below"], _z1 - _z0))
    MARKS[_name] = set(_note["marks"])
    (FLOATS if _name == "mill_sails" else SINKS).add(_name)
PROPS = {}
if os.path.exists(props.LIST):
    with open(props.LIST, encoding="utf-8") as f:
        PROPS = {e["name"]: e for e in json.load(f)["models"]}
for name, e in PROPS.items():
    EXPECTED[name] = (props.SPECS[name]["limit"], (e["size"]["x"], e["max"][1] - e["min"][1], e["size"]["z"]))
    MARKS[name] = set(e.get("empties", ()))
    if e["min"][1] < -0.002 or e["mount"] != "ground":
        SINKS.add(name)


def fits_its_place(name, low, high):
    """What the layout of the town relies on. Blender's axes."""
    e, problems = PROPS[name], []
    if e["category"] == "fences" and low[2] > -0.45:
        problems.append(f"only {-low[2]:.2f} m in the ground")
    if e["category"] == "fences" and name.split("_")[-1] in ("picket", "rail", "wattle", "dry", "hedge", "iron", "b", "up", "down"):
        leaves = 0.25 if "hedge" in name else 0.0  # They may mix with those of the next section.
        if not (-0.35 - leaves < low[0] <= 0 and 1.98 <= high[0] <= 2.1 + leaves):
            problems.append(f"does not chain: x {low[0]:.2f}..{high[0]:.2f}")
    if e["mount"] in ("wall", "sill") and high[1] > 0.03 and "corner" not in name:
        problems.append(f"{high[1]:.2f} m inside the wall")
    if e["mount"] == "hung" and high[2] > 0.06:
        problems.append("above its hook")
    if e["mount"] == "ground" and low[2] < -0.002 and low[2] > -0.45 and e["category"] != "paving":
        problems.append(f"sinks {low[2]:.2f}")
    return problems


def overlap(uv, n=2048):
    """Share of the covered texels that belong to more than one triangle."""
    count = np.zeros((n, n), np.uint8)
    for a, b, c in uv.reshape(-1, 3, 2) * n:
        area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
        if abs(area) < 1e-9:
            continue
        low = np.floor(np.minimum(np.minimum(a, b), c)).astype(int).clip(0, n - 1)
        high = np.ceil(np.maximum(np.maximum(a, b), c)).astype(int).clip(0, n - 1)
        x, y = np.meshgrid(np.arange(low[0], high[0] + 1) + 0.5, np.arange(low[1], high[1] + 1) + 0.5)
        inside = np.ones_like(x, bool)
        for p, q in ((a, b), (b, c), (c, a)):
            edge = ((q[0] - p[0]) * (y - p[1]) - (q[1] - p[1]) * (x - p[0])) * np.sign(area)
            inside &= edge > 1e-3 * np.hypot(*(q - p))  # Texels on a shared edge do not count.
        count[low[1] : high[1] + 1, low[0] : high[0] + 1] += inside
    return (count > 1).sum() / max((count > 0).sum(), 1), (count > 0).mean()


def check(name):
    problems = []
    limit, wanted = EXPECTED[name]
    path = glb.file(os.path.join(kit.MODELS, name + ".gltf"))
    data = glb.document(path)
    textures = [i["uri"] for i in data.get("images", [])]
    for uri in textures + [b["uri"] for b in data["buffers"] if "uri" in b]:
        if ":" in uri or uri.startswith("/") or not os.path.exists(os.path.join(kit.MODELS, uri)):
            problems.append(f"bad path {uri}")
    problems += slots(path)
    marks = {n["name"] for n in data["nodes"] if "mesh" not in n}
    if marks != MARKS.get(name, set()):
        problems.append(f"empty nodes {sorted(marks)}")
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.ops.import_scene.gltf(filepath=path)
    things = [o for o in bpy.data.objects if o.type == "MESH"]
    triangles, points, light = 0, [], []
    for o in things:
        mesh = o.data
        triangles += len(mesh.polygons)
        if len(mesh.uv_layers) != 2:
            problems.append(f"{len(mesh.uv_layers)} UV sets")
            continue
        world = np.array([o.matrix_world @ v.co for v in mesh.vertices])
        points.append(world)
        uv = np.zeros(len(mesh.loops) * 2)
        mesh.uv_layers[1].uv.foreach_get("vector", uv)
        light.append(uv.reshape(-1, 2))
        wrong = 0
        for p in mesh.polygons:
            if mesh.materials[p.material_index].name.split(".")[0] in FOLIAGE:
                continue
            wrong += sum(p.normal.dot(mesh.corner_normals[i].vector) < 0 for i in p.loop_indices) > 1
        if wrong:
            problems.append(f"{wrong} faces against their normals")
    points, light = np.concatenate(points), np.concatenate(light)
    low, high = points.min(0), points.max(0)
    size = (high - low)[[0, 2, 1]]
    if np.abs(size - wanted).max() > 0.05:
        problems.append(f"size {size.round(2)} instead of {wanted}")
    if abs(low[2]) > 0.002 and name not in FLOATS | SINKS:
        problems.append(f"stands at {low[2]:.3f}")
    if name in PROPS:
        problems += fits_its_place(name, low, high)
    if triangles > limit:
        problems.append(f"{triangles} triangles")
    if light.min() < 0 or light.max() > 1:
        problems.append("light map UVs outside 0..1")
    double, used = overlap(light)
    if double > 0.001:
        problems.append(f"light map overlaps {double:.2%}")
    # Bounds in the game's axes: z is Blender's -y.
    bounds = f"x {low[0]:+.2f}..{high[0]:+.2f}  y {low[2]:+.2f}..{high[2]:+.2f}  z {-high[1]:+.2f}..{-low[1]:+.2f}"
    names = ", ".join(sorted(os.path.basename(t)[5:-4] for t in textures if not t.endswith(("_n.png", "_orm.png"))))
    print(f"CHECK {name:15} {triangles:6} tris  {bounds}  light map {used:.0%}  [{names}]"
          + ("  WRONG: " + "; ".join(problems) if problems else ""), flush=True)
    return not problems


def slots(path):
    """Material slots and tangents."""
    problems = []
    data, primitives = surface.read(path)
    for p, part in zip(data["meshes"][0]["primitives"], primitives):
        m = data["materials"][p["material"]]
        picture, _, _, cutout = kit.MATERIALS[m["name"]]
        bumpy = bool(picture) and not cutout
        if ("normalTexture" in m) != bumpy or ("TANGENT" in p["attributes"]) != bumpy:
            problems.append(f"{m['name']}: normal map or tangents")
        if ("metallicRoughnessTexture" in m["pbrMetallicRoughness"]) != (bumpy and m["name"] not in kit.EVEN):
            problems.append(f"{m['name']}: roughness")
        if m["name"] in ("iron", "dark_iron"):
            shine = part.arrays["COLOR_0"][:, :3] / 65535 * painters.METAL
            light = shine @ (0.2126, 0.7152, 0.0722)  # As bright as it looks.
            print(f"CHECK   {m['name']} of {os.path.basename(path)[:-5]}: reflects {light.min():.2f}..{light.max():.2f}", flush=True)
            if light.min() < (0.5 if m["name"] == "iron" else 0.28):
                problems.append("dark metal")
        if bumpy:
            t, n = part.arrays["TANGENT"].astype(float), part.arrays["NORMAL"]
            if np.abs(np.linalg.norm(t[:, :3], axis=1) - 1).max() > 1e-3 or np.abs((t[:, :3] * n).sum(1)).max() > 1e-3 \
                    or not np.isin(t[:, 3], (-1, 1)).all():
                problems.append(f"{m['name']}: bad tangents")
    return problems


def unchanged(name, old):
    """The same triangles in the same places of the light map. They may have
    moved to other materials and got other texture coordinates."""
    keys = ("TEXCOORD_1", "POSITION", "NORMAL", "TEXCOORD_0")
    sorted_ = []
    for folder in (old, kit.MODELS):
        rows = {k: np.concatenate([p.arrays[k][p.indices].reshape(len(p.indices) // 3, -1)
                                   for p in surface.read(os.path.join(folder, name + ".gltf"))[1]]) for k in keys}
        order = np.lexsort(np.column_stack([rows["TEXCOORD_1"], rows["POSITION"]]).T)
        sorted_.append({k: v[order] for k, v in rows.items()})
    was, now = sorted_
    if len(was["POSITION"]) != len(now["POSITION"]):
        print(f"CHECK {name:15} {len(was['POSITION'])} triangles became {len(now['POSITION'])}  WRONG", flush=True)
        return False
    worst = {k: float(np.abs(was[k] - now[k]).max()) for k in keys[:3]}
    other = int((np.abs(was["TEXCOORD_0"] - now["TEXCOORD_0"]).max(1) > 0).sum())
    same = max(worst.values()) == 0
    print(f"CHECK {name:15} largest change since the old model: " + ", ".join(f"{k} {v:g}" for k, v in worst.items())
          + f"; {other} of {len(was['POSITION'])} triangles with other texture coordinates" + ("" if same else "  WRONG"),
          flush=True)
    return same


def pixels(name):
    image = bpy.data.images.load(os.path.join(kit.TEXTURES, name + ".png"))
    image.colorspace_settings.name = "Non-Color"
    w, h = image.size
    out = np.empty(w * h * 4, np.float32)
    image.pixels.foreach_get(out)
    return out.reshape(h, w, 4)[::-1, :, :3]


def maps(name):
    """Sizes, unit length, range, and whether the edges continue on the other
    side: the step across them must not be larger than all others."""
    problems, sizes, text = [], set(), []
    for end in ("", "_n", "_orm") + (("_h",) if name in painters.HEIGHTS else ()):
        p = pixels(name + end)
        sizes.add(p.shape)
        for axis in (0, 1):
            step = np.abs(np.roll(p, -1, axis) - p).mean((1 - axis, 2))
            if step[-1] > max(step[:-1].max() * 1.15, 0.004):
                problems.append(f"{end or 'colour'} does not continue at the edge: {step[-1]:.3f}")
        if end == "_n":
            n = (p * 255 - 128) / 127
            length = np.linalg.norm(n, axis=2)
            mean = n.mean((0, 1))
            text.append(f"length {length.min():.3f}..{length.max():.3f}, mean {mean.round(3).tolist()}")
            if np.abs(length - 1).max() > 0.012 or np.abs(mean[:2]).max() > 0.035:  # Steep ends of tiles do not cancel out.
                problems.append("bad normals")
        if end == "_orm":
            text.append(f"roughness {p[..., 1].min():.2f}..{p[..., 1].max():.2f}")
            if p[..., 2].max() > 0 and name != "prop_metal":
                problems.append("metal")
        if end == "_h":
            text.append("height 5/50/95 %: " + "/".join(f"{v:.2f}" for v in np.percentile(p, (5, 50, 95))))
            if p.min() > 0 or p.max() < 1:
                problems.append("height does not use its range")
    if len(sizes) > 1:
        problems.append(f"sizes {sizes}")
    print(f"CHECK {name:15} {'; '.join(text)}" + ("  WRONG: " + "; ".join(problems) if problems else ""), flush=True)
    return not problems


if __name__ == "__main__":
    options = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    if "--props" in options:
        wanted = options[-1].split(",") if options[-1] != "--props" else list(props.SPECS)
        missing = [name for name in wanted if name not in PROPS]
        good = [check(name) for name in wanted if name in PROPS]
        print(f"CHECK {sum(good)} of {len(wanted)} good" + (f"; not in props.json: {missing}" if missing else ""))
        sys.exit(0 if all(good) and not missing else 1)
    old = options[0] if options else None
    good = [check(name) for name in EXPECTED]
    print(f"CHECK {sum(good)} of {len(good)} good")
    flat = {t for t, _, _, cutout in kit.MATERIALS.values() if cutout}
    good += [maps(name) for name in painters.ALL if name not in flat]
    if old:
        good += [unchanged(name, os.path.abspath(old)) for name in EXPECTED]
    print(f"CHECK {'everything good' if all(good) else 'SOMETHING IS WRONG'}")
    sys.exit(0 if all(good) else 1)
