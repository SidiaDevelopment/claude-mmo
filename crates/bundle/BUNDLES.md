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
with a dot are left out.

## In code

`bundle::Bundles::open(folder)` reads the manifest and the lists;
`read(path)` gives the contents of a file and checks them against the hash;
`Bundles::damaged(folder)` checks whole bundles against the manifest.

## Not there yet

* The engine does not read from bundles; it reads files.
* The pictures are packed as PNG, and what was imported of them besides.
  Leaving the PNG out needs an import that is named by the path of a
  picture and not by its contents.
* Sounds are packed as they are (`.wav`).
