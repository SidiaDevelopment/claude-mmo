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
| `--settings FILE` | `settings.json` next to the data directory, see below; with `--script` none |
| `--account FILE` | log in at once with a saved login, see below |
| `--login-file FILE` | `mmo/login.json` in the user's own application data, see "Staying logged in"; with `--script` or `--account` none |
| `--size WxH`, `--position X,Y` | start in a window and not in fullscreen; `1280x720`, chosen by Windows |
| `--title TEXT` | `MMO` |
| `--showcase` | play offline, without any backend |
| `--play [MAP[@X,Z]]` | as `--showcase`, but straight in the world: on that map and at that place, or where the game begins. The editor's Play |
| `--script FILE` | play a script instead of a person, in a hidden window; the audio device is not opened |
| `--show` | show the window of a script, to watch it |
| `--watch` | load a file of the assets again when it changes on disk, for whoever makes them; `MMO_WATCH=1` does the same. See `crates/assets/ASSETS.md` |
| `--var NAME=VALUE` | set a script variable; can be repeated |

`RUST_LOG=warn,mmo_client=debug` prints more about what happens. With the
environment variable `MMO_SILENT=1` the client never opens the audio device.

### Saved login

```
mmo-client --account accounts/sidia.json
```

The file is a JSON object; `character` may be left out. `accounts/example.json`
is a template.

```json
{ "user": "example-user", "password": "not-a-real-password", "character": "Example" }
```

**Real account files must not be committed**: they hold a readable password.

The client logs in at once and, if the character exists, enters the world with
it as the intro ends; otherwise it stops at the character selection. It never creates an account.
If the login fails, the fields stay filled in, to correct them. After a logout
it does not log in again by itself. A mistake in the file is explained on the
login screen. A relative path starts at the working directory. With `--script`
the file is used only if the script has no `login` or `try_login`.

### Staying logged in

With "Stay logged in on this computer" ticked at the login, the client goes on
to the character selection by itself from the next start on. It keeps a key
from the login server, never the password, in `%LOCALAPPDATA%\mmo\login.json`
(elsewhere `~/.local/share/mmo/login.json`), one for each login server. The file
is not beside the game, so that a copy of the game has no login in it. **Whoever
has the file can log in**, until the key ends:

* by logging out (in the menu or at the character selection); quitting keeps it,
* by logging in with another account or without the tick,
* 30 days after the last login with it.

After a lost connection, Enter on the login screen is enough. Only one client
can play an account, so a second client that starts by itself takes over from
the first: use `--account` for a second one.

### Stored options

What is chosen on the options page is kept in `settings.json`, in the folder
that holds the data directory in use (`--data`, else `MMO_DATA_DIR`, else the
`data` folder found): in the repository its root. `--settings FILE` names
another file.

```json
{
  "camera": { "close_up": "face", "field_of_view": 60.0, "look_at_height": 1.5, "shake": true },
  "display": { "frame_limit": 500, "fullscreen": true, "graphics_interface": "automatic", "performance_window": false, "quest_tracker": true, "show_fps": true, "vsync": true },
  "graphics": { "ambient_occlusion": "high", "clouds": "medium", "day_minutes": 20, "knows_world_time": true, "fog": true, "glow": true, "grass": "high", "light_shadows": 32, "baked_lanterns": false, "lighting": "medium", "lightning_flashes": "full", "night_brightness": 60, "particles": true, "smoke_lights": false, "rain_detail": "medium", "render_scale": 100, "samples": 4, "shadows": "medium", "textures": "full", "sky": true, "sky_light": true, "surface_detail": "displacement", "time_of_day": "world", "tone_mapping": true, "view_distance": "normal", "water": "medium", "weather": "automatic" },
  "sound": { "effects": 0.7, "music": 0.7, "muted": false }
}
```

`fullscreen` is without a border over the whole monitor. Scripts and `--play` start in a
window all the same.
`frame_limit` is 30, 60, 120, 144, 240, 500 or `"unlimited"`.
`ambient_occlusion` is `"off"`, `"low"` or `"high"`; `surface_detail` is
`"off"`, `"normal_maps"` or `"displacement"`; `grass` is `"off"`, `"low"`,
`"medium"` or `"high"`; `lighting` is `"low"`, `"medium"` or `"high"`; `shadows` is `"old"`, `"low"`, `"medium"` or `"high"`; `textures` is `"full"`, `"half"` or `"quarter"` and counts from the next start.
`weather` is `"automatic"`, `"clear"`, `"fair"`, `"overcast"`, `"mist"`, `"rain"`,
`"heavy_rain"` or `"thunderstorm"`; `lightning_flashes` is `"full"`, `"soft"` or
`"off"`; `rain_detail` is `"off"`, `"low"`, `"medium"` or `"high"`.
`time_of_day` is `"world"` (the hour of the server, the same for everybody),
`"noon"`, `"dusk"`, `"night"`, `"midnight"` or `"cycle"`. Files from before there was
`"world"` have no `knows_world_time`; in them `"noon"`, then the default, counts as
`"world"`.
`graphics_interface` is `"automatic"`, `"vulkan"` or, on Windows, `"dx12"`. It
is read once, at the start. If the chosen one cannot be used, the client starts
with another one and logs a warning. The environment variable `WGPU_BACKEND`
(`vulkan`, `dx12`) wins over it.

