# Architecture

This document describes the whole system. Sections 1-12 were written for the
MVP; sections 13-19 add the full version (phase 2) and, where they differ,
take precedence over older "(phase 2)" remarks.
Only the lead changes this file, `crates/protocol`, `proto/`, `migrations/`,
`crates/gamedata` and the formats of `data/`. If you need a change, report it.

## 1. Overview

```
                    HTTPS (TLS, dev CA)                gRPC + shared secret
 client ───────────────────────────────▶ login ◀──────────────────────────── gateway
   │                                       │                                   │  │
   │  QUIC (same dev CA)                   ▼                                   │  │
   └──────────────────────────────────▶ gateway ──── WorldSessions ──▶ world ◀─┘  │
        gameplay stream + datagrams        │                             │  ▲     │
                                           │        CoreControl (admit/evict)│     │
                                           │                             ▼  │ WorldRegistry
                                           └────────── CoreLink ───────▶ core ────┘
                                                (one stream per gateway per core)

 PostgreSQL: login (accounts, tickets) · world (characters: identity + ownership)
             core (characters: where they are, health, experience, stories)
             keeper (items, gold, and the audit of both: nobody else writes them)
```

Each box is its own binary. PostgreSQL is the only infrastructure.

| Service | Role | Listens on | Talks to |
|---|---|---|---|
| `login` | register, log in, issue session tickets | HTTPS 8443 (public), gRPC 50051 | PostgreSQL |
| `gateway` | holds the client's QUIC connection, validates tickets, routes, limits | QUIC/UDP 4433 (public), gRPC 50054 (health only) | login, world, cores |
| `world` | characters, registry of cores and maps, placement, ownership, sessions | gRPC 50052 | PostgreSQL, cores |
| `core` | authoritative 20 Hz simulation of its maps, or of one area of a map | gRPC 50053 | PostgreSQL, world, keeper, other cores |
| `keeper` | has and writes everything that characters own; trades. One process | gRPC 50057 | PostgreSQL |
| `social` | friends, ignore, parties, guilds, presence | gRPC 50055 | PostgreSQL |
| `chat` | channels and rate limits | gRPC 50056 | social |

### Failure behaviour

* A service that cannot reach another one keeps running, logs, and retries
  with backoff. gRPC channels are created with `svc_common::lazy_channel`
  (connect on use, reconnect automatically).
* `login` down: nobody new can log in. Players in the game are unaffected.
* `world` down: players in the world keep playing. Character list, creation
  and entering the world fail with `WorldError::Unavailable`. Cores keep
  heartbeating until world is back and re-register when told `known = false`.
  The gateway re-opens `WatchGateway` and calls `SyncSessions`.
* `core` down: the gateway notices the broken `CoreLink` stream, sends its
  players on that core `LeftWorld { CoreUnavailable }` and returns them to
  character selection; the QUIC connection stays up. When the core is back
  (new `boot_id`), world clears its stale ownerships and players can re-enter.
* `keeper` down: cores go on simulating. Whatever has to do with items or gold
  waits, and after 8 seconds the player is told that it failed; then it is not
  done later either. Gold that a monster was worth is asked for until it is
  written. Nobody can enter. When the keeper is back it reads everything again
  and the cores repeat what was not answered; nothing is lost or done twice.
  Open trades end.
* `gateway` down: its clients are disconnected. Cores unload (save + release)
  the characters attached through a broken link after 5 seconds.
* PostgreSQL down: logins and world requests fail; cores keep simulating,
  item operations fail with `ItemError::Failed` / `ActionError::Busy` (the
  keeper refuses them and connects again by itself) and character saves are
  retried.

## 2. Workspace layout and owners

```
crates/ids          the numeric ids, one type per kind of thing        (lead)
crates/vfs          reading files that may stand in bundles, not on disk (lead)
crates/story        stories: format, checks, interpreter. Pure.        (lead)
crates/protocol     client <-> gateway wire types and codec          (lead)
crates/rpc          generated gRPC code from proto/                  (lead)
crates/gamedata     formats + loader for data/                       (lead)
crates/svc-common   logging, env config, internal secret, health     (lead)
crates/rules        item rules (and trade rules, phase 2). Pure: no I/O, no async,
                    no networking, no database.
crates/keeping      what cores and the keeper tell each other, and the stored stories
crates/collision    movement + collision on parry, shared by core, client, bots
crates/scenery      draws a map: ground, things, grass, water, sky, weather; shared by client and editor
crates/character    the player's own character: steps, keys, camera, body; shared by client and editor
crates/assets       the one way from a path under assets to what is shown and played: handles, readers, loading on a thread, files that change
crates/patch        what a release is, and how an installation is brought up to it
launcher/           the program players start; see launcher/README.md
tools/release       makes, signs and publishes releases
crates/bundle       packs the assets into bundles with a manifest, and reads them
crates/engine       client engine. Knows nothing about this game.
crates/netclient    async client library: login HTTPS + QUIC session. Used by
                    the game client and the bots.
services/login, services/gateway, services/world, services/core
services/keeper     items, gold and trades: section 5, Belongings
client              the game: states, prediction, UI, scripted mode
tools/bots          headless bots, scenarios, load test, network simulator,
                    integration tests
tools/maptool       checks the maps, finds the ways of the townsfolk
tools/worldgen      makes the large test map (data/maps/world.map)
tools/keeperload    measures how much the keeper and its database can do
tools/migrate       one-off schema migration step                    (lead)
tools/devcert       development certificate generator                (lead)
proto/              gRPC definitions                                 (lead)
migrations/         SQL schema                                       (lead)
data/               items, monsters, skills, maps, game numbers      (lead owns formats)
assets/             glTF models and other client assets
docker/, compose*.yaml, scripts/                                     (lead)
```

Dependency rules: `engine` depends on no other workspace crate. `rules` depends
on no other workspace crate. `protocol` depends on neither. Services never
depend on `engine`, `netclient` or `client`.

## 3. Login and session flow

1. `POST https://login/v1/register` then `POST /v1/login` (JSON, section 9).
   Login verifies the Argon2id hash and returns a **ticket**: 32 random bytes,
   base64url. Only its SHA-256 hash is stored, with a 30 second lifetime.
2. The client opens a QUIC connection to the gateway (ALPN
   `protocol::ALPN`), opens one bidirectional stream (the *gameplay stream*)
   and sends `ClientMsg::Hello { protocol_version, ticket }`.
