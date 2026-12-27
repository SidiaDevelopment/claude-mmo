"""Pictures of the exported files, for judging them:

    blender -b --factory-startup --python tools/blender/humanoids/preview.py -- OUT_FOLDER WHAT...

WHAT: `views:player` (front, side, back, 3/4), `face:player`, `clip:player:walk`
(contact sheet: side view above, 3/4 view below), `weapon:sword`,
`armed:player:sword` (the blow), `group` (all together).
Townsfolk: `crowd` or `crowd:180` (everybody, from the front or turned by so many
degrees), `faces:smith,baker` (close up), `acts:smith:walk,sit:-35` (eight
frames of each of these clips, with tools and seats, turned by so many degrees),
`tools`, `loads` (what they carry), `carrying:baker=bread,nils=bucket` (the clip
`carry` from the side, the front and above). OUT_FOLDER must be an absolute path.
"""

import math
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True

import bpy  # noqa: E402
import numpy as np  # noqa: E402
from mathutils import Matrix, Vector  # noqa: E402

import painting  # noqa: E402
import stage  # noqa: E402
import glb  # noqa: E402  (stage has put its folder on the path)

HOLDS = {"player": "sword", "bandit": "saber", "merchant": None}
IN_HAND = {"hammer": "tool_hammer", "saw": "tool_saw", "sweep": "tool_broom", "drink": "tool_cup", "sit_drink": "tool_cup", "fish": "tool_rod"}
AT = {"sit": ("bench", 0.0), "sit_drink": ("bench", 0.0), "hammer": ("anvil", 0.75), "work_low": ("row_cabbages", 0.75)}


def reset(width, height, samples=40):
    stage.clear()
    stage.use_gpu()
    scene = bpy.context.scene
    scene.cycles.samples = samples
    scene.cycles.use_denoising = True
    scene.cycles.max_bounces = 3
    scene.render.resolution_x, scene.render.resolution_y = width, height
    scene.view_settings.view_transform = "Standard"
    sun = bpy.data.objects.new("Sun", bpy.data.lights.new("Sun", "SUN"))
    sun.data.energy = 0.9 * math.pi
    sun.data.color = (1.0, 0.95, 0.85)
    sun.data.angle = 0.03
    sun.rotation_euler = Vector((-0.5, 0.6, -1.0)).to_track_quat("-Z", "Y").to_euler()
    scene.collection.objects.link(sun)
    world = bpy.data.worlds.new("Sky")
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs[0].default_value = (0.34, 0.38, 0.45, 1)
    scene.world = world


def plane(z=0.0, size=60, color=(0.16, 0.20, 0.11)):
    mesh = bpy.data.meshes.new("ground")
    mesh.from_pydata([(-size, -size, z), (size, -size, z), (size, size, z), (-size, size, z)], [], [(0, 1, 2, 3)])
    m = bpy.data.materials.new("ground")
    m.use_nodes = True
    m.node_tree.nodes["Principled BSDF"].inputs["Base Color"].default_value = (*color, 1)
    m.node_tree.nodes["Principled BSDF"].inputs["Specular IOR Level"].default_value = 0
    mesh.materials.append(m)
    bpy.context.scene.collection.objects.link(bpy.data.objects.new("ground", mesh))


def culled(material):
    """The game does not draw the backs of surfaces; nor should this."""
    nodes, links = material.node_tree.nodes, material.node_tree.links
    out = next(n for n in nodes if n.type == "OUTPUT_MATERIAL")
    for n in nodes:
        if n.type == "BSDF_PRINCIPLED":
            n.inputs["Specular IOR Level"].default_value = 0
    shader = out.inputs[0].links[0].from_socket
    side, clear, mix = (nodes.new(n) for n in ("ShaderNodeNewGeometry", "ShaderNodeBsdfTransparent", "ShaderNodeMixShader"))
    links.new(side.outputs["Backfacing"], mix.inputs[0])
    links.new(shader, mix.inputs[1])
    links.new(clear.outputs[0], mix.inputs[2])
    links.new(mix.outputs[0], out.inputs[0])


