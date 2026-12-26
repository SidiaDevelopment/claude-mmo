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

## From .gltf to .glb

The game's models are `.glb` files: description and numbers in one file, the
pictures still in `textures\`. The scripts here write `.gltf` + `.bin`, because
Blender's exporter and the steps after it (`surface.py`, `relief.py`,
`humanoids\stage.py`) work on those. So the last step of every build is

```powershell
cargo run -p assetgen -- --to-glb --replace --remove-sources assets\models
```

It turns every `.gltf` in the folder into a `.glb`, checks that the engine
reads the same model from both, and only then removes the `.gltf` and `.bin`
files. Without `--replace` it stops at a `.glb` that is there already. Do not
commit a `.gltf` or `.bin` in `assets\models`.

The scripts that read finished models (`check.py`, the previews,
`town_export.py`, `town_layout.py`, the bake) take either kind: `glb.py`
reads both, and a `.gltf` that was just built counts before the `.glb`.
A folder of older models (for `check.py` and `surface.py`) may hold either
too; where `surface.py` copies a model from it unchanged, it copies only
`.gltf` + `.bin`.

| After `--` | |
|---|---|
| `--only house,rock` | only these models, with the textures as they are |
| `--shore` | only the shore: its textures, models, height map and layout |
| `--town` | only the town's new buildings, with the textures as they are |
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

Two faces in one plane on each other flicker. `Model.export` keeps the pieces of a
model apart: where they share a plane in sight, the piece added later grows by 2.5 mm
(`APART` in `kit.py`). `check_overlaps.py` looks for what is left, within the models and
between the things that stand in the town:

```powershell
& $blender -b --factory-startup --python tools\blender\check_overlaps.py
& $blender -b --factory-startup --python tools\blender\check_overlaps.py -- --only town_gate
```

It takes a minute and ends with an error if it finds something. Known and too small to
be worth it: five joints of timbers in `tavern`, `town_hall`, `warehouse` and `woodcutter`
(under 400 cm2 each), and between things a tavern table on its terrace, firewood at the
warehouse, a sign at a fisher's hut and the two posts at the gate of the weaver's garden.

| File | Contents |
|---|---|
| `coplanar.py` | finds faces in one plane, for `kit.py` and `check_overlaps.py` |
| `paint.py` | image tools: periodic noise, cells, strokes, painterly filter, PNG |
| `textures.py` | every texture |
| `kit.py` | building pieces, shading, light map UVs, glTF export |
| `nature.py`, `buildings.py`, `town.py` | the models |
| `beach.py` | sand and sea floor, their height map, `shore_layout.json` |
| `shore.py` | pier, boats, rocks and dressing of the shore |
| `town_buildings.py`, `town_preview.py` | buildings of the rebuilt town, `town_buildings.json`; their pictures |
| `props.py` | 281 props and plants for the town; `props.json` lists them |
| `props_preview.py` | labelled pictures of them, and a dressed street corner |
| `surface.py` | tangents, normal maps and roughness in the exported files; run by itself with a folder of older models it changes only colours, materials and texture coordinates |
| `relief.py` | the same for people, animals, weapons, tools and loads: maps from heights, tangents, their check |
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

## The town's buildings

`town_buildings.py` makes the buildings of the rebuilt town and pieces for
sloping ground; `build.py -- --town` builds only these. The floor is at 0 and
belongs at the height of the ground in front of the door. Foundations go on to
1.6 m below the floor, so the ground may fall by up to 1.5 m under a building.
On the uphill side it may rise to the top of the visible plinth (0.4 to 1 m).

`town_buildings.json` is written with every build and is meant for whoever lays
out the town: `footprint` (the box for collisions), `outline` (with roof and
everything that juts out), `height`, `below`, `doors` with the direction they
face, and `marks`. Its axes are the game's; the front is +Z.

Marks are empty nodes in the models:

| Mark | Meaning |
|---|---|
| `door_N` | on the floor in the middle of a doorway |
| `lantern_N`, `window_N` | middle of a lantern's glass; just outside a window that may be lit |
| `fire_N`, `sparks_N`, `smoke_N` | flames or light, sparks, top of a chimney |
| `sign` | middle of the upper edge of a hanging sign, which lies across the wall |
| `pivot` | hub of the mill: `mill_sails` goes there and turns about its own Z axis |
| `bell`, `hoist`, `hook`, `anvil`, `spout_N`, `gate` | places for sounds, loads and water |

| Model | Footprint x by z, height (m) | First door x, z | Marks | Notes |
|---|---|---|---|---|
| `bakehouse` | 9.4 x 6, 6.01 | -1.2, 3 | `door_1`, `fire_1`, `lantern_1`, `sign`, `smoke_1`, `window_1..2` | the oven stands at the left end; `fire_1` is in its mouth, which faces the front |
| `barn` | 8 x 10, 7.94 | 0, 5 | `door_1..2`, `hoist`, `lantern_1` | small; the big doors face the front |
| `boathouse` | 6 x 10, 5.79 | 0, 0 | `door_1`, `lantern_1` | open to the front, which belongs at the water; the slip goes 4 m on and 1.2 m down |
| `bridge_stone` | 12 x 4, 1.56 |  |  | 12 m along x, the way on it is 3 m wide and rises 0.7 m; the arch is 6.4 m wide, its foot at -1.6; the ends are at floor height |
| `bridge_wood` | 8 x 2, 1.03 |  |  | 8 m along x, 1.6 m wide between the rails, level with the floor at both ends |
| `church` | 10 x 21.2, 22.8 | 0, 10.1 | `bell`, `door_1`, `lantern_1..2`, `window_1..12` | tallest building; the tower is at the front |
| `churchyard_gate` | 3.2 x 1.6, 3.46 | 0, 0 | `door_1` | a roofed gate in the same line as churchyard_wall; the way is 1.8 m wide |
| `churchyard_wall` | 4 x 0.44, 1.11 |  |  | 4 m along x, one every 4 m |
| `cottage` | 7.2 x 5.8, 5.9 | 0, 2.9 | `door_1`, `smoke_1`, `window_1..3` | small, thatched, blue shutters |
| `fisher_hut` | 5.5 x 4.5, 5.41 | -0.75, 2.25 | `door_1`, `lantern_1`, `smoke_1`, `window_1..2` | drying fish on the left side |
| `forge` | 11 x 7.5, 7.7 | -2.9, 3.75 | `anvil`, `door_1`, `fire_1`, `lantern_1`, `sign`, `smoke_1`, `sparks_1`, `window_1..2` | the work area (x > -1) is open to the front and the right |
| `fountain` | 4.2 x 4.2, 3.32 |  | `spout_1..4` | for a square; water falls from `spout_1..4` into the basin (surface at 0.52 m) |
| `gravestone_cross` | 0.72 x 0.6, 1.3 |  |  |  |
| `gravestone_round` | 0.72 x 0.6, 0.95 |  |  |  |
| `gravestone_slab` | 0.72 x 0.6, 0.92 |  |  |  |
| `harbour_crane` | 3 x 3, 6.23 |  | `hook` | the arm reaches 4.4 m out of the front, 5.5 m high; mark `hook` |
| `harbour_light` | 4 x 4, 9.73 | 0, 2.08 | `door_1`, `fire_1` | for the end of the mole; `fire_1` is the light |
| `house_corner` | 11 x 8.5, 7.6 | 1.1, 3 | `door_1`, `smoke_1`, `window_1..4` | an L: main part z -3..3, the wing at the left reaches to z 5.5; the yard at the right is free |
| `house_stair` | 9 x 7.85, 9 | 3.35, 3.25 | `door_1..2`, `smoke_1`, `window_1..4` | the walls are z -3.25..3.25; the stair to the upper door runs along the front. Store below, home above |
| `house_tall` | 7 x 7.5, 9.97 | -1.6, 3.75 | `door_1`, `lantern_1`, `smoke_1`, `window_1..2` | narrow, two storeys and a gable to the street; the upper storey juts out 0.35 m |
| `house_terrace_a` | 6 x 8, 9.6 | 1.55, 4.07 | `door_1..2`, `smoke_1`, `window_1..2` | one of a row: 6 m along x, side by side without a gap; free sides are plain plaster |
| `house_terrace_b` | 6 x 8, 9.6 | -1.55, 4.07 | `door_1..2`, `sign`, `smoke_1`, `window_1..2` | one of a row: 6 m along x, side by side without a gap; free sides are plain plaster |
| `market_hall` | 12 x 8, 10.42 |  | `lantern_1..2` | open on all sides between the posts, 3 m high inside; give the posts boxes of their own, not the hall |
| `mill` | 6.8 x 6.8, 13.33 | 0, 3.18 | `door_1`, `lantern_1`, `pivot`, `window_1..2` | windmill; put mill_sails at the mark `pivot`, it turns about its z axis |
| `mill_sails` | 12 x 0.8, 5.56 |  |  | hangs in the air: origin in the hub, turns about z |
| `smokehouse` | 4 x 4, 7.83 | 0, 2 | `door_1`, `smoke_1` | smokes fish; tall and narrow, smoke comes from the ridge |
| `stable` | 10 x 5.5, 5.47 | 0, 2.8 | `door_1..3`, `lantern_1` | three boxes with half doors, a hay loft; `door_1` is the middle one |
| `stairs_2` | 3.2 x 2, 1.4 |  |  | climbs 1 m from the front (z 1) to the back; 2.5 m wide between the walls |
| `stairs_4` | 3.2 x 4, 2.4 |  |  | climbs 2 m from the front (z 2) to the back; 2.5 m wide between the walls |
| `tannery` | 11 x 6.5, 5.81 | 0.2, 3.25 | `door_1`, `lantern_1`, `smoke_1`, `window_1..4` | low; belongs near water. Frames and vats are models of their own |
| `tannery_frames` | 5.2 x 1.2, 2.13 |  |  | hides tied into drying frames, 5.2 m along x |
| `tannery_vats` | 6 x 4, 1.6 |  |  | a paved place with four pits and two tubs |
| `tavern` | 14 x 12.1, 11.6 | -0.9, 4.5 | `door_1..2`, `lantern_1`, `sign`, `smoke_1..2`, `window_1..7` | the house is z -4.5..4.5; tables stand on a terrace in front of its right half |
| `terrace_wall_2` | 2 x 0.8, 2.01 |  |  | 2 m along x; the lower ground is at 0 before it, the upper one at 2 m behind it |
| `terrace_wall_4` | 4 x 0.8, 2.01 |  |  | 4 m along x; the lower ground is at 0 before it, the upper one at 2 m behind it |
| `terrace_wall_end` | 0.9 x 0.9, 2.55 |  |  | a pillar for the ends and corners of terrace_wall, 2.55 m high |
| `town_gate` | 11 x 5, 14.35 | 0.6, 2.2 | `door_1`, `gate`, `lantern_1..4`, `window_1..2` | the way through is x -1.2..2.4 and 4.2 m high, along z; town walls join at the middle of both ends. Give each side of the way its own box |
| `town_hall` | 13 x 11.05, 16.3 | 0, 4.75 | `door_1..2`, `lantern_1..2`, `smoke_1..2`, `window_1..7` | the body is z -4.75..4.75, the porch in the middle of the front reaches farther |
| `town_wall` | 4 x 1.2, 3.65 |  |  | 4 m along x, 3.6 m high, joins the gate |
| `warehouse` | 9 x 13, 11.16 | 0, 6.5 | `door_1..2`, `hoist`, `lantern_1`, `window_1..2` | the gable with the hoist (mark `hoist`) is the front |
| `woodcutter` | 12 x 8, 4.6 | 0, 0 | `door_1` | an open shed on the left and at the back, the yard to the right |

Outlines with hollows need `cut` from `town_buildings.py`; `Model.prism` fills
the hollow in. `town_preview.py` draws the models on the ground they are made
for, on a slope (`slope:NAME`), and all in rows (`lineup`).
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
- On that lies the relief. `beach_relief`: small dunes slanting to the coast, a
  berm (the crest above the high water), cusps along the water line, the step
  under the breaking waves, two gullies (`GULLIES`) and two tide pools
  (`POOLS`). `sea_relief`: a bar 13 m outside the water line with banks and
  saddles, cut by channels in the two bays and at the pier, a second bar in
  pieces 44 m out, single banks (`BANKS`, among them off the point and off the
  spit) and holes beside rocks, posts and the end of the mole (`HOLES`). No bank
  comes nearer to the surface than about 0.35 m. `PLACES` stay even, for the
  boat and the nets. The models have a point every 0.5 m out to z = 32.
- The grass over the sand (material `turf`, a cutout with the picture of
  `ground_grass`: it continues a ground whose texture repeats every 5 m from
  z = edge) reaches 2 to 9 m (`turf_depth`).
- The picture of the sand covers 5 m. `sand_place` bends it along the water line
  and `sand_light` adds larger patches, so that its repetition is not seen.
- At x = -60 and 60 the profile is plain. `beach_outer` (60 m wide, straight,
  origin in its middle) continues it at x = -90, 90, 150 ...
- `sand` is dry sand. For wet sand use about 0.55 x colour and roughness 0.35.
- After a change of the ground rebuild `pier` too: its posts are cut to it.
  `build.py -- --shore` does all. `layout` seats the dressing on the new ground. The height range -6.5..0.5 m and the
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

## The new town

    blender -b --factory-startup --python tools/blender/town_layout.py
    blender -b --factory-startup --python tools/blender/town_plan.py -- FOLDER all

The first checks the design and writes its data (20 s), the second draws it.
Instead of `all`: `plan`, `relief`, `routines`, `overview`, `walk`, `details`,
the start of a view's name, or `eye:x,z,to_x,to_z`; add `test` for small quick
pictures. After a change run the first until it says `PROBLEMS 0`.

| File | What |
|---|---|
| `town_design.py` | all decisions: levels, streets, walls, houses and what stands round them |
| `town_people.py` | townsfolk: activity spots with their names for quest logs (`NAMES`: a new spot needs one, as it stands in a sentence), homes, days, days of rain, meeting places |
| `town_ways.py` | the ways between their spots: smooth lines, checked against everything that blocks |
| `town_layout.py` | ground, placing, walkability check, files |
| `town_export.py` | the game's map from `town_layout.json` |
| `town_scene_export.py` | what the client draws of it: `assets/maps/town/`. Run it (in Blender) after every change of the design |
| `town_ids.json` | the permanent number of every spot and person there ever was, kept by `town_export.py`. Commit it with the map; never delete from it |
| `town_layout.json` | the result. `things` is a table, its columns are in `columns` |
| `town.height.png` | ground for feet, with the decks of both bridges and the pier |
| `town.ground.png` | ground to draw, open under the decks |
| `town.height.json` | rectangle and height range of both, as in `beach.height.json` |

- Coordinates are the game's. From z = 40 on both maps hold the beach's own
  heights, so one map file covers town and shore.
- Fences follow the ground: `slope` shears a piece (metres up per metre along
  its +x), `stretch` lengthens it along its x.
- `obstacles` are what blocks feet: boxes with `yaw`, or circles with `r`. Open buildings (market hall, forge, tavern yard)
  use the hand-written boxes `SOLID` in `town_layout.py`, because
  `town_buildings.json` only has their outline.
- Stairs are only to look at: the ground under them is a ramp.
- Stream and pond lie above the sea and need water surfaces of their own.
- `town_people.py` also checks that everybody has the time to walk to each place of
  their day and stay there `MIN_STAY` seconds (with the speeds and the length of a day
  of `data/game.toml`), that every shelter has a roof, and that nobody has to share a
  place, in the rain either. It looks at the models whether whoever sits has a seat
  below them (`BOARDS` says where the seats of each model are).
  Whoever does `inside` at a spot is not seen in the game.
- Ways (`town_ways.py`) are searched on a grid, pulled taut and rounded, all by one price
  per metre: cheap on streets and bridges, dearer on grass, dear close to walls and stalls (`COMFORT`),
  closed in water, although players may wade. After the search every way is measured
  against the things themselves; less room than a player needs or a sharp corner is a
  problem in the report. A way is stored once and used in both directions, so people who
  meet on it walk through each other.
- `need_new_animations` lists activities the characters cannot act out yet.

`town_layout.py` ends by running `town_export.py` (also runs alone, with plain
Python), if it found no problem. That writes the game's map: `data/maps/town.toml`
between its marker lines, the townsfolk with their days and ways in
`data/maps/town.people.toml` (their permanent numbers are in `town_ids.json`: new keys
get new ones, deleted keys are written as retired),
`data/maps/town.height.png` and in `meadow.toml` the
place where the portal to the town leads. Of `obstacles`, buildings, walls, fences,
trees and large or tall props block (`blocks`); small ones do not. It adds what
stands on the beach from `shore_layout.json`, and the edge of the woods. Afterwards
run `cargo test -p collision --test town`: it walks through the result with the
game's own rules.
