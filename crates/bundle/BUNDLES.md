# Bundles

The files of the game packed for players. Development needs none of this:
the game and the editor read `assets` as it is, and nobody has to pack
anything to see a change.

## What a set is

A folder with several `.bundle` files and one `bundles.json`.

* A **bundle** holds many files. At its front is a list: for each file its
  path (with `/`), where it begins, how long it is and the BLAKE3 hash of
  its contents. Then the files follow, in the order of their paths.
* The **manifest** `bundles.json` names every bundle with its size, its
  hash and how many files it holds.

## Which bundle a file goes into: content tags

A bundle is named after a **content tag**: what its files are for
(`world`, `characters`, `interface`...). The tags there are is a list at
the top of `assets/import.json`, kept by whoever adds content:

```json
"bundles": [
  { "name": "world", "about": "What maps are built of: buildings, props..." },
  { "name": "characters", "about": "Who moves: the player, monsters...",
    "files": ["models/player.glb", "models/folk_*", "models/textures/char_*"] }
]
```

A file gets its tag from the first of these that says one:

1. its own `.meta`: `{ "bundle": "characters" }`;
2. `files` of a tag in the list: paths from `assets` with `/`, `*` is any
   text. For a folder that holds files of several kinds;
3. the line of its folder in `import.json`:
   `{ "folder": "models", "bundle": "world" }` (the narrowest folder wins).

**What was imported goes with its asset.** The compressed pictures and the
prepared meshes in the folder of the import (`--with import=.import`) are
named by numbers. The engine lists in `.import/sources.txt` every one it
reads or makes, with the asset it was made from, and `mmo-bundle` goes by
that list:

* a file made from an asset goes into the bundle of that asset: the
  compressed walls of the town are in `world` beside their PNG;
* a file that is in use but of no asset (what the game puts together
  itself, like the ground of a map) goes into a bundle `import`;
* a file that is **not listed is left out**: nobody uses it. The folder
  of the import keeps what older versions of the assets left there, and
  none of that is to be given out.

`sources.txt` itself is never packed. A folder without one (`data`) is
packed whole.

**So, before packing a set that is given out:** delete
`.import/sources.txt`, run the game once over everything it has (every
map, every character, every effect) with the build that packs, then pack.
What that run did not show is not in the set, and a packed game makes it
again at every start, since it keeps nothing: it works, and starts
slowly. `mmo-bundle pack` prints how many files went where and how much
was left out. The list is only ever added to, so one that was not
deleted still names what an older version of an asset left.

A `.meta` goes where the file it is about goes. A tag that is not in the
list is refused when packing, with the list. A file without a tag goes
into the bundle of its top folder; so does what `--with` adds (`data`,
`import`).

Add a tag when content should come and go as one thing (a map, a family
of monsters, a season): write it into the list with a sentence about what
belongs in it, and tag the files. Do not make one for a handful of files.

A tag with more than 1 GB is split into 2, 4, 8... parts
(`characters-00.bundle`...), and a file's part follows from its path
alone. So:

* The same files always make the same bytes. A bundle whose files did not
  change is the same in every build.
* A changed or a new file changes one bundle. The launcher then fetches
  only the files in it that changed (see "Patching"). Steam compares
  files in pieces of 1 MB; there everything behind a file that grew is
  new, so for Steam the files in a bundle would have to begin at whole MB.
* Only when a tag grows past 1, 2, 4... GB do all of its parts change
  once.

## Encrypted

A bundle is encrypted: the list at its front and every file in it. Only
the first 16 bytes (that it is a bundle, its version, how many files, how
long the list is) can be read without the key.

* **The key** is compiled into the programs (`bundle::key`). It comes from
  the environment variable `MMO_BUNDLE_KEY` as it is when the program is
  built: any text, the longer the better. Without it the key follows from a
  text in the source, which is no secret: fine for development, not for a
  game that is given out (`scripts\mmo.ps1 release` sets it). `mmo-bundle` and `mmo-client` have to be built
  with the same, or the game says "the bundle was made with another key".
