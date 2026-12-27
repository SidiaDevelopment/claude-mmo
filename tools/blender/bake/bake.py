"""Bakes the ambient light of the maps:

    blender -b --factory-startup --python tools/blender/bake/bake.py -- LAYOUT_FOLDER OUTPUT_FOLDER [MAP...]

--samples N    light paths per texel and pass (default 512)
--adaptive T   stop early at texels whose noise is below T, for example 0.01
               (default 0: every texel gets all samples)
--probe-samples N  the same for the probes, which are few and get no noise
               removal (default: as --samples, never adaptive)
--density F    texels per metre, times F (default 1)
--only WHAT    lightmap or probes: bake and write only that
--parts DIR    also save sky light and bounced sun apart, before the noise is
               removed (MAP.parts.npz; not read by the game)
--models DIR   the models named in the layout (default assets/models)
--pictures DIR also save the light map as a PNG to look at

README.md in this folder describes the files that are written.
"""

import hashlib
import json
import os
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.dont_write_bytecode = True

import bpy  # noqa: E402
import numpy as np  # noqa: E402

import atlas  # noqa: E402
import world  # noqa: E402

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
VERSION = 1

# Texels per metre of surface, and the smallest and largest side in texels.
DENSITY = {
    "ground": (14, 256, 1536),
    "ground_outer": (1.6, 64, 448),
    "town_wall": (12, 64, 640),
    "ruin": (20, 64, 512),
    "house": (26, 256, 1024),
    "house_stone": (26, 256, 1024),
    "house_thatched": (26, 256, 1024),
    "well": (32, 64, 384),
    "market_stall": (32, 64, 448),
    "fence": (10, 32, 32),
}
OTHERS = (24, 48, 128)
# A texel that sees more than this of the inside of things lies within one.
HIDDEN = 0.22
SPACING = 2.0  # metres between probes, sideways
LAYERS = (0.5, 2.0)  # heights of the probes


def density(name, model, scale=1.0):
    per_metre, low, high = density_of(name, model)
    return (per_metre, low, high) if scale == 1.0 else (per_metre * scale, max(int(low * scale), 16), int(high * scale))


def density_of(name, model):
    if model.endswith((".gltf", ".glb")):
        key = os.path.splitext(os.path.basename(model))[0]
        if "." in key:  # A generated mesh: MAP.ID
            key = name.rsplit("_", 1)[0] if name.startswith("ruin_") else name
        return DENSITY.get(key, OTHERS)
    return OTHERS


def sha256(paths):
    h = hashlib.sha256()
    for path in paths:
        with open(path, "rb") as f:
            h.update(f.read())
    return h.hexdigest()


def fnv1a(path):
    """64 bit FNV-1a: a stale check that needs no library in the client."""
    h = 0xCBF29CE484222325
    with open(path, "rb") as f:
        for b in f.read():
            h = (h ^ b) * 0x100000001B3 & 0xFFFFFFFFFFFFFFFF
    return f"{h:016x}"


def denoise(image):
    """Intel's denoiser, through the compositor; `image` has no gaps."""
    h, w = image.shape[:2]
    folder = tempfile.mkdtemp(prefix="bake-")
    source = bpy.data.images.new("noisy", w, h, alpha=False, float_buffer=True)
    source.colorspace_settings.name = "Non-Color"
    source.pixels.foreach_set(np.dstack([image, np.ones((h, w))])[::-1].astype(np.float32).ravel())
    scene = bpy.data.scenes.new("denoise")
    scene.render.resolution_x, scene.render.resolution_y, scene.render.resolution_percentage = w, h, 100
    scene.render.engine = "CYCLES"
    scene.cycles.samples = 1
    camera = bpy.data.objects.new("camera", bpy.data.cameras.new("camera"))
    scene.collection.objects.link(camera)
    scene.camera = camera
    scene.view_settings.view_transform = "Standard"
    tree = bpy.data.node_groups.new("denoise", "CompositorNodeTree")
    tree.interface.new_socket("Image", in_out="OUTPUT", socket_type="NodeSocketColor")
    scene.compositing_node_group = tree
    scene.render.use_compositing = True
    read, clean, out = (tree.nodes.new(n) for n in ("CompositorNodeImage", "CompositorNodeDenoise", "NodeGroupOutput"))
    read.image = source
    clean.inputs["HDR"].default_value = True
    tree.links.new(read.outputs["Image"], clean.inputs["Image"])
    tree.links.new(clean.outputs["Image"], out.inputs[0])
    settings = scene.render.image_settings
    settings.file_format, settings.color_mode, settings.color_depth = "OPEN_EXR", "RGB", "32"
    scene.render.filepath = os.path.join(folder, "clean.exr")
    bpy.ops.render.render(write_still=True, scene=scene.name)
    result = bpy.data.images.load(scene.render.filepath)
    result.colorspace_settings.name = "Non-Color"
    pixels = np.empty(w * h * 4, np.float32)
    result.pixels.foreach_get(pixels)
    bpy.data.images.remove(result)
    bpy.data.images.remove(source)
    bpy.data.scenes.remove(scene)
    os.remove(os.path.join(folder, "clean.exr"))
    os.rmdir(folder)
    clean = np.maximum(pixels.reshape(h, w, 4)[::-1, :, :3], 0.0)
    assert abs(clean.mean() / image.mean() - 1) < 0.02, "the denoiser changed the brightness"
    return clean