It is written half a second after the last change, and when the client closes.
A missing file means the defaults. Values that cannot be used get their
default, or the nearest allowed value, with one warning in the log; the file
itself stays as it is until an option is changed. Unknown keys are kept. With
`--script` nothing is read or written unless `--settings` is given.

## Controls

| Key | Action |
|---|---|
| W A S D or arrows | move, relative to the camera |
| right mouse drag, wheel | turn the camera, zoom |
| left click | select a player or monster, talk to people (within 4 m), pick up your own loot |
| Tab | select the next monster, nearest first |
| F | attack on / off |
| 1 2 3 4 | Power Strike, Whirlwind, Fire Bolt, Mend (cost mana, have a cooldown) |
| 5, 6 | drink a health potion, a mana potion |
| E | pick up your nearest loot; next to somebody with something to say: talk; next to something that is of use: use it; close the shop |
| in a conversation | E, Space or Enter go on after a line, 1 to 9 choose an answer, Esc leaves; the mouse does all of it. Moving works (more than 6 m away it ends); attack, skills and potions do nothing until 0.4 s after it |
| I | inventory |
| O | friends, party, guild |
| L | quests |
| N | map |
| Enter | write in the chat; Enter again sends, Esc leaves the line |
| M | sound on / off |
| H | show / hide the help |
| F3 | show / hide the performance window |
| F4 | show / hide the weather window |
| Esc | stop leaving the world, else close what is open, then clear the target, then open the menu |
| R | respawn when dead |

Everything but moving also has a button. Walk into a portal to change the map.

- **Inventory**: drag an item, or click it and then a slot, to move it. Double
  click or right click wears it, takes it off or drinks it. Destroying asks
  first. During a trade a click offers the item or takes it back.
- **Quests** (L): the active ones with what to do now, and below them, folded,
  those that are over. What the three that changed last ask for also stands at
  the right edge of the screen while no window is open there; Options, Display
  switches that off. A time limit counts down in both. Whoever has something
  for you has a mark above their head: a golden diamond with a "!" is a new
  quest, a blue arrow the next step of one, a green circle with a tick its end,
  a pale speech bubble something to say. The arrow also stands over things
  to use. When somebody of the party begins a quest you may be asked to join.
- **Map** (N): the whole map, with everything the minimap has. Who is near is
  shown as far as the server tells of it.
- **Another player**: click them; the frame at the top has Trade, Whisper,
  Party and Guild.
- **Menu** (the button at the top right, or Esc when nothing is open and nobody
  is selected): Continue, Options, Logout, Character select, Quit. The game
  goes on behind it. Keys other than Esc, M and F3, and the mouse outside the menu,
  do nothing while it is open; an attack that is under way continues.
- **Options** fills the window. So far it has the volumes of music (the sound
  of the place) and of sound effects (also the sea), mute (also M), and whether the frame rate
  (averaged over half a second, with the time per frame) is shown at the top
  right, next to the ping. Vertical sync and a frame rate limit count at once;
  with vertical sync the monitor limits the frame rate as well. "Unlimited"
  stops at 1000. Under Graphics: view distance (near, normal or
  far: fog, reach of shadows and grass, and up to where monsters have names), shadows (how sharp and
  how far; Old has one shadow map around the player), textures (full, half or a quarter of
  the size of the pictures on models; less saves video memory; counts from the next start), sky (the calculated one with
  clouds, its light and its fog; without tone mapping the plain one is shown all
  the same), lighting (less light under roofs and trees; from medium on sunlit
  ground and walls also light what is near them; choosing it also sets how many lanterns
  throw shadows: 4 on low, 32 on medium, 32 with sharper shadows on high; "Light shadows" changes that), water (off is a still, plain surface; from medium on it reflects what
  is on the screen), clouds (with a thickness and shadows on the ground; Off is a flat
  layer), glow, particles, the time of day (noon, dusk, night, midnight or a day cycle;
  only on this screen, the server knows no time of day), how bright the night is
  (0 to 100 %), how many lanterns throw
  shadows, grass (how
  much of it and how far; Off has single tufts instead), ambient occlusion, surface
  detail, sky light, tone mapping and fog count at once; the graphics interface counts from the next start, and the
  page says which one is in use. Under Camera: how
  high above the feet the point is that the camera looks at and turns around
  out in the world (0 to 4 m, 1.5 at first), whether the wheel goes on from the
  nearest distance (3 m) to close-ups of the upper body and the face, and the
  vertical field of view (40 to 100 degrees,
  60 at first), and whether effects may shake the camera (on at first); the world behind the page shows the change. All of it is
  stored (see above). A new group of options is a new `Section` in
  `ui/menu.rs`, and is stored by `preferences.rs`.