class Actor:
    """An imported file whose poses can be frozen and placed."""

    def __init__(self, name):
        before = set(bpy.data.objects)
        bpy.ops.import_scene.gltf(filepath=glb.file(os.path.join(stage.MODELS, name + ".gltf")), bone_heuristic="BLENDER")
        new = [o for o in bpy.data.objects if o not in before]
        self.meshes = [o for o in new if o.type == "MESH" and len(o.data.vertices) > 45 or o.type == "MESH" and o.name == name]
        self.rig = next((o for o in new if o.type == "ARMATURE"), None)
        for o in new:
            o.hide_render = True
            for slot in o.material_slots:
                if slot.material and not slot.material.get("culled"):
                    slot.material["culled"] = True
                    culled(slot.material)
        self.clips = {}
        if self.rig:
            for track in list(self.rig.animation_data.nla_tracks) if self.rig.animation_data else []:
                self.clips[track.name] = (track.strips[0].action, track.strips[0].action_slot)
                track.mute = True

    def length(self, clip):
        return self.clips[clip][0].frame_range[1] / stage.FPS

    def pose(self, clip, seconds):
        if clip:
            self.rig.animation_data.action, slot = self.clips[clip]
            self.rig.animation_data.action_slot = slot
            frame = seconds * stage.FPS
            bpy.context.scene.frame_set(int(frame), subframe=frame - int(frame))
        bpy.context.view_layer.update()

    def frozen(self):
        graph = bpy.context.evaluated_depsgraph_get()
        return [(bpy.data.meshes.new_from_object(o.evaluated_get(graph), depsgraph=graph), o.matrix_world.copy()) for o in self.meshes]

    def hand(self):
        """The joint the game puts the weapon at, in Blender's axes."""
        return self.rig.matrix_world @ self.rig.pose.bones["hand_r"].matrix


def put(frozen, x=0.0, y=0.0, z=0.0, turn=0.0, own=None):
    place = Matrix.Translation((x, y, z)) @ Matrix.Rotation(math.radians(turn), 4, "Z")
    for mesh, matrix in frozen:
        o = bpy.data.objects.new("copy", mesh)
        o.matrix_world = place @ (own @ matrix if own else matrix)
        bpy.context.scene.collection.objects.link(o)


# A weapon file is in the game's axes; Blender turned it on import. In the
# hand it needs its own axes back.
UNTURN = Matrix(((1, 0, 0, 0), (0, 0, 1, 0), (0, -1, 0, 0), (0, 0, 0, 1)))


def put_with_weapon(actor, weapon, **where):
    put(actor.frozen(), **where)
    if weapon:
        put(weapon, own=actor.hand() @ UNTURN, **where)


def shoot(path, eye, target, field=None, ortho=None):
    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    camera.location = eye
    camera.rotation_euler = (Vector(target) - Vector(eye)).to_track_quat("-Z", "Y").to_euler()
    if ortho:
        camera.data.type = "ORTHO"
        camera.data.ortho_scale = ortho
    else:
        camera.data.sensor_fit = "VERTICAL"
        camera.data.angle = math.radians(field)
    scene = bpy.context.scene
    scene.collection.objects.link(camera)
    scene.camera = camera
    scene.render.filepath = path
    bpy.ops.render.render(write_still=True)


def picture(path):
    image = bpy.data.images.load(path)
    w, h = image.size
    data = np.empty(w * h * 4, np.float32)
    image.pixels.foreach_get(data)
    return data.reshape(h, w, 4)[::-1, :, :3]


def views(folder, name):
    reset(1600, 780)
    plane()
    actor = Actor(name)
    weapon = Actor(HOLDS[name]).frozen() if HOLDS[name] else None
    # Off the first frame of `idle`; front, side, back, 3/4.
    actor.pose("idle", 0.6)
    for i, turn in enumerate((0, 90, 180, -35)):
        put_with_weapon(actor, weapon, x=(i - 1.5) * 1.25, turn=turn)
    shoot(os.path.join(folder, f"{name}-views.png"), (0, -9, 1.55), (0, 0, 0.94), field=14.5)


def rest(folder, name):
    reset(1500, 1000)
    plane()
    actor = Actor(name)
    actor.pose(None, 0)
    for i, turn in enumerate((0, 90, 180)):
        put(actor.frozen(), x=(i - 1.0) * 1.1, turn=turn)
    shoot(os.path.join(folder, f"{name}-rest.png"), (0, -9, 1.3), (0, 0, 0.92), field=13)


def face(folder, name):
    reset(1500, 720)
    plane()
    actor = Actor(name)
    actor.pose("idle", 0.0)
    for i, turn in enumerate((0, -40, 90, 180)):
        put(actor.frozen(), x=(i - 1.5) * 0.62, turn=turn)
    shoot(os.path.join(folder, f"{name}-face.png"), (0, -6, 1.75), (0, 0, 1.53), field=10.5)


