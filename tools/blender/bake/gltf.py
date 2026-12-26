"""Reads and writes the few parts of glTF that the bake needs, exactly as the
engine sees them: no smoothing, merging or colour changes on the way."""

import base64
import json
import os
import struct

import numpy as np

TYPES = {5120: np.int8, 5121: np.uint8, 5122: np.int16, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
PARTS = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}


class Part:
    """One primitive as a list of separate triangles, in the file's axes."""

    def __init__(self, position, normal, color, uv, light_uv, material):
        self.position, self.normal, self.color = position, normal, color  # [corners, 3]
        self.uv, self.light_uv = uv, light_uv  # [corners, 2], (0, 0) = top left
        self.material = material


class Material:
    """What the engine uses of a material. `key` is equal for equal ones."""

    def __init__(self, image=None, cutoff=None, color=(1.0, 1.0, 1.0), glow=None):
        self.image, self.cutoff, self.color, self.glow = image, cutoff, tuple(color), glow
        self.key = (image, cutoff)


def _matrix(node):
    if "matrix" in node:
        return np.array(node["matrix"], float).reshape(4, 4).T
    x, y, z, w = node.get("rotation", (0, 0, 0, 1))
    m = np.eye(4)
    m[:3, :3] = [[1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
                 [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
                 [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)]]
    m[:3, :3] *= np.array(node.get("scale", (1, 1, 1)))
    m[:3, 3] = node.get("translation", (0, 0, 0))
    return m


def normals_of(position):
    """Flat normals of separate triangles."""
    a, b, c = position[0::3], position[1::3], position[2::3]
    n = np.cross(b - a, c - a)
    n /= np.maximum(np.linalg.norm(n, axis=1, keepdims=True), 1e-20)
    return np.repeat(n, 3, 0)


def _open(path):
    """The description and the buffers of a `.gltf` or a `.glb`. The models of
    the game are `.glb`: the numbers are in the file, after the description."""
    folder = os.path.dirname(path)
    with open(path, "rb") as f:
        raw = f.read()
    data, blob = None, b""
    if raw[:4] == b"glTF":
        at = 12
        while at < len(raw):
            size, kind = struct.unpack_from("<I4s", raw, at)
            part = raw[at + 8 : at + 8 + size]
            if kind == b"JSON":
                data = json.loads(part.decode("utf-8"))
            elif kind == b"BIN\0":
                blob = part
            at += 8 + size
    else:
        data = json.loads(raw.decode("utf-8"))
    buffers = []
    for b in data.get("buffers", []):
        if "uri" not in b:
            buffers.append(blob[: b["byteLength"]])
        elif b["uri"].startswith("data:"):
            buffers.append(base64.b64decode(b["uri"].split(",", 1)[1]))
        else:
            with open(os.path.join(folder, b["uri"]), "rb") as f:
                buffers.append(f.read())
    return data, buffers


def load(path):
    folder = os.path.dirname(path)
    data, buffers = _open(path)

    def read(index):
        a = data["accessors"][index]
        view = data["bufferViews"][a["bufferView"]]
        kind, parts = np.dtype(TYPES[a["componentType"]]), PARTS[a["type"]]
        start = view.get("byteOffset", 0) + a.get("byteOffset", 0)
        stride = view.get("byteStride", kind.itemsize * parts)
        raw = np.frombuffer(buffers[view["buffer"]], np.uint8)
        rows = np.arange(a["count"])[:, None] * stride + np.arange(kind.itemsize * parts) + start
        out = raw[rows].copy().view(kind).reshape(a["count"], parts)
        return out / float(np.iinfo(kind).max) if a.get("normalized") else out

    materials = []
    for m in data.get("materials", []):
        pbr = m.get("pbrMetallicRoughness", {})
        image = None
        if "baseColorTexture" in pbr:
            source = data["textures"][pbr["baseColorTexture"]["index"]]["source"]
            image = os.path.normpath(os.path.join(folder, data["images"][source]["uri"].replace("%20", " ")))
        glow = m.get("emissiveFactor", [0, 0, 0])
        materials.append(Material(image, m.get("alphaCutoff", 0.5) if m.get("alphaMode") == "MASK" else None,
                                  pbr.get("baseColorFactor", [1, 1, 1, 1])[:3], glow if max(glow) > 0 else None))
    parts = []

    def visit(index, above):
        node = data["nodes"][index]
        m = above @ _matrix(node)
        if "mesh" in node:
            for p in data["meshes"][node["mesh"]]["primitives"]:
                a = p["attributes"]
                position = read(a["POSITION"]).astype(float)
                order = read(p["indices"])[:, 0].astype(int) if "indices" in p else np.arange(len(position))
                position = (position @ m[:3, :3].T + m[:3, 3])[order]
                if "NORMAL" in a:
                    normal = (read(a["NORMAL"]).astype(float) @ np.linalg.inv(m[:3, :3]))[order]
                    normal /= np.maximum(np.linalg.norm(normal, axis=1, keepdims=True), 1e-20)
                else:
                    normal = normals_of(position)
                n = len(order)
                material = materials[p["material"]] if "material" in p else Material()
                color = read(a["COLOR_0"])[order, :3].astype(float) if "COLOR_0" in a else np.ones((n, 3))
                parts.append(Part(position, normal, color * np.array(material.color),
                                  read(a["TEXCOORD_0"])[order].astype(float) if "TEXCOORD_0" in a else np.zeros((n, 2)),
                                  read(a["TEXCOORD_1"])[order].astype(float) if "TEXCOORD_1" in a else None, material))
        for child in node.get("children", []):
            visit(child, m)
    for root in data["scenes"][data.get("scene", 0)]["nodes"]:
        visit(root, np.eye(4))
    return parts


def files_of(path):
    """The file and the separate files with its geometry."""
    data = _open(path)[0]
    uris = [b["uri"] for b in data["buffers"] if not b.get("uri", "data:").startswith("data:")]
    return [path] + [os.path.join(os.path.dirname(path), u) for u in uris]


def save(path, position, color, light_uv):
    """A plain untextured mesh of separate triangles, for tests."""
    arrays = [("POSITION", position, "VEC3"), ("NORMAL", normals_of(position), "VEC3"), ("COLOR_0", color, "VEC3"),
              ("TEXCOORD_1", light_uv, "VEC2")]
    blob, views, accessors, attributes = b"", [], [], {}
    for name, values, kind in arrays:
        values = np.asarray(values, np.float32)
        views.append({"buffer": 0, "byteOffset": len(blob), "byteLength": values.nbytes})
        accessors.append({"bufferView": len(views) - 1, "componentType": 5126, "count": len(values), "type": kind})
        if name == "POSITION":
            accessors[-1].update(min=values.min(0).tolist(), max=values.max(0).tolist())
        attributes[name] = len(accessors) - 1
        blob += values.tobytes()
    data = {"asset": {"version": "2.0"}, "scene": 0, "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
            "meshes": [{"primitives": [{"attributes": attributes}]}], "accessors": accessors, "bufferViews": views,
            "buffers": [{"byteLength": len(blob),
                         "uri": "data:application/octet-stream;base64," + base64.b64encode(blob).decode()}]}
    with open(path, "w", encoding="utf-8") as f:
        json.dump(data, f)
