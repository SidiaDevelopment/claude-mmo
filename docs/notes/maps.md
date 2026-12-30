# Maps

## Problems

### A test with a copy of `data/` says there is no map "world"

**Cause:** `Folder` in `crates/gamedata/tests/common` leaves the large map out
(it repeats ids, and takes long to load) and changes `start_map` in the copy.
**Fix:** read `game.toml` from the copy, not from the repository.

### `data.area(1)` is in another map than expected

**Cause:** `world` repeats the ids of `town` and `meadow`, and is found first.
**Fix:** look in `data.maps["town"].area` if one certain map is meant. Code that
takes the first match of `data.people` or `data.maps` finds the old town instead.

### Slopes beside a generated road have steps

**Cause:** the distance to a line was measured to its points only.
**Fix:** measure to the pieces between them (`tools/worldgen/src/ground.rs`).

### A test over all maps never ends

Built as a whole, `world` takes minutes (planning its plants alone 135 s): nothing in there was
made for 1.5 km. `scenery::testing::data()` therefore has only the small maps. Whoever loops
over `data.maps` elsewhere leaves out those for which `scenery::is_large` is true, or names one.

### maptool says that people cannot be reached after the spawn was moved

**Cause:** on a large map only what is near the people is looked at, and a spawn
far from the town is not in that part.
**Fix:** keep the spawn in the town.

## Tips

### Look at a map without the client

`worldgen --overview FOLDER data` draws `world` from above with things, spawners,
the lines between areas, and cells that cannot be walked in dark red. A mistake in
the ground shows there at once.

### Pictures of the town are finer

Town and meadow have 0.25 m a sample, `world` 0.5 m. What is moved between them
needs its lift corrected (`tools/worldgen/src/town.rs`), or it floats or sinks.

### The sea is always at +z

A map can only have its coast on that edge.

### How a large map is drawn

In pieces of 40 m around the camera, built by threads: read the head of
`crates/scenery/src/scene/streamed.rs`. `RUST_LOG=scenery=debug` lists every piece with its
time, and each new window of light; together with `MMO_FRAMES=9` one sees which frame was slow
beside which piece. Scripts wait for all pieces before each picture; with
`MMO_LOADING=background` they stream as for players, and only so may one measure.

### Fly along a large map and measure

`pose` lines, `fly`, and right after it `measure NAME SECONDS`: the flight goes on while it is
measured. Take the heights for the poses from the height picture, or the camera ends up in a
hill. `eye` looks from anywhere, but only the pieces around it are there.

### Water stops people only if one asks the map

`Terrain::is_walkable` knows heights and the sea. Streams and ponds are part of
`MapDef::is_walkable` and `MapDef::is_cell_walkable`; whatever finds ways or places
monsters has to ask those.

### A change of the generator that must not change the map

Run it on a copy: `cp -r data COPY; cargo run --release -p worldgen -- --seed 7 COPY`, then
`diff -rq data COPY`. It is the same byte for byte from the same seed.

### Coordinates of the town on the large map

The town of `world` is that of the map `town` moved by (140, 1464), at the same heights.
In scripts of the client, `origin 140 1464` lets the old places stand as they are; bots ask
`tools/bots/src/places.rs`.
