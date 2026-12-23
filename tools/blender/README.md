# Models of the static world

Python scripts for Blender that build every world prop and its textures from
nothing. No `.blend` files, no downloads. Made with Blender 5.2; it runs in the
background, no window opens.

```powershell
$blender = "C:\Program Files\Blender Foundation\Blender 5.2\blender.exe"
& $blender -b --factory-startup --python tools\blender\build.py
```

rebuilds everything in `assets\models` (a few minutes): the textures, the world
models, then `humanoids\build.py` and `animals\build.py` if they exist.

| After `--` | |
|---|---|
| `--only house,rock` | only these models, with the textures as they are |
| `--shore` | only the shore: its textures, models, height map and layout |
| `--textures` | only the textures |
| `--world` | textures and world models, without humanoids and animals |

```powershell
& $blender -b --factory-startup --python tools\blender\check.py
& $blender -b --factory-startup --python tools\blender\preview.py -- screenshots\blender house back:house village
```

`check.py` loads every exported file again and checks sizes, triangles, UV sets,
tangents, textures and their maps, and prints a table. With a folder of older
models after `--` it also makes sure that positions, normals and `TEXCOORD_1` are the
same, which baked light maps rely on. `preview.py` renders pictures in light like
the game's.

| File | Contents |
|---|---|
| `paint.py` | image tools: periodic noise, cells, strokes, painterly filter, PNG |
| `textures.py` | every texture |
| `kit.py` | building pieces, shading, light map UVs, glTF export |
| `nature.py`, `buildings.py`, `town.py` | the models |
| `beach.py` | sand and sea floor, their height map, `shore_layout.json` |
| `shore.py` | pier, boats, rocks and dressing of the shore |
| `props.py` | 281 props and plants for the town; `props.json` lists them |
| `props_preview.py` | labelled pictures of them, and a dressed street corner |
| `surface.py` | tangents, normal maps and roughness in the exported files; run by itself with a folder of older models it changes only colours, materials and texture coordinates |
| `surface_preview.py` | old and new surfaces side by side |
| `STYLE.md` | colours and rules shared with the characters and animals |

## Conventions

- Built with Z up and the front to -Y; exported as Y up, front +Z, metres,
  origin on the ground in the middle.
- `TEXCOORD_0` is for the texture (tiles, or an atlas for plants),
  `TEXCOORD_1` is a separate place for every face, for light maps.
- `COLOR_0` holds the tint of neutral textures and slightly darkened corners.
  `CORNER_SHADE` in `kit.py` says how much (0.12; it was 0.55 before there
  were light maps).
- `house*` stand on exactly 10 x 8 m and are 6.32 m high, because the client
  scales them by these numbers. The largest x of `well` must stay 1.53 m for
  the same reason.

## Props and plants

`props.py` holds everything that dresses the town: fences, carts, vessels,
plants, market and street things, harbour gear, paving. Each is one `add(...)`
line, so a variant is usually one line more.

```powershell
& $blender -b --factory-startup --python tools\blender\build.py -- --props            # all, about 80 s
& $blender -b --factory-startup --python tools\blender\build.py -- --props cat,anvil  # only these
& $blender -b --factory-startup --python tools\blender\check.py -- --props
& $blender -b --factory-startup --python tools\blender\props_preview.py -- screenshots\blender\props street carts
```

`build.py -- --props` never touches the older models. It also writes
`props.json`: for each model name, category, size, `min`/`max`, triangles, what
blocks a walker (`blocks`: rectangles or circles, empty for none), its empties
and, for plants, a suggested `sway`. All in the game's axes (Y up, front +Z).

- `mount` says where the origin is: `ground`; `wall` (the wall is the plane
  z = 0, the prop in front of it); `sill` (the same, standing on a sill);
  `hung` (the point it hangs from).
- Fences (`fence_picket`, `fence_rail`, `fence_wattle`, `wall_dry`, `hedge`,
  `railing_iron`): `NAME` and `NAME_b` run from x = 0 to 2 m with a post at 0
  only, so they chain; close a row with `NAME_post`. `_end` is 1 m with both
  posts, `_corner` a stronger post, `_gate` an open gate. Everything reaches
  0.5 m into the ground. On a slope shear a section (y += x * slope);
  `_up` and `_down` are ready for 1 in 5 (0.4 m a section).
- `kerb`, `kerb_short` and `bollard_chain` chain in the same way.
- Empties: `lantern`, `lantern_1`... for lights, `hang` on `sign_bracket` for a
  `sign_*` (turned by 90 degrees), `boat` on `boat_trailer` for the shore's
  `boat`, `water` on `pump`, `hook` on `harbour_crane`, `top` on `steps_*`.