- **Weather** is the same for everybody on a map, without the server knowing
  of it: it follows from the server's clock and the map's name
  (`crates/scenery/src/weather/schedule.rs`). A weather lasts 8 to 24 minutes. They follow each other in
  groups that make sense (`GROUPS`): a thunderstorm only after rain, which only comes
  after clouds. About one in fifteen is a thunderstorm.
- **Fronts** (`weather/front.rs` there): the next weather comes as a line of clouds from where the
  wind comes from. It begins 14 km away, is overhead after 150 s (clouds), 200 s (rain) or
  240 s (thunderstorm), and is gone after as long again. All follows from where the
  line is: clouds come up on the horizon, lightning is seen and heard far away; the
  wind gets stronger and the sea rougher; it gets dark; 14 s after the line come the
  first drops, and two minutes after it the rain is dense. When rain leaves, it ends
  first, then the sky opens from where the wind comes from, and the ground dries last.
- **Lightning** is one bolt at a time, at least 2.6 s after the last one, whoever asks for
  it. The bolt is lit two to four times in a third of a second, its branches only the
  first time; the light on everything comes and goes once.
- **Weather options**: Under Options > Graphics: *Weather* (automatic, or one that stays,
  only on this screen), *Lightning flashes* (Full; Soft is a faint glow that does
  not flicker; Off leaves only the thunder) and *Rain detail* (Off, Low, Medium,
  High; with Off it only gets wet). Thunder comes 3 seconds later for each
  kilometre. Rain, wind and thunder follow the volume of sound effects.
- **Weather window** (F4, or the button in the Sky window), for watching and trying out:
  what it is now and what it turns into, where the front is and what it brings
  next, the time to the next
  change and the next lightning, and the schedule of the next hour; choose any
  weather, *Back to automatic*, *Next front* (jumps to where the next one of the schedule begins to come),
  changes with a front or at once, the speed of the weather (x1, x10, x60, while the window
  is open), *Lightning now* (near) and *Lightning far*; sliders for single numbers
  (clouds, daylight, rain, wind and its direction, sight in the fog, wetness,
  sea, strikes a minute), which count while the window is open, with a reset; the time of
  day. All of it is only on this screen, and only the choice of weather and time of
  day is stored.
- **Performance window** (F3, or Options > Display; off at first, stored). The
  mouse goes through it. The numbers change twice a second:
  - *Frames* of the last 10 s: average; the time that 95 % and 99 % of the
    frames did not exceed; 1 % and 0.1 % low, the average of the slowest 1 %
    and 0.1 % of the frames (of at least one frame) as a rate. The graph has
    the slowest frame of every 40 ms of the last 4 s.
  - *Processor*: the main thread's work per frame. "To window" includes waiting
    for the monitor with vertical sync. "Client" is the whole process.
  - *Graphics card*: measured by the card itself, without copying the finished
    picture to the window. "Not supported" if it cannot. Only measured while
    the window is open.
  - *Scene*: what was submitted, not what ended up visible. "Depth" is the
    world drawn once more for the ambient occlusion. The textures are those of
    the models, those a frame is drawn into, the shadow map and the UI's fonts
    and icons. Memory is an estimate from
    their sizes, without the window's own images and the UI's buffers.
  - *Window*: "vsync" is what the graphics interface does, which can differ
    from the option. A setting in the graphics driver is not seen.
  - *Network*: ping is the connection's smoothed round trip, looked at twice a
    second. "Updates" are the server's movement messages, "corrected" says how
    often the server disagreed with the predicted position by over 1 cm on
    this map. The showcase has no connection.
- **Leaving**: Logout (to the login screen), Character select and Quit (closes
  the client) all start the server's countdown, `[logout] seconds` in
  `data/game.toml`. Cancel or Esc stops it. Until then everything else is
  blocked: the character stands still and stops attacking, and keys, mouse,
  camera, chat and windows do nothing. It cannot start during combat, and
  combat or a portal ends it.
- **Quit now**, in the countdown of Quit, closes the client at once, like
  closing the window. The character then stays in the world for the same time
  and can be attacked.
- **Trade**: nothing changes hands until both have confirmed the same offers.
  Any change clears both confirmations, and Confirm stays off for a moment
  after the partner changed something.
- **Chat**: the buttons above the line choose the channel; so do `/a` (global),
  `/m` (map), `/p` (party), `/g` (guild), `/w NAME` (whisper), `/r` (answer the
  last whisper) in front of the text.

