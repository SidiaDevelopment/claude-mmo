"""Skeleton, poses and leg placement, then Blender objects and the export.

Poses are computed here, in the game's axes, frame by frame: the body from
joint angles, the legs from where the feet are to be. Blender receives the
finished frames."""

import json
import math
import os

import bpy
import numpy as np
from mathutils import Matrix, Quaternion, Vector

from form import turn, unit

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
MODELS = os.path.join(ROOT, "assets", "models")
FPS = 60
LEGS = ["front_l", "front_r", "back_l", "back_r"]

# Game axes -> Blender's: x, -z, y.
AXES = np.array([[1.0, 0, 0], [0, 0, -1], [0, 1, 0]])


class Rig:
    """joints: name -> (parent, (x, y, z)); parents first. A leg is
    `front_upper_l`, `front_lower_l`, `front_foot_l`, `front_paw_l`."""

    def __init__(self, joints, sole):
        self.names, self.parent, self.rest = [], {}, {}
        for name, (parent, at) in joints.items():
            sides = [("_l", 1), ("_r", -1)] if name.endswith("_*") else [("", 1)]
            for end, s in sides:
                own = name[:-2] + end if end else name
                self.names.append(own)
                self.parent[own] = parent[:-2] + end if parent and parent.endswith("_*") else parent
                self.rest[own] = np.array(at, float) * (s, 1, 1)
        # From the paw joint to the point of the toes that leaves the ground last.
        self.toe = np.array(sole, float)

    def leg(self, leg):
        end, side = leg.split("_")
        return [f"{end}_{part}_{side}" for part in ("upper", "lower", "foot", "paw")]

    def stand(self, leg):
        """Where the toes are when it just stands."""
        return self.rest[self.leg(leg)[3]] + self.toe


class Pose:
    def __init__(self, rig):
        self.rig = rig
        self.angles = {}  # joint -> (pitch, yaw, roll), relative to its parent
        self.shift = np.zeros(3)
        self.feet = {}  # leg -> dict, see `foot`

    def turn(self, joint, pitch=0.0, yaw=0.0, roll=0.0):
        a = self.angles.get(joint, (0, 0, 0))
        self.angles[joint] = (a[0] + pitch, a[1] + yaw, a[2] + roll)
        return self

    def foot(self, leg, toes, heel=0.0, paw=0.0, loose=0.0, own=None):
        """toes: where they are, in the model's space; heel: how far the lower
        foot leans forward (degrees, negative: stretched ahead); paw: how far
        the toes point down. loose 0..1: how much of the place is taken from
        `own` instead, the same (toes, heel, paw) as seen from the body."""
        self.feet[leg] = dict(toes=np.array(toes, float), heel=heel, paw=paw, loose=loose, own=own)

    def solve(self):
        """Rotation (since rest) and place of every joint. Also notes how far
        feet had to be moved because the leg is too short."""
        rig = self.rig
        r, at = {}, {}
        self.short = {}
        ends = {name for leg in LEGS for name in rig.leg(leg)}
        for name in rig.names:
            if name in ends:
                continue
            parent = rig.parent[name]
            m = turn(*self.angles.get(name, (0, 0, 0)))
            if parent is None:
                r[name], at[name] = m, rig.rest[name] + self.shift
            else:
                r[name] = r[parent] @ m
                at[name] = at[parent] + r[parent] @ (rig.rest[name] - rig.rest[parent])
        for leg in LEGS:
            self._leg(leg, r, at)
        return r, at

    def _leg(self, leg, r, at):
        rig = self.rig
        upper, lower, foot, paw = rig.leg(leg)
        rest = rig.rest
        body = rig.parent[upper]
        hip = at[body] + r[body] @ (rest[upper] - rest[body])
        f = self.feet[leg]
        trunk = r[body] if not body.startswith("front_shoulder") else r[rig.parent[body]]
        toes, heel, bend, w = f["toes"], f["heel"], f["paw"], f["loose"]
        level = np.eye(3)
        if w > 0:
            o_toes, o_heel, o_paw = f["own"]
            base = rig.parent[body] if body.startswith("front_shoulder") else body
            there = at[base] + trunk @ (np.array(o_toes, float) - rest[base])
            toes = toes * (1 - w) + there * w
            heel, bend = heel * (1 - w) + o_heel * w, bend * (1 - w) + o_paw * w
            level = between(level, trunk, w)
        r_foot, r_paw = level @ turn(heel), level @ turn(bend)
        ankle = toes - r_paw @ rig.toe
        hock = ankle - r_foot @ (rest[paw] - rest[foot])
        a = np.linalg.norm(rest[lower] - rest[upper])
        b = np.linalg.norm(rest[foot] - rest[lower])
        d = hock - hip
        length = np.linalg.norm(d)
        longest = 0.997 * (a + b)
        if length > longest:
            self.short[leg] = length - longest
            hock = hip + d / length * longest
            length = longest
        d = unit(hock - hip)
        # Knees point the way they do at rest.
        knee_way = rest[lower] - rest[upper]
        line = unit(rest[foot] - rest[upper])
        pole = level @ unit(knee_way - line * (knee_way @ line))
        pole = unit(pole - d * (pole @ d))
        length = max(length, abs(a - b) + 1e-4)
        x = (a * a - b * b + length * length) / (2 * length)
        knee = hip + d * x + pole * math.sqrt(max(a * a - x * x, 0))
        side = level @ np.array([1.0, 0, 0])
        r[upper] = aim(rest[lower] - rest[upper], knee - hip, side)
        r[lower] = aim(rest[foot] - rest[lower], hock - knee, side)
        r[foot], r[paw] = r_foot, r_paw
        at[upper], at[lower], at[foot] = hip, knee, hock
        at[paw] = hock + r_foot @ (rest[paw] - rest[foot])


