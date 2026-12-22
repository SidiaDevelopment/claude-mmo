# Textured models: what the engine reads

For whoever exports glTF for `Context::load_model` / `load_animated_model`.
Code: `src/gltf_load.rs`, `src/render/texture.rs`. Works now.

## Files

- `.gltf` with external `.bin` and pictures (relative URIs, subfolders such as
  `textures/oak.png` included), `.gltf` with embedded data, or `.glb`.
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
| normal map, metallic, roughness, occlusion | ignored |
| `KHR_texture_transform` | ignored: no Mapping node, put scale and offset into the UVs |

Final colour = texture x factor x vertex colour x the tint given when drawing.

## Texture coordinates

- `TEXCOORD_0`: the material's texture (the set named by the texture's
  `texCoord` is used, so 1 works as well, but keep to 0).
  Values outside 0..1 **repeat** in both directions.
- `TEXCOORD_1`: position in the light map; see `LIGHTMAPS.md`. Unique,
  non-overlapping, inside 0..1. In Blender: the second UV map.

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
- Memory: width x height x 4 bytes x 1.33. 1024 x 1024 = 5.6 MB,
  2048 x 2048 = 22 MB.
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
    --model path/to/model.gltf --screenshot shot.png --frames 30 \
    --distance 12 --angle 30 --pitch 20
```

Runs hidden. Warnings about textures appear in the output.