## Offline showcase

```
mmo-client --showcase
mmo-client --showcase --script client/scripts/showcase.mmo
```

`--showcase` needs no backend: a small pretend server inside the client
(`showcase/`) feeds the real client code with the protocol's own messages. Its
rules are only good enough for looking at the windows. The script opens every
window and saves 42 pictures to `client/screenshots/showcase/`.

## Where things are

| Module | Contents |
|---|---|
| `main.rs` | options, start, exit code |
| `client.rs` | screens; connects network, game, view and UI; `Client::perform` carries out every action |
| `net.rs` | login and connection steps, polled; the real network or the showcase |
| `account.rs` | the saved login of `--account` |
| `stay.rs` | the login keys of this computer |
| `fps.rs` | the frame rate and its limit |
| `preferences.rs` | `settings.json`: the stored options |
| `controls.rs` | keyboard and mouse, real or injected by a script |
| `text.rs` | all error texts |
| `weather_sound.rs` | rain, wind and thunder are heard. Which weather it is and how it looks is in the crate `scenery` |
| `hearing.rs` | what is heard on a map without anything happening, worked out from its scenery: the sea, voices, animals, water and work |
| `sea_sound.rs` | the sea is heard: how loud surf, open water and lapping are at a place |
| `sound.rs` | which file belongs to which event, volumes of music and effects, ambience per map |
| `game/` | game state without drawing: `World` (server events in, requests out), prediction, interpolation, targeting, inventory, skills, shop, trade, conversations and quests, progress, effects, log |
| `social/` | chat, friends, party, guild |
| `view/` | the intro after the start (`intro.rs`); what is drawn on top of the scenery: camera, characters and which animation they show, name plates, clicking, particles of fights, skills and portals (`sparks.rs`), effects from `assets/vfx` and the trails of blades (`vfx.rs`, see below), the light these throw (`spell_light.rs`) |
| [`crates/scenery`](../crates/scenery/src/lib.rs) | draws a map, for the client and the editor. See the next table |
| `view/townsfolk/` | the people of the town: `mod.rs` walks, turns and animates them and takes them through their doors; `looks.rs` reads `assets/models/townsfolk.toml`, which says who has which model and which clip and tool show an activity. A model that does not exist is replaced by the stand-in in `assets/townsfolk.toml`, a clip that a model lacks by `idle`. How high they sit is measured at the things of the map (`things/seats.rs` of the crate `scenery`); the log warns of a seat with nothing below it |
| `performance.rs`, `ui/performance.rs` | the numbers of the performance window, and the window |
| `ui/` | one module per panel; panels produce `Action`s |
| `showcase/` | the pretend server |
| `script/` | scripted mode |

The crate `scenery` draws a map and knows nothing of the game: no players, no effects, no
sounds. The editor draws its maps with it as well.

| In `crates/scenery/src/` | |
|---|---|
| `scene.rs` | `Scenery`: everything of a map, built from its `MapDef` and drawn with the `GrassOptions` of the moment. It also tells the engine what takes light away from other things (`Surroundings`, see `crates/engine/LIGHTS.md`): nothing has to be baked after a change. All of it follows from the map file (see [docs/maps.md](../docs/maps.md)), so every player sees the same |
| `things/` | what stands on the map: every thing of the `.map` file, grouped by model. What a thing does, such as float or turn, is the `behaviour` of its component. `seats.rs` measures how high somebody sits there |
| `plan.rs`, `layout.rs`, `painted.rs` | put the rest together (without a window); where paths are and where the town ends; the painted ground |
| `land.rs` | how high the ground is: maps with a `terrain` in their file have hills, the others are flat at 0. Whatever stands or lies on the ground asks it, in the client as well: rings, loot, animals and corpses. The bodies get their height from the collision world (`World::on_ground`), because the server sends none |
| `ground.rs`, `surface.rs`, `cobbles.rs`, `beyond.rs` | the ground: one material that mixes grass, dirt and stones, divided finer where a hill needs it, bare earth where nobody can walk; its normal, roughness and height maps; fine ground with raised stones near the camera; the ground outside the map |
| `turf.rs`, `turf/length.rs`, `grass.rs`, `dressing.rs`, `forest.rs` | where grass grows, how long it is there (patches, path edges, walls) and how it is drawn; the fence at the edge, plants and rocks; the trees outside |
| `coast.rs`, `shore.rs`, `fresh_water.rs` | where the town meets the sea and what of the map is land; beach, pier, boats and water; streams and ponds |
| `atmosphere.rs`, `clock.rs`, `scene_options.rs` | sky, light, fog and wind of each map; the time of day and what follows from it; which of the costlier effects are on |
| `chart.rs` | the map from straight above as a small picture, for the minimap (`ui/minimap.rs` of the client) |
| `lamps.rs`, `smoke.rs` | the lanterns of lamp posts and houses, found by the glowing part of their models; smoke from chimneys |
| `weather/` | which weather it is: `schedule.rs` (which weather when, lightning, wetness; pure functions of time and map), `front.rs` (how one comes and the other goes), `mod.rs` (the numbers of each weather, what is chosen or overridden). `skies.rs` puts it into the scene, and its `change_light` is the one place where weather changes the light; `rain_cover.rs` knows the roofs. See also [WEATHER.md](../crates/engine/WEATHER.md) |
| `props.rs`, `raycast.rs` | the models and textures that every map needs; rays against obstacles and the ground |

