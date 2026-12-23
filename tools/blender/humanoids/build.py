"""Rebuilds the three humans and the three weapons:

    blender -b --factory-startup --python tools/blender/humanoids/build.py [-- NAME... --parts]

--parts lists the triangles of every part. Other names: `folk` (all townsfolk),
`folk_smith` (one of them), `tools` (what they hold), `tool_broom` (one),
`loads` (what they carry), `load_sack` (one).
"""

import importlib
import os
import sys
import time
import traceback

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import numpy as np  # noqa: E402

import stage  # noqa: E402

HUMANS = ("player", "merchant", "bandit")
WEAPONS = ("sword", "saber", "fang_blade")


def human(name):
    import motions
    from rig import Pose

    model, skeleton = importlib.import_module(name).build()
    if "--parts" in sys.argv:
        for part in sorted(model.parts, key=lambda q: -q.triangles()):
            print(f"  {part.triangles():5} {part.name}")
    model.pack(1024)
    points = np.concatenate([p.points for p in model.parts])
    weights = stage.weights_of(model, skeleton)
    # Shade is baked with limbs apart: they must not darken each other.
    pose = Pose(skeleton)
    for side, k in (("_l", 1), ("_r", -1)):
        pose.turn("upper_arm" + side, z=42 * k).turn("thigh" + side, z=7 * k)
    if "cape_1" in skeleton.joints:
        pose.turn("cape_1", x=22)
    stage.clear()
    texture = "char_" + name
    stage.paint_texture(model, os.path.join(stage.TEXTURES, texture + ".png"), stage.Deformer(points, weights, skeleton)(pose))
    clips = motions.clips(name, skeleton, points, weights)
    path = stage.export(model, name, texture, skeleton, weights, clips)
    print(f"BUILT {path}: {model.triangles()} triangles, {len(skeleton.joints)} joints, "
          f"{model.density:.0f} texels per metre, " + ", ".join(f"{c[0]} {c[1]:.2f} s" for c in clips), flush=True)


def townsman(name):
    """folk_<id>: a texture of its own, its clips shared with others of its kind."""
    import chores
    import folk
    from rig import Pose

    look = folk.LOOKS[name[5:]]
    model, skeleton = folk.build(name[5:])
    if "--parts" in sys.argv:
        for part in sorted(model.parts, key=lambda q: -q.triangles()):
            print(f"  {part.triangles():5} {part.name}")
    model.pack(768, gap=2)
    weights = stage.weights_of(model, skeleton)
    points = np.concatenate([p.points for p in model.parts])
    pose = Pose(skeleton)
    for side, k in (("_l", 1), ("_r", -1)):
        pose.turn("upper_arm" + side, z=42 * k).turn("thigh" + side, z=7 * k)
    stage.clear()
    stage.paint_texture(model, os.path.join(stage.TEXTURES, name + ".png"), stage.Deformer(points, weights, skeleton)(pose))
    if look["moves"] == "child":
        folk.Small(skeleton).apply(model, skeleton, weights)
    clips = chores.clips(look["moves"], skeleton)
    path = stage.export(model, name, name, skeleton, weights, clips, step=chores.STEP, still=True)
    stage.share_clips(path, "folk_" + look["moves"], fresh="--clips" in sys.argv)
    print(f"BUILT {path}: {model.triangles()} triangles, {model.density:.0f} texels per metre", flush=True)


def tool(name):
    import tools

    model = getattr(tools, name[5:])()
    model.pack(256, gap=2)
    points = np.concatenate([p.points for p in model.parts])
    stage.clear()
    stage.paint_texture(model, os.path.join(stage.TEXTURES, name + ".png"), points, reach=0.05)
    path = stage.export(model, name, name)
    print(f"BUILT {path}: {model.triangles()} triangles, {model.density:.0f} texels per metre", flush=True)


def load(name):
    import loads

    model = getattr(loads, name[5:])()
    model.pack(384, gap=2)
    points = np.concatenate([p.points for p in model.parts])
    stage.clear()
    stage.paint_texture(model, os.path.join(stage.TEXTURES, name + ".png"), points, reach=0.08)
    path = stage.export(model, name, name)
    print(f"BUILT {path}: {model.triangles()} triangles, {model.density:.0f} texels per metre", flush=True)


def weapon(name):
    import weapons

    model = getattr(weapons, name)()
    model.pack(512)
    points = np.concatenate([p.points for p in model.parts])
    stage.clear()
    texture = "weapon_" + name
    stage.paint_texture(model, os.path.join(stage.TEXTURES, texture + ".png"), points, reach=0.05)
    path = stage.export(model, name, texture)
    print(f"BUILT {path}: {model.triangles()} triangles, {model.density:.0f} texels per metre", flush=True)


if __name__ == "__main__":
    given = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    names = [a for a in given if not a.startswith("--")] or list(HUMANS + WEAPONS)
    if "folk" in names:
        import folk
        names = [n for n in names if n != "folk"] + ["folk_" + who for who in folk.LOOKS]
    if "tools" in names:
        import tools
        names = [n for n in names if n != "tools"] + ["tool_" + what for what in tools.ALL]
    if "loads" in names:
        import loads
        names = [n for n in names if n != "loads"] + ["load_" + what for what in loads.ALL]
    try:
        for name in names:
            start = time.time()
            make = townsman if name.startswith("folk_") else tool if name.startswith("tool_") else load if name.startswith("load_") else human if name in HUMANS else weapon
            make(name)
            print(f"  {time.time() - start:.1f} s", flush=True)
    except Exception:
        traceback.print_exc()
        sys.exit(1)
