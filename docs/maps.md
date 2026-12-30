# Maps: the `.map` file and the map editor

Status: specification (lead-owned contract). Dev mode: nothing is live, the
old formats are replaced, not kept.

## Aim

One file says everything about a map. The server, the client, the bots and
the editor read that file; nothing a player sees or bumps into is decided
anywhere else. Moving a house in the editor moves what is drawn, what
blocks, its doors and seats, and the ways of the people who use them.

Today that knowledge is spread over `data/maps/<key>.toml` (partly
generated), `<key>.people.toml` (generated), `assets/maps/<key>/layout.json`
(generated), hand-written Python (`tools/blender/town_design.py`,
`town_people.py`), constants in the client per map key (`DESIGNED`,
`COASTS`, sky, fog, wind) and, for the meadow, rules in client code that
turn obstacles into trees, ruins and wells. All of that goes into the
`.map` file or is removed.

## Files of a map

| File | What | Written by |
|---|---|---|
| `data/maps/<key>.map` | everything below | the editor (and by hand) |
| `data/maps/<key>.height.png` | walked ground, 16-bit | the editor (sculpting; until then unchanged) |
| `data/maps/<key>.ground.png`, `<key>.surface.png` | drawn ground and what covers it | the editor (painting; until then unchanged) |
| `data/maps/<key>.ways` | the ways people walk, derived | `maptool ways` and the editor on save |

All of a map is under `data/maps` (the client's `assets/maps/<key>/` goes
away). The loader reads `*.map`; a `.toml` there is an error.

## The `.map` file

JSON, written in a stable form like stories (fixed key order, one thing per
line, numbers with the fewest digits that read back equal), so that a
change of one thing is a change of one line. `"map": 1` is the version.
Unknown fields are refused. Angles are degrees everywhere (also for NPCs);
yaw turns +z towards +x.

```
{
  "map": 1,
  "id": 1, "key": "town", "name": "Stonebridge",
  "safe": true,
  "min": [..], "max": [..],
  "spawn": { "at": [x, z], "radius": 3 },
  "look": { ... },          // sky, fog, wind, weather, seed, coast: what the client had per key
  "terrain": { "min": [..], "max": [..], "low": -6.5, "high": 17.5, "water": -0.6 },
  "next": 2412,             // the next free number for things of this map
  "things": [ ... ],
  "walls": [ ... ],         // obstacles nobody sees: boxes and cylinders as today
  "spawners": [ ... ], "portals": [ ... ], "npcs": [ ... ],
  "areas": [ ... ], "objects": [ ... ],
  "spots": [ ... ], "people": [ ... ],
  "waters": [ ... ], "bridges": [ ... ],
  "retired": { "things": [], "spots": [], "people": [] }
}
```

### Things

A thing is an instance of a **map component** (below):

```
{ "n": 17, "is": "3f9c2a71-0b5e-4d1c-9a57-6f3e2b8d4c10", "name": "house_timber_a",
  "at": [x, z], "yaw": 90,
  "lift": 0, "scale": 1, "slope": 0, "stretch": 1,
  "group": 4, "set": { ... } }
```

* `n` is its number within the map, never reused (`next`, `retired`).
  Spots, objects and other things refer to it.
* `is` is the id of its component, and it alone decides. `name` says for
  people which one that is: nothing looks it up, and one that is out of
  date is no mistake. Whatever writes the file brings it up to date
  (`MapFile::refresh_labels`).
* Its height is the ground under it plus `lift`; nothing stores `y`.
* Fields at their default are not written.
* `group`: things that belong together (a stall and its crates) and are
  selected and moved as one. The map lists its groups in `groups`, each
  `{ n, in, name }`: `n` is the number that things and spots name, `in` the
  group it lies in (a garden in its house), `name` only a label. Moving a
  group moves all that lies in it. `set`: values of the component changed for
  this instance, as for interface components.

### Map components

`data/maps/components/**/*.component`, JSON, `{ "component": 1, "id": "...",
"kind": "map", ... }`: the same idea and vocabulary as interface components
(component, instance, `set`), in its own folder because the content
differs.

```
{ "component": 1, "id": "3f9c2a71-0b5e-4d1c-9a57-6f3e2b8d4c10",
  "kind": "map", "name": "house_timber_a",
  "category": "buildings", "model": "models/house_timber_a.glb",
  "mount": "ground", "sway": 0,
  "solid": [ { "shape": "box", "center": [..], "half": [..], "height": 6, "yaw": 0 } ],
  "marks": [ { "key": "door", "kind": "door", "at": [..], "yaw": 180 },
             { "key": "seat_1", "kind": "seat", "at": [..], "yaw": 0 } ],
  "behaviour": "house" }
```