3. The gateway checks the version, then calls `LoginInternal.RedeemTicket`.
   Redeeming deletes the row in the same statement that reads it, so a ticket
   works exactly once. Failure → `HelloRejected`, connection closed.
4. The gateway creates a `session_id` (UUID) and calls
   `WorldSessions.OpenSession`. **One session per account**: world keeps
   `account → session`. A newer session replaces the older one: world evicts
   any character of the account from its core (`CoreControl.EvictCharacter`,
   which saves it), then sends `Kick` to the old session's gateway, which
   sends `Kicked { LoggedInElsewhere }` and closes that connection.
5. `ListCharacters`, `CreateCharacter`, `EnterWorld` are forwarded by the
   gateway to world with the authenticated `account_id` attached. The client
   never supplies an account id.

## 4. Character ownership

`characters.owner_core` and `characters.owner_epoch` are written **only by
world**. `owner_epoch` increases by one on every change of owner (assign,
transfer, release). It is the fencing token for everything a core writes.

**EnterWorld(account, session, character)** in world, serialized per account:

1. Check the session is the account's current one and the character belongs
   to the account.
2. If `owner_core` is set: call `EvictCharacter` on that core if it is alive
   (it saves and unloads). If the core is down or unreachable, continue; its
   later writes will be rejected by the epoch check.
3. Pick the live core that hosts `characters.map_id`. None → `UNAVAILABLE`,
   and ownership is cleared (epoch + 1) if step 2 evicted.
   World waits 12 s for an eviction (longer than the core's 10 s save
   limit). Only a connection error or a timeout counts as "core unreachable";
   an error answered by the core keeps the ownership and the player gets
   `UNAVAILABLE`. For 6 s after its own start, world treats a core it has not
   heard from as unknown, not down, and answers `UNAVAILABLE`.
4. In one transaction: `UPDATE characters SET owner_core = $core,
   owner_epoch = owner_epoch + 1 WHERE id = $id AND owner_epoch = $seen
   RETURNING owner_epoch`. Zero rows → someone else changed it → `ABORTED`.
5. `CoreControl.AdmitCharacter(character, epoch)`. The core loads the
   character. If this fails: clear ownership (epoch + 1) and return
   `UNAVAILABLE`. The character is then simply offline, on its last saved
   map, with nothing lost.
6. Reply to the gateway with the core's address and the epoch. The gateway
   sends `Attach` on its `CoreLink` stream to that core; the core answers
   with `ServerMsg::EnteredWorld`. A refused or unanswered `Attach` reaches
   the client as `WorldRequestFailed { Unavailable }`.

**Leaving**: the gateway sends `Detach`; the core saves, unloads and calls
`WorldRegistry.ReleaseCharacter(core, character, epoch)`. World clears the
owner only if that (core, epoch) is still current. Release is retried by the
core until it succeeds or the core is told the epoch is stale; a character
that stays "owned" by a core that no longer has it loaded is harmless,
because the next `EnterWorld` evicts (a no-op) and re-assigns.

**Core restart**: a core chooses a random `boot_id` at start. When world sees
a known `core_id` register with a new `boot_id`, or declares a core dead
after 6 seconds without heartbeat and it later re-registers, it clears every
ownership still pointing at that core (epoch + 1 each).

Only time in which world itself was running counts as silence. If world did
not run for more than 2 seconds (paused container, frozen host), it treats
its cores as after its own restart: each has 6 seconds to be heard again.
Until then `EnterWorld` for its characters answers `UNAVAILABLE` and
transfers to its maps are refused. A core that returns with the same
`boot_id` keeps its characters, even after the 6 seconds; one with a new
`boot_id` is cleared. A core already declared dead before the stall stays
dead. An eviction whose time limit passed during a stall leaves the
ownership unchanged and answers `UNAVAILABLE`.

**Fencing rule for cores.** Every write of a core to a character (position,
health, experience, stories) names the owner and the epoch in the statement
itself, and changes nothing if they are not the stored ones:

```sql
UPDATE characters SET ... WHERE id = $character AND owner_core = $me AND owner_epoch = $epoch
```

Items and gold are written by the keeper only. It knows the owner and the epoch of
every character it has, and rejects who is not the owner: section 5, Belongings.

Map transfers **(phase 2)** use the same steps: the source core saves and
unloads (evict), world moves ownership (epoch + 1) and updates `map_id` and
position, the destination core admits, and the gateway re-attaches while the
client connection stays open.

## 5. Core

### Simulation loop

* One simulation thread per core, fixed 20 Hz (`protocol::TICK_HZ`). All game
  state lives in that thread; nothing else touches it.
* **The tick never waits for the database, the network or a lock held across
  an await.** Inputs arrive through channels and are drained at the start of
  a tick. Database work is sent to a persistence worker (async, own
  connection pool); its results come back through a channel and are applied
  on a later tick. Outgoing messages are pushed to channels, never awaited.
* Tick durations are recorded; `CoreControl.GetStats` reports median, 99th
  percentile and maximum, the count of ticks over 50 ms, and process memory.

### Movement

* The client sends `MoveInput { seq, dir, yaw }`, one per 50 ms step, as
  datagrams that repeat the newest inputs (`MAX_INPUTS_PER_DATAGRAM`).
* The core applies each `seq` once, in order, by calling the same
  `collision` step function the client uses for prediction
  (`speed × TICK_DT` along `dir`, slide along obstacles, clamp to the map).
  `dir` is clamped to length 1; non-finite values are discarded.
* Speed limit: a player earns one input per tick and may bank a small burst
  (to absorb jitter). Inputs beyond the budget are dropped, so sending
  inputs faster never moves a character faster.
* Each tick the core sends every player a `MoveUpdate` with its own
  `MoveAck { input_seq, position }` and the entities in view that moved.
* Dead players do not move.

### Interest management

A uniform grid per map. A player sees entities within
`game.world.view_distance` (80 m). Entering view → `Spawn`; leaving → `Despawn`.
An entity that is seen stays in view until it is 5 % farther away than that,
so nobody flickers in and out at the edge.
Combat events go to everyone who sees the attacker or the target. Loot drops
are visible to everyone in view but `yours` is true only for the owner.

### Combat

* Targets are entity ids. `StartAttack` begins auto-attacking: whenever the
  target is alive, within `attack_range`, and `attack_interval_ms` has passed,
  the core applies a hit. Out of range just waits.
