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

## Tips

### Look at the editor without a window

`mmo-editor.exe --picture FILE --size 2560x1440` writes one picture and
stops. With it:

* `--open assets/models/barrel.gltf` — any file, as a click would open it
* `--screen NAME`, `--select own/health` — a screen and an element
* `--effect NAME[:VARIANT]` — an effect
* `--story KEY` — a story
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