* `id` is a random uuid that the component gets when it is made and keeps
  for good (decision 24). It is what things and parts refer to. No other
  asset of any kind may have it: a file copied by hand is refused, with the
  names of both files, until the copy gets an id of its own.
* `name` is for people and is the only name there is (there is no `key`).
  Neither it nor the name of the file has to be unique or alike, and files
  may be renamed and lie in subfolders: they are found by their ids.
* `solid` is what blocks, relative to the thing. **The obstacles of a map
  are worked out**: the `solid` of every thing, placed, plus `walls`. One
  pure function in `gamedata` does that for server, client and bots alike.
  Nothing lists obstacles twice. `"soft": true` on one of them: players
  walk through it, the townsfolk's ways go around it (a bush, a crate).
  `"rigid": true` on a box: its size stays when an instance is stretched,
  as with the pieces of the town wall. It means nothing for a wall of a map.
* `bare`: `[[x0, z0], [x1, z1]]`, the ground the component covers, in its
  own axes. No grass grows there. Optional.
* `marks` are named places on it: doors, seats, where somebody stands to
  work. Spots refer to them.
* `behaviour` replaces what the client decided by model name (mill sails,
  open stalls, trees that hide near the camera, houses with lit windows).
* A component may have `parts` (other components at places relative to
  it, each with `is` and `name` as a thing has them)
  for sets that are always built together. Depth 4, no circles.

### Spots and people

A spot either stands free (`"at": [x, z], "yaw"`, and `beside`, the places
from which one gets to it, for a seat) or belongs to a thing (`"of": 17,
"mark": "door"`), and then moves with it; its mark has the `beside`. A
spot may name a `group` and then moves with that group. People
keep their days as today, by spot key. Steps and routes are not in the
`.map`: they are only in the `.ways`.

### Ways

`<key>.ways` holds, for every way a day needs, the line to walk. It is
derived from the map by the route finder (now in Rust, in `collision`,
replacing `tools/blender/town_ways.py`: pulled taut, rounded, kept dry,
clear of obstacles) and carries a fingerprint of everything it depends on
(obstacles, terrain, spots, days). A loader that finds the fingerprint
stale refuses the map with "run `mmo maps`": a route through a moved
house can no longer load.

### Look

What the client had as constants per map key: sky, fog and wind, the kind of
weather (`weather`), the number that everything left to chance follows from
(`seed`), the coast (where the sea begins), whether a border wall or
forest surrounds it. A new map gets a sensible default and looks like a
place at once. Renaming a map changes nothing of its look.

### Minimap

Its picture is worked out from the map when the client enters it
(`crates/scenery/src/chart.rs`), so nothing has to be drawn or saved for a new
map. What a thing looks like there follows from the `category` of its component
and from what it blocks: `buildings` higher than 3.4 m get a roof, `plants` a
crown, `bare` is what a roof covers.

### Ground cover that stays worked out

Grass, the far ground and trees beyond the edge of the map stay rules of
the client, driven by `surface.png`, the `look` and the things (no grass
under a house). Everything that stands **on** the map is a thing.

## Conversion (once)

* **Town**: from `tools/blender/town_layout.json`, `town.toml`,
  `town.people.toml`, `town_ids.json`, `assets/maps/town/*`,
  `props.json`, `town_buildings.json` and the `SOLID` and `_old` tables:
  components for every model that stands on a map, things with their
  groups, spots tied to marks where they were defined relative to a
  building, walls for what no thing owns. After conversion the worked-out
  obstacles must equal today's (same test as `collision/tests/town.rs`
  had, against the old data, once) and the picture of the town must not
  change.
* **Meadow**: what the client's rules build today (`--dump-layout`) becomes
  things; the rules that turn obstacles into trees, ruins, wells, houses
  and dressing are removed. The picture may differ in details of dressing
  that depended on chance; trees, ruins, wells and the portal stay where
  they are.
* Then removed: the old `.toml` maps, the people file, `assets/maps`, the
  generating Python (`town_design.py`, `town_people.py`, `town_layout.py`,
  `town_export.py`, `town_scene_export.py`, `town_ways.py`, their checks)
  and `town_layout.json`; `DESIGNED`, `COASTS` and the per-key looks in the
  client. Blender remains the tool for making models, not for placing
  them. The catalogues `props.json` and `town_buildings.json` are absorbed
  by the components.

