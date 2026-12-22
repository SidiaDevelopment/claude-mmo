# Game client

`mmo-client` is the playable client. It shows what the server says and sends
only what the player wants to do.

```
cargo run -p client --bin mmo-client
```

`--help` lists all options. The important ones:

| Option | Default |
|---|---|
| `--login-url URL` | `https://localhost:8443` |
| `--ca FILE` | `certs/ca.pem`, looked for in the working directory, next to the program and up to three folders above it |
| `--gateway HOST:PORT` | the address the login server names; set it to go through `bots netsim` |
| `--data DIR`, `--assets DIR` | `data`, `assets`, found like the CA file |
| `--size WxH` | `1280x720` |
| `--position X,Y`, `--title TEXT` | chosen by Windows, `MMO` |
| `--script FILE` | play a script instead of a person |
| `--var NAME=VALUE` | set a script variable; can be repeated |

`RUST_LOG=warn,mmo_client=debug` prints more about what happens.

## Controls

| Key | Action |
|---|---|
| W A S D or arrows | move, relative to the camera |
| right mouse drag, wheel | turn the camera, zoom |
| Tab | select the next monster, nearest first |
| left click | select a player or monster; pick up your own loot |
| Esc | close what is open, then clear the target |
| F | attack on / off |
| 1 | use the skill |
| E | pick up your nearest loot |
| I | inventory |
| H | show / hide the help |
| R | respawn when dead |

Inventory: drag an item, or click it and then a slot, to move it. Double click
or right click equips or unequips. Destroying asks first.

## Where things are

| Module | Contents |
|---|---|
| `main.rs` | options, start, exit code |
| `client.rs` | screens; connects network, game, view and UI; `Client::perform` carries out every action |
| `net.rs` | login and connection steps, polled |
| `controls.rs` | keyboard and mouse, real or injected by a script |
| `text.rs` | all error texts |
| `game/` | game state without drawing: `World` (server events in, requests out), prediction, interpolation, targeting, inventory, skills, effects, log |
| `view/` | camera, scenery, characters, name plates, clicking |
| `ui/` | one module per panel; panels produce `Action`s |
| `script/` | scripted mode |

A new panel is a module in `ui/` plus an `Action`; a new server message is a
branch in `World::on_event`.

## Scripts

```
mmo-client --script client/scripts/walk.mmo --var user=Alice
```

The exit code is 0 only if every step worked. Otherwise the first failed step
is printed with its line, the reason, and what was on the screen. The window
does not take the focus. Scripts need a running backend.

One step per line; `#` starts a comment. `${name}` is replaced by a variable.
Words in `[ ]` may be left out. Positions are map metres, angles degrees.

### Settings

| Line | Meaning |
|---|---|
| `set NAME VALUE` | gives a variable a value unless `--var` did |
| `timeout SECONDS` | limit for each following step (20 at the start) |
| `overall_timeout SECONDS` | limit for the whole script (300) |

### Steps

| Step | Done when |
|---|---|
| `login USER PASSWORD` | at character selection; creates the account if it does not exist |
| `try_login USER PASSWORD` | the server has answered, whatever the answer |
| `logout` | at once |
| `character NAME` | the character is selected; creates it if there is none |
| `enter`, `leave` | in the world, back at character selection |
| `wait SECONDS` | the time is over |
| `wait_until CONDITION` | the condition holds |
| `expect CONDITION` | at once; fails if the condition does not hold |
| `repeat_until CONDITION` ... `end` | repeats the steps between; checks before each round |
| `walk_to X Z` | there; finds its way around obstacles |
| `walk_to_monster [KEY] [DISTANCE]` | that close to the nearest monster (1.8) |
| `walk_to_player NAME [DISTANCE]` | that close to the player (2) |
| `hold KEYS SECONDS` | keys such as `w` or `w,d` were held that long |
| `press KEY` | pressed: `w a s d f e i h r 1 tab esc` |
| `camera YAW [PITCH [DISTANCE]]` | set; yaw 0 looks along +Z, 90 along +X |
| `camera_behind` | the camera is behind the character |
| `drag RIGHT DOWN`, `scroll STEPS` | the camera was turned / zoomed as with the mouse |
| `target nearest [KEY]`, `target tab`, `target player NAME`, `target clear` | selected |
| `click nearest [KEY]`, `click player NAME` | a click on the body selected them; turns the camera if they are out of sight |
| `click loot` | walked there and picked it up with a click |
| `click ground` | clicked where nobody is |
| `attack`, `stop_attack` | asked the server; `attack` takes the nearest monster if there is no target |
| `skill` | the server has shown the skill being used on the target |
| `kill [KEY]` | a monster is dead: finds one, walks, attacks, uses the skill; respawns after dying and goes on |
| `pickup` | walked to the nearest own drop and got the item |
| `pickup_all` | no own drops are left in view |
| `inventory open`, `inventory close`, `help open`, `help close` | at once |
| `equip TEMPLATE`, `unequip` | the server has done it |
| `move_item TEMPLATE SLOT`, `destroy TEMPLATE` | the server has done it |
| `respawn` | alive |
| `screenshot FILE` | the PNG is written |
| `exit` | ends the script successfully; so does the last line |

`TEMPLATE` is a key of `data/items.toml` or `any_weapon`.

### Conditions

`in_world`, `at_login`, `at_characters`, `player NAME [DISTANCE]`,
`monster [KEY]`, `loot` (own, in view), `has_target`, `target_dead` (the last
selected target died), `attacking`, `dead`, `item TEMPLATE` (in the bag),
`equipped TEMPLATE`, `hp_below N`, `hp_above N`, `attack_above N`,
`near X Z [RADIUS]`. `not` before any of them turns it around.

All but `at_login`, `at_characters` and `in_world` are about the game: with
them, also after `not`, a step fails at once if the client is no longer in the
world.

### Supplied scripts

| File | What it does |
|---|---|
| `walk.mmo`, then `return.mmo` | register, create, walk around an obstacle; then: is the character where it was left? |
| `pair.ps1` | two clients side by side that see each other (`pair-walker.mmo`, `pair-watcher.mmo`) |
| `fight.mmo` | kill, loot, equip, unequip, move and destroy items |
| `die.mmo` | be killed, respawn, leave the world |
| `melee.mmo` | fight in the middle of the wolves, seen from behind |
| `os-input.ps1` | sends real window messages for clicks and keys |

They save screenshots to `client/screenshots/` (`--var out=FOLDER`).
