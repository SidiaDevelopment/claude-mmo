"""Reads the baked light where a ray hits the map (no baking, no GPU) and
compares it with open ground and with the plain ambient light:

    blender -b --factory-startup --python tools/blender/bake/probe_places.py -- LAYOUT_FOLDER BAKED_FOLDER MAP places.json
"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import numpy as np  # noqa: E402

import atlas  # noqa: E402
import bake  # noqa: E402
import world  # noqa: E402


class Map:
    def __init__(self, layouts, baked, name):
        self.layout = world.Layout(layouts, name, os.path.join(bake.ROOT, "assets", "models"))
        with open(os.path.join(baked, name + ".lightmap.json"), encoding="utf-8") as f:
            file = json.load(f)
        self.image = atlas.read_hdr(os.path.join(baked, file["image"]))
        points, uvs, names = [], [], []
        for p in self.layout.receivers():
            r = file["rectangles"][p.name]
            for part in self.layout.meshes[p.model]:
                if part.material.cutoff is not None:
                    continue
                points.append(part.position @ p.matrix[:3, :3].T + p.matrix[:3, 3])
                uvs.append(np.array(r["offset"]) + part.light_uv * np.array(r["scale"]))
                names += [p.name] * (len(part.position) // 3)
        self.points, self.uvs = np.concatenate(points).reshape(-1, 3, 3), np.concatenate(uvs).reshape(-1, 3, 2)
        self.names = names

    def hit(self, origin, direction):
        origin, d = np.array(origin, float), np.array(direction, float)
        d /= np.linalg.norm(d)
        a, ab, ac = self.points[:, 0], self.points[:, 1] - self.points[:, 0], self.points[:, 2] - self.points[:, 0]
        n = np.cross(ab, ac)
        down = n @ d
        with np.errstate(all="ignore"):
            t = np.einsum("ij,ij->i", a - origin, n) / down
            q = np.cross(origin - a, np.broadcast_to(d, a.shape))
            u = np.einsum("ij,ij->i", ac, q) / -down * -1
            v = -np.einsum("ij,ij->i", ab, q) / -down * -1
            u, v = -u, -v
        good = (down < 0) & (t > 1e-4) & (u >= -1e-6) & (v >= -1e-6) & (u + v <= 1 + 1e-6)
        if not good.any():
            return None
        i = np.flatnonzero(good)[t[good].argmin()]
        uv = self.uvs[i, 0] + u[i] * (self.uvs[i, 1] - self.uvs[i, 0]) + v[i] * (self.uvs[i, 2] - self.uvs[i, 0])
        normal = n[i] / np.linalg.norm(n[i])
        point = origin + t[i] * d
        check = a[i] + u[i] * ab[i] + v[i] * ac[i]
        assert np.abs(check - point).max() < 1e-3, (check, point)
        return self.names[i], point, normal, atlas.sample(self.image, uv[0], uv[1])


def main(layouts, baked, name, places):
    m = Map(os.path.abspath(layouts), os.path.abspath(baked), name)
    light = m.layout.light
    sky, ground = np.array(light["sky_light"]), np.array(light["ground_light"])
    with open(places, encoding="utf-8") as f:
        places = json.load(f)
    for text, origin, direction in places:
        found = m.hit(origin, direction)
        if found is None:
            print("PLACE", text, "nothing hit")
            continue
        who, point, normal, value = found
        flat = ground + (sky - ground) * (0.5 + 0.5 * normal[1])
        print(f"PLACE {text:44s} {who:18s} at {np.round(point, 2)} ny {normal[1]:+.2f} baked {np.round(value, 3)} "
              f"/open {value.mean() / sky.mean():.2f}  /flat {value.mean() / flat.mean():.2f}")


if __name__ == "__main__":
    main(*sys.argv[sys.argv.index("--") + 1 :])
