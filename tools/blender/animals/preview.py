"""Pictures of the exported animals, lit like the game.

    blender -b --factory-startup --python tools/blender/animals/preview.py -- OUT WHAT...

WHAT: `wolf` (front, side, three-quarter view, back), `wolf:walk` (contact sheet of a
clip: side view above, three-quarter view below), `wolf:face`, `wolf:alpha`
(tinted and scaled like the alpha wolf). The cat: `mouser`, `mouser:idle`,
`mouser:walk`, `mouser:sleep`; it is shown three times as large. The floor's stripes are 0.5 m apart
and move with the animal's speed, so sliding feet can be seen.
"""

import math
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.path.append(os.path.dirname(sys.path[0]))
sys.dont_write_bytecode = True

import bpy  # noqa: E402
import numpy as np  # noqa: E402
from mathutils import Vector  # noqa: E402

import glb  # noqa: E402
import rig  # noqa: E402

SPEED = 4.2
LARGER = {"mouser": 1 / 0.30}


def scene(width, height, samples):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    s = bpy.context.scene
    s.render.engine = "CYCLES"
    try:
        preferences = bpy.context.preferences.addons["cycles"].preferences
        preferences.compute_device_type = "OPTIX"
        preferences.get_devices()
        for device in preferences.devices:
            device.use = device.type == "OPTIX"
        s.cycles.device = "GPU"
    except (TypeError, KeyError):
        pass
    s.cycles.samples = samples
    s.cycles.use_denoising = True
    s.cycles.max_bounces = 3
    s.render.use_persistent_data = True
    s.render.resolution_x, s.render.resolution_y = width, height
    s.render.fps = rig.FPS
    s.view_settings.view_transform = "Standard"
    sun = bpy.data.objects.new("Sun", bpy.data.lights.new("Sun", "SUN"))
    sun.data.energy = 0.9 * math.pi
    sun.data.color = (1.0, 0.95, 0.85)
    sun.rotation_euler = Vector((-0.5, 0.6, -1.0)).to_track_quat("-Z", "Y").to_euler()
    s.collection.objects.link(sun)
    world = bpy.data.worlds.new("Sky")
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs[0].default_value = (0.33, 0.37, 0.44, 1)
    s.world = world
    bpy.ops.mesh.primitive_plane_add(size=60)
    floor = bpy.context.object
    m = bpy.data.materials.new("floor")
    m.use_nodes = True
    nodes, links = m.node_tree.nodes, m.node_tree.links
    place, stripes = nodes.new("ShaderNodeTexCoord"), nodes.new("ShaderNodeTexChecker")
    stripes.inputs["Scale"].default_value = 2.0
    stripes.inputs["Color1"].default_value = (0.16, 0.22, 0.09, 1)
    stripes.inputs["Color2"].default_value = (0.20, 0.27, 0.11, 1)
    links.new(place.outputs["Object"], stripes.inputs["Vector"])
    links.new(stripes.outputs[0], nodes["Principled BSDF"].inputs["Base Color"])
    nodes["Principled BSDF"].inputs["Roughness"].default_value = 1
    floor.data.materials.append(m)
    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    s.collection.objects.link(camera)
    s.camera = camera
    return s, floor, camera


def look(camera, at, angle, pitch, distance, lens=60):
    """angle: 0 = from the front, 90 = from its left side."""
    a, b = math.radians(angle), math.radians(pitch)
    at = rig.to_blender(at)
    camera.data.lens = lens
    camera.location = at + Vector((math.sin(a) * math.cos(b), -math.cos(a) * math.cos(b), math.sin(b))) * distance
    camera.rotation_euler = (at - camera.location).to_track_quat("-Z", "Y").to_euler()


def load(name):
    before = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=glb.file(os.path.join(rig.MODELS, name + ".gltf")))
    new = [o for o in bpy.data.objects if o not in before]
    figure = next(o for o in new if o.type == "ARMATURE")
    for o in new:
        if o.type == "MESH" and o.parent is None:  # The importer's bone shapes.
            o.hide_render = True
    figure.scale = (LARGER.get(name, 1.0),) * 3
    for track in figure.animation_data.nla_tracks:
        track.mute = True
    return figure, [o for o in new if o.type == "MESH" and o.parent is not None]


