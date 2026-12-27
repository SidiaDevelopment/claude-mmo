# Import

What is done to a file of the game between reading it and using it. Nothing
has to be started for it: put the file into `assets` and run the game or the
editor. What takes long is done once and kept.

## Pictures

| Setting | In the file | Usual | What it does |
| --- | --- | --- | --- |
| Largest side | `max_size` | 2048 (`0`: any) | A larger picture is made smaller when its pixels are read, averaged as light. The file stays as it is, and the picture says the smaller size from the start. |
| Compressed | `compress` | yes | Kept in blocks on the graphics device: a quarter of the memory for colours (BC7), not quite the same colours. |
| Smaller versions | `mipmaps` | yes | Mipmaps, for what is far away. Leaves and fences keep as much of their surface at every size. |
| Sharp pixels | `sharp` | no | Enlarged, its pixels stay squares. |
| Outside of it | `wrap` | `repeat` | `repeat`: it begins again. `clamp`: its edge goes on. |

Where they apply:

* **Models** (`.glb`, and the textures the client reads for props): all of
  them. The maps of a surface go with its colours: they are compressed if
  the colour picture is. See "The maps of a surface" below.
* **Pictures of effects** (`assets/vfx/pictures`): size, compression and
  smaller versions.
* **The interface** (`assets/ui`): size, sharp pixels and what is outside.
  It is never compressed.

A picture is only compressed if both of its sides are multiples of four, if
the graphics device can read such blocks, and if there is a folder to keep
the result in (see below). Otherwise it is used as it is, without a message.

Compressing takes long, so it does not hold up loading. A picture that was
not imported before is shown as it is at once, and threads of their own
(half as many as the processor has) compress it and keep the result. The
**next** run reads that and has the smaller picture; the run that
compresses keeps the large one until it ends. What still waits when the
program ends is dropped and begun again in the next run. If more than
512 MB of pixels wait, loading waits until there is room.

### The maps of a surface

The normal map, the roughness and metallic map and the factors of a
material are made into one picture of four numbers for each pixel
(`render/detail.rs`). In one block of BC7 these four would disturb each
other, and the blocks would show in the light. So the picture is kept as
two, with two numbers each, in blocks that keep every number by itself:

| Picture | Numbers | Kept as | Bytes for a pixel |
| --- | --- | --- | --- |
| direction | to the right, up (the shader works out the third) | BC5 | 1 |
| surface | roughness, metallic | BC5, or BC4 if nothing is metallic | 1 or 0.5 |

Together 1.5 to 2 bytes for a pixel instead of 4. A picture of a model
differs by less than can be seen (on average 0.03 of 255 for a pixel).

**Ground** (`Material::layers`, `displacement`) keeps the one picture of
four numbers, not compressed. With three layers, two pictures for each
would be three more to read for every pixel; measured, the scene took a
fifth longer where ground fills the picture. A ground has a handful of
such pictures, the models have hundreds.

Making these pictures takes long as well (about 20 s for all models), so
all of them are kept, also those that are not compressed (ground, sides
that are not multiples of four, `compress: false`). From the second run on
none is made again.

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

`import.json` and `.meta` also say which bundle a file is packed into
(`"bundles"` at the top, `"bundle"` in a line or a `.meta`). The engine
only carries that along; see `crates/bundle/BUNDLES.md`.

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
`set_sound`, `usual_texture`, `usual_sound`. The path is that of the file,
or where it would be if it comes out of a bundle.

## From bytes

Every loader has a form that opens nothing itself, for files that come out
of a bundle: `load_gltf_from`, `load_gltf_marks_from` and
`load_animated_gltf_from` take the bytes of the `.glb` or `.gltf`, the path
it would have, and a function that gives the files it names (`Beside`:
pictures, and the numbers of a `.gltf`) by their path from the model's
folder. `Sound::from_bytes` and `TextureData::of_file` are the same for a
sound and a picture. The functions that take a path are thin wrappers.

## What is kept, and where