def between(a, b, t):
    q = Matrix(a).to_quaternion().slerp(Matrix(b).to_quaternion(), t)
    return np.array(q.to_matrix())


def aim(before, after, side):
    """The rotation that takes direction `before` to `after` and leaves the
    animal's side axis as it is as far as possible."""
    def frame(d, x):
        d = unit(d)
        x = unit(x - d * (x @ d))
        return np.stack([x, d, np.cross(x, d)], 1)

    return frame(after, side) @ frame(before, np.array([1.0, 0, 0])).T


def skin(rig, solved, p, w):
    """Vertices of the mesh in a pose."""
    r, at = solved
    out = np.zeros_like(p)
    for j, name in enumerate(rig.names):
        i = np.nonzero(w[:, j])[0]
        out[i] += w[i, j, None] * ((p[i] - rig.rest[name]) @ r[name].T + at[name])
    return out


# --- curves over time ----------------------------------------------------------

def curve(t, *keys):
    """Smooth value through (time, value) keys, without overshooting between
    them (monotone cubic). Values may be tuples."""
    times = [k[0] for k in keys]
    v = [np.asarray(k[1], float) for k in keys]
    if t <= times[0]:
        return v[0]
    if t >= times[-1]:
        return v[-1]
    i = max(j for j in range(len(times) - 1) if times[j] <= t)

    def slope(j):
        if j == 0 or j == len(times) - 1:
            return np.zeros_like(v[j])
        h0, h1 = times[j] - times[j - 1], times[j + 1] - times[j]
        d0, d1 = (v[j] - v[j - 1]) / h0, (v[j + 1] - v[j]) / h1
        same = d0 * d1 > 0
        w0, w1 = 2 * h1 + h0, h1 + 2 * h0
        with np.errstate(divide="ignore", invalid="ignore"):
            m = (w0 + w1) / (w0 / d0 + w1 / d1)
        return np.where(same, m, 0.0)

    h = times[i + 1] - times[i]
    s = (t - times[i]) / h
    a, b = slope(i) * h, slope(i + 1) * h
    return ((2 * s**3 - 3 * s**2 + 1) * v[i] + (s**3 - 2 * s**2 + s) * a
            + (-2 * s**3 + 3 * s**2) * v[i + 1] + (s**3 - s**2) * b)


def wave(t, cycles=1.0, phase=0.0):
    return math.sin(2 * math.pi * (t * cycles + phase))


# --- Blender -------------------------------------------------------------------

def to_blender(v):
    return Vector(AXES @ np.asarray(v, float))


