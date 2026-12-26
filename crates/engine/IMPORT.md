# Import

What is done to a file of the game between reading it and using it. Nothing
has to be started for it: put the file into `assets` and run the game or the
editor. What takes long is done once and kept.

## Pictures

| Setting | In the file | Usual | What it does |
| --- | --- | --- | --- |
| Largest side | `max_size` | 2048 (`0`: any) | A larger picture is made smaller on reading, averaged as light. The file stays as it is. |
| Compressed | `compress` | yes | Kept as BC7 on the graphics device: a quarter of the memory, not quite the same colours. |
| Smaller versions | `mipmaps` | yes | Mipmaps, for what is far away. Leaves and fences keep as much of their surface at every size. |
| Sharp pixels | `sharp` | no | Enlarged, its pixels stay squares. |
| Outside of it | `wrap` | `repeat` | `repeat`: it begins again. `clamp`: its edge goes on. |

Where they apply:

* **Models** (`.gltf`, and the textures the client reads for props): all of
  them. Only the colours are compressed. Normal, roughness and height maps
  are packed into one picture of numbers and stay as they are.
* **Pictures of effects** (`assets/vfx/pictures`): size, compression and
  smaller versions.
* **The interface** (`assets/ui`): size, sharp pixels and what is outside.
  It is never compressed.

A picture is only compressed if both of its sides are multiples of four, if
the graphics device can read BC7, and if there is a folder to keep the
result in (see below). Otherwise it is used as it is, without a message.

## Sounds

| Setting | In the file | Usual | What it does |
| --- | --- | --- | --- |
| As loud as the others | `normalize` | no | Made as loud as every other sound that has this (`audio::LOUDNESS`), and never so loud that it clips. |
| Without silence at its ends | `trim` | no | What is quieter than -60 dB before it begins and after it ends is cut off. |

Both are off everywhere, because the volumes in the game were set for the
files as they are. `Sound::loudness`, `peak` and `silence` measure a sound.

## Models

A mesh is made ready when it is uploaded (`model_import.rs`); a model has no
settings of its own.

* **Order.** Vertices that are the same in everything become one, those no
  triangle uses are dropped, and the triangles of each texture are put in
  the order the graphics device works through fastest. The picture does
  not change.
* **Levels of detail.** A mesh with 600 triangles or more gets up to three
  coarser lists of triangles (about a half, a quarter, an eighth). Each
  instance is drawn with the coarsest one that is at most a pixel off at
  its size in the picture (`MOST_ERROR_PIXELS`). Ground with layers or
  displacement gets none. `Context::set_levels_of_detail(false)` switches
  them off; `force_level_of_detail(Some(2))` shows one level everywhere, to
  look at it. In the editor: View, "Level of detail", or `--level 2`.
* **Checked.** `engine::inspect_model(path)` lists what is wrong or unusual
  about a file: missing or oddly sized textures, too many triangles,
  triangles without an area, vertices and joints that nothing uses, weights
  that do not add up, a size or a place that cannot be meant. The editor
  shows it in the Inspector. `cargo run -p engine --example model_report --
  assets/models` prints it for a folder.

## Where a setting is written

What a **folder** says is in `assets/import.json`:

```json
{
  "folders": [
    { "folder": "", "texture": { "max_size": 2048 } },
    { "folder": "ui", "texture": { "compress": false, "mipmaps": false, "wrap": "clamp" } }
  ]
}
```

`folder` is from the folder of the file, with `/`; the empty one is all of
it. A longer folder wins over a shorter one.

What a **file** says differently is beside it, in `<name>.meta`
(`stone.png.meta` beside `stone.png`):

```json
{ "texture": { "sharp": true, "max_size": 256 } }
```

Only what differs from the folder is written. Most files have no `.meta`.
The editor writes and removes them (Inspector, "Import"); writing them by
hand is as good. A file that cannot be read, or that has a name the engine
does not know, is skipped with a warning that names it.

In code: `engine::import::texture(path)`, `sound(path)`, `set_texture`,
`set_sound`, `usual_texture`, `usual_sound`.

## What is kept, and where

Compressed pictures are kept in `.import/` beside `assets`, one file for
each, named by a number made of the picture's contents and its settings. A
changed picture gets another number, so nothing old is ever shown. The
folder is not checked in and can be deleted at any time.

* The client and the editor set the folder (`import::set_cache`). Tests and
  everything else have none, and then nothing is compressed.
* A worktree under `.claude/worktrees/` uses the folder of the checkout it
  belongs to. `MMO_IMPORT_CACHE` names another one.
* `mmo-editor --import-all` imports every model and every picture of an
  effect now, without a window. Pictures the game puts together itself
  (ground, anything with holes that the file does not say) are imported
  when the game first shows them.

## Texture quality

`Context::set_texture_skip(levels)` leaves out the largest versions of
every picture of a model that is loaded afterwards: 1 for half the size.
The client's option "Textures" (full, half, quarter) sets it at the start.
