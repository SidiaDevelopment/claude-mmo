# The layout dump: what stands on each map

For the light computation in Blender. The client places most of the world with
code, so it writes down what it draws:

```
mmo-client --dump-layout FOLDER
```

No window, no graphics card, no sound, no server. Code: `src/view/dump.rs`.
The same program writes the same bytes every time. Dump again after any change
to `data/maps`, `src/view` or a model, and bake again (`tools/blender/bake`,
README there): ids and positions may have changed.

The game reads the result from `assets/lightmaps` (`src/view/baked.rs`). It
compares ids, models and positions of everything `lightmapped` with the map it
builds. If they differ, it logs a warning, draws that map without baked light,
and the performance window (F3) says `baked light stale`. It cannot notice
a thing that only has another size, direction or shape, or a caster that has
moved: then old shadows stay until somebody bakes again.

## Files

| File | Contents |
|---|---|
| `<map>.layout.json` | everything below |
| `<map>.<id>.gltf`, `.bin` | a mesh the client builds itself |
| `textures/*.png` | the pictures of those meshes: copies from `assets/models/textures`, and one painted picture for each part of the ground (`<map>.ground.png`, `<map>.ground_outer.png`). The copies `ground_*.png` are not used by any mesh |

## Conventions

- Metres, right-handed, **Y up**, models face +Z, as in glTF.
- `transform`: 16 numbers, column after column, `world = matrix x local`. The
  same order as a glTF node's `matrix`. The last column (12-14) is the position.
- To Blender: `(x, y, z) -> (x, -z, y)`. With `C` as that change of axes and `M`
  as the matrix from the file, an object imported by Blender's glTF importer
  gets `matrix_world = C @ M @ C.inverted() @ (its matrix_world after import)`.
- Texture coordinates as in glTF: (0, 0) is the picture's **top left**.
  Blender's importer turns them round.
- Colours are linear Rec. 709 values.

## `<map>.layout.json`

| Field | Meaning |
|---|---|
| `version` | 1. Increased when a reader has to change |
| `map` | key of the map |
| `conventions` | the above in short |
| `bounds` | `playable`: where players walk, 0 to 3 m high. `everything`: all that is drawn (instances with the boxes around their boxes, so slightly generous) |
| `light` | see below |
| `probes` | `volume`: where moving things (characters, monsters, loot) can be |
| `counts` | instances of each class (without `generated`) |
| `models` | for each model used: file in `assets/models`, `bounds`, `triangles`, `has_lightmap_uv` (it has `TEXCOORD_1`) |
| `generated` | meshes the client builds |
| `instances` | placed models |

### Instances

`id` (unique in the file, also among `generated`), `model` (file in
`assets/models`), `class`, `transform`, `tint` (factor on the surface colour,
linear, may be above 1).

`class`:

- `lightmapped`: gets a place in the light map; blocks and reflects light.
  Houses, wells, stall, barrels, crates, hay, lamp posts, signposts, fences,
  rocks inside the map.
- `caster`: only blocks and reflects light; the game lights it with probes.
  All trees (obstacle trees as trunk + crown), bushes, portals, and the rocks
  outside the playable area.
- `ignore`: flowers. The grass (blades, and the tufts that replace them when the
  player switches it off) is not in the file.

### Generated

`id`, `file`, `class` (all are `lightmapped`), `transform`, `triangles`, and:

- `needs_unwrap`: always false, `TEXCOORD_1` is in the file. **Do not unwrap
  again**: the game has these coordinates in its own mesh.
- `lightmap_metres`: how many metres of surface 0..1 of `TEXCOORD_1` covers in
  U and V. Texels wanted per metre x this = size of the rectangle in texels.
- `lightmap_padding_metres`: free space on every side of an island. At N texels
  per metre two islands are `2 x this x N` texels apart: at 20, four texels.
  0 for the ground, whose one island fills 0..1 completely: leave free space
  around its rectangle.

| id | What |
|---|---|
| `ground` | the ground up to about 8 m outside the playable area |
| `ground_outer` | the rest up to about 70 m outside, with a hole for `ground`; a coarse light map is enough. The two meet at an edge |
| `town_wall` | the wall around a town |
| `ruin_0` ... | ruins in the wild |

All of them have one material with a texture (`TEXCOORD_0`; repeating on the
masonry) and `COLOR_0`, which multiplies it (linear, up to about 1.2).

The game mixes the ground from three textures with `Vertex::layers`, which glTF
cannot say. The dump therefore has a picture of the result from above, 1024 x
1024 pixels for the whole mesh, and `TEXCOORD_0` equals `TEXCOORD_1`. It is
coarse (9 to 27 cm for each pixel), meant for the colour of reflected light and
not for looking at.

`TEXCOORD_1` of the ground depends only on the position, so a light map stays
valid when the ground gets other triangles: `(x, z)` minus the smallest corner
of the mesh, divided by `lightmap_metres`.

### Light

`direction_to_sun` (length 1), `sun_color`, `sky_light`, `ground_light`: exactly
the numbers of the renderer, which computes

```
colour = texture x COLOR_0 x tint x (sun_color x shadow x max(0, n . direction_to_sun) + ambient)
ambient = mix(ground_light, sky_light, 0.5 + 0.5 x n.y)      (without baked light)
```

There is no 1/pi in it: a white surface that receives 1 has the colour 1. For
Blender: sun strength = pi x `sun_color`, world radiance = `sky_light` (see
`crates/engine/LIGHTMAPS.md`). The `ambient` formula is what a dome of
`sky_light` above and `ground_light` below the horizon gives. In the bake the
real ground reflects light itself, so **do not** also use `ground_light` as
light from below; it is here for comparison.

`exposure`, `sky_color`, `fog_*` only matter for the finished picture, not for
the bake.

## What the file cannot say

- The light of lamp posts and house lanterns: these surfaces glow (emissive in
  the models), but in the game they light nothing.
- Oak crowns and forest trees disappear while they hide the player from the
  camera, and distant grass shrinks. The dump has everything at full size.
- Characters, monsters, loot, the moving rings and sparks of portals.
