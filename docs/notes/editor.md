# The editor

`editor/README.md` describes it. These are the things that are not there.

## Problems

### A click on a file in a test "cannot be opened"

**Cause:** `Places::opens` decides what a click opens. Pictures, models
and sounds open in the viewer; a `.bin` or a table does not.
**Fix:** use such a file if the test is about one that does not open.

### A tab count in a test is one too low

**Cause:** the first screen (`hud`) becomes a tab only in the first frame.
**Fix:** run a frame or two before counting.

### Two assets have the same id

**Cause:** a component, an effect or a piece was copied as a file. They are
found by the `id` in them, not by their name (decision 24).
**Fix:** give the copy a new one: `[guid]::NewGuid()` in PowerShell. Never
change the id of the original, everything that uses it goes by that.

### A test holds Ctrl and nothing happens

**Cause:** egui 0.38 takes modifiers from `Event::ModifiersChanged`, not from
the key or button event.
**Fix:** send that event first in every frame, as `Window::frame` in
`maps/tests.rs` does.

### A file has changes just because it was looked at

**Cause:** a `Slider` with `max_decimals` and `color_edit_button_rgb` round the
value they are given, also if nobody touches them.
**Fix:** give them a copy and take it over only if `.changed()`.
`looking_at_a_map_changes_nothing` fails if a new field of maps forgets it.

### A list drifts after it was scrolled by the program

**Cause:** egui springs back if it is scrolled beyond the size the list had in
the frame before, for example when a folder was only just opened.
**Fix:** scroll one frame after the list has grown (`maps/tree.rs`).

### Something of a map takes longer than a frame

**Cause:** a check of one map (`Alone::define`) takes about 28 ms on the town, the
trees and plants with their shade 400 ms, a whole scenery 1.5 s.
**Fix:** none of it is done by the window. `Stage::follow` places only what has moved,
at once, and lets a thread do the rest when something rests; `Stage::show` hands the
window's work for a scenery out in portions of 6 ms (`BUILDING`). What a thread was
asked for an older state is dropped, never applied. What is new in the scene has to be
right on both paths: `a_drag_shows_the_same_as_what_is_worked_out_after_it` compares
them, and `maps/tests/beside.rs` looks at what happens in between.

### Something needs the map as it is now, not a moment ago

**Cause:** after a change `stage.def` has the things, walls, ground and look of now,
but `obstacle`, people and portals may be those from before (`Stage::is_exact`).
**Fix:** call `Maps::now()`, which waits for the thread. Walking does. Saving needs
nothing: it goes by the documents.

### A test of the maps finds no stage, or an old one

**Cause:** threads work it out while the test goes on.
**Fix:** `Window::waits` (on by default) lets every frame of a test wait for them.
Set it to false only for a test about what happens in between.

### Where the time of a long frame goes

`MMO_FRAMES=25` prints every frame above 25 ms with its parts (`assets::laps::timed`
names them). `[panels`, `render` and `present]` are of the engine. What is missing in
the sum is mostly waiting for the graphics card. When other agents compile, the numbers
are worthless (frames of 0.6 s that no part explains): look for `rustc` processes first.
An empty folder in `MMO_IMPORT_CACHE` shows what somebody sees who opens a map for the
very first time.

### Painting on a map is slow

**Cause:** a new piece of ground takes 3 to 5 ms, a square of grass 1.5 ms, all things of
the town 5 ms.
**Fix:** `Stage::change` does the ground in one picture and what stands and grows on it
in the next. Painting takes about 14 ms a picture and shaping 17 ms.

### Editing a very large map is slow

**Cause:** anything that copies or compares a whole ground picture (3073 x 3073 for
1536 m) or a whole list of things (22 000) in a frame. Before this was changed a frame of
painting took 130 ms and one of shaping 270 ms, without the scene.
**Fix:** the ground of a document (`Pictures`) is a base and tiles of 64 x 64 that are
copied when they are written to, so a snapshot costs nothing and a change is found by
pointers. Undo keeps only the things that differ. The scenery gets the ground as whole
pictures (`Flat`), whose rows lie in strips of 16 (`gamedata::Strips`): a copy shares them,
and a brush copies only the strips that it writes into. Before that whole copies of 115 MB
were kept ready, up to six with a brush in hand.

### How much memory the editor takes