* `UseSkill` checks the skill exists, cooldown, range and target, then hits
  with `damage_multiplier`.
* Damage = attack power × multiplier × a random factor in 0.85..1.15, at
  least 1. Player attack power = `base_attack` + equipped weapon `attack`.
* Refusals are answered with `ActionRejected`.
* Death: a dead player cannot act; `Respawn` puts them at the map spawn with
  `respawn_hp_percent` health. Out of combat, players regenerate.

### Monsters

Data-driven (`data/monsters.toml`, spawners in the map file). States: idle at
spawn → chase the player who came within `aggro_radius` or attacked it →
attack in range → if farther than `leash_radius` from its spawn point (or the
target is gone/dead), walk back, heal to full and ignore aggro until home.
A dead monster despawns and its spawner creates a new one after
`respawn_secs`.

### Loot and items

* When a monster dies, each loot entry is rolled independently. Each success
  creates a **drop**: an entity in the simulation with a fresh `drop_id`
  (UUID), owned by the player who dealt the most damage. A drop is *not yet
  an item*: it is a claim that exists only in the core's memory and vanishes
  after `loot_lifetime_secs` or when the core stops.
* `PickUp` by the owner, in range → the core reserves the drop and asks the
  keeper to make an item of it. Only when the keeper has answered that it is
  written does the drop disappear and the item show up. If it is refused (the bag
  is full, the database is down) the drop is available again. The id of the
  request is the `drop_id`, which is also the id of the item: one drop can never
  become two items, whoever asks and however often.

### Belongings: the keeper

`services/keeper` is one process that has the items and the gold of everybody who
is in the game in its memory, and is the only one that writes them, and both audit
tables. Cores ask it for things of the game (`keeping::Act`: use, loot, earn, buy,
sell, exchange, invite, offer, confirm), never for SQL. They keep a copy of what
their players have, to show it and to work with it (attack, defense).

* **Memory is a copy of what is written, never the other way round.** A
  character is read when it enters and forgotten when it leaves the game. A
  request is worked out with the rules in a draft; the draft is written; then
  memory changes and the answer goes out.
* **Requests are written in groups.** Whatever comes within 20 ms of the first one
  (`KEEPER_WINDOW_MS`, at most `KEEPER_MAX_BATCH`) is one transaction over one
  connection. A request that the rules refuse is just not in it. If the database
  refuses the transaction, its requests are written one by one, so that only the
  one that is in the way fails.
* **At most once.** Every request has a random id, which stays the same when it
  is repeated. The ids are written with the changes (`keeper_requests`, kept for
  some minutes), and the answers are kept in memory: whoever asks again gets
  the first answer, also from a keeper that has started since. An id whose
  request was withdrawn, because the player has been told that it failed, is
  never done afterwards.
* **Order.** A core has one request at a time under way for each character, and a
  queue of others.
* **Who may ask.** Each request names character, core and epoch. The keeper
  learns of a new owner when that core enters the character, and compares it with
  the database. From then on the old one is rejected. Until then what it has
  asked is still done, which is what makes a handover simple: nothing has to be
  waited for, and the new core reads what is true. Loot is the exception: the
  core that has the drop asks, whoever owns the character.
* **One keeper.** It holds a lock of the database, and writes its own mark into
  `keeper_reign`. One that has lost its connection and finds another mark stops:
  what it has in memory is outdated.
* **The line** (`proto/keeper.proto`) is one stream in each direction for each
  core. A core that was cut off says which characters it has and repeats
  everything that was not answered.

How much it can do, measured: `docs/notes/keeper.md`.

### Persistence of character state

Position, yaw, health and map are saved every 15 seconds (spread over
players), and on detach, eviction and shutdown, always with the fencing
check. On SIGTERM a core stops admitting, saves every character, sends
`Dropped { SHUTDOWN }`, releases them and exits (Compose allows 60 s).
Dead players are saved with hp 0 and are dead when they log back in.

## 6. Rules crate

`rules` holds the inventory model and item operations as pure functions:
given an inventory and an operation, return either an error or the list of
changes (item, from place, to place) that the core must persist. It has no
async, no I/O, and depends on no workspace crate. It is covered by property
tests: random operation sequences never lose or duplicate an item, never put
two items in one place, and never leave the bag bounds. Trade rules
**(phase 2)** go in the same crate.

## 7. Networking

* **Gameplay stream** (reliable): the first bidirectional stream the client
  opens. Frames are `u32` little-endian length + postcard body
  (`protocol::codec`). Client → server frames are limited to
  `MAX_CLIENT_FRAME`; the first frame must be `Hello` within 5 seconds.
* **Chat/social stream (phase 2)**: a second bidirectional stream.
* **Datagrams** (unreliable): movement only. `ClientDatagram::Move` and
  `ServerDatagram::Move`. The gateway receives one unsplit `MoveUpdate` per
  player per tick from the core and splits its entity list so that each
  datagram fits `Connection::max_datagram_size()`; every part repeats `tick`
  and `ack`. If datagrams are unavailable on a connection the update is
  skipped (never moved to the reliable stream).
* **Staleness**: the client ignores an entity entry whose tick is not newer
  than the last one applied to that entity, an ack that is not newer than the
  last ack, and entries for entity ids it has not received a `Spawn` for.
* **Client prediction**: the client applies its own inputs immediately with
  the `collision` step, keeps the inputs not yet acknowledged, and on each
  ack resets to the server position and replays the unacknowledged ones.
  Other entities are drawn interpolated about 100 ms in the past.
* **Gateway limits**: gameplay messages 30 per second (burst 60), datagrams
  40 per second (burst 80), frame and datagram size limits from `protocol`.
  A malformed or oversized frame → `Kicked { ProtocolViolation }` and close.
  Sustained flooding → `Kicked { RateLimited }`. Malformed datagrams are
  dropped and counted. Nothing a client sends may panic a service: decode
  with `protocol::decode`, never index or unwrap on client data.
* **TLS**: `tools/devcert` creates a development CA and a server certificate
  in `certs/`. Login (HTTPS) and gateway (QUIC) present `server.pem`. Clients
  load `certs/ca.pem` as their only trust root. Certificate verification is
  never disabled.
* **Internal gRPC**: plain HTTP/2 on the private network. Every call carries
  `x-internal-secret` (`svc_common::AttachSecret` / `RequireSecret`). The
  standard gRPC health service is exempt.