## `maptool` (`scripts\mmo.ps1 maps`)

Checks all maps together (portals lead across maps), with plain messages
naming map and thing; rebuilds stale ways; `--check` only reports. The
checks of today's loader stay, plus: every thing's component exists; marks
that spots use exist; things do not stand in each other unless grouped
(warning); spots and steps are free of obstacles; keys that stories use
exist.

## The large test map (`tools/worldgen`)

`world.map` (1536 x 1536 m, nine areas of 512 m) is generated, not drawn:

```
cargo run --release -p worldgen -- --seed 7 --overview FOLDER data
cargo run --release -p maptool -- data
```

The first writes the map and its pictures (and, with `--overview`, pictures from
above), the second the ways of the people. Where hills, rivers, roads and places
are is in `tools/worldgen/src/plan.rs`; the seed decides the rest. It replaces
the whole file, also what was changed in the editor.

* Nobody walks through water that is deep: rivers and lakes block, and are crossed on
  four bridges and at three fords (shallow, with stones beside them). The generator
  stops if a place, a ford or a group of monsters cannot be reached on foot from the
  gate, and prints how much of each area can (95 to 100 %).
* Monsters: about 1 000. Before the gate are a few wolves; farther out come boars,
  then bandits, and only far from the town all kinds and the leaders. The generator
  prints how many of each kind stand how far from the gate.
* The old town is moved by (140, 1464) and stands in area 6, by the sea.
* `"safe": true` of an *area* makes it a safe zone; ask `MapDef::is_safe_at(x, z)`.
  A spawner with its centre in one is an error.
* `look.coast.middle` is the x around which beach and sea are laid out.
* People, spots, areas and objects of `world` have the ids and keys of those in
  `town` and `meadow`, so quests work. Only `world` may repeat them.
  `GameData::area` and `GameData::object` find those of `world` first.
* Ways are found, and their fingerprint made, only from what is within 40 m of
  the places of people if a map is longer than 450 m.

## The editor workspace "Maps"

Opens a `.map`. Layout after Unity: hierarchy at the left (things by
group and category, spots, people, areas, spawners, portals, NPCs,
objects), the scene in the middle, the inspector at the right, the
component list at the bottom (with small pictures), problems below.

Stage 1 (view and place):
* The scene draws the map as the game does (same models, ground, water,
  light of a chosen hour), with a free camera (orbit, pan, zoom, fly) and
  a top view.
* A large map is streamed as in the game, up to 440 m around the camera. From
  higher than 450 m the whole map is shown as a coarse ground with the colours
  of the minimap; all tools work there as well, and monsters are dots.
* Pick things by clicking them; move, turn, scale with handles and with
  numbers; snap to grid and angle; things sit on the ground by themselves.
  Multi-select, groups, duplicate, delete, copy and paste, undo for all.
* Drag a component from the list into the scene.
* What blocks is shown as an overlay; so are spots, marks, areas,
  spawners, portals, the spawn, NPCs, objects, each editable (move, size,
  fields) and creatable.
* Saving checks the map, rebuilds the ways that became stale (showing
  them as lines), refuses to save what the server would refuse, and says
  why in plain words. Renaming or deleting what stories use follows or is
  refused as in the Stories workspace; removed numbers are retired.
* A new map from nothing: size, how fine its ground is, flat ground, a spawn; it
  loads in the game.

Stage 1 is built (see "Maps" in `editor/README.md`). The scene comes from
`crates/scenery`, which the client uses too; people, monsters, effects,
changing weather and sound are only in the game. A component may have a
`title`, which lists show instead of its `name`. The editor also opens maps
with mistakes (`GameData::load_maps_to_repair`); the server refuses them.
Renaming or deleting what a story uses is refused with the list of stories.

Stage 2 is built except "play here": painting and shaping the ground,
days of the people on a scale of hours, components of maps edited in tabs
of their own (see `editor/README.md`).

Stage 2 (shape and people):
* Sculpt the ground (raise, lower, smooth, flatten, with the walked and
  the drawn ground kept together) and paint what covers it; water level.
* People: their day as a timeline, spots by clicking, "show this person's
  day" walking the ways.
* Edit components (solid shapes, marks, parts) in a view of their own.
* "Play here": starts the game hidden against the pretend server at the
  camera's place for a picture, later visibly on request.
