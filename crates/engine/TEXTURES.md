# Textured models: what the engine reads

For whoever exports glTF for `Context::load_model` / `load_animated_model`.
Code: `src/gltf_load.rs`, `src/render/texture.rs`. Works now.

## Files

- `.gltf` with external `.bin` and pictures (relative URIs, subfolders such as
  `textures/oak.png` included), `.gltf` with embedded data, or `.glb`.
- The models of the game are `.glb` with their pictures as files in
  `textures/`, which several models share. One that arrives as `.gltf`:
  `cargo run -p assetgen -- --to-glb <file>`.
- Spaces in file names must be written `%20` in URIs (Blender does that).
- Pictures: **PNG** (8 or 16 bit, RGB/RGBA/grey) or JPEG. The file extension
  must be right.
- Several models may use the same picture; it is stored once on the graphics
  card (recognised by its contents, together with the alpha cutoff).

## Material

| glTF | Use |
|---|---|
| `baseColorTexture` | yes, as sRGB |
| `baseColorFactor` | multiplied in (RGB) |
| `COLOR_0` | multiplied in (RGB, linear) |
| `alphaMode: MASK`, `alphaCutoff` | yes, for foliage; needs a texture with alpha |
| `alphaMode: BLEND` | **not supported**, drawn opaque |
| `doubleSided` | yes; doubles the triangles, so only where the back is seen |
| `emissiveFactor` > 0 | the surface **glows**: shows `emissiveFactor` x `emissiveTexture` and ignores the base colour and all light. Leave it at 0 for normal materials |
| `normalTexture`, `scale` | yes, see "Surface maps" |
| `metallicRoughnessTexture`, `metallicFactor`, `roughnessFactor` | yes, see "Surface maps" |
| `occlusionTexture` | ignored (the engine calculates its own occlusion) |
| `KHR_texture_transform` | ignored: no Mapping node, put scale and offset into the UVs |

Final colour = texture x factor x vertex colour x the tint given when drawing.

## Texture coordinates

- `TEXCOORD_0`: the material's texture (the set named by the texture's
  `texCoord` is used, so 1 works as well, but keep to 0).
  Values outside 0..1 **repeat** in both directions.
- `TEXCOORD_1`: position in the light map; see `LIGHTMAPS.md`. Unique,
  non-overlapping, inside 0..1. In Blender: the second UV map.

## Surface maps

Plain glTF 2.0, as Blender's exporter writes it. All of these pictures hold
**numbers, not colours**: "Non-Color" in Blender.

| Picture | Contents |
|---|---|
| `normalTexture` | tangent space, **OpenGL** convention: red to the right, **green up** in the picture, blue out of the surface. Flat is (128, 128, 255) |
| `metallicRoughnessTexture` | **green = roughness**, **blue = metallic**, red unused. Multiplied by the factors |

- `TANGENT`: export it for models with a normal map (Blender: Data > Mesh >
  Tangents). Without it the engine works tangents out from the normals and
  texture coordinates and logs that once. The result is close, but mirrored
  texture coordinates that share vertices show a seam.
- The maps must use the **same UV set** as the base colour. With another set, a
  map is left out with a warning.
- Each map may have its own size. Inside the engine the normal and
  metallic/roughness maps of a material become two pictures of the larger
  size (direction; roughness and metallic), so make them equally large, or one
  of them 1/2 or 1/4. Both are kept compressed (`IMPORT.md`) if their sides
  are multiples of four.
- Do not write a height map into a glTF; it has no place for one. Do not paint
  light, shade or highlights into the base colour where a map has them.
- Metal: metallic is 0 or 1, not in between, except at edges of rust or dirt.
  The base colour of metal is the colour of its reflection: light (0.5 to 0.95).
- Roughness: 1 is matte, without any highlight (non-metals lose it gradually
  from about 0.7 on, so that grass and earth do not get pale). Stone 0.75 to 0.95, wet or worn stone 0.4 to 0.6, wood
  0.6 to 0.85, leaves 0.5 to 0.7, used steel 0.3 to 0.5.
- **Models without maps look as before.** A material only gets highlights if it
  has one of the two pictures, or factors that say so: `metallicFactor` above 0
  or `roughnessFactor` below 0.85. Both factors missing (which means 1 and 1 in
  glTF) counts as "not given".
- Blender's default roughness of 0.5 is below that limit and **does** shine: set
  1 where nothing else is meant.
- Works for models with a skeleton and with `alphaMode: MASK`. Not for glowing
  materials, which ignore all light: they stay as they are.

## Ground with layers

Made in code, not in glTF: up to two more textures over the first one of a
`Material`, blended for each vertex, so that ground needs no painted pictures.

```rust
let ground = Material {
    layers: vec![
        Layer { texture: earth, scale: 1.0, relief: 0.3 },
        Layer { texture: stones, scale: 1.25, relief: 0.8 },
    ],
    ..Material::new(grass)
};
```