def build(name, rig, p, n, w, faces, uvs, glow, clips, texture):
    """clips: name -> list of solved poses, one per frame. glow: faces that
    shine by themselves. Leaves the scene ready for `export`."""
    scene = bpy.context.scene
    scene.render.fps = FPS
    w = np.where(w < 0.02, 0, w)
    few = np.argsort(-w, 1)[:, :4]  # The engine reads four joints per vertex.
    kept = np.zeros_like(w)
    np.put_along_axis(kept, few, np.take_along_axis(w, few, 1), 1)
    w = kept / kept.sum(1, keepdims=True)

    arm = bpy.data.armatures.new(name + "_rig")
    figure = bpy.data.objects.new(name, arm)
    scene.collection.objects.link(figure)
    bpy.context.view_layer.objects.active = figure
    bpy.ops.object.mode_set(mode="EDIT")
    for j in rig.names:
        bone = arm.edit_bones.new(j)
        children = [c for c in rig.names if rig.parent[c] == j]
        head = to_blender(rig.rest[j])
        tail = to_blender(rig.rest[children[0]]) if children else head + Vector((0, -0.05, 0))
        if (tail - head).length < 0.02:
            tail = head + Vector((0, 0, 0.05))
        bone.head, bone.tail, bone.roll = head, tail, 0.0
        if rig.parent[j]:
            bone.parent = arm.edit_bones[rig.parent[j]]
    bpy.ops.object.mode_set(mode="OBJECT")
    rest = {b.name: b.matrix_local.copy() for b in arm.bones}

    data = bpy.data.meshes.new(name)
    data.from_pydata([to_blender(v) for v in p], [], faces)
    layer = data.uv_layers.new(name="UVMap")
    layer.data.foreach_set("uv", np.concatenate(uvs).ravel())
    data.materials.append(material(name, texture, False))
    data.materials.append(material(name + "_glow", texture, True))
    for polygon, shines in zip(data.polygons, glow):
        polygon.material_index = int(shines)
        polygon.use_smooth = True
    data.validate()
    data.normals_split_custom_set_from_vertices([to_blender(v) for v in n])
    mesh = bpy.data.objects.new(name + "_mesh", data)
    scene.collection.objects.link(mesh)
    mesh.parent = figure
    mesh.modifiers.new("rig", "ARMATURE").object = figure
    for j, joint in enumerate(rig.names):
        group = mesh.vertex_groups.new(name=joint)
        for i in np.nonzero(w[:, j])[0]:
            group.add([int(i)], float(w[i, j]), "REPLACE")

    figure.animation_data_create()
    for bone in figure.pose.bones:
        bone.rotation_mode = "QUATERNION"
    c = Matrix(AXES).to_4x4()
    for clip, frames in clips.items():
        action = bpy.data.actions.new(clip)
        action.use_fake_user = True
        figure.animation_data.action = action
        last = {}
        for frame, (r, at) in enumerate(frames):
            now = {}
            for j in rig.names:
                m = c @ Matrix(r[j]).to_4x4() @ c.inverted()
                m.translation = to_blender(at[j])
                turned = rest[j].copy()
                turned.translation = (0, 0, 0)
                now[j] = m @ turned
                parent = rig.parent[j]
                if parent:
                    local = (now[parent] @ rest[parent].inverted() @ rest[j]).inverted() @ now[j]
                else:
                    local = rest[j].inverted() @ now[j]
                bone = figure.pose.bones[j]
                q = local.to_quaternion()
                if j in last and q.dot(last[j]) < 0:
                    q.negate()
                last[j] = q
                bone.rotation_quaternion = q
                bone.keyframe_insert("rotation_quaternion", frame=frame)
                if parent is None:
                    bone.location = local.translation
                    bone.keyframe_insert("location", frame=frame)
        track = figure.animation_data.nla_tracks.new()
        track.name = clip
        track.strips.new(clip, 0, action)
        track.mute = True
        figure.animation_data.action = None
    for bone in figure.pose.bones:
        bone.rotation_quaternion = Quaternion()
        bone.location = (0, 0, 0)
    return figure, mesh


def material(name, texture, glows):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    m.use_backface_culling = True
    shader = m.node_tree.nodes["Principled BSDF"]
    shader.inputs["Metallic"].default_value = 0.0
    shader.inputs["Roughness"].default_value = 1.0
    image = m.node_tree.nodes.new("ShaderNodeTexImage")
    image.image = bpy.data.images.load(texture, check_existing=True)
    m.node_tree.links.new(image.outputs["Color"], shader.inputs["Base Color"])
    if glows:
        m.node_tree.links.new(image.outputs["Color"], shader.inputs["Emission Color"])
        shader.inputs["Emission Strength"].default_value = 1.0
    return m


def export(name, figure, mesh):
    path = os.path.join(MODELS, name + ".gltf")
    for o in bpy.data.objects:
        o.select_set(o in (figure, mesh))
    bpy.ops.export_scene.gltf(
        filepath=path, export_format="GLTF_SEPARATE", use_selection=True, export_yup=True, export_apply=False,
        export_keep_originals=True, export_texcoords=True, export_normals=True, export_vertex_color="NONE",
        export_animations=True, export_animation_mode="NLA_TRACKS", export_force_sampling=True, export_frame_step=1,
        export_optimize_animation_size=True, export_anim_slide_to_zero=True, export_skins=True,
        export_influence_nb=4, export_morph=False, export_cameras=False, export_lights=False, export_extras=False)
    return path
