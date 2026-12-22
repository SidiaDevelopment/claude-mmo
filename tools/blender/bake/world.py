"""Builds a map in Blender from its layout and bakes with Cycles.

Everything that receives a place in the light map becomes ONE mesh whose UVs
already are positions in the atlas, so a pass is one bake of one object.
"""

import json
import math
import os
import time

import bpy
import numpy as np

import gltf

BOUNCES = 4


def to_blender(v):
    """(x, y, z) -> (x, -z, y), for rows of vectors."""
    return np.stack([v[:, 0], -v[:, 2], v[:, 1]], 1)


class Placed:
    def __init__(self, name, model, transform, tint, kind):
        self.name, self.model, self.kind = name, model, kind
        self.matrix = np.array(transform, float).reshape(4, 4).T
        self.tint = np.array(tint, float)


class Layout:
    def __init__(self, folder, name, models):
        self.path = os.path.join(folder, name + ".layout.json")
        with open(self.path, encoding="utf-8") as f:
            self.data = json.load(f)
        assert self.data["version"] == 1, "unknown version of the layout"
        self.light = self.data["light"]
        self.meshes, self.files, self.placed = {}, {}, []
        for g in self.data["generated"]:
            self._add(g["id"], os.path.join(folder, g["file"]), g["transform"], g.get("tint", (1, 1, 1)), g["class"])
        for i in self.data["instances"]:
            if i["class"] != "ignore":
                self._add(i["id"], os.path.join(models, i["model"]), i["transform"], i["tint"], i["class"])

    def _add(self, name, path, transform, tint, kind):
        assert kind in ("lightmapped", "caster"), kind
        path = os.path.normpath(path)
        if path not in self.meshes:
            self.meshes[path] = gltf.load(path)
            self.files[path] = gltf.files_of(path)
        self.placed.append(Placed(name, path, transform, tint[:3], kind))

    def receivers(self):
        return [p for p in self.placed if p.kind == "lightmapped"]

    def metres(self, placed):
        """Side of the surface that 0..1 of the light map UVs covers, if it
        were spread evenly."""
        area = used = 0.0
        for part in self.meshes[placed.model]:
            assert part.light_uv is not None, f"{placed.model} has no TEXCOORD_1"
            p = part.position @ placed.matrix[:3, :3].T
            area += np.linalg.norm(np.cross(p[1::3] - p[0::3], p[2::3] - p[0::3]), axis=1).sum() / 2
            a, b = part.light_uv[1::3] - part.light_uv[0::3], part.light_uv[2::3] - part.light_uv[0::3]
            used += np.abs(a[:, 0] * b[:, 1] - a[:, 1] * b[:, 0]).sum() / 2
        return math.sqrt(area / used)


# --- Blender -----------------------------------------------------------------

def reset(samples, adaptive=0.0):
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene = bpy.context.scene
    scene.render.engine = "CYCLES"
    preferences = bpy.context.preferences.addons["cycles"].preferences
    for kind in ("OPTIX", "CUDA", "HIP"):
        try:
            preferences.compute_device_type = kind
            preferences.get_devices()
        except TypeError:
            continue
        cards = [d for d in preferences.devices if d.type == kind]
        for d in preferences.devices:
            d.use = d.type == kind
        if cards:
            scene.cycles.device = "GPU"
            break
    c = scene.cycles
    c.samples = samples
    c.use_adaptive_sampling = adaptive > 0
    if adaptive > 0:  # Blender's own minimum would be 64 samples or more.
        c.adaptive_threshold, c.adaptive_min_samples = adaptive, min(16, samples)
    c.use_denoising = False
    c.max_bounces = c.diffuse_bounces = BOUNCES
    c.glossy_bounces = c.transmission_bounces = c.volume_bounces = 0
    c.transparent_max_bounces = 24
    c.sample_clamp_direct = c.sample_clamp_indirect = 0.0
    c.use_fast_gi = False
    c.seed = 1
    scene.view_settings.view_transform = "Standard"
    return scene


def lights(scene, light, sky=True, sun=True):
    """The same numbers as in the renderer; LIGHTMAPS.md explains the pi."""
    for o in [o for o in scene.objects if o.type == "LIGHT"]:
        bpy.data.objects.remove(o)
    if sun:
        lamp = bpy.data.lights.new("Sun", "SUN")
        color = np.array(light["sun_color"])
        lamp.energy = math.pi * color.max()
        lamp.color = color / color.max()
        lamp.angle = 0.0
        o = bpy.data.objects.new("Sun", lamp)
        from mathutils import Vector
        x, y, z = light["direction_to_sun"]
        o.rotation_euler = Vector((x, -z, y)).to_track_quat("Z", "Y").to_euler()
        scene.collection.objects.link(o)
    world = bpy.data.worlds.new("Sky")
    world.use_nodes = True
    nodes, links = world.node_tree.nodes, world.node_tree.links
    background = nodes["Background"]
    background.inputs[0].default_value = (*light["sky_light"], 1)
    background.inputs[1].default_value = 0.0
    if sky:  # Only above the horizon: below it the ground itself reflects.
        place = nodes.new("ShaderNodeTexCoord")
        parts = nodes.new("ShaderNodeSeparateXYZ")
        above = nodes.new("ShaderNodeMath")
        above.operation = "GREATER_THAN"
        above.inputs[1].default_value = 0.0
        links.new(place.outputs["Generated"], parts.inputs[0])
        links.new(parts.outputs["Z"], above.inputs[0])
        links.new(above.outputs[0], background.inputs[1])
    scene.world = world


