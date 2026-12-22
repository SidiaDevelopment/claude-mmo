"""Gives exported models their surface: material slots for the normal map and
for roughness and metal, and tangents. `finish` runs after every export.

    blender -b --factory-startup --python tools/blender/surface.py [-- FOLDER_TO_READ]

brings existing models (assets/models, or copies of them in another folder)
up to date with the materials, tints and corner shade in the scripts WITHOUT
moving anything: positions, normals, both UV sets and the order of the
vertices stay, so baked light maps stay valid. It builds each model in memory
and looks up every vertex there.
"""

import json
import os
import sys

import numpy as np

TYPES = {5121: np.uint8, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
PARTS = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}
ORDER = ("POSITION", "NORMAL", "TANGENT", "TEXCOORD_0", "TEXCOORD_1", "COLOR_0")


class Primitive:
    def __init__(self, arrays, indices, material):
        self.arrays, self.indices, self.material = arrays, indices, material

    def only(self, triangles, material):
        """Some of the triangles as a primitive of their own; the vertices
        keep their order."""
        indices = self.indices.reshape(-1, 3)[triangles].ravel()
        used, new = np.unique(indices, return_inverse=True)
        return Primitive({k: v[used] for k, v in self.arrays.items()}, new.ravel(), material)


def read(path):
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    with open(os.path.join(os.path.dirname(path), data["buffers"][0]["uri"]), "rb") as f:
        blob = f.read()

    def values(i):
        a = data["accessors"][i]
        view = data["bufferViews"][a["bufferView"]]
        kind, parts = TYPES[a["componentType"]], PARTS[a["type"]]
        assert view.get("byteStride", 0) in (0, np.dtype(kind).itemsize * parts), path
        start = view.get("byteOffset", 0) + a.get("byteOffset", 0)
        return np.frombuffer(blob, kind, a["count"] * parts, start).reshape(-1, parts).copy()
    assert len(data["meshes"]) == 1, path
    primitives = [Primitive({k: values(i) for k, i in p["attributes"].items()}, values(p["indices"])[:, 0].astype(int),
                            data["materials"][p["material"]]["name"]) for p in data["meshes"][0]["primitives"]]
    return data, primitives


def write(path, data, primitives):
    import kit
    images, textures, materials = [], [], []

    def texture(name):
        if name not in images:
            assert os.path.exists(os.path.join(kit.TEXTURES, name + ".png")), name
            images.append(name)
            textures.append({"sampler": 0, "source": len(images) - 1})
        return images.index(name)
    for p in primitives:
        picture, _, _, cutout = kit.MATERIALS[p.material]
        even = kit.EVEN.get(p.material)
        m = {"name": p.material, "pbrMetallicRoughness": {}}
        pbr = m["pbrMetallicRoughness"]
        if picture:
            pbr["baseColorTexture"] = {"index": texture(picture)}
        else:
            pbr["baseColorFactor"] = [*kit.GLOW, 1]
            m["emissiveFactor"] = list(kit.GLOW)
        pbr["metallicFactor"], pbr["roughnessFactor"] = even or (1.0, 1.0)
        if picture and not cutout:
            m["normalTexture"] = {"index": texture(picture + "_n")}
            if not even:
                pbr["metallicRoughnessTexture"] = {"index": texture(picture + "_orm")}
        if cutout:
            m["alphaMode"], m["alphaCutoff"] = "MASK", 0.5
        materials.append(m)
    blob, views, accessors, out = bytearray(), [], [], []

    def add(array, kind, target, bounds=False):
        while len(blob) % 4:
            blob.append(0)
        views.append({"buffer": 0, "byteOffset": len(blob), "byteLength": array.nbytes, "target": target})
        blob.extend(array.tobytes())
        a = {"bufferView": len(views) - 1, "componentType": next(k for k, v in TYPES.items() if v == array.dtype),
             "count": len(array), "type": kind}
        if array.dtype == np.uint16 and kind == "VEC4":
            a["normalized"] = True
        if bounds:
            a["min"], a["max"] = array.min(0).tolist(), array.max(0).tolist()
        accessors.append(a)
        return len(accessors) - 1
    for i, p in enumerate(primitives):
        attributes = {k: add(p.arrays[k], f"VEC{p.arrays[k].shape[1]}", 34962, k == "POSITION")
                      for k in ORDER if k in p.arrays}
        small = np.uint16 if len(p.arrays["POSITION"]) < 65535 else np.uint32
        out.append({"attributes": attributes, "indices": add(p.indices.astype(small)[:, None], "SCALAR", 34963), "material": i})
    data["meshes"][0]["primitives"] = out
    data.update(materials=materials, accessors=accessors, bufferViews=views)
    for key in ("images", "textures", "samplers"):
        data.pop(key, None)
    if images:
        data["images"] = [{"mimeType": "image/png", "name": n, "uri": f"textures/{n}.png"} for n in images]
        data["textures"], data["samplers"] = textures, [{"magFilter": 9729, "minFilter": 9987}]
    name = os.path.splitext(os.path.basename(path))[0]
    data["buffers"] = [{"byteLength": len(blob), "uri": name + ".bin"}]
    with open(os.path.join(os.path.dirname(path), name + ".bin"), "wb") as f:
        f.write(blob)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(data, f, indent=1)
        f.write("\n")


