"""Relief of people, animals, weapons and what is carried: from the height,
roughness and metal of every texel to the two maps, and from an exported model
to one that uses them. The world's models have `textures.py` and `surface.py`
for this; these models have one picture each, whose places are not repeated.

Plain Python with numpy; nothing here needs Blender.
"""

import json
import os

import numpy as np

KINDS = {5121: np.uint8, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
PARTS = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4}
# Steeper than this looks like a hole, not like cloth or fur.
STEEPEST = 0.9


def lean(height, across, down, around=False):
    """Slopes of a height map to the right and up in the picture, [row,
    column, 2]. across, down: metres from one texel to the next (numbers, or
    one for each texel). around: the left and right edges are one seam."""
    if around:
        # The first and the last column are the same place.
        h = np.concatenate([height[:, -2:-1], height, height[:, 1:2]], 1)
        right = np.gradient(h, axis=1)[:, 1:-1]
    else:
        right = np.gradient(height, axis=1)
    return np.stack([-right / across, np.gradient(height, axis=0) / down], -1)


def normals(slopes):
    """The picture (0..1) of a normal map with green up, from `lean`."""
    steep = np.linalg.norm(slopes, axis=-1, keepdims=True)
    slopes = slopes * (np.tanh(steep / STEEPEST) * STEEPEST / np.maximum(steep, 1e-9))
    n = np.concatenate([slopes, np.ones_like(slopes[..., :1])], -1)
    n /= np.linalg.norm(n, axis=-1, keepdims=True)
    # Flat has to be 128 exactly, which is what the engine takes as zero. Steps
    # of two cannot be seen and make the files a fifth smaller.
    return (np.round(n * 63.5) * 2 + 128).clip(0, 255) / 255


def shine(rough, metal):
    """The picture (0..1) with roughness in green and metal in blue."""
    steps = lambda a: np.round(np.clip(a, 0, 1) * 63) / 63
    return np.stack([np.ones_like(rough), steps(rough), steps(metal)], -1)


def smaller(image):
    """Half as large: roughness needs fewer places than relief."""
    h, w = image.shape[0] // 2 * 2, image.shape[1] // 2 * 2
    a = image[:h, :w]
    return (a[::2, ::2] + a[1::2, ::2] + a[::2, 1::2] + a[1::2, 1::2]) / 4


def tangents(position, normal, uv, triangles):
    """TANGENT as glTF wants it: along U, w so that cross(normal, tangent) * w
    points to the top of the picture. No vertex is doubled: mirrored parts of
    these models do not share vertices with others."""
    t = triangles
    a, b = position[t[:, 1]] - position[t[:, 0]], position[t[:, 2]] - position[t[:, 0]]
    ua, ub = uv[t[:, 1]] - uv[t[:, 0]], uv[t[:, 2]] - uv[t[:, 0]]
    area = ua[:, 0] * ub[:, 1] - ua[:, 1] * ub[:, 0]
    along = (a * ub[:, 1:] - b * ua[:, 1:]) * np.sign(area)[:, None]
    length = np.linalg.norm(along, axis=1, keepdims=True)
    along = np.where(length > 1e-14, along / np.maximum(length, 1e-14), 0)
    total, side = np.zeros_like(position), np.zeros(len(position))
    for k in range(3):
        x, y = position[t[:, (k + 1) % 3]] - position[t[:, k]], position[t[:, (k + 2) % 3]] - position[t[:, k]]
        cos = (x * y).sum(1) / np.maximum(np.linalg.norm(x, axis=1) * np.linalg.norm(y, axis=1), 1e-20)
        np.add.at(total, t[:, k], along * np.arccos(np.clip(cos, -1, 1))[:, None])
        # V counts downwards in glTF: a negative area is not mirrored.
        np.add.at(side, t[:, k], -area)
    total -= normal * (total * normal).sum(1, keepdims=True)
    bad = np.linalg.norm(total, axis=1) < 1e-6
    other = np.where(np.abs(normal[bad][:, :1]) < 0.9, [[1.0, 0, 0]], [[0, 0, 1.0]])
    total[bad] = np.cross(normal[bad], other)
    total /= np.linalg.norm(total, axis=1, keepdims=True)
    mixed = np.zeros((len(position), 2), bool)
    for way, faces in enumerate((area < 0, area > 0)):
        mixed[t[faces].ravel(), way] = True
    return np.column_stack([total, np.where(side < 0, -1.0, 1.0)]).astype(np.float32), int(mixed.all(1).sum())


