"""Builds the animals: assets/models/{boar,wolf,mouser}.gltf + .bin and their
textures. The mouser is the cat of the town.

    blender -b --factory-startup --python tools/blender/animals/build.py -- [wolf] [boar] [mouser]
"""

import importlib
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.append(os.path.dirname(sys.path[0]))
sys.dont_write_bytecode = True

import bpy  # noqa: E402
import numpy as np  # noqa: E402

import check  # noqa: E402
import form  # noqa: E402
import fur  # noqa: E402
import motion  # noqa: E402
import relief  # noqa: E402
import rig as rigging  # noqa: E402

TEXTURE = 1024
BODY_TRIANGLES = 3500
# How much of the texture the small parts get, compared with the coat.
ROOM = {"under": 0.3, "tooth": 0.5, "mouth": 0.5, "claw": 0.4, "eye": 2.6}


def make(name):
    began = time.time()
    animal = importlib.import_module(name)
    bpy.ops.wm.read_factory_settings(use_empty=True)
    rng = np.random.default_rng(11)
    rig = rigging.Rig(animal.JOINTS, animal.SOLE)
    body = animal.body()
    mesh = form.Mesh(rig.names)
    more = dict(bounds=animal.BOUNDS) if hasattr(animal, "BOUNDS") else {}
    form.body_mesh(mesh, body, getattr(animal, "TRIANGLES", BODY_TRIANGLES), fine=animal.fine, kind=animal.kind, **more)
    animal.details(mesh, body, rng)
    p, n, w, tip = mesh.arrays()
    print(f"{name}: shape {time.time() - began:.0f} s,", sum(len(f) - 2 for f in mesh.faces), "triangles")

    size = animal.room(np.array([p[list(f)].mean(0) for f in mesh.faces]))
    size *= [ROOM.get(k, 1.0) for k in mesh.kinds]
    coat = [f for f, k in zip(mesh.faces, mesh.kinds) if k in ("fur", "jaw")]
    uvs = form.unwrap(p, mesh.faces, size)
    texture = getattr(animal, "TEXTURE", TEXTURE)
    t = fur.Texels(texture, p, n, tip, mesh.faces, mesh.kinds, uvs)
    hairy = t.of("fur", "tuft", "under", "jaw")
    t.color[hairy] = animal.color(t.p[hairy], t.n[hairy]) * 0.86
    fur.coat(t, p, n, coat, animal.color, animal.flow, animal.long, animal.STROKES, rng)
    fur.hair(t, mesh.locks, animal.color, body, rng)
    # Tufts: dark where they come out of the coat, light at the end.
    i = t.of("tuft")
    t.color[i] *= (0.80 + 0.26 * fur.smooth(0, 0.9, t.tip[i]))[:, None]
    i = t.of("under")
    t.color[i] *= 0.50
    i = t.of("fur")
    sky = body.open_sky(t.p[i], t.n[i])
    t.color[i] *= (0.62 + 0.38 * fur.smooth(0.15, 0.95, sky))[:, None]
    animal.paint(t)
    picture = os.path.join(rigging.MODELS, "textures", f"animal_{name}.png")
    os.makedirs(os.path.dirname(picture), exist_ok=True)
    t.picture(picture)
    t.relief(picture)
    print(f"{name}: texture {time.time() - began:.0f} s, {len(t.p) / texture ** 2:.0%} used")

    clips = motion.clips(rig, animal, p, w)
    glow = [k == "eye" for k in mesh.kinds]
    scale = getattr(animal, "SCALE", 1.0)
    if scale != 1.0:
        p = p * scale
        rig.rest = {j: at * scale for j, at in rig.rest.items()}
        clips = {k: [(r, {j: at[j] * scale for j in at}) for r, at in frames] for k, frames in clips.items()}
    figure, o = rigging.build(name, rig, p, n, w, mesh.faces, uvs, glow, clips, picture)
    path = rigging.export(name, figure, o)
    relief.dress(path)
    print(f"{name}: written after {time.time() - began:.0f} s")
    check.check(path, clips, getattr(animal, "HEIGHT", check.HEIGHT), hasattr(animal, "clips"))


for one in sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else ["wolf", "boar"]:
    make(one)
