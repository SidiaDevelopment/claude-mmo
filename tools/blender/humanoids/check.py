"""Reads the exported files as the game does (no import into Blender needed)
and reports what `crates/engine/tests/gltf.rs` would reject, and more:

    blender -b --factory-startup --python tools/blender/humanoids/check.py [-- NAME...]

Names: also `folk` (all townsfolk, their tools and loads), `folk_smith`,
`tool_broom`, `load_sack`.
"""

import glob
import json
import os
import sys

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.append(os.path.dirname(HERE))
sys.dont_write_bytecode = True

import relief  # noqa: E402

MODELS = os.path.join(os.path.dirname(os.path.dirname(os.path.dirname(HERE))), "assets", "models")
KINDS = {5120: np.int8, 5121: np.uint8, 5122: np.int16, 5123: np.uint16, 5125: np.uint32, 5126: np.float32}
SIZES = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}
HEIGHTS = {"player": (1.75, 1.85), "bandit": (1.80, 1.90), "merchant": (1.80, 1.95)}
PACES = {"player": 4.8, "bandit": 4.8, "merchant": 1.25}  # Metres a second; the last one is only the merchant's own (motions.STROLL).


class File:
    def __init__(self, name):
        with open(os.path.join(MODELS, name + ".gltf"), encoding="utf-8") as f:
            self.data = json.load(f)
        self.bytes = []
        for b in self.data["buffers"]:
            with open(os.path.join(MODELS, b["uri"]), "rb") as f:
                self.bytes.append(f.read())
            assert len(self.bytes[-1]) == b["byteLength"]
        self.nodes = self.data["nodes"]
        self.names = [n.get("name", "") for n in self.nodes]
        self.parent = {c: i for i, n in enumerate(self.nodes) for c in n.get("children", [])}

    def read(self, i):
        a = self.data["accessors"][i]
        v = self.data["bufferViews"][a["bufferView"]]
        kind, size = KINDS[a["componentType"]], SIZES[a["type"]]
        start = v.get("byteOffset", 0) + a.get("byteOffset", 0)
        assert "byteStride" not in v or v["byteStride"] == size * kind().itemsize
        out = np.frombuffer(self.bytes[v["buffer"]], kind, a["count"] * size, start).reshape(a["count"], size)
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


def slip(f, tracks, length, main):
    """Speeds at which the soles go back while they are flat on the ground: the
    left one early in a cycle, the right one half a cycle later."""
    out = []
    for side in "lr":
        sole = (main == f"toe_{side}") & (f.points[:, 1] < 0.004)
        times = np.linspace(0, length, 141)
        track = np.array([f.posed(f.pose(tracks, t))[sole].mean(0) for t in times])
        phase = (times / length + (0.5 if side == "r" else 0.0)) % 1.0
        out += list(-np.gradient(track[:, 2], times)[(phase > 0.14) & (phase < 0.50)])
    return out


