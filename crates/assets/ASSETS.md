# Assets

This crate (`crates/assets`) is the one place where a path below `assets` becomes a
file that is read. The client, the scenery (`crates/scenery`) and the maps of
the editor ask it. It knows which files are in use
and by how many, so "this file changed, load it again" (see "A file
changes" below) and files in bundles have one place to go to.

## Asking for something

| What | How | What comes back |
|---|---|---|
| a model that is drawn as it is | `assets.model(ctx, "models/loot.glb")` | `Handle<Mesh>` |
| a model with a skeleton | `assets.animated(ctx, "models/wolf.glb")` | `Handle<AnimatedModel>` |
| the data of a file, to make something of one's own from it | a `Reader` from `assets.reader()`: `shape`, `marks`, `animated`, `picture`, `sound`, `text`, `bytes`, `exists` | the data; what is made of it belongs to who asked |

A **handle** is cheap to clone. Whoever asks for the same path gets the same
thing; with the last handle it is dropped, and the next one who asks loads it
again. `handle.get()` is `None` for something that is not loaded yet: draw
nothing then. Today a handle is loaded before it is given out. `get()` gives
a clone (a `Mesh` and an `AnimatedModel` are cheap to clone): ask again in
every frame and keep nothing of the answer, because a file that changes puts
another thing behind the handle.

A **reader** notes every file it read. Keep it beside what was made of them
(a field `_files: Reader`): for as long as it lives the files count as used.
A reader can be used from several threads at once.

`assets.tidy()` forgets the decoded pictures of models that nobody uses any
more; the client calls it after a map was entered. `assets.summary()` is in
the log then ("399 files in use, ...").

## Loading on another thread

`assets::load(|gpu| ...)` runs a closure on a thread of its own; `gpu` makes
meshes, grass and animated models like the engine's `Context`. The first time it
asks the window for the engine's `Uploads`; with that the thread puts everything
on the graphics card by itself. The window calls `Loading::serve(ctx, budget)`
in every frame: with a budget it takes next to no time; with `None` it waits for
the result. Whoever drops the `Loading` gives it up, and the thread ends when it
next makes something.
What comes back has to be `Send`, so a scenery holds `Arc` where it shares
something, and what the maps have in common (clock, chimneys, lamps) is
behind a `Mutex`.

What is built from files takes a `&dyn Maker` instead of a `Context`: both
the `Context` (who builds where it draws) and a `Gpu` (the threads that load,
of the client and of the editor) are one. A thread says with `Maker::tell` how far
it is, and `Loading::progress` reads that.

## What is loaded when

| When | What |
|---|---|
| start | sounds of the interface and of fights, the effects (`assets/vfx`), nothing else. The window shows the intro (`client/src/view/intro.rs`: the name of the game, at least 2.6 s, until the map behind the forms is there but for 5.6 s at most; nothing skips it), then the login form. If the map is still missing then, the form is over a picture of the town from the last run (`backdrop.png` in the folder of the import), or over a dark background |
| behind the forms | the scenery of the start map and the props all maps share, on a thread that shares its work with all processor cores. When it is there it takes the place of the picture in 0.8 s |
| a map is entered | behind the loading screen with the name of the map: its scenery on one thread, and on another (`Ahead` in `client.rs`) what one collides with and the models of who lives there: the player, the monsters of its spawners, its NPCs, its townsfolk, the weapons these and the player hold; on the first map also the sounds of place, sea and weather |
| somebody comes into view | a weapon that another player holds, a monster or NPC that the map did not announce (`Models::need`, every frame). A thread makes it; until then the weapon is missing, and the monster or NPC is not drawn |
| an effect is first heard | its sound, on a thread. One that is there more than 0.15 s late is not played for what happened then |
| a map is left | its scenery, unless the backdrop holds it (the start map stays for as long as the client runs), and the models that the next map does not need. The next map is loaded first, so what both have is not read twice |

The picture for the next start is taken when the player enters the world: one
frame of the backdrop without any form.

With `--script` the start waits for the start map, and a map that is entered
is waited for, so pictures do not depend on how fast a thread
is. `MMO_LOADING=background` gives a script what a player gets: the intro,
the map loaded behind it, and the picture for the next start.

`MMO_LAPS=1` prints how long the parts took, and `at start ...` lines with
the time since the start of the program: `first frame` (the intro
begins), `town shown`, `intro over`, `in the world`.

## A file changes

For whoever makes assets and looks at them in the running game. Off unless
the client is started with `--watch` or `MMO_WATCH=1`; a script has it only
if it is asked for, so pictures stay the same.

`assets/watch.rs` has a thread that looks at every file below `assets` four
times a second, by time and size, as `crates/vfx` looks at its effects.
What changes in a burst is handed over once, at the first look that finds
nothing new: 0.25 to 0.5 s after the last write. `Assets::changed(ctx)`,
called in every frame, then

1. works out which files in use are stale: a file that changed itself, one
   whose `.meta` changed or that has a changed `import.json` in a folder
   above it, and a model if that is true of one of the pictures it names
   (`engine::model_pictures` reads them from the description of the model;
   the readers only note the `.glb`),
2. forgets the decoded pictures that changed (`Files::forget_pictures`),
3. loads again every model behind a `Handle` that is stale, and puts it
   behind the handles that there are,
4. returns a `Changed` to the client, which hands it to those who made
   their own things: `changed.touches(&reader)` says whether a reader has
   read one of the stale files.

| What | When one of its files changes |
|---|---|
| monsters, NPCs, townsfolk, loot (handles) | loaded again behind the handle |
| the player, the portal, weapons (`Models::reload`) | made again, each by itself |
| the tables of the townsfolk (`townsfolk.toml`) | `Townsfolk` is loaded again |
| sounds of the interface, of fights and of effects (`Sounds::reload`) | read again, each by itself; a sound of the place, the sea or the weather reads all of those again |
| a model of a thing that stands on a map (a house, a barrel), or a picture it names | **only that model** is read again (`Models::forget_files`), and stands wherever the old one stood, on every map in use. Light, shade, smoke, lanterns and where rain falls follow in place (`Scenery::reread`) |
| a model of what grows by rules (trees, bushes, flowers, rocks) | read again by itself (`Props::reload`); the shade follows |
| a model of the shore (pier, boats, beach), the height picture of the beach | the shore of that map is made again |
| an object of a story | the objects of that map |
| a picture of the ground (`ground_*.png`) or of what it looks like from close by | **the whole scenery of the map is built again** on the loading thread, with the props, and takes the place of the old one when it is done (`Sceneries::begin_again`): the ground, the grass and the plan of what grows are all made of it |

Whoever animates a model begins again when a skeleton is another one
(`Actors::forget`): an `Animator` only fits the model it was made for.

A file that cannot be loaded keeps what was there, with a warning in the
log, and is tried again when it next changes. That also holds for a picture
of a model: the engine would load the model without it, so a changed PNG
that cannot be decoded counts as not changed, and the models that name it
are not loaded again for any other reason until it can be read.

How long it takes, in a debug build: a model behind a handle (the player
with its texture) is on the screen 0.5 to 1.6 s after the file was written.
A model of a thing that stands in the town is there 0.2 s after that, in one
frame that takes that long (all things of the map are stood up again, the
models that did not change are not read). A scenery that is built again as a whole takes 2 to 9 s more (2 on a
machine that does nothing else, 9 while other builds run), during which the
old one is shown; a player keeps playing, a script waits.

Nothing in this is special to one map: a model is a model of a component
(`data/maps/components`), and its lanterns, windows and chimneys are marks in
it. `Sceneries::reload` is given everybody who keeps a scenery (the game and
the backdrop), because one can only be changed where it is while nobody else
has it; if somebody else does, it is built again as a whole.

Not loaded again: the screens of the interface and the fonts; pictures of
effects whose `.meta` changes (`crates/vfx` watches its own files, and does
see a changed picture or `.vfx`); the buffers of a `.gltf` (`.bin`; the
models of the game are `.glb`); the game data in `data/`. A file that is not
in use when it changes is simply read when it is first needed.

`client/scripts/hot-reload.mmo` tries it out, with the step `copy_asset`.

## Not through the manager yet

* `crates/vfx` reads and watches `assets/vfx` itself, and its pictures go
  through `Context::load_effect_picture`; the client only asks the manager
  for the folder (`Reader::path`).
* The screens, components, panels and images of the interface
  (`crates/interface`, which finds `assets/ui` by itself).
* The game data (`data/`, `crates/gamedata`).
* Animated models do not share decoded pictures with each other.

The first three read and list folders, through `crates/vfs`. In a game of
bundles alone the client makes the bundles stand where these folders would
be (`assets::mount`), and nothing is written out; see
`crates/bundle/BUNDLES.md`.

## Bundles

`files.rs` reads a file from the folder if it is there, and else from the
bundles (`crates/bundle/BUNDLES.md`): the set in `bundles` beside the
folder, or the one `--bundles FOLDER` names (`Files::use_bundles`). The
engine gets bytes from it and opens none of these files itself: a model
with a function for the files it names, a sound, a picture. How files are
imported and what was imported ahead of time come from the bundles as well
(`engine::import::set_packed`).

A picture is not decoded when it is read: `Reader::picture` and the
pictures of a model know their size and what they are, and read their
pixels when somebody asks (`TextureData::pixels`). Code that looks at
colours (`ground.rs`, `fading.rs`) pays for that; code that only hands a
picture to the engine does not.