def clip(folder, name, which, count=10):
    rows = []
    for row, turn in enumerate((90, -35)):
        spacing = {"death": 1.95, "attack": 1.65}.get(which, 1.25)
        columns = 8 if which == "death" else count
        wide = spacing * columns
        reset(2000, int(2000 * 2.25 / wide), 24)
        plane()
        actor = Actor(name)
        weapon = Actor(HOLDS[name]).frozen() if HOLDS[name] else None
        length = actor.length(which)
        for i in range(columns):
            last = columns if which in ("walk", "idle") else columns - 1
            actor.pose(which, length * i / last)
            put_with_weapon(actor, weapon, x=(i - (columns - 1) / 2) * spacing, turn=turn)
        path = os.path.join(folder, f"{name}-{which}-{row}.png")
        shoot(path, (0, -30, 6.0 if which == "death" else 3.2), (0, 0, 0.88), ortho=wide)
        rows.append(picture(path))
        os.remove(path)
    painting.save_png(os.path.join(folder, f"{name}-{which}.png"), np.concatenate(rows))


def weapon(folder, name):
    reset(1100, 700)
    plane(-0.6)
    thing = Actor(name).frozen()
    # Flat side, edge side, and lying askew.
    for x, turn, lean in ((-0.55, 90, 0), (-0.15, 0, 0), (0.45, 60, 32)):
        put(thing, own=Matrix.Rotation(math.radians(turn), 4, "Z"), x=x, z=-0.42)
        bpy.context.scene.collection.objects[-1].matrix_world = (
            Matrix.Translation((x, 0, -0.42)) @ Matrix.Rotation(math.radians(lean), 4, "Y") @ Matrix.Rotation(math.radians(turn), 4, "Z")
            @ thing[0][1])
    shoot(os.path.join(folder, f"weapon-{name}.png"), (0.2, -5, 0.5), (0, 0, 0), field=15)


def armed(folder, name, with_):
    reset(1500, 760)
    plane()
    actor = Actor(name)
    thing = Actor(with_).frozen()
    for i, (t, turn) in enumerate(((0.20, -35), (0.35, 90), (0.35, -35), (0.35, 0))):
        actor.pose("attack", t)
        put_with_weapon(actor, thing, x=(i - 1.5) * 1.75, turn=turn)
    shoot(os.path.join(folder, f"{name}-with-{with_}.png"), (0, -10, 1.9), (0, 0, 0.98), field=21)


def group(folder, *names):
    reset(1600, 900, 64)
    plane()
    for i, name in enumerate(names or ("bandit", "player", "merchant")):
        actor = Actor(name)
        thing = Actor(HOLDS[name]).frozen() if HOLDS[name] else None
        actor.pose("idle", 0.8)
        put_with_weapon(actor, thing, x=(i - 1) * 1.3, turn=(18, 0, -18)[i])
    shoot(os.path.join(folder, "group.png"), (0.6, -7.5, 2.3), (0, 0, 0.95), field=22)


def crowd(folder, turn="0"):
    import folk

    reset(2400, 1500, 48)
    plane()
    names = list(folk.LOOKS)
    for i, who in enumerate(names):
        row, column = divmod(i, 9)
        actor = Actor("folk_" + who)
        actor.pose("idle", 0.7 * i % 5)
        k = folk.LOOKS[who]["scale"]
        put([(mesh, Matrix.Scale(k, 4) @ matrix) for mesh, matrix in actor.frozen()], x=(column - 4) * 1.05 + 0.5 * (row % 2), y=row * 2.0, turn=float(turn) + 8 * (4 - column) / 4)
    shoot(os.path.join(folder, f"crowd{'' if turn == '0' else '-' + turn}.png"), (0, -13.5, 5.6), (0, 2.0, 0.75), field=25)


def faces(folder, who, tag="faces"):
    names = who.split(",")
    reset(2000, 1000, 48)
    plane()
    for i, name in enumerate(names):
        for turn, y, z in ((-28, 0, 0.0), (125, 1.2, 0.0)):
            actor = Actor("folk_" + name)
            actor.pose("idle", 0.3)
            put(actor.frozen(), x=(i - (len(names) - 1) / 2) * 0.72 + (0.36 if y else 0), y=y, turn=turn)
    shoot(os.path.join(folder, f"{tag}-{'-'.join(names)}.png"), (0, -7, 2.6), (0, 0.3, 1.36), field=11.5)


