"""Gives exported models their surface: material slots for the normal map and
for roughness and metal, and tangents. `finish` runs after every export.

    blender -b --factory-startup --python tools/blender/surface.py [-- FOLDER_TO_READ]

brings existing models (assets/models, or copies of them in another folder)
up to date with the materials, texture coordinates, tints and corner shade in
the scripts WITHOUT moving anything: positions, normals and TEXCOORD_1 of every
triangle stay, so baked light maps stay valid. It builds each model in memory
and looks up every triangle there.
"""

import json
import os
import shutil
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

def nearest(have, want):
    """For each row of `want` the most similar row of `have`, and how far off."""
    found, off = np.zeros(len(want), int), np.zeros(len(want))
    for i in range(0, len(want), 256):
        d = np.abs(want[i : i + 256, None] - have[None]).max(2)
        found[i : i + 256], off[i : i + 256] = d.argmin(1), d.min(1)
    return found, off


def update(path, model, target):
    """Takes materials, texture coordinates and vertex colours from `model`,
    which was just built."""
    import kit
    data, primitives = read(path)
    axes = lambda rows: np.array(rows, float).reshape(-1, 3, 3)[:, :, [0, 2, 1]] * [1, 1, -1]
    point = axes([model.points[i] for t in model.triangles for i in t[0]])
    normal = axes([n for t in model.triangles for n in t[4]])
    uv = np.array([c for t in model.triangles for c in t[2]], float).reshape(-1, 3, 2) * [1, -1] + [0, 1]
    color = np.array([c for t in model.triangles for c in t[3]], float).reshape(-1, 3, 3)
    names = np.array([t[1] for t in model.triangles])
    # The middle and the size of a triangle tell which one it is.
    whole = lambda p, n: np.column_stack([p.mean(1), p.min(1), p.max(1), n.mean(1) * 0.05])
    have = whole(point, normal)
    worst, moved, tinted, taken, parts = 0.0, 0, 0, [], {}
    for p in primitives:
        t = p.indices.reshape(-1, 3)
        p3, n3 = p.arrays["POSITION"][t].astype(float), p.arrays["NORMAL"][t].astype(float)
        found, off = nearest(have, whole(p3, n3))
        worst = max(worst, off.max())
        taken.append(found)
        # Which corner is which.
        d = np.abs(p3[:, :, None] - point[found][:, None]).max(3)
        corner = d.argmin(2)
        worst = max(worst, d.min(2).max())
        rows = found[:, None]
        new_uv = uv[rows, corner]
        old_uv = p.arrays["TEXCOORD_0"][t]
        same = np.abs(new_uv - old_uv).max((1, 2)) < 2e-3
        new_uv = np.where(same[:, None, None], old_uv, new_uv).astype(np.float32)
        moved += int((~same).sum())
        new_color = np.round(np.clip(color[rows, corner], 0, 1) * 65535).astype(np.uint16)
        old_color = p.arrays["COLOR_0"][t][:, :, :3]
        change = np.abs(new_color.astype(int) - old_color).max(2, keepdims=True)
        near = change <= 64  # Only rounded differently.
        new_color = np.where(near, old_color, new_color).astype(np.uint16)
        tinted += int((change > 2000).any((1, 2)).sum())
        p.arrays.pop("TANGENT", None)
        for kind in sorted(set(names[found])):
            pick = names[found] == kind
            # Vertices keep their order; one that now needs two texture
            # coordinates is doubled.
            index = t[pick].ravel()
            key = np.column_stack([index, np.round(new_uv[pick].reshape(-1, 2) * 1e5)]).astype(np.int64)
            _, first, back = np.unique(key, axis=0, return_index=True, return_inverse=True)
            arrays = {k: v[index[first]] for k, v in p.arrays.items()}
            arrays["TEXCOORD_0"] = new_uv[pick].reshape(-1, 2)[first]
            c = new_color[pick].reshape(-1, 3)[first]
            arrays["COLOR_0"] = np.column_stack([c, np.full(len(c), 65535, np.uint16)])
            parts.setdefault(kind, []).append((arrays, back.ravel()))
    assert worst < 1e-3, f"{path} is not what the scripts build: {worst}"
    taken = np.concatenate(taken)
    assert len(taken) == len(names), f"{path}: {len(taken)} triangles, the scripts build {len(names)}"
    twice = len(taken) - len(np.unique(taken))
    # Where two corner shades meet in one vertex, either will do.
    shown = {image["uri"] for image in data.get("images", [])}
    pictures = {f"textures/{kit.MATERIALS[k][0]}.png" for k in parts if kit.MATERIALS[k][0]}
    if not moved and not tinted and set(parts) == {p.material for p in primitives} and pictures <= shown:
        if os.path.abspath(path) != os.path.abspath(target):
            for end in (".gltf", ".bin"):
                shutil.copyfile(os.path.splitext(path)[0] + end, os.path.splitext(target)[0] + end)
        print(f"SURFACE {model.name}: farthest match {worst:.1e}, up to date", flush=True)
        return
    result, repeated = [], 0
    for kind, group in parts.items():
        start = np.cumsum([0] + [len(a["POSITION"]) for a, _ in group])
        result.append(Primitive({k: np.concatenate([a[k] for a, _ in group]) for k in group[0][0]},
                                np.concatenate([i + s for (_, i), s in zip(group, start)]), kind))
    for p in result:
        if kit.MATERIALS[p.material][0] and not kit.MATERIALS[p.material][3]:
            repeated += add_tangents(p)[0]
    vertices = [sum(len(p.arrays["POSITION"]) for p in group) for group in (primitives, result)]
    write(target, data, result)
    print(f"SURFACE {model.name}: farthest match {worst:.1e}, {twice} triangles found twice, {moved} of {len(taken)} with "
          f"new texture coordinates, {vertices[0]} -> {vertices[1]} vertices ({repeated} for mirrored textures), "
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
