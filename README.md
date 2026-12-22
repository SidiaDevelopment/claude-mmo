# MMO

A small 3D MMORPG in Rust: a custom client engine and a service-based backend.
This is the MVP (phase 1). Design: [docs/architecture.md](docs/architecture.md).
Choices made along the way: [docs/decisions.md](docs/decisions.md).

## What you need

- Windows 11 with Docker Desktop running
- Rust (the version is pinned in `rust-toolchain.toml`; `rustup` installs it by itself)
- Visual Studio Build Tools (C++), and `protoc` on the PATH

## Start the backend

```powershell
scripts\mmo.ps1 up
```

The first run creates `.env` with random secrets, creates the development
certificate in `certs\`, builds the images (several minutes), applies the
database schema and starts everything. Only the login service (TCP 8443) and
the gateway (UDP 4433) are reachable from outside Docker; PostgreSQL is
reachable from this computer only.

| Command | What it does |
|---|---|
| `scripts\mmo.ps1 up` | build and start |
| `scripts\mmo.ps1 down` | stop; all data is kept |
| `scripts\mmo.ps1 status` | state of every container |
| `scripts\mmo.ps1 logs [service]` | follow the logs |
| `scripts\mmo.ps1 backup` | save the database to `backups\` |
| `scripts\mmo.ps1 restore <file>` | load a backup (asks first) |
| `scripts\mmo.ps1 reset-db` | delete all game data (asks first, saves a backup) |
| `scripts\mmo.ps1 dev-run` | faster development mode: only PostgreSQL in Docker, services run natively |
| `scripts\mmo.ps1 check` | run every automated check on a separate test backend (about 20 minutes) |

Stopping never deletes data. The tests use their own backend (`mmo-test`,
other ports, its own database).

## Play

```powershell
scripts\mmo.ps1 play
```

Start it twice for two players. On the first screen type a user name and a
password (at least 8 characters) and press Register, then create a character.

| Key | Action |
|---|---|
| W A S D | move |
| right mouse drag, wheel | turn the camera, zoom |
| Tab | select the next monster |
| left click | select a player or monster; pick up your loot |
| Esc | close what is open, then clear the target |
| F | attack on / off |
| 1 | Power Strike |
| E | pick up your nearest loot |
| I | inventory (double click an item to equip or unequip) |
| R | respawn when dead |
| H | help |

**A second computer:** on the server run
`scripts\mmo.ps1 cert <server name or IP>`, set `PUBLIC_GATEWAY_ADDR=<that
name>:4433` in `.env`, run `scripts\mmo.ps1 up`, allow TCP 8443 and UDP 4433
in the firewall, copy `certs\ca.pem` to the other computer and start the
client there with `--login-url https://<that name>:8443 --ca ca.pem`.

The client can also play by itself from a script and save screenshots; see
[client/README.md](client/README.md).

## Adding content

All content is data under `data\`. After a change restart the backend
(`scripts\mmo.ps1 up`) and the clients; a mistake in a file is reported in
the core's log (`scripts\mmo.ps1 logs core-1`) with the file and the reason.

- **Item:** add an `[[item]]` block to `data\items.toml`. `key` is permanent
  (it is stored in the database). `kind = "weapon"` needs `attack`.
  To make it drop, add it to a monster's loot.
- **Monster:** add a `[[monster]]` block to `data\monsters.toml` with its
  numbers and `[[monster.loot]]` entries, put a model in `assets\models\`
  (glTF, metres, Y up, feet at the origin, facing +Z), and add a `[[spawner]]`
  for it to a map file.
- **Map:** copy `data\maps\meadow.toml` to `data\maps\<key>.toml`, change
  `key`, the size, obstacles and spawners. A map is hosted by the core whose
  `CORE_MAPS` setting in `compose.yaml` lists it. (Travelling between maps
  comes in phase 2; today characters start on `start_map` in
  `data\game.toml`.)
- **Skill:** `data\skills.toml`. The MVP client shows one skill button.

## Checks

```powershell
scripts\mmo.ps1 check
```

runs, against the test backend: the full game loop with a restart, reused
ticket, double login, hostile and malformed input, service restarts, the core
killed repeatedly while players loot, play under 100 ms latency and 2 % packet
loss, a 50-bot five-minute load test, and a comparison of every item with the
audit table. `cargo test --workspace` runs the unit, property and service
tests (most service tests need `DATABASE_URL` pointing at a scratch database
on the development PostgreSQL).

## Layout

```
crates/     protocol, rpc, gamedata, svc-common, rules, collision, engine, netclient
services/   login, gateway, world, core
client/     the game client
tools/      bots (checks), migrate, devcert, assetgen
data/       items, monsters, skills, maps
```
