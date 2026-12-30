# Items and gold: the keeper

What it is and which rules hold is in [architecture.md](../architecture.md),
section 5, Belongings. `services/keeper/src/book.rs` decides (no network, no
database), `ledger.rs` writes, `service.rs` talks to the cores.

## Problems

### A test gives somebody an item in the database, and the game does not know it

**Cause:** the keeper has read the character already and nobody else may write
its things. The same is true of `psql` on a running server.
**Fix:** give things before the character enters, or let it leave and enter again.

### A test waits for "opened" or "closed" of a second player and never gets it

**Cause:** `Gateway::game` throws away what it skips, and which of the two players
hears first is not fixed.
**Fix:** wait for both in one `until`, like `Market::both` in
`services/core/tests/crash.rs`.

### An answer to a trade or an item takes a moment longer than it used to

**Cause:** on purpose. It is written first: up to 20 ms of waiting for others, about
6 to 10 ms for the transaction, and up to 50 ms until the next tick of the core.
A client or bot must wait for `Opened` before it makes an offer.

### An outdated core is not rejected at once

**Cause:** the keeper learns of a new owner when that core enters the character,
not when world has written it. What the old one asks until then is done, and the
new one reads it afterwards. A test of the rejection has to let the other
core enter first.

### A line that the keeper has cut stays open for the core

**Cause:** in tokio a channel ends only when the last `Sender` is gone, and a
shadowed variable (`let out = out.downgrade()`) still holds one.
**Fix:** the desk has the only strong one. `a_core_has_one_line` checks it.

### `failed to delete database "_sqlx_test_..."` after the tests of the core

**Cause:** the keeper of a test database is still connected when the test ends.
**Fix:** none needed for the result. The next run removes them.

### `bots check trade` kills `core-a6` "while it writes" and proves little

**Cause:** the check was made when cores wrote the trades: it finds the moment by
looking for the statements and locks of a core. It also needs containers.
**Fix:** not adapted yet. The same is tested in `services/core/tests/crash.rs`
(a core dies at any moment) and `keeping.rs` (the keeper does). Trades of real bots,
across cores, are a part of `bots check borders`.

### Cores say that the keeper cannot be reached

**Cause:** `KEEPER_GRPC_URL` is missing, and the default is the port of `dev-run`
(50057): a stack with ports of its own would then talk to the wrong keeper.
**Fix:** set it for every core, as `scripts\areas-test.ps1` does.

## Tips

### Tests without a database

`services/core/tests/common/keeper.rs` runs the real `Book` beside a simulation
that the test ticks. `Harness::ask` takes a request out before the keeper hears
it, `keep` hands it over, `keep_with(.., true)` lets the write fail, `new_line` cuts
the line. In `realm.rs`: `keeper_delay`, `stop_keeper`, `start_keeper`,
`database_is_down`. `Realm::assert_told` compares what every client believes to
have with what is written: use it at the end of a test about items.

### How much it can do

`cargo build --release -p keeper-service -p keeperload`, `DATABASE_URL` with a
database `mmo_test_...` that may be deleted, then `target/release/keeperload`.
Nine cores with 5000 characters in all, on the development PC (PostgreSQL 17 in
Docker, SSD), 20 s each, 2026-12-30:

| Requests/s | Grouping | Transactions/s | Median | 99 % | Keeper CPU (of one core) | Writer busy |
| --- | --- | --- | --- | --- | --- | --- |
| 100 | 20 ms | 20 | 36 ms | 41 ms | 2 % | 15 % |
| 1,000 | 20 ms | 32 | 33 ms | 46 ms | 4 % | 29 % |
| 5,000 | 20 ms | 32 | 33 ms | 46 ms | 12 % | 38 % |
| 20,000 | 20 ms | 48 | 113 ms | 224 ms | 22 % | 88 % |
| 100 | none | 100 | 20 ms | 40 ms | 5 % | 53 % |
| 1,000 | none | 192 (206 requests) | 17 s | 25 s | 9 % | 100 % |

A transaction costs about 5 ms for the disk to confirm it, however much is in it:
alone, that is about 200 requests a second. The bend with grouping is at about 20,000,
where the one connection is busy nearly all the time.

**The machine has to be quiet.** While others were compiling, the same 1,000
requests a second took 52 ms (99 %: 91 ms), 20,000 could not be reached (6,900), and
without grouping even 100 a second were too many (56).