def make_mesh(name, position, normal, color, uvs, slots, material_index):
    """Separate triangles, already in Blender's axes."""
    count = len(position)
    mesh = bpy.data.meshes.new(name)
    mesh.vertices.add(count)
    mesh.vertices.foreach_set("co", position.astype(np.float32).ravel())
    mesh.loops.add(count)
    mesh.loops.foreach_set("vertex_index", np.arange(count, dtype=np.int32))
    mesh.polygons.add(count // 3)
    mesh.polygons.foreach_set("loop_start", np.arange(0, count, 3, dtype=np.int32))
    for m in slots:
        mesh.materials.append(m)
    mesh.polygons.foreach_set("material_index", material_index.astype(np.int32))
    mesh.polygons.foreach_set("use_smooth", np.ones(count // 3, bool))
    mesh.update(calc_edges=True)
    for layer_name, uv in uvs.items():
        layer = mesh.uv_layers.new(name=layer_name)
        flipped = np.stack([uv[:, 0], 1.0 - uv[:, 1]], 1)
        layer.uv.foreach_set("vector", flipped.astype(np.float32).ravel())
    attribute = mesh.color_attributes.new("Color", "FLOAT_COLOR", "CORNER")
    attribute.data.foreach_set("color", np.column_stack([color, np.ones(count)]).astype(np.float32).ravel())
    if normal is not None:
        mesh.normals_split_custom_set(normal.astype(np.float32))
    return mesh


class Materials:
    """Diffuse surfaces with the colours of the game. `mode` can be switched:
    "light" for the bake, "inside" to find what is hidden in other things."""

    def __init__(self):
        self.known = {}

    def get(self, source):
        if source.key not in self.known:
            self.known[source.key] = self._make(source)
        return self.known[source.key][0]

    def _make(self, source):
        m = bpy.data.materials.new(os.path.basename(source.image or "plain"))
        m.use_nodes = True
        nodes, links = m.node_tree.nodes, m.node_tree.links
        nodes.clear()
        out = nodes.new("ShaderNodeOutputMaterial")
        color = nodes.new("ShaderNodeVertexColor")
        color.layer_name = "Color"
        tint = nodes.new("ShaderNodeAttribute")
        tint.attribute_type, tint.attribute_name = "OBJECT", "tint"

        def times(a, b):
            mix = nodes.new("ShaderNodeVectorMath")
            mix.operation = "MULTIPLY"
            links.new(a, mix.inputs[0])
            links.new(b, mix.inputs[1])
            return mix.outputs[0]
        albedo = times(color.outputs["Color"], tint.outputs["Vector"])
        picture = None
        if source.image:
            picture = nodes.new("ShaderNodeTexImage")
            picture.image = bpy.data.images.load(source.image, check_existing=True)
            picture.image.alpha_mode = "CHANNEL_PACKED"
            where = nodes.new("ShaderNodeUVMap")
            where.uv_map = "Texture"
            links.new(where.outputs[0], picture.inputs[0])
            albedo = times(albedo, picture.outputs["Color"])
        limit = nodes.new("ShaderNodeVectorMath")  # Nothing reflects more than it gets.
        limit.operation = "MINIMUM"
        limit.inputs[1].default_value = (0.95, 0.95, 0.95)
        links.new(albedo, limit.inputs[0])
        diffuse = nodes.new("ShaderNodeBsdfDiffuse")
        links.new(limit.outputs[0], diffuse.inputs["Color"])
        side = nodes.new("ShaderNodeNewGeometry")
        glow = nodes.new("ShaderNodeEmission")
        links.new(side.outputs["Backfacing"], glow.inputs["Strength"])
        white = nodes.new("ShaderNodeBsdfDiffuse")
        white.inputs["Color"].default_value = (0.8, 0.8, 0.8, 1)
        inside = nodes.new("ShaderNodeAddShader")
        links.new(glow.outputs[0], inside.inputs[0])
        links.new(white.outputs[0], inside.inputs[1])
        ends = {}
        for mode, shader in (("light", diffuse), ("inside", inside)):
            end = shader.outputs[0]
            if source.cutoff is not None:
                solid = nodes.new("ShaderNodeMath")
                solid.operation = "GREATER_THAN"
                solid.inputs[1].default_value = source.cutoff
                links.new(picture.outputs["Alpha"], solid.inputs[0])
                # The texel itself is always baked, also between the leaves.
                path = nodes.new("ShaderNodeLightPath")
                either = nodes.new("ShaderNodeMath")
                either.operation = "MAXIMUM"
                links.new(solid.outputs[0], either.inputs[0])
                links.new(path.outputs["Is Camera Ray"], either.inputs[1])
                hole = nodes.new("ShaderNodeBsdfTransparent")
                mix = nodes.new("ShaderNodeMixShader")
                links.new(either.outputs[0], mix.inputs[0])
                links.new(hole.outputs[0], mix.inputs[1])
                links.new(end, mix.inputs[2])
                end = mix.outputs[0]
            ends[mode] = end
        links.new(ends["light"], out.inputs[0])
        target = nodes.new("ShaderNodeTexImage")
        nodes.active = target
        return m, ends, out, target

    def mode(self, name):
        for m, ends, out, _ in self.known.values():
            m.node_tree.links.new(ends[name], out.inputs[0])

    def target(self, image):
        for m, _, _, node in self.known.values():
            node.image = image
            m.node_tree.nodes.active = node


def build(scene, layout, places, sizes, width, height, chosen=None):
    """All of the map. Returns the receiving object and the materials.
    With `chosen(placed, part)` only those parts receive, others only cast."""
    materials = Materials()
    receiver = build_receivers(scene, layout, places, sizes, width, height, materials, chosen or (lambda *_: True))
    if chosen:
        build_receivers(scene, layout, places, sizes, width, height, materials, lambda *a: not chosen(*a))
    build_casters(scene, layout, materials)
    return receiver, materials


def build_receivers(scene, layout, places, sizes, width, height, materials, chosen):
    columns = {k: [] for k in ("position", "normal", "color", "uv", "light", "slot")}
    slots = []
    for placed in layout.receivers():
        x, y = places[placed.name]
        turn = np.linalg.inv(placed.matrix[:3, :3])
        for part in layout.meshes[placed.model]:
            if not chosen(placed, part):
                continue
            m = materials.get(part.material)
            if m not in slots:
                slots.append(m)
            columns["position"].append(part.position @ placed.matrix[:3, :3].T + placed.matrix[:3, 3])
            # Normals of leaves are bent for the look, some point behind the
            # leaf, where a bake would find it dark.
            own = part.normal if part.material.cutoff is None else gltf.normals_of(part.position)
            normal = own @ turn
            columns["normal"].append(normal / np.maximum(np.linalg.norm(normal, axis=1, keepdims=True), 1e-20))
            columns["color"].append(part.color * placed.tint)
            columns["uv"].append(part.uv)
            size = sizes[placed.name]
            columns["light"].append((np.array([x, y]) + part.light_uv * size) / np.array([width, height]))
            columns["slot"].append(np.full(len(part.position) // 3, slots.index(m)))
    c = {k: np.concatenate(v) for k, v in columns.items()}
    mesh = make_mesh("receivers", to_blender(c["position"]), to_blender(c["normal"]), c["color"],
                     {"Texture": c["uv"], "Atlas": c["light"]}, slots, c["slot"])
    receiver = bpy.data.objects.new("receivers", mesh)
    receiver["tint"] = (1.0, 1.0, 1.0)
    mesh.uv_layers.active = mesh.uv_layers["Atlas"]
    scene.collection.objects.link(receiver)
    return receiver


def build_casters(scene, layout, materials):
    casters = {}
    from mathutils import Matrix
    axes = np.array([[1, 0, 0, 0], [0, 0, -1, 0], [0, 1, 0, 0], [0, 0, 0, 1]], float)
    for placed in layout.placed:
        if placed.kind != "caster":
            continue
        if placed.model not in casters:
            parts = layout.meshes[placed.model]
            own = []
            for p in parts:
                m = materials.get(p.material)
                if m not in own:
                    own.append(m)
            # Flat normals: the soft ones of leaves only serve the game's look.
            casters[placed.model] = make_mesh(
                os.path.basename(placed.model), to_blender(np.concatenate([p.position for p in parts])), None,
                np.concatenate([p.color if p.material.glow is None else np.tile(p.material.glow, (len(p.color), 1))
                                for p in parts]),
                {"Texture": np.concatenate([p.uv for p in parts])}, own,
                np.concatenate([np.full(len(p.position) // 3, own.index(materials.get(p.material))) for p in parts]))
            casters[placed.model].polygons.foreach_set("use_smooth", np.zeros(len(casters[placed.model].polygons), bool))
        o = bpy.data.objects.new(placed.name, casters[placed.model])
        o.matrix_world = Matrix((axes @ placed.matrix @ np.linalg.inv(axes)).tolist())
        o["tint"] = tuple(float(t) for t in placed.tint)
        scene.collection.objects.link(o)


def build_probes(scene, points, materials, width, height):
    """A tiny cube for each point; each side is one texel. In Blender's axes
    the engine's +X -X +Y -Y +Z -Z are +x -x +z -z -y +y."""
    directions = np.array([[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1], [0, -1, 0], [0, 1, 0]], float)
    centers = to_blender(points)
    position, normal, light = [], [], []
    for d, n in enumerate(directions):
        a = np.roll(np.abs(n), 1)
        b = np.cross(n, a)
        for i, j in ((-1, -1), (1, -1), (0, 1.4)):
            position.append(centers + n * 0.012 + (a * i + b * j) * 0.01)
            normal.append(np.tile(n, (len(centers), 1)))
            texel = np.arange(len(centers)) * 6 + d
            # A triangle larger than its texel around the texel's centre.
            light.append(np.stack([(texel % width + 0.5 + i * 0.45) / width, (texel // width + 0.5 + j * 0.45 - 0.1) / height], 1))
    # [side, corner, probe] -> triangles
    shape = lambda v, k: np.array(v).reshape(6, 3, len(centers), k).transpose(2, 0, 1, 3).reshape(-1, k)
    count = len(centers) * 18
    plain = gltf.Material()
    mesh = make_mesh("probes", shape(position, 3), shape(normal, 3), np.full((count, 3), 0.8),
                     {"Texture": np.zeros((count, 2)), "Atlas": shape(light, 2)}, [materials.get(plain)], np.zeros(count // 3))
    mesh.uv_layers.active = mesh.uv_layers["Atlas"]
    o = bpy.data.objects.new("probes", mesh)
    o["tint"] = (1.0, 1.0, 1.0)
    # Nothing sees the probes, not even they each other. The bake itself
    # counts as a camera, so for that they stay visible.
    for ray in ("diffuse", "glossy", "transmission", "volume_scatter", "shadow"):
        setattr(o, "visible_" + ray, False)
    scene.collection.objects.link(o)
    return o


UNTOUCHED = -1.0


def bake(scene, thing, materials, width, height, passes):
    """One Cycles bake into a float image; rows from the top. Texels that no
    surface covers keep the value UNTOUCHED."""
    image = bpy.data.images.new("bake", width, height, alpha=False, float_buffer=True)
    image.colorspace_settings.name = "Non-Color"
    start = np.full(width * height * 4, UNTOUCHED, np.float32)
    image.pixels.foreach_set(start)
    materials.target(image)
    bpy.ops.object.select_all(action="DESELECT")
    thing.select_set(True)
    bpy.context.view_layer.objects.active = thing
    bpy.ops.object.bake(type="DIFFUSE", pass_filter=passes, margin=0, use_clear=False, target="IMAGE_TEXTURES",
                        use_selected_to_active=False)
    out = np.empty(width * height * 4, np.float32)
    image.pixels.foreach_get(out)
    materials.target(None)
    bpy.data.images.remove(image)
    return out.reshape(height, width, 4)[::-1, :, :3].copy()


def bake_light(scene, thing, materials, light, width, height, apart=None):
    """Baked light as LIGHTMAPS.md defines it, what is covered, and how much
    of what each texel sees is the inside of something (0..1). `apart`, a
    dictionary, also gets the two kinds of light on their own."""
    times = [time.time()]
    materials.mode("light")
    lights(scene, light, sky=True, sun=False)
    total = bake(scene, thing, materials, width, height, {"DIRECT", "INDIRECT"})
    times.append(time.time())
    covered = total[..., 0] != UNTOUCHED
    lights(scene, light, sky=False, sun=True)
    bounced = bake(scene, thing, materials, width, height, {"INDIRECT"})
    times.append(time.time())
    if apart is not None:
        apart.update(sky=np.where(covered[..., None], total, 0.0), sun=np.where(covered[..., None], bounced, 0.0))
    total += bounced
    materials.mode("inside")
    lights(scene, light, sky=False, sun=False)
    c = scene.cycles
    before = c.samples, c.max_bounces, c.use_adaptive_sampling
    c.samples, c.max_bounces, c.use_adaptive_sampling = 128, 0, False
    inside = bake(scene, thing, materials, width, height, {"DIRECT", "INDIRECT"})[..., 0]
    c.samples, c.max_bounces, c.use_adaptive_sampling = before
    materials.mode("light")
    times.append(time.time())
    print("BAKE {}: sky {:.1f} s, bounced sun {:.1f} s, inside {:.1f} s".format(thing.name, *np.diff(times)), flush=True)
    total[~covered] = 0.0
    return np.maximum(total, 0.0), covered, np.where(covered, inside, 1.0)
