# Assets and how they are imported

`crates/engine/IMPORT.md` is the reference. In short: put the file into
`assets` and run. Nothing has to be imported by hand.

## Problems

### The first run after a checkout uses more memory and loads longer

**Cause:** every picture is made and compressed once and kept in
`.import/`. That happens on other threads while the game already shows
the pictures as they are; the smaller ones are read from the next run on.
A run that ends early drops what still waited.
**Fix:** nothing, or `mmo-editor.exe --import-all` ahead of time. All
worktrees under `.claude/worktrees/` share the folder of `D:/MMO`, so a
new worktree does not start from nothing. `MMO_IMPORT_CACHE` names another
folder.

### A tool imports pictures and the folder stays nearly empty

**Cause:** the tool ended while the threads that compress still worked.
**Fix:** `engine::import::wait()` before it ends.

### A picture looks slightly different than its file

**Cause:** compression.
**Fix:** `{"texture": {"compress": false}}` in `<file>.meta`, or for a
whole folder in `assets/import.json`. The interface (`assets/ui`) is never
compressed.

### A small picture is blurred when it is enlarged

**Fix:** `{"texture": {"sharp": true}}` in its `.meta`.

### A setting seems to be ignored

**Cause:** a `.meta` or `import.json` that cannot be read is skipped with
a warning that names the file; unknown names count as not readable.
**Fix:** read the log. The names are `max_size`, `compress`, `mipmaps`,
`sharp`, `wrap` (`repeat` or `clamp`) for a picture and `normalize`,
`trim` for a sound.

### An old import is shown

Cannot happen: what is kept is named by the bytes of the picture's file
(or its pixels, if it was made in memory) and its settings. If in doubt,
delete `.import/`.

### A picture is white, and the log says "cannot read a picture"

**Cause:** a picture of a file is decoded late, when somebody asks for its
pixels, and the file is read a second time for that. It was gone by then,
or had other bytes than when the model was loaded.
**Fix:** load the model again. Nothing wrong is kept: a picture that
could not be read is never written to `.import/`.

### Code that reads `pixels()` makes a start slow

**Cause:** `TextureData::pixels()` of a picture from a file decodes the
PNG (10 to 50 ms for a large one). Before, every picture was decoded when
it was loaded, so asking was free.
**Fix:** ask only if the pixels are needed, and keep what was worked out
(a mean colour, a table). `TextureData::decoded()` says how many pictures
were decoded so far; in a second run of the client it should stay 0 for
the pictures of models. `size()`, `import()` and `==` never decode two
files.

### Every run of an older checkout imports everything again

**Cause:** a program with a higher `VERSION` (`import.rs`, or
`model_import.rs` for meshes) removes the kept files of lower versions
from the shared `.import/` at its start. A worktree that is still at the
lower version makes them again, and the next run of the newer one removes
them again.
**Fix:** merge the branch that raised the number, or give the older
worktree a folder of its own with `MMO_IMPORT_CACHE`.

### A file named `.png` that holds something else, or half a picture

A picture beside a model must be PNG or JPEG by its name (or the kind the
model states) and by its first bytes, and must have its end (`IEND`).
Otherwise the model is drawn without it and the log says why. Whether the
pixels in between are sound is only seen when they are decoded.

### A model looks different far away than up close

**Cause:** levels of detail. Far away, small pieces (nails, loaves,
window bars) are gone and a figure has fewer triangles.
**Fix:** to compare, `ctx.set_levels_of_detail(false)`. To look at one
level: `mmo-editor.exe --open <model> --level 2 --picture <file>`.

### A model arrives as `.gltf` + `.bin`, or a branch still names one

**Cause:** the models of the game are `.glb` files: description and numbers
in one file, the pictures still files in `assets/models/textures` that
several models share. Blender and most tools write `.gltf` + `.bin`.
**Fix:** `cargo run -p assetgen -- --to-glb --remove-sources <file or folder>`
writes the `.glb` beside it, checks that the engine reads the same mesh,
materials, empty nodes, skeleton and clips from both, and then removes the
`.gltf` and its `.bin`. It stops at a `.glb` that is there already;
`--replace` writes it anew. Then name the model `<name>.glb` wherever it is
named (code, `data/*.toml`, `assets/townsfolk.toml`). The engine still
loads `.gltf`, so a test may write one of its own.

