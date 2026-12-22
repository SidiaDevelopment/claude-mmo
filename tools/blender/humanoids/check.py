"""Reads the exported files as the game does (no import into Blender needed)
and reports what `crates/engine/tests/gltf.rs` would reject, and more:

    blender -b --factory-startup --python tools/blender/humanoids/check.py [-- NAME...]
"""

import json
import os
import sys

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
MODELS = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(HERE))), "assets", "models")
KINDS = {5120: np.int8, 5121: np.uint8, 5122: np.int16, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
SIZES = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}
HEIGHTS = {"player": (1.75, 1.85), "bandit": (1.80, 1.90), "merchant": (1.80, 1.95)}
PACES = {"player": 4.8, "bandit": 4.8, "merchant": 1.25}  # Metres a second; the last one is only the merchant's own (motions.STROLL).


class File:
    def __init__(self, name):
        with open(os.path.join(MODELS, name + ".gltf"), encoding="utf-8") as f:
            self.data = json.load(f)
        with open(os.path.join(MODELS, self.data["buffers"][0]["uri"]), "rb") as f:
            self.bytes = f.read()
        self.nodes = self.data["nodes"]
        self.names = [n.get("name", "") for n in self.nodes]
        self.parent = {c: i for i, n in enumerate(self.nodes) for c in n.get("children", [])}

    def read(self, i):
        a = self.data["accessors"][i]
        v = self.data["bufferViews"][a["bufferView"]]
        kind, size = KINDS[a["componentType"]], SIZES[a["type"]]
        start = v.get("byteOffset", 0) + a.get("byteOffset", 0)
        assert "byteStride" not in v or v["byteStride"] == size * kind().itemsize
        out = np.frombuffer(self.bytes, kind, a["count"] * size, start).reshape(a["count"], size)
        return out if kind is np.float32 or a["type"] != "VEC4" or not a.get("normalized") else out / np.iinfo(kind).max

    def mesh(self):
        node = next(n for n in self.nodes if "mesh" in n)
        parts = self.data["meshes"][node["mesh"]]["primitives"]
        assert all("TEXCOORD_0" in p["attributes"] for p in parts)
        get = lambda key: np.concatenate([self.read(p["attributes"][key]) for p in parts])
        self.points, self.normals = get("POSITION").astype(float), get("NORMAL")
        self.triangles = sum(self.data["accessors"][p["indices"]]["count"] // 3 for p in parts)
        if "skin" in node:
            skin = self.data["skins"][node["skin"]]
            self.joints = skin["joints"]
            self.inverse = self.read(skin["inverseBindMatrices"]).reshape(-1, 4, 4).transpose(0, 2, 1).astype(float)
            self.ids, self.weights = get("JOINTS_0").astype(int), get("WEIGHTS_0").astype(float)
            assert not any("JOINTS_1" in p["attributes"] for p in parts)

    def clip(self, name):
        a = next(a for a in self.data["animations"] if a["name"] == name)
        tracks = []
        for c in a["channels"]:
            s = a["samplers"][c["sampler"]]
            assert s.get("interpolation", "LINEAR") in ("LINEAR", "STEP")
            tracks.append((c["target"]["node"], c["target"]["path"], self.read(s["input"])[:, 0], self.read(s["output"]).astype(float),
                           s.get("interpolation", "LINEAR")))
        return tracks, max(t[2][-1] for t in tracks)

    def pose(self, tracks=(), time=0.0):
        local = [[np.array(n.get("translation", [0, 0, 0]), float), np.array(n.get("rotation", [0, 0, 0, 1]), float),
                  np.array(n.get("scale", [1, 1, 1]), float)] for n in self.nodes]
        for node, path, times, values, how in tracks:
            i = int(np.clip(np.searchsorted(times, time, "right") - 1, 0, len(times) - 1))
            v = values[i]
            if i + 1 < len(times) and time > times[0] and how == "LINEAR":
                k, w = (time - times[i]) / (times[i + 1] - times[i]), values[i + 1]
                if path == "rotation":
                    w = w if np.dot(v, w) >= 0 else -w
                v = v * (1 - k) + w * k
            local[node][("translation", "rotation", "scale").index(path)] = v / np.linalg.norm(v) if path == "rotation" else v
        done = {}

        def world(i):
            if i not in done:
                t, (x, y, z, w), s = local[i]
                m = np.eye(4)
                m[:3, :3] = np.array([[1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
                                      [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
                                      [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)]]) * s
                m[:3, 3] = t
                done[i] = world(self.parent[i]) @ m if i in self.parent else m
            return done[i]
        return [world(i) for i in range(len(self.nodes))]

    def posed(self, pose):
        m = np.array([pose[j] for j in self.joints]) @ self.inverse
        p = np.concatenate([self.points, np.ones((len(self.points), 1))], 1)
        return np.einsum("vk,vkij,vj->vi", self.weights, m[self.ids], p)[:, :3]


def human(name, complain):
    f = File(name)
    f.mesh()
    rest = f.posed(f.pose())
    low, high = f.points.min(0), f.points.max(0)
    print(f"{name}: {f.triangles} triangles, {len(f.points)} vertices, {len(f.joints)} joints, from {low.round(3)} to {high.round(3)}")
    if abs(rest - f.points).max() > 1e-4:
        complain("does not rest in the shape it was bound in")
    if abs(low[1]) > 1e-3 or not HEIGHTS[name][0] < high[1] < HEIGHTS[name][1] or abs(low[0] + high[0]) > 0.2:
        complain(f"height or place: {low} {high}")
    hand = f.pose()[f.names.index("hand_r")]
    if abs(hand[:3, 1] - (0, 0, 1)).max() > 1e-4 or abs(hand[:3, 2] - (0, -1, 0)).max() > 1e-4 or not (hand[0, 3] < -0.2 and 0.7 < hand[1, 3] < 0.9):
        complain(f"hand_r: {hand}")
    if [a["name"] for a in f.data["animations"]] != ["idle", "walk", "attack", "death"]:
        complain("clips: " + str([a["name"] for a in f.data["animations"]]))
    main = np.array([f.names[f.joints[i]] for i in f.ids[np.arange(len(f.ids)), f.weights.argmax(1)]])
    for clip in ("idle", "walk", "attack", "death"):
        tracks, length = f.clip(clip)
        lows, sizes, worst = [], [], None
        for step in range(51):
            p = f.posed(f.pose(tracks, length * step / 50))
            i = p[:, 1].argmin()
            if worst is None or p[i, 1] < worst[0]:
                worst = (p[i, 1], main[i], step / 50 * length)
            lows.append(p[i, 1])
            sizes.append(np.linalg.norm(p.max(0) - p.min(0)))
        limit = 0.12 if clip in ("walk", "attack") else 0.03
        print(f"  {clip}: {length:.3f} s, lowest point {min(lows):+.3f} ({worst[1]} at {worst[2]:.2f} s) to {max(lows):+.3f} m, "
              f"size up to {max(sizes) / np.linalg.norm(high - low):.2f}")
        if min(lows) < -0.02 or max(lows) > limit or max(sizes) > 1.5 * np.linalg.norm(high - low):
            complain(f"{clip} leaves the ground or its shape")
        if clip in ("idle", "walk"):
            jump = abs(f.posed(f.pose(tracks, 0)) - f.posed(f.pose(tracks, length))).max()
            if jump > 1e-3:
                complain(f"{clip} jumps by {jump}")
        if clip == "walk":
            slip = []
            for side in "lr":
                sole = (main == f"toe_{side}") & (f.points[:, 1] < 0.004)
                times = np.linspace(0, length, 141)
                track = np.array([f.posed(f.pose(tracks, t))[sole].mean(0) for t in times])
                down = track[:, 1] < 0.006
                speed = -np.gradient(track[:, 2], times)
                slip += list(speed[down & np.roll(down, 1) & np.roll(down, -1)])
            print(f"    feet on the ground go back at {np.mean(slip):.2f} m/s (from {min(slip):.2f} to {max(slip):.2f}); meant to be {PACES[name]}")
            if abs(np.mean(slip) - PACES[name]) > 0.15:
                complain("feet slide")


def weapon(name, complain):
    f = File(name)
    f.mesh()
    low, high = f.points.min(0), f.points.max(0)
    print(f"{name}: {f.triangles} triangles, from {low.round(3)} to {high.round(3)}")
    if not (0.85 < high[1] < 1.0 and -0.18 < low[1] < -0.08 and high[0] - low[0] < 0.08):
        complain("shape")


def main(names):
    bad = []
    for name in names or [*HEIGHTS, "sword", "saber", "fang_blade"]:
        complain = lambda what, name=name: (bad.append(name), print(f"  WRONG {name}: {what}"))
        (human if name in HEIGHTS else weapon)(name, complain)
        f = File(name)
        for image in f.data["images"]:
            print(f"  texture {image['uri']}")
            if os.path.isabs(image["uri"]) or not os.path.exists(os.path.join(MODELS, image["uri"])):
                complain("texture missing")
    print("CHECK", "FAILED: " + ", ".join(sorted(set(bad))) if bad else "PASSED", flush=True)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []))
