# MMO

A small 3D MMORPG in Rust: a custom client engine and a service-based backend.
Two maps (a safe town and a hunting field) on two map servers, skills,
levels, gold, a shop, trading, chat, friends, parties and guilds. Design: [docs/architecture.md](docs/architecture.md).
Choices made along the way: [docs/decisions.md](docs/decisions.md).

## What you need

- Windows 11 with Docker Desktop running
- Rust (the version is pinned in `rust-toolchain.toml`; `rustup` installs it by itself)
- Visual Studio Build Tools (C++), and `protoc` on the PATH

## Start the backend

```powershell
scripts\mmo.ps1 up
```

If Windows refuses to run the script ("running scripts is disabled"), use
`mmo up` instead of `scripts\mmo.ps1 up`, from `cmd` or PowerShell in this
folder. `mmo.cmd` runs the same script and takes the same commands.

The first run creates `.env` with random secrets, creates the development
certificate in `certs\`, builds the images (several minutes), applies the
database schema and starts everything: PostgreSQL, login, world, two map
servers ("cores": `core-1` hosts the town, `core-2` the meadow), social, chat
and the gateway. Only the login service (TCP 8443) and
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
| `scripts\mmo.ps1 check` | quick check, about 3 minutes, no Docker: format, compile, lint, fast tests |
| `scripts\mmo.ps1 check-full` | full diagnostic on a separate test backend (about 30 minutes); run it only on purpose |

Stopping never deletes data. The tests use their own backend (`mmo-test`,
other ports, its own database).

## Play

```powershell
scripts\mmo.ps1 play
```

or, from `cmd` or by double click, `play.cmd`. The program itself is
`target\release\mmo-client.exe` (run it from this folder).

To skip typing the login, save it in a file and pass it:

```powershell
mmo play --account accounts\sidia.json
```

The file is JSON: `{"user": "...", "password": "...", "character": "..."}`
(`character` is optional and enters the world directly). Copy
`accounts\example.json`. Everything else in `accounts\` is ignored by git,
because these files hold a password; keep them to test accounts.

Start it twice for two players. On the first screen type a user name and a
password (at least 8 characters) and press Register, then create a character.

You start in the town. It is safe: nothing can be attacked there. The
merchant sells potions and basic equipment. Walk into the portal at
the edge of town to reach the meadow, where the monsters are.

| Key | Action |
|---|---|
| W A S D | move |
| right mouse drag, wheel | turn the camera, zoom |
| Tab | select the next monster |
| left click | select a player or monster; pick up your loot |
| Esc | close what is open, then clear the target |
| F | attack on / off |
| 1 2 3 4 | Power Strike, Whirlwind, Fire Bolt, Mend (heals you) |
| 5, 6 | drink a health potion, a mana potion |
| E | pick up your nearest loot; next to the merchant: open the shop |
| I | inventory and equipment (weapon, head, chest, ring) |
| O | friends, party, guild |
| Enter | chat |
| M | sound on / off |
| R | respawn when dead |
| H | help |

- **Chat:** a line goes to the channel shown; start it with `/a` (everyone),
  `/m` (this map), `/p` (party), `/g` (guild), `/w NAME` (whisper) or `/r`
  (answer the last whisper).
- **Another player:** click them. The frame at the top has Trade, Whisper,
  Party and Guild.
- **Trade:** both put items and gold into the window and both press Confirm.
  Changing anything removes both confirmations. Nothing changes hands until
  both have confirmed the same offer. Walking through a portal, dying or
  disconnecting cancels it.
- **Party:** up to five. Experience from a kill is shared between members
  near the kill.
- **Levels:** up to 10. Monsters give experience and gold; the Alpha Wolf is
  the elite.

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
  (it is stored in the database). `kind` is `weapon`, `head`, `chest`, `ring`
  or `consumable`; the file's header lists the numbers each kind takes.
  `value` is the shop price. To make it drop, add it to a monster's loot; to
  sell it, add its key to `sells` in `data\npcs.toml`.
- **Monster:** add a `[[monster]]` block to `data\monsters.toml` with its
  numbers (health, attack, `xp`, `gold`, optionally `elite`, `scale`, `tint`)
  and `[[monster.loot]]` entries, put a model in `assets\models\` (glTF,
  metres, Y up, feet at the origin, facing +Z; `tools\assetgen` makes the
  existing ones), and add a `[[spawner]]` for it to a map file.
- **Map:** copy `data\maps\meadow.toml` to `data\maps\<key>.toml`, change
  `key`, the size, obstacles and spawners, and add a `[[portal]]` to it and
  one leading to it from an existing map. Then tell a core to host it: add
  the key to `CORE_MAPS` of `core-1` or `core-2` in `compose.yaml`
  (comma separated), or copy the `core-2` block as `core-3`. Every map must
  be hosted by exactly one core. `safe = true` forbids combat.
- **Skill:** `data\skills.toml` (damage or heal, range, cooldown, mana cost,
  hotkey). The client has four skill buttons.
- **Shop or NPC:** `data\npcs.toml`, placed with `[[npc]]` in a map file.
- **Levels, gold, party sharing:** `data\game.toml`.

## Checks

```powershell
scripts\mmo.ps1 check
```

is the quick check: formatting, everything compiles, lint, and the tests that
need no servers. About 3 minutes.

```powershell
scripts\mmo.ps1 check-full
```

runs, against the test backend: the full game loop with a restart; reused
ticket; double login; hostile and malformed input; service restarts; the core
killed repeatedly while players loot; trades broken off at every stage; map
changes broken off at every stage; chat and social (who receives what, shared
experience); chat and social killed during combat; play under 100 ms latency
and 2 % packet loss; a 200-bot ten-minute load test on both cores; and a
comparison of every item and all gold with the audit tables.

`crates\rules\kani\run.ps1` proves with Kani, in a Linux container, that a
trade cannot complete without both current confirmations.

`cargo test --workspace` runs the unit, property and service
tests (most service tests need `DATABASE_URL` pointing at a scratch database
on the development PostgreSQL).

## Layout

```
crates/     protocol, rpc, gamedata, svc-common, rules, collision, engine, netclient
services/   login, gateway, world, core, social, chat
client/     the game client
tools/      bots (checks), migrate, devcert, assetgen
data/       game rules, items, monsters, skills, npcs, maps
```