- Plants use one new picture, `prop_garden`, on the cutout material `garden`,
  which the engine moves in the wind like leaves. The list of its fields is
  `GARDEN` in `textures.py`. Coloured cloth is `plaster` with a tint.
- Cloth and other thin sheets with two sides must split both sides along the
  same diagonal; else the far side shows through as dark spots.

## The shore

`beach_west`, `beach_middle`, `beach_east`: 120 x 76 m of sand and sea floor.
All three share one origin, the middle of the town's southern edge, on the
ground of the town: placed at (0, 0, southern edge) they fit. Sea is towards +Z.

- The cross-section is the same everywhere: a low dune, then 1 in 12 through the
  water line, steeper from 10 m outside it, about -6.2 m at z = 76. Still water
  is at -0.6 m.
- The plan is not: `_LINE` in `beach.py` lists where the water line runs. From
  west to east: a rocky head (x = -47, z = 23) with the mole, a wide bay
  (x = -25, z = 10), a broad point (x = -8, z = 18), the bay of the pier
  (z = 13), a sandy spit leaning east (x = 34, z = 27), a narrow bay (x = 48,
  z = 11). Change the list and rebuild; smaller swings are added to it.
  `from_line` keeps the slope across the line the same however it runs, and
  lets the lines of equal depth get smoother farther out.
- Under water: a sand bar 13 m outside the water line, cut by channels in the
  two bays and at the pier, and uneven ground farther out.
- The grass over the sand (material `turf`, a cutout with the picture of
  `ground_grass`: it continues a ground whose texture repeats every 5 m from
  z = edge) reaches 2 to 9 m (`turf_depth`).
- The picture of the sand covers 5 m. `sand_place` bends it along the water line
  and `sand_light` adds larger patches, so that its repetition is not seen.
- At x = -60 and 60 the profile is plain. `beach_outer` (60 m wide, straight,
  origin in its middle) continues it at x = -90, 90, 150 ...
- `sand` is dry sand. For wet sand use about 0.55 x colour and roughness 0.35.
- After a change of the ground rebuild `pier` too: its posts are cut to it.
  `build.py -- --shore` does all. The height range -6.5..0.5 m and the
  rectangle are also written in the engine's demo.

`beach.height.png` is the same shape without grass: 16 bit grey PNG, linear,
481 x 305 samples 0.25 m apart, row 0 at the land, column 0 at x = -60.
`beach.height.json` has rectangle, range and formula (`height_min + value /
65535 * (height_max - height_min)`). Samples lie on the corners of the
rectangle. Clamping x continues the shore as `beach_outer` does. Rocks,
breakwater and pier are not in it. `beach.save_height_map` writes both files.

`shore_layout.json` says where everything stands: model, x, y, z, degrees about
+Y, scale, in the coordinates above. `preview.py -- FOLDER shore` draws it.

| Model | Origin | Size and nodes |
|---|---|---|
| `pier` | middle of the land end, top of the deck (= town ground); belongs at x = 8, z = 8, as its posts are cut to the sea floor there | deck x -1.5..1.5, z 0..22, flat; posts beside it to x = +-1.86. `lantern_1`, `lantern_2`: middle of the glass; `moor_1`..`moor_4`: rope on the mooring posts |
| `boat`, `boat_sail` | centre of buoyancy at the water line, bow +Z | 4.7 x 1.66 m, 0.2 m draught, displaces 0.47 m3. `float_fl`, `float_fr`, `float_bl`, `float_br` on the water line (left is +X), `moor`: ring at the bow |
| `sea_rock`, `sea_rock_flat`, `shore_posts` | on the water line | 1.2, 0.8, 1.6 m deep |
| `rock_ledge` | on the water line | outcrop 7 x 5 m, 1.4 m above the water, 1.6 m deep |
| `beach_stones` | on the ground | patch of 26 stones, 2.4 m wide, the outer ones up to 0.12 m in the ground |
| `breakwater` | on the water line | 6 m long along Z; one every 5.6 m, every second turned by 180 degrees; may follow a curve |
| all others | on the ground | |

- The floor inside the boats is closed, 7.5 cm above the water line. Waves
  higher than that relative to the boat would show inside it.
- Both lanterns are in one mesh with one glowing material.
- Things in water are cut at the tide line; below it they have the materials
  `wet_wood` and `wet_rock` (`shore.tide`).
- `Model.sinks` allows heights below 0, `Model.marks` adds empty nodes.
- Do not rebuild the town's models with `build.py` while a baked light map is
  in use: their light map UVs are older than the scripts' layout.