A new panel is a module in `ui/` plus an `Action`; a new server message is a
branch in `World::on_event`.

## Scripts

```
mmo-client --script client/scripts/walk.mmo --var user=Alice
```

The exit code is 0 only if every step worked. Otherwise the first failed step
is printed with its line, the reason, and what was in the picture. The window
stays hidden, on the desktop and in the taskbar, and screenshots work as usual;
with `--show` it can be watched, and still does not take the focus. Scripts
other than the showcase need a running backend.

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
| `stay on`, `stay off` | at once; ticks "Stay logged in" for the logins that follow. Needs `--login-file` |
| `logout` | at once; drops the connection without a countdown |
| `character NAME` | the character is selected; creates it if there is none |
| `enter` | in the world |
| `leave` | back at character selection, after the countdown; the same as Character select in the menu; fails if combat prevents or interrupts it |
| `leave start`, `leave cancel` | at once; asks to leave, takes it back. In between only waiting, conditions, `screenshot`, `cue`, `press esc`, `menu quit_now` and `exit` work; other steps fail |
| `menu open\|continue`, `menu options [sound\|display\|graphics\|camera]` | at once |
| `menu logout\|characters\|quit` | at once; the countdown starts. Wait for the end with `wait_until at_login` or `at_characters` |
| `menu quit_now` | at once; only after `menu quit`. When the client quits, the script ends: well if this was its last step (after `menu quit`, a long enough `wait`), else it has failed |
| `wait SECONDS` | the time is over |
| `measure NAME SECONDS` | the time is over; prints how long each pass took on the graphics card and what the processor did, in milliseconds: the mean of the fastest tenth of the frames, what one frame in twenty takes longer than, and the median. Another program on the card makes the numbers useless |
| `wait_until CONDITION` | the condition holds |
| `expect CONDITION` | at once; fails if the condition does not hold |
| `repeat_until CONDITION` ... `end` | repeats the steps between; checks before each round |
| `walk_to X Z` | there; finds its way around obstacles and portals |
| `walk_to_monster [KEY] [DISTANCE]` | that close to the nearest monster (1.8) |
| `walk_to_player NAME [DISTANCE]` | that close to the player (2) |
| `hold KEYS SECONDS` | keys such as `w`, `w,d` or `ctrl,g` were pressed and held that long |
| `press KEY` | pressed: `w a s d f e g i o l m n h r 1`-`9` `tab esc enter space ctrl f3 f4` (`f4` opens and closes the sky window) |
| `camera YAW [PITCH [DISTANCE]]` | set; yaw 0 looks along +Z, 90 along +X; the pitch goes from -20 (looking up) to 83 degrees, the distance from 3 to 25 m |
| `camera_behind` | the camera is behind the character |
| `camera_stage world\|body\|face` | the camera begins to glide there (0.3 s); `camera` with a distance goes back to the world |
| `camera_options HEIGHT [FOV]` | at once; look-at height in metres and field of view in degrees (60), as in the options |
| `effect sky_light\|tone_mapping\|fog\|all on\|off`, `effect ambient_occlusion off\|low\|high`, `effect surface_detail off\|normal_maps\|displacement`, `effect grass off\|low\|medium\|high`, `effect shadows baked\|old\|low\|medium\|high`, `effect sky\|glow\|particles\|smoke_lights on\|off`, `effect light_shadows baked\|0\|2\|4\|8\|16\|32`, `effect night_brightness 0-100`, `effect view_distance near\|normal\|far`, `effect lighting low\|medium\|high`, `effect water off\|low\|medium\|high`, `effect clouds off\|low\|medium\|high` | at once, as in the options; `all` leaves these last three groups and the grass as they are |
| `eye X Y Z TO_X TO_Y TO_Z [FOV]`, `eye off` | looks from a place in the world to another, for pictures of the scenery; the character stays where it is |
| `stand_still_at SECONDS` | wind, clouds, flickering lights and the sea are as at this time (10 from the start on). With one step after the other this makes a film |
| `stand_still_at off` | they go on with the clock, as in the game |
| `film_rate N` | every frame counts as 1/N second from here on, however long it takes to draw, so that films run evenly; `film_rate off` ends that |
| `interface on\|off` | whether names, bars, windows and messages are drawn |
| `pose SECONDS X Y Z TO_X TO_Y TO_Z [FOV]` | adds a place of the camera to the next flight: there at this second, looking at that point. The first is at 0; the camera glides smoothly through all of them |
| `fly` | the camera starts along the poses; `fly_end` waits until it is there. Warns if it comes too close to the ground or a wall |
| `film FILE` | the same, and every frame goes into this video (nearly lossless, by ffmpeg, which has to be on the search path). The sky of each frame is calculated some sixty times before it is taken, so that clouds and light belong to it alone; `film_end` waits until it is written. Needs `film_rate` |
| `at SECONDS` | the flight or film is this far |
| `time_to HOUR SECONDS` | at once; the hour changes smoothly in that time |
| `hour_at SECONDS HOUR` | the hour at this second of the next flight or film; with several it goes on smoothly from one to the next, slower where they are close. After `time hour`, which forgets them |
| `weather_to WEATHER SECONDS [WETNESS]` | at once; the weather changes smoothly in that time, and how wet the ground is (0 to 1) with it |
| `front_to SECONDS TIME` | at once; the front that `weather_front` shows goes on evenly in this time, until so many seconds after it began |
| `cloud_speed METRES`, `cloud_speed off` | at once; the clouds move this many metres a second, 0 to 1500. As fast as a front that goes by in a film, they come with it instead of growing where they are. They throw no shadows then, which would flicker |
| `weather automatic\|clear\|fair\|overcast\|mist\|rain\|heavy_rain\|thunderstorm` | the weather. Scripts start with `fair`, whatever the schedule says |
| `weather_change instant\|slow` | whether the next change is at once (at the start) or comes with a front, in 5 to 8 minutes |
| `weather_front FROM TO SECONDS` | shows one weather on its way to another, so many seconds after its front began, and stands still there; `weather_front off` ends that |
| `weather_front next` | to the next front of the schedule (with `weather automatic`) |
| `weather_speed FACTOR` | how much faster the weather goes by while its window is open, 1 to 60 |
| `weather_time SECONDS\|running` | the time of the schedule, of gusts and of rain stands still at this many seconds (10 at the start), so that pictures are repeatable, or runs |
| `lightning DISTANCE DEGREES [AGE]` | a strike this many metres away in this direction. With an age it stands still that many seconds after it began, without thunder; else it runs and thunders |
| `no_lightning` | ends one that stands still |
| `weather_window on\|off` | the weather window |
| `effect lightning full\|soft\|off`, `effect rain off\|low\|medium\|high` | as in the options |
| `effect samples 1\|2\|4`, `effect render_scale 50-100` | as in the options: samples for each pixel, which smooth the edges, and the size of the scene in percent of each side of the window. Pictures keep the size of the window. After another number of samples, wait a second before measuring: much is made anew |
| `effect textures full\|half\|quarter` | only kept, as in the options: the pictures on models get that size at the next start |
| `time world\|noon\|dusk\|night\|midnight\|cycle`, `time hour HOUR [MOON]` | the time of day. Scripts start at noon. World is the hour of the server; the showcase has none and shows noon. Midnight is the darkest: no moon, and about a third of the light of the night. The hour is from 0 to 24, the age of the moon from 0 to 1 (0.5 is full, and the default). The day cycle stands still in scripts, like flickering lights and stars |
| `graphics_interface automatic\|vulkan\|dx12` | at once; stored with `--settings` and used from the next start on, as in the options |
| `drag RIGHT DOWN`, `scroll STEPS` | the camera was turned / zoomed as with the mouse |
| `target nearest [KEY]`, `target tab`, `target player NAME`, `target clear` | selected |
| `click nearest [KEY]`, `click player NAME` | a click on the body selected them; turns the camera if they are out of sight |
| `click loot` | walked there and picked it up with a click |
| `click ground` | clicked where nobody is |
| `attack`, `stop_attack` | asked the server; `attack` takes the nearest monster if there is no target |
| `skill [0-4]` | the server has shown the skill being used (1 if left out; 0 is the secret one of Ctrl+G) |
| `kill [KEY]` | a monster is dead: finds one, walks, attacks, uses the skill; respawns after dying and goes on |
| `pickup` | walked to the nearest own drop and got the item |
| `pickup_all` | no own drops are left in view |
| `inventory open`, `inventory close`, `help open`, `help close` | at once |
| `panel performance` | at once; `press f3` opens and closes it |
| `panel help\|inventory\|social\|quests\|map\|none`, `social friends\|party\|guild` | the window or tab is open |
| `equip TEMPLATE`, `unequip [weapon\|head\|chest\|ring]` | the server has done it |
| `use TEMPLATE` | the server has done it |
| `walk_to_npc [KEY] [DISTANCE]`, `target npc`, `click npc` | there, selected |
| `enter_portal` | on another map: walks into the nearest portal |
| `shop open`, `shop close`, `shop buy`, `shop sell` | the window is open (at the end of what the merchant says), closed, shows that tab |
| `walk_to_person KEY [DISTANCE]` | there; `KEY` is an NPC or one of the people of the map |
| `talk KEY`, `continue`, `choose TEXT`, `leave_talk` | the server has answered: with a line, something to choose, or the end. `TEXT` is a part of an option |
| `quest_offer accept\|decline` | at once; the first quest that somebody of the party offers |
| `buy TEMPLATE [N]`, `sell TEMPLATE [N]` | the server has done it |
| `trade invite NAME`, `trade accept`, `trade decline` | asked the server |
| `trade offer TEMPLATE`, `trade take_back TEMPLATE`, `trade gold N` | the server shows the new offer |
| `trade confirm`, `trade cancel`, `trade close` | the server has done it; `close` puts the result away |
| `say global\|map\|party\|guild TEXT`, `whisper NAME TEXT` | the line has come back from the server |
| `chat LINE` | the line was typed as a player would, prefixes included |
| `friend add\|remove NAME`, `ignore add\|remove NAME` | the server has done it |
| `party invite\|kick NAME`, `party accept\|decline\|leave` | the server has done it |
| `guild create NAME`, `guild invite\|kick NAME`, `guild accept\|decline\|leave` | the server has done it |
| `vfx NAME [carried] [at X Z] [target X Z]` | at once; plays the effect of `assets/vfx` that is called `NAME` (the `name` in its file; its id does as well), or with `NAME:VARIANT` one of its variants (`campfire:blue`). Its origin is at the player's feet, or at that place of the map, on the ground. With `carried` the player carries it: the origin stays at the feet, and its points `hand_right`, `hand_left`, `head`, `chest`, `blade_base` and `blade_tip` follow the body. `target` gives it the point `target`, on the ground there, and turns the origin to face it. Fails if there is no such effect, if several are called so, or if its file has errors, and says what there is. Works in the showcase |
| `vfx stop` | at once; everything that plays goes out softly, also the trails of blades |
| `cue NAME` | showcase only: the pretend server does something. `cue townsfolk HOUR`, `townsfolk_walk PERSON FROM TO [METRES]` (already so far on the way), `townsfolk_put PERSON SPOT [PLACE]`, `townsfolk_crowd DOING` and `townsfolk_gone [PERSON]` are about the people of the town (`showcase/folk.rs`); `cue players_gone` takes the other players away; `story_kill MONSTER N`, `story_reach SPOT`, `story_notice TEXT`, `story_long` and `story_many` are about conversations and quests (`showcase/tale.rs`, which runs the real stories); `story_go MAP X Z`, `story_done STORY`, `story_stage STORY STAGE`, `story_offer STORY START` and `stories_reloaded` about what they do with the world (`showcase/around.rs`) |
| `move_item TEMPLATE SLOT`, `destroy TEMPLATE` | the server has done it |
| `respawn` | alive |
| `screenshot FILE` | the PNG is written |
| `copy_asset FROM TO` | the client shows the new file: writes one file of the assets over another (paths under `assets`) and waits until everything that was made of it is loaded again; prints how long that took. Needs `--watch`, and `--assets` on a copy: it refuses the assets of a checkout. `hot-reload.mmo` is the example |
| `exit` | ends the script successfully; so does the last line |

