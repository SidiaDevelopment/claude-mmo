# Architecture

This document describes the whole system (MVP and full version). Sections or
items marked **(phase 2)** are not built in the MVP and must not be stubbed.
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
             core (characters: simulation state, items, item_audit)
```

Each box is its own binary. PostgreSQL is the only infrastructure.

| Service | Role | Listens on | Talks to |
|---|---|---|---|
| `login` | register, log in, issue session tickets | HTTPS 8443 (public), gRPC 50051 | PostgreSQL |
| `gateway` | holds the client's QUIC connection, validates tickets, routes, limits | QUIC/UDP 4433 (public), gRPC 50054 (health only) | login, world, cores |
| `world` | characters, registry of cores and maps, placement, ownership, sessions | gRPC 50052 | PostgreSQL, cores |
| `core` | authoritative 20 Hz simulation of its maps | gRPC 50053 | PostgreSQL, world |
| `social` **(phase 2)** | friends, ignore, parties, guilds, presence | gRPC | PostgreSQL |
| `chat` **(phase 2)** | channels and rate limits | gRPC | social |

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
* `gateway` down: its clients are disconnected. Cores unload (save + release)
  the characters attached through a broken link after 5 seconds.
* PostgreSQL down: logins and world requests fail; cores keep simulating,
  item operations fail with `ItemError::Failed` / `ActionError::Busy` and
  character saves are retried.

## 2. Workspace layout and owners

```
crates/protocol     client <-> gateway wire types and codec          (lead)
crates/rpc          generated gRPC code from proto/                  (lead)
crates/gamedata     formats + loader for data/                       (lead)
crates/svc-common   logging, env config, internal secret, health     (lead)
crates/rules        item rules (and trade rules, phase 2). Pure: no I/O, no async,
                    no networking, no database.
crates/collision    movement + collision on parry, shared by core, client, bots
crates/engine       client engine. Knows nothing about this game.
crates/netclient    async client library: login HTTPS + QUIC session. Used by
                    the game client and the bots.
services/login, services/gateway, services/world, services/core
client              the game: states, prediction, UI, scripted mode
tools/bots          headless bots, scenarios, load test, network simulator,
                    integration tests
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
3. Pick the live core that hosts `characters.map_key`. None → `UNAVAILABLE`,
   and ownership is cleared (epoch + 1) if step 2 evicted.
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

**Fencing rule for cores.** Every transaction a core runs that writes a
character's state or items must first lock and check ownership:

```sql
SELECT 1 FROM characters
WHERE id = $character AND owner_core = $me AND owner_epoch = $epoch
FOR SHARE;            -- no row → roll back, unload the character
```

World's ownership update takes the row exclusively, so a transfer and an item
transaction can never interleave: either the item transaction commits before
the epoch changes, or it sees the new epoch and aborts.

Map transfers **(phase 2)** use the same steps: the source core saves and
unloads (evict), world moves ownership (epoch + 1) and updates `map_key` and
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
`game.world.view_distance`. Entering view → `Spawn`; leaving → `Despawn`.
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
* `PickUp` by the owner, in range, with a free bag slot → the core reserves
  the drop and the slot and submits one transaction: fencing check, `INSERT
  INTO items (... minted_from = drop_id)`, `INSERT INTO item_audit (mint)`.
  Only after the commit does the item appear in the in-memory inventory and
  the drop disappear. On failure the drop becomes available again. The
  `UNIQUE (minted_from)` constraint guarantees one drop can never become two
  items, even if a commit succeeded but its result was lost.
* Every item operation (`MoveInBag`, `Equip`, `Unequip`, `Destroy`) is first
  validated by the `rules` crate against the in-memory inventory, producing
  a list of changes; the core writes those changes and matching audit rows
  in one transaction (with the fencing check), and applies them in memory
  only after the commit. Operations of one character run strictly one at a
  time, in order; a bounded queue holds the rest (`ItemError::Busy` beyond
  it). The inventory in memory therefore always equals the committed rows.
* A core that is killed at any moment leaves the database consistent: each
  transaction either happened completely (item row + audit row) or not at all.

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
| `characters` (`map_key`, position, `yaw`, `hp`, `saved_at`) | owning core | fenced by `owner_epoch` |
| `items`, `item_audit` | owning core | one transaction per operation; `item_audit` is append-only |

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
