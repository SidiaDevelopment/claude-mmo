"""Reads a model, whichever way it is kept.

The models of the game are `.glb` files: the description and all numbers in
one file, the pictures beside it. Blender's exporter and the scripts that work
on its result (`surface.py`, `relief.py`, `humanoids/stage.py`) still write
`.gltf` + `.bin`. From the repository root,

    cargo run -p assetgen -- --to-glb --replace --remove-sources assets/models

turns those into `.glb` and removes them, after checking that the engine reads
the same model. Until then both kinds lie in the folder, so whoever reads a
finished model asks here. Needs neither Blender nor numpy."""

import base64
import json
import os
import struct


def file(path):
    """`path` names a model, as `.gltf` or as `.glb`: that file if it is there
    (a `.gltf` that was just built), else the same model with the other ending."""
    if os.path.exists(path):
        return path
    name, ending = os.path.splitext(path)
    other = name + {".gltf": ".glb", ".glb": ".gltf"}.get(ending, ending)
    return other if os.path.exists(other) else path


def exists(path):
    return os.path.exists(file(path))


def read(path):
    """The description of a model and its buffers as bytes, in their order."""
    path = file(path)
    folder = os.path.dirname(path)
    with open(path, "rb") as f:
        raw = f.read()
    if raw[:4] != b"glTF":
        data = json.loads(raw.decode("utf-8"))
        return data, [_buffer(folder, b["uri"]) for b in data.get("buffers", [])]
    version, length = struct.unpack_from("<II", raw, 4)
    assert version == 2 and length == len(raw), path
    data, blob, at = None, b"", 12
    while at < len(raw):
        size, kind = struct.unpack_from("<I4s", raw, at)
        part = raw[at + 8 : at + 8 + size]
        if kind == b"JSON":
            data = json.loads(part.decode("utf-8"))
        elif kind == b"BIN\0":
            blob = part
        at += 8 + size
    # Only the first buffer may be the one in the file itself.
    return data, [_buffer(folder, b["uri"]) if "uri" in b else blob[: b["byteLength"]] for b in data.get("buffers", [])]


def document(path):
    """Only the description."""
    return read(path)[0]


def _buffer(folder, uri):
    if uri.startswith("data:"):
        return base64.b64decode(uri.split(",", 1)[1])
    with open(os.path.join(folder, uri.replace("%20", " ")), "rb") as f:
        return f.read()
