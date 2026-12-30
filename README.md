# claude-mmo

A small 3D MMORPG in Rust, written by Claude: a custom client engine and a
service-based backend. Two maps (a safe harbour town and a hunting field) on
two map servers, quests and conversations, townsfolk with a daily round, day
and night, weather, skills, levels, gold, a shop, trading, chat, friends,
parties and guilds. Its editor makes the maps, the stories and the interface.

![Stonebridge, the harbour town, from above on a fair morning](docs/screenshots/town.png)

## What is going on here

This repository is an experiment: how far do AI coding agents get when they
are asked for a whole online game, and nobody writes or reviews the code by
hand?

- **Every line was written by Claude** (Claude Code). The owner of the project
  describes what the game should be, plays the result and says what is wrong,
  and does not read the code.
- **Several agents work in parallel.** A lead agent wrote the architecture and
  the contracts between the parts (wire protocol, gRPC definitions, database
  schema), gave each agent its own directories, and merges their work. The
  rules they work by are in [docs/agent-guide.md](docs/agent-guide.md) and
  [CLAUDE.md](CLAUDE.md).
- **Tests take the place of code review.** Headless bots play the game against
  a real backend: they kill services in the middle of a fight, break off
  trades and map changes at every stage, send hostile input, and afterwards
  compare every item and all gold with the audit tables. A proof with Kani
  shows that a trade cannot complete without both confirmations.
- **Almost nothing is downloaded.** The engine is written for this game on
  `wgpu` (no game engine). Models and textures are built by Python scripts in
  Blender ([tools/blender](tools/blender/README.md)). Some sounds are generated
  by a tool; those of the sea, the weather and the town are recordings in the
  public domain ([where they come from](assets/sounds/CREDITS.md)).
- **It is young.** The first commit is from 22 December 2026; the history
  shows the order in which it grew. It is about 260,000 lines of Rust.

Design: [docs/architecture.md](docs/architecture.md). Choices made along the
way, with reasons: [docs/decisions.md](docs/decisions.md). What the agents
learned while working: [docs/notes](docs/notes/README.md).

## Screenshots

All of them are taken by the game and its editor themselves, without a person
at the keyboard, and are shown as they were saved.

### The town

Stonebridge is a harbour town whose people have homes, work and a daily round.

![The stream between gardens and houses, with a footbridge](docs/screenshots/town-stream.png)

| ![The market square at noon, with the fountain and the market hall](docs/screenshots/town-market.png) | ![Guests on the benches before the tavern, by lamplight](docs/screenshots/town-evening.png) |
|---|---|

### The weather

The weather follows from the server's clock, so everybody on a map sees the
same. It changes in fronts: clouds come up on the horizon, the wind rises, it
gets dark, and then the first drops fall. Afterwards the ground dries last.

| ![The town in mist](docs/screenshots/weather-mist.png) | ![The town in heavy rain, with lights in the windows](docs/screenshots/weather-rain.png) |
|---|---|
| ![Rain on the wet cobbles of the market square](docs/screenshots/weather-market.png) | ![Lightning over the harbour at dusk](docs/screenshots/weather-storm.png) |

### The water

Waves run to the beach, break where it gets shallow, and leave foam and wet
sand behind. They gather the sunlight into **caustics**, the moving net of
bright lines on the ground below. On the highest setting it is calculated
anew in every frame from two million rays, and the sea throws the same light
up onto hulls and piers. More: [crates/engine/WATER.md](crates/engine/WATER.md).

![Caustics: a net of sunlight on the sand below shallow water, between threads of foam](docs/screenshots/water-caustics.png)

| ![The beach with the pier, the crane and the lighthouse](docs/screenshots/water.png) | ![A boat at the pier, with lines of reflected sunlight on its hull](docs/screenshots/water-boat.png) |
|---|---|

### The effects

Spells are files in `assets/vfx`, made of layers of particles, surfaces and
light ([crates/vfx/VFX.md](crates/vfx/VFX.md)). They light up what is around
them.

| ![A spell of light cast on the market square at night](docs/screenshots/vfx-holy-wave.png) | ![A campfire on the beach at night, with the lighthouse behind](docs/screenshots/vfx-campfire.png) |
|---|---|

## The editor

`mmo-editor` is one window for everything in the game that is data: maps,
effects, the screens of the interface, and what people say and which quests
they give.

```powershell
cargo run -p editor
```

**Maps** are drawn with the same code as the game. Things are dragged in from
the list below, moved, turned and sized, and the ground is shaped and painted.

![The editor with the map of the town, the fountain selected](docs/screenshots/editor-map.png)

**Effects** play on a timeline that shows every layer. Their colours and sizes
can be tried out on the right and saved as a variant.

![The editor with the holy wave spell on its timeline](docs/screenshots/editor-effects.png)

