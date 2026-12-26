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

## Tips

### Check every model at once

`cargo run -p engine --example model_report -- assets/models` (about 40 s).
The only findings today are thigh joints of the townsfolk that move no
vertex, because a robe hides them.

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
