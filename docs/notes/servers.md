# The services

How the services work together is in [architecture.md](../architecture.md);
what crosses a border between two area cores is described at `Attach`,
`HandedOver` and `BorderLink` in `proto/core.proto`.

## Problems

### A core that was restarted has another clock than its neighbours

**Cause:** ticks counted from the start of the process.
**Fix:** the first tick of all cores is one moment kept in the table
`world_clock`. A core asks world for it (`GetClock`) before it builds its
simulation, and counts with `AreaStart::tick_at`.

### After a lost frame a border stays closed for a moment

**Cause:** on purpose. A frame that does not fit or a broken line closes the
whole line for at least 300 ms, so that both simulations see
`reachable == false` and send their copies again in full. Without that pause a
line that is back within one tick would hide the loss.

## Tips

### Which areas exist in tests

Where the areas lie follows from the size of the map. Use `AreaGrid::of(map)`
and `index_at(spawn)`, never a fixed number for the town or the spawn.
`services/world/tests/world/areas.rs` makes a large map from the meadow if
`data/maps` has no `world.map`.

### A core for one area

`CORE_MAPS=world CORE_AREA=4 CORE_ID=core-a4`. Without `CORE_AREA` a core runs
whole maps as before. World refuses an area that the map does not have.
