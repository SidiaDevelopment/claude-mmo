# Assets and how they are imported

`crates/engine/IMPORT.md` is the reference. In short: put the file into
`assets` and run. Nothing has to be imported by hand.

## Problems

### The first run after a checkout takes long

**Cause:** every picture is compressed once and kept in `.import/`.
**Fix:** nothing, or `mmo-editor.exe --import-all` ahead of time. All
worktrees under `.claude/worktrees/` share the folder of `D:/MMO`, so a
new worktree does not start from nothing. `MMO_IMPORT_CACHE` names another
folder.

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

Cannot happen: what is kept is named by the contents of the picture and
its settings. If in doubt, delete `.import/`.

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

## Tips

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

### Maps of a surface are not compressed

Normal, roughness and height maps are packed into one picture of numbers
and stay as they are; blocks would show in the light. Only colours are
compressed.

### Sounds keep their loudness unless asked

`normalize` and `trim` are off everywhere: the volumes in the game were
set for the files as they are. The Inspector shows how loud a sound is, to
compare two before changing anything.