def write_hdr(path, image):
    """LIGHTMAPS.md: save_render writes plain linear numbers. Checked here."""
    h, w = image.shape[:2]
    scene = bpy.context.scene
    out = bpy.data.images.new("lightmap", w, h, alpha=False, float_buffer=True)
    out.pixels.foreach_set(np.dstack([image, np.ones((h, w))])[::-1].astype(np.float32).ravel())
    scene.render.image_settings.file_format = "HDR"
    out.save_render(path, scene=scene)
    bpy.data.images.remove(out)
    back = atlas.read_hdr(path)
    error = np.abs(back - image).max(2) / np.maximum(image.max(2), 1e-3)
    assert back.shape == image.shape and error.max() < 0.02, f"{path}: read back {error.max():.3f} off"


def write_png(path, image):
    sys.path.insert(0, os.path.dirname(HERE))
    from paint import save_png, to_srgb
    save_png(path, to_srgb(np.clip(image, 0, 1)))


def fill_probes(colors, good, shape):
    """Probes inside of things get the light of the nearest good ones."""
    nx, ny, nz = shape
    where = np.argwhere(np.ones((nz, ny, nx)))  # (z, y, x) in file order
    fine = np.flatnonzero(good)
    for i in np.flatnonzero(~good):
        d = ((where[fine] - where[i]) * np.array([1.0, 0.75, 1.0])) ** 2
        d = d.sum(1)
        near = fine[d <= d.min() + 1e-6]
        colors[i] = colors[near].mean(0)