`TEMPLATE` is a key of `data/items.toml` or `any_weapon`.

### Conditions

`in_world`, `at_login`, `at_characters`, `player NAME [DISTANCE]`,
`monster [KEY]`, `loot` (own, in view), `has_target`, `target_dead` (the last
selected target died), `attacking`, `leaving`, `dead`, `item TEMPLATE` (in the bag),
`equipped TEMPLATE`, `near X Z [RADIUS]`, `count TEMPLATE N`, `level N`, `skill_ready N`,
`map KEY`, `npc [KEY]`, `portal`, `shop_open`, `talking`, `usable` (E would use something), `quest_offer`, `option [TEXT]` (it can be chosen now),
`quest STORY none|active|done|failed`, `quest STORY stage N`, `friend NAME`,
`friend_online NAME`, `ignored NAME`, `party [NAME]`, `guild [NAME]`,
`party_invite`, `guild_invite`, `chat TEXT` and `log TEXT` (a line contains
it), `refused TEXT` (the last refusal contains it), `their_item TEMPLATE`,
`their_gold N`,
`trade invited|open|i_confirmed|they_confirmed|cleared|completed|cancelled`,
and `_above N` / `_below N` after `hp`, `mana`, `attack`, `defense`, `gold`
or `xp`. `not` before any of them turns it around.