`PrivateMemorySize64` of the process every 1.5 s during a `--map-script` that takes a brush,
strokes and puts it away. RTX 4070, 2560 x 1440: the small town 1.6 GB (most of it is the
graphics card's), `world` 1.95 GB, with a brush 1.98 GB (2.7 GB before the strips). Reading a
map or importing assets for the first time takes more for a moment.

### The scenery of a large map in the editor

* `Scenery::set_ground` and `set_things` only note the new state of the map. A thread of the
  crew sorts it (about 10 ms for 1536 m) and says which pieces differ; only the newest state
  counts. So nothing is visible at once, and `is_catching_up` says whether that goes on:
  `Stage::show` gives no further state meanwhile, or a brush would never see its result.
* Freeing an old state of the map takes milliseconds: give it to a thread.
* Pieces are built up to 440 m from the camera. What asks the scenery for things (`first_on`,
  `boxes`, `balls`) gets nothing beyond that; `Stage` then goes by the boxes of components.
* Higher than 450 m (`View::is_afar`) `scenery::afar` is drawn instead: the ground every
  2.5 m with colours as on the minimap. It has no textures on purpose, for each texture made
  in memory is written to the import cache.
* The hierarchy has 21 000 rows: words (names, numbers as text) only for rows that are open or
  searched. Making them all took 55 ms after each change.

### "never checked", or saving a map takes long

**Cause:** finding the ways of people asks millions of places whether they are in water, and
the rivers of `world` have hundreds of legs: 12 s, of which 0.6 s were for the ways.
**Fix:** `People::is_in_water` first looks at the box around a leg: 2.5 s, and the town 0.8
instead of 1.25 s. All maps with an instance of a changed component are searched, so another
large map with the town makes that longer again.

### A measurement of the editor contradicts the last one

**Cause:** two versions of the program that differ in more than was meant. Checking and
opening a large map depends almost only on whether `ways::around_people` is in it (2 s
instead of 2 minutes, and 0.3 s instead of 5 s), far more than on the editor. Also two
source folders that share a target directory overwrite each other's test program.
**Fix:** `mmo_editor-*.exe --list` shows which tests, and so which source, it was built
from. Measure old and new in turn, twice, and note the number of `rustc` processes.

### Does the scene follow a change completely?

Take the picture twice, the second time with the step `again` after the change,
and compare them with `ffmpeg -i A -i B -filter_complex "[0][1]psnr" -f null -`.
They are the same to the last digit but for smoke and lists that scroll; so any
other difference is a mistake. (Numbers of portals, areas and so on in scripts
count from 0; instances have their own number.)

### egui stops with "changed layer_id" or two widgets share a state

A tooltip takes the id `widget.id.with(0)`, so an own widget that is made with
`id.with(i)` in a loop meets it at `i = 0`. Give own ids a word:
`id.with(("border", i))`.

### What is dragged runs away from the mouse

A side panel grows with its content, and what is chosen while dragging changes
that content. The scene and the lower panel then change their width under the
mouse. The inspector of maps has a fixed smallest width for that reason; a new
field has to fit into it. A test looks at the width.

### Keys do nothing in a test of the maps

A new person or map has its name field focused, and that takes the keys. Call
`maps.duplicate()`, `maps.delete()` or `maps.save_open()` instead.

### A test elsewhere no longer builds after a field was added to the map format

`crates/collision/tests` makes entries of maps by hand.
Run clippy with `--all-targets` for it too, not only for `gamedata` and the
editor.

### Editing a map with a script

The order of the fields in a line is fixed (`group` before `set`); a test
compares the file with what the editor would write. Read and write with
`newline=''` in Python, or all lines are changed. The Python of Blender has numpy; the one
on the path has not.

### Walking a map: something of the view is not as before afterwards

Walking leaves the view, the tool and what is chosen alone: `viewport` returns
before `steer`, `keys` before every other key, `run` before every command but
saving, and the panels are disabled. Anything new that changes one of them from
elsewhere (a menu, a script step) has to ask for `self.walk` too.

### Keys while walking come from events, not from `key_down`

egui knows held keys by their letter, the game by their place on the keyboard
(`physical_key`). `walk_keys` therefore keeps its own list, and empties it when
the window loses the focus or another workspace was shown, as it does not hear
of keys that are let go then. egui also gives no motion of a captured mouse:
`prepare_walk` reads that from the engine.

### A test that includes the core

`editor` has `core-service` as a dev-dependency, for one test that compares
walking with the simulation. Its first build takes some minutes more
(`sqlx`, `tonic`), and only building tests needs `protoc`.

## Tips

### Look at the editor without a window

`mmo-editor.exe --picture FILE --size 2560x1440` writes one picture and
stops. With it:

* `--open assets/models/barrel.glb` — any file, as a click would open it
* `--screen NAME`, `--select own/health` — a screen and an element
* `--effect NAME[:VARIANT]` — an effect
* `--story KEY` — a story
* `--map KEY --map-script "STEP; STEP"` — a map; the steps are in the README.
  `measure 200` and `drag 200` print how long frames take. Add `--data FOLDER`
  with a copy of `data` if a step changes something. `walk 2,-7.5 0 22 7; hold w;
  wait 45` is a picture from the ground, always the same one. `fly 900,-900 600` flies over
  a large map and says how long the pictures took
* `--stage question|new-panel|shortcuts|add-behaviour|search=TEXT` — a
  dialog, a menu or a search that is open

Pictures go to `D:/MMO/videos/`, which is not checked in. The interface is
laid out for 2560x1440; `1600x900` is enough to read a single panel.

### Import everything before a run

`mmo-editor.exe --import-all` loads every model and every picture of an
effect once, without a window, and stops.

### A new kind of file

`viewer.rs` is the smallest workspace and the one to copy. A workspace
gives the shell its toolbar, its sides, its middle, its commands and its
marks; `main.rs` has one arm for each in `panels()`.

### The small pictures of map components

They are made once and kept in `.editor/components`, which is not checked in.
Delete the folder if one looks out of date.

### Measure the editor on a large map

`MMO_PACE=FOLDER cargo test --release -p editor pace -- --ignored --nocapture` (see
`maps/tests/pace.rs`) opens the map `world` of a **copy** of `data`, paints, shapes, moves,
undoes, saves and walks, and says how long the window was held up. It saves into FOLDER.
It has no graphics: what the scenery does with a change is not in the numbers.
