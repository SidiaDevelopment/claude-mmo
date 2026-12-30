# One map on several cores

What a border between two areas is made of is said in
`services/core/src/sim/border/mod.rs` (copies, fights) and
`crossing.rs` (how a player changes cores).

## Problems

### Something appears twice on a client when its owner changes

**Cause:** the map has a grid of its own beside the lists of players,
monsters, drops and copies. Whatever is taken out of a list and put into
another (`players` to `ghosts`, `drops` to `ghosts`) leaves its old entry in
the grid, and `put_ghost` adds a second one.
**Fix:** `grid.remove(id, position)` with the position it was last stored
with, before the copy is made. The test clients in
`services/core/tests/common/realm.rs` stop at any second `Spawn`.

### A test of two cores passes, and the real ones lose something

**Cause:** `memory_borders` delivers at once, so messages never cross on
their way. A pick-up that was asked for just before a hand-over was lost
only with a delay.
**Fix:** the line of `realm.rs` holds every packet for up to two ticks
(`JITTER`) and runs the cores in another order each tick. Keep it that way.
Something that goes there and back takes about 7 ticks at worst: wait for
10 before you look for the result.

### A character is written by nobody after a hand-over in a test

**Cause:** `common::timings()` saves once an hour. The realm sets five
seconds of its own.

## Tips

### What belongs to whom is decided by the database first

A player plays on at the old core until world has written the new owner,
and nothing it has is written meanwhile (`Step::Draining`). Do not turn this
round to save the few ticks: copies reach 20 m beyond the view, so nobody
sees them, and both cores could write otherwise.

### A new thing about a player has to travel

`Traveller` in `travel.rs` lists what is handed over. A new field of
`Player` or `Character` does not compile in `take_in` until it is set there:
decide whether it travels or ends, and do not just give it a default.

### Never ask which area the town is in

Use `AreaGrid::index_at(spawn)`. Whoever dies respawns at the spawn of the
map and is handed over if that is elsewhere, however far.
