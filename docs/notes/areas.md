# One map on several cores

What a border between two areas is made of is said in
`services/core/src/sim/border/mod.rs` (copies, fights) and
`crossing.rs` (how a player changes cores). When one does: the overlap zone, whose depths are in
`crates/gamedata/src/areas.rs`.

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

### "memory allocation of 2147483648 bytes failed" in a test with the real data

**Cause:** the data has the map `world`, and a core that runs it in one piece
looks at 38 million cells. Thirty tests at once do not fit into memory.
**Fix:** `data.maps.retain(..)` the maps that the test is about.

### A character is written by nobody after a hand-over in a test

**Cause:** `common::timings()` saves once an hour. The realm sets five
seconds of its own.

## Tips

### What belongs to whom is decided by the database first

A player plays on at the old core until world has written the new owner,
and its position is not saved meanwhile. Do not turn this
round to save the few ticks: copies reach 10 m beyond the view of whoever is farthest out, so nobody
sees them, and both cores could write otherwise.

### A new thing about a player has to travel

`Traveller` in `travel.rs` lists what is handed over. A new field of
`Player` or `Character` does not compile in `take_in` until it is set there:
decide whether it travels or ends, and do not just give it a default.

### People and stories on several cores

`town_world` in `tests/borders.rs` puts chosen people of the real town, with the real stories,
on the empty test map. Which core somebody lives on follows from the spot of their day, so
moving the spot moves them to another core. `Realm::enter` puts a player on the core of its
place: to have one that is kept beyond the border, let it walk there.

### A test needs a hand-over

It comes 20 m behind the line and not in a fight: a wolf near the way (it notices at 9 m) keeps
the player with its old core for 5 s after the last hit. Loops of the kind `while owner == 0 { run }`
hang if the player dies on the way (`Realm::enter` gives 100 health, whatever `max_hp` says):
lower `attack` of the monster.

### What deep copies cost

Only what moves costs bytes after it has appeared, and monsters without prey stand still.
`what_a_deep_crowded_border_costs` measures the worst case: 50 players and 240 monsters spread
as deep as copies reach.

### Never ask which area the town is in

Use `AreaGrid::index_at(spawn)`. Whoever dies respawns at the spawn of the
map and is handed over if that is elsewhere, however far.

### Real cores instead of the ones in a test

`bots check borders` logs bots in through a real gateway, walks one over a
border under the eyes of another and lets six fight at camps that lie on both
sides of one. It expects no change of the core within the overlap zone. `scripts\areas-test.ps1 up`, `check` and `down` do all of it beside the
development backend, with ports (22xxx) and a database of their own. Build
nothing else during `check`: it measures pauses.
`check` also takes `-Name quests` or another check that kills no containers.
`down` before building again: the running cores lock `core.exe` ("Access is denied").
A bot that "did not get from A to B" is often dead: `world` has 398 camps, some around every
place where four areas meet, and a newcomer has 100 health. The message says so.
Once a hunter "was told of 111 gold and has 125": the check read the database before the messages
that had just come in. It now compares for up to 8 s. If it still says so, it is a real loss.
The bots only notice a pause while somebody reads their messages: `idle` a bot
before its `longest_silence` is reset, or the time you were busy with another
one is counted.

### See a border with the real client

While `areas-test.ps1 up` runs: `mmo-client --script client/scripts/areas.mmo
--login-url https://localhost:22443 --ca <main checkout>/certs/ca.pem`. It
walks from the town gate over z = 1024 with F6 on and takes three pictures.
The first start in a new worktree took almost three minutes before the script
began (probably the import of all pictures); the walk itself took 83 s.