The gateway forwards `ClientMsg::Game` and movement datagrams to the core as
opaque postcard bytes inside `CoreLink` messages after checking that they
decode; the core decodes them again and treats them as untrusted.

## 8. Database

One PostgreSQL database; schema in `migrations/` (applied by `tools/migrate`).

| Table | Written by | Notes |
|---|---|---|
| `accounts`, `session_tickets` | login | |
| `characters` (identity, `owner_core`, `owner_epoch`) | world | world also inserts the row with the start map and spawn position |
| `characters` (`map_id`, position, `yaw`, `hp`, `saved_at`) | owning core | fenced by `owner_epoch` |
| `items`, `item_audit` | keeper | many operations in one transaction; `item_audit` is append-only |
| `keeper_requests`, `keeper_reign` | keeper | ids of the requests of the last minutes; which keeper writes |

Views `item_audit_mismatches` and `item_audit_chain_breaks` must always be
empty; tests query them after every scenario.

SQL is written with sqlx's runtime-checked functions (`sqlx::query`,
`query_as`), not the compile-time macros, so the workspace builds without a
database. Queries are covered by tests that run against the test database.

## 9. Login HTTP API

All bodies are JSON. Errors are `{ "error": "<code>" }`.

| Request | Success | Errors |
|---|---|---|
| `POST /v1/register` `{ "username", "password" }` | `201 {}` | `400 invalid_username` (see `protocol::is_valid_name`), `400 invalid_password` (8..=128 chars), `409 username_taken`, `429 rate_limited` |
| `POST /v1/login` `{ "username", "password" }` | `200 { "ticket", "gateway_addr", "expires_in_secs" }` | `401 invalid_credentials`, `429 rate_limited` |
| `GET /healthz` | `200` | |

Any request can also fail with `400 invalid_request`, `413 body_too_large`
or `503 unavailable` (database unreachable).

`gateway_addr` is `PUBLIC_GATEWAY_ADDR` (for example `localhost:4433`).
Rate limits: all requests per client address; wrong passwords per (username,
address) and, much higher, per username over all addresses the account has
not logged in from before; registrations per username. Only failures are
charged, so guessing cannot lock the owner out from another address. Unknown usernames take the same
time as wrong passwords. Request bodies are limited to 4 KiB.

## 10. Configuration

Environment variables (see `.env.example`). Services read them through
`svc_common`.

| Variable | Used by | Default |
|---|---|---|
| `INTERNAL_SECRET` | all | required, ≥ 16 chars |
| `DATABASE_URL` | login, world, core, migrate | required |
| `LOG_LEVEL` | all | `info` |
| `MMO_DATA_DIR` | core, world | `./data` |
| `DATA_DIR` | `compose.yaml` (the folder it mounts there) | `./data` |
| `TLS_CERT_PATH`, `TLS_KEY_PATH` | login, gateway | `certs/server.pem`, `certs/server.key` |
| `LOGIN_HTTPS_ADDR`, `LOGIN_GRPC_ADDR` | login | `0.0.0.0:8443`, `0.0.0.0:50051` |
| `PUBLIC_GATEWAY_ADDR` | login | `localhost:4433` |
| `LOGIN_RATE_PER_IP_PER_MINUTE`, `LOGIN_RATE_PER_USERNAME_PER_MINUTE`, `LOGIN_RATE_PER_USERNAME_TOTAL_PER_MINUTE` | login | `60`, `10`, `100` |
| `GATEWAY_ID`, `GATEWAY_QUIC_ADDR`, `GATEWAY_GRPC_ADDR` | gateway | `gateway-1`, `0.0.0.0:4433`, `0.0.0.0:50054` |
| `LOGIN_GRPC_URL` | gateway | `http://127.0.0.1:50051` |
| `WORLD_GRPC_URL` | gateway, core | `http://127.0.0.1:50052` |
| `WORLD_GRPC_ADDR` | world | `0.0.0.0:50052` |
| `CORE_ID`, `CORE_MAPS` (comma separated) | core | `core-1`, `meadow` |
| `CORE_GRPC_ADDR`, `CORE_ADVERTISE_URL` | core | `0.0.0.0:50053`, `http://127.0.0.1:50053` |

Every service registers the gRPC health service on its gRPC port and calls
`svc_common::maybe_run_healthcheck(port)` first thing in `main`, so
`<binary> healthcheck` works as the container health check. `core stats`
prints `GetStats` of the local core as one JSON line (`core stats --reset`
also clears the tick-time window) (used by the load test
through `docker compose exec`).

## 11. Client

* `engine`: window and input (winit), renderer (wgpu: lit meshes, glTF
  loading, camera), egui integration, world-to-screen projection, screenshot
  capture to PNG, fixed-step + render loop. No game concepts.
* `netclient`: login over HTTPS and the QUIC session, running on its own
  Tokio runtime thread and exposing channels, so rendering never waits on
  the network.
* `client`: screens (login, character select, in game), camera control,
  prediction and interpolation, nameplates, target frame, skill button,
  inventory, and **scripted mode**: a script file of steps (register/login,
  create or pick a character, move to, target, attack, use skill, pick up,
  equip, wait, screenshot, exit) that runs without a person.

## 12. Bots and tests

`tools/bots` uses `netclient` and `collision` like a real client and provides:
scenario runs (full loop, reused ticket, double login, malformed input, core
killed while looting), an audit check against the database views, a load
test that reports the core's tick statistics, and a UDP network simulator
(delay + loss) to put between clients and the gateway.

Tests that need a backend run against a separate Compose project
(`mmo-test`, own database volume and ports), never the development data.

# Phase 2

## 13. What changes

* Several cores. At first `core-1` hosted `town` and `core-2` `meadow`, linked by
  portals; now nine cores share the map `world` (see `compose.yaml`), and no
  core hosts the two small maps. A core can host any number of maps.
* Two new services, `social` and `chat`, reached by clients over the *social
  stream* through the gateway. **Neither is needed to fight**: cores never
  wait for them, and the gateway answers social requests with `Unavailable`
  when they are down.
* Protocol version 2 (`crates/protocol`), migration `0002_phase2.sql`, new
  data: `[progression]`, `[economy]`, `[party]` in `game.toml`, `npcs.toml`,
  item kinds and stacks, four skills, three monster types and an elite,
  `safe`, `portals` and `npcs` in map files.

## 14. Core gameplay additions

### Stats, levels, mana