### A converted model is "not the same" by one number in a billion

**Cause:** `serde_json` reads long decimal numbers slightly wrong unless
its feature `float_roundtrip` is on; written out again they are then other
numbers. `tools/assetgen` turns the feature on for that reason.
**Fix:** a tool that reads JSON numbers and writes them again needs
`serde_json = { version = "1", features = ["float_roundtrip"] }`.

### The Blender scripts do not find a `.gltf`

**Cause:** they still write `.gltf` + `.bin` and the folder holds `.glb`.
**Fix:** read a finished model through `tools/blender/glb.py` (`file`,
`read`, `document`): it takes either kind. The last step of a build is the
command above with `--replace`; `tools/blender/README.md` has it.

### A changed file is not shown by the running client

**Cause:** the client only watches its assets if it is asked to.
**Fix:** start it with `--watch` (or `MMO_WATCH=1`); `crates/assets/ASSETS.md`,
"A file changes", says what is loaded again. The editor always rereads the
file that is open in the viewer. A changed file of a scenery (a prop, the
ground, a house) builds the whole scenery of the map again, which takes 2
to 9 s in a debug build; the log says "built the scenery" when it is there.

### A model keeps its old texture after the PNG was written

**Cause:** the new PNG cannot be decoded (half written, or not a PNG). The
engine would load the model without it, so the client keeps the old one
and warns: "has changed and cannot be read, the old one stays".
**Fix:** write the file again; every change is a new try.

### Which pictures a loaded model was made of

The readers of the client only note the `.glb`; the engine opens the
pictures itself. `engine::model_pictures(path)` reads their names from the
description of the model without loading it (20 bytes and the JSON part).

## Tips

### Try a change of an asset without a person

`client/scripts/hot-reload.mmo` with `--watch --assets <copy>/assets`: the
step `copy_asset FROM TO` writes one file over another and waits until the
client shows it. It refuses the assets of a checkout (a folder with a
`Cargo.toml` beside it), so make the copy first: `cp -r assets
D:/MMO/target-agents/<name>/copy/assets` (250 MB).

### Run the client from bundles only

```
mmo-bundle pack assets OUT --with import=<folder of the import>
cd <a folder that has only assets/ui and assets/vfx>
mmo-client --assets assets --bundles OUT --data <repo>/data --showcase --script <repo>/client/scripts/maps.mmo
```

The folder to stand in matters: `crates/interface` looks for `assets/ui`
in the working directory first and then beside the program and up to three
folders above it, whatever `--assets` says. With a program in
`D:/MMO/target-agents/<name>/debug` that finds `D:/MMO/assets/ui`.
`MMO_IMPORT_CACHE` pointing at an empty folder shows that nothing is
imported anew: the folder stays empty but for `backdrop.png`.

### Check every model at once

`cargo run -p engine --example model_report -- assets/models` (about 40 s).
The only findings today are thigh joints of the townsfolk that move no
vertex, because a robe hides them.

### Compare two loads of a model

`MeshData` and `AnimatedModelData` can be compared with `==`: vertices,
indices, materials with their pictures, weights, skeleton and clips. Load
both with the same `Pictures` (`load_gltf_sharing`), or every picture is
read twice.

### Look into a `.glb`

Twelve bytes of header, then parts of `length, kind, bytes`: `JSON` (the
description, the same as a `.gltf`) and `BIN` (the numbers).
`tools/blender/glb.py` reads one without Blender:
`python -c "import glb; print(glb.document('x.glb')['asset'])"` from
`tools/blender`.

### Old light maps name `.gltf`

`assets/lightmaps/*.lightmap.json` say which files a bake was made from,
with their hashes, so they still name `.gltf` files. Nothing in the game
reads those names; the next bake writes `.glb`.

### A `.meta` only where something differs

Most files have none. The editor writes one when a setting in the
Inspector differs from what the folder says, and removes it when it no
longer does. Writing it by hand is just as good.

### Maps of a surface are two pictures, except for ground

The normal and roughness/metallic maps of a model become one picture of
direction (BC5) and one of roughness and metallic (BC5, or BC4 without
metal): 1.5 to 2 bytes for a pixel instead of 4, and nothing to be seen
of it. All four numbers in one BC7 picture show as blocks in the light.
Ground with layers keeps one picture as it is: two for each of three
layers cost a fifth of the time of the scene.