def townsman(name, complain):
    import chores
    from folk import LOOKS

    kind = LOOKS[name[5:]]["moves"]
    f = File(name)
    f.mesh()
    low, high = f.points.min(0), f.points.max(0)
    print(f"{name} ({kind}): {f.triangles} triangles, {len(f.points)} vertices, {len(f.joints)} joints, {high[1]:.2f} m high")
    if abs(f.posed(f.pose()) - f.points).max() > 1e-4:
        complain("does not rest in the shape it was bound in")
    if abs(low[1]) > 1e-3 or not (1.2 < high[1] < 1.4 if kind == "child" else 1.75 < high[1] < 1.96) or f.triangles > 8500:
        complain(f"height, place or size: {low} {high}")
    if [a["name"] for a in f.data["animations"]] != list(chores.ORDER):
        complain("clips: " + str([a["name"] for a in f.data["animations"]]))
    if any(a["name"] == "" for a in f.data["animations"]) or "hand_r" not in f.names:
        complain("no hand_r")
    main = np.array([f.names[f.joints[i]] for i in f.ids[np.arange(len(f.ids)), f.weights.argmax(1)]])
    for clip in chores.ORDER:
        tracks, length = f.clip(clip)
        lows = []
        for step in range(25):
            p = f.posed(f.pose(tracks, length * step / 24))
            i = p[:, 1].argmin()
            lows.append((p[i, 1], main[i], round(step / 24 * length, 2)))
        jump = abs(f.posed(f.pose(tracks, 0)) - f.posed(f.pose(tracks, length))).max()
        limit = 0.15 if clip == "play" else 0.25 if kind == "child" and clip.startswith("sit") else 0.03
        text = f"  {clip}: {length:.2f} s, lowest {min(lows)[0]:+.3f} ({min(lows)[1]} at {min(lows)[2]} s) to {max(lows)[0]:+.3f}"
        if clip in ("walk", "carry"):
            speeds = slip(f, tracks, length, main)
            text += f"; feet go back at {np.mean(speeds):.2f} m/s ({min(speeds):.2f} to {max(speeds):.2f}), {chores.PACE * length:.3f} m a cycle"
            if abs(np.mean(speeds) - chores.PACE) > 0.05:
                complain("feet slide")
        print(text)
        if jump > 1e-3:
            complain(f"{clip} jumps by {jump}")
        if min(lows)[0] < -0.02 or max(lows)[0] > limit:
            complain(f"{clip} leaves the ground")


def table(complain):
    """townsfolk.toml agrees with the scripts, the files and the people of the maps."""
    import tomllib

    import chores
    from folk import LOOKS

    with open(os.path.join(MODELS, "townsfolk.toml"), "rb") as f:
        t = tomllib.load(f)
    folk = []
    for path in glob.glob(os.path.join(HERE, "..", "..", "..", "data", "maps", "*.map")):
        with open(path, encoding="utf-8") as f:
            folk += json.load(f).get("people", [])
    if set(t["people"]) != {p["key"] for p in folk}:
        complain("other people than on the maps")
    if not {d["doing"] for p in folk for d in p["day"] if d["doing"] != "sleep"} <= set(t["activities"]):
        complain("somebody on a map does what is not in the table")
    for who, look in LOOKS.items():
        if t["people"][who] != dict(model="folk_" + who, moves=look["moves"], scale=look["scale"]):
            complain(f"{who} differs from folk.py")
    for kind, k in chores.KINDS.items():
        if abs(t["moves"][kind]["seconds"] - k["walk"]) > 1e-9 or abs(t["moves"][kind]["metres"] - k["walk"] * chores.PACE) > 1e-6:
            complain(f"the walk of {kind} differs from chores.py")
    for a in t["activities"].values():
        if not {a["clip"], a.get("seated", "idle")} <= {"", *chores.ORDER} or "tool" in a and not os.path.exists(os.path.join(MODELS, a["tool"] + ".gltf")):
            complain(f"no such clip or tool: {a}")
    for a, does in t["activities"].items():
        if ("load" in does) != (does["clip"] == "carry"):
            complain(f"{a}: `load` belongs to the clip `carry`, and it needs one")
    for load_ in {a["load"] for a in t["activities"].values() if "load" in a} | set(t["own_loads"].values()):
        if not os.path.exists(os.path.join(MODELS, load_ + ".gltf")):
            complain(f"no such load: {load_}")
    if not set(t["own_loads"]) <= set(LOOKS) or set(t["hold"]) != set(chores.KINDS):
        complain("loads for strangers, or a kind that does not know how to hold them")
    print(f"townsfolk.toml: {len(t['people'])} looks, {len(t['activities'])} activities")


def tool(name, complain):
    f = File(name)
    f.mesh()
    low, high = f.points.min(0), f.points.max(0)
    print(f"{name}: {f.triangles} triangles, from {low.round(3)} to {high.round(3)}")
    if not (low[1] < -0.03 < 0.03 < high[1]):
        complain("the fist does not hold it")