All but `at_login`, `at_characters` and `in_world` are about the game: with
them, also after `not`, a step fails at once if the client is no longer in the
world.

### Effects

Effects are files in `assets/vfx` ([VFX.md](../crates/vfx/VFX.md) describes
them); `view/vfx.rs` reads them and plays them. A file that is saved while the
client runs is read again within half a second, and what is playing takes it
over; what is wrong with a file is in the log, and the effect stays as it was.

- **Trails**: whoever holds a weapon (a player with one equipped, the bandit)
  and strikes plays `sword_trail` (its id is in `view/vfx.rs`) for as long as the blow is played, which is
  0.54 s. Its points `blade_base` and `blade_tip` are the two ends of the blade
  in every frame, `origin` is the feet. Skills that are shown as a blow trail
  too. Fists and animals leave none.
- **Particles** off (Options > Graphics) leaves the surfaces, trails, lights,
  shake, darkening and flash of an effect and begins none of its particles.
- **A `flash` layer** of an effect fills the whole picture of the world (not
  the interface) with light, in front of everything, less the further the
  camera is from its point; of several effects at once the strongest counts,
  with its colour.
- **A `dim` layer** of an effect darkens the whole picture of the world (not
  the interface) for as long as it lasts, less the further the camera is from
  its point; of several effects at once the strongest counts.