* max_hp = `player.max_hp` + `hp_per_level` x (level - 1) + equipment `max_hp`.
  max_mana and attack follow the same pattern. defense = sum of equipment
  `defense`; a hit does `max(1, damage - defense)`.
* Experience: a kill gives the monster's `xp`. Level and progress come from
  `ProgressionConfig::level_for(total_xp)`. Reaching a level restores health
  and mana and sends `LevelUp` to everyone in view. `level`, `xp`, `mana` are
  simulation state (saved like position and health).
* Mana regenerates `mana_regen_per_5s` every 5 seconds, always.

### Skills

Data-driven by `effect`: `damage` (needs a target in `range`), `area_damage`
(every living monster within `range` of the caster), `heal` (the caster),
`blast` (needs a target in `range`; `SkillUsed` names the place where it stands,
and after `delay_ms` every monster within `radius` of that place is hit).
A skill without `hotkey` is on no button: `atomic_blast`, on Ctrl+G.
Checks in order: `WrongState`, `UnknownSkill`, `SafeZone` (damaging skills on
a safe map), `InvalidTarget`, `OnCooldown`, `NotEnoughMana`, `OutOfRange`.
Success: mana is spent, `SkillUsed` goes to everyone who sees the caster,
then `Attack` / `Health` events. `StartAttack` on a safe map → `SafeZone`.

### Experience sharing

The core learns party membership from `SocialDirectory.WatchParties`
(character → party id) and keeps the last known table if social is down.
When a monster dies, the experience goes to the loot owner, or, if the owner
is in a party, to the owner and every living member of that party on the
same map within `party.share_range` of the monster: total =
xp x (1 + `bonus_per_member` x (n - 1)), split evenly, rounded down, at
least 1 each. Each gets `XpGained`.

### Gold, stacks, potions

* **Gold changes only inside audited transactions** of the keeper, exactly like
  items: `characters.gold` and one `gold_audit` row, in one transaction. It uses
  the same per-character operation queue as item operations. Monster gold goes to the
  loot owner at the kill (`GoldLooted`, then `Stats`).
* Stacks: items whose template has `max_stack` > 1 have a `quantity`. Picking
  up or buying first fills existing stacks of that template, then free
  slots. `MoveInBag` onto a stack of the same template merges. Every change
  of quantity is an `adjust` audit row; rows of one operation share `op_id`.
* `ItemRequest::Use` on a consumable: alive, shared cooldown
  `economy.potion_cooldown_ms`; the unit is removed in a transaction first
  and the effect (`heal`, `restore_mana`) applied after the commit.
* Equipment: `ItemKind::equip_slot` decides the slot; `Equip`/`Unequip` work
  for all four slots.

### Shop

NPCs from `npcs.toml` are entities (`EntityKind::Npc`) placed by the map's
`[[npc]]` entries. `Buy`: NPC in view and within `economy.shop_range`, item
in its `sells`, quantity 1..=99, enough gold, room in the bag → one
transaction: gold delta (`shop_buy`), item mint/adjust rows, shared `op_id`.
`Sell`: bag item with `value` > 0, pays `floor(value x sell_ratio)` per unit
(at least 1) → gold delta (`shop_sell`) and adjust/destroy rows. Answered
with `ShopResult`, plus `InventoryChanged` and `Stats`.

### Trading

The trade state machine lives in the `rules` crate (pure, proven with Kani):
two offers (item ids + gold), two confirmation flags and a version. The trades
themselves are in the keeper (`services/keeper/src/deals.rs`), so the two players
may be on different cores, and cross a border of areas while they trade. Their
cores pass on what they want, and watch what only they can see: distance, death,
connection.

* `Invite` (target alive, same map, within `trade_range`, neither busy) →
  target gets `Invited`; it expires after `trade_invite_secs`.
* `Accept` opens the trade for both (`Opened`, then `Updated`).
* `SetOffer` replaces the sender's offer: only bag items it owns, each once,
  whole stacks, gold not above what it has. **Any change clears both
  confirmations and increases the version.** Both get `Updated`.
* `Confirm { version }` sets the sender's flag only if `version` is the
  current one (else `StaleVersion`).
* **The trade completes only when both flags are set for the current
  version.** The keeper then asks `rules` for the resulting changes (each side
  must have room, else `Closed { BagFull }`) and writes them in ONE transaction:
  item moves with `from_character_id`, both gold deltas, audit rows sharing one
  `op_id`. Committed → both get `InventoryChanged`, `Stats`,
  `Closed { Completed }`. Not written → `Closed { Failed }`. The trade happens
  entirely or not at all, also when one of the cores or the keeper dies.
* It is cancelled, with nothing changing hands, when either player cancels,
  disconnects, leaves, dies, changes map (portal), or the two are farther
  apart than `trade_break_range`. Items in an open offer cannot be moved,
  equipped, used, destroyed or sold (`ItemError::Busy` / `ShopError::Busy`).

## 15. Map transfer

Portals are entities (`EntityKind::Portal`). When a living player's position
is inside a portal the source core starts a transfer:

1. Freeze the character (no input, no damage, invisible to monsters),
   cancel its trade, wait until its operation queue is empty, save its state.
2. `WorldRegistry.TransferCharacter` (see `proto/world.proto` for the exact
   outcomes). World, under the account lock: verify ownership, find a live
   core for the target map, then in one transaction set owner, epoch + 1,
   `map_id` and position; then `AdmitCharacter` on the destination.
3. `moved`: the source unloads without saving (it is fenced out anyway) and
   sends `Transferred` on the gateway link. The gateway attaches the same
   client session to the destination core, which sends `EnteredWorld` for
   the new map. The client connection is never closed.
4. Not moved and still owner: unfreeze; the player gets no message and can
   walk out and in again. (The core retries at most once every 3 seconds
   while the player stands in the portal.)
5. Destination refused after ownership moved: world restores the source map
   and position, unowned. The source sends `Dropped(TRANSFER_FAILED)`; the
   client gets `LeftWorld { TransferFailed }` and re-enters normally.
6. The call fails without an answer: the source reads its ownership from the
   database and acts as in 4 or 5.

At every instant the database names at most one owner; a core killed at any
step leaves the character on exactly one map (the source until the
transaction commits, the destination after), unowned or owned by a core that
will be evicted on the next `EnterWorld`. Items and gold are never touched by
a transfer.

The destination admits the character at the target position (moved to the
nearest free spot if needed). Cooldowns do not carry over.