def acts(folder, who, which, turn="-35"):
    import chores
    import folk

    rows, name = [], "folk_" + who
    for clip_ in which.split(","):
        reset(2000, 420, 24)
        plane()
        actor = Actor(name)
        tool = Actor(IN_HAND[clip_]).frozen() if clip_ in IN_HAND else None
        if tool and folk.LOOKS[who]["moves"] == "child":
            tool = [(mesh, Matrix.Scale(chores.CHILD_TOOL, 4) @ matrix) for mesh, matrix in tool]
        near = Actor(AT[clip_][0]).frozen() if clip_ in AT and not (clip_ == "work_low" and float(turn) > 0) else None
        length = actor.length(clip_)
        spacing = 1.32
        for i in range(8):
            actor.pose(clip_, length * i / 8)
            where = dict(x=(i - 3.5) * spacing, turn=float(turn))
            put_with_weapon(actor, tool, **where)
            if near:
                put(near, own=Matrix.Translation((0, -AT[clip_][1], 0)) @ Matrix.Rotation(math.radians(90 if clip_ == "hammer" else 0), 4, "Z"), **where)
        path = os.path.join(folder, f"part-{clip_}.png")
        shoot(path, (0, -30, 4.5), (0, 0, 0.98), ortho=8 * spacing)
        rows.append(picture(path))
        os.remove(path)
    painting.save_png(os.path.join(folder, f"{who}-{which.replace(',', '-')}{'' if turn == '-35' else '-turned' + turn}.png"), np.concatenate(rows))


def tools(folder):
    from tools import ALL

    reset(1400, 900)
    plane(-0.5)
    for i, what in enumerate(ALL):
        put(Actor("tool_" + what).frozen(), x=(i - 3) * 0.42, turn=65)
    shoot(os.path.join(folder, "tools.png"), (0, -8, 1.0), (0, 0, 0.62), field=21)


def loads(folder):
    from loads import ALL

    reset(2000, 1100)
    plane(-0.25)
    for i, what in enumerate(ALL):
        put(Actor("load_" + what).frozen(), x=(i % 5 - 2) * 0.85, y=(i // 5) * 1.0, turn=-20)
    shoot(os.path.join(folder, "loads.png"), (0, -8, 4.6), (0, 0.45, 0.0), field=16)


def between(actor, up, forward, size):
    """Where the client puts a load (client/src/view/townsfolk/carrying.rs), in Blender's axes."""
    bones = actor.rig.pose.bones
    left, right = ((actor.rig.matrix_world @ bones[n].matrix).translation for n in ("hand_l", "hand_r"))
    x = (left - right).normalized()
    front = x.cross(Vector((0, 0, 1))).normalized()
    above = front.cross(x)
    m = Matrix((x, -front, above)).transposed().to_4x4()
    m.translation = (left + right) / 2 + above * up + front * forward
    return m @ Matrix.Scale(size, 4)


def carrying(folder, pairs):
    import tomllib

    import folk

    with open(os.path.join(stage.MODELS, "townsfolk.toml"), "rb") as f:
        hold = tomllib.load(f)["hold"]
    rows = []
    for pair in pairs.split(","):
        who, what = pair.split("=")
        reset(2000, 560, 24)
        plane()
        actor, thing = Actor("folk_" + who), Actor("load_" + what).frozen()
        h = hold[folk.LOOKS[who]["moves"]]
        for i, turn in enumerate((90, 90, 90, 90, 0, -35, -35, 180)):
            actor.pose("carry", actor.length("carry") * (i % 4) / 4)
            where = dict(x=(i - 3.5) * 1.0, turn=turn)
            put(actor.frozen(), **where)
            put(thing, own=between(actor, h["up"], h["forward"], h["size"]), **where)
        path = os.path.join(folder, "part.png")
        shoot(path, (0, -30, 9), (0, 0, 0.98), ortho=8.0)
        rows.append(picture(path))
        os.remove(path)
    painting.save_png(os.path.join(folder, "carrying-" + "-".join(p.split("=")[0] for p in pairs.split(",")) + ".png"), np.concatenate(rows))


if __name__ == "__main__":
    folder, *jobs = sys.argv[sys.argv.index("--") + 1 :]
    os.makedirs(folder, exist_ok=True)
    for job in jobs:
        what, *rest_ = job.split(":")
        globals()[what](folder, *rest_)
        print("PICTURE", job, flush=True)