def add_tangents(p):
    """TANGENT as glTF wants it: along U; w so that cross(normal, tangent) * w
    points to the top of the picture. A vertex between mirrored triangles is
    doubled; the copies come after all others."""
    position, normal, uv = (p.arrays[k].astype(float) for k in ("POSITION", "NORMAL", "TEXCOORD_0"))
    t = p.indices.reshape(-1, 3)
    a, b = position[t[:, 1]] - position[t[:, 0]], position[t[:, 2]] - position[t[:, 0]]
    ua, ub = uv[t[:, 1]] - uv[t[:, 0]], uv[t[:, 2]] - uv[t[:, 0]]
    area = ua[:, 0] * ub[:, 1] - ua[:, 1] * ub[:, 0]
    side = np.sign(area)
    along = (a * ub[:, 1:] - b * ua[:, 1:]) * side[:, None]
    length = np.linalg.norm(along, axis=1, keepdims=True)
    along = np.where(length > 1e-14, along / np.maximum(length, 1e-14), 0)
    # Seen from its front, U to the right and V down is not mirrored; V counts
    # downwards in glTF, so that is a negative area.
    hand = np.where(area > 0, -1.0, 1.0)
    signs = np.zeros((len(position), 2), bool)
    signs[t.ravel(), (np.repeat(hand, 3) > 0).astype(int)] = True
    both = np.flatnonzero(signs.all(1))
    copy = {v: len(position) + i for i, v in enumerate(both)}
    if len(both):
        for i in np.flatnonzero(hand > 0):
            for k in range(3):
                t[i, k] = copy.get(t[i, k], t[i, k])
        for key in p.arrays:
            p.arrays[key] = np.concatenate([p.arrays[key], p.arrays[key][both]])
        position, normal = np.concatenate([position, position[both]]), np.concatenate([normal, normal[both]])
    total, w = np.zeros_like(position), np.ones(len(position))
    for k in range(3):
        x, y = position[t[:, (k + 1) % 3]] - position[t[:, k]], position[t[:, (k + 2) % 3]] - position[t[:, k]]
        cos = (x * y).sum(1) / np.maximum(np.linalg.norm(x, axis=1) * np.linalg.norm(y, axis=1), 1e-20)
        np.add.at(total, t[:, k], along * np.arccos(np.clip(cos, -1, 1))[:, None])
        w[t[:, k]] = hand
    total -= normal * (total * normal).sum(1, keepdims=True)
    bad = np.linalg.norm(total, axis=1) < 1e-6
    other = np.where(np.abs(normal[bad][:, :1]) < 0.9, [[1.0, 0, 0]], [[0, 0, 1.0]])
    total[bad] = np.cross(normal[bad], other)
    total /= np.linalg.norm(total, axis=1, keepdims=True)
    p.arrays["TANGENT"] = np.column_stack([total, w]).astype(np.float32)
    p.indices = t.ravel()
    return len(both), int(bad.sum())


