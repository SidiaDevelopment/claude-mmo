# The launcher

The program players start. It fetches the game, keeps it up to date, repairs
it and starts it. All in Rust, in three parts:

| Part | What it does |
|---|---|
| `crates/patch` | what a release is, downloading, putting it in place. No window |
| `tools/release` (`mmo-release`) | makes, signs and publishes releases; stays on the PC of whoever makes them |
| `launcher` (`mmo-launcher`) | the window, the order of things, renewing itself |

The game knows nothing of any of them. A shop that updates games itself, like
Steam, would be given the folder that `mmo.ps1 release` packs, without this.

## Making a release

```powershell
scripts\mmo.ps1 release 0.3 --notes notes.txt
scripts\mmo.ps1 try-release
scripts\mmo.ps1 server update
```

The last one uploads it to the server for players together with the servers
that fit it ([deploy/README.md](../deploy/README.md)). For another place, set
`MMO_LOGIN_URL` and `MMO_DOWNLOAD_URL` before `release` and use
`publish --to <folder>`.

* `release` builds everything with the keys and addresses built in, runs
  through the game so that everything it prepares from its assets is there
  (`client/scripts/maps.mmo` and `showcase.mmo`), packs, starts the packed game
  once by script, and puts the signed release on the channel "next". Without
  a server set up and without the two addresses it is for this PC only, and
  `publish --to` refuses it.
* `try-release` hands it out on this PC and opens the launcher for "next", with
  a folder of its own (`%LOCALAPPDATA%\MMO-try`).
* `publish` moves it to "stable", where players are, and copies what is new to
  the folder of a web server. `server update` does this by itself.

Players get `releases\mmo-launcher.exe` once. It can lie anywhere; the game goes
to `%LOCALAPPDATA%\MMO`. To remove the game, delete both.

**Going back** to an older version: check it out and make a release of it. It
gets a new number; launchers never go to a lower one.

**The order with the servers.** Launchers fetch a release as soon as it is
published. `server update` publishes it once the new servers run.

## Keys

In `~\.mmo-release`, made by the first `release`, never in the repository:

* `signing.key`: whoever has it can give players any program. Whoever loses it
  can never update the launchers that are out there: their players have to
  download a new one by hand. **Keep a copy in a safe place.**
* `bundle.key`: the bundles are encrypted with it. With another one all of
  them change, and every player fetches everything.

## What is on the server

Any web server that hands out files and answers requests for a part of one
(`Range`): nginx, Caddy, most storage services.

```
stable.release      the signed list players get; short to cache, or not at all
packs/<hash>        pieces of files; never change, cache them for ever
```

Every file of the game is cut into pieces of at most 1 MB; a bundle is cut
where the files in it begin and end, since an unchanged file is the same bytes
in the next bundle, only in another place. The list has every file with its
pieces, their BLAKE3 hashes and where in which pack each is. A release adds
**one pack with the pieces no earlier one has**. So a changed picture costs its
own size, both when uploading and for the player. Pieces outside of bundles are
compressed; what is in bundles is encrypted, and compressing that is of no use.

**Never delete a pack** that a list still names; old ones are needed by
whoever installs the game anew.

## How an update goes

1. The folder is locked: one launcher at a time.
2. An update that was interrupted while files were put in place is finished.
3. The list is fetched. Its signature is checked before anything in it is
   read, then that it is for this channel and not older than what is installed.
4. Another launcher in the list? Then it is fetched, the running one is renamed,
   the new one takes its place and is started.
5. The new files are put together in `.update` beside the old ones: from
   what an interrupted download has left, from pieces of the old files, and the
   rest from the server, six requests at a time. Every piece is checked.
6. When all are complete and on the disk, the list goes there as
   `ready.release`. From here on the update counts. The files are moved into
   place, those of no use any more are removed, the list becomes
   `installed.release`.

A power cut before 6 leaves the old game as it was, and what was fetched is used
the next time. After it, the next start goes on with moving files, without a
server, and "Play" waits for it. Files of the player (`settings.json`) are in no
list and are never touched; a list that names them is refused.

An update needs free space for the files that change, as a whole.

"Repair" reads every file and fetches the pieces that are damaged.

If the server cannot be reached, a complete game can be played as it is.

## What this does not do

* Differences inside a file: a changed file inside a bundle is fetched whole.
  The game's program is compared in pieces of 1 MB, and mostly changes all over.
* The first download of the bundles is not compressed; that would have to
  happen before they are encrypted.
* Whoever controls the download server can hold players at an old release by
  not showing them the new one. They cannot change one.
* The programs are not signed for Windows, so it warns about them at first.
* The game trusts the certificate authority in `certs/ca.pem`, which is part of
  the release: that of the server it is for.

## Trying things

```
cargo test -p patch -p release -p launcher
```

`tools/release/tests/update.rs` makes releases of a small pretend game and
installs them from a real server on this PC that breaks connections, damages
pieces and refuses. To see the window without opening it:

```
MMO_LAUNCHER_PICTURES=<folder> cargo test -p launcher every_state
```

writes a picture of each of its states. `mmo-launcher --no-window` installs or
updates and says how it went; `--folder`, `--url` and `--channel` say where.