Imported pictures are kept in `.import/textures/` beside `assets`, one
`.tex` file for each, named by a number made of the pictures it is made of
and its settings. The file says at its beginning what it holds: BC7, BC5 or
BC4 blocks, or pixels as they are. A changed picture gets another number,
so nothing old is ever shown. The folder is not checked in and can be
deleted at any time.

### What a picture is known by

A picture that comes from a **file** (`TextureData::of_file`, `open`: the
pictures beside a model, and those the client reads for ground and props)
is known by the bytes of that file (their BLAKE3 hash, the same one a
bundle has for it) and by how it is imported. Not by its path or its date:
the folder is shared between worktrees, and the same contents must give
the same number everywhere.

So a file is read, but not decoded: its size is in its first bytes, and
that and the hash are all that is needed to find what was imported before.
The pixels are read when somebody asks for them (`TextureData::pixels`):
when nothing is kept yet, when the maps of a surface have to be packed, or
when code wants the colours themselves. The file is read a second time
then; if it is gone or has changed, the picture is white, a warning names
it, and nothing is kept. From the second run on a map is entered without
any picture being decoded; `TextureData::decoded()` counts those that were.

When a model is loaded, the pixels of a picture that is not kept yet are
read at once, on the thread that loads (`render::decode_ahead`), so that
the first run does not do it on the thread of the window.

Two files with other bytes are two pictures, also if they show the same.
A picture that is **made in memory** (`TextureData::new`, and a picture
inside a `.glb`) is known by its pixels, as before.

### Older versions

The number at the front of a kept file changes when the engine makes
something else of the same picture (`VERSION` in `import.rs`, and the one
for meshes in `model_import.rs`). Files with a lower number are never read
again. `import::set_cache` removes them, once in a run of the program and
on a thread of its own: only files directly in `textures` and `meshes`
that begin as a kept file does. Links are not followed, and everything
else in the folder stays (`.bc7` files of long ago can be deleted by hand).
A checkout that is still at the older version makes its files again in its
next run.

### Packed for players

`import::set_packed` gives the engine something to ask for what is in no
folder: a `.meta` or `import.json`, and kept files (`textures/<number>.tex`,
`meshes/<number>.mesh`). A file in a folder always comes first. The client
answers from its bundles; see `crates/bundle/BUNDLES.md`.

### The folder

* The client and the editor set the folder (`import::set_cache`). Tests and
  everything else have none, and then nothing is compressed or kept. The
  demo of the engine uses one only if `MMO_IMPORT_CACHE` names it.
* A worktree under `.claude/worktrees/` uses the folder of the checkout it
  belongs to. `MMO_IMPORT_CACHE` names another one.
* `mmo-editor --import-all` imports every model and every picture of an
  effect now, without a window. Pictures the game puts together itself
  (ground, anything with holes that the file does not say) are imported
  when the game first shows them.
* `engine::import::wait()` returns when everything that waits is compressed
  and kept, and helps with it; a tool that imports ahead of time has to
  call it before it ends, or most of its work is dropped.
  `engine::import::waiting()` says how many pictures are not done yet.
* A file is written under another name first and then renamed, and each
  program has its own name for that, so two programs that import the same
  picture at once do no harm.

## Texture quality

`Context::set_texture_skip(levels)` leaves out the largest versions of
every picture of a model that is loaded afterwards: 1 for half the size.
The client's option "Textures" (full, half, quarter) sets it at the start.

## Which kept files are in use, and where they came from

`.import/sources.txt` has a line for each kept file the engine read or
made: its name, a tab, and the file of the asset or `-`
(`import::came_from`). A picture is traced to its file, the maps of a
surface to the first of their pictures that is a file, an effect picture
to its file, a mesh to its model as long as it is that model unchanged
(`MeshData::source`; whoever builds a new mesh from several loses it, and
it is listed with `-`). `crates/bundle` reads the list: it packs what was
imported beside its asset and leaves out what is not listed. It is only
added to, a line at a time, so it also names what older versions of an
asset left: delete it before a run whose list is to be packed.