- `Vertex::layers = [first, second]`: 0 shows nothing of the layer, 1 nothing
  but the layer. The second one lies on top of the first one.
- Values may go beyond 0..1. With `0.5 + distance to the edge / width`, a
  border can be narrower than a triangle and still be in the right place.
- `scale` multiplies `Vertex::uv` for that layer. All repeat.
- `relief`: from 0 (fades in evenly) to about 1 (bright parts come first, so
  stones end one by one and grass fills their joints). It also makes the border
  narrower.
- One draw call for all of it. The pictures are stored once for each different
  material: use one material for the whole ground.
- Three texture reads instead of one for each pixel, wherever the material is
  used.
- Not together with `alpha_cutoff`, and not on animated models: there only the
  first texture is used.

### Maps and height for ground

Set in code: a `Material` and each `Layer` have a `Detail`.

```rust
let stones = Layer {
    texture: cobble,
    scale: 1.25,
    relief: 0.8,
    detail: Detail {
        normal: Some(NormalMap { texture: cobble_normal, scale: 1.0 }),
        metallic_roughness: Some(cobble_roughness), // green, as in glTF
        height: Some(HeightMap { texture: cobble_height, metres: 0.03, level: 0.7 }),
        ..Detail::default()                         // roughness 1, metallic 0
    },
};
```

- **Height map**: grey (the red channel counts), linear, 8 bit, same UV as the
  layer's colour, seamless. White is the highest point. Use the full range from
  black to white; `metres` is the distance between the two. Soft slopes: a
  vertical step cannot be shown.
- `level` is the height, 0 to 1, that lies on the mesh's own surface: higher
  parts stand out, lower parts sink in.
- With a height map, `relief` uses it instead of the brightness of the colours:
  the highest parts of a layer appear first. (Not with `surface_detail` off, so
  the edges of a path move a little when that is switched.)
- Layers use normals, roughness and height; `metallic` is ignored there.

### Displaced ground

`Material::displacement` moves the vertices up and down by the height maps of
all layers. It needs a mesh with small triangles, for example only near the
camera:

```rust
displacement: Some(Displacement {
    spacing: 0.05,    // between vertices, in the unit of Vertex::uv
    fade_start: 7.0,  // metres from the camera
    fade_end: 10.0,   // from here on exactly the flat mesh
}),
```

- Use the same material with `displacement: None` for the coarse ground beyond.
  It still blends its layers by height, so that both look the same.
- **No cracks**: everything within `fade_end` of the *camera* (not of the player)
  has to be dense ground. Where dense and coarse ground meet, give both the same
  corners, `layers` and colours.
- **No swimming**: vertices have to stay at the same places in the world. Best
  are fixed dense tiles that replace the coarse ones near the camera. If one grid
  moves with the camera, move it by whole multiples of its vertex spacing.
- A stone needs about four vertices across: 5 cm for stones of 20 cm, 10 cm for
  those of 40 cm. Finer ones cost far more than they show.
- 3 to 4 cm with `level` 0.6 to 0.7 suits paving. Then stones stand out by 1 to
  2 cm; things drawn flat on the ground have to be higher than
  `(1 - level) * metres`. Shadows and ambient occlusion follow the moved ground.
- `Effects::surface_detail` switches between nothing of all this, normal maps and
  highlights only, and all of it.

## Filtering

Trilinear with 16x anisotropy. The engine makes the mipmaps itself, in linear
light; ship only the full size. Powers of two (512, 1024, 2048) are best.

For `MASK` textures: fill the RGB of the transparent area with the leaf colour
(not black or white), or its edges get a dark or bright rim. Mipmaps keep the
covered area, so foliage does not thin out with distance; edges are smoothed.

## Cost

- A model is one draw call for each different texture (+ one for its triangles
  without texture), however many instances there are. Two materials that use
  the same picture are one call: prefer few shared pictures.
- Memory, compressed (from the second run on, see `IMPORT.md`): width x height
  x 1.33 bytes for the colours, and 1.5 to 2 times that for the maps of the
  surface: 1024 x 1024 = 1.4 MB and 2.1 to 2.8 MB. Not compressed, and for
  ground: 5.6 MB each.
- Only triangles; no sparse accessors, no Draco or meshopt compression.

## If something is wrong

A missing or broken picture, or missing texture coordinates, never stops the
game: it logs a warning and draws factor x vertex colour (white for most
textured materials). Broken geometry makes loading the model fail.

## Conventions, as before

Metres, Y up, facing +Z, standing on the origin.

## Checking a model

```
MMO_SILENT=1 cargo run -p engine --example demo -- \
    --model path/to/model.glb --screenshot shot.png --frames 30 \
    --distance 12 --angle 30 --pitch 20
```

Runs hidden. Warnings about textures appear in the output.
