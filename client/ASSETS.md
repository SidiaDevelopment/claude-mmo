# Assets in the client

`client/src/assets/` is the one place where a path below `assets` becomes a
file that is read. Everything else asks it. It knows which files are in use
and by how many, so a later "this file changed, load it again" or files in
bundles have one place to go to.

## Asking for something

| What | How | What comes back |
|---|---|---|
| a model that is drawn as it is | `assets.model(ctx, "models/loot.glb")` | `Handle<Mesh>` |
| a model with a skeleton | `assets.animated(ctx, "models/wolf.glb")` | `Handle<AnimatedModel>` |
| the data of a file, to make something of one's own from it | a `Reader` from `assets.reader()`: `shape`, `marks`, `animated`, `picture`, `sound`, `text`, `bytes`, `exists` | the data; what is made of it belongs to who asked |

A **handle** is cheap to clone. Whoever asks for the same path gets the same
thing; with the last handle it is dropped, and the next one who asks loads it
again. `handle.get()` is `None` for something that is not loaded yet: draw
nothing then. Today a handle is loaded before it is given out.

A **reader** notes every file it read. Keep it beside what was made of them
(a field `_files: Reader`): for as long as it lives the files count as used.
A reader can be used from several threads at once.

`assets.tidy()` forgets the decoded pictures of models that nobody uses any
more; the client calls it after a map was entered. `assets.summary()` is in
the log then ("399 files in use, ...").

## Loading on another thread

Only the thread of the window may put something on the graphics card.
`assets::load(|gpu| ...)` runs a closure on a thread of its own; `gpu` has
`create_mesh`, `create_grass` and `create_grass_patch` like the engine's
`Context`, and each waits until the window has done it. The window calls
`Loading::serve(ctx, budget)` in every frame: with a budget it does what was
asked for that long and goes on drawing; with `None` it waits for the result.
What comes back has to be `Send`, so a scenery holds `Arc` where it shares
something, and what the maps have in common (`scenery::Shared`: clock,
chimneys, lamps) is given to `draw`.

## What is loaded when

| When | What |
|---|---|
| start | sounds of the interface and of fights, the effects (`assets/vfx`), nothing else. The window shows the login form over a picture of the town from the last run (`backdrop.png` in the folder of the import), or over a dark background |
| behind the forms | the scenery of the start map and the props all maps share, on a thread; 6 ms of every frame go to it. When it is there it takes the place of the picture in 0.8 s |
| a map is entered | its scenery (on a thread, behind the loading screen with the name of the map), then the models of who lives there: the player, the monsters of its spawners, its NPCs, its townsfolk, the weapons these and the player hold; on the first map also the sounds of place, sea and weather |
| somebody comes into view | a weapon that another player holds, a monster or NPC that the map did not announce (`Models::need`, every frame) |
| a map is left | its scenery, unless the backdrop holds it (the start map stays for as long as the client runs), and the models that the next map does not need. The next map is loaded first, so what both have is not read twice |

The picture for the next start is taken when the player enters the world: one
frame of the backdrop without any form.

With `--script` the start waits for the start map, and a map that is entered
is loaded without a budget, so pictures do not depend on how fast a thread
is. `MMO_LOADING=background` gives a script what a player gets: the form at
once, the map behind it, and the picture for the next start.

`MMO_LAPS=1` prints how long the parts took, and `at start ...` lines with
the time since the start of the program: `first frame` (the form is on the
screen), `town shown`, `in the world`.

## Not through the manager yet

* `crates/vfx` reads and watches `assets/vfx` itself, and its pictures go
  through `Context::load_effect_picture`; the client only asks the manager
  for the folder (`Reader::path`).
* The screens, components, panels and images of the interface
  (`crates/interface`, which finds `assets/ui` by itself).
* Animated models do not share decoded pictures with each other.

## Bundles

`files.rs` reads a file from the folder if it is there, and else from the
bundles (`crates/bundle/BUNDLES.md`): the set in `bundles` beside the
folder, or the one `--bundles FOLDER` names (`Files::use_bundles`). The
engine gets bytes from it and opens none of these files itself: a model
with a function for the files it names, a sound, a picture. How files are
imported and what was imported ahead of time come from the bundles as well
(`engine::import::set_packed`). Only `assets/vfx` and `assets/ui` (the
first two points above) have to be in the folder.

A picture is not decoded when it is read: `Reader::picture` and the
pictures of a model know their size and what they are, and read their
pixels when somebody asks (`TextureData::pixels`). Code that looks at
colours (`ground.rs`, `fading.rs`) pays for that; code that only hands a
picture to the engine does not.