def load(name, complain):
    """Lies on the fists of everybody who may carry it, and is in nobody's body."""
    import tomllib

    from folk import LOOKS

    f = File(name)
    f.mesh()
    low, high = f.points.min(0), f.points.max(0)
    print(f"{name}: {f.triangles} triangles, from {low.round(3)} to {high.round(3)}")
    if not (low[0] < -0.17 and high[0] > 0.17 and high[0] - low[0] < 0.75) or f.triangles > 1200:
        complain("not as wide as the arms are apart, or too many triangles")
    with open(os.path.join(MODELS, "townsfolk.toml"), "rb") as file:
        t = tomllib.load(file)
    activities = [a for a in t["activities"].values() if "load" in a]
    for who in LOOKS:
        if name not in [t["own_loads"].get(who, a["load"]) if a.get("own") else a["load"] for a in activities]:
            continue
        hold = t["hold"][LOOKS[who]["moves"]]
        p = File("folk_" + who)
        p.mesh()
        main = np.array([p.names[p.joints[i]] for i in p.ids[np.arange(len(p.ids)), p.weights.argmax(1)]])
        body = ~np.array([m[:-2] in ("hand", "wrist", "forearm", "upper_arm") for m in main])
        tracks, length = p.clip("carry")
        deepest = (-9.0, "")
        for step in range(8):
            pose = p.pose(tracks, length * step / 8)
            # As client/src/view/townsfolk/carrying.rs does it.
            left, right = (pose[p.names.index(j)][:3, 3] for j in ("hand_l", "hand_r"))
            x = (left - right) / np.linalg.norm(left - right)
            z = np.cross(x, (0, 1, 0))
            z /= np.linalg.norm(z)
            y = np.cross(z, x)
            to = (p.posed(pose)[body] - (left + right) / 2 - y * hold["up"] - z * hold["forward"]) @ np.array([x, y, z]).T / hold["size"]
            # Its back, row by row: what is behind it at the same place is free.
            for q, m in zip(to, main[body]):
                if low[0] < q[0] < high[0] and low[1] < q[1] < high[1] and q[2] < high[2]:
                    near = f.points[np.hypot(f.points[:, 0] - q[0], f.points[:, 1] - q[1]) < 0.045]
                    if len(near) and q[2] - near[:, 2].min() > deepest[0]:
                        deepest = (q[2] - near[:, 2].min(), m)
        print(f"  {who}: {-deepest[0] * hold['size'] * 100:.1f} cm from it to {deepest[1]}")
        if deepest[0] > 0.02 or deepest[0] < -0.15:
            complain(f"goes into {who}, or is far from them")


def weapon(name, complain):
    f = File(name)
    f.mesh()
    low, high = f.points.min(0), f.points.max(0)
    print(f"{name}: {f.triangles} triangles, from {low.round(3)} to {high.round(3)}")
    if not (0.85 < high[1] < 1.0 and -0.18 < low[1] < -0.08 and high[0] - low[0] < 0.08):
        complain("shape")


def main(names):
    bad = []
    if "folk" in names:
        from folk import LOOKS
        from loads import ALL as LOADS
        from tools import ALL
        names = [n for n in names if n != "folk"] + ["folk_" + who for who in LOOKS] + ["tool_" + what for what in ALL] + ["load_" + what for what in LOADS]
        table(lambda text: bad.append("townsfolk.toml: " + text))
    for name in names or [*HEIGHTS, "sword", "saber", "fang_blade"]:
        complain = lambda what, name=name: (bad.append(name), print(f"  WRONG {name}: {what}"))
        (townsman if name.startswith("folk_") else tool if name.startswith("tool_") else load if name.startswith("load_") else human if name in HEIGHTS else weapon)(name, complain)
        for wrong in relief.check(os.path.join(MODELS, name + ".gltf")):
            complain(wrong)
        f = File(name)
        for image in f.data["images"]:
            print(f"  texture {image['uri']}")
            if os.path.isabs(image["uri"]) or not os.path.exists(os.path.join(MODELS, image["uri"])):
                complain("texture missing")
    print("CHECK", "FAILED: " + ", ".join(sorted(set(bad))) if bad else "PASSED", flush=True)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []))
