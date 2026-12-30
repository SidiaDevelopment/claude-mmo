# Baked light: how it was done

**Nothing reads baked light any more.** Outdoors it was replaced by live light
that follows the time of day, the clouds and the weather: see "Light from the sky
and from what is around" in [LIGHTS.md](LIGHTS.md). `load_lightmap`,
`create_lightmap`, `lit_by` and everything else described here have been removed
from the engine; the last commit that had them is `42c6faf`. The tools in
`tools/blender/bake` and the files in `assets/lightmaps` are untouched, and this
page stays because it describes them.

The level "Baked" of today has nothing to do with these files:
[baked-light.md](../../docs/plans/baked-light.md).

What became free:

- Bind group 2, bindings 3 and 4: used again, by the live light (a 3D texture and
  its sampler). So **no texture slot was won**: displaced ground still uses 15 of
  16.
- Vertex attributes 13 (`Vertex::lightmap_uv`, which now only tools read) and 14
  (instance data): free.

What follows is as it was.

For whoever bakes, and for the game that places the result. Code:
`src/baked.rs`, `src/render/lightmap.rs`, `src/render/mesh.wgsl`.

The sun and its shadows stay calculated in real time, for everything. Baked
light replaces only the **ambient** light (otherwise the sky and ground colours
of `Atmosphere`):

```
colour = surface colour x (sun x shadow + baked)
```

So the baker must leave out the sun's **direct** light, and keep: the sky (with
what hides it) and everything that bounces, from the sun and the sky.

## Unit

The baked value is the light on a white surface, in the unit of
`Light::color` and `Atmosphere::sky_light`: a surface that receives the value 1
shows its own colour. Linear Rec. 709 RGB, not sRGB, not negative. More than 1
is allowed.

In physical terms it is irradiance / pi. That is what Cycles gives for a
`DIFFUSE` bake **without** the `COLOR` pass. To match the engine's lights:

| Engine | Blender |
|---|---|
| `Light::color` c | sun with strength pi x c |
| `Atmosphere::sky_light` c | world background with radiance c |

Cycles counts sky light that arrives without a bounce as "direct". So bake
twice and add: the world alone with `DIRECT` + `INDIRECT`, and the sun alone
(world black) with `INDIRECT` only. (This table and this recipe follow from the
definitions; the engine side did not try them in Blender.)

## Light map file

One picture per map for all objects that do not move.

- **Radiance HDR (`.hdr`)**, RGB, rows from the top. In Blender, from an image
  with `float_buffer=True`:

  ```python
  scene.render.image_settings.file_format = 'HDR'
  image.save_render(path, scene=scene)
  ```

  Checked with Blender 5.2: this writes the plain linear numbers, whatever the
  view transform. **Not `image.save()`**: for an image in `Linear Rec.709` it
  writes sRGB encoded numbers into the file (0.25 becomes 0.53, 5 becomes 2).
  It is only right if the image's colour space is `Non-Color`.
- No range, exposure or gamma of any kind: the numbers in the file are the
  values above. 1 % precision, up to 65408.
- Any size up to 8192 x 8192. Memory: 4 bytes per pixel (2048 x 2048 = 17 MB).
- Read with bilinear filtering and **no mipmaps**. Leave 2 pixels or more of
  padding around every island, filled with the island's edge colour (Cycles'
  bake margin does that).

## Texture coordinates and rectangles

`TEXCOORD_1` of the model: inside 0..1, no overlaps. In the glTF file and in the
engine, **(0, 0) is the top left corner and V runs down**. Blender's V runs up;
its glTF exporter converts it.

Each placed object has a rectangle in the light map:

```
position in light map = offset + TEXCOORD_1 x scale
```

also from the **top left**, as parts of the picture's width and height. For a
rectangle whose lower left corner is (x, y) in Blender's UV space and whose
size is (w, h):

```
offset = (x, 1 - y - h)      scale = (w, h)
```

Rectangles of different objects must not overlap. Objects that share a mesh
have a rectangle each. A mesh that exists once can also have its final
positions in `TEXCOORD_1` directly, with `LightmapRect::FULL`.

## Ambient cube

For everything without a place in the light map (characters, plants, loot): six
colours in the unit above. Each is what a white surface **facing that way**
receives, in **world space**, Y up, in this order:

```
+X  -X  +Y  -Y  +Z  -Z        +Y: facing the sky, -Y: facing the ground
```

A surface at an angle gets the mix weighted with the squares of its normal's
components. The colours do not turn with the object.

glTF and engine axes from Blender's: X = x, Y = z, Z = -y. So the engine's +Y is
Blender's +z, +Z is Blender's -y and -Z is Blender's +y.

To bake a probe: six small white surfaces, or one white cube, at the probe's
position, not visible to other objects. In a grid, mix the eight nearest
probes linearly, each of the six colours for itself.

## In the game

```rust
// Once per map. `load_lightmap` (without a Context) can run on another thread.
let lightmap = ctx.create_lightmap(&engine::load_lightmap("town.hdr")?)?;

// On entering a map; `None` for one without.
ctx.set_lightmap(Some(&lightmap));

// `lit_by` goes wherever a tint goes, for every kind of draw.
let place = LightmapRect { offset: Vec2::new(0.5, 0.0), scale: Vec2::splat(0.25) };
ctx.draw(&house, at, Color::WHITE.lit_by(place));
ctx.draw_instanced(&tree, trees.iter().map(|t| (t.at, t.tint.lit_by(t.ambient))));

let ambient = AmbientCube::new([px, nx, py, ny, pz, nz]);
ctx.draw_animated(&wolf, &animator, at, Color::WHITE.lit_by(ambient));
```

- What is drawn with a plain `Color` gets the sky and ground light of the
  `Atmosphere`, as before. So does a rectangle while no light map is set.
- Nothing but the light map stays in effect between frames. On a map change
  only `set_lightmap` is needed.
- `Effects::baked_light` switches all of it; off is the picture without any
  baked light. With it on, baked light also replaces the ambient light when
  `Effects::sky_light` is off.
- Screen-space ambient occlusion darkens baked ambient light too. On surfaces
  with a light map its strength is `Atmosphere::lightmap_occlusion` (0.5 by
  default), because the light map already knows the large corners.
- An `AmbientCube` takes 24 bytes and is made once per place, or once per frame
  for what moves. Do not make thousands of new ones every frame.