- **Camera shake** of effects moves the camera of the picture only; Options >
  Camera switches it off.
- The effects run on the engine's clock, like all particles; `film_rate`
  counts for them, `stand_still_at` does not.

To take pictures of an effect at chosen moments, let every frame count the
same and wait for moments on the clock that `fly` starts. Each picture is of
the frame about 5 frames (0.02 s here) after its `at`:

```
film_rate 240
interface off
walk_to 14 8
pose 0 0 30 0 1 30 1
pose 0.05 0 30 0 1 30 1
fly
at 0.1
eye off
camera 200 15 14
at 1
vfx explosion target 14 20
at 2.5
screenshot client/screenshots/vfx/explosion-1.5.png
at 5
screenshot client/screenshots/vfx/explosion-4.0.png
```

The two poses only start the clock: that flight is over at once, and `eye off`
gives the camera back, to `camera` around the player or to `eye X Y Z TO_X TO_Y
TO_Z [FOV]` anywhere. Poses that last (`pose 60 ...`) are a camera of their own
for that time. A screenshot takes 0.2 to 0.4 s of that clock before the next
step runs; for moments closer together, play the effect again (`vfx stop`, then
`vfx` at a later `at`), as `vfx-trail.mmo` does with one blow after the other.

### Supplied scripts

| File | What it does |
|---|---|
| `walk.mmo`, then `return.mmo` | register, create, walk around an obstacle; then: is the character where it was left? |
| `pair.ps1` | two clients side by side that see each other (`pair-walker.mmo`, `pair-watcher.mmo`) |
| `fight.mmo` | kill, loot, equip, unequip, move and destroy items |
| `die.mmo` | be killed, respawn, leave the world |
| `melee.mmo` | fight in the middle of the wolves, seen from behind |
| `os-input.ps1` | sends real window messages for clicks and keys |
| `live.ps1` | two clients against a phase 2 backend: chat, party, portal, skills, loot, shop, trade (`live-a.mmo`, `live-b.mmo`) |
| `talk.mmo` | open the shop by talking to the merchant, get a quest from the baker |
| `showcase.mmo` | every window, offline (see above) |
| `hot-reload.mmo` | files of the assets change while the client runs: the ground, the texture of the player, a broken file, `import.json`; offline, on a copy of the assets (see the file), with `--watch`; pictures in `screenshots/hot-reload/` |
| `maps.mmo` | town, portal, meadow and back, offline, with a picture and what the graphics card holds on each map; pictures in `screenshots/maps/` |
| `stories.mmo` | conversations, quest log, tracker, news and hints, offline; pictures in `screenshots/stories/` of the client, or in `--var dir=FOLDER` |
| `stories-world.mmo` | marks, the party's offer, an area, an object with a time limit, somebody who follows, offline; pictures as above |
| `vfx-trail.mmo` | the trail of the blade in a blow of the bandit and of the player, one blow in slow motion from two sides, and Whirlwind, offline; pictures in `screenshots/vfx/` |
| `townsfolk.mmo` | townsfolk at work, walking and at their doors, offline; pictures in `screenshots/gfx/townsfolk/` |
| `townsfolk-near.mmo` | the same from close by: names, light under roofs, tools in hands, seats; pictures in `screenshots/gfx/townsfolk-fixes/` |
| `readme.mmo` | the pictures of the town, the weather, the water and the effects in the main README, offline, in about two minutes (`--size 1600x900`); written to `docs/screenshots/` |
| `town-video.ps1` | makes the film about the town, `videos/town-tour.mp4`, a small copy of it and pictures, offline and hidden (`town-video.mmo`), in about twenty minutes; needs ffmpeg |

They save screenshots to `client/screenshots/` (`--var out=FOLDER`).