* **How.** BLAKE3 with the key gives a stream of bytes that the contents
  are mixed with. The stream of a file follows from its path and the hash
  of its contents, the stream of a list from the list. So the same files
  still make the same bytes, a changed file still changes one bundle, and
  a file is read by going to its place and decrypting it alone: the bundle
  is never read as a whole, however large it is.
* **Checked.** A list read with the wrong key is refused; a file whose
  bytes were changed is refused by its hash, as before.
* **What it is worth.** Nobody opens a bundle with a hex editor or a small
  program any more. The key is in `mmo-client.exe`: somebody who takes
  the program apart finds it, and what the game shows can always be
  captured from the running game. It stops the easy copy, nothing more.

## Patching

The launcher does it ([launcher/README.md](../../launcher/README.md)). It
needs neither the key nor this crate: the release tool cuts a bundle where
the files in it begin and end (`bundle::index`), and an unchanged file is the
same bytes in the old and the new bundle, only in another place.

`Manifest::changes_from(&old)` and `mmo-bundle changes` compare whole bundles
only.

## The tool

```
cargo run -p bundle -- pack assets OUT [--with NAME=FOLDER]...
cargo run -p bundle -- changes OLD NEW
cargo run -p bundle -- check FOLDER
cargo run -p bundle -- list FOLDER
```

`--with import=.import` packs what was imported (see
`crates/engine/IMPORT.md`) beside the assets, so that a player's first run
does not have to compress anything. Files and folders whose name begins
with a dot are left out; `import.json` and the `.meta` files are packed
like everything else.

## The client reads them

`crates/assets` takes a file from `assets` if it is there, and else from
the bundles: in a folder `bundles` that is found like `assets` (in the
working directory, beside the program or up to three folders above it), or
in the folder `--bundles FOLDER` names. Without such a folder nothing
changes.

How a file is imported (`import.json`, `.meta`) is found in the bundles
too, and what was packed under `import/` is used where the folder of the
import has nothing: pictures and meshes are then neither decoded nor made.
The numbers in `import/` only fit the program that made them: pack with
the folder the same build has filled.

## A game of bundles alone

```
cargo run -p bundle -- pack assets GAME/bundles --with import=.import --with data=data
copy target\debug\mmo-client.exe GAME
```

`GAME` then needs neither `assets` nor `data`, and the game writes nothing
of itself there: no file of the game is ever taken out of the bundles.

Three folders are read and listed by the crates that own them, file by
file: the interface (`ui`), the effects (`vfx`) and the game data (`data`).
These crates read through `crates/vfs`, which reads the disk like
`std::fs` unless a folder was *mounted*. At the start the client mounts
each of the three that is not there as a folder (`assets::mount`): from
then on reading and listing below `assets/ui`, `assets/vfx` and `data`
is answered from the bundles, in memory. A folder that exists
(`assets/ui`, `assets/vfx`, a `data` that is found or named with `--data`)
is used as it is: that is what development has.

When the game has bundles and no `assets` folder, nothing is written into
the folder of the import either (`engine::import::set_writes(false)`): what
was packed under `import/` is used, and what is missing there is made again
in every run. So pack with `--with import=.import`.

What a packed game still has as files beside it: the program, the
bundles, the settings of the player (`settings.json`) and the certificate
it trusts (`certs/ca.pem`), which is to be compiled into the program.

## In code

`bundle::Bundles::open(folder)` reads the manifest and the lists;
`read(path)` gives the contents of a file and checks them against the hash;
`Bundles::damaged(folder)` checks whole bundles against the manifest.

## Not there yet

* The certificate the client trusts (`certs/ca.pem`) is a file beside the
  game.
* The editor reads files only.
* Nothing checks that the run before packing showed everything. A list of
  all assets, walked by a tool without a window, would.
* The pictures are packed as PNG, and what was imported of them besides.
  A picture is known by the bytes of its file, so the client still reads
  each PNG once to hash it, and the first bytes for its size. The hash is
  the one the bundle already has in its list: with that and the sizes in
  the list, the PNG files could be left out of a set that has `import/`.
* Sounds are packed as they are (`.wav`).
