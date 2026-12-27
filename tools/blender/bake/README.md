# Baked ambient light

Computes the light of the sky and all reflected light of a map with Cycles.
The sun itself and its shadow stay in the game. What the numbers mean is in
[LIGHTMAPS.md](../../../crates/engine/LIGHTMAPS.md).

**Not in use.** The game lights its maps without baked light, and the client no
longer writes the layout that this reads (`--dump-layout` went when maps became
`.map` files). To bake again, something has to write it from the map first.

```
blender -b --factory-startup --python-exit-code 1 --python tools/blender/bake/bake.py -- bake/layout assets/lightmaps [MAP...]
```

Bake again whenever maps, placement or models change: ids in the layout are
running numbers. `--samples N` (default 512) trades time for noise,
`--pictures FOLDER` also saves the light map as a PNG to look at.

For quicker or partial bakes: `--adaptive 0.01` stops early at texels with little
noise, `--probe-samples N` sets the probes apart (they are few and are not
denoised), `--density F` scales the texels per metre, `--only lightmap` or
`--only probes` bakes one of the two, `--parts FOLDER` also saves sky light and
bounced sun apart for a look. Without them nothing changes.

| File | Purpose |
|---|---|
| `bake.py` | entry: densities, atlas, probes, output files |
| `world.py` | builds the map in Blender, lights it, bakes |
| `atlas.py` | places rectangles, fills gaps, reads `.hdr` back |
| `gltf.py` | reads the models as the engine sees them |
| `test_scene.py` | a scene with known light; run it after changes: `... test_scene.py -- FOLDER` |
| `preview.py`, `views.json` | pictures of the result as the game composes it: `... preview.py -- bake/layout assets/lightmaps PICTURES MAP [VIEW...]` |
| `verify.py` | without baking: are the files complete, do they still fit the layout: `... verify.py -- bake/layout assets/lightmaps` |
| `probe_places.py` | the baked light where given rays hit the map, compared with open ground |

## Method

Two bakes are added, both without the colour of the receiving surface:

1. only the sky (upper half; nothing comes from below the horizon, the ground
   mesh reflects instead): direct and indirect;
2. only the sun, sky black: indirect alone, so its direct light is left out.

Up to 4 bounces. Models reflect with texture x `COLOR_0` x `tint`, at most
0.95. Texels that lie inside other things (they see back faces) get the light
of visible ones beside them, as does the padding of 3 texels round every
rectangle. Glowing materials give no light, as in the game.

## `<map>.hdr`

The light map, as LIGHTMAPS.md describes it.

## `<map>.lightmap.json`

```
"version": 1, "map": "town", "image": "town.hdr", "size": [width, height],
"source": { ... },
"rectangles": { ID: {"model": FILE, "at": [x, y, z], "offset": [u, v], "scale": [u, v]}, ... }
```

- ID is that of an instance or generated mesh with class `lightmapped`.
- `position in the light map = offset + TEXCOORD_1 x scale`, (0, 0) is the top
  left corner.
- `model` and `at` (translation, rounded to millimetres) are what was there at
  the bake. **Stale check in the client:** compare both, and the set of ids,
  with the map it has just built. This needs no dump and still accepts a ground
  with other triangles.
- `source` identifies the input: `layout_fnv1a64` (64 bit FNV-1a of all bytes of
  the layout file, 16 hex digits), `layout_sha256`, and `meshes_sha256` of each
  model file followed by its separate buffers. It also changes when only a tree
  has moved or the ground has other triangles, so a difference alone does not
  make a bake useless; `verify.py` shows which meshes differ. Textures are not
  included.

## `<map>.probes.json`

```
"version": 1, "map": "town", "layout_fnv1a64": "...",
"origin": [x, y, z], "spacing": [x, y, z], "counts": [nx, ny, nz],
"order": "index = x + counts[0] * (y + counts[1] * z)",
"directions": ["+X", "-X", "+Y", "-Y", "+Z", "-Z"],
"valid": "1101...", "colors": [[18 numbers], ...]
```

Everything is in the axes of the game (Y up). The point of a probe is
`origin + index x spacing`. Its 18 numbers are red, green, blue of the six
directions in that order: what a white surface *facing* that way receives, in
the units of the light map. `valid` has one character for each probe; `0` means
it lies inside something. Those hold the colours of the nearest valid probes,
so a reader may ignore `valid`. Outside the grid, use its edge.

The grid has a point every 2 m, at heights of 0.5 and 2 m: legs and head of a
character. Above eaves light hardly changes, a third layer would add little.