def bake_map(layouts, name, output, models, samples=512, pictures=None, adaptive=0.0, scale=1.0, only=None, parts=None,
             probe_samples=None):
    assert only in (None, "lightmap", "probes"), only
    started = time.time()
    os.makedirs(output, exist_ok=True)
    layout = world.Layout(layouts, name, models)
    sizes, metres = {}, {}
    for placed in layout.receivers():
        per_metre, low, high = density(placed.name, placed.model, scale)
        metres[placed.name] = layout.metres(placed)
        sizes[placed.name] = int(np.clip(round(metres[placed.name] * per_metre / 4) * 4, low, high))
    width, height, places = atlas.fit(sizes)
    scene = world.reset(samples, adaptive)
    receiver, materials = world.build(scene, layout, places, sizes, width, height)
    volume = layout.data["probes"]["volume"]
    counts = [int(round((volume["max"][a] - volume["min"][a]) / SPACING)) + 1 for a in (0, 2)]
    nx, ny, nz = counts[0], len(LAYERS), counts[1]
    zs, ys, xs = np.meshgrid(np.arange(nz), np.arange(ny), np.arange(nx), indexing="ij")
    points = np.stack([volume["min"][0] + xs.ravel() * SPACING, np.array(LAYERS)[ys.ravel()],
                       volume["min"][2] + zs.ravel() * SPACING], 1)
    probe_width = 512
    probe_height = -(-len(points) * 6 // probe_width)
    probes = world.build_probes(scene, points, materials, probe_width, probe_height)
    built = time.time()

    apart = {} if parts else None
    if only != "probes":
        image, covered, inside = world.bake_light(scene, receiver, materials, layout.light, width, height, apart)
        good = covered & (inside < HIDDEN)
        # An object that is mostly inside others keeps what it has.
        for key, (x, y) in places.items():
            area = (slice(y, y + sizes[key]), slice(x, x + sizes[key]))
            if not good[area].any():
                good[area] = covered[area]
        atlas.fill(image, good, places, sizes)
        noisy = image
        traced = time.time()
        image = denoise(noisy)
        print(f"BAKE {name}: denoiser {time.time() - traced:.1f} s")
        # What the denoiser took from the neighbouring object goes again.
        atlas.fill(image, good, places, sizes)
        print(f"BAKE {name}: noise removed {np.abs(image - noisy)[good].mean() / noisy[good].mean():.1%}")
    baked = time.time()

    if only != "lightmap":
        scene.cycles.samples, scene.cycles.use_adaptive_sampling = probe_samples or samples, False
        colors, _, hidden = world.bake_light(scene, probes, materials, layout.light, probe_width, probe_height)
        colors = colors.reshape(-1, 3)[: len(points) * 6].reshape(-1, 6, 3)
        valid = hidden.ravel()[: len(points) * 6].reshape(-1, 6).mean(1) < 0.10
        fill_probes(colors, valid, (nx, ny, nz))

    if apart:
        os.makedirs(parts, exist_ok=True)
        np.savez(os.path.join(parts, name + ".parts.npz"), good=good, **{k: v.astype(np.float16) for k, v in apart.items()})
    source = {"layout": os.path.basename(layout.path), "layout_version": layout.data["version"],
              "layout_fnv1a64": fnv1a(layout.path), "layout_sha256": sha256([layout.path]),
              "meshes_sha256": {os.path.basename(p): sha256(f) for p, f in sorted(layout.files.items())}}
    where = {p.name: p for p in layout.receivers()}
    rectangles = {key: {"model": os.path.basename(where[key].model),
                        "at": [round(float(v), 3) for v in where[key].matrix[:3, 3]], "offset": [places[key][0] / width, places[key][1] / height],
                        "scale": [sizes[key] / width, sizes[key] / height]} for key in sorted(places)}
    if only != "probes":
        write_hdr(os.path.join(output, name + ".hdr"), image)
        with open(os.path.join(output, name + ".lightmap.json"), "w", encoding="utf-8", newline="\n") as f:
            f.write("{\n" + ",\n".join(
                [f'"version": {VERSION}', f'"map": {json.dumps(name)}', f'"image": {json.dumps(name + ".hdr")}',
                 f'"size": [{width}, {height}]', f'"source": {json.dumps(source, indent=1)}',
                 '"rectangles": {\n' + ",\n".join(f"{json.dumps(k)}: {json.dumps(v)}" for k, v in rectangles.items()) + "\n}"])
                + "\n}\n")
    if only != "lightmap":
        rounded = np.round(colors, 4).reshape(len(points), 18)
        with open(os.path.join(output, name + ".probes.json"), "w", encoding="utf-8", newline="\n") as f:
            f.write("{\n" + ",\n".join(
                [f'"version": {VERSION}', f'"map": {json.dumps(name)}',
                 f'"layout_fnv1a64": {json.dumps(source["layout_fnv1a64"])}',
                 f'"origin": {json.dumps([volume["min"][0], LAYERS[0], volume["min"][2]])}',
                 f'"spacing": {json.dumps([SPACING, LAYERS[1] - LAYERS[0], SPACING])}', f'"counts": {json.dumps([nx, ny, nz])}',
                 '"order": "index = x + counts[0] * (y + counts[1] * z)"', '"directions": ["+X", "-X", "+Y", "-Y", "+Z", "-Z"]',
                 f'"valid": "{"".join("1" if v else "0" for v in valid)}"',
                 '"colors": [\n' + ",\n".join(json.dumps([float(c) for c in row], separators=(",", ":")) for row in rounded) + "\n]"])
                + "\n}\n")
    if pictures and only != "probes":
        os.makedirs(pictures, exist_ok=True)
        write_png(os.path.join(pictures, name + "-atlas.png"), image)
    done = time.time()
    shown = {}
    for key in sizes:
        shown.setdefault(key.rstrip("0123456789").rstrip("_"), []).append((sizes[key], sizes[key] / metres[key]))
    for key, values in sorted(shown.items()):
        s, d = zip(*values)
        print(f"BAKE {name} {key}: {len(values)} x, {min(s)}-{max(s)} texels, {min(d):.1f}-{max(d):.1f} per metre")
    if only != "probes":
        print(f"BAKE {name}: atlas {width} x {height}, {covered.mean():.0%} covered, {(covered & ~good).sum() / covered.sum():.1%} "
              f"hidden; light {image[good].mean(0).round(3)}, largest {image.max():.2f}")
    if only != "lightmap":
        print(f"BAKE {name}: probes {nx} x {ny} x {nz}, {(~valid).sum()} inside")
    print(f"BAKE {name}: build {built - started:.0f} s, light map {baked - built:.0f} s, probes and files {done - baked:.0f} s",
          flush=True)
    return layout


def main(arguments):
    options = {"--samples": "512", "--models": os.path.join(ROOT, "assets", "models"), "--pictures": None,
               "--adaptive": "0", "--density": "1", "--only": None, "--parts": None, "--probe-samples": "0"}
    plain = []
    rest = iter(arguments)
    for a in rest:
        if a in options:
            options[a] = next(rest)
        else:
            plain.append(a)
    layouts, output = (os.path.abspath(p) for p in plain[:2])
    maps = plain[2:] or sorted(f[: -len(".layout.json")] for f in os.listdir(layouts) if f.endswith(".layout.json"))
    for name in maps:
        bake_map(layouts, name, output, os.path.abspath(options["--models"]), int(options["--samples"]),
                 options["--pictures"] and os.path.abspath(options["--pictures"]), float(options["--adaptive"]),
                 float(options["--density"]), options["--only"], options["--parts"] and os.path.abspath(options["--parts"]),
                 int(options["--probe-samples"]))


if __name__ == "__main__":
    main(sys.argv[sys.argv.index("--") + 1 :])
