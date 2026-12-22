"""Checks finished bakes without baking: files complete, rectangles free of
overlap, and everything still where the layout has it.

    blender -b --factory-startup --python-exit-code 1 --python tools/blender/bake/verify.py -- LAYOUT_FOLDER BAKED_FOLDER [MAP...]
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


def stale(file, layout):
    """What the client has to compare: ids, models and places."""
    now = {p.name: p for p in layout.receivers()}
    found = [f"{k} is new" for k in now.keys() - file.keys()] + [f"{k} is gone" for k in file.keys() - now.keys()]
    for k in now.keys() & file.keys():
        if "model" not in file[k]:
            found.append(f"{k} has no model and place in the file")
            continue
        # A generated mesh is named after its id.
        if os.path.basename(now[k].model) != file[k]["model"]:
            found.append(f"{k} is another model")
        if np.abs(now[k].matrix[:3, 3] - file[k]["at"]).max() > 0.002:
            found.append(f"{k} has moved")
    return sorted(found)


def main(layouts, baked, *maps):
    layouts, baked = os.path.abspath(layouts), os.path.abspath(baked)
    bad = 0
    for name in maps or sorted(f[:-14] for f in os.listdir(baked) if f.endswith(".lightmap.json")):
        layout = world.Layout(layouts, name, os.path.join(bake.ROOT, "assets", "models"))
        with open(os.path.join(baked, name + ".lightmap.json"), encoding="utf-8") as f:
            file = json.load(f)
        with open(os.path.join(baked, name + ".probes.json"), encoding="utf-8") as f:
            probes = json.load(f)
        image = atlas.read_hdr(os.path.join(baked, file["image"]))
        height, width = image.shape[:2]
        assert [width, height] == file["size"] and np.isfinite(image).all()
        taken = np.zeros((height, width), bool)
        dark = []
        for key, r in file["rectangles"].items():
            x, y = round(r["offset"][0] * width), round(r["offset"][1] * height)
            w, h = round(r["scale"][0] * width), round(r["scale"][1] * height)
            p = atlas.PADDING
            assert min(x, y) >= p and x + w + p <= width and y + h + p <= height, key
            area = (slice(y - p, y + h + p), slice(x - p, x + w + p))
            assert not taken[area].any(), f"{key} overlaps another"
            taken[area] = True
            if image[area].max() < 0.01:
                dark.append(key)
        count = int(np.prod(probes["counts"]))
        assert len(probes["colors"]) == count == len(probes["valid"])
        assert np.array(probes["colors"]).shape == (count, 18) and np.isfinite(probes["colors"]).all()
        found = stale(file["rectangles"], layout)
        source = file["source"]
        same = source["layout_fnv1a64"] == bake.fnv1a(layout.path)
        changed = [k for k, v in source["meshes_sha256"].items()
                   if k not in {os.path.basename(m): 0 for m in layout.files}
                   or v != bake.sha256(next(f for m, f in layout.files.items() if os.path.basename(m) == k))]
        print(f"VERIFY {name}: {width} x {height}, {len(file['rectangles'])} rectangles, {count} probes complete; "
              f"all black: {dark or 'none'}; layout file {'the same' if same else 'differs'}; changed meshes: {changed or 'none'}; "
              f"{'STALE ' + '; '.join(found[:4]) + f' ({len(found)})' if found else 'ids, models and places agree'}", flush=True)
        bad += len(found)
    sys.exit(1 if bad else 0)


if __name__ == "__main__":
    main(*sys.argv[sys.argv.index("--") + 1 :])