def play(figure, clip):
    figure.animation_data.action = None
    for track in figure.animation_data.nla_tracks:
        track.mute = track.name != clip
        if not track.mute:
            track.strips[0].frame_start = 0
            return track.strips[0].frame_end
    return 0


def shot(s):
    path = os.path.join(bpy.app.tempdir, "shot.png")
    s.render.filepath = path
    bpy.ops.render.render(write_still=True)
    image = bpy.data.images.load(path)
    w, h = image.size
    data = np.empty(w * h * 4, np.float32)
    image.pixels.foreach_get(data)
    bpy.data.images.remove(image)
    return data.reshape(h, w, 4)[::-1]


def save(path, picture):
    h, w = picture.shape[:2]
    image = bpy.data.images.new("out", w, h)
    image.pixels.foreach_set(picture[::-1].astype(np.float32).ravel())
    image.filepath_raw, image.file_format = path, "PNG"
    image.save()
    bpy.data.images.remove(image)
    print("picture", path)


def grid(shots, columns):
    rows = [np.concatenate(shots[i : i + columns], 1) for i in range(0, len(shots), columns)]
    return np.concatenate(rows)


def views(name, out, what):
    s, floor, camera = scene(900, 700, 64)
    figure, meshes = load(name)
    play(figure, "idle")
    s.frame_set(0)
    middle = (0, 0.46, 0)
    if what == "alpha":
        figure.scale = (1.7, 1.7, 1.7)
        for m in meshes[0].data.materials:
            nodes, links = m.node_tree.nodes, m.node_tree.links
            shader = nodes["Principled BSDF"]
            old = shader.inputs["Base Color"].links[0].from_socket
            tint = nodes.new("ShaderNodeMix")
            tint.data_type, tint.blend_type = "RGBA", "MULTIPLY"
            tint.inputs[0].default_value = 1.0
            links.new(old, tint.inputs[6])
            tint.inputs[7].default_value = (0.55, 0.55, 0.7, 1)
            links.new(tint.outputs[2], shader.inputs["Base Color"])
        middle = (0, 0.75, 0)
        looks = [(middle, 40, 12, 6.0), (middle, 90, 8, 6.0)]
    elif what == "face":
        middle = (0, 0.76, 0.52) if name == "wolf" else (0, 0.52, 0.55)
        looks = [(middle, 0, 6, 1.6), (middle, 40, 8, 1.6), (middle, 90, 4, 1.6), (middle, 35, -12, 1.6)]
    else:
        looks = [(middle, 0, 8, 3.4), (middle, 90, 5, 3.4), (middle, 40, 14, 3.4), (middle, 205, 22, 3.4)]
    shots = []
    for at, angle, pitch, distance in looks:
        look(camera, at, angle, pitch, distance)
        shots.append(shot(s))
    save(os.path.join(out, f"{name}{'-' + what if what else ''}.png"), grid(shots, 2))
    if not what:
        for tag, picture in zip(("front", "side", "three-quarter", "back"), shots):
            save(os.path.join(out, f"{name}-{tag}.png"), picture)


def sheet(name, clip, out, count):
    s, floor, camera = scene(420, 330, 24)
    figure, _ = load(name)
    end = play(figure, clip)
    shots = []
    for angle, pitch in ((90, 6), (35, 16) if clip != "sleep" else (-60, 45)):
        for i in range(count):
            t = end * (i / count if clip in ("idle", "walk", "sleep") else i / (count - 1))
            s.frame_set(int(t), subframe=t % 1)
            floor.location.y = ((0.8 / 0.30 if name in LARGER else SPEED) * t / rig.FPS) % 1.0 if clip == "walk" else 0
            look(camera, (0, 0.42, 0.08), angle, pitch, 3.6)
            shots.append(shot(s))
    columns = count // 2
    order = shots[:columns] + shots[columns:count] + shots[count : count + columns] + shots[count + columns :]
    save(os.path.join(out, f"{name}-{clip}.png"), grid(order, columns))


if __name__ == "__main__":
    args = sys.argv[sys.argv.index("--") + 1:]
    out = args[0]
    os.makedirs(out, exist_ok=True)
    for what in args[1:]:
        name, _, more = what.partition(":")
        if more in ("idle", "walk", "attack", "death", "sleep"):
            sheet(name, more, out, 10 if more != "attack" and more != "death" else 12)
        else:
            views(name, out, more)