def finish(path, target=None):
    import kit
    data, primitives = read(path)
    for p in primitives:
        p.arrays.pop("TANGENT", None)
        if kit.MATERIALS[p.material][0] and not kit.MATERIALS[p.material][3]:
            add_tangents(p)
    write(target or path, data, primitives)


# --- existing models ---------------------------------------------------------

def update(path, model, target):
    """Takes materials and vertex colours from `model`, which was just built."""
    import kit
    data, primitives = read(path)
    worst, repeated = 0.0, 0
    result = []
    for p in primitives:
        picture = kit.MATERIALS[p.material][0]
        source = [t for t in model.triangles if kit.MATERIALS[t[1]][0] == picture]
        if picture is None:
            result.append(p)
            continue
        axes = lambda rows: np.array(rows, float)[:, [0, 2, 1]] * [1, 1, -1]
        point = axes([model.points[i] for t in source for i in t[0]])
        normal = axes([n for t in source for n in t[4]])
        uv = np.array([c for t in source for c in t[2]], float) * [1, -1] + [0, 1]
        color = np.array([c for t in source for c in t[3]], float)
        names = np.array([t[1] for t in source for _ in range(3)])
        have = np.column_stack([point, uv, normal * 0.05])
        want = np.column_stack([p.arrays["POSITION"], p.arrays["TEXCOORD_0"], p.arrays["NORMAL"] * 0.05])
        found = np.zeros(len(want), int)
        for i in range(0, len(want), 256):
            d = np.abs(want[i : i + 256, None] - have[None]).max(2)
            found[i : i + 256] = d.argmin(1)
            worst = max(worst, d.min(1).max())
        new = np.round(np.clip(color[found], 0, 1) * 65535).astype(np.uint16)
        p.arrays["COLOR_0"] = np.column_stack([new, np.full(len(new), 65535, np.uint16)])
        kinds = names[found][p.indices.reshape(-1, 3)]
        assert (kinds == kinds[:, :1]).all(), f"{path}: a triangle of two materials"
        p.arrays.pop("TANGENT", None)
        for kind in sorted(set(kinds[:, 0])):
            # All of it: untouched, not even vertices renumbered.
            part = p if (kinds == kind).all() else p.only(kinds[:, 0] == kind, kind)
            part.material = kind
            result.append(part)
    assert worst < 1e-3, f"{path} is not what the scripts build: {worst}"
    for p in result:
        if kit.MATERIALS[p.material][0] and not kit.MATERIALS[p.material][3]:
            repeated += add_tangents(p)[0]
    write(target, data, result)
    print(f"SURFACE {model.name}: farthest match {worst:.1e}, {repeated} vertices doubled for mirrored textures, "
          f"{len(primitives)} -> {len(result)} materials", flush=True)


def main(folder=None):
    import bpy
    from mathutils import Vector

    import buildings
    import kit
    import nature
    import town
    for make in nature.ALL + buildings.ALL + town.ALL:
        bpy.ops.wm.read_factory_settings(use_empty=True)
        model = make()
        model.points = [Vector((p.x, p.y, max(p.z, 0.0))) for p in model.points]
        model._drop_hidden()
        model._corner_shade()
        update(os.path.join(folder or kit.MODELS, model.name + ".gltf"), model, os.path.join(kit.MODELS, model.name + ".gltf"))


if __name__ == "__main__":
    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    sys.dont_write_bytecode = True
    main(*(sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []))