## 16. Social stream and the two edge services

* The client opens a second bidirectional stream after `HelloOk`. Frames are
  `protocol::SocialRequest` / `SocialEvent`, limit `MAX_SOCIAL_FRAME`,
  rate limit 10 per second (burst 20). Violations are handled like on the
  gameplay stream.
* The gateway keeps one `ChatLink` stream to chat and one `SocialLink` stream
  to social (`proto/edge.proto`): `Online` when a character enters the world
  or changes map, `Offline` when it leaves, and `ClientRequest` carrying the
  postcard bytes. `SocialRequest::Chat` goes to chat, everything else to
  social. Requests while not in the world, or while the target service's
  link is down, are answered by the gateway itself (`NotInWorld`,
  `Unavailable`). Events come back as `ToClient`.
* The gateway learns the character's name from `EnterWorldReply` and its map
  from `EnterWorldReply` / `Transferred`.

### Social service

Owns `friends`, `ignores`, `parties`, `party_members`, `guilds`,
`guild_members`; reads `characters (id, name)` to resolve names. Presence
(who is online, on which map) comes from the gateways' `Online`/`Offline`
and lives in memory.

* Friends and ignore lists are one-directional lists by character
  (`MAX_FRIENDS`, `MAX_IGNORES`). Friends see each other's presence only if
  listed; a friend coming online or going offline produces a `Notice`.
* Parties (persisted, max `MAX_PARTY_SIZE`): invite by name (target online,
  not in a party; if the target ignores the inviter the invitation is
  silently dropped, with no error, so ignoring cannot be detected), accept/decline, leave, kick
  (leader). The first invite creates the party when accepted. If the leader
  leaves, the longest-standing member leads; a party of one is dissolved.
  Invitations live in memory for 60 seconds.
* Guilds (persisted, max `MAX_GUILD_SIZE`): create (unique valid name, not
  in a guild), invite (leader; target online and guildless), accept/decline,
  leave, kick (leader). If the leader leaves, the longest-standing member
  leads; the last member leaving deletes the guild.
* Every change sends a fresh `SocialEvent::State` to each affected online
  character, and `PartyUpdate` / `ChatContextChanged` to watchers.
* All changes are transactions; database constraints guarantee one party
  and one guild per character.

### Chat service

Stateless apart from memory: online characters (from `Online`), and for each
its `ChatContext` from social (fetched when it comes online, refreshed on
`ChatContextChanged`, all refreshed after reconnecting to social).

* Channels: global (everyone online), map (same `map_id`), party, guild,
  whisper (online character by name).
* A recipient never receives messages from characters on its ignore list. A
  whisper to someone who ignores the sender answers `NoSuchPlayer`.
* Rate limit per character: 5 messages per 5 seconds, plus text rules
  (`protocol::is_valid_chat_text`). Refusals → `ChatRejected`.
* Chat fails closed. A party, guild or whisper message is delivered only on
  group and ignore data that chat has read from social and that is certain
  to be current: no reported change is still unread, and chat is receiving
  change reports from social. Otherwise the message waits briefly (about 4 s
  at most) and is then refused with `Unavailable`. While social is
  unreachable, party, guild and whisper chat are therefore refused, because
  a kick or an ignore could go unseen. Global and map chat continue with the
  last known ignore lists; a player whose ignore list is unknown, or known
  to have changed but unreadable, receives only their own messages.
* Nothing is stored.

## 17. Database additions

| Table | Written by | Notes |
|---|---|---|
| `characters` (`level`, `xp`, `mana`) | owning core | simulation state, fenced |
| `characters.gold`, `gold_audit` | keeper | transactions only; append-only audit |
| `items.quantity`, new `item_audit` columns | keeper | |
| `characters.map_id`, position | owning core; **world during a transfer** | world writes them in the same transaction as the ownership change |
| `friends`, `ignores`, `parties`, `party_members`, `guilds`, `guild_members` | social | |

Views that must always be empty: `item_audit_mismatches`,
`item_audit_chain_breaks`, `gold_audit_mismatches`,
`gold_audit_unbalanced_trades`.

## 18. Configuration additions

| Variable | Used by | Default |
|---|---|---|
| `SOCIAL_GRPC_ADDR` | social | `0.0.0.0:50055` |
| `CHAT_GRPC_ADDR` | chat | `0.0.0.0:50056` |
| `SOCIAL_GRPC_URL` | gateway, chat, core | `http://127.0.0.1:50055` |
| `CHAT_GRPC_URL` | gateway | `http://127.0.0.1:50056` |
| `DATABASE_URL` | social, keeper | required |
| `KEEPER_GRPC_ADDR` | keeper | `0.0.0.0:50057` |
| `KEEPER_GRPC_URL` | core | `http://127.0.0.1:50057` |
| `KEEPER_WINDOW_MS`, `KEEPER_MAX_BATCH` | keeper | `20`, `500` |

In Compose: `core-a0` to `core-a8`, one for each area of `world`, `social`,
`chat`. New characters start on `world.start_map` (`world`).

## 19. Client and bots additions

* Engine: skeletal animation, shadows, instancing, sound (kira). Client:
  animated characters with visible weapons, and UI for skills and mana,
  experience and level, gold, equipment slots, potions, shop, trade window,
  chat with channels, friends/ignore, party, guild, and portals.
* Bots: trading, chat, party, shop and map-change scenarios; trade
  interrupted at each stage; a core killed at each stage of a transfer; item
  and gold totals checked against the audit views; chat or social killed
  during combat; 200 bots for ten minutes.

## 20. Leaving the world (protocol 3)

Nobody leaves the world at once.

* **Requested logout.** `LeaveWorld` (or `GameRequest::Logout`) reaches the
  core as the game request `Logout`. In combat (the character hit something
  or was hit within `[logout] combat_seconds`) the answer is
  `LogoutEvent::InCombat`. Otherwise the core answers `Started { seconds }`
  and counts down `[logout] seconds` (5). Being hit or hitting something
  cancels the countdown (`Cancelled { Combat }`), as do `CancelLogout` and a
  portal. When it runs out the core saves and releases the character and
  sends `Dropped LOGGED_OUT`; the gateway sends `LeftWorld { Requested }`.
  The gateway never detaches a character for `LeaveWorld` itself.
* **Lost connection** (closed client, network gone, gateway gone). The
  gateway sends `Detach` as before. The core keeps the character in the
  world for the full logout time, combat or not; it stands still, can be
  attacked and can die. Then it is saved and released. Its open trade is
  cancelled at the moment of the `Detach`.
