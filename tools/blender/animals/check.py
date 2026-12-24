"""Checks an exported animal: reads the file itself and loads it into Blender."""

import json
import os
import struct

import bpy
import numpy as np

import relief

CLIPS = {"idle": 3.2, "walk": None, "attack": 0.7, "death": 1.2}


HEIGHT = (0.90, 1.0)


def check(path, clips=None, height=HEIGHT, own=False):
    """own: the animal has clips of its own, `clips`: name -> frames."""
    expected = {k: (len(v) - 1) / 60 for k, v in clips.items()} if own else CLIPS
    folder = os.path.dirname(path)
    with open(path, encoding="utf-8") as f:
        g = json.load(f)
    size = os.path.getsize(os.path.join(folder, g["buffers"][0]["uri"]))
    print("CHECK", os.path.basename(path), "buffer", g["buffers"][0]["uri"], size)
    triangles = vertices = 0
    lo, hi = np.full(3, 9.0), np.full(3, -9.0)
    for m in g["meshes"]:
        for q in m["primitives"]:
            a = g["accessors"][q["attributes"]["POSITION"]]
            vertices += a["count"]
            triangles += g["accessors"][q["indices"]]["count"] // 3
            lo, hi = np.minimum(lo, a["min"]), np.maximum(hi, a["max"])
            assert {"TEXCOORD_0", "NORMAL", "JOINTS_0", "WEIGHTS_0"} <= set(q["attributes"]), q
            assert "JOINTS_1" not in q["attributes"]
    print("  triangles", triangles, "vertices", vertices, "primitives", sum(len(m["primitives"]) for m in g["meshes"]))
    print("  joints", len(g["skins"][0]["joints"]), "skins", len(g["skins"]))
    print("  bounds", lo.round(3), hi.round(3))
    names = {}
    for a in g["animations"]:
        times = [g["accessors"][s["input"]] for s in a["samplers"]]
        names[a["name"]] = max(t["max"][0] for t in times)
        assert min(t["min"][0] for t in times) == 0, a["name"]
    print("  clips", {k: round(v, 3) for k, v in names.items()})
    assert list(names) == list(expected)  # The engine's test wants this order.
    assert abs(lo[1]) < 0.001 and height[0] < hi[1] < height[1]
    for k, v in expected.items():
        assert v is None or abs(names[k] - v) < 0.002, k
    for i in g["images"]:
        assert not os.path.isabs(i["uri"]) and os.path.exists(os.path.join(folder, i["uri"])), i
        with open(os.path.join(folder, i["uri"]), "rb") as f:
            print("  picture", i["uri"], struct.unpack(">II", f.read(24)[16:]))
    for m in g["materials"]:
        assert m.get("alphaMode", "OPAQUE") == "OPAQUE" and not m.get("doubleSided"), m
    assert not relief.check(path), relief.check(path)
    before = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=path)
    kinds = [o.type for o in bpy.data.objects if o not in before]
    assert "ARMATURE" in kinds and "MESH" in kinds
    print("  loads back into Blender: yes")
