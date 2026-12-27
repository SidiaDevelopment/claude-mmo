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

`GAME` then needs neither `assets` nor `data`. Three folders are read and
listed by the crates that own them, file by file, and the editor writes
them: the interface (`ui`), the effects (`vfx`) and the game data (`data`).
For these the client does not read from the bundles as it runs. At every
start it takes them out, as files, into `unpacked` in the folder of the
import (`GAME/.import/unpacked`), and uses them there
(`Bundles::unpack`, `assets::unpack`, `interface::file::stand_for`). They
are 7 MB in 382 files:

* a file that is there and is what was packed (by its hash) stays;
* one that is another, changed by hand or by an older game, is written again;
* one that no bundle has is removed.

So the folder is always what the bundles say, and a patch of `ui.bundle`,
`vfx.bundle` or `data.bundle` shows at the next start. A folder that
exists (`assets/ui`, `assets/vfx`, a `data` that is found or named with
`--data`) is used as it is and nothing is taken out for it: that is what
development has.

## In code

`bundle::Bundles::open(folder)` reads the manifest and the lists;
`read(path)` gives the contents of a file and checks them against the hash;
`Bundles::damaged(folder)` checks whole bundles against the manifest.

## Not there yet

* The interface, the effects and the game data are taken out as files (see
  above) and not read from the bundles directly. A player can read them
  there; a changed one is put right at the next start, not while the game
  runs. What the server decides does not depend on them.
* The certificate the client trusts (`certs/ca.pem`) and the settings of the
  player are files beside the game.
* The editor reads files only.
* The pictures are packed as PNG, and what was imported of them besides.
  A picture is known by the bytes of its file, so the client still reads
  each PNG once to hash it, and the first bytes for its size. The hash is
  the one the bundle already has in its list: with that and the sizes in
  the list, the PNG files could be left out of a set that has `import/`.
* Sounds are packed as they are (`.wav`).