### Texture memory of one model

`MMO_IMPORT_CACHE=<folder> cargo run -p engine --example demo -- --model
<file> --screenshot <png> --frames 20` prints "textures: N with X MB" (all
of the renderer; about 123 MB of it are not the model at 1280x720). Run
it twice: the first run shows the pictures as they are. Without
`MMO_IMPORT_CACHE` the demo compresses nothing.

### Sounds keep their loudness unless asked

`normalize` and `trim` are off everywhere: the volumes in the game were
set for the files as they are. The Inspector shows how loud a sound is, to
compare two before changing anything.

### `Rc::get_mut` gives `None` although nobody else holds the `Rc`

Seen in `Sceneries::reload` (`crates/scenery/src/scene.rs`): a changed model
was to be put into the scenery where it is, and the whole scenery was built
again instead.
**Cause:** `get_mut` also refuses while a `Weak` exists, and one taken out of
a map into a local variable is still alive.
**Fix:** drop every `Weak` before, make new ones after. Log
`Rc::strong_count` and `Rc::weak_count` to see which it is.

### Something made of a model outside the client

`character::body::PlayerModel` takes an `&Assets` and keeps its `Reader`, so
that `Changed::touches` finds it. The editor makes an `Assets` only for loading
it: its walking character does not follow a changed file until the map
workspace is opened anew.

### Tip: see what a reload did

`RUST_LOG=warn,mmo_client=info,scenery=info,assets=info` with `--watch`:
`assets: changed: ...` names the files, then either `followed the files`
(put in where it stands) or `built the scenery` (the whole map again).

### Tip: try the game as a player gets it, from bundles alone

Pack into a folder outside the checkout and copy the client beside it
(`crates/bundle/BUNDLES.md`, "A game of bundles alone"), then start it
with that folder as the working directory. Inside the checkout it proves
nothing: `assets` and `data` are found up to three folders above the
program and win over the bundles. A full set with `--with import=.import`
is about 850 MB: delete it afterwards.

### Rule: files of the game are read with `vfs`, not `std::fs`

In `crates/interface`, `crates/vfx`, `crates/gamedata` and
`ids::asset::files`, read with `vfs::read`, `vfs::read_to_string`,
`vfs::read_dir`, `vfs::exists`, `vfs::is_file`, `vfs::is_dir` and
`vfs::modified`. A packed game has no `assets/ui`, `assets/vfx` or `data`
folder: they are mounted from the bundles, and `std::fs` or
`path.exists()` sees nothing there. It shows only in a game of bundles
alone, never in development, so try that after adding a reader (the tip
above). Writing stays `std::fs`: only the editor writes, and it works on
folders. A mounted file has the time zero (`vfs::modified`), so code that
rereads a file when its time changes reads it once and never again.

### Problem: "the bundle was made with another key, or is damaged"

**Cause:** bundles are encrypted with a key that is compiled in from
`MMO_BUNDLE_KEY` at build time. `mmo-bundle` and the game were built with
different values (or one with none), or the set is of an older build.
**Fix:** build both with the same `MMO_BUNDLE_KEY` and pack again. For
tests leave it unset everywhere.

### Rule: new content gets a content tag

A new file under `assets` is packed into the bundle of its tag
(`crates/bundle/BUNDLES.md`, "content tags"). In a folder with one tag
(`ui`, `vfx`, `sounds`) nothing is to do. In `assets/models`, which holds
several kinds, a new character, monster or thing they hold has to be
named in `files` of `characters` in `assets/import.json` (or get a
`.meta` with `"bundle"`); else it lands in `world`. `mmo-bundle pack`
prints how many files each bundle got: look at it after adding content.

### Problem: a packed game starts slowly, or `mmo-bundle pack` left much out

**Cause:** `pack` leaves out every prepared file that
`.import/sources.txt` does not list, and the list only has what a run of
the game used. A packed game makes what is missing again at every start.
**Fix:** delete `.import/sources.txt`, run the game over all content with
the same build (`client/scripts/maps.mmo` covers the two maps), pack
again. Read the line `import: ... left out` that `pack` prints.
