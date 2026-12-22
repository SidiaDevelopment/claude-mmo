"""Rebuilds the textures and all models of the static world:

    blender -b --factory-startup --python tools/blender/build.py [-- OPTIONS]

--only NAME,NAME   only these models (and no textures)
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
    if not only:
        textures.build(kit.TEXTURES)
    if "--textures" in arguments:
        return
    import buildings
    import nature
    import town

    makers = {make.__name__: make for module in (nature, buildings, town) for make in module.ALL}
    unknown = set(only or ()) - set(makers)
    if unknown:
        raise SystemExit(f"unknown: {sorted(unknown)}; known: {sorted(makers)}")
    for name, make in makers.items():
        if not only or name in only:
            make().export()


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