**Stories** are drawn as boxes with lines between them: who is spoken to, what
is said, which answers there are and what a quest asks for. Here the baker asks
for help, and the first answer starts the quest. A story can be tried out right
in the editor, and mistakes are listed while one writes.

![The editor with the quest "Flour for the baker": a conversation, its answers and the first stage](docs/screenshots/editor-story.png)

**The interface** is data, not code: `assets/ui/hud.json` is a tree of named
elements, each placed from an anchor so that it holds in every window shape.
A running game reads the file again when it is saved. Every element has a
reference such as `hud/own/health`, which is also how a person tells an agent
what to change. The dashed boxes are parts the game still draws itself.

![The editor with the health bar of the game screen selected](docs/screenshots/editor.png)

More: [editor/README.md](editor/README.md).

## How it is built

```
 client ── HTTPS ──▶ login
   │
   └──── QUIC ─────▶ gateway ──▶ world   (characters, which core owns which map)
                        │
                        ├──────▶ core-a0 ... core-a8   (the simulation, 20 times a second)
                        │            └──▶ keeper   (items, gold, trades: the only one that writes them)
                        └──────▶ social, chat
                                                   PostgreSQL behind all of them
```

- **Client:** its own engine (`crates/engine`: `wgpu`, `winit`, glTF models,
  live ambient light, cascaded shadows, a calculated sky with clouds, water,
  rain, grass, bloom, particles, sound) and the game on top (`client`), which
  predicts its own movement and is corrected by the server. Pictures and models
  are prepared once and kept in `.import/`, so the first start takes longer.
- **Editor:** it shares the code that draws maps, effects and the interface
  with the client, so what it shows is what the game shows.
- **Backend:** seven services that talk gRPC to each other. Each keeps running
  when another one is down: with chat or social gone the fight goes on, and
  when a map server dies its players return to character selection and can
  enter again once it is back.
- **Server authority:** the map servers decide everything. Items and gold
  change only inside database transactions, each with an audit row, and only one
  service writes them: the keeper, which the map servers ask.
- **One clock:** the hour of the day comes from the server. The weather follows
  from its clock and the map, so the server need not send it. A day of the
  world lasts an hour.
- **Content is data:** items, monsters, skills and shops are TOML files under
  `data/`; maps and stories are files there too, made with the editor.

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
database schema and starts everything: PostgreSQL, login, world, nine map
servers ("cores", `core-a0` to `core-a8`: each runs one square of 512 m of the
map, `core-a6` the one with the town), the keeper of items and gold, social, chat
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
| `scripts\mmo.ps1 dev-run` | faster development mode: only PostgreSQL in Docker, services run natively, the map `world` on nine cores (`core-a0` to `core-a8`) |
| `scripts\mmo.ps1 check` | quick check, about 3 minutes, no Docker: format, compile, lint, fast tests |
| `scripts\mmo.ps1 check-full` | full diagnostic on a separate test backend (under an hour); run it only on purpose |
| `scripts\mmo.ps1 maps` | check the maps, and find the ways of the townsfolk again where they changed |
| `scripts\mmo.ps1 stories` | check the conversations and quests |
| `scripts\mmo.ps1 release <name>` | pack and sign the next release for the launcher ([launcher/README.md](launcher/README.md)) |
| `scripts\mmo.ps1 try-release` | install that release on this PC with the launcher |
| `scripts\mmo.ps1 publish` | give it to the players |
| `scripts\mmo.ps1 server <what>` | set up, update and back up the server for players ([deploy/README.md](deploy/README.md)) |

Stopping never deletes data. The tests use their own backend (`mmo-test`,
other ports, its own database).

## Play

```powershell
scripts\mmo.ps1 play
```

or, from `cmd` or by double click, `play.cmd`. The program itself is
`target\release\mmo-client.exe` (run it from this folder). It fills the
screen; `--size 1280x720` starts it in a window.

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

You start in the town. It is safe: nothing can be attacked there. Marla, the
merchant on the market square, sells potions and basic equipment. A golden "!"
above somebody's head means that they have a quest for you; Osric the baker is
a good start. Walk out of the town gate to where the monsters are: the farther
from the gate, the worse they are.

| Key | Action |
|---|---|
| W A S D or arrows | move |
| right mouse drag, wheel | turn the camera, zoom |
| Tab | select the next monster |
| left click | select a player or monster; talk to somebody; pick up your loot |
| Esc | close what is open, then clear the target, then open the menu |
| F | attack on / off |
| 1 2 3 4 | Power Strike, Whirlwind, Fire Bolt, Mend (heals you) |
| 5, 6 | drink a health potion, a mana potion |
| E | pick up your nearest loot; talk to whoever is next to you; use a thing |
| I | inventory and equipment (weapon, head, chest, ring) |
| O | friends, party, guild |
| L | quests |
| N | map |
| Enter | chat |
| M | sound on / off |
| R | respawn when dead |
| H | help |
| F3, F4 | performance window, weather window |
| F6 | which core runs what: borders of the areas, owner of everybody |

