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