def dress(path):
    """Gives an exported model its maps, `<picture>_n.png` and `_orm.png`, and
    tangents. What glows stays as it is. Nothing that is in the file moves."""
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    file = os.path.join(os.path.dirname(path), data["buffers"][0]["uri"])
    with open(file, "rb") as f:
        blob = bytearray(f.read())

    def read(i):
        a = data["accessors"][i]
        v = data["bufferViews"][a["bufferView"]]
        kind, parts = KINDS[a["componentType"]], PARTS[a["type"]]
        assert v["buffer"] == 0 and v.get("byteStride", 0) in (0, np.dtype(kind).itemsize * parts), path
        return np.frombuffer(bytes(blob), kind, a["count"] * parts, v.get("byteOffset", 0) + a.get("byteOffset", 0)).reshape(-1, parts)
    picture = os.path.splitext(data["images"][0]["uri"])[0]
    sampler = data["textures"][0].get("sampler")
    index = {}
    for end in ("_n", "_orm"):
        uri = picture + end + ".png"
        assert os.path.exists(os.path.join(os.path.dirname(path), uri)), uri
        data["images"].append({"mimeType": "image/png", "name": os.path.basename(picture) + end, "uri": uri})
        data["textures"].append({"source": len(data["images"]) - 1, **({} if sampler is None else {"sampler": sampler})})
        index[end] = {"index": len(data["textures"]) - 1}
    matte = [not any(m.get("emissiveFactor", [0])) for m in data["materials"]]
    for m in (m for m, keep in zip(data["materials"], matte) if keep):
        m["normalTexture"] = index["_n"]
        m["pbrMetallicRoughness"].update(metallicFactor=1, roughnessFactor=1, metallicRoughnessTexture=index["_orm"])
    crossed = 0
    for p in (p for m in data["meshes"] for p in m["primitives"] if matte[p["material"]]):
        a = p["attributes"]
        rows, bad = tangents(*(read(a[k]).astype(float) for k in ("POSITION", "NORMAL", "TEXCOORD_0")), read(p["indices"]).reshape(-1, 3).astype(int))
        crossed += bad
        blob += b"\0" * (-len(blob) % 4)
        data["bufferViews"].append({"buffer": 0, "byteOffset": len(blob), "byteLength": rows.nbytes, "target": 34962})
        data["accessors"].append({"bufferView": len(data["bufferViews"]) - 1, "componentType": 5126, "count": len(rows), "type": "VEC4"})
        a["TANGENT"] = len(data["accessors"]) - 1
        blob += rows.tobytes()
    data["buffers"][0]["byteLength"] = len(blob)
    with open(file, "wb") as f:
        f.write(blob)
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(data, f, separators=(",", ":"))
        f.write("\n")
    print(f"RELIEF {os.path.basename(path)}: {crossed} vertices between mirrored places")


def check(path):
    """What is wrong with the maps and tangents of a finished model."""
    wrong = []
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    with open(os.path.join(os.path.dirname(path), data["buffers"][0]["uri"]), "rb") as f:
        blob = f.read()

    def read(i):
        a = data["accessors"][i]
        v = data["bufferViews"][a["bufferView"]]
        return np.frombuffer(blob, KINDS[a["componentType"]], a["count"] * PARTS[a["type"]], v.get("byteOffset", 0) + a.get("byteOffset", 0)).reshape(a["count"], -1)

    for p in (p for m in data["meshes"] for p in m["primitives"]):
        m, a = data["materials"][p["material"]], p["attributes"]
        if any(m.get("emissiveFactor", [0])):
            continue
        if "normalTexture" not in m or "metallicRoughnessTexture" not in m["pbrMetallicRoughness"] or "TANGENT" not in a:
            wrong.append(f"{m['name']} has no relief")
            continue
        t, n = read(a["TANGENT"]).astype(float), read(a["NORMAL"])
        if abs(np.linalg.norm(t[:, :3], axis=1) - 1).max() > 1e-3 or abs((t[:, :3] * n).sum(1)).max() > 1e-2 or (abs(t[:, 3]) != 1).any():
            wrong.append(f"{m['name']}: tangents are not along the surface")
        # Each face: does U grow along its tangents? The narrow edges of cloth are
        # a line in the picture, which has no such direction.
        i = read(p["indices"]).reshape(-1, 3).astype(int)
        at, uv = read(a["POSITION"]).astype(float), read(a["TEXCOORD_0"]).astype(float)
        e, d = at[i[:, 1:]] - at[i[:, :1]], uv[i[:, 1:]] - uv[i[:, :1]]
        area = d[:, 0, 0] * d[:, 1, 1] - d[:, 0, 1] * d[:, 1, 0]
        along = (e[:, 0] * d[:, 1, 1:] - e[:, 1] * d[:, 0, 1:]) * np.sign(area)[:, None]
        size = np.linalg.norm(np.cross(e[:, 0], e[:, 1]), axis=1)
        size = np.where(abs(area) > 1e-9, size, 0)
        good = ((along * t[i, :3].sum(1)).sum(1) > 0) & (t[i, 3].sum(1) * -area > 0)
        if size[~good].sum() > 0.02 * size.sum():
            wrong.append(f"{m['name']}: {size[~good].sum() / size.sum():.1%} of the surface has tangents the wrong way")
    return wrong
