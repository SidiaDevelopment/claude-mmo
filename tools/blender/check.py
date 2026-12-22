"""Checks every exported world model by loading it again:

    blender -b --factory-startup --python tools/blender/check.py

Size and pivot, triangles, both UV sets, overlaps in the light map set, faces
seen from the wrong side, textures and their paths. Ends with an error if
something is wrong.
"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import bpy  # noqa: E402
import numpy as np  # noqa: E402

import kit  # noqa: E402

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
}
FOLIAGE = {"leaves", "needles", "plants"}
FLOATS = {"tree_oak_crown"}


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
    path = os.path.join(kit.MODELS, name + ".gltf")
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    textures = [i["uri"] for i in data.get("images", [])]
    for uri in textures + [b["uri"] for b in data["buffers"]]:
        if ":" in uri or uri.startswith("/") or not os.path.exists(os.path.join(kit.MODELS, uri)):
            problems.append(f"bad path {uri}")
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
    if abs(low[2]) > 0.002 and name not in FLOATS:
        problems.append(f"stands at {low[2]:.3f}")
    if triangles > limit:
        problems.append(f"{triangles} triangles")
    if light.min() < 0 or light.max() > 1:
        problems.append("light map UVs outside 0..1")
    double, used = overlap(light)
    if double > 0.001:
        problems.append(f"light map overlaps {double:.2%}")
    # Bounds in the game's axes: z is Blender's -y.
    bounds = f"x {low[0]:+.2f}..{high[0]:+.2f}  y {low[2]:+.2f}..{high[2]:+.2f}  z {-high[1]:+.2f}..{-low[1]:+.2f}"
    names = ", ".join(sorted(os.path.basename(t)[5:-4] for t in textures))
    print(f"CHECK {name:15} {triangles:6} tris  {bounds}  light map {used:.0%}  [{names}]"
          + ("  WRONG: " + "; ".join(problems) if problems else ""), flush=True)
    return not problems


if __name__ == "__main__":
    good = [check(name) for name in EXPECTED]
    print(f"CHECK {sum(good)} of {len(good)} good")
    sys.exit(0 if all(good) else 1)
