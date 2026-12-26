"""From a `Model` to the files the game loads: texture (paint x baked corner
shading), mesh, armature, clips, glTF. The only module that builds Blender data.
"""

import json
import os
import sys

import bpy
import numpy as np
from mathutils import Matrix

sys.path.append(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import painting
import relief
from rig import Skin, quaternion, strongest
from shapes import resample

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
MODELS = os.path.join(ROOT, "assets", "models")
TEXTURES = os.path.join(MODELS, "textures")
FPS = 60
# The game's axes to Blender's: Y up becomes Z up, the front -Y.
TO_BLENDER = np.array([[1.0, 0, 0], [0, 0, -1], [0, 1, 0]])


def clear():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    bpy.context.scene.render.fps = FPS


def build_mesh(model, name, points=None, only_own=False):
    """One mesh of all parts. `points`: other positions for all vertices."""
    vertices, faces, uvs, materials = [], [], [], []
    start = 0
    for part in model.parts:
        if not (only_own and part.source is not part):
            for f, c in zip(part.faces, part.corners):
                faces.append([i + start for i in f])
                uvs += [model.texture_uv(part, *uv) for uv in c]
                materials.append(1 if getattr(part, "glow", False) else 0)
        vertices.append(part.points)
        start += len(part.points)
    vertices = np.concatenate(vertices) if points is None else points
    mesh = bpy.data.meshes.new(name)
    mesh.from_pydata((vertices @ TO_BLENDER.T).tolist(), [], faces)
    layer = mesh.uv_layers.new(name="UVMap")
    flat = np.array(uvs)
    flat[:, 1] = 1 - flat[:, 1]
    layer.data.foreach_set("uv", flat.ravel())
    mesh.polygons.foreach_set("material_index", materials)
    mesh.shade_smooth()
    mesh.set_sharp_from_angle(angle=np.radians(model.soft if hasattr(model, "soft") else 48))
    mesh.update()
    return mesh


def weights_of(model, skeleton):
    """Per vertex {joint: weight}."""
    skin = Skin(skeleton)
    out = []
    for part in model.parts:
        for p in part.points:
            w = part.weight
            if isinstance(w, str):
                if w.endswith("_"):
                    w += "l" if p[0] > 0 else "r"
                w = {w: 1.0}
            elif callable(w):
                w = w(skin, p)
            out.append(strongest(w))
    return out


class Deformer:
    """Computes the vertices in a pose, as the game's graphics card does."""

    def __init__(self, points, weights, skeleton):
        self.skeleton = skeleton
        self.points = points
        index = {n: i for i, n in enumerate(skeleton.joints)}
        self.ids = np.zeros((len(points), 4), int)
        self.amount = np.zeros((len(points), 4))
        for i, w in enumerate(weights):
            for k, (n, v) in enumerate(w.items()):
                self.ids[i, k], self.amount[i, k] = index[n], v

    def __call__(self, pose):
        names, at = self.skeleton.joints, self.skeleton.at
        baked = pose.baked()
        r = np.array([baked[n][0] for n in names])
        t = np.array([baked[n][1] - baked[n][0] @ at[n] for n in names])
        moved = np.einsum("vkij,vj->vki", r[self.ids], self.points) + t[self.ids]
        return (moved * self.amount[..., None]).sum(1)


def use_gpu():
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    try:
        preferences = bpy.context.preferences.addons["cycles"].preferences
        preferences.compute_device_type = "OPTIX"
        preferences.get_devices()
        for device in preferences.devices:
            device.use = device.type == "OPTIX"
        scene.cycles.device = "GPU"
    except (TypeError, KeyError):
        pass


def corner_shade(model, points, reach):
    """How open each place is to the light, 0..1, baked with Cycles."""
    size = model.size
    use_gpu()
    scene = bpy.context.scene
    scene.cycles.samples = 64
    scene.cycles.seed = 1
    mesh = build_mesh(model, "bake", points)
    # The other copies must cast shade but not be painted: move their
    # coordinates away; "+1" already did that for them.
    thing = bpy.data.objects.new("bake", mesh)
    scene.collection.objects.link(thing)
    image = bpy.data.images.new("shade", size, size, float_buffer=True)
    image.colorspace_settings.name = "Non-Color"
    material = bpy.data.materials.new("bake")
    material.use_nodes = True
    nodes, links = material.node_tree.nodes, material.node_tree.links
    nodes.clear()
    ao = nodes.new("ShaderNodeAmbientOcclusion")
    ao.samples = 16
    ao.inputs["Distance"].default_value = reach
    glow = nodes.new("ShaderNodeEmission")
    out = nodes.new("ShaderNodeOutputMaterial")
    links.new(ao.outputs["AO"], glow.inputs[0])
    links.new(glow.outputs[0], out.inputs[0])
    target = nodes.new("ShaderNodeTexImage")
    target.image = image
    nodes.active = target
    mesh.materials.append(material)
    mesh.materials.append(material)
    bpy.context.view_layer.objects.active = thing
    thing.select_set(True)
    bpy.ops.object.bake(type="EMIT", margin=4, margin_type="EXTEND", use_clear=True)
    pixels = np.empty(size * size * 4, np.float32)
    image.pixels.foreach_get(pixels)
    bpy.data.objects.remove(thing)
    return pixels.reshape(size, size, 4)[::-1, :, 0].astype(float)


def paint_texture(model, path, points, reach=0.16, strength=0.75):
    """The picture and its two maps, `path` with _n and _orm at the end."""
    size = model.size
    picture = np.zeros((size, size, 3))
    slopes = np.zeros((size, size, 2))
    rough, metal = np.full((size, size), painting.MATTE), np.zeros((size, size))
    known = np.zeros((size, size), bool)
    for part in model.parts:
        if part.source is not part:
            continue
        x, y, w, h, turned = part.box
        columns, rows = (h, w) if turned else (w, h)
        p, n, u, v = resample(part, columns, rows)
        spot = painting.Spot(p, n, u, v, part.width, part.height, part.wrap)
        color = np.clip(part.paint(spot), 0, 1)
        color = painting.dabs(color, 1) if min(color.shape[:2]) > 12 and part.detail < 1.7 else color
        # The relief first knows the way around the part, then the picture's.
        across, down = part.width / max(columns - 1, 1), part.height / max(rows - 1, 1)
        slope = relief.lean(spot.h, across, down, part.wrap)
        shine = spot.rough, spot.metal
        if turned:
            color = color.transpose(1, 0, 2)
            slope = -slope.transpose(1, 0, 2)[..., ::-1]
            shine = [a.T for a in shine]
        picture[y : y + h, x : x + w] = color
        slopes[y : y + h, x : x + w] = slope
        rough[y : y + h, x : x + w], metal[y : y + h, x : x + w] = shine
        known[y : y + h, x : x + w] = True
    shade = corner_shade(model, points, reach)
    shade = 1 - strength * (1 - painting.smooth(0.05, 0.95, shade))
    for part in model.parts:
        if part.source is part and part.lightest:
            x, y, w, h, _ = part.box
            shade[y : y + h, x : x + w] = np.maximum(shade[y : y + h, x : x + w], part.lightest)
    # Corners become darker and a little warmer, not grey.
    tone = shade[..., None] ** np.array([0.9, 1.0, 1.0])
    picture = painting.spread(picture * np.where(known[..., None], tone, 1.0), known)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    painting.save_png(path, picture)
    slopes = painting.spread(np.concatenate([slopes, np.stack([rough, metal], -1)], -1), known)
    painting.save_png(path[:-4] + "_n.png", relief.normals(slopes[..., :2]))
    painting.save_png(path[:-4] + "_orm.png", relief.smaller(relief.shine(slopes[..., 2], slopes[..., 3])))


def surface_material(name, picture):
    material = bpy.data.materials.new(name)
    material.use_nodes = True
    nodes, links = material.node_tree.nodes, material.node_tree.links
    shader = nodes["Principled BSDF"]
    shader.inputs["Roughness"].default_value = 0.9
    shader.inputs["Metallic"].default_value = 0.0
    texture = nodes.new("ShaderNodeTexImage")
    texture.image = bpy.data.images.load(picture)
    links.new(texture.outputs["Color"], shader.inputs["Base Color"])
    material.use_backface_culling = True
    return material


def glow_material(color):
    material = bpy.data.materials.new("glow")
    material.use_nodes = True
    shader = material.node_tree.nodes["Principled BSDF"]
    shader.inputs["Base Color"].default_value = (*color, 1)
    shader.inputs["Emission Color"].default_value = (*color, 1)
    shader.inputs["Emission Strength"].default_value = 1.0
    material.use_backface_culling = True
    return material


def armature(skeleton):
    data = bpy.data.armatures.new("rig")
    thing = bpy.data.objects.new("rig", data)
    bpy.context.scene.collection.objects.link(thing)
    bpy.context.view_layer.objects.active = thing
    bpy.ops.object.mode_set(mode="EDIT")
    for name in skeleton.joints:
        bone = data.edit_bones.new(name)
        m = np.eye(4)
        m[:3, :3] = TO_BLENDER @ skeleton.axes(name)
        m[:3, 3] = TO_BLENDER @ skeleton.at[name]
        bone.head = (0, 0, 0)
        bone.tail = (0, 0.06, 0)
        bone.matrix = Matrix(m)
        bone.length = 0.06
        parent = skeleton.parent[name]
        if parent:
            bone.parent = data.edit_bones[parent]
    bpy.ops.object.mode_set(mode="OBJECT")
    for bone in thing.pose.bones:
        bone.rotation_mode = "QUATERNION"
    return thing


def add_clip(thing, skeleton, name, seconds, pose_at, loop):
    """One key per frame: curves are computed, not left to the player."""
    frames = round(seconds * FPS)
    action = bpy.data.actions.new(name)
    action.use_fake_user = True
    thing.animation_data_create()
    thing.animation_data.action = action
    poses = [pose_at(f / FPS) for f in range(frames)] + [pose_at(0.0 if loop else seconds)]
    turns = {n: [] for n in skeleton.joints}
    for pose in poses:
        for n in skeleton.joints:
            a = skeleton.axes(n)
            q = quaternion(a.T @ pose.turns[n] @ a)
            if turns[n] and np.dot(q, turns[n][-1]) < 0:
                q = -q
            turns[n].append(q)
    times = np.arange(frames + 1, dtype=float)

    def write(path, i, values):
        c = action.fcurve_ensure_for_datablock(thing, path, index=i)
        c.keyframe_points.add(len(times))
        c.keyframe_points.foreach_set("co", np.stack([times, values], 1).ravel())
        c.keyframe_points.foreach_set("interpolation", [1] * len(times))  # Linear.
        c.update()

    for n in skeleton.joints:
        for i in range(4):
            write(f'pose.bones["{n}"].rotation_quaternion', i, np.array(turns[n])[:, i])
    root = skeleton.joints[0]
    shifts = np.array([p.shift for p in poses])
    for i in range(3):  # The hips' own axes are the game's.
        write(f'pose.bones["{root}"].location', i, shifts[:, i])
    track = thing.animation_data.nla_tracks.new()
    track.name = name
    strip = track.strips.new(name, 0, action)
    strip.name = name
    thing.animation_data.action = None
    return action


def export(model, name, texture, skeleton=None, weights=None, clips=(), step=1, still=False):
    """clips: (name, seconds, function(seconds) -> Pose, loops); `step`: a key on
    every so many frames (the clips must last a multiple of it); `still`: keep joints that a clip
    holds in one place. Without it they are left at rest."""
    clear()
    mesh = build_mesh(model, name)
    mesh.materials.append(surface_material(texture, os.path.join(TEXTURES, texture + ".png")))
    if any(getattr(p, "glow", False) for p in model.parts):
        mesh.materials.append(glow_material(model.glow_color))
    thing = bpy.data.objects.new(name, mesh)
    bpy.context.scene.collection.objects.link(thing)
    if skeleton:
        rig = armature(skeleton)
        for joint in skeleton.joints:
            thing.vertex_groups.new(name=joint)
        for i, w in enumerate(weights):
            for joint, amount in w.items():
                thing.vertex_groups[joint].add([i], amount, "REPLACE")
        thing.parent = rig
        thing.modifiers.new("rig", "ARMATURE").object = rig
        for clip in clips:
            add_clip(rig, skeleton, *clip)
    path = os.path.join(MODELS, name + ".gltf")
    bpy.ops.export_scene.gltf(
        filepath=path, export_format="GLTF_SEPARATE", export_keep_originals=True, export_yup=True,
        export_apply=False, export_normals=True, export_tangents=False, export_materials="EXPORT",
        export_animations=bool(clips), export_animation_mode="NLA_TRACKS", export_force_sampling=True, export_frame_step=step,
        export_optimize_animation_size=True, export_optimize_animation_keep_anim_armature=still,
        export_skins=bool(skeleton), export_all_influences=False, export_def_bones=False,
        export_morph=False, export_lights=False, export_cameras=False, export_extras=False,
        export_vertex_color="NONE", export_rest_position_armature=True)
    tidy(path, [c[0] for c in clips], texture)
    relief.dress(path)
    return path


def tidy(path, order, texture):
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    if order:
        data["animations"].sort(key=lambda a: order.index(a["name"]))
    assert [i["uri"] for i in data["images"]] == [f"textures/{texture}.png"], data["images"]
    data["asset"]["generator"] = "tools/blender/humanoids"
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(data, f, separators=(",", ":"))
        f.write("\n")


_fresh = set()


def share_clips(path, shared, fresh=False):
    """Moves the clips of a file to `<shared>.bin`, one for all people with the
    same skeleton and movements. The first of a run writes it (with `fresh`, or
    if there is none); the others must have the very same clips."""
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    folder = os.path.dirname(path)
    own = os.path.join(folder, data["buffers"][0]["uri"])
    with open(own, "rb") as f:
        content = f.read()
    moving = []
    for a in data["animations"]:
        for s in a["samplers"]:
            for i in (s["input"], s["output"]):
                view = data["accessors"][i]["bufferView"]
                if view not in moving:
                    moving.append(view)
    parts = [bytearray(), bytearray()]
    for buffer, order in ((0, [i for i in range(len(data["bufferViews"])) if i not in moving]), (1, moving)):
        for i in order:
            v = data["bufferViews"][i]
            start = v.get("byteOffset", 0)
            piece = content[start : start + v["byteLength"]]
            parts[buffer] += b"\0" * (-len(parts[buffer]) % 4)
            v["buffer"], v["byteOffset"] = buffer, len(parts[buffer])
            parts[buffer] += piece
    target = os.path.join(folder, shared + ".bin")
    if not os.path.exists(target) or fresh and shared not in _fresh:
        with open(target, "wb") as f:
            f.write(parts[1])
        _fresh.add(shared)
    with open(target, "rb") as f:
        assert f.read() == parts[1], f"{path}: other clips than in {shared}.bin; build with --clips, and then everybody"
    with open(own, "wb") as f:
        f.write(parts[0])
    data["buffers"] = [{"byteLength": len(parts[0]), "uri": os.path.basename(own)}, {"byteLength": len(parts[1]), "uri": shared + ".bin"}]
    with open(path, "w", encoding="utf-8", newline="\n") as f:
        json.dump(data, f, separators=(",", ":"))
        f.write("\n")