- **Conversations:** E, Space or Enter go on, 1 to 9 choose an answer, Esc
  leaves.
- **Minimap:** top right, north is up, the white arrow is you. Red dots are
  monsters, blue ones players, green ones your party, gold ones merchants;
  rings are portals. Portals and people with something for a quest stay at the
  rim when they are farther away. The mouse wheel over it, or + and -, zooms;
  the mouse on a dot shows its name. N opens the whole map, with the same on it.
- **Quest goals on both maps:** light blue areas are where to go or to hunt; a
  blue arrow is a person, a thing to use, or the portal to the map where a quest
  goes on. People who are not in view are marked where their day has them at
  this hour.
- **Quests:** what to do next stands at the right edge of the screen. When
  somebody of your party begins a quest, you may be asked to join.
- **Menu:** options for graphics, sound and camera, and the ways out. Leaving
  takes five seconds and cannot begin during a fight.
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

All content is data: under `data\`, and models, sounds and effects under
`assets\`. After a change restart the backend
(`scripts\mmo.ps1 up`) and the clients; a mistake in a file is reported in
the core's log (`scripts\mmo.ps1 logs core-a6`) with the file and the reason.

Every thing has an `id`, the number by which the database and the network know
it, and a `key`, the name by which the data files refer to each other. For a new
one take the next number that is free in its kind (0 is not allowed); never
change the number of an existing one. When you delete something, add its number
to `data\retired.toml`, so that nothing else ever gets it (things, spots and
townsfolk of a map: to `retired` in the map file). The editor gives out the
numbers of what it makes by itself.

- **Item:** add an `[[item]]` block to `data\items.toml`. `kind` is `weapon`,
  `head`, `chest`, `ring`, `consumable` or `material`; the file's header lists the numbers each kind takes.
  `value` is the shop price. To make it drop, add it to a monster's loot; to
  sell it, add its key to `sells` in `data\npcs.toml`.
- **Monster:** add a `[[monster]]` block to `data\monsters.toml` with its
  numbers (health, attack, `xp`, `gold`, optionally `elite`, `scale`, `tint`)
  and `[[monster.loot]]` entries, put a model in `assets\models\` (a `.glb`,
  metres, Y up, feet at the origin, facing +Z; the scripts in `tools\blender`
  make the existing ones), and place it on a map with the editor ("Add").
- **Map:** "New map…" in the editor (the "+" of the Project panel) makes one to
  build on; add a portal to it and one leading to it from an existing map
  ([docs/maps.md](docs/maps.md)). `scripts\mmo.ps1 maps` checks the result.
  Then tell a core to host it: add another core with the key in `CORE_MAPS` to
  `compose.yaml` (comma separated for several). Every map, or every area of a
  map that is divided, must be hosted by exactly one core. A safe map forbids
  combat.
- **Conversation or quest:** a story in the editor, saved in `data\stories`
  ([docs/story-graphs.md](docs/story-graphs.md)). `scripts\mmo.ps1 stories`
  checks them all.
- **Effect:** a `.vfx` file in `assets\vfx`
  ([crates/vfx/VFX.md](crates/vfx/VFX.md)); the editor plays it.
- **Skill:** `data\skills.toml` (damage or heal, range, cooldown, mana cost,
  hotkey). The client has four skill buttons.
- **What townsfolk do:** `data\activities.toml`. The townsfolk themselves,
  their spots and their days are part of the map and are changed in the editor.
- **Shop or NPC:** `data\npcs.toml`, placed on a map with the editor.
- **Levels, gold, party sharing:** `data\game.toml`.

## Checks

```powershell
scripts\mmo.ps1 check
```

is the quick check: formatting, everything compiles, lint, the fast tests that
need no servers, and the maps. About 3 minutes.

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
crates/     what the programs share:
              engine, scenery, character, interface, vfx, assets    what is seen and heard
              gamedata, rules, story, collision, worldclock, ids    how the game works
              protocol, rpc, netclient, svc-common                  how the parts talk
              bundle, vfs, patch                                    the files packed for players, and updates
services/   login, gateway, world, core, keeper, social, chat
client/     the game client
launcher/   what players start: keeps the game up to date
editor/     the editor for maps, effects, stories and the screens of the interface
tools/      bots (checks), migrate, devcert, assetgen, maptool and storycheck (check maps and stories), release, blender (models)
data/       game rules, items, monsters, skills, npcs, maps, stories
assets/     models, sounds, effects, screens of the interface
docs/       architecture, decisions, maps, stories, notes and the guide for the agents
```
