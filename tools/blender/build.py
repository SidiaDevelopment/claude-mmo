"""Rebuilds the textures and all models of the static world:

    blender -b --factory-startup --python tools/blender/build.py [-- OPTIONS]

--only NAME,NAME   only these models (and no textures)
--shore            only the shore: beach.py, shore.py and their textures
--town             only town_buildings.py, with the textures as they are
--props [NAME,..]  only props.py (or these of it), its atlas of plants
--textures         only the textures
--world            textures and world models, but not humanoids/ and animals/
"""

import os
import subprocess
import sys
import traceback

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import bpy  # noqa: E402

import kit  # noqa: E402
import textures  # noqa: E402


def main(arguments):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    only = arguments[arguments.index("--only") + 1].split(",") if "--only" in arguments else None
    if "--props" in arguments:
        build_props(arguments[arguments.index("--props") + 1 :])
        return
    if "--shore" in arguments:
        import beach
        import shore
        textures.build(kit.TEXTURES, [t for t in textures.ALL if t in ("ground_sand", "ground_turf_edge", "prop_net", "prop_seaweed")])
        only = [make.__name__ for make in beach.ALL + shore.ALL]
    if "--town" in arguments:
        import town_buildings
        only = [make.__name__ for make in town_buildings.ALL]
    if not only:
        textures.build(kit.TEXTURES)
    if "--textures" in arguments:
        return
    import beach
    import buildings
    import nature
    import shore
    import town
    import town_buildings

    makers = {make.__name__: make for module in (nature, buildings, town, beach, shore, town_buildings) for make in module.ALL}
    unknown = set(only or ()) - set(makers)
    if unknown:
        raise SystemExit(f"unknown: {sorted(unknown)}; known: {sorted(makers)}")
    for name, make in makers.items():
        if not only or name in only:
            make().export()
    if not only or any(name.startswith("beach_") for name in only):
        beach.save_height_map()
        beach.save_layout()
    if not only:
        build_props([])


def build_props(names):
    """The models of props.py. Without names all of them and their textures."""
    import props
    names = names[0].split(",") if names else None
    unknown = set(names or ()) - set(props.SPECS)
    if unknown:
        raise SystemExit(f"unknown: {sorted(unknown)}; known: {sorted(props.SPECS)}")
    if not names:
        textures.build(kit.TEXTURES, ["prop_garden"])
    for make in props.ALL:
        if not names or make.__name__ in names:
            make().export()
    if names:
        props.tell(names)


def others():
    """The characters and animals have their own scripts and helpers."""
    here = os.path.dirname(os.path.abspath(__file__))
    for folder in ("humanoids", "animals"):
        script = os.path.join(here, folder, "build.py")
        if os.path.exists(script):
            subprocess.run([bpy.app.binary_path, "-b", "--factory-startup", "--python-exit-code", "1",
                            "--python", script], check=True)


if __name__ == "__main__":
    try:
        options = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
        main(options)
        if not options:
            others()
    except Exception:
        traceback.print_exc()
        sys.exit(1)