* **Coming back early.** A new login for the same character during that
  time evicts it as any double login does (saved and unloaded at once) and
  the player enters again at the same place with the same health and
  timers, so nothing is escaped.
* **Shutdown, eviction, transfer** are unchanged: saved at once.
* `LOGOUT_SECONDS` on a core overrides the data file; the test backend sets
  1 so that checks do not wait.

## 21. Terrain

A map file may have a `terrain` (format: [maps.md](maps.md)); the heights of the
ground are then in the 16-bit grey PNG `data/maps/<key>.height.png`. Without it the ground is flat at height 0, exactly as before.

* **One implementation.** `gamedata::Heightfield` answers `height_at`,
  `normal_at` and `slope_at`; `CollisionWorld::new(&map)` uses it by itself.
  Core, bots and client read the same file. The code uses only `+ - * /`,
  `sqrt` and rounding, so that the answers are the same on every platform.
  Pixels lie on the corners: pixel (i, j) is at
  min + (i, j) / (size - 1) x (max - min), its height is
  low + value / 65535 x (high - low), and between four
  pixels the height is bilinear.
* **Movement stays two-dimensional.** Positions change in x and z; y is always
  the height of the ground there, also in the `position` of every message.
  No jumping, falling or flying. Slopes do not change the speed, which counts
  along the ground plane.
* **Where one can walk** is decided for each cell between four pixels: not if
  the ground is anywhere in it steeper than `max_slope_degrees` (40), or more
  than `wading_depth` (0.5 m) below the map's `water`. Such cells are
  solids of the collision world like obstacles, for everyone who uses it:
  players and monsters slide along them, and path finding goes around them. A
  character keeps its radius away from them. Inner corners of their outline
  are filled with half a cell, so that diagonal edges do not catch.
* **Ranges** (attacks, skills, aggro, leash, view distance, loot, shop, trade,
  portals, shared experience) are measured in the ground plane, without the
  height. There are no line-of-sight rules.
* **Saved positions**: the saved height is ignored. A place that cannot be
  walked on any more is left for the nearest one that can, up to 10 m away,
  and otherwise for the map's spawn. The same goes for a place from which one
  cannot walk to the spawn (`collision::path::Region`, computed once when the
  map starts): nobody comes back inside a new building or behind a wall.
* **Obstacles** follow from the things of the map: the `solid` boxes and circles
  of their components, moved, turned and scaled with them, and the `walls` of
  the map that belong to no thing.
* **Turned boxes**: a box may have a `yaw` in degrees around the
  vertical axis (+z turns towards +x). `gamedata` computes its
  sine and cosine without the platform's functions, for the same reason.
* **Maps are files of their own** ([maps.md](maps.md)): `data/maps/<key>.map` holds
  everything that stands on a map, `data/maps/components/**/*.component` what each
  kind of thing is (found by the id in the file, decision 24), `<key>.height.png`, `.ground.png` and `.surface.png` the
  ground, `<key>.ways` the ways of the townsfolk. Core, bots, client and tools
  read the same files with the same loader (`gamedata::map`). The height map is
  the ground for feet, with the decks of the bridges and the pier; it goes on
  into the sea, where the wading depth stops players. `water` is the sea's: the
  stream and the pond lie higher, are at most 0.5 m deep and can be waded
  through. `scripts\mmo.ps1 maps` (`tools/maptool`) checks all maps together and
  finds the ways again where they are out of date.
* A map does not load if its spawn, a portal, an arrival point, an NPC or the
  centre of a spawner lies on ground that cannot be walked on.

## 22. World time and townsfolk (protocol 4)

### World time

World time is the server's wall clock in seconds since 1970. A core notes it
at tick 0 and tells every entering player (`EnteredWorld::
world_time_at_tick_zero`); from then on world time is counted in ticks, on
both sides. Nothing else about time or weather is sent.

The crate `worldclock` (no networking, no database, no engine) turns world
time into what everybody must agree on:

- the hour of the day: a day lasts `[world] day_minutes` of data/game.toml,
  and world time 0 is midnight;
- the weather on a map: which state (clear, rain, thunderstorm ...) holds at
  a time, a pure function of a word of the map (`look.weather`) and world time. The client's
  picture of it (clouds, fronts, lightning) stays in the client and is built
  on the same function.

The client shows this hour by default. Its other choices of a time of day
are for looking at things and change nothing but the own picture.

### Townsfolk

People (and animals) who live on a map are in its file: places to be
(`spots`), and for each of `people` a name, a role, a home door, a day
(from which hour they are at which spot doing what), and where they go in rain
and in a storm at night. The ways between their spots, as lines of
points, are in data/maps/<map>.ways, a file that is only ever written by
`scripts\mmo.ps1 maps`. They are smooth lines
(`collision::ways`): straight where there is room, arcs at corners
with turns of at most 20 degrees from point to point, at a comfortable
distance from walls where possible, and never through water, although
players may wade. One line serves both directions. The server walks along them
and leaves them only to let others pass.

The core that hosts the map runs them in the simulation tick: each person is
at the spot their day names for the current hour, or on the way there at
walking pace. Rain and storms send them to their shelter. At home they are
not in the world: they despawn at their door and spawn there again. The same
holds for whoever does `inside` at a spot (school, tavern, barn): they
despawn at its step and spawn there again, and clients are never told the
activity `inside`. Nothing
about them is saved; after a restart each is put where the hour says.

**Meeting each other.** Two townsfolk who walk never come closer than 0.5 m:
a step that would do so is not taken. So that this is rarely needed, all who
walk decide five times a second, in the order of the file, how far beside
their line and how fast they go on, looking 4 s ahead along everybody's
lines. Oncoming people both keep to the right, faster ones overtake on the
left, and where there is no free, dry ground beside the line they wait.
Whoever is held up squeezes past people who stand there, and after 15 s walks
through, so nobody is stuck for good. There is no path search, and everything
follows from the clock and the files. Clients only see the resulting
movement. For this the map also names the stream and the pond
(`waters`: a line with half widths) and the dry decks over them
(`bridges`: `min`, `max`); the sea is known from the map's `water`.

To clients a person is an entity of kind `Townsperson { person, doing }`
that moves like any other (`MoveUpdate`), subject to the area of interest;
`GameEvent::Doing` tells a change of activity. They cannot be attacked,
traded with or bought from, and they do not block anybody. Merchants stay
what they were (`Npc`, at a fixed place).

