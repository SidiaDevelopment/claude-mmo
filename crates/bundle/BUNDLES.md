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

A file goes into the bundle of its top folder (`ui`, `sounds`, `models`,
`vfx`). A folder with more than 32 MB is split into 2, 4, 8... parts, and a
file's part follows from its path alone. So:

* The same files always make the same bytes. A bundle whose files did not
  change is the same in every build.
* A changed or a new file changes one bundle.
* Only when a folder grows past 32, 64, 128... MB do all of its parts
  change once.

## Patching

`Manifest::changes_from(&old)` gives the bundles somebody with the old set
has to fetch, and the old files that are of no use any more. Nothing here
fetches anything: there is no patcher yet. Smaller steps than a bundle
(differences inside one) are not made.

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

`client/src/assets/files.rs` takes a file from `assets` if it is there,
and else from the bundles: in a folder `bundles` beside `assets` that has
a `bundles.json`, or in the folder `--bundles FOLDER` names. Without such
a folder nothing changes. So a set can be tried without moving anything:

```
cargo run -p bundle -- pack assets OUT --with import=.import
mmo-client --assets FOLDER --bundles OUT
```

where `FOLDER` holds only what is not read from bundles yet (see below).
How a file is imported (`import.json`, `.meta`) is found in the bundles
too, and what was packed under `import/` is used where the folder of the
import has nothing: pictures and meshes are then neither decoded nor made.
The numbers in `import/` only fit the program that made them: pack with
the folder the same build has filled.

## In code

`bundle::Bundles::open(folder)` reads the manifest and the lists;
`read(path)` gives the contents of a file and checks them against the hash;
`Bundles::damaged(folder)` checks whole bundles against the manifest.

## Not there yet

* These are still read as files and have to be in `assets`: the effects
  (`assets/vfx`, read and watched by `crates/vfx`, with their pictures) and
  the interface (`assets/ui`: screens, components, panels and images, read
  by `crates/interface`, which finds the folder by itself). The game data
  (`data/`) is not part of the assets and is not packed.
* The editor reads files only.
* The pictures are packed as PNG, and what was imported of them besides.
  A picture is known by the bytes of its file, so the client still reads
  each PNG once to hash it, and the first bytes for its size. The hash is
  the one the bundle already has in its list: with that and the sizes in
  the list, the PNG files could be left out of a set that has `import/`.
* Sounds are packed as they are (`.wav`).