The client decides how a person looks and which animation shows an activity.

The loader (`gamedata::People`) refuses an unknown spot, a missing or stale way,
and a way over ground that cannot be walked:

- `spots`: `id`, `key`, `name`; where it is: either `of` and `mark`, a marked place of
  a thing, with which the spot moves, or free `places` (list of [x, z], one for
  each who fits there, not always walkable: a bench); `yaw` (0 looks along +z,
  90 along +x); `pose` ("ground" or "seat"); `roof`; `doing` (what one does
  there when the day does not say). Its step (walkable, where all ways to the
  spot begin and end) is worked out with the ways.
- `people`: `id`, `key`, `name`, `role`; `kind` ("person", "child", "cat");
  `home` (the door mark of a house, or [x, z]; without one they never leave the
  map); `rain`, `storm_at_night` (a spot or "home"; without it they do not
  care); `carries`; `round` (spots they go round again and again from when
  the day has them at the first until it has them at one outside);
  `day = [{ from, spot, doing }]` by ascending hour, the last going on past
  midnight. The ways in the `.ways` file are also walked backwards.

Ways exist between consecutive entries of a day and of a round, from each
spot of a round to where the day goes on, and between every place of the day
(and home) and both shelters. Who is late or is caught by the weather takes
the shortest way along their own routes, through other spots if needed, and
skips what they missed (docs/core-behaviour.md, "Townsfolk").

In rain or a night storm, whoever the day has at home, inside or under a roof stays
there; only the others go to their shelter.

Whether it rains for the townsfolk is `worldclock`'s `is_raining`, which
allows for the minutes a front needs to arrive in the client's picture.

## 23. Numbers identify everything (protocol 5)

Decision 21. Every thing has a permanent number (`id`, 16 bits, never 0) and
a text key: items, monsters, NPCs, skills, maps, townsfolk, their spots and
activities. The types are in `crates/ids` (`ItemId`, `MonsterId`, `NpcId`,
`SkillId`, `MapId`, `PersonId`, `ActivityId`, `SpotId`), on which `protocol`,
`gamedata` and `rules` depend.

* **Network, database and state use the number.** Protocol version 5 and the
  gRPC messages carry ids only; migration `0003_numeric_ids.sql` turned
  `items.template_key`, `item_audit.template_key` and `characters.map_key`
  into `template_id` and `map_id`. A client that sends an id that does not
  exist is refused; a client that receives one shows a placeholder.
* **The key appears only in data files, tools and logs.** Each thing is one
  data holder in `gamedata` with id, key, display name and its values
  (balancing), found by id directly. Data files refer to each other by key;
  the loader resolves that once and refuses a missing id, 0, a duplicate id
  or key, a retired id and an unknown reference, naming file and entry.
* **Numbers are never reused.** The id is written in the data file. The
  number of a deleted thing goes into `data/retired.toml` (things, spots and
  townsfolk of a map: into `retired` of the map file).
* **Activities** are listed in `data/activities.toml`; `data/game.toml` names
  the ones that mean walking and being indoors.
* **Still by key, on purpose:** input from people (`.mmo` scripts, bot
  scenarios, `CORE_MAPS`), what lies in the files of a map refers to each
  other, and the seed of the townsfolk's pauses. The seeds of the weather and of
  the plants are in the `look` of the map file, so that renaming a map changes
  nothing of its picture.

## 24. Stories: conversations and quests (protocol 6)

`docs/story-graphs.md` is the contract. In short:

* `crates/story` (pure, like `rules`) holds the file format, the checks,
  the compiled form, the interpreter and the quest bookkeeping. `gamedata`
  loads `data/stories/*.json` and refuses to start with a faulty story.
  `scripts\mmo.ps1 stories` checks them without a server.
* The core runs conversations and counts objectives. Quests and story
  variables belong to the character like XP and are written only by the
  core that owns it (migration `0004_stories.sql`: `character_quests`,
  `character_story_vars`, `characters.progress_rev`; decision 23).
* Protocol 6 adds `Talk`, `TalkContinue`, `TalkChoose`, `TalkLeave` and the
  events `TalkLine`, `TalkOptions`, `TalkEnded`, `Quest`, `Notice`. Lines
  are sent as text; quest names and stage texts are read by the client from
  its own copy of the stories.
* The editor's workspace "Stories" draws, checks and plays them
  (`editor/src/stories`).

# Area cores (a test)

One map, `world`, is cut into 3 x 3 areas (`gamedata::areas::AreaGrid`), and
nine core processes run one area each (`CORE_AREA`). Without `CORE_AREA` a core
runs whole maps as described above.

* **Who gets a character:** world looks at the saved position. A character on a
  map that no core runs enters `world` at its spawn.
* **Borders:** every core opens a line to every other one (`BorderLink` in
  `proto/core.proto`); world tells them the addresses. The simulation never
  waits for a line.
* **Overlap zone:** a player keeps its core up to 20 m inside the next area, and
  up to 60 m while it fights (it dealt or took damage within 5 s, or a monster
  is after it); for 3 s after a handover there is no other unless it is farther
  out than 60 m. The depths are in `gamedata::areas`. Copies reach the view
  distance and 10 m farther than the 60 m, so whoever is kept sees everything.
* **Crossing:** the old core asks world to move the ownership
  (`HandOverCharacter`, fenced by the epoch like every write), sends the state
  over the border and tells the gateway (`HandedOver`), which attaches the
  session to the new core. The client gets no `EnteredWorld`.
* **What crosses with a player:** also its conversation, its quests and offers, and
  whoever follows it. A person of the town who follows somebody is always on that
  player's core (`sim/townsfolk/abroad.rs`); afterwards the core they live on gets
  them back. It is told every second that they are still away, and after 5 s
  without a word puts them back into their day. A talker on another core is
  announced to the core of the one spoken to (`Message::Speaks`), so that they
  stop. Offers to join a quest go to the cores of the party members nearby
  (`Message::Offer`).
* **Items, gold and trades** are the keeper's, so nothing has to be written before
  a player is handed over, and trades go on. A drop stays with its core: whoever
  picks it up from another one asks that core (`Message::PickUp`), which asks the
  keeper.
* **Clock:** all cores count ticks from one moment, kept in `world_clock`.
* **F6** in the client shows the borders and which core owns whom.
